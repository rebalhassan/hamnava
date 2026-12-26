//! The on-disk cache of card vectors, so the cards are embedded once per catalog.
//!
//! Format: the catalog hash as 64 ASCII bytes, then one 1536-byte little-endian
//! vector per card in catalog order. Anything else is ignored and rebuilt.

use std::path::Path;

use hamnava_memory::embeddings::{embedding_from_blob, embedding_to_blob, EMBEDDING_DIM};

use super::CanvasAssetsError;

const HASH_LEN: usize = 64;
const VECTOR_LEN: usize = EMBEDDING_DIM * 4;

/// The cached vectors for a catalog with `hash` and `count` cards, or `None`
/// when the file is missing, for another catalog, or the wrong length.
pub(super) fn load_vectors(
    path: &Path,
    hash: &str,
    count: usize,
) -> Option<Vec<[f32; EMBEDDING_DIM]>> {
    let bytes = std::fs::read(path).ok()?;
    let want = count.checked_mul(VECTOR_LEN)?.checked_add(HASH_LEN)?;
    if bytes.len() != want || bytes.get(..HASH_LEN)? != hash.as_bytes() {
        return None;
    }
    bytes
        .get(HASH_LEN..)?
        .chunks_exact(VECTOR_LEN)
        .map(|chunk| embedding_from_blob(chunk).ok())
        .collect()
}

/// Writes `vectors` for the catalog with `hash`, replacing any older cache.
///
/// # Errors
///
/// [`CanvasAssetsError::Cache`] when the file cannot be written.
pub(super) fn store_vectors(
    path: &Path,
    hash: &str,
    vectors: &[[f32; EMBEDDING_DIM]],
) -> Result<(), CanvasAssetsError> {
    let mut bytes = Vec::with_capacity(HASH_LEN + vectors.len() * VECTOR_LEN);
    bytes.extend_from_slice(hash.as_bytes());
    for v in vectors {
        bytes.extend_from_slice(&embedding_to_blob(v));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Write beside it, then rename, so a crash never leaves half a cache.
    let partial = path.with_extension("partial");
    std::fs::write(&partial, &bytes)?;
    std::fs::rename(&partial, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vectors(n: usize) -> Vec<[f32; EMBEDDING_DIM]> {
        (0..n)
            .map(|i| {
                let mut v = [0.0; EMBEDDING_DIM];
                v[i % EMBEDDING_DIM] = 1.0;
                v
            })
            .collect()
    }

    #[test]
    fn stored_vectors_load_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v.bin");
        let hash = "a".repeat(64);
        store_vectors(&path, &hash, &vectors(3)).unwrap();
        assert_eq!(load_vectors(&path, &hash, 3), Some(vectors(3)));
    }

    #[test]
    fn wrong_hash_count_or_length_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v.bin");
        let hash = "a".repeat(64);
        store_vectors(&path, &hash, &vectors(3)).unwrap();
        assert_eq!(load_vectors(&path, &"b".repeat(64), 3), None);
        assert_eq!(load_vectors(&path, &hash, 4), None);
        let bytes = std::fs::read(&path).unwrap();
        std::fs::write(&path, &bytes[..bytes.len() - 10]).unwrap();
        assert_eq!(load_vectors(&path, &hash, 3), None);
        assert_eq!(load_vectors(&dir.path().join("missing"), &hash, 3), None);
    }
}
