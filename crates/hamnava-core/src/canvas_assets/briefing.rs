//! The asset cards a run starts with: the best few in full, a list of the
//! next ones, all within a fixed budget, or nothing when no card fits.

use std::collections::HashSet;

use super::index::rank;
use super::{AssetIndex, Filter};

/// Cards given in full.
pub const FULL_CARDS: usize = 7;
/// Cards given as one line each, after the full ones.
pub const LINE_CARDS: usize = 15;
/// The most characters a briefing takes (about 2,000 tokens).
pub const BRIEFING_MAX_CHARS: usize = 8000;

/// Words that make a request a follow-up on the open canvas.
const FOLLOW_UP_WORDS: &[&str] = &[
    "this", "that", "it", "these", "those", "them", "here", "there", "again", "more", "also",
    "now", "drawing", "diagram", "canvas",
];

pub(super) const HEADER: &str = "\n\nAsset cards for this request. Use relevant cards as building blocks, not as a required layout; point at a spot with \"id.anchor\". Call canvas_assets if you need a missing part.\n";
const MORE: &str = "\n\nMore assets:\n";

/// The text added to a run's goal and the ids of the cards it gives in full.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Briefing {
    /// Appended to the goal as is.
    pub text: String,
    /// Ids of the cards given in full, so the lookup tool does not repeat them.
    pub shown: Vec<String>,
}

impl AssetIndex {
    /// The cards that fit `query`, or `None` when the best scores below
    /// [`AssetIndex::threshold`] (a request that draws nothing).
    ///
    /// # Examples
    ///
    /// ```
    /// use hamnava_core::canvas_assets::{AssetIndex, Catalog};
    /// let index = AssetIndex::keyword_only(Catalog::bundled());
    /// assert!(index.briefing("open Spotify").is_none());
    /// let b = index.briefing("how does light travel as an electromagnetic wave").unwrap();
    /// assert_eq!(b.shown[0], "wave");
    /// ```
    #[must_use]
    pub fn briefing(&self, query: &str) -> Option<Briefing> {
        let (scores, threshold) = self.scores(query);
        let hits = rank(
            self.catalog(),
            &scores,
            &Filter::default(),
            &HashSet::new(),
            FULL_CARDS + LINE_CARDS,
        );
        if hits.first()?.score < threshold {
            return None;
        }
        // Only cards that match get the room of a full card; the rest are a list.
        let split = hits
            .iter()
            .take(FULL_CARDS)
            .take_while(|h| h.score >= threshold)
            .count();
        let index = |h: &super::Hit| h.index;
        let full: Vec<usize> = hits.iter().take(split).map(index).collect();
        let lines: Vec<usize> = hits.iter().skip(split).map(index).collect();
        Some(self.compose(&full, &lines, BRIEFING_MAX_CHARS))
    }

    /// The briefing for a run's `request`, with an open canvas titled
    /// `canvas_title`. The request is matched alone; the title joins it only
    /// when the request alone finds nothing and reads as a follow-up on what
    /// is open ("label this"), so an unrelated request is never briefed
    /// because of an old drawing.
    ///
    /// # Examples
    ///
    /// ```
    /// use hamnava_core::canvas_assets::{AssetIndex, Catalog};
    /// let index = AssetIndex::keyword_only(Catalog::bundled());
    /// assert!(index.briefing_for("open Spotify", Some("How light travels as a wave")).is_none());
    /// ```
    #[must_use]
    pub fn briefing_for(&self, request: &str, canvas_title: Option<&str>) -> Option<Briefing> {
        if let Some(found) = self.briefing(request) {
            return Some(found);
        }
        let title = canvas_title?;
        let follows_up = request
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| FOLLOW_UP_WORDS.contains(&w.to_lowercase().as_str()));
        if follows_up {
            self.briefing(&format!("{request}\n{title}"))
        } else {
            None
        }
    }

    /// Lays out `full` and `lines` (catalog indexes) under the header,
    /// dropping lines from the end, then full cards, until it fits `max`.
    pub(super) fn compose(&self, full: &[usize], lines: &[usize], max: usize) -> Briefing {
        let mut full: Vec<usize> = full.to_vec();
        let mut lines: Vec<usize> = lines.to_vec();
        loop {
            let mut text = HEADER.to_string();
            let cards: Vec<String> = full
                .iter()
                .filter_map(|i| self.card(*i).map(super::Card::render_full))
                .collect();
            text.push_str(&cards.join("\n\n"));
            if !lines.is_empty() {
                text.push_str(MORE);
                let list: Vec<String> = lines
                    .iter()
                    .filter_map(|i| self.card(*i).map(super::Card::render_line))
                    .collect();
                text.push_str(&list.join("\n"));
            }
            let fits = text.chars().count() <= max;
            if fits || (full.is_empty() && lines.is_empty()) {
                let shown = full
                    .iter()
                    .filter_map(|i| self.card(*i).map(|c| c.id.clone()))
                    .collect();
                return Briefing { text, shown };
            }
            if lines.pop().is_none() {
                full.pop();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_open_canvas_does_not_pull_cards_into_unrelated_requests() {
        let index = AssetIndex::keyword_only(crate::canvas_assets::Catalog::bundled());
        let title = Some("How light travels as a wave");
        assert!(index.briefing_for("open Spotify", title).is_none());
        assert!(index
            .briefing_for("set a timer for ten minutes", title)
            .is_none());
    }

    #[test]
    fn a_follow_up_on_the_open_canvas_uses_its_title() {
        let index = AssetIndex::keyword_only(crate::canvas_assets::Catalog::bundled());
        let title = Some("How light travels as an electromagnetic wave");
        assert!(index.briefing("add labels to this").is_none());
        let b = index.briefing_for("add labels to this", title).unwrap();
        assert!(b.shown.contains(&"wave".to_string()));
    }

    use super::*;
    use crate::canvas_assets::index::tests::fake_embed;
    use crate::canvas_assets::Catalog;

    #[test]
    fn briefing_fits_budget_and_lists_shown() {
        let index = AssetIndex::keyword_only(Catalog::bundled());
        let b = index
            .briefing("how does light travel as an electromagnetic wave")
            .unwrap();
        assert!(b.text.chars().count() <= BRIEFING_MAX_CHARS);
        assert!(b.text.starts_with(HEADER));
        assert!(b.shown.len() <= FULL_CARDS);
        assert_eq!(b.shown.first().map(String::as_str), Some("wave"));
        assert!(b.text.contains("kit.wave"));
    }

    #[test]
    fn non_drawing_goals_get_no_briefing() {
        let index = AssetIndex::keyword_only(Catalog::bundled());
        assert_eq!(index.briefing("open Spotify"), None);
    }

    #[test]
    fn tight_budget_drops_lines_then_full_cards() {
        let dir = tempfile::tempdir().unwrap();
        let index =
            AssetIndex::semantic(Catalog::bundled(), fake_embed(), &dir.path().join("v")).unwrap();
        let text = index.compose(&[0, 1, 2], &[3, 4, 5], 600);
        assert!(text.text.chars().count() <= 600);
        assert!(!text.text.contains("More assets:"));
        assert!(text.shown.len() < 3);
    }
}
