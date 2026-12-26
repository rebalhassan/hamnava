//! Pointing markers in a streamed chat reply, such as `[point 0.42,0.31 "biceps"]`.
//!
//! The model writes one right before the sentence it belongs to. They are cut
//! out of the text (so they are never shown, spoken or kept in history) and
//! become shapes the overlay draws while that sentence is spoken.

use hamnava_agent::ShapeKind;
use hamnava_platform::MonitorBounds;

use crate::DrawShape;

/// Longest a marker may be; a longer bracket is ordinary text.
const MAX_MARK_CHARS: usize = 300;

/// One parsed marker: points are 0-1 fractions of the image the model saw.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    /// What to draw.
    pub kind: ShapeKind,
    /// `(x, y)` fractions of the image, top-left origin.
    pub points: Vec<(f64, f64)>,
    /// Optional caption; may be empty.
    pub label: String,
}

/// A piece of the filtered stream, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Piece {
    /// Visible text.
    Text(String),
    /// A marker that was cut out of the text.
    Mark(Mark),
}

/// Incremental filter: feed deltas, get text with markers removed.
///
/// A `[` that could still start a marker is held back until it closes or
/// clearly isn't one, so a marker split across deltas is never shown.
///
/// # Examples
/// ```
/// use hamnava_core::{MarkFilter, Piece};
/// let mut filter = MarkFilter::default();
/// let mut pieces = filter.push("Here [point 0.5,");
/// pieces.extend(filter.push("0.25 \"biceps\"] is it."));
/// pieces.extend(filter.finish());
/// let text: String = pieces.iter().filter_map(|p| match p {
///     Piece::Text(t) => Some(t.as_str()),
///     Piece::Mark(_) => None,
/// }).collect();
/// assert_eq!(text, "Here is it.");
/// ```
#[derive(Debug, Default)]
pub struct MarkFilter {
    held: String,
    /// Drop one space after a marker, so `word [point ..] word` keeps one space.
    skip_space: bool,
}

const KINDS: [(&str, ShapeKind); 8] = [
    ("spotlight", ShapeKind::Spotlight),
    ("point", ShapeKind::Point),
    ("click", ShapeKind::Click),
    ("underline", ShapeKind::Underline),
    ("arrow", ShapeKind::Arrow),
    ("circle", ShapeKind::Circle),
    ("box", ShapeKind::Box),
    ("path", ShapeKind::Path),
];

impl MarkFilter {
    /// Filters one streamed delta.
    pub fn push(&mut self, delta: &str) -> Vec<Piece> {
        let mut out = Vec::new();
        let mut text = String::new();
        for ch in delta.chars() {
            if std::mem::take(&mut self.skip_space) && ch == ' ' {
                continue;
            }
            if self.held.is_empty() {
                if ch == '[' {
                    self.held.push(ch);
                } else {
                    text.push(ch);
                }
                continue;
            }
            self.held.push(ch);
            if ch == ']' {
                let held = std::mem::take(&mut self.held);
                if let Some(mark) = parse(&held) {
                    flush(&mut out, &mut text);
                    out.push(Piece::Mark(mark));
                    self.skip_space = true;
                    continue;
                }
                text.push_str(&held);
            } else if !could_be_mark(&self.held) {
                let held = std::mem::take(&mut self.held);
                // The char that broke the marker may itself start a new one.
                let (body, last) = held.split_at(held.len() - ch.len_utf8());
                text.push_str(body);
                if last == "[" {
                    self.held.push('[');
                } else {
                    text.push_str(last);
                }
            }
        }
        flush(&mut out, &mut text);
        out
    }

    /// Releases anything still held as plain text.
    pub fn finish(&mut self) -> Vec<Piece> {
        let held = std::mem::take(&mut self.held);
        if held.is_empty() {
            Vec::new()
        } else {
            vec![Piece::Text(held)]
        }
    }
}

