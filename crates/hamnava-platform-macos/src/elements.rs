//! Accessible-name lookups so `click_on` and Ask cues land on real controls.
//! Reads control names and bounds of the external foreground window only, on
//! demand; nothing is cached or stored, and logs carry counts, never names.
use hamnava_platform::MonitorBounds;

/// Words naming a control's role rather than the control itself.
const ROLE_WORDS: [&str; 16] = [
    "a", "an", "the", "button", "btn", "box", "field", "input", "link", "tab", "icon", "menu",
    "item", "checkbox", "option", "entry",
];

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn center(bounds: MonitorBounds) -> (i64, i64) {
    (
        i64::from(bounds.x) + i64::from(bounds.width) / 2,
        i64::from(bounds.y) + i64::from(bounds.height) / 2,
    )
}

fn contains(outer: MonitorBounds, (x, y): (i64, i64)) -> bool {
    let (left, top) = (i64::from(outer.x), i64::from(outer.y));
    (left..left + i64::from(outer.width)).contains(&x)
        && (top..top + i64::from(outer.height)).contains(&y)
}

/// The single best name match. Every meaningful description word must be a
/// word of the name, and fewer extra words rank higher. Two different
/// controls tied for best are no match, so vision decides instead of a guess.
fn best_match(
    description: &str,
    candidates: impl IntoIterator<Item = (String, MonitorBounds)>,
) -> Option<MonitorBounds> {
    let wanted: Vec<String> = words(description)
        .into_iter()
        .filter(|word| !ROLE_WORDS.contains(&word.as_str()))
        .collect();
    if wanted.is_empty() {
        return None;
    }
    let mut best: Option<(usize, MonitorBounds)> = None;
    let mut tied = false;
    for (name, bounds) in candidates {
        let have = words(&name);
        if bounds.width == 0 || bounds.height == 0 || !wanted.iter().all(|w| have.contains(w)) {
            continue;
        }
        let extra = have.len().saturating_sub(wanted.len());
        match best {
            Some((score, _)) if extra > score => {}
            Some((score, kept)) if extra == score => {
                // A link wrapping its own label is one target, not a tie.
                if contains(kept, center(bounds)) || contains(bounds, center(kept)) {
                    if u64::from(bounds.width) * u64::from(bounds.height)
                        < u64::from(kept.width) * u64::from(kept.height)
                    {
                        best = Some((score, bounds));
                    }
                } else {
                    tied = true;
                }
            }
            _ => {
                best = Some((extra, bounds));
                tied = false;
            }
        }
    }
    best.filter(|_| !tied).map(|(_, bounds)| bounds)
}

#[cfg(target_os = "macos")]
pub use native::{element_at, find_element};

#[cfg(target_os = "macos")]
mod native {
    use std::collections::VecDeque;
    use std::time::{Duration, Instant};

    use accessibility_sys::kAXFocusedWindowAttribute;
    use hamnava_platform::{MonitorBounds, PlatformError};

    use crate::ax::{frontmost, require_permission, within, Element};
    use crate::frame::Frame;
    use crate::geometry::{displays, rect_to_bounds, to_points, Display};
    use crate::windows_list::on_screen;

    /// Bounds how much of a huge window one lookup reads.
    const MAX_NODES: usize = 2000;

    /// Controls a user would click or type into. Named regions are left out:
    /// the centre of one is not a target.
    const INTERACTIVE: [&str; 16] = [
        "AXButton",
        "AXCell",
        "AXCheckBox",
        "AXColorWell",
        "AXComboBox",
        "AXDisclosureTriangle",
        "AXIncrementor",
        "AXLink",
        "AXMenuButton",
        "AXMenuItem",
        "AXPopUpButton",
        "AXRadioButton",
        "AXRow",
        "AXSlider",
        "AXTextArea",
        "AXTextField",
    ];

    // One query at a time: a slow app makes later lookups skip to vision
    // instead of piling up blocked threads.
    static QUERY: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

