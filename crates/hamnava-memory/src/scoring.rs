//! Cosine similarity and the retrieval scoring formula from
//! `DESIGN_Core.md` §9.2:
//! `score = 0.5*similarity + 0.3*salience + 0.2*recency`,
//! `recency = 1.0 / (1.0 + age_days / 14.0)`.
use crate::embeddings::EMBEDDING_DIM;

/// Cosine similarity between two 384-dim embedding vectors, in `[-1.0, 1.0]`.
/// Returns `0.0` if either vector is all-zero (undefined direction).
#[must_use]
pub fn cosine_similarity(a: &[f32; EMBEDDING_DIM], b: &[f32; EMBEDDING_DIM]) -> f64 {
    let mut dot = 0f64;
    let mut norm_a = 0f64;
    let mut norm_b = 0f64;
    for (xa, xb) in a.iter().zip(b.iter()) {
        let (x, y) = (f64::from(*xa), f64::from(*xb));
        dot = x.mul_add(y, dot);
        norm_a = x.mul_add(x, norm_a);
        norm_b = y.mul_add(y, norm_b);
    }
    if norm_a == 0.0 || norm_b == 0.0 {
        return 0.0;
    }
    dot / (norm_a.sqrt() * norm_b.sqrt())
}

/// Recency score: `1.0` for a brand-new memory, decaying toward `0.0` as
/// `age_days` grows, halving every 14 days.
#[must_use]
pub fn recency(age_days: f64) -> f64 {
    1.0 / (1.0 + age_days.max(0.0) / 14.0)
}

/// The retrieval scoring formula: `0.5*similarity + 0.3*salience + 0.2*recency`.
#[must_use]
pub fn score(similarity: f64, salience: f64, recency: f64) -> f64 {
    0.2f64.mul_add(recency, 0.3f64.mul_add(salience, 0.5 * similarity))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_vectors_have_similarity_one() {
        let mut v = [0f32; EMBEDDING_DIM];
        if let Some(x0) = v.get_mut(0) {
            *x0 = 1.0;
        }
        if let Some(x1) = v.get_mut(1) {
            *x1 = 2.0;
        }
        assert!((cosine_similarity(&v, &v) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn orthogonal_vectors_have_similarity_zero() {
        let mut a = [0f32; EMBEDDING_DIM];
        let mut b = [0f32; EMBEDDING_DIM];
        if let Some(a0) = a.get_mut(0) {
            *a0 = 1.0;
        }
        if let Some(b1) = b.get_mut(1) {
            *b1 = 1.0;
        }
        assert!(cosine_similarity(&a, &b).abs() < 1e-6);
    }

    #[test]
    fn recency_at_zero_days_is_one() {
        assert!((recency(0.0) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn recency_at_fourteen_days_is_half() {
        assert!((recency(14.0) - 0.5).abs() < 1e-9);
    }

    #[test]
    fn score_matches_the_weighted_formula() {
        let s = score(0.8, 0.4, 0.5);
        assert!((s - 0.2f64.mul_add(0.5, 0.3f64.mul_add(0.4, 0.5 * 0.8))).abs() < 1e-9);
    }
}