fn to_pixel(at: [u16; 2], monitor: MonitorBounds) -> (i64, i64) {
    let along =
        |p: u16, start: i32, size: u32| i64::from(start) + i64::from(p) * i64::from(size) / 10_000;
    (
        along(at[0], monitor.x, monitor.width),
        along(at[1], monitor.y, monitor.height),
    )
}

fn to_fraction((x, y): (i64, i64), monitor: MonitorBounds) -> [u16; 2] {
    let along = |p: i64, start: i32, size: u32| {
        let scaled = (p - i64::from(start)) * 10_000 / i64::from(size.max(1));
        u16::try_from(scaled.clamp(0, 10_000)).unwrap_or(0)
    };
    [
        along(x, monitor.x, monitor.width),
        along(y, monitor.y, monitor.height),
    ]
}

/// The physical pixel to look for a control under: a point or click's
/// spot, or a box or spotlight's centre. Other shapes are drawn exactly as the model wrote them.
pub fn probe(shape: &DrawShape, monitor: MonitorBounds) -> Option<(i32, i32)> {
    let (x, y) = match (shape.kind, shape.points.as_slice()) {
        (ShapeKind::Point | ShapeKind::Click, [at]) => to_pixel(*at, monitor),
        (ShapeKind::Box | ShapeKind::Spotlight, [a, b]) => {
            let (a, b) = (to_pixel(*a, monitor), to_pixel(*b, monitor));
            ((a.0 + b.0) / 2, (a.1 + b.1) / 2)
        }
        _ => return None,
    };
    Some((i32::try_from(x).ok()?, i32::try_from(y).ok()?))
}

/// Fits a [`probe`]d shape to the control found under it, when that control
/// plausibly is the target: a point snaps to a control-sized element's
/// centre, a box to an element of about its size. Otherwise it is left alone.
pub fn snap(shape: &mut DrawShape, monitor: MonitorBounds, element: MonitorBounds) {
    let (left, top) = (i64::from(element.x), i64::from(element.y));
    let (right, bottom) = (
        left + i64::from(element.width),
        top + i64::from(element.height),
    );
    let area = |w: i64, h: i64| w.abs() * h.abs();
    match (shape.kind, shape.points.as_mut_slice()) {
        (ShapeKind::Point | ShapeKind::Click, [at]) => {
            let (x, y) = to_pixel(*at, monitor);
            // A whole pane or document under the spot says nothing about the target.
            let control_sized =
                element.width <= monitor.width / 3 && element.height <= monitor.height / 6;
            if control_sized && (left..right).contains(&x) && (top..bottom).contains(&y) {
                *at = to_fraction(((left + right) / 2, (top + bottom) / 2), monitor);
            }
        }
        (ShapeKind::Box | ShapeKind::Spotlight, [a, b]) => {
            let (pa, pb) = (to_pixel(*a, monitor), to_pixel(*b, monitor));
            let drawn = area(pb.0 - pa.0, pb.1 - pa.1);
            let found = area(right - left, bottom - top);
            if drawn > 0 && (drawn / 4..=drawn.saturating_mul(4)).contains(&found) {
                *a = to_fraction((left, top), monitor);
                *b = to_fraction((right, bottom), monitor);
            }
        }
        _ => {}
    }
}

fn flush(out: &mut Vec<Piece>, text: &mut String) {
    if !text.is_empty() {
        out.push(Piece::Text(std::mem::take(text)));
    }
}

/// Whether `held` (starting with `[`) is still a possible marker prefix.
fn could_be_mark(held: &str) -> bool {
    if held.chars().count() > MAX_MARK_CHARS || held.contains('\n') {
        return false;
    }
    let body = &held[1..];
    KINDS.iter().any(|(name, _)| {
        let word = format!("{name} ");
        word.starts_with(body) || body.starts_with(&word)
    })
}

