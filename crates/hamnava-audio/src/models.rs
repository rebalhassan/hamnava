//! Explicit, resumable installation of immutable, hash-verified local models.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, PoisonError,
};

use hamnava_net::{AllowedHost, NetClient, NetError, NetPolicy};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use url::Url;

use crate::{AudioError, ModelId};

/// An immutable, size- and hash-pinned model artifact.
#[derive(Clone, Debug, Deserialize)]
pub struct Artifact {
    /// Private on-disk filename.
    pub filename: String,
    /// Pinned HTTPS source.
    pub url: String,
    /// Immutable upstream revision.
    pub revision: String,
    /// Exact artifact bytes.
    pub bytes: u64,
    /// Independently verified SHA-256.
    pub sha256: String,
}

/// Verifies a completed artifact, deleting corrupt bytes.
///
/// # Errors
/// Returns model-missing, I/O, or integrity failures.
pub fn verify_artifact(path: &Path, artifact: &Artifact) -> Result<(), AudioError> {
    if !path.exists() {
        return Err(AudioError::ModelMissing);
    }
    let metadata = std::fs::symlink_metadata(path)?;
    let valid_type = metadata.is_file() && !metadata.file_type().is_symlink();
    if valid_type && metadata.len() == artifact.bytes {
        let mut file = std::fs::File::open(path)?;
        let mut hash = Sha256::new();
        let mut buffer = [0u8; 8192];
        loop {
            let read = file.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            hash.update(&buffer[..read]);
        }
        if format!("{:x}", hash.finalize()) == artifact.sha256 {
            return Ok(());
        }
    }
    if metadata.is_file() || metadata.file_type().is_symlink() {
        std::fs::remove_file(path)?;
    }
    Err(AudioError::Integrity)
}

/// Validates strong-ETag resume responses against already-downloaded bytes.
#[must_use]
pub fn valid_resume(
    status: u16,
    range: Option<&str>,
    etag: Option<&str>,
    saved_etag: Option<&str>,
    offset: u64,
    total: u64,
) -> bool {
    if status != 206 || offset >= total {
        return false;
    }
    let (Some(etag), Some(saved)) = (etag, saved_etag) else {
        return false;
    };
    if etag != saved || etag.starts_with("W/") {
        return false;
    }
    let Some(range) = range.and_then(|r| r.strip_prefix("bytes ")) else {
        return false;
    };
    let Some((span, length)) = range.split_once('/') else {
        return false;
    };
    let Some((start, end)) = span.split_once('-') else {
        return false;
    };
    start.parse::<u64>().ok() == Some(offset)
        && end.parse::<u64>().ok() == total.checked_sub(1)
        && length.parse::<u64>().ok() == Some(total)
}

/// Installation state, never a transcript/audio payload.
#[derive(Clone, Debug, Default, Serialize)]
pub struct ModelStatus {
    /// Both Whisper and VAD artifacts are available.
    pub installed: bool,
    /// Explicit installation in progress.
    pub downloading: bool,
    /// Overall completion fraction.
    pub progress: f32,
    /// Sanitized user-facing failure.
    pub error: Option<String>,
}

/// Private local storage shared by setup and the inference worker.
pub struct ModelStore {
    root: PathBuf,
    client: Arc<NetClient>,
    artifacts: Vec<Artifact>,
    verified: Mutex<std::collections::HashMap<PathBuf, (u64, std::time::SystemTime)>>,
    installing: tokio::sync::Mutex<()>,
}

const fn index(model: ModelId) -> usize {
    match model.whisper() {
        ModelId::SmallEnQ5 => 1,
        ModelId::BaseEnQ5 | ModelId::CohereNano => 0,
    }
}

