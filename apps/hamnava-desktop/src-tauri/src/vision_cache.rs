//! Positive-only local records for exact provider/model image verification.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use hamnava_core::ProviderId;
use serde::{Deserialize, Serialize};
use url::Url;

const CACHE_VERSION: u32 = 1;
const MAX_CACHE_BYTES: u64 = 1024 * 1024;
const MAX_CACHE_ENTRIES: usize = 10_000;
const MAX_MODEL_ID_BYTES: usize = 1_024;
static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

/// Exact provider, canonical endpoint, and model identifier for a positive result.
///
/// # Examples
/// ```ignore
/// let key = VisionCacheKey::new(provider, endpoint, model)?;
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisionCacheKey {
    provider: ProviderId,
    endpoint: String,
    model: String,
}

impl VisionCacheKey {
    /// Constructs a canonical, credential-free cache key.
    pub(crate) fn new(
        provider: ProviderId,
        endpoint: &str,
        model: &str,
    ) -> Result<Self, CacheError> {
        if model.trim().is_empty()
            || model.len() > MAX_MODEL_ID_BYTES
            || model.chars().any(char::is_control)
        {
            return Err(CacheError::InvalidKey);
        }
        let endpoint = if provider == ProviderId::Anthropic {
            "https://api.anthropic.com".to_string()
        } else {
            canonical_endpoint(endpoint)?
        };
        Ok(Self {
            provider,
            endpoint,
            model: model.to_string(),
        })
    }
}

/// Safe error returned when a positive cache entry cannot be stored.
///
/// # Examples
/// ```ignore
/// let error = CacheError::TooLarge;
/// ```
#[derive(Debug, thiserror::Error)]
pub enum CacheError {
    /// The requested provider, endpoint, or model is not a valid cache target.
    #[error("invalid image capability cache target")]
    InvalidKey,
    /// The positive cache could not be persisted atomically.
    #[error("image capability cache could not be persisted")]
    Persistence(#[source] io::Error),
    /// The cache exceeded its bounded entry or serialized size limit.
    #[error("image capability cache exceeded its size limit")]
    TooLarge,
}

/// Versioned cache containing only successful image-support checks.
///
/// # Examples
/// ```ignore
/// let cache = VisionCache::open(cache_path);
/// ```
pub struct VisionCache {
    path: PathBuf,
    entries: Mutex<Vec<VisionCacheKey>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CacheFile {
    version: u32,
    entries: Vec<VisionCacheKey>,
}

impl VisionCache {
    /// Opens a cache; a missing, corrupt, or unsupported file starts empty.
    pub(crate) fn open(path: PathBuf) -> Self {
        Self {
            entries: Mutex::new(load_entries(&path)),
            path,
        }
    }

    /// Checks the dynamic positives and exact bundled seed allowlist.
    pub(crate) fn contains(&self, key: &VisionCacheKey) -> bool {
        if is_seeded(key) {
            return true;
        }
        let entries = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        entries.contains(key)
    }

    /// Atomically persists a positive result; negative and unverified results
    /// have no representation in this cache API.
    pub(crate) fn insert_positive(&self, key: VisionCacheKey) -> Result<(), CacheError> {
        if is_seeded(&key) {
            return Ok(());
        }
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if entries.contains(&key) {
            return Ok(());
        }
        if entries.len() >= MAX_CACHE_ENTRIES {
            return Err(CacheError::TooLarge);
        }
        let mut updated = entries.clone();
        updated.push(key);
        updated.sort_by(|left, right| {
            provider_name(left.provider)
                .cmp(provider_name(right.provider))
                .then_with(|| left.endpoint.cmp(&right.endpoint))
                .then_with(|| left.model.cmp(&right.model))
        });
        persist_entries(&self.path, &updated)?;
        *entries = updated;
        drop(entries);
        Ok(())
    }
}

fn canonical_endpoint(endpoint: &str) -> Result<String, CacheError> {
    let mut url = Url::parse(endpoint).map_err(|_| CacheError::InvalidKey)?;
    if url.query().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.host_str().is_none()
        || !matches!(url.scheme(), "https" | "http")
    {
        return Err(CacheError::InvalidKey);
    }
    let path = url.path().trim_end_matches('/').to_string();
    if path.is_empty() {
        return Ok(url.origin().ascii_serialization());
    }
    url.set_path(&path);
    Ok(url.to_string())
}

fn load_entries(path: &Path) -> Vec<VisionCacheKey> {
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_CACHE_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() as u64 > MAX_CACHE_BYTES
    {
        return Vec::new();
    }
    let Ok(cache) = serde_json::from_slice::<CacheFile>(&bytes) else {
        return Vec::new();
    };
    if cache.version != CACHE_VERSION || cache.entries.len() > MAX_CACHE_ENTRIES {
        return Vec::new();
    }
    let mut entries = Vec::new();
    for key in cache.entries {
        let valid = VisionCacheKey::new(key.provider, &key.endpoint, &key.model)
            .is_ok_and(|canonical| canonical == key);
        if valid && !entries.contains(&key) {
            entries.push(key);
        } else if !valid {
            return Vec::new();
        }
    }
    entries
}

fn persist_entries(path: &Path, entries: &[VisionCacheKey]) -> Result<(), CacheError> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(CacheError::Persistence)?;
    let bytes = serde_json::to_vec(&CacheFile {
        version: CACHE_VERSION,
        entries: entries.to_vec(),
    })
    .map_err(|error| CacheError::Persistence(io::Error::other(error)))?;
    if bytes.len() as u64 > MAX_CACHE_BYTES {
        return Err(CacheError::TooLarge);
    }

