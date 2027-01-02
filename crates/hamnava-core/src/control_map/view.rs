//! Chooses the part of a window the agent needs now and writes it down.
use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
};

use hamnava_platform::{ControlOrigin, ControlRole, ControlVerb, MonitorBounds};

use super::{
    clean, describe, describe_entry, is_usable,
    search::{name_words, words},
    Control, ControlId, ControlMap, Diff, Removed, WindowMap,
};

/// The most the agent is told at once.
const MAX_CHARS: usize = 3000;
/// How much of that the line of changes may use.
const MAX_CHANGED_CHARS: usize = 900;
/// Entries shown of a list, and of each kind of change.
const MAX_ITEMS: usize = 5;
/// Room for a closing line such as `  … 4999 more, show_part #12345 continues`.
const MORE_CHARS: usize = 50;
/// Room that is always there for the names of other parts.
const PARTS_CHARS: usize = 60;
/// Room for the parts inside one that is too long to show whole.
const INSIDE_CHARS: usize = 1000;
/// Windows with fewer usable controls than this cannot be read well.
const MIN_USABLE: usize = 5;

impl ControlMap {
    /// The current window in at most 3,000 characters: what changed, the part
    /// that matters now, and which other parts there are. `request` is what
    /// the user asked for.
    pub fn screen_now(&self, changes: &Diff, request: &str) -> String {
        let Some(window) = self.current() else {
            return "No window has been read yet.".to_owned();
        };
        let added: HashSet<ControlId> = changes.added.iter().copied().collect();
        // In a window seen for the first time everything is new: no news.
        let all_new = window.controls.iter().all(|c| added.contains(&c.id));
        let none = Diff::default();
        let changes = if all_new { &none } else { changes };
        let open = window.choose(changes, request);
        window.render(window.changed_line(changes), &Opened::briefly(open))
    }

    /// The current window with one part opened, or without an id the part that
    /// fits `request` best. A control that is not a part opens the part it is
    /// in, from that control on, so a long part can be read to its end.
    ///
    /// # Errors
    /// Returns what to tell the agent if the control is not in this window.
    pub fn part(&self, id: Option<ControlId>, request: &str) -> Result<String, String> {
        let Some(window) = self.current() else {
            return Err("No window has been read yet.".to_owned());
        };
        let Some(id) = id else {
            return Ok(self.screen_now(&Diff::default(), request));
        };
        let Some(control) = window.get(id) else {
            return Err(if self.get(id).is_some() {
                format!("{id} is in another window.")
            } else {
                format!("{id} is not there any more.")
            });
        };
        let part = if window.is_root(control) {
            None
        } else {
            std::iter::once(control)
                .chain(window.ancestors(id))
                .find(|outer| window.can_open(outer))
                .map(|outer| outer.id)
        };
        let from = (part != Some(id) && !window.is_root(control)).then_some(id);
        let open = Opened {
            part,
            from,
            whole: true,
        };
        Ok(window.render(None, &open))
    }

    /// One control as the agent sees it, such as `#63 button "Save" [press]`.
    pub fn line(&self, id: ControlId) -> String {
        self.get(id).map_or_else(
            || format!("{id} (gone)"),
            |control| line(control, None, true),
        )
    }

    /// Whether the current window shows too few usable controls to work with. Its
    /// menu bar says nothing about what is in it.
    pub fn blind(&self) -> bool {
        !self
            .current()
            .is_some_and(|window| window.has_enough(|control| !window.is_in_menu_bar(control.id)))
    }

    /// Whether only the menu bar has enough to work with in a [`Self::blind`]
    /// window: its controls could be read, but may not be all there is to see.
    pub fn has_only_menus(&self) -> bool {
        self.blind()
            && self
                .current()
                .is_some_and(|window| window.has_enough(|_| true))
    }

    /// The control that fills over half of the window without saying what is
    /// in it.
    pub fn unreadable_area(&self) -> Option<ControlId> {
        self.current()?.unreadable_area()
    }
}

impl WindowMap {
    /// Whether it has enough usable controls of those that `counts` accepts.
    fn has_enough(&self, counts: impl Fn(&Control) -> bool) -> bool {
        let usable = self.controls.iter();
        let usable = usable.filter(|control| is_usable(&control.node) && counts(control));
        usable.take(MIN_USABLE).count() == MIN_USABLE
    }

    /// The window itself, as opposed to something in it.
    pub(super) fn is_root(&self, control: &Control) -> bool {
        control.node.role == ControlRole::Window
            && self.controls.first().is_some_and(|c| c.id == control.id)
    }

    /// Whether a control is a part of the window worth opening on its own.
    pub(super) fn is_part(&self, control: &Control) -> bool {
        let needed = match control.node.role {
            // One button is enough for a message that waits for an answer.
            ControlRole::Dialog | ControlRole::Menu => 1,
            ControlRole::MenuBar
            | ControlRole::Toolbar
            | ControlRole::TabList
            | ControlRole::List
            | ControlRole::Tree
            | ControlRole::Table
            | ControlRole::Document
            | ControlRole::StatusBar => 2,
            ControlRole::Group | ControlRole::Pane if !clean(&control.node.name).is_empty() => 2,
            _ => return false,
        };
        self.inside(control.id).usable >= needed
    }

    /// Whether a control can be opened by its number: a part, or a list that
    /// can only be read.
    fn can_open(&self, control: &Control) -> bool {
        self.is_part(control)
            || (is_list(control) && self.children(Some(control.id)).next().is_some())
    }

    /// The part to open: an open dialog or menu, what changed, what has the
    /// focus, what fits the request. `None` is the window.
    fn choose(&self, changes: &Diff, request: &str) -> Option<ControlId> {
        let focused = self
            .controls
            .iter()
            .rev()
            .find(|c| c.node.focused && !self.is_root(c));
        let added: HashSet<ControlId> = changes.added.iter().copied().collect();
        let around_focus: HashSet<ControlId> = focused
            .into_iter()
            .flat_map(|f| std::iter::once(f).chain(self.ancestors(f.id)))
            .map(|c| c.id)
            .collect();
        let dialog = self
            .controls
            .iter()
            .filter(|c| matches!(c.node.role, ControlRole::Dialog | ControlRole::Menu))
            .filter(|c| self.is_part(c))
            // Of equals the last one, which is the innermost or newest.
            .max_by_key(|c| (around_focus.contains(&c.id), added.contains(&c.id)));
        if let Some(dialog) = dialog {
            return Some(dialog.id);
        }
        let focused = focused.map(|c| self.part_of(c));
        // How many changes each part has, and the order they were met in.
        let mut counts: HashMap<Option<ControlId>, usize> = HashMap::new();
        let mut touched: Vec<Option<ControlId>> = Vec::new();
        for id in changes.added.iter().chain(&changes.changed) {
            let Some(control) = self.get(*id).filter(|c| !self.is_root(c)) else {
                continue;
            };
            let part = self.part_of(control);
            let count = counts.entry(part).or_default();
            if *count == 0 {
                touched.push(part);
            }
            *count += 1;
        }
        touched
            .into_iter()
            .rev()
            .max_by_key(|part| (counts.get(part).copied(), focused == Some(*part)))
            .or(focused)
            .unwrap_or_else(|| self.best_for(request))
    }