impl ModelStore {
    /// Opens user-private model storage without initiating network traffic.
    ///
    /// # Errors
    /// Returns an I/O or malformed built-in manifest failure.
    pub fn new(root: PathBuf, client: Arc<NetClient>) -> Result<Self, AudioError> {
        std::fs::create_dir_all(&root)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700))?;
        }
        let artifacts = serde_json::from_str(include_str!("../model-manifest.json"))
            .map_err(|_| AudioError::Integrity)?;
        Ok(Self {
            root,
            client,
            artifacts,
            verified: Mutex::new(std::collections::HashMap::new()),
            installing: tokio::sync::Mutex::new(()),
        })
    }

    fn artifact(&self, model: ModelId) -> Result<&Artifact, AudioError> {
        self.artifacts
            .get(index(model))
            .ok_or(AudioError::Integrity)
    }
    fn vad(&self) -> Result<&Artifact, AudioError> {
        self.artifacts.get(2).ok_or(AudioError::Integrity)
    }

    fn cached_verify(&self, artifact: &Artifact) -> Result<(), AudioError> {
        let path = self.root.join(&artifact.filename);
        if !path.exists() {
            return Err(AudioError::ModelMissing);
        }
        let metadata = std::fs::symlink_metadata(&path)?;
        let stamp = (metadata.len(), metadata.modified()?);
        let mut cache = self.verified.lock().unwrap_or_else(PoisonError::into_inner);
        if metadata.is_file()
            && !metadata.file_type().is_symlink()
            && cache.get(&path) == Some(&stamp)
        {
            return Ok(());
        }
        cache.remove(&path);
        verify_artifact(&path, artifact)?;
        let after = std::fs::symlink_metadata(&path)?;
        if (after.len(), after.modified()?) == stamp {
            cache.insert(path, stamp);
        }
        drop(cache);
        Ok(())
    }

    /// Returns verified setup status, cached until file size/mtime changes. Whoever
    /// runs the download fills in its progress.
    /// Loading always performs an independent full integrity check.
    #[must_use]
    pub fn status(&self, model: ModelId) -> ModelStatus {
        let mut status = ModelStatus::default();
        let verified = self
            .artifact(model)
            .and_then(|artifact| self.cached_verify(artifact))
            .and_then(|()| self.vad())
            .and_then(|artifact| self.cached_verify(artifact));
        status.installed = verified.is_ok();
        if matches!(verified, Err(AudioError::Integrity)) {
            status.error =
                Some("Local model is corrupt. Download it again to repair voice input.".into());
        } else if verified.is_err() && !matches!(verified, Err(AudioError::ModelMissing)) {
            status.error = Some(
                "Couldn't verify the local voice model. Check its storage or download it again."
                    .into(),
            );
        }
        status
    }

    /// Returns an integrity-verified Whisper file, or deletes corrupt storage.
    ///
    /// # Errors
    /// Returns missing/corrupt model or I/O failures.
    pub fn verified_path(&self, model: ModelId) -> Result<PathBuf, AudioError> {
        let artifact = self.artifact(model)?;
        let path = self.root.join(&artifact.filename);
        verify_artifact(&path, artifact)?;
        self.verified_vad_path()?;
        Ok(path)
    }

    /// Returns the verified Silero artifact.
    ///
    /// # Errors
    /// Returns missing/corrupt model or I/O failures.
    pub fn verified_vad_path(&self) -> Result<PathBuf, AudioError> {
        let artifact = self.vad()?;
        let path = self.root.join(&artifact.filename);
        verify_artifact(&path, artifact)?;
        Ok(path)
    }

    /// Installs VAD and the selected model with safe resume, reporting the overall fraction.
    ///
    /// # Errors
    /// Returns cancellation, network, I/O or integrity failures.
    ///
    /// # Examples
    /// ```no_run
    /// # async fn demo(store: hamnava_audio::models::ModelStore) -> Result<(), hamnava_audio::AudioError> {
    /// let cancel = std::sync::atomic::AtomicBool::new(false);
    /// store
    ///     .install(hamnava_audio::ModelId::BaseEnQ5, &cancel, |fraction| println!("{fraction}"))
    ///     .await?;
    /// # Ok(()) }
    /// ```
    pub async fn install(
        &self,
        model: ModelId,
        cancel: &AtomicBool,
        progress: impl Fn(f32) + Sync,
    ) -> Result<PathBuf, AudioError> {
        let _guard = self.installing.lock().await;
        self.download(self.vad()?, cancel, |p| progress(p * 0.05))
            .await?;
        self.download(self.artifact(model)?, cancel, |p| {
            progress(p.mul_add(0.95, 0.05));
        })
        .await
    }

    async fn download(
        &self,
        artifact: &Artifact,
        cancel: &AtomicBool,
        progress: impl Fn(f32),
    ) -> Result<PathBuf, AudioError> {
        fetch(&self.client, &self.root, artifact, cancel, progress).await
    }

    /// Installs only the voice detector, for a model that brings its own recognizer.
    ///
    /// # Errors
    /// Returns cancellation, network, I/O or integrity failures.
    ///
    /// # Examples
    /// ```no_run
    /// # async fn demo(store: hamnava_audio::models::ModelStore) -> Result<(), hamnava_audio::AudioError> {
    /// let cancel = std::sync::atomic::AtomicBool::new(false);
    /// store.install_vad(&cancel).await?;
    /// # Ok(()) }
    /// ```
    pub async fn install_vad(&self, cancel: &AtomicBool) -> Result<PathBuf, AudioError> {
        let _guard = self.installing.lock().await;
        self.download(self.vad()?, cancel, |_| {}).await
    }

    /// Whether `model`'s file is there at full size, without hashing it.
    ///
    /// # Examples
    /// ```no_run
    /// # fn demo(store: &hamnava_audio::models::ModelStore) {
    /// let _downloaded = store.is_present(hamnava_audio::ModelId::BaseEnQ5);
    /// # }
    /// ```
    #[must_use]
    pub fn is_present(&self, model: ModelId) -> bool {
        self.artifact(model).is_ok_and(|artifact| {
            std::fs::metadata(self.root.join(&artifact.filename))
                .is_ok_and(|file| file.is_file() && file.len() == artifact.bytes)
        })
    }

    /// Whether the verified voice detector is installed, cached until the file changes.
    ///
    /// # Examples
    /// ```no_run
    /// # fn demo(store: &hamnava_audio::models::ModelStore) {
    /// if !store.vad_installed() {
    ///     println!("pauses can't be found yet");
    /// }
    /// # }
    /// ```
    #[must_use]
    pub fn vad_installed(&self) -> bool {
        self.vad()
            .and_then(|artifact| self.cached_verify(artifact))
            .is_ok()
    }
}