    async fn query(
        budget: Duration,
        job: impl FnOnce(Instant) -> Result<Option<MonitorBounds>, PlatformError> + Send + 'static,
    ) -> Result<Option<MonitorBounds>, PlatformError> {
        require_permission()?;
        let Ok(permit) = QUERY.try_acquire() else {
            tracing::debug!("accessibility busy with an earlier lookup; skipped");
            return Ok(None);
        };
        let deadline = within(budget);
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            job(deadline)
        })
        .await
        .map_err(|_| PlatformError::Unavailable("accessibility worker failed".into()))?
    }

    fn bounds(displays: &[Display], frame: Frame) -> Option<MonitorBounds> {
        rect_to_bounds(displays, frame.x, frame.y, frame.w, frame.h)
    }

    fn find(description: &str, deadline: Instant) -> Result<Option<MonitorBounds>, PlatformError> {
        let Some((_, app)) = frontmost(deadline)? else {
            tracing::info!("accessibility lookup skipped: Hamnava is in front");
            return Ok(None);
        };
        let Some(window) = app.element(kAXFocusedWindowAttribute)? else {
            return Ok(None);
        };
        let Some(visible) = window.frame()? else {
            return Ok(None);
        };
        let displays = displays()?;
        let mut candidates = Vec::new();
        let mut visited = 0;
        // Breadth first, so a cut-off walk still saw the window's own controls.
        let mut queue = VecDeque::from([(window, visible)]);
        while let Some((element, mut visible)) = queue.pop_front() {
            if visited == MAX_NODES || element.expired() {
                break;
            }
            visited += 1;
            let Ok(node) = element.node() else {
                continue;
            };
            let role = node.role.as_deref().unwrap_or_default();
            if let Some(frame) = node.frame {
                let (x, y) = frame.center();
                if INTERACTIVE.contains(&role) && visible.contains(x, y) {
                    if let Some(bounds) = bounds(&displays, frame) {
                        let names = [node.title, node.description].into_iter().flatten();
                        candidates.extend(names.map(|name| (name, bounds)));
                    }
                }
                // What is scrolled out of sight can't be clicked.
                if role == "AXScrollArea" {
                    visible = visible.intersect(&frame);
                }
            }
            let room = MAX_NODES.saturating_sub(visited + queue.len());
            queue.extend(
                node.children
                    .into_iter()
                    .take(room)
                    .map(|child| (child, visible)),
            );
        }
        let total = candidates.len();
        // With mixed scales a pixel can belong to two displays, and the caller
        // would click the wrong one: leave those to vision.
        let found = super::best_match(description, candidates).filter(|found| {
            let middle = |start: i32, size: u32| {
                start.saturating_add(i32::try_from(size / 2).unwrap_or(i32::MAX))
            };
            let (x, y) = (middle(found.x, found.width), middle(found.y, found.height));
            to_points(&displays, x, y).is_some()
        });
        tracing::info!(
            visited,
            candidates = total,
            matched = found.is_some(),
            "accessibility read the foreground window"
        );
        Ok(found)
    }

    /// Asks the app that owns the front window there, so Hamnava's own
    /// overlays above it do not get in the way.
    fn at(x: i32, y: i32, deadline: Instant) -> Result<Option<MonitorBounds>, PlatformError> {
        let displays = displays()?;
        let Some((x, y)) = to_points(&displays, x, y) else {
            return Ok(None);
        };
        let Some(window) = on_screen()?
            .into_iter()
            .find(|window| window.frame.contains(x, y))
        else {
            return Ok(None);
        };
        let Some(element) = Element::application(window.pid, deadline)?.at(x, y)? else {
            return Ok(None);
        };
        Ok(element.frame()?.and_then(|frame| bounds(&displays, frame)))
    }

    /// The control of the foreground window that `description` names.
    pub async fn find_element(description: &str) -> Result<Option<MonitorBounds>, PlatformError> {
        let description = description.to_owned();
        query(Duration::from_millis(1500), move |deadline| {
            find(&description, deadline)
        })
        .await
    }

    /// The control under a physical pixel, whichever app is in front.
    pub async fn element_at(x: i32, y: i32) -> Result<Option<MonitorBounds>, PlatformError> {
        // The caller gives up after 250 ms.
        query(Duration::from_millis(250), move |deadline| {
            at(x, y, deadline)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, width: u32, height: u32) -> MonitorBounds {
        MonitorBounds {
            x,
            y,
            width,
            height,
        }
    }

    fn found(description: &str, names: &[(&str, MonitorBounds)]) -> Option<MonitorBounds> {
        best_match(
            description,
            names
                .iter()
                .map(|(name, bounds)| ((*name).to_owned(), *bounds)),
        )
    }

    #[test]
    fn role_words_are_ignored_and_the_closest_name_wins() {
        let save = rect(10, 10, 40, 20);
        let names = [
            ("Save as…", rect(60, 10, 40, 20)),
            ("Save", save),
            ("Open", rect(0, 0, 9, 9)),
        ];
        assert_eq!(found("Save button", &names), Some(save));
        assert_eq!(found("the search box", &[("Search", save)]), Some(save));
    }

    #[test]
    fn ambiguity_role_only_or_empty_bounds_is_no_match() {
        let names = [
            ("Close", rect(0, 0, 10, 10)),
            ("Close", rect(100, 0, 10, 10)),
        ];
        assert_eq!(found("Close button", &names), None);
        assert_eq!(found("button", &[("Button", rect(0, 0, 10, 10))]), None);
        assert_eq!(found("Save", &[("Save", rect(0, 0, 0, 10))]), None);
        assert_eq!(found("Save", &[("Open", rect(0, 0, 10, 10))]), None);
    }

    #[test]
    fn a_wrapper_and_its_own_label_are_one_target() {
        let inner = rect(12, 12, 30, 10);
        let names = [("Docs", rect(10, 10, 40, 20)), ("Docs", inner)];
        assert_eq!(found("Docs link", &names), Some(inner));
    }
}