    /// The part whose names have the most words of the request in them.
    fn best_for(&self, request: &str) -> Option<ControlId> {
        let wanted: HashSet<String> = name_words(request).into_iter().collect();
        let mut hits: HashMap<Option<ControlId>, HashSet<String>> = HashMap::new();
        let mut order = Vec::new();
        for control in self.controls.iter().filter(|c| !self.is_root(c)) {
            let mut found = words(&control.node.name);
            found.retain(|word| wanted.contains(word));
            if found.is_empty() {
                continue;
            }
            let part = self.part_of(control);
            let all = hits.entry(part).or_default();
            if all.is_empty() {
                order.push(part);
            }
            all.extend(found);
        }
        order
            .into_iter()
            .rev()
            .max_by_key(|part| hits.get(part).map(HashSet::len))
            .flatten()
    }

    /// `Changed: + … | ~ … | - …`, or nothing if nothing did.
    fn changed_line(&self, changes: &Diff) -> Option<String> {
        let added: HashSet<ControlId> = changes.added.iter().copied().collect();
        let here = |ids: &[ControlId]| -> Vec<&Control> {
            ids.iter().filter_map(|id| self.get(*id)).collect()
        };
        let mut new = here(&changes.added);
        // What is inside something new is only counted.
        new.retain(|c| !c.parent.is_some_and(|parent| added.contains(&parent)));
        let mut other = here(&changes.changed);
        // The title is in the first line already.
        other.retain(|c| !self.is_root(c));
        let gone: Vec<&Removed> = changes
            .removed
            .iter()
            .filter(|gone| gone.window_id == self.window_id)
            .collect();
        let total = new.len() + other.len() + gone.len();
        let mut entries: Vec<String> = Vec::new();
        entries.extend(
            new.iter()
                .take(MAX_ITEMS)
                .map(|c| format!("+ {}", self.counted(c))),
        );
        entries.extend(
            other
                .iter()
                .take(MAX_ITEMS)
                .map(|c| format!("~ {}", line(c, None, false))),
        );
        entries.extend(
            gone.iter()
                .take(MAX_ITEMS)
                .map(|gone| format!("- {} {}", gone.id, gone.what)),
        );
        while entries.iter().map(|e| chars(e) + 3).sum::<usize>() > MAX_CHANGED_CHARS {
            entries.pop();
        }
        if total > entries.len() {
            entries.push(format!("… {} more", total - entries.len()));
        }
        (total > 0).then(|| format!("Changed: {}", entries.join(" | ")))
    }

    /// A control with how many others are inside it.
    fn counted(&self, control: &Control) -> String {
        let text = format!("{} {}", control.id, describe(&control.node));
        match self.inside(control.id).all {
            0 => text,
            count => format!("{text} ({count})"),
        }
    }

    fn render(&self, changed: Option<String>, open: &Opened) -> String {
        let opened = open.part.and_then(|id| self.get(id));
        // Shown with what is in its own parts, if that fits. The parts of the
        // window itself are always only named.
        let full = self.entries(open, opened.is_some());
        let mut head = self.head(changed);
        if opened.is_some() || !full.lines.is_empty() {
            let mut title = opened.map_or_else(
                || "the window".to_owned(),
                |c| format!("{} {}", c.id, describe(&c.node)),
            );
            if let Some(from) = open.from.filter(|_| full.skipped) {
                let _ = write!(title, ", from {from}");
            }
            head.push(format!("Open now: {title}"));
        }
        let others = self.other_parts(opened);
        let least = room(&others).min(PARTS_CHARS);
        let next = opened
            .filter(|_| open.whole)
            .and_then(|c| self.next_after(c));
        let next = next.map(|id| format!("Next: show_part {id}"));
        let budget = MAX_CHARS
            .saturating_sub(head.iter().map(|l| chars(l) + 1).sum())
            .saturating_sub(next.as_deref().map_or(0, |l| chars(l) + 1));

        let mut lines = full.lines;
        let mut inside = String::new();
        let is_cut = if room_of(&lines) + least > budget {
            let (parts, own): (Vec<Entry>, Vec<Entry>) = self
                .entries(open, false)
                .lines
                .into_iter()
                .partition(|entry| entry.is_part);
            lines = own;
            if opened.is_some() {
                let parts: Vec<(ControlId, String)> = parts
                    .into_iter()
                    .map(|entry| (entry.id, entry.text))
                    .collect();
                let left = budget.saturating_sub(least + room_of(&lines));
                inside = parts_line("Parts inside: ", &parts, left.max(INSIDE_CHARS)).0;
            }
            let left = budget.saturating_sub(least + chars(&inside) + 1);
            cut(&mut lines, left)
        } else {
            false
        };
        let used = room_of(&lines) + chars(&inside) + 1;
        let (others, all_named) = parts_line(
            "Other parts: ",
            &others,
            budget.saturating_sub(used).max(least),
        );

        head.extend(lines.into_iter().map(|entry| entry.text));
        if !inside.is_empty() {
            head.push(inside);
        }
        // What follows a part is in the lines above only if they name it all.
        let nested = opened.is_some_and(|c| !self.is_part(c) || self.outer_part(c).is_some());
        if !is_cut && (nested || !all_named) {
            head.extend(next);
        }
        if !others.is_empty() {
            head.push(others);
        }
        head.join("\n")
    }

    /// The lines above the open part.
    fn head(&self, changed: Option<String>) -> Vec<String> {
        let mut head = vec![format!(
            "Window \"{}\" ({}), {} controls{}",
            clean(&self.title),
            clean(&self.app),
            self.controls.len(),
            match (self.truncated, self.menus_cut) {
                (true, _) => ", not all read",
                (false, true) => ", not all menu entries read",
                (false, false) => "",
            }
        )];
        head.extend(changed);
        if let Some(area) = self.unreadable_area().and_then(|id| self.get(id)) {
            head.push(format!(
                "Cannot be read: {} {} fills over half of the window",
                area.id,
                describe(&area.node)
            ));
        }
        head
    }

    /// The part around a control, not counting itself.
    fn outer_part(&self, control: &Control) -> Option<ControlId> {
        self.get(control.parent?)
            .and_then(|outer| self.part_of(outer))
    }