/// Downloads `artifact` into `root`, resuming a partial file and publishing only verified bytes.
// A single installation transaction keeps resume/integrity/rename ordering visible.
#[allow(clippy::too_many_lines)]
pub(crate) async fn fetch(
    client: &NetClient,
    root: &Path,
    artifact: &Artifact,
    cancel: &AtomicBool,
    progress: impl Fn(f32),
) -> Result<PathBuf, AudioError> {
    if cancel.load(Ordering::Acquire) {
        return Err(AudioError::Cancelled);
    }
    let path = root.join(&artifact.filename);
    if path.exists() && verify_artifact(&path, artifact).is_ok() {
        progress(1.0);
        return Ok(path);
    }
    let partial = path.with_extension("partial");
    let tag_path = path.with_extension("etag");
    // Reject symlink partials before opening private writable files.
    for file in [&partial, &tag_path] {
        if std::fs::symlink_metadata(file).is_ok_and(|m| m.file_type().is_symlink()) {
            std::fs::remove_file(file)?;
        }
    }
    let offset = std::fs::metadata(&partial).map_or(0, |m| m.len());
    let saved = std::fs::read_to_string(&tag_path).ok();
    let can_resume = offset > 0
        && offset < artifact.bytes
        && saved.as_deref().is_some_and(|tag| !tag.starts_with("W/"));
    let range = format!("bytes={offset}-");
    let headers: Vec<(&str, &str)> = if can_resume {
        vec![
            ("range", range.as_str()),
            ("if-range", saved.as_deref().unwrap_or("")),
        ]
    } else {
        Vec::new()
    };
    let mut response = model_request(client, &artifact.url, &headers).await?;
    let etag = response
        .headers()
        .get("etag")
        .and_then(|h| h.to_str().ok())
        .map(str::to_owned);
    let resume = can_resume
        && valid_resume(
            response.status().as_u16(),
            response
                .headers()
                .get("content-range")
                .and_then(|h| h.to_str().ok()),
            etag.as_deref(),
            saved.as_deref(),
            offset,
            artifact.bytes,
        );
    if can_resume && !resume && response.status().as_u16() == 206 {
        response = model_request(client, &artifact.url, &[]).await?;
    }
    if (!resume && response.status().as_u16() != 200)
        || (resume && response.status().as_u16() != 206)
    {
        // A busy or failing server is worth a retry; any other answer isn't the file.
        return Err(response
            .error_for_status()
            .map_or_else(|err| NetError::from(err).into(), |_| AudioError::Integrity));
    }
    let mut options = tokio::fs::OpenOptions::new();
    options
        .create(true)
        .write(true)
        .append(resume)
        .truncate(!resume);
    #[cfg(unix)]
    {
        options.mode(0o600);
    }
    let mut file = options.open(&partial).await?;
    if let Some(tag) = response
        .headers()
        .get("etag")
        .and_then(|h| h.to_str().ok())
        .filter(|tag| !tag.starts_with("W/"))
    {
        let mut tags = tokio::fs::OpenOptions::new();
        tags.create(true).write(true).truncate(true);
        #[cfg(unix)]
        {
            tags.mode(0o600);
        }
        let mut meta = tags.open(&tag_path).await?;
        meta.write_all(tag.as_bytes()).await?;
    } else {
        let _ = tokio::fs::remove_file(&tag_path).await;
    }
    let mut downloaded = if resume { offset } else { 0 };
    loop {
        if cancel.load(Ordering::Acquire) {
            file.flush().await?;
            return Err(AudioError::Cancelled);
        }
        let chunk = tokio::select! {
            value = response.chunk() => value.map_err(|error| AudioError::Network(error.into()))?,
            () = tokio::time::sleep(std::time::Duration::from_millis(200)) => { continue; }
        };
        let Some(chunk) = chunk else {
            break;
        };
        downloaded = downloaded
            .checked_add(u64::try_from(chunk.len()).map_err(|_| AudioError::Integrity)?)
            .ok_or(AudioError::Integrity)?;
        if downloaded > artifact.bytes {
            drop(file);
            let _ = tokio::fs::remove_file(&partial).await;
            return Err(AudioError::Integrity);
        }
        file.write_all(&chunk).await?;
        #[allow(clippy::cast_precision_loss)]
        // fraction only; exact byte counts use checked integers.
        progress((downloaded as f32 / artifact.bytes as f32).clamp(0.0, 1.0));
    }
    file.sync_all().await?;
    drop(file);
    verify_artifact(&partial, artifact)?;
    if cancel.load(Ordering::Acquire) {
        return Err(AudioError::Cancelled);
    }
    tokio::fs::rename(&partial, &path).await?;
    let _ = tokio::fs::remove_file(&tag_path).await;
    progress(1.0);
    Ok(path)
}

