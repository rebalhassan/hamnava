//! Finding the asset cards that fit a request: by meaning once the card
//! vectors exist, by keywords until then (or whenever embedding fails).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

use hamnava_memory::embeddings::{Embedder, EMBEDDING_DIM};
use hamnava_memory::error::MemoryError;
use hamnava_memory::scoring::cosine_similarity;

use super::cache::{load_vectors, store_vectors};
use super::keyword::{keyword_scores, names_card};
use super::{CanvasAssetsError, Card, Catalog, Filter, Hit, ALIAS_BOOST, KEYWORD_THRESHOLD};

/// Turns text into a vector; the real one is the memory embedder.
pub type EmbedFn = Arc<dyn Fn(&str) -> Result<[f32; EMBEDDING_DIM], MemoryError> + Send + Sync>;

/// The lowest similarity score that counts as a match.
pub const SEMANTIC_THRESHOLD: f64 = 0.6;

/// The card catalog, searchable by keyword and, once embedded, by meaning.
pub struct AssetIndex {
    catalog: Arc<Catalog>,
    semantic: Option<(EmbedFn, Vec<[f32; EMBEDDING_DIM]>)>,
}

impl std::fmt::Debug for AssetIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AssetIndex")
            .field("cards", &self.catalog.cards.len())
            .field("semantic", &self.is_semantic())
            .finish()
    }
}

impl AssetIndex {
    /// An index that matches by keywords only.
    ///
    /// # Examples
    ///
    /// ```
    /// use hamnava_core::canvas_assets::{AssetIndex, Catalog};
    /// assert!(!AssetIndex::keyword_only(Catalog::bundled()).is_semantic());
    /// ```
    #[must_use]
    pub const fn keyword_only(catalog: Arc<Catalog>) -> Self {
        Self {
            catalog,
            semantic: None,
        }
    }

    /// An index that matches by meaning: card vectors come from `cache_path`
    /// when it holds this catalog's, else every card is embedded and the cache
    /// rewritten.
    ///
    /// # Errors
    ///
    /// [`CanvasAssetsError::Embed`] when a card cannot be embedded. A cache
    /// that cannot be written is logged, not an error.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::sync::Arc;
    /// use hamnava_core::canvas_assets::{AssetIndex, Catalog, EmbedFn};
    /// let embed: EmbedFn = Arc::new(|_| Ok([1.0; 384]));
    /// let dir = std::env::temp_dir().join("canvas-assets-doc");
    /// let index = AssetIndex::semantic(Catalog::bundled(), embed, &dir.join("v")).unwrap();
    /// assert!(index.is_semantic());
    /// ```
    pub fn semantic(
        catalog: Arc<Catalog>,
        embed: EmbedFn,
        cache_path: &Path,
    ) -> Result<Self, CanvasAssetsError> {
        let cached = load_vectors(cache_path, &catalog.hash, catalog.cards.len());
        let vectors = if let Some(vectors) = cached {
            vectors
        } else {
            let vectors = catalog
                .cards
                .iter()
                .map(|card| embed(&card.embed_text()))
                .collect::<Result<Vec<_>, _>>()?;
            if let Err(err) = store_vectors(cache_path, &catalog.hash, &vectors) {
                tracing::warn!(%err, "could not cache canvas asset vectors");
            }
            vectors
        };
        Ok(Self {
            catalog,
            semantic: Some((embed, vectors)),
        })
    }

    /// Whether this index matches by meaning.
    #[must_use]
    pub const fn is_semantic(&self) -> bool {
        self.semantic.is_some()
    }

    /// The lowest score that counts as a match for this kind of index.
    #[must_use]
    pub const fn threshold(&self) -> f64 {
        if self.is_semantic() {
            SEMANTIC_THRESHOLD
        } else {
            KEYWORD_THRESHOLD
        }
    }

    /// The catalog this index searches.
    #[must_use]
    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// The card at `index` in the catalog.
    #[must_use]
    pub fn card(&self, index: usize) -> Option<&Card> {
        self.catalog.cards.get(index)
    }