/// Parses a whole `[kind x,y x,y "label"]`; `None` if it isn't a valid marker.
fn parse(held: &str) -> Option<Mark> {
    let inner = held.strip_prefix('[')?.strip_suffix(']')?;
    let (spec, label) = match inner.find('"') {
        Some(open) => {
            let rest = &inner[open + 1..];
            let close = rest.rfind('"')?;
            (&inner[..open], rest[..close].trim().to_string())
        }
        None => (inner, String::new()),
    };
    let mut words = spec.split_whitespace();
    let name = words.next()?;
    let kind = KINDS.iter().find(|(k, _)| *k == name)?.1;
    let numbers: Vec<f64> = words
        .flat_map(|w| w.split(','))
        .filter(|n| !n.is_empty())
        .map(str::parse::<f64>)
        .collect::<Result<_, _>>()
        .ok()?;
    if numbers.len() % 2 != 0 || numbers.iter().any(|n| !(0.0..=1.0).contains(n)) {
        return None;
    }
    let points: Vec<(f64, f64)> = numbers.chunks(2).map(|p| (p[0], p[1])).collect();
    if points.len() > 64 || label.chars().count() > 80 {
        return None;
    }
    let enough = match kind {
        ShapeKind::Click => points.len() == 1,
        ShapeKind::Underline => points.len() >= 2 && points.len() % 2 == 0,
        ShapeKind::Point | ShapeKind::Label => !points.is_empty(),
        _ => points.len() >= 2,
    };
    enough.then_some(Mark {
        kind,
        points,
        label,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(deltas: &[&str]) -> (String, Vec<Mark>) {
        let mut filter = MarkFilter::default();
        let mut pieces: Vec<Piece> = deltas.iter().flat_map(|d| filter.push(d)).collect();
        pieces.extend(filter.finish());
        let mut text = String::new();
        let mut marks = Vec::new();
        for piece in pieces {
            match piece {
                Piece::Text(t) => text.push_str(&t),
                Piece::Mark(m) => marks.push(m),
            }
        }
        (text, marks)
    }

    #[test]
    fn markers_are_cut_out_in_order_even_when_split() {
        let (text, marks) = run(&[
            "[point 0.4",
            "2,0.31 \"biceps\"] The biceps. [circle 0.1,0.1 0.2,0.3] And ",
            "this.",
        ]);
        assert_eq!(text, "The biceps. And this.");
        assert_eq!(marks.len(), 2);
        assert_eq!(marks[0].kind, ShapeKind::Point);
        assert_eq!(marks[0].points, vec![(0.42, 0.31)]);
        assert_eq!(marks[0].label, "biceps");
        assert_eq!(marks[1].kind, ShapeKind::Circle);
    }

    #[test]
    fn click_and_wrapped_underlines_are_hidden_even_across_chunks() {
        let (text, marks) = run(&[
            "[cli",
            "ck 0.2,0.3 \"Save\"] Click here. [under",
            "line 0.1,0.5 0.9,0.5 0.1,0.6 0.4,0.6] Read this.",
        ]);
        assert_eq!(text, "Click here. Read this.");
        assert_eq!(marks.len(), 2);
        assert_eq!(
            marks[1].points,
            vec![(0.1, 0.5), (0.9, 0.5), (0.1, 0.6), (0.4, 0.6)]
        );
        for input in [
            "[click 0.1,0.2 0.2,0.3]",
            "[underline 0.1,0.2 0.2,0.3 0.3,0.4]",
        ] {
            let (text, marks) = run(&[input]);
            assert_eq!(text, input);
            assert_eq!(marks.len(), 0);
        }
        let label = format!("[point 0.5,0.5 \"{}\"]", "x".repeat(81));
        assert_eq!(run(&[&label]).1.len(), 0);
    }

    #[test]
    fn ordinary_brackets_and_bad_markers_stay_text() {
        for input in [
            "a [link](x) b",
            "[1] footnote",
            "[point 2,3] out of range",
            "[point 0.5] odd count",
            "[arrow 0.1,0.1] too few",
            "[[point 0.5,0.5]",
            "unclosed [point 0.5,0.5",
        ] {
            let (text, marks) = run(&[input]);
            let expected = if input.starts_with("[[") { "[" } else { input };
            assert_eq!(text, expected, "{input}");
            assert_eq!(marks.is_empty(), !input.starts_with("[["), "{input}");
        }
    }

    proptest::proptest! {
        #[test]
        fn visual_markers_survive_every_stream_split(split in 0usize..110) {
            let input = "[click 0.2,0.3 \"Save\"] Click here. [underline 0.1,0.5 0.9,0.5 0.1,0.6 0.4,0.6] Read this.";
            let split = split.min(input.len());
            let (text, marks) = run(&[&input[..split], &input[split..]]);
            proptest::prop_assert_eq!(text, "Click here. Read this.");
            proptest::prop_assert_eq!(marks.len(), 2);
        }
    }

    #[test]
    fn points_and_boxes_snap_only_to_plausible_controls() {
        let monitor = MonitorBounds {
            x: -1000,
            y: 0,
            width: 1000,
            height: 1000,
        };
        let shape = |kind, points: Vec<[u16; 2]>| DrawShape {
            kind,
            points,
            text: String::new(),
        };
        let button = MonitorBounds {
            x: -900,
            y: 100,
            width: 100,
            height: 40,
        };
        let mut point = shape(ShapeKind::Point, vec![[1100, 1100]]);
        assert_eq!(probe(&point, monitor), Some((-890, 110)));
        snap(&mut point, monitor, button);
        assert_eq!(point.points, vec![[1500, 1200]], "centre of the button");

        let pane = MonitorBounds {
            width: 800,
            ..button
        };
        let mut wide = shape(ShapeKind::Click, vec![[1100, 1100]]);
        snap(&mut wide, monitor, pane);
        assert_eq!(wide.points, vec![[1100, 1100]], "a pane is not a target");

        let mut boxed = shape(ShapeKind::Box, vec![[900, 900], [2100, 1500]]);
        assert_eq!(probe(&boxed, monitor), Some((-850, 120)));
        snap(&mut boxed, monitor, button);
        assert_eq!(boxed.points, vec![[1000, 1000], [2000, 1400]]);
        let mut tiny = shape(ShapeKind::Box, vec![[0, 0], [9000, 9000]]);
        snap(&mut tiny, monitor, button);
        assert_eq!(
            tiny.points,
            vec![[0, 0], [9000, 9000]],
            "far smaller than drawn"
        );

        let mut spot = shape(ShapeKind::Spotlight, vec![[900, 900], [2100, 1500]]);
        assert_eq!(probe(&spot, monitor), Some((-850, 120)));
        snap(&mut spot, monitor, button);
        assert_eq!(
            spot.points,
            vec![[1000, 1000], [2000, 1400]],
            "lit like a box"
        );

        let arrow = shape(ShapeKind::Arrow, vec![[0, 0], [10, 10]]);
        assert_eq!(probe(&arrow, monitor), None);
    }

    #[test]
    fn spotlight_markers_are_cut_out_and_need_two_corners() {
        let (text, marks) = run(&["[spot", "light 0.1,0.2 0.3,0.4 \"Save\"] This one."]);
        assert_eq!(text, "This one.");
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].kind, ShapeKind::Spotlight);
        assert_eq!(marks[0].label, "Save");
        assert_eq!(run(&["[spotlight 0.1,0.2]"]).1.len(), 0);
    }

    #[test]
    fn spaces_after_commas_are_fine() {
        let (_, marks) = run(&["[arrow 0.1, 0.2 0.3, 0.4 \"here\"]"]);
        assert_eq!(marks[0].points, vec![(0.1, 0.2), (0.3, 0.4)]);
    }
}
