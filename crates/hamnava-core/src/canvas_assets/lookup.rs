//! The `canvas_assets` tool: more cards when the ones a run started with do
//! not cover what the model needs to draw.

use std::collections::HashSet;

use super::{AssetIndex, Card, Filter};

/// The most cards one lookup returns.
pub const LOOKUP_LIMIT: usize = 8;

/// What the model hears when no card it has not seen matches.
pub const NOTHING_NEW: &str =
    "no more asset cards match; build it from kit parts, or with THREE or ctx";

impl AssetIndex {
    /// Cards for `query` that pass `filter` and are not in `shown`, best
    /// first and at most [`LOOKUP_LIMIT`], with the ids it returned. Unlike a
    /// briefing it ignores the threshold: the model asked.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::collections::HashSet;
    /// use hamnava_core::canvas_assets::{AssetIndex, Catalog, Filter};
    /// let index = AssetIndex::keyword_only(Catalog::bundled());
    /// let (text, ids) = index.lookup("electromagnetic wave", &Filter::default(), &HashSet::new());
    /// assert!(text.contains("kit.wave") && ids.contains(&"wave".to_string()));
    /// ```
    #[must_use]
    pub fn lookup(
        &self,
        query: &str,
        filter: &Filter,
        shown: &HashSet<String>,
    ) -> (String, Vec<String>) {
        let cards: Vec<&Card> = self
            .search(query, filter, shown, LOOKUP_LIMIT)
            .iter()
            .filter_map(|hit| self.card(hit.index))
            .collect();
        if cards.is_empty() {
            return (NOTHING_NEW.to_string(), Vec::new());
        }
        let text = cards
            .iter()
            .map(|c| c.render_full())
            .collect::<Vec<_>>()
            .join("\n\n");
        let ids = cards.iter().map(|c| c.id.clone()).collect();
        (text, ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas_assets::Catalog;

    #[test]
    fn whole_board_templates_are_not_advertised_in_lookup_or_briefing() {
        let index = AssetIndex::keyword_only(Catalog::bundled());
        for query in [
            "water cycle",
            "flowchart",
            "comparison",
            "mind map",
            "layer stack",
        ] {
            let (lookup, _) = index.lookup(query, &Filter::default(), &HashSet::new());
            let briefing = index.briefing(query).map_or_else(String::new, |b| b.text);
            for template in [
                "kit.steps",
                "kit.cycle",
                "kit.compare",
                "kit.hub",
                "kit.stack",
            ] {
                assert!(!lookup.contains(template), "lookup for {query}: {template}");
                assert!(
                    !briefing.contains(template),
                    "briefing for {query}: {template}"
                );
            }
        }
    }

    #[test]
    fn lookup_never_repeats_shown_cards() {
        let index = AssetIndex::keyword_only(Catalog::bundled());
        let (text, added) =
            index.lookup("electromagnetic wave", &Filter::default(), &HashSet::new());
        assert!(text.contains("kit.wave"));
        assert!(added.contains(&"wave".to_string()));
        let shown: HashSet<String> = added.into_iter().collect();
        let (again, _) = index.lookup("electromagnetic wave", &Filter::default(), &shown);
        assert!(!again.contains("kit.wave ("));
    }

    #[test]
    fn lookup_says_when_nothing_new() {
        let index = AssetIndex::keyword_only(Catalog::bundled());
        let all: HashSet<String> = index.catalog().cards.iter().map(|c| c.id.clone()).collect();
        let (text, added) = index.lookup("electromagnetic wave", &Filter::default(), &all);
        assert_eq!(text, NOTHING_NEW);
        assert_eq!(added, Vec::<String>::new());
    }

    #[test]
    fn lookup_ignores_the_threshold_and_caps_the_count() {
        let index = AssetIndex::keyword_only(Catalog::bundled());
        let (_, added) = index.lookup("diagram", &Filter::default(), &HashSet::new());
        assert!(added.len() <= LOOKUP_LIMIT);
    }
}
