//! How well the canvas asset index finds the right card for everyday
//! requests, and how rarely it hands cards to requests that draw nothing.

use std::collections::HashSet;
use std::sync::Arc;

use hamnava_core::canvas_assets::{AssetIndex, Catalog, EmbedFn, Filter};
use serde::Deserialize;

#[derive(Deserialize)]
struct Positive {
    query: String,
    expect: String,
}

#[derive(Deserialize)]
struct Set {
    positives: Vec<Positive>,
    negatives: Vec<String>,
}

fn set() -> Set {
    serde_json::from_str(include_str!("data/canvas_retrieval.json")).unwrap()
}

/// (recall@5 over positives, share of negatives that get a briefing)
#[allow(clippy::cast_precision_loss)] // a few dozen cases
fn measure(index: &AssetIndex) -> (f64, f64) {
    let set = set();
    let filter = Filter::default();
    let advertised: HashSet<_> = index
        .catalog()
        .cards
        .iter()
        .filter(|c| filter.allows(c))
        .map(|c| c.id.as_str())
        .collect();
    let positives: Vec<_> = set
        .positives
        .iter()
        .filter(|p| advertised.contains(p.expect.as_str()))
        .collect();
    let found = positives
        .iter()
        .filter(|p| {
            let hits = index.search(&p.query, &Filter::default(), &HashSet::new(), 5);
            println!(
                "positive best {:.3}: {}",
                hits.first().map_or(0.0, |h| h.score),
                p.query
            );
            let ok = hits
                .iter()
                .any(|h| index.card(h.index).is_some_and(|c| c.id == p.expect));
            if !ok {
                println!("missed: {} (want {})", p.query, p.expect);
            }
            ok
        })
        .count();
    let injected = set
        .negatives
        .iter()
        .filter(|q| {
            let best = index.search(q, &Filter::default(), &HashSet::new(), 1);
            println!(
                "negative best {:.3}: {q}",
                best.first().map_or(0.0, |h| h.score)
            );
            let got = index.briefing(q).is_some();
            if got {
                println!("injected for: {q}");
            }
            got
        })
        .count();
    let recall = found as f64 / positives.len() as f64;
    let false_rate = injected as f64 / set.negatives.len() as f64;
    println!("recall@5 {recall:.2}, false injection {false_rate:.2}");
    (recall, false_rate)
}

#[test]
fn the_set_covers_every_card_three_times_and_twenty_negatives() {
    let set = set();
    assert!(set.negatives.len() >= 20);
    for card in Catalog::bundled()
        .cards
        .iter()
        .filter(|c| Filter::default().allows(c))
    {
        let n = set.positives.iter().filter(|p| p.expect == card.id).count();
        assert!(n >= 3, "{} has {n} questions", card.id);
    }
}

#[test]
fn keyword_recall_and_false_injection() {
    let (recall, false_rate) = measure(&AssetIndex::keyword_only(Catalog::bundled()));
    assert!(recall >= 0.6, "recall@5 {recall}");
    assert!(false_rate <= 0.05, "false injection {false_rate}");
}

#[test]
#[ignore = "needs the downloaded embedding model; run by hand to tune SEMANTIC_THRESHOLD"]
fn semantic_recall_and_false_injection() {
    // CANVAS_ASSETS_MODEL_DIR points at a scratch model folder; else the app's own.
    let model_dir = std::env::var_os("CANVAS_ASSETS_MODEL_DIR").map_or_else(
        || {
            hamnava_memory::embeddings::model_dir_for(
                &hamnava_core::memory_extraction::memory_db_path(),
            )
        },
        std::path::PathBuf::from,
    );
    let embedder = hamnava_memory::embeddings::Embedder::shared(&model_dir).unwrap();
    let embed: EmbedFn = Arc::new(move |t: &str| embedder.embed(t));
    let dir = tempfile::tempdir().unwrap();
    let index = AssetIndex::semantic(Catalog::bundled(), embed, &dir.path().join("v")).unwrap();
    let (recall, false_rate) = measure(&index);
    assert!(recall >= 0.85, "recall@5 {recall}");
    assert!(false_rate <= 0.05, "false injection {false_rate}");
}