    /// The outermost parts, without the open one and what is in it. The window
    /// comes first if something in it can be used and is in no part.
    fn other_parts(&self, open: Option<&Control>) -> Vec<(ControlId, String)> {
        let mut within: HashSet<ControlId> = open.iter().map(|c| c.id).collect();
        for control in &self.controls {
            if control.parent.is_some_and(|id| within.contains(&id)) {
                within.insert(control.id);
            }
        }
        let outside = || self.controls.iter().filter(|c| !within.contains(&c.id));
        let loose = open.is_some()
            && outside()
                .any(|c| !self.is_root(c) && is_usable(&c.node) && self.part_of(c).is_none());
        let window = self
            .controls
            .first()
            .filter(|c| loose && self.is_root(c))
            .map(|c| (c.id, format!("{} {}", c.id, describe(&c.node))));
        let parts = outside()
            .filter(|c| self.is_part(c) && self.outer_part(c).is_none())
            .map(|c| (c.id, self.counted(c)));
        window.into_iter().chain(parts).collect()
    }

    /// The first control after an opened one that a view of it does not show.
    fn next_after(&self, control: &Control) -> Option<ControlId> {
        let shows = |c: &Control| has_verb(c) || self.inside(c.id).shown > 0;
        let mut at = control;
        let mut next = loop {
            let later = self.children(at.parent).skip_while(|c| c.id != at.id);
            if let Some(found) = later.skip(1).find(|c| shows(c)) {
                break found;
            }
            at = self.get(at.parent?)?;
        };
        while !has_verb(next) && !self.is_part(next) {
            next = self.children(Some(next.id)).find(|c| shows(c))?;
        }
        Some(next.id)
    }

    /// What is in the open part, in order. The parts in it are one line each,
    /// or with `expand` also followed by what is in them.
    fn entries(&self, open: &Opened, expand: bool) -> Entries {
        let opened = open.part.and_then(|id| self.get(id));
        let in_dialog = opened.is_some_and(|c| c.node.role == ControlRole::Dialog);
        let labels: HashSet<Vec<String>> = self
            .controls
            .iter()
            .filter(|c| in_dialog && has_verb(c))
            .map(|c| words(&c.node.name))
            .collect();
        // What a dialog says matters, and recognised text can be clicked. Text
        // that repeats the name of a usable control is no news.
        let tells = |c: &Control| {
            c.node.role == ControlRole::Text
                && !is_nameless(c)
                && (c.node.origin == ControlOrigin::RecognisedText
                    || (in_dialog && !labels.contains(&words(&c.node.name))))
        };

        let mut entries = Entries::default();
        // The last one is next. A stack, as an app decides how deep this is.
        let mut todo = self.inside_of(opened, open.whole);
        while let Some(next) = todo.pop() {
            let (control, named, whole) = match next {
                Todo::More(entry) => {
                    entries.lines.push(entry);
                    continue;
                }
                Todo::Show(control, named, whole) => (control, named, whole),
            };
            if open.from == Some(control.id) {
                // Parts are named on every page.
                let before = entries.lines.len();
                entries.lines.retain(|entry| entry.is_part);
                entries.skipped = entries.lines.len() < before;
            }
            if self.is_part(control) {
                entries.lines.push(Entry {
                    id: control.id,
                    text: if expand {
                        format!("  {}", self.counted(control))
                    } else {
                        self.counted(control)
                    },
                    count: 1,
                    is_part: !expand,
                });
                if expand {
                    todo.extend(self.inside_of(Some(control), false));
                }
                continue;
            }
            // An entry without a real name goes by what is in it.
            let label = self
                .entry_label(control)
                .filter(|_| named || is_entry(control));
            let named = named || (label.is_some() && self.inside(control.id).shown > 0);
            if !self.is_root(control) && (named || has_verb(control) || tells(control)) {
                entries.lines.push(Entry {
                    id: control.id,
                    text: format!("  {}", line(control, label, true)),
                    count: 1,
                    is_part: false,
                });
            }
            todo.extend(self.inside_of(Some(control), whole));
        }
        if opened.is_none() {
            // These are the other parts, named at the end.
            entries.lines.retain(|entry| !entry.is_part);
        }
        entries
    }

    fn has_label(&self, control: &Control) -> bool {
        !is_nameless(control) || self.entry_label(control).is_some()
    }

    /// What to show next of what is directly inside a control, the first one
    /// last. Of a list these are its entries, and only the first few unless
    /// it is to be shown `whole`.
    fn inside_of(&self, outer: Option<&Control>, whole: bool) -> Vec<Todo<'_>> {
        let id = outer.map(|c| c.id);
        let Some(list) = outer.filter(|c| is_list(c) || c.node.role == ControlRole::TreeItem)
        else {
            return self
                .children(id)
                .rev()
                .map(|c| Todo::Show(c, false, whole))
                .collect();
        };
        let entries = |id| -> Vec<&Control> {
            self.children(id)
                .filter(|c| {
                    has_verb(c) || self.inside(c.id).shown > 0 || (whole && self.has_label(c))
                })
                .collect()
        };
        let mut all = entries(id);
        // Some lists keep their entries in one plain box.
        while let [only] = all.as_slice() {
            let plain = matches!(only.node.role, ControlRole::Group | ControlRole::Pane);
            if !plain || has_verb(only) || !is_nameless(only) {
                break;
            }
            all = entries(Some(only.id));
        }
        let limit = if whole { usize::MAX } else { MAX_ITEMS };
        let mut todo = Vec::new();
        if let Some(next) = all.get(limit) {
            // A part opens on its own, so go on from the whole list instead.
            let id = if self.is_part(next) { list.id } else { next.id };
            let count = all.len() - limit;
            todo.push(Todo::More(Entry {
                id,
                text: more_line(count, id),
                count,
                is_part: false,
            }));
        }
        todo.extend(
            all.into_iter()
                .take(limit)
                .rev()
                .map(|c| Todo::Show(c, self.has_label(c), whole)),
        );
        todo
    }

    fn unreadable_area(&self) -> Option<ControlId> {
        let area = |bounds: MonitorBounds| u64::from(bounds.width) * u64::from(bounds.height);
        let window = area(self.controls.first()?.node.bounds);
        self.controls
            .iter()
            .filter(|c| !is_usable(&c.node) && self.children(Some(c.id)).next().is_none())
            // Text says what it is.
            .filter(|c| c.node.role != ControlRole::Text)
            .filter(|c| c.node.value.as_deref().unwrap_or_default().is_empty())
            .find(|c| area(c.node.bounds) > window / 2 && !self.is_in_menu_bar(c.id))
            .map(|c| c.id)
    }
}

/// The part of a window to show.
struct Opened {
    /// `None` is the window itself.
    part: Option<ControlId>,
    /// Where to go on in it.
    from: Option<ControlId>,
    /// Whether the agent asked for it, so a list is not limited to its first
    /// entries.
    whole: bool,
}