/// Hugging Face redirects to its own CDN hosts, which differ by region.
fn trusted_host(host: &str) -> bool {
    host == "raw.githubusercontent.com"
        || ["huggingface.co", "hf.co"].iter().any(|domain| {
            host.strip_suffix(domain)
                .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
        })
}

async fn model_request(
    client: &NetClient,
    raw: &str,
    headers: &[(&str, &str)],
) -> Result<impl_response::Response, AudioError> {
    let mut url = Url::parse(raw).map_err(|_| AudioError::Integrity)?;
    for _ in 0..5 {
        let host = url.host_str().ok_or(AudioError::Integrity)?;
        let allowed = trusted_host(host);
        #[cfg(test)]
        let allowed = allowed || host == "127.0.0.1";
        #[cfg(not(test))]
        if url.scheme() != "https" {
            return Err(AudioError::Integrity);
        }
        if !allowed {
            return Err(AudioError::Integrity);
        }
        let policy = NetPolicy::new(Some(url.as_str()))?;
        let host = AllowedHost::parse(url.as_str(), &policy)?;
        let response = client.get_with_headers(&host, headers).await?;
        if !response.status().is_redirection() {
            return Ok(response);
        }
        let location = response
            .headers()
            .get("location")
            .and_then(|h| h.to_str().ok())
            .ok_or(AudioError::Integrity)?;
        url = url.join(location).map_err(|_| AudioError::Integrity)?;
    }
    Err(AudioError::Integrity)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn server(response: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let thread = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 4096];
            let count = stream.read(&mut request).unwrap();
            stream.write_all(response.as_bytes()).unwrap();
            String::from_utf8_lossy(&request[..count]).to_string()
        });
        (format!("http://{address}/fixture"), thread)
    }
    fn fixture(url: String) -> Artifact {
        Artifact {
            filename: "test.bin".into(),
            url,
            revision: "fixture".into(),
            bytes: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
        }
    }
    #[tokio::test]
    async fn cancel_keeps_only_private_partial() {
        let dir = tempfile::tempdir().unwrap();
        let store =
            ModelStore::new(dir.path().to_owned(), Arc::new(NetClient::new().unwrap())).unwrap();
        let (url, thread) = server(
            "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nETag: \"v1\"\r\nConnection: close\r\n\r\nabc",
        );
        let cancel = AtomicBool::new(false);
        assert!(matches!(
            store
                .download(&fixture(url), &cancel, |_| cancel
                    .store(true, Ordering::Release))
                .await,
            Err(AudioError::Cancelled)
        ));
        thread.join().unwrap();
        assert!(!dir.path().join("test.bin").exists());
        assert_eq!(
            std::fs::read(dir.path().join("test.partial")).unwrap(),
            b"abc"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(dir.path().join("test.partial"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
    }
    #[tokio::test]
    async fn actual_resume_and_atomic_install() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("test.partial"), b"a").unwrap();
        std::fs::write(dir.path().join("test.etag"), "\"v1\"").unwrap();
        let store =
            ModelStore::new(dir.path().to_owned(), Arc::new(NetClient::new().unwrap())).unwrap();
        let (url, thread) = server("HTTP/1.1 206 Partial Content\r\nContent-Length: 2\r\nContent-Range: bytes 1-2/3\r\nETag: \"v1\"\r\nConnection: close\r\n\r\nbc");
        let installed = store
            .download(&fixture(url), &AtomicBool::new(false), |_| {})
            .await
            .unwrap();
        let request = thread.join().unwrap().to_lowercase();
        assert!(request.contains("range: bytes=1-"));
        assert_eq!(std::fs::read(installed).unwrap(), b"abc");
        assert!(!dir.path().join("test.partial").exists());
    }
    /// An artifact of `body` whose pinned hash is right.
    fn artifact_of(filename: &str, url: String, body: &[u8]) -> Artifact {
        Artifact {
            filename: filename.into(),
            url,
            revision: "fixture".into(),
            bytes: body.len() as u64,
            sha256: format!("{:x}", Sha256::digest(body)),
        }
    }
    #[tokio::test]
    async fn fetch_resumes_a_partial_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("test.partial"), b"abcd").unwrap();
        std::fs::write(dir.path().join("test.etag"), "\"tag\"").unwrap();
        let (url, thread) = server("HTTP/1.1 206 Partial Content\r\nContent-Length: 4\r\nContent-Range: bytes 4-7/8\r\nETag: \"tag\"\r\nConnection: close\r\n\r\nefgh");
        let installed = fetch(
            &NetClient::new().unwrap(),
            dir.path(),
            &artifact_of("test.bin", url, b"abcdefgh"),
            &AtomicBool::new(false),
            |_| {},
        )
        .await
        .unwrap();
        let request = thread.join().unwrap().to_lowercase();
        assert!(request.contains("range: bytes=4-"));
        assert_eq!(std::fs::read(installed).unwrap(), b"abcdefgh");
    }
    #[tokio::test]
    async fn fetch_keeps_the_partial_file_after_cancel() {
        let dir = tempfile::tempdir().unwrap();
        // The body stops half way, as it would when someone clicks Cancel.
        let (url, thread) = server(
            "HTTP/1.1 200 OK\r\nContent-Length: 8\r\nETag: \"tag\"\r\nConnection: close\r\n\r\nabcd",
        );
        let cancel = AtomicBool::new(false);
        let result = fetch(
            &NetClient::new().unwrap(),
            dir.path(),
            &artifact_of("test.bin", url, b"abcdefgh"),
            &cancel,
            |_| cancel.store(true, Ordering::Release),
        )
        .await;
        thread.join().unwrap();
        assert!(matches!(result, Err(AudioError::Cancelled)));
        assert_eq!(
            std::fs::read(dir.path().join("test.partial")).unwrap(),
            b"abcd"
        );
    }
    #[tokio::test]
    async fn a_dropped_connection_is_a_network_error_that_can_resume() {
        let dir = tempfile::tempdir().unwrap();
        let (url, thread) = server(
            "HTTP/1.1 200 OK\r\nContent-Length: 8\r\nETag: \"tag\"\r\nConnection: close\r\n\r\nabcd",
        );
        let result = fetch(
            &NetClient::new().unwrap(),
            dir.path(),
            &artifact_of("test.bin", url, b"abcdefgh"),
            &AtomicBool::new(false),
            |_| {},
        )
        .await;
        thread.join().unwrap();
        assert!(matches!(result, Err(AudioError::Network(_))), "{result:?}");
        assert!(dir.path().join("test.partial").exists());
        assert!(dir.path().join("test.etag").exists());
    }
    #[tokio::test]
    async fn install_vad_fetches_only_the_voice_detector() {
        let dir = tempfile::tempdir().unwrap();
        let mut store =
            ModelStore::new(dir.path().to_owned(), Arc::new(NetClient::new().unwrap())).unwrap();
        let (url, thread) =
            server("HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc");
        store.artifacts[2] = artifact_of("silero_vad.onnx", url, b"abc");
        assert!(!store.vad_installed());
        store.install_vad(&AtomicBool::new(false)).await.unwrap();
        thread.join().unwrap();
        assert!(store.vad_installed());
        let files: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|file| file.unwrap().file_name())
            .collect();
        assert_eq!(files, ["silero_vad.onnx"]);
    }
    #[tokio::test]
    async fn a_server_error_is_a_network_error() {
        let dir = tempfile::tempdir().unwrap();
        let (url, thread) = server(
            "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        let result = fetch(
            &NetClient::new().unwrap(),
            dir.path(),
            &artifact_of("test.bin", url, b"abcdefgh"),
            &AtomicBool::new(false),
            |_| {},
        )
        .await;
        thread.join().unwrap();
        assert!(matches!(result, Err(AudioError::Network(_))), "{result:?}");
    }
    #[test]
    fn downloads_stay_on_the_model_hosts() {
        for host in [
            "huggingface.co",
            "us.aws.cdn.hf.co",
            "eu.aws.cdn.hf.co",
            "cas-bridge.xethub.hf.co",
            "cdn-lfs.huggingface.co",
            "raw.githubusercontent.com",
        ] {
            assert!(trusted_host(host), "{host}");
        }
        for host in [
            "evilhf.co",
            "huggingface.co.example.com",
            "evil.raw.githubusercontent.com",
        ] {
            assert!(!trusted_host(host), "{host}");
        }
    }
    #[tokio::test]
    async fn redirect_off_allowlist_is_rejected_without_request() {
        let (url, thread) = server("HTTP/1.1 302 Found\r\nContent-Length: 0\r\nLocation: https://evil.example/steal\r\nConnection: close\r\n\r\n");
        assert!(model_request(&NetClient::new().unwrap(), &url, &[])
            .await
            .is_err());
        thread.join().unwrap();
    }
}

// Response is re-exported by hamnava-net to keep a single HTTP client.
mod impl_response {
    pub use hamnava_net::Response;
}
