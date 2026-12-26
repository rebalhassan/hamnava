//! `fastembed` bge-small-en-v1.5 (384-dim) wrapper and the little-endian
//! 1536-byte BLOB layout used to store/read embeddings from `SQLite`.
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fastembed::{InitOptionsUserDefined, TextEmbedding, TokenizerFiles, UserDefinedEmbeddingModel};
use sha2::{Digest, Sha256};

use crate::error::MemoryError;

/// Dimensionality of the bge-small-en-v1.5 embedding model.
pub const EMBEDDING_DIM: usize = 384;
/// Byte length of the little-endian `f32x384` BLOB layout (`384 * 4`).
pub const EMBEDDING_BLOB_LEN: usize = EMBEDDING_DIM * 4; // 1536

/// Serializes a 384-dim `f32` vector as a little-endian 1536-byte BLOB.
#[must_use]
pub fn embedding_to_blob(v: &[f32; EMBEDDING_DIM]) -> Vec<u8> {
    let mut out = Vec::with_capacity(EMBEDDING_BLOB_LEN);
    for x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

/// Parses a little-endian 1536-byte BLOB back into a 384-dim `f32` vector.
///
/// # Errors
/// `MemoryError::Sqlite` if `bytes.len() != 1536` — a length mismatch
/// means the row was written by an incompatible embedding model/version,
/// which must not be silently reinterpreted.
pub fn embedding_from_blob(bytes: &[u8]) -> Result<[f32; EMBEDDING_DIM], MemoryError> {
    if bytes.len() != EMBEDDING_BLOB_LEN {
        return Err(MemoryError::Sqlite(format!(
            "embedding blob length {} != expected {EMBEDDING_BLOB_LEN}",
            bytes.len()
        )));
    }
    let mut out = [0f32; EMBEDDING_DIM];
    for (i, chunk) in bytes.chunks_exact(4).enumerate() {
        if let Some(slot) = out.get_mut(i) {
            *slot = f32::from_le_bytes(chunk.try_into().unwrap_or([0; 4]));
        }
    }
    Ok(out)
}

/// Hugging Face repo `fastembed` maps `EmbeddingModel::BGESmallENV15` to.
const MODEL_REPO: &str = "Xenova/bge-small-en-v1.5";
/// Pinned commit of [`MODEL_REPO`], so the files on disk never drift
/// from the hash checked below.
const MODEL_REVISION: &str = "ea104dacec62c0de699686887e3f920caeb4f3e3";
const HF_BASE_URL: &str = "https://huggingface.co";
/// `(repo path, local file name)` for every file the model needs.
const MODEL_FILES: [(&str, &str); 5] = [
    ("onnx/model.onnx", "model.onnx"),
    ("tokenizer.json", "tokenizer.json"),
    ("config.json", "config.json"),
    ("special_tokens_map.json", "special_tokens_map.json"),
    ("tokenizer_config.json", "tokenizer_config.json"),
];
/// SHA-256 of `onnx/model.onnx` at [`MODEL_REVISION`].
const ONNX_SHA256: &str = "828e1496d7fabb79cfa4dcd84fa38625c0d3d21da474a00f08db0f559940cf35";

/// Directory the embedding model files are kept in, next to the
/// database at `db_path`.
#[must_use]
pub fn model_dir_for(db_path: &Path) -> PathBuf {
    db_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("models")
        .join("bge-small-en-v1.5")
}

/// In-process embedding model. Construction loads the ONNX model into
/// memory once; reuse a single `Embedder` for the process lifetime.
pub struct Embedder(TextEmbedding);

impl Embedder {
    /// Loads the model from `model_dir`, downloading any missing file
    /// first.
    ///
    /// The download is done here rather than by `fastembed`: its
    /// `hf-hub` 0.3 client cannot follow the relative `Location`
    /// headers Hugging Face now sends, and its default cache is
    /// relative to the working directory.
    ///
    /// # Errors
    /// `MemoryError::Sqlite` (reused as the catch-all storage-layer error)
    /// if a model file cannot be fetched or the model fails to initialize.
    pub fn new(model_dir: &Path) -> Result<Self, MemoryError> {
        ensure_model_files(HF_BASE_URL, model_dir)?;
        let read = |name: &str| {
            std::fs::read(model_dir.join(name))
                .map_err(|e| MemoryError::Sqlite(format!("embedder init: read {name}: {e}")))
        };
        let model = UserDefinedEmbeddingModel {
            onnx_file: read("model.onnx")?,
            tokenizer_files: TokenizerFiles {
                tokenizer_file: read("tokenizer.json")?,
                config_file: read("config.json")?,
                special_tokens_map_file: read("special_tokens_map.json")?,
                tokenizer_config_file: read("tokenizer_config.json")?,
            },
        };
        let model =
            TextEmbedding::try_new_from_user_defined(model, InitOptionsUserDefined::default())
                .map_err(|e| MemoryError::Sqlite(format!("embedder init: {e}")))?;
        Ok(Self(model))
    }

    /// Returns the process-wide `Embedder` for `model_dir`, loading it on
    /// first use.
    ///
    /// The memory writer and retriever are rebuilt every chat turn;
    /// without this each turn re-read and re-initialized the ~130 MB ONNX
    /// model. A failed load is not cached, so the next call retries.
    ///
    /// # Errors
    /// As [`Self::new`].
    pub fn shared(model_dir: &Path) -> Result<Arc<Self>, MemoryError> {
        static SHARED: Mutex<Option<(PathBuf, Arc<Embedder>)>> = Mutex::new(None);
        let mut slot = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((dir, embedder)) = slot.as_ref() {
            if dir == model_dir {
                return Ok(Arc::clone(embedder));
            }
        }
        // The lock is held across the load so overlapping first calls
        // wait for one model instead of each loading their own.
        let embedder = Arc::new(Self::new(model_dir)?);
        *slot = Some((model_dir.to_path_buf(), Arc::clone(&embedder)));
        drop(slot);
        Ok(embedder)
    }

    /// # Errors
    /// `MemoryError::Sqlite` if the underlying inference call fails, or
    /// returns a vector whose length isn't `EMBEDDING_DIM`.
    pub fn embed(&self, text: &str) -> Result<[f32; EMBEDDING_DIM], MemoryError> {
        let mut vecs = self
            .0
            .embed(vec![text], None)
            .map_err(|e| MemoryError::Sqlite(format!("embed: {e}")))?;
        let v = vecs
            .pop()
            .ok_or_else(|| MemoryError::Sqlite("embed returned no vectors".into()))?;
        let len = v.len();
        v.try_into().map_err(|_| {
            MemoryError::Sqlite(format!(
                "embed returned {len} dims, expected {EMBEDDING_DIM}"
            ))
        })
    }
}

/// Downloads every file in [`MODEL_FILES`] that `model_dir` lacks, from
/// `base_url` (the Hugging Face host; tests point it at a local server).
///
/// Each file is written to a `.part` sibling and renamed into place only
/// once complete, so an interrupted download is retried rather than left
/// as a truncated model.
fn ensure_model_files(base_url: &str, model_dir: &Path) -> Result<(), MemoryError> {
    // The memory writer and retriever both build an `Embedder`; on a cold
    // cache, overlapping calls would download the same 130 MB twice.
    static FETCH: Mutex<()> = Mutex::new(());
    let _guard = FETCH.lock().unwrap_or_else(PoisonError::into_inner);

    for (remote, local) in MODEL_FILES {
        let dest = model_dir.join(local);
        if dest.is_file() {
            continue;
        }
        std::fs::create_dir_all(model_dir).map_err(MemoryError::Io)?;
        let url = format!("{base_url}/{MODEL_REPO}/resolve/{MODEL_REVISION}/{remote}");
        let expected = (local == "model.onnx").then_some(ONNX_SHA256);
        tracing::info!(file = local, "downloading embedding model file");
        fetch_file(&url, &dest, expected)?;
    }
    Ok(())
}

/// Connect limit for model downloads, so a dead host fails instead of hanging.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// Per-read stall limit; not a total cap, so a slow 130 MB download still finishes.
const READ_TIMEOUT: Duration = Duration::from_secs(60);

fn fetch_file(url: &str, dest: &Path, expected_sha256: Option<&str>) -> Result<(), MemoryError> {
    let fail = |what: String| MemoryError::Sqlite(format!("embedder init: {what}"));
    // ureq resolves relative redirects against the request URL.
    let response = ureq::AgentBuilder::new()
        .timeout_connect(CONNECT_TIMEOUT)
        .timeout_read(READ_TIMEOUT)
        .build()
        .get(url)
        .call()
        .map_err(|e| fail(format!("fetch {url}: {e}")))?;

    let mut part = dest.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let mut file = std::fs::File::create(&part).map_err(MemoryError::Io)?;
    let mut hasher = Sha256::new();
    let mut reader = response.into_reader();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = std::io::Read::read(&mut reader, &mut buf)
            .map_err(|e| fail(format!("fetch {url}: {e}")))?;
        let Some(chunk) = buf.get(..n) else { break };
        if chunk.is_empty() {
            break;
        }
        hasher.update(chunk);
        file.write_all(chunk).map_err(MemoryError::Io)?;
    }
    file.sync_all().map_err(MemoryError::Io)?;
    drop(file);

    if let Some(expected) = expected_sha256 {
        let actual = hasher.finalize().iter().fold(String::new(), |mut acc, b| {
            use std::fmt::Write as _;
            let _ = write!(acc, "{b:02x}");
            acc
        });
        if actual != expected {
            let _ = std::fs::remove_file(&part);
            return Err(fail(format!(
                "{url}: sha256 {actual} != expected {expected}"
            )));
        }
    }
    std::fs::rename(&part, dest).map_err(MemoryError::Io)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Serves one request per entry in `responses`, in order, and returns
    /// the server's base URL.
    fn serve(responses: Vec<String>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for response in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut req = [0u8; 4096];
                let _ = std::io::Read::read(&mut stream, &mut req);
                stream.write_all(response.as_bytes()).unwrap();
            }
        });
        base
    }

    fn ok(body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    #[test]
    fn fetch_follows_relative_redirect() {
        // What huggingface.co now answers for small files: a 307 whose
        // Location has no scheme or host (hf-hub 0.3 fails to parse it).
        let redirect = "HTTP/1.1 307 Temporary Redirect\r\nLocation: /api/resolve-cache/x\r\n\
                        Content-Length: 0\r\nConnection: close\r\n\r\n"
            .to_string();
        let base = serve(vec![redirect, ok("{\"a\":1}")]);
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("config.json");
        fetch_file(&format!("{base}/config.json"), &dest, None).unwrap();
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "{\"a\":1}");
    }

    #[test]
    fn fetch_rejects_hash_mismatch_and_leaves_no_file() {
        let base = serve(vec![ok("not the model")]);
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("model.onnx");
        let err = fetch_file(&format!("{base}/m"), &dest, Some(ONNX_SHA256));
        assert!(err.is_err());
        assert!(!dest.exists());
        assert!(!dir.path().join("model.onnx.part").exists());
    }

    #[test]
    fn ensure_skips_files_already_present() {
        let dir = tempfile::tempdir().unwrap();
        for (_, local) in MODEL_FILES {
            std::fs::write(dir.path().join(local), b"x").unwrap();
        }
        // No server: any fetch attempt would fail to connect.
        ensure_model_files("http://127.0.0.1:9", dir.path()).unwrap();
    }

    #[test]
    fn model_dir_sits_next_to_the_database() {
        let dir = model_dir_for(Path::new("/data/hamnava/memory.db"));
        assert_eq!(dir, Path::new("/data/hamnava/models/bge-small-en-v1.5"));
    }

    /// Hits the real Hugging Face host. Run with `--ignored` to check the
    /// pinned revision still resolves end to end.
    #[test]
    #[ignore = "network: downloads ~130 MB from huggingface.co"]
    fn real_model_downloads_and_embeds() {
        let dir = tempfile::tempdir().unwrap();
        let embedder = Embedder::shared(dir.path()).unwrap();
        let v = embedder.embed("my cat is called Miso").unwrap();
        assert_eq!(v.len(), EMBEDDING_DIM);
        // A second caller gets the already-loaded model, not a reload.
        let again = Embedder::shared(dir.path()).unwrap();
        assert!(Arc::ptr_eq(&embedder, &again));
    }

    #[test]
    #[allow(clippy::cast_precision_loss)] // loop index 0..384, exact in f32
    fn blob_roundtrip_preserves_values() {
        let mut v = [0f32; EMBEDDING_DIM];
        for (i, x) in v.iter_mut().enumerate() {
            *x = (i as f32).mul_add(0.001, -0.2);
        }
        let blob = embedding_to_blob(&v);
        assert_eq!(blob.len(), EMBEDDING_BLOB_LEN);
        let back = embedding_from_blob(&blob).expect("valid blob");
        // Exact bit-for-bit equality is the point of a codec round-trip test.
        #[allow(clippy::float_cmp)]
        {
            assert_eq!(v, back);
        }
    }

    #[test]
    fn wrong_length_blob_is_rejected() {
        let bad = vec![0u8; 10];
        assert!(embedding_from_blob(&bad).is_err());
    }
}