    /// Scores for every card and the threshold they are measured against:
    /// by meaning when possible, else by keywords.
    pub(super) fn scores(&self, query: &str) -> (Vec<f64>, f64) {
        if let Some((embed, vectors)) = &self.semantic {
            match embed(query) {
                Ok(q) => {
                    let scores = self
                        .catalog
                        .cards
                        .iter()
                        .zip(vectors)
                        .map(|(card, v)| {
                            let boost = if names_card(card, query) {
                                ALIAS_BOOST
                            } else {
                                0.0
                            };
                            cosine_similarity(&q, v) + boost
                        })
                        .collect();
                    return (scores, SEMANTIC_THRESHOLD);
                }
                Err(err) => {
                    tracing::warn!(%err, "embedding a canvas request failed; using keywords");
                }
            }
        }
        (keyword_scores(&self.catalog, query), KEYWORD_THRESHOLD)
    }

    /// The best cards for `query`, best first: at most `limit`, passing
    /// `filter`, none with an id in `exclude`, none scoring zero.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::collections::HashSet;
    /// use hamnava_core::canvas_assets::{AssetIndex, Catalog, Filter};
    /// let index = AssetIndex::keyword_only(Catalog::bundled());
    /// let hits = index.search("electromagnetic wave", &Filter::default(), &HashSet::new(), 3);
    /// assert_eq!(index.card(hits[0].index).unwrap().id, "wave");
    /// ```
    #[must_use]
    pub fn search(
        &self,
        query: &str,
        filter: &Filter,
        exclude: &HashSet<String>,
        limit: usize,
    ) -> Vec<Hit> {
        let (scores, _) = self.scores(query);
        rank(&self.catalog, &scores, filter, exclude, limit)
    }
}

/// Cards ranked by `scores`, best first, filtered and capped.
pub(super) fn rank(
    catalog: &Catalog,
    scores: &[f64],
    filter: &Filter,
    exclude: &HashSet<String>,
    limit: usize,
) -> Vec<Hit> {
    let mut hits: Vec<Hit> = scores
        .iter()
        .enumerate()
        .filter(|(i, score)| {
            **score > 0.0
                && catalog
                    .cards
                    .get(*i)
                    .is_some_and(|c| filter.allows(c) && !exclude.contains(&c.id))
        })
        .map(|(index, score)| Hit {
            index,
            score: *score,
        })
        .collect();
    hits.sort_by(|a, b| b.score.total_cmp(&a.score));
    hits.truncate(limit);
    hits
}

fn slot() -> &'static RwLock<Arc<AssetIndex>> {
    static SLOT: OnceLock<RwLock<Arc<AssetIndex>>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(Arc::new(AssetIndex::keyword_only(Catalog::bundled()))))
}

/// The index in use: keyword-only until [`warm`] has the card vectors ready.
///
/// # Examples
///
/// ```
/// assert!(!hamnava_core::canvas_assets::current().catalog().cards.is_empty());
/// ```
#[must_use]
pub fn current() -> Arc<AssetIndex> {
    let guard = slot()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    Arc::clone(&guard)
}

fn install(index: AssetIndex) {
    let mut guard = slot()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *guard = Arc::new(index);
}

