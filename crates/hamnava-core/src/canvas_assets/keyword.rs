//! Keyword scoring: how asset cards are found before the embedding model is
//! available, and the alias boost the embedding path adds too.

use std::collections::HashSet;

use super::{Card, Catalog};

/// Added to a card's score when the request names its id or an alias outright.
pub const ALIAS_BOOST: f64 = 0.15;
/// The lowest keyword score that counts as a match.
pub const KEYWORD_THRESHOLD: f64 = 0.34;

const STOPWORDS: &[&str] = &[
    "the", "and", "how", "does", "what", "why", "for", "with", "from", "into", "this", "that",
    // Asks for a drawing without saying what to draw.
    "draw",
];

/// Lowercase runs of letters and digits, in order (any script).
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The words that carry meaning: three or more characters and not a stopword.
fn tokens(text: &str) -> HashSet<String> {
    words(text)
        .into_iter()
        .filter(|w| w.chars().count() >= 3 && !STOPWORDS.contains(&w.as_str()))
        .collect()
}

/// Whether the request names this card's id or one of its aliases as a whole
/// phrase. A one-word name ("compare", "vs") is an everyday word, so it counts
/// only in a request of at most two meaningful words ("compare them").
pub fn names_card(card: &Card, query: &str) -> bool {
    let padded = format!(" {} ", words(query).join(" "));
    let short = words(query)
        .iter()
        .filter(|w| w.chars().count() >= 2 && !STOPWORDS.contains(&w.as_str()))
        .count()
        <= 2;
    std::iter::once(card.id.replace('-', " "))
        .chain(card.aliases.iter().cloned())
        .map(|name| words(&name))
        .filter(|name| !name.is_empty() && (short || name.len() > 1))
        .any(|name| padded.contains(&format!(" {} ", name.join(" "))))
}

fn bag(card: &Card) -> HashSet<String> {
    let mut text = format!(
        "{} {} {} {} {} {}",
        card.id.replace('-', " "),
        card.call,
        card.domain,
        card.summary,
        card.aliases.join(" "),
        card.answers.join(" ")
    );
    for a in &card.anchors {
        text.push(' ');
        text.push_str(&a.name);
    }
    tokens(&text)
}

/// One score per card, in catalog order: the share of the request's words the
/// card mentions, plus [`ALIAS_BOOST`] when the request names it.
///
/// A card that shares only one word with the request scores zero, unless the
/// request names the card (see [`names_card`]).
///
/// # Examples
///
/// ```
/// use hamnava_core::canvas_assets::{keyword_scores, Catalog, KEYWORD_THRESHOLD};
/// let catalog = Catalog::bundled();
/// let scores = keyword_scores(&catalog, "open Spotify");
/// assert!(scores.iter().all(|s| *s < KEYWORD_THRESHOLD));
/// ```
#[must_use]
pub fn keyword_scores(catalog: &Catalog, query: &str) -> Vec<f64> {
    let asked = tokens(query);
    catalog
        .cards
        .iter()
        .map(|card| {
            let known = bag(card);
            let hits = asked.iter().filter(|t| known.contains(*t)).count();
            // Token counts are a handful of words: far inside f64's exact range.
            #[allow(clippy::cast_precision_loss)]
            let share = if asked.is_empty() {
                0.0
            } else {
                hits as f64 / asked.len() as f64
            };
            let named = names_card(card, query);
            // One shared word is chance ("what time is it" meets a plot's
            // "over time"), unless the request names the part itself.
            if hits >= 2 || (hits == 1 && named) {
                share + if named { ALIAS_BOOST } else { 0.0 }
            } else {
                0.0
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas_assets::Catalog;

    fn best(query: &str) -> (String, f64) {
        let catalog = Catalog::bundled();
        let scores = keyword_scores(&catalog, query);
        let (i, s) = scores
            .iter()
            .copied()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        (catalog.cards[i].id.clone(), s)
    }

    #[test]
    fn keyword_finds_wave_for_light_question() {
        let (id, score) = best("how does light travel as a wave");
        assert_eq!(id, "wave");
        assert!(score >= KEYWORD_THRESHOLD, "score {score}");
    }

    #[test]
    fn alias_match_gets_boost() {
        let (id, score) = best("electromagnetic wave");
        assert_eq!(id, "wave");
        assert!(score >= 1.0, "score {score}");
    }

    #[test]
    fn non_ascii_query_does_not_panic() {
        let catalog = Catalog::bundled();
        assert_eq!(
            keyword_scores(&catalog, "دل کیسے کام کرتا ہے").len(),
            catalog.cards.len()
        );
    }

    #[test]
    fn empty_query_scores_zero() {
        let catalog = Catalog::bundled();
        assert!(keyword_scores(&catalog, "  ")
            .iter()
            .all(|s| s.abs() < f64::EPSILON));
    }

    #[test]
    fn one_everyday_shared_word_is_not_a_match() {
        for q in [
            "what time is it",
            "show me my calendar",
            "change the volume",
            "compare flight prices",
        ] {
            let (id, score) = best(q);
            assert!(score < KEYWORD_THRESHOLD, "{q}: {id} {score}");
        }
    }

    #[test]
    fn a_one_word_name_only_counts_in_a_short_request() {
        let catalog = Catalog::bundled();
        let card = |id: &str| catalog.cards.iter().find(|c| c.id == id).unwrap();
        assert!(!names_card(card("compare"), "compare flight prices"));
        assert!(!names_card(card("compare"), "install VS Code"));
        assert!(names_card(card("compare"), "compare them"));
        assert!(names_card(
            card("wave"),
            "draw an electromagnetic wave for physics class"
        ));
    }

    #[test]
    fn a_short_request_naming_a_part_still_matches() {
        assert_eq!(best("draw a wave").0, "wave");
        assert!(best("draw a wave").1 >= KEYWORD_THRESHOLD);
    }

    #[test]
    fn non_drawing_request_stays_below_threshold() {
        let (_, score) = best("open Spotify");
        assert!(score < KEYWORD_THRESHOLD, "score {score}");
    }
}