    let name = path
        .file_name()
        .unwrap_or_else(|| OsStr::new("vision-cache"))
        .to_string_lossy();
    let mut temporary = None;
    for _ in 0..32 {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{name}.{}.{}.tmp", std::process::id(), id));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                temporary = Some((candidate, file));
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(CacheError::Persistence(error)),
        }
    }
    let Some((temporary_path, mut file)) = temporary else {
        return Err(CacheError::Persistence(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not allocate a temporary cache file",
        )));
    };

    let result = file
        .write_all(&bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| {
            drop(file);
            fs::rename(&temporary_path, path)
        });
    if result.is_err() {
        let _ = fs::remove_file(temporary_path);
    }
    result.map_err(CacheError::Persistence)
}

const fn provider_name(provider: ProviderId) -> &'static str {
    match provider {
        ProviderId::Ollama => "ollama",
        ProviderId::Anthropic => "anthropic",
        ProviderId::OpenAiCompat => "open_ai_compat",
        ProviderId::CustomApi => "custom_api",
        ProviderId::Credits => "credits",
    }
}

fn is_seeded(key: &VisionCacheKey) -> bool {
    matches!(
        (key.provider, key.endpoint.as_str(), key.model.as_str()),
        (
            ProviderId::OpenAiCompat,
            "https://openrouter.ai/api/v1",
            "openai/gpt-4o-mini"
                | "anthropic/claude-sonnet-4.6"
                | "google/gemini-3.8-flash"
                | "qwen/qwen3-vl-8b-instruct"
        ) | (
            ProviderId::Anthropic,
            "https://api.anthropic.com",
            "claude-opus-5-5" | "claude-sonnet-5-5"
        ) | (
            ProviderId::CustomApi,
            "https://generativelanguage.googleapis.com/v1beta/interactions",
            "gemini-3.8-flash"
        ) | (
            ProviderId::Ollama,
            "http://127.0.0.1:11434",
            "gemma3:4b"
                | "llama3.2-vision:11b"
                | "qwen2.5vl:7b"
                | "qwen3-vl:8b"
                | "mistral-small3.1:24b"
        )
    )
}

#[cfg(test)]
mod tests {
    use std::fs;

    use hamnava_core::ProviderId;
    use proptest::prelude::*;
    use tempfile::tempdir;

    use super::{canonical_endpoint, VisionCache, VisionCacheKey};

    fn key(provider: ProviderId, endpoint: &str, model: &str) -> VisionCacheKey {
        VisionCacheKey::new(provider, endpoint, model).expect("valid cache target")
    }

    proptest! {
        #[test]
        fn endpoint_canonicalization_is_idempotent(
            host in "[a-z][a-z0-9]{0,12}",
            path in "[a-z]{1,10}",
            port in 1u16..=65535,
        ) {
            let endpoint = format!("https://{host}.example:{port}/v1/{path}/");
            let canonical = canonical_endpoint(&endpoint).expect("generated URL is valid");
            let normalized = canonical_endpoint(&canonical).expect("canonical URL is valid");

            prop_assert_eq!(&normalized, &canonical);
            prop_assert!(!canonical.ends_with('/'));
        }
    }

    #[test]
    fn endpoint_keys_reject_embedded_credentials_and_queries() {
        assert!(canonical_endpoint("https://user:secret@example.com/v1").is_err());
        assert!(canonical_endpoint("https://example.com/v1?key=secret").is_err());
    }

    #[test]
    fn missing_and_corrupt_cache_files_start_empty() {
        let directory = tempdir().expect("temporary directory");
        let path = directory.path().join("vision.json");
        let model = key(
            ProviderId::Ollama,
            "http://127.0.0.1:11434",
            "unseeded-vision-model",
        );

        assert!(!VisionCache::open(path.clone()).contains(&model));
        fs::write(&path, b"{corrupt json").expect("write corrupt fixture");
        assert!(!VisionCache::open(path).contains(&model));
    }