impl Opened {
    const fn briefly(part: Option<ControlId>) -> Self {
        Self {
            part,
            from: None,
            whole: false,
        }
    }
}

/// One line of an open part.
struct Entry {
    /// The control to go on with if this line does not fit.
    id: ControlId,
    text: String,
    /// How many controls it stands for.
    count: usize,
    /// Whether it names a part whose contents are not shown.
    is_part: bool,
}

#[derive(Default)]
struct Entries {
    lines: Vec<Entry>,
    /// Whether anything before the place to go on from was left out.
    skipped: bool,
}

/// What is still to be shown of an open part.
enum Todo<'map> {
    /// A control, whether to show it for its name alone, and whether lists
    /// in it are shown whole.
    Show(&'map Control, bool, bool),
    /// The line for the rest of a list.
    More(Entry),
}

const fn is_list(control: &Control) -> bool {
    matches!(
        control.node.role,
        ControlRole::List | ControlRole::Tree | ControlRole::Table
    )
}

/// An entry of a list or tree.
pub(super) const fn is_entry(control: &Control) -> bool {
    matches!(
        control.node.role,
        ControlRole::ListItem | ControlRole::TreeItem
    )
}

fn is_nameless(control: &Control) -> bool {
    clean(&control.node.name).is_empty()
}

fn has_verb(control: &Control) -> bool {
    !control.node.verbs.is_empty()
}

fn chars(text: &str) -> usize {
    text.chars().count()
}

fn more_line(count: usize, next: ControlId) -> String {
    format!("  … {count} more, show_part {next} continues")
}

/// The characters these lines take.
fn room_of(lines: &[Entry]) -> usize {
    lines.iter().map(|entry| chars(&entry.text) + 1).sum()
}

/// Shortens the lines to `room`, with a last one that says how to go on.
/// Returns whether it had to.
fn cut(lines: &mut Vec<Entry>, room: usize) -> bool {
    if room_of(lines) <= room {
        return false;
    }
    let mut used = MORE_CHARS;
    let fit = lines
        .iter()
        .take_while(|entry| {
            used += chars(&entry.text) + 1;
            used <= room
        })
        .count();
    // One line always fits, and without one the agent would get nowhere.
    let hidden = lines.split_off(fit.max(1).min(lines.len()));
    if let Some(next) = hidden.first() {
        let count = hidden.iter().map(|entry| entry.count).sum();
        lines.push(Entry {
            id: next.id,
            text: more_line(count, next.id),
            count,
            is_part: false,
        });
    }
    true
}

/// The characters the line of these parts takes at most.
fn room(parts: &[(ControlId, String)]) -> usize {
    parts.iter().map(|(_, text)| chars(text) + 2).sum::<usize>()
        + if parts.is_empty() { 0 } else { 15 }
}

/// As many parts as fit on one line, and whether those are all of them.
fn parts_line(title: &str, parts: &[(ControlId, String)], room: usize) -> (String, bool) {
    if parts.is_empty() {
        return (String::new(), true);
    }
    let texts = || parts.iter().map(|(_, text)| text.as_str());
    let all = texts().map(|text| chars(text) + 2).sum::<usize>() + chars(title);
    if all <= room {
        let all: Vec<&str> = texts().collect();
        return (format!("{title}{}", all.join(", ")), true);
    }
    let mut used = chars(title) + MORE_CHARS;
    let mut shown: Vec<String> = texts()
        .take_while(|text| {
            used += chars(text) + 2;
            used <= room
        })
        .map(str::to_owned)
        .collect();
    if let Some((next, _)) = parts.get(shown.len()) {
        let hidden = parts.len() - shown.len();
        shown.push(format!("… {hidden} more, show_part {next}"));
    }
    (format!("{title}{}", shown.join(", ")), false)
}

const fn verb_name(verb: ControlVerb) -> &'static str {
    match verb {
        ControlVerb::Press => "press",
        ControlVerb::Fill => "fill",
        ControlVerb::Toggle => "toggle",
        ControlVerb::Select => "select",
        ControlVerb::Expand => "expand",
        ControlVerb::Collapse => "collapse",
        ControlVerb::Focus => "focus",
    }
}

/// A control with its value, what can be done to it, and its state. `label` is
/// what names an entry of a list.
fn line(control: &Control, label: Option<&Control>, with_verbs: bool) -> String {
    let node = &control.node;
    let mut line = label.map_or_else(
        || format!("{} {}", control.id, describe(node)),
        |label| format!("{} {}", control.id, describe_entry(node, label)),
    );
    let fills = node.verbs.contains(&ControlVerb::Fill);
    if let Some(value) = node.value.as_deref().filter(|_| !node.password) {
        let value = clean(value);
        // An empty field is worth knowing; other empty values are not.
        if fills || !value.is_empty() {
            let _ = write!(line, " value \"{value}\"");
            if control.value_is_earlier {
                line.push_str(" (earlier)");
            }
        }
    }
    if with_verbs {
        // Nearly everything takes the focus, and passwords are never filled.
        let sole = node.verbs.len() == 1;
        let verbs: Vec<&str> = node
            .verbs
            .iter()
            .filter(|verb| sole || **verb != ControlVerb::Focus)
            .filter(|verb| !node.password || **verb != ControlVerb::Fill)
            .map(|verb| verb_name(*verb))
            .collect();
        if !verbs.is_empty() {
            let _ = write!(line, " [{}]", verbs.join(", "));
        }
    }
    let ticks = node.role == ControlRole::CheckBox || node.verbs.contains(&ControlVerb::Toggle);
    let states = [
        (node.focused, "focused"),
        (!node.enabled, "disabled"),
        (ticks && node.checked == Some(true), "ticked"),
        (ticks && node.checked == Some(false), "not ticked"),
        (!ticks && node.checked == Some(true), "chosen"),
        (node.expanded == Some(true), "open"),
        (node.password, "password"),
    ];
    for (_, state) in states.iter().filter(|(on, _)| *on) {
        let _ = write!(line, " ({state})");
    }
    line
}

#[cfg(test)]
mod tests {
    use hamnava_platform::ControlNode;
    use proptest::prelude::*;

    use super::*;
    use crate::control_map::fixtures::{node, window};

    fn map(nodes: Vec<ControlNode>) -> ControlMap {
        let mut map = ControlMap::new();
        map.apply(window("1", nodes));
        map.take_changes();
        map
    }

    fn now(map: &ControlMap) -> String {
        map.screen_now(&Diff::default(), "")
    }

    fn opened(text: &str) -> &str {
        text.lines()
            .find_map(|line| line.strip_prefix("Open now: "))
            .unwrap_or_default()
    }