/// Builds the by-meaning index on the blocking pool and swaps it in.
///
/// The embedding model loads from `model_dir` (downloaded there if missing, as
/// memory does); on any failure the keyword index stays and it is logged.
///
/// # Examples
///
/// ```no_run
/// # async fn demo() {
/// let dir = std::env::temp_dir();
/// let warming = hamnava_core::canvas_assets::warm(dir.join("models"), dir.join("v"));
/// warming.abort();
/// # }
/// ```
#[must_use]
pub fn warm(model_dir: PathBuf, cache_path: PathBuf) -> tokio::task::JoinHandle<()> {
    tokio::task::spawn_blocking(move || {
        let embedder = match Embedder::shared(&model_dir) {
            Ok(embedder) => embedder,
            Err(err) => {
                tracing::warn!(%err, "canvas assets: no embedding model, using keywords");
                return;
            }
        };
        let embed: EmbedFn = Arc::new(move |text: &str| embedder.embed(text));
        match AssetIndex::semantic(Catalog::bundled(), embed, &cache_path) {
            Ok(index) => {
                install(index);
                tracing::info!("canvas assets: matching by meaning");
            }
            Err(err) => tracing::warn!(%err, "canvas assets: embedding failed, using keywords"),
        }
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A stand-in embedder: each word lights one of the 384 slots, so texts
    /// that share words point the same way.
    pub fn fake_vector(text: &str) -> [f32; EMBEDDING_DIM] {
        let mut v = [0.0; EMBEDDING_DIM];
        for word in text
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() > 2)
        {
            let mut h = DefaultHasher::new();
            word.hash(&mut h);
            v[usize::try_from(h.finish() % 384).unwrap()] += 1.0;
        }
        v
    }

    pub fn fake_embed() -> EmbedFn {
        Arc::new(|t: &str| Ok(fake_vector(t)))
    }

    fn counting(count: Arc<AtomicUsize>) -> EmbedFn {
        Arc::new(move |t: &str| {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(fake_vector(t))
        })
    }

    fn ids(index: &AssetIndex, hits: &[Hit]) -> Vec<String> {
        hits.iter()
            .map(|h| index.card(h.index).unwrap().id.clone())
            .collect()
    }

    #[test]
    fn keyword_index_serves_until_vectors_exist() {
        let index = AssetIndex::keyword_only(Catalog::bundled());
        assert!(!index.is_semantic());
        assert!((index.threshold() - KEYWORD_THRESHOLD).abs() < f64::EPSILON);
        let hits = index.search(
            "electromagnetic wave",
            &Filter::default(),
            &HashSet::new(),
            5,
        );
        assert_eq!(ids(&index, &hits).first().map(String::as_str), Some("wave"));
    }

    #[test]
    fn semantic_index_embeds_and_caches() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("canvas-assets.vectors");
        let catalog = Catalog::bundled();
        let first = Arc::new(AtomicUsize::new(0));
        let index =
            AssetIndex::semantic(Arc::clone(&catalog), counting(Arc::clone(&first)), &cache)
                .unwrap();
        assert!(index.is_semantic());
        assert_eq!(first.load(Ordering::SeqCst), catalog.cards.len());
        let second = Arc::new(AtomicUsize::new(0));
        AssetIndex::semantic(Arc::clone(&catalog), counting(Arc::clone(&second)), &cache).unwrap();
        assert_eq!(second.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn stale_or_truncated_cache_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("canvas-assets.vectors");
        let catalog = Catalog::bundled();
        AssetIndex::semantic(Arc::clone(&catalog), fake_embed(), &cache).unwrap();
        let bytes = std::fs::read(&cache).unwrap();
        std::fs::write(&cache, &bytes[..bytes.len() - 10]).unwrap();
        let count = Arc::new(AtomicUsize::new(0));
        AssetIndex::semantic(Arc::clone(&catalog), counting(Arc::clone(&count)), &cache).unwrap();
        assert_eq!(count.load(Ordering::SeqCst), catalog.cards.len());

        let mut older = (*catalog).clone();
        older.hash = "0".repeat(64);
        let count = Arc::new(AtomicUsize::new(0));
        AssetIndex::semantic(Arc::new(older), counting(Arc::clone(&count)), &cache).unwrap();
        assert_eq!(count.load(Ordering::SeqCst), catalog.cards.len());
    }

    #[test]
    fn search_respects_filter_and_exclude() {
        let index = AssetIndex::keyword_only(Catalog::bundled());
        let only_3d = Filter {
            mode: Some("3d".into()),
            domain: None,
        };
        assert_eq!(
            index.search("electromagnetic wave", &only_3d, &HashSet::new(), 5),
            Vec::new()
        );
        let exclude: HashSet<String> = std::iter::once("wave".to_string()).collect();
        let hits = index.search("electromagnetic wave", &Filter::default(), &exclude, 5);
        assert!(!ids(&index, &hits).contains(&"wave".to_string()));
    }

    #[test]
    fn query_embed_failure_falls_back_to_keywords() {
        let dir = tempfile::tempdir().unwrap();
        let query = "electromagnetic wave";
        let embed: EmbedFn = Arc::new(move |t: &str| {
            if t == query {
                Err(hamnava_memory::error::MemoryError::Sqlite("no".into()))
            } else {
                Ok(fake_vector(t))
            }
        });
        let index = AssetIndex::semantic(Catalog::bundled(), embed, &dir.path().join("v")).unwrap();
        let hits = index.search(query, &Filter::default(), &HashSet::new(), 5);
        assert_eq!(ids(&index, &hits).first().map(String::as_str), Some("wave"));
    }

    #[test]
    fn current_starts_as_keyword_index_over_bundled_catalog() {
        assert!(current().catalog().cards.len() >= 11);
    }
}