    #[test]
    fn insert_persists_only_the_positive_target_as_versioned_json() {
        let directory = tempdir().expect("temporary directory");
        let path = directory.path().join("vision.json");
        let model = key(
            ProviderId::Ollama,
            "http://127.0.0.1:11434/",
            "acme/vision-model",
        );
        let cache = VisionCache::open(path.clone());

        cache
            .insert_positive(model.clone())
            .expect("persist verified target");

        assert!(cache.contains(&model));
        assert!(VisionCache::open(path.clone()).contains(&model));
        let bytes = fs::read(path).expect("read cache file");
        let value: serde_json::Value = serde_json::from_slice(&bytes).expect("versioned JSON");
        assert_eq!(value["version"], 1);
        assert_eq!(value["entries"].as_array().map(Vec::len), Some(1));
        assert!(!String::from_utf8_lossy(&bytes).contains("secret"));
        assert!(!String::from_utf8_lossy(&bytes).contains("prompt"));
    }

    #[test]
    fn positive_cache_entries_are_scoped_by_provider_endpoint_and_exact_model_id() {
        let directory = tempdir().expect("temporary directory");
        let cache = VisionCache::open(directory.path().join("vision.json"));
        let verified = key(
            ProviderId::OpenAiCompat,
            "https://openrouter.ai/api/v1/",
            "acme/vision-model",
        );
        cache
            .insert_positive(verified.clone())
            .expect("persist verified target");
        let second = key(
            ProviderId::OpenAiCompat,
            "https://another-provider.example/v1",
            "acme/another-vision-model",
        );
        cache
            .insert_positive(second.clone())
            .expect("atomically replace the prior cache file");

        assert!(cache.contains(&verified));
        let reloaded = VisionCache::open(directory.path().join("vision.json"));
        assert!(reloaded.contains(&verified));
        assert!(reloaded.contains(&second));
        assert!(!cache.contains(&key(
            ProviderId::OpenAiCompat,
            "https://other.example/api/v1",
            "acme/vision-model",
        )));
        assert!(!cache.contains(&key(
            ProviderId::OpenAiCompat,
            "https://openrouter.ai/api/v1",
            "acme/vision-model-preview",
        )));
        assert!(!cache.contains(&key(
            ProviderId::CustomApi,
            "https://openrouter.ai/api/v1",
            "acme/vision-model",
        )));
        assert!(cache.contains(&key(
            ProviderId::OpenAiCompat,
            "https://openrouter.ai/api/v1",
            "acme/vision-model",
        )));
    }

    #[test]
    fn bundled_positive_seeds_use_exact_provider_endpoint_and_model_ids() {
        let directory = tempdir().expect("temporary directory");
        let cache = VisionCache::open(directory.path().join("vision.json"));

        for model in [
            "openai/gpt-4o-mini",
            "anthropic/claude-sonnet-4.6",
            "google/gemini-3.8-flash",
            "qwen/qwen3-vl-8b-instruct",
        ] {
            assert!(cache.contains(&key(
                ProviderId::OpenAiCompat,
                "https://openrouter.ai/api/v1",
                model,
            )));
        }
        for model in ["claude-opus-5-5", "claude-sonnet-5-5"] {
            assert!(cache.contains(&key(ProviderId::Anthropic, "", model,)));
        }
        assert!(cache.contains(&key(
            ProviderId::CustomApi,
            "https://generativelanguage.googleapis.com/v1beta/interactions",
            "gemini-3.8-flash",
        )));
        for model in [
            "gemma3:4b",
            "llama3.2-vision:11b",
            "qwen2.5vl:7b",
            "qwen3-vl:8b",
            "mistral-small3.1:24b",
        ] {
            assert!(cache.contains(&key(ProviderId::Ollama, "http://127.0.0.1:11434", model,)));
        }

        assert!(!cache.contains(&key(
            ProviderId::OpenAiCompat,
            "https://openrouter.ai/api/v1",
            "openai/gpt-4o-mini-preview",
        )));
        assert!(!cache.contains(&key(
            ProviderId::OpenAiCompat,
            "https://other.example/api/v1",
            "openai/gpt-4o-mini",
        )));
        assert!(!cache.contains(&key(
            ProviderId::Ollama,
            "http://127.0.0.1:11434",
            "qwen3-vl:8b-instruct",
        )));
        assert!(!cache.contains(&key(
            ProviderId::CustomApi,
            "https://api.z.ai/api/paas/v4/chat/completions",
            "glm-5.3",
        )));
    }

    #[test]
    fn failed_atomic_write_does_not_add_a_positive_entry_in_memory() {
        let directory = tempdir().expect("temporary directory");
        let blocker = directory.path().join("not-a-directory");
        fs::write(&blocker, b"file").expect("create blocking file");
        let cache = VisionCache::open(blocker.join("vision.json"));
        let model = key(
            ProviderId::Ollama,
            "http://127.0.0.1:11434",
            "unseeded-vision-model",
        );

        assert!(cache.insert_positive(model.clone()).is_err());
        assert!(!cache.contains(&model));
    }
}