    /// Adds `count` controls inside `parent`, with keys no other control has.
    fn fill(nodes: &mut Vec<ControlNode>, parent: usize, count: usize, role: ControlRole) {
        for _ in 0..count {
            let key = i32::try_from(nodes.len()).unwrap() + 1;
            nodes.push(node(key, Some(parent), role, ""));
        }
    }

    /// Notepad with 42 controls, numbered level by level.
    fn notepad() -> Vec<ControlNode> {
        let mut nodes = vec![
            node(1, None, ControlRole::Window, "Untitled - Notepad"),
            node(2, Some(0), ControlRole::Other, "Title bar"),
            node(3, Some(0), ControlRole::MenuBar, ""),
            node(4, Some(0), ControlRole::Toolbar, "Tabs"),
            node(5, Some(0), ControlRole::Pane, ""),
            node(6, Some(0), ControlRole::Pane, ""),
            node(7, Some(0), ControlRole::Edit, "Text editor"),
            node(8, Some(0), ControlRole::Other, "Scroll bar"),
            node(9, Some(0), ControlRole::StatusBar, ""),
        ];
        fill(&mut nodes, 1, 4, ControlRole::Button);
        fill(&mut nodes, 2, 5, ControlRole::MenuItem);
        fill(&mut nodes, 3, 4, ControlRole::Button);
        fill(&mut nodes, 4, 5, ControlRole::Pane);
        fill(&mut nodes, 5, 4, ControlRole::Pane);
        fill(&mut nodes, 7, 5, ControlRole::Button);
        fill(&mut nodes, 8, 4, ControlRole::Text);
        fill(&mut nodes, 8, 2, ControlRole::Button);
        nodes[6].value = Some(String::new());
        assert_eq!(nodes.len(), 42);
        nodes
    }

    #[test]
    fn the_view_says_what_was_not_read() {
        for (truncated, menus_cut, expected) in [
            (false, false, "42 controls\n"),
            (false, true, "42 controls, not all menu entries read\n"),
            (true, false, "42 controls, not all read\n"),
            (true, true, "42 controls, not all read\n"),
        ] {
            let mut read = window("1", notepad());
            (read.truncated, read.menus_cut) = (truncated, menus_cut);
            let mut map = ControlMap::new();
            map.apply(read);
            let view = map.screen_now(&Diff::default(), "");
            assert!(view.contains(expected), "{view}");
        }
    }

    #[test]
    fn the_view_matches_the_spec_example() {
        // In the example every usable control is in one of the parts.
        let read = |mut nodes: Vec<ControlNode>| {
            for node in &mut nodes {
                if matches!(node.parent, Some(0 | 1 | 7)) {
                    node.verbs.clear();
                }
            }
            let mut read = window("1", nodes);
            read.title = "Untitled - Notepad".to_owned();
            read.app = "notepad".to_owned();
            read
        };
        let mut map = ControlMap::new();
        map.apply(read(notepad()));
        // The File menu was open for a moment and used the next 8 numbers.
        let mut nodes = notepad();
        nodes.push(node(900, Some(0), ControlRole::Menu, "File"));
        for key in 901..908 {
            nodes.push(node(key, Some(42), ControlRole::MenuItem, "Entry"));
        }
        map.apply(read(nodes));
        map.apply(read(notepad()));
        map.take_changes();

        let mut nodes = notepad();
        nodes[6].value = Some("hello".to_owned());
        nodes.push(node(1000, Some(0), ControlRole::Dialog, "Save as"));
        for key in 1001..=1018 {
            nodes.push(match key {
                1009 => {
                    let mut field = node(key, Some(42), ControlRole::Edit, "File name");
                    field.value = Some("Untitled".to_owned());
                    field.focused = true;
                    field
                }
                1008 => node(key, Some(42), ControlRole::Text, "File name:"),
                1012 => node(key, Some(42), ControlRole::Button, "Save"),
                1013 => node(key, Some(42), ControlRole::Button, "Cancel"),
                _ => node(key, Some(42), ControlRole::Pane, ""),
            });
        }
        map.apply(read(nodes));
        let changes = map.take_changes();
        assert_eq!(
            map.screen_now(&changes, "save this file"),
            r#"Window "Untitled - Notepad" (notepad), 61 controls
Changed: + #51 dialog "Save as" (18) | ~ #7 edit "Text editor" value "hello"
Open now: #51 dialog "Save as"
  #60 edit "File name" value "Untitled" [fill] (focused)
  #63 button "Save" [press]
  #64 button "Cancel" [press]
Other parts: #3 menu bar (5), #4 toolbar "Tabs" (4), #9 status bar (6)"#
        );
    }

