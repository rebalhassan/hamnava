//! The canvas asset library on the Rust side: the catalog of asset cards the
//! canvas page ships, and finding the cards that fit a request.

mod briefing;
mod cache;
mod catalog;
mod index;
mod keyword;
mod lookup;

pub use briefing::{Briefing, BRIEFING_MAX_CHARS, FULL_CARDS, LINE_CARDS};
pub use catalog::{Anchor, Card, Catalog, Param};
pub use index::{current, warm, AssetIndex, EmbedFn, SEMANTIC_THRESHOLD};
pub use keyword::{keyword_scores, ALIAS_BOOST, KEYWORD_THRESHOLD};
pub use lookup::{LOOKUP_LIMIT, NOTHING_NEW};

/// What can go wrong loading the catalog, its vector cache or the embedder.
#[derive(Debug, thiserror::Error)]
pub enum CanvasAssetsError {
    /// The catalog JSON did not parse.
    #[error("asset catalog is malformed")]
    Catalog(#[from] serde_json::Error),
    /// Reading or writing the vector cache failed.
    #[error("asset vector cache: {0}")]
    Cache(#[from] std::io::Error),
    /// The embedding model could not load or embed.
    #[error("embedding failed")]
    Embed(#[from] hamnava_memory::error::MemoryError),
}

/// Narrows a search to one canvas mode or domain.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    /// `"2d"` or `"3d"`; `None` matches both.
    pub mode: Option<String>,
    /// A domain such as `"physics"`; `None` matches all.
    pub domain: Option<String>,
}

impl Filter {
    /// Whether `card` can be advertised and passes this filter.
    ///
    /// # Examples
    ///
    /// ```
    /// use hamnava_core::canvas_assets::{Catalog, Filter};
    /// let catalog = Catalog::bundled();
    /// let only_3d = Filter { mode: Some("3d".into()), domain: None };
    /// assert!(catalog.cards.iter().filter(|c| only_3d.allows(c)).all(|c| c.mode == "3d"));
    /// assert!(catalog.cards.iter().filter(|c| c.kind == "board").all(|c| !Filter::default().allows(c)));
    /// ```
    #[must_use]
    pub fn allows(&self, card: &Card) -> bool {
        card.kind != "board"
            && self.mode.as_ref().map_or(true, |m| *m == card.mode)
            && self.domain.as_ref().map_or(true, |d| *d == card.domain)
    }
}

/// One search result: a card's position in the catalog and its score.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    /// Index into [`Catalog::cards`].
    pub index: usize,
    /// Higher is a better match.
    pub score: f64,
}
