use std::{
    fs::File,
    io::{BufReader, Read},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

use hamnava_net::NetClient;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::{
    models::{fetch, Artifact},
    AudioError,
};

const MANIFEST: &str = include_str!("../../cohere-model-manifest.json");

/// The single pinned GGUF the dictation backend loads.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct CohereArtifact {
    /// File name inside the model directory.
    pub name: String,
    /// Immutable download URL (pinned to a repository revision).
    pub url: String,
    /// Exact size in bytes.
    pub bytes: u64,
    /// Lower-case hex SHA-256 of the file.
    pub sha256: String,
}

impl CohereArtifact {
    /// Returns the pinned Cohere Transcribe 2 Nano (`Q5_K_M`) artifact.
    ///
    /// # Errors
    /// Returns [`AudioError::Integrity`] if the compiled-in manifest is malformed.
    ///
    /// # Examples
    /// ```
    /// let artifact = hamnava_audio::cohere::CohereArtifact::pinned()?;
    /// assert!(artifact.name.ends_with(".gguf"));
    /// # Ok::<(), hamnava_audio::AudioError>(())
    /// ```
    pub fn pinned() -> Result<Self, AudioError> {
        serde_json::from_str(MANIFEST).map_err(|_| AudioError::Integrity)
    }
}

/// Local Cohere Transcribe model directory; downloads only through [`Self::install`].
pub struct CohereAssets(PathBuf);

/// A model file whose size and SHA-256 matched the pinned manifest.
pub struct VerifiedCohereModel(pub(super) PathBuf);

impl VerifiedCohereModel {
    /// Path of the verified GGUF file.
    ///
    /// # Examples
    /// ```no_run
    /// # fn demo(model: &hamnava_audio::cohere::VerifiedCohereModel) {
    /// println!("{}", model.path().display());
    /// # }
    /// ```
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl CohereAssets {
    /// Creates a local model locator without performing I/O.
    ///
    /// # Examples
    /// ```
    /// let _assets = hamnava_audio::cohere::CohereAssets::new("models".into());
    /// ```
    #[must_use]
    pub const fn new(root: PathBuf) -> Self {
        Self(root)
    }

    /// Checks the size and SHA-256 of the pinned model file.
    ///
    /// # Errors
    /// Returns [`AudioError::ModelMissing`] for a missing file and
    /// [`AudioError::Integrity`] for a modified or truncated one.
    ///
    /// # Examples
    /// ```no_run
    /// use hamnava_audio::cohere::CohereAssets;
    /// let _model = CohereAssets::new("models/cohere".into()).verified_model()?;
    /// # Ok::<(), hamnava_audio::AudioError>(())
    /// ```
    pub fn verified_model(&self) -> Result<VerifiedCohereModel, AudioError> {
        let artifact = CohereArtifact::pinned()?;
        let path = self.0.join(&artifact.name);
        verify(&path, artifact.bytes, &artifact.sha256)?;
        Ok(VerifiedCohereModel(path))
    }

    /// Downloads the pinned model, resuming an earlier partial download.
    ///
    /// # Errors
    /// Returns cancellation, network, I/O or integrity failures.
    ///
    /// # Examples
    /// ```no_run
    /// # async fn demo(client: &hamnava_net::NetClient) -> Result<(), hamnava_audio::AudioError> {
    /// use hamnava_audio::cohere::CohereAssets;
    /// let cancel = std::sync::atomic::AtomicBool::new(false);
    /// CohereAssets::new("models/cohere".into())
    ///     .install(client, &cancel, |fraction| println!("{fraction}"))
    ///     .await?;
    /// # Ok(()) }
    /// ```
    pub async fn install(
        &self,
        client: &NetClient,
        cancel: &AtomicBool,
        progress: impl Fn(f32),
    ) -> Result<PathBuf, AudioError> {
        std::fs::create_dir_all(&self.0)?;
        let pinned = CohereArtifact::pinned()?;
        let artifact = Artifact {
            filename: pinned.name,
            url: pinned.url,
            // The revision is part of the pinned URL.
            revision: String::new(),
            bytes: pinned.bytes,
            sha256: pinned.sha256,
        };
        fetch(client, &self.0, &artifact, cancel, progress).await
    }

    /// Reports whether the model file is there at full size, without hashing it.
    ///
    /// # Examples
    /// ```
    /// use hamnava_audio::cohere::CohereAssets;
    /// assert!(!CohereAssets::new("no-such-folder".into()).is_present());
    /// ```
    #[must_use]
    pub fn is_present(&self) -> bool {
        self.check_present().is_ok()
    }

    /// Cheap check that the model file is there at full size, without hashing it.
    pub(super) fn check_present(&self) -> Result<(), AudioError> {
        let artifact = CohereArtifact::pinned()?;
        open_sized(&self.0.join(&artifact.name), artifact.bytes).map(drop)
    }
}

fn open_sized(path: &Path, bytes: u64) -> Result<File, AudioError> {
    let file = File::open(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            AudioError::ModelMissing
        } else {
            error.into()
        }
    })?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() != bytes {
        return Err(AudioError::Integrity);
    }
    Ok(file)
}

fn verify(path: &Path, bytes: u64, sha256: &str) -> Result<(), AudioError> {
    let file = open_sized(path, bytes)?;
    let mut reader = BufReader::with_capacity(1 << 20, file).take(bytes.saturating_add(1));
    let mut hash = Sha256::new();
    let read = std::io::copy(&mut reader, &mut hash)?;
    if read != bytes || format!("{:x}", hash.finalize()) != sha256 {
        return Err(AudioError::Integrity);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_cancelled_install_only_makes_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("dictation").join("model");
        let result = CohereAssets::new(root.clone())
            .install(
                &hamnava_net::NetClient::new().unwrap(),
                &std::sync::atomic::AtomicBool::new(true),
                |_| {},
            )
            .await;
        assert!(matches!(result, Err(AudioError::Cancelled)));
        assert_eq!(std::fs::read_dir(root).unwrap().count(), 0);
    }
}