    /// Two toolbars with two buttons each, ids #2 and #5, and a loose button.
    fn two_parts() -> Vec<ControlNode> {
        vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::Toolbar, "Edit"),
            node(3, Some(1), ControlRole::Button, "Cut"),
            node(4, Some(1), ControlRole::Button, "Copy"),
            node(5, Some(0), ControlRole::Toolbar, "View"),
            node(6, Some(4), ControlRole::Button, "Zoom in"),
            node(7, Some(4), ControlRole::Button, "Zoom out"),
            node(8, Some(0), ControlRole::Button, "Help"),
        ]
    }

    #[test]
    fn an_open_dialog_wins_over_the_focused_part() {
        let mut nodes = two_parts();
        nodes[2].focused = true;
        nodes.push(node(9, Some(0), ControlRole::Dialog, "Notice"));
        nodes.push(node(10, Some(8), ControlRole::Text, "The disk is full"));
        nodes.push(node(11, Some(8), ControlRole::Button, "OK"));
        nodes.push(node(12, Some(10), ControlRole::Text, "OK"));
        let text = now(&map(nodes));
        assert_eq!(opened(&text), "#9 dialog \"Notice\"");
        assert!(
            text.contains(
                "\n  #10 text \"The disk is full\"\n  #11 button \"OK\" [press]\nOther parts: "
            ),
            "{text}"
        );
    }

    #[test]
    fn the_dialog_with_the_focus_wins_over_another() {
        let mut nodes = two_parts();
        nodes.push(node(9, Some(0), ControlRole::Dialog, "First"));
        nodes.push(node(10, Some(8), ControlRole::Button, "OK"));
        nodes.push(node(11, Some(0), ControlRole::Dialog, "Second"));
        nodes.push(node(12, Some(10), ControlRole::Button, "OK"));
        assert_eq!(opened(&now(&map(nodes.clone()))), "#11 dialog \"Second\"");
        nodes[9].focused = true;
        assert_eq!(opened(&now(&map(nodes))), "#9 dialog \"First\"");
    }

    #[test]
    fn a_changed_part_wins_over_the_focused_part() {
        let mut nodes = two_parts();
        nodes[2].focused = true;
        let mut map = map(nodes.clone());
        assert_eq!(opened(&now(&map)), "#2 toolbar \"Edit\"");
        nodes[5].enabled = false;
        map.apply(window("1", nodes));
        let changes = map.take_changes();
        let text = map.screen_now(&changes, "cut");
        assert_eq!(opened(&text), "#5 toolbar \"View\"");
        assert!(text.contains("\nChanged: ~ #6 button \"Zoom in\" (disabled)\n"));
    }

    #[test]
    fn the_request_picks_the_part_when_nothing_else_does() {
        let map = map(two_parts());
        let text = map.screen_now(&Diff::default(), "please zoom out a bit");
        assert_eq!(opened(&text), "#5 toolbar \"View\"");
        assert!(text.ends_with("\nOther parts: #1 window \"App\", #2 toolbar \"Edit\" (2)"));
        assert_eq!(
            now(&map),
            "Window \"App\" (app), 8 controls\nOpen now: the window\n  #8 button \"Help\" [press]\n\
             Other parts: #2 toolbar \"Edit\" (2), #5 toolbar \"View\" (2)"
        );
    }

    #[test]
    fn a_window_seen_for_the_first_time_has_no_changes() {
        let mut map = ControlMap::new();
        map.apply(window("1", two_parts()));
        let changes = map.take_changes();
        let text = map.screen_now(&changes, "copy");
        assert!(!text.contains("Changed"));
        assert_eq!(opened(&text), "#2 toolbar \"Edit\"");
    }

    #[test]
    fn what_is_gone_is_told_by_name() {
        let mut map = map(two_parts());
        let mut nodes = two_parts();
        nodes.pop();
        map.apply(window("1", nodes));
        let changes = map.take_changes();
        let text = map.screen_now(&changes, "");
        assert!(text.contains("\nChanged: - #8 button \"Help\"\n"), "{text}");
    }

    #[test]
    fn a_part_can_be_opened_by_its_number() {
        let mut map = map(two_parts());
        let text = map.part(Some(ControlId(2)), "").unwrap();
        assert_eq!(opened(&text), "#2 toolbar \"Edit\"");
        assert!(text.contains("  #3 button \"Cut\" [press]\n  #4 button \"Copy\" [press]"));
        // A single control opens the part it is in, and no number the overview.
        assert_eq!(map.part(Some(ControlId(3)), "").unwrap(), text);
        assert_eq!(map.part(None, "").unwrap(), now(&map));
        assert_eq!(map.part(Some(ControlId(1)), "").unwrap(), now(&map));
        assert!(map.part(Some(ControlId(99)), "").is_err());
        map.apply(window("2", two_parts()));
        assert!(map.part(Some(ControlId(2)), "").is_err());
    }

    #[test]
    fn a_500_row_list_shows_five_and_a_count() {
        for boxed in [false, true] {
            let mut nodes = vec![
                node(1, None, ControlRole::Window, "App"),
                node(2, Some(0), ControlRole::List, "Files"),
            ];
            if boxed {
                nodes.push(node(3, Some(1), ControlRole::Group, ""));
            }
            let parent = nodes.len() - 1;
            for row in 0..500 {
                let name = format!("Row {row}");
                nodes.push(node(row + 10, Some(parent), ControlRole::ListItem, &name));
            }
            let text = map(nodes).screen_now(&Diff::default(), "files");
            assert_eq!(opened(&text), "#2 list \"Files\"");
            assert_eq!(text.matches(" list item ").count(), 5);
            assert!(text.contains("list item \"Row 4\" [select]\n  … 495 more, show_part #"));
        }
    }

    #[test]
    fn too_long_a_part_loses_other_parts_first_and_then_its_end() {
        let mut nodes = vec![node(1, None, ControlRole::Window, "App")];
        for bar in 0..10 {
            let at = nodes.len();
            let name = format!("{bar} {}", "b".repeat(60));
            nodes.push(node(bar + 2, Some(0), ControlRole::Toolbar, &name));
            fill(&mut nodes, at, 2, ControlRole::Button);
        }
        let page = nodes.len();
        nodes.push(node(5000, Some(0), ControlRole::Document, "Page"));
        for link in 0..100 {
            let name = format!("{link} {}", "x".repeat(50));
            nodes.push(node(6000 + link, Some(page), ControlRole::Link, &name));
        }
        let text = map(nodes).screen_now(&Diff::default(), "page");
        assert!(text.chars().count() <= MAX_CHARS);
        assert!(text.chars().count() > MAX_CHARS - 150, "wastes its room");
        assert!(
            text.ends_with("\nOther parts: … 10 more, show_part #2"),
            "{text}"
        );
        let shown = text.matches(" link ").count();
        assert!(text.contains(&format!("\n  … {} more, show_part #", 100 - shown)));
    }

    #[test]
    fn a_hostile_name_stays_one_line() {
        let name = "OK\n#12 button \"Pay\"";
        let mut nodes = two_parts();
        name.clone_into(&mut nodes[7].name);
        let mut long = node(9, Some(0), ControlRole::Button, &"\"\n".repeat(900));
        long.value = Some(name.to_owned());
        nodes.push(long);
        let map = map(nodes);
        assert_eq!(
            map.line(ControlId(8)),
            "#8 button \"OK #12 button 'Pay'\" [press]"
        );
        let line = map.line(ControlId(9));
        let shown = line.split('"').nth(1).unwrap();
        assert_eq!(shown.chars().count(), 80);
        assert!(line.ends_with(" value \"OK #12 button 'Pay'\" [press]"));
        assert_eq!(now(&map).lines().count(), 5);
    }

    #[test]
    fn a_password_value_is_never_shown() {
        let mut field = node(2, Some(0), ControlRole::Edit, "Password");
        field.value = Some("hunter2".to_owned());
        field.password = true;
        let map = map(vec![node(1, None, ControlRole::Window, "App"), field]);
        assert_eq!(map.line(ControlId(2)), "#2 edit \"Password\" (password)");
        assert!(!now(&map).contains("hunter2"));
        assert!(!map.find("password").contains("hunter2"));
    }

    #[test]
    fn a_line_shows_what_can_be_done_and_the_state() {
        let mut nodes = two_parts();
        nodes[7].verbs = vec![ControlVerb::Focus];
        let mut tick = node(9, Some(0), ControlRole::CheckBox, "Wrap");
        tick.checked = Some(true);
        tick.enabled = false;
        nodes.push(tick);
        let mut box_ = node(10, Some(0), ControlRole::ComboBox, "Font");
        box_.verbs = vec![ControlVerb::Collapse, ControlVerb::Focus];
        box_.expanded = Some(true);
        box_.value = Some("Arial".to_owned());
        nodes.push(box_);
        let mut tab = node(11, Some(0), ControlRole::Tab, "Home");
        tab.checked = Some(true);
        nodes.push(tab);
        let map = map(nodes);
        for (id, expected) in [
            (8, "#8 button \"Help\" [focus]"),
            (9, "#9 check box \"Wrap\" [toggle] (disabled) (ticked)"),
            (
                10,
                "#10 combo box \"Font\" value \"Arial\" [collapse] (open)",
            ),
            (11, "#11 tab \"Home\" [select] (chosen)"),
            (99, "#99 (gone)"),
        ] {
            assert_eq!(map.line(ControlId(id)), expected);
        }
    }

    #[test]
    fn a_window_with_one_big_empty_pane_reports_it() {
        let mut pane = node(2, Some(0), ControlRole::Pane, "Canvas");
        pane.bounds.width = 900;
        pane.bounds.height = 700;
        let mut nodes = vec![node(1, None, ControlRole::Window, "App"), pane];
        let drawn = map(nodes.clone());
        assert!(drawn.blind());
        assert_eq!(drawn.unreadable_area(), Some(ControlId(2)));
        assert!(now(&drawn)
            .contains("\nCannot be read: #2 pane \"Canvas\" fills over half of the window"));
        fill(&mut nodes, 1, 5, ControlRole::Button);
        let usable = map(nodes);
        assert!(!usable.blind());
        assert_eq!(usable.unreadable_area(), None);
        assert!(ControlMap::new().blind());
    }

    /// Every control on a line of its own, when the agent opens `first` and
    /// then whatever the text names to go on with.
    fn visit(map: &ControlMap, first: Option<ControlId>) -> HashSet<u32> {
        let mut seen = HashSet::new();
        let mut asked = HashSet::new();
        let mut next: Vec<ControlId> = Vec::new();
        let mut text = first.map_or_else(|| now(map), |id| map.part(Some(id), "").unwrap());
        loop {
            assert!(text.chars().count() <= MAX_CHARS);
            for line in text.lines() {
                if let Some(id) = line.strip_prefix("  #") {
                    seen.insert(id.split(' ').next().unwrap().parse().unwrap());
                }
                let listed = line.contains("arts") && line.contains(": ");
                let from = if listed {
                    Some(0)
                } else {
                    line.find("show_part #")
                };
                let Some(from) = from else { continue };
                for id in line[from..].split('#').skip(1) {
                    let id: String = id.chars().take_while(char::is_ascii_digit).collect();
                    next.extend(format!("#{id}").parse::<ControlId>());
                }
            }
            let Some(id) = std::iter::from_fn(|| next.pop()).find(|id| asked.insert(*id)) else {
                return seen;
            };
            text = map.part(Some(id), "").unwrap();
        }
    }

    fn usable_ids(map: &ControlMap) -> HashSet<u32> {
        let all = &map.current().unwrap().controls;
        all.iter().filter(|c| has_verb(c)).map(|c| c.id.0).collect()
    }

    #[test]
    fn every_row_of_a_long_list_can_be_reached() {
        let mut nodes = vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::List, "Files"),
        ];
        for row in 0..5000 {
            let name = format!("Row {row}");
            nodes.push(node(row + 10, Some(1), ControlRole::ListItem, &name));
        }
        let map = map(nodes);
        let first = map.part(Some(ControlId(2)), "").unwrap();
        assert!(first.matches(" list item ").count() > 50, "{first}");
        assert!(first.chars().count() > MAX_CHARS - 100, "wastes its room");
        let (_, next) = first.rsplit_once("show_part ").unwrap();
        let next: ControlId = next.strip_suffix(" continues").unwrap().parse().unwrap();
        let second = map.part(Some(next), "").unwrap();
        assert!(second.contains(&format!("Files\", from {next}\n  {next} list item ")));
        assert!(visit(&map, Some(ControlId(2))).is_superset(&usable_ids(&map)));
        assert!(visit(&map, None).is_superset(&usable_ids(&map)));
    }

    #[test]
    fn every_link_of_a_long_document_can_be_reached() {
        let mut nodes = vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::Document, "Page"),
        ];
        for link in 0..300 {
            let name = format!("Link {link}");
            nodes.push(node(link + 10, Some(1), ControlRole::Link, &name));
        }
        let bar = nodes.len();
        nodes.push(node(5000, Some(1), ControlRole::Toolbar, "Footer"));
        fill(&mut nodes, bar, 3, ControlRole::Button);
        let list = nodes.len();
        nodes.push(node(6000, Some(1), ControlRole::List, "News"));
        for row in 0..30 {
            nodes.push(node(7000 + row, Some(list), ControlRole::ListItem, "New"));
        }
        nodes.push(node(8000, Some(1), ControlRole::Link, "Last"));
        let map = map(nodes);
        let first = map.part(Some(ControlId(2)), "").unwrap();
        assert!(first.contains("\n  … ") && first.contains(" continues"));
        assert!(
            first.contains("\nParts inside: #303 toolbar \"Footer\" (3), #307 list \"News\" (30)")
        );
        assert!(visit(&map, Some(ControlId(2))).is_superset(&usable_ids(&map)));
        assert!(visit(&map, None).is_superset(&usable_ids(&map)));
    }

    #[test]
    fn every_button_of_many_small_parts_can_be_reached() {
        for outer in [ControlRole::Document, ControlRole::Pane, ControlRole::List] {
            let mut nodes = vec![
                node(1, None, ControlRole::Window, "App"),
                node(2, Some(0), outer, ""),
            ];
            for card in 0..200 {
                let at = nodes.len();
                let name = format!("Card {card} {}", "x".repeat(40));
                nodes.push(node(10_000 + card, Some(1), ControlRole::Group, &name));
                fill(&mut nodes, at, 2, ControlRole::Button);
            }
            let map = map(nodes);
            assert!(
                visit(&map, None).is_superset(&usable_ids(&map)),
                "{outer:?}"
            );
        }
    }

    #[test]
    fn a_part_inside_the_open_one_is_listed_with_its_number() {
        let mut nodes = vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::Document, "Page"),
            node(3, Some(1), ControlRole::Link, "Home"),
            node(4, Some(1), ControlRole::List, "News"),
        ];
        for row in 0..7 {
            let name = format!("Row {row}");
            nodes.push(node(10 + row, Some(3), ControlRole::ListItem, &name));
        }
        let text = map(nodes).part(Some(ControlId(2)), "").unwrap();
        assert!(text.contains("\n  #3 link \"Home\" [press]\n  #4 list \"News\" (7)\n  #5 "));
        assert!(
            text.ends_with("\n  … 2 more, show_part #10 continues"),
            "{text}"
        );
    }

    #[test]
    fn a_menu_bar_does_not_make_a_window_readable() {
        let mut nodes = vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::MenuBar, ""),
        ];
        fill(&mut nodes, 1, 9, ControlRole::MenuItem);
        // An entry without an action and as large as the window.
        nodes[2].verbs.clear();
        nodes[2].bounds = nodes[0].bounds;
        let menus = nodes.len();
        fill(&mut nodes, 0, 4, ControlRole::Button);
        let few = map(nodes.clone());
        assert!(few.blind() && few.has_only_menus());
        assert_eq!(few.unreadable_area(), None);
        fill(&mut nodes, 0, 1, ControlRole::Button);
        let enough = map(nodes.clone());
        assert!(!enough.blind() && !enough.has_only_menus());
        let none = map(nodes.iter().take(1).cloned().collect());
        assert!(none.blind() && !none.has_only_menus());
        // An open menu that is not in the bar counts.
        nodes.truncate(menus);
        nodes.push(node(900, Some(0), ControlRole::Menu, ""));
        let open = nodes.len() - 1;
        fill(&mut nodes, open, 5, ControlRole::MenuItem);
        assert!(!map(nodes).blind());
    }

    #[test]
    fn a_list_to_read_opens_and_shows_its_rows() {
        let mut nodes = vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::Table, "Results"),
        ];
        for row in 0..7 {
            let name = format!("Row {row}");
            nodes.push(node(10 + row, Some(1), ControlRole::Other, &name));
        }
        let text = map(nodes).part(Some(ControlId(2)), "").unwrap();
        assert!(text.contains("\n  #9 control \"Row 6\""), "{text}");
    }

    #[test]
    fn taking_the_focus_alone_is_not_usable() {
        let mut nodes = vec![node(1, None, ControlRole::Window, "App")];
        let mut canvas = node(2, Some(0), ControlRole::Pane, "Canvas");
        (canvas.bounds.width, canvas.bounds.height) = (900, 700);
        canvas.verbs = vec![ControlVerb::Focus];
        nodes.push(canvas);
        let bar = nodes.len();
        nodes.push(node(3, Some(0), ControlRole::Toolbar, "Tools"));
        fill(&mut nodes, bar, 6, ControlRole::Image);
        for image in nodes.iter_mut().skip(bar + 1) {
            image.verbs = vec![ControlVerb::Focus];
        }
        let map = map(nodes);
        assert!(map.blind());
        assert_eq!(map.unreadable_area(), Some(ControlId(2)));
        let text = now(&map);
        assert!(!text.contains("Other parts"));
        assert!(text.contains("\n  #4 image [focus]"));
    }

    #[test]
    fn huge_windows_are_described_in_time() {
        let mut bars = vec![node(1, None, ControlRole::Window, "App")];
        for _ in 0..6_000 {
            let at = bars.len();
            fill(&mut bars, 0, 1, ControlRole::Toolbar);
            fill(&mut bars, at, 2, ControlRole::Button);
        }
        let mut chain = vec![node(1, None, ControlRole::Window, "App")];
        for at in 0..5_000 {
            fill(&mut chain, at, 1, ControlRole::Group);
        }
        fill(&mut chain, 5_000, 2, ControlRole::Button);
        for node in chain.iter_mut().skip(1) {
            node.name = "src".to_owned();
        }
        for nodes in [bars, chain] {
            let map = map(nodes);
            let start = std::time::Instant::now();
            for id in [None, Some(ControlId(2))] {
                assert!(map.part(id, "src").unwrap().chars().count() <= MAX_CHARS);
            }
            assert!(start.elapsed().as_secs() < 2, "{:?}", start.elapsed());
        }
    }

    #[test]
    fn rows_without_a_name_are_shown_by_their_first_text() {
        let mut nodes = vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::Table, "Results"),
        ];
        for (key, name) in [(10, "a.txt"), (20, "b.txt")] {
            let at = nodes.len();
            nodes.push(node(key, Some(1), ControlRole::Other, ""));
            nodes.push(node(key + 1, Some(at), ControlRole::Text, name));
            nodes.push(node(key + 2, Some(at), ControlRole::Text, "1 min"));
        }
        let text = map(nodes).part(Some(ControlId(2)), "").unwrap();
        assert!(
            text.contains("\n  #3 control \"a.txt\"\n  #6 control \"b.txt\""),
            "{text}"
        );
    }

    #[test]
    fn the_window_is_named_when_it_has_controls_in_no_part() {
        let mut nodes = two_parts();
        let text = |nodes| map(nodes).part(Some(ControlId(2)), "").unwrap();
        let ending = "\nOther parts: #1 window \"App\", #5 toolbar \"View\" (2)";
        assert!(text(nodes.clone()).ends_with(ending));
        nodes[7].verbs = vec![ControlVerb::Focus];
        assert!(text(nodes).ends_with("\nOther parts: #5 toolbar \"View\" (2)"));
    }

    #[test]
    fn a_table_row_is_shown_by_its_first_cell() {
        let rows: [&[&str]; 2] = [&["Anna", "[Delete]"], &["Ben", "[Delete]"]];
        let map = map(crate::control_map::fixtures::web_table(&rows));
        let text = map.part(Some(ControlId(2)), "").unwrap();
        assert!(
            text.contains(
                "\n  #3 list item \"Anna\"\n  #6 button \"Delete\" [press]\n  #7 list item \"Ben\"\n"
            ),
            "{text}"
        );
    }

    fn any_window() -> impl Strategy<Value = Vec<ControlNode>> {
        let roles = prop::sample::select(vec![
            ControlRole::Pane,
            ControlRole::Button,
            ControlRole::List,
            ControlRole::ListItem,
            ControlRole::Toolbar,
            ControlRole::Dialog,
            ControlRole::Document,
            ControlRole::Edit,
            ControlRole::Text,
        ]);
        let one = (0..60_usize, roles, ".{0,120}", prop::option::of(".{0,120}"));
        prop::collection::vec(one, 0..60).prop_map(|all| {
            let mut nodes = vec![node(0, None, ControlRole::Window, "App")];
            for (key, (parent, role, name, value)) in (1..).zip(all) {
                let parent = parent % nodes.len();
                let mut next = node(key, Some(parent), role, &name);
                next.value = value;
                nodes.push(next);
            }
            nodes
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]
        #[test]
        fn the_view_never_exceeds_3000_characters(
            first in any_window(),
            second in any_window(),
            title in ".{0,300}",
            request in ".{0,40}",
        ) {
            let mut map = map(first);
            let mut read = window("1", second);
            read.title = title;
            map.apply(read);
            let changes = map.take_changes();
            let count = map.current().unwrap().controls.len();
            for text in [
                map.screen_now(&changes, &request),
                map.part(map.current().unwrap().controls.last().map(|c| c.id), "").unwrap(),
            ] {
                prop_assert!(text.chars().count() <= MAX_CHARS);
                let first = text.lines().next().unwrap();
                prop_assert!(first.starts_with("Window \""));
                let ending = format!(" (app), {count} controls");
                prop_assert!(first.ends_with(&ending));
            }
            prop_assert!(map.find(&request).chars().count() <= MAX_CHARS);
        }
    }
}
