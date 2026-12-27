use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use hamnava_audio::cohere::{CohereArtifact, CohereAssets, CohereRecognizer, LANGUAGES};
use hamnava_platform::{Accelerator, Key};
use tauri::{AppHandle, Manager};
use tokio::{io::AsyncWriteExt, sync::Mutex};

use super::{Controller, Readiness};

const INSTALL_ERROR: &str = "Couldn't install the verified dictation model. Check your connection and available disk space, then try again.";
/// A download that delivers nothing for this long is abandoned.
const STALL: Duration = Duration::from_secs(60);
const MAX_REDIRECTS: usize = 5;
const DEFAULT_HOTKEY: &str = "Ctrl+Alt+D";
const DEFAULT_LANGUAGE: &str = "en";
/// Saved in place of a code when the model should detect the language.
const AUTO_LANGUAGE: &str = "auto";
const LEGACY_MOONSHINE: &str = "small-en-quantized_26_11_02";

#[derive(Default)]
pub struct Setup(Mutex<()>);

struct Paths {
    root: PathBuf,
}

impl Paths {
    fn resolve(app: &AppHandle) -> Result<Self, String> {
        let root = app
            .path()
            .app_local_data_dir()
            .map_err(|_| "Couldn't locate local app data.")?
            .join("dictation");
        Ok(Self { root })
    }

    fn model(&self) -> PathBuf {
        self.root.join(super::MODEL_FOLDER)
    }

    fn enabled(&self) -> PathBuf {
        self.root.join("enabled")
    }

    fn polish(&self) -> PathBuf {
        self.root.join("polish")
    }

    fn language(&self) -> PathBuf {
        self.root.join("language")
    }

    fn hotkey(&self) -> PathBuf {
        self.root.join("hotkey")
    }

    /// The saved shortcut, or the default when none (or a broken one) is saved.
    fn saved_hotkey(&self) -> String {
        std::fs::read_to_string(self.hotkey())
            .ok()
            .and_then(|saved| usable_hotkey(&saved).ok())
            .unwrap_or_else(|| DEFAULT_HOTKEY.to_owned())
    }
}

fn usable_language(language: &str) -> Option<&str> {
    let language = language.trim();
    (language == AUTO_LANGUAGE || LANGUAGES.contains(&language)).then_some(language)
}

/// The saved choice, or English when none (or an unknown one) is saved.
fn saved_language(path: &Path) -> String {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|saved| usable_language(&saved).map(str::to_owned))
        .unwrap_or_else(|| DEFAULT_LANGUAGE.to_owned())
}

/// The language to transcribe in, or `None` to detect it.
pub(crate) fn spoken_language(path: &Path) -> Option<String> {
    Some(saved_language(path)).filter(|language| language != AUTO_LANGUAGE)
}

/// Canonical form of a shortcut that won't swallow ordinary typing.
fn usable_hotkey(hotkey: &str) -> Result<String, String> {
    let parsed: Accelerator = hotkey
        .parse()
        .map_err(|error| format!("Invalid shortcut: {error}"))?;
    let held = parsed.modifiers;
    if held.ctrl || held.alt || held.super_key || matches!(parsed.key, Key::F(_)) {
        Ok(parsed.to_string())
    } else {
        Err("Include Ctrl, Alt or the Windows key, or use a function key.".into())
    }
}

async fn verified(path: PathBuf) -> bool {
    tauri::async_runtime::spawn_blocking(move || CohereAssets::new(path).verified_model().is_ok())
        .await
        .unwrap_or(false)
}

fn chunk_fits(received: u64, size: usize, expected: u64) -> Option<u64> {
    received
        .checked_add(u64::try_from(size).ok()?)
        .filter(|&total| total <= expected)
}

/// Hugging Face serves `resolve` URLs through redirects to its own CDN hosts.
fn trusted_host(host: &str) -> bool {
    ["huggingface.co", "hf.co"]
        .iter()
        .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")))
}

fn redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        let allowed =
            attempt.url().scheme() == "https" && attempt.url().host_str().is_some_and(trusted_host);
        if attempt.previous().len() >= MAX_REDIRECTS || !allowed {
            attempt.stop()
        } else {
            attempt.follow()
        }
    })
}

async fn download(dir: &Path) -> Result<(), String> {
    let artifact = CohereArtifact::pinned().map_err(|_| INSTALL_ERROR)?;
    let client = reqwest::Client::builder()
        .https_only(true)
        .redirect(redirect_policy())
        .connect_timeout(Duration::from_secs(30))
        .build()
        .map_err(|_| INSTALL_ERROR)?;
    let mut response = client
        .get(&artifact.url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| INSTALL_ERROR)?;
    let mut file = tokio::fs::File::create(dir.join(&artifact.name))
        .await
        .map_err(|_| INSTALL_ERROR)?;
    let mut received = 0;
    while let Some(chunk) = tokio::time::timeout(STALL, response.chunk())
        .await
        .map_err(|_| INSTALL_ERROR)?
        .map_err(|_| INSTALL_ERROR)?
    {
        received = chunk_fits(received, chunk.len(), artifact.bytes).ok_or(INSTALL_ERROR)?;
        file.write_all(&chunk).await.map_err(|_| INSTALL_ERROR)?;
    }
    if received != artifact.bytes {
        return Err(INSTALL_ERROR.into());
    }
    file.flush().await.map_err(|_| INSTALL_ERROR)?;
    Ok(())
}

fn controller(app: &AppHandle) -> Option<Arc<Controller>> {
    app.try_state::<Arc<Controller>>()
        .map(|value| Arc::clone(value.inner()))
}

impl Setup {
    pub(super) async fn status(&self, app: &AppHandle) -> Result<Readiness, String> {
        if !CohereRecognizer::runtime_available() {
            return Ok(Readiness::RuntimeUnavailable);
        }
        let paths = Paths::resolve(app)?;
        if controller(app).is_some_and(|runtime| runtime.enabled()) {
            return Ok(Readiness::On);
        }
        if !verified(paths.model()).await {
            return Ok(Readiness::Missing);
        }
        Ok(if paths.enabled().is_file() {
            Readiness::ShortcutUnavailable
        } else {
            Readiness::Off
        })
    }

    pub(super) async fn install(&self, app: &AppHandle) -> Result<Readiness, String> {
        let _operation = self
            .0
            .try_lock()
            .map_err(|_| "Dictation setup is already running.")?;
        let status = self.status(app).await?;
        if status != Readiness::Missing {
            return Ok(status);
        }
        let paths = Paths::resolve(app)?;
        tokio::fs::create_dir_all(&paths.root)
            .await
            .map_err(|_| INSTALL_ERROR)?;
        let stage = tempfile::tempdir_in(&paths.root).map_err(|_| INSTALL_ERROR)?;
        download(stage.path()).await?;
        if !verified(stage.path().to_path_buf()).await {
            return Err(INSTALL_ERROR.into());
        }
        match tokio::fs::remove_dir_all(paths.model()).await {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(INSTALL_ERROR.into()),
        }
        tokio::fs::rename(stage.path(), paths.model())
            .await
            .map_err(|_| INSTALL_ERROR)?;
        // Best effort: the earlier Moonshine trial installed ~143 MB here.
        let _ = tokio::fs::remove_dir_all(paths.root.join(LEGACY_MOONSHINE)).await;
        Ok(Readiness::Off)
    }

    pub(super) async fn set_enabled(
        &self,
        app: &AppHandle,
        enabled: bool,
    ) -> Result<Readiness, String> {
        let _operation = self
            .0
            .try_lock()
            .map_err(|_| "Dictation setup is already running.")?;
        let paths = Paths::resolve(app)?;
        if enabled {
            return activate(app, &paths).await;
        }
        if let Some(runtime) = controller(app) {
            runtime.disable(app).await;
        }
        match tokio::fs::remove_file(paths.enabled()).await {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err("Couldn't save the dictation preference.".into()),
        }
        self.status(app).await
    }

    /// Whether transcripts are cleaned up by the user's AI provider before typing.
    pub(super) fn polish(app: &AppHandle) -> Result<bool, String> {
        Ok(Paths::resolve(app)?.polish().is_file())
    }

    pub(super) async fn set_polish(&self, app: &AppHandle, enabled: bool) -> Result<bool, String> {
        let _operation = self
            .0
            .try_lock()
            .map_err(|_| "Dictation setup is already running.")?;
        let paths = Paths::resolve(app)?;
        let saved = if enabled {
            tokio::fs::create_dir_all(&paths.root).await.is_ok()
                && tokio::fs::write(paths.polish(), b"polish\n").await.is_ok()
        } else {
            match tokio::fs::remove_file(paths.polish()).await {
                Ok(()) => true,
                Err(error) => error.kind() == std::io::ErrorKind::NotFound,
            }
        };
        if !saved {
            return Err("Couldn't save the dictation preference.".into());
        }
        Ok(enabled)
    }

    /// The spoken language: a code from [`LANGUAGES`] or `auto`.
    pub(super) fn language(app: &AppHandle) -> Result<String, String> {
        Ok(saved_language(&Paths::resolve(app)?.language()))
    }

    /// Saves the spoken language; the next dictation uses it.
    pub(super) async fn set_language(app: &AppHandle, language: &str) -> Result<String, String> {
        let language =
            usable_language(language).ok_or("Dictation doesn't support that language.")?;
        let paths = Paths::resolve(app)?;
        let saved = tokio::fs::create_dir_all(&paths.root).await.is_ok()
            && tokio::fs::write(paths.language(), language).await.is_ok();
        if saved {
            Ok(language.to_owned())
        } else {
            Err("Couldn't save the dictation language.".into())
        }
    }

    /// The shortcut that starts dictation.
    pub(super) fn hotkey(app: &AppHandle) -> Result<String, String> {
        Ok(Paths::resolve(app)?.saved_hotkey())
    }

    /// Saves a new shortcut, claiming it right away if dictation is on.
    pub(super) async fn set_hotkey(&self, app: &AppHandle, hotkey: &str) -> Result<String, String> {
        let _operation = self
            .0
            .try_lock()
            .map_err(|_| "Dictation setup is already running.")?;
        let hotkey = usable_hotkey(hotkey)?;
        let paths = Paths::resolve(app)?;
        let previous = paths.saved_hotkey();
        let running = controller(app).filter(|runtime| runtime.enabled());
        if let Some(runtime) = &running {
            if hotkey != previous && !runtime.rebind(app, &hotkey, &previous).await {
                return Err(format!(
                    "{hotkey} is already used by Hamnava or another app. Pick another."
                ));
            }
        }
        let saved = tokio::fs::create_dir_all(&paths.root).await.is_ok()
            && tokio::fs::write(paths.hotkey(), &hotkey).await.is_ok();
        if !saved {
            if let Some(runtime) = &running {
                runtime.rebind(app, &previous, &hotkey).await;
            }
            return Err("Couldn't save the dictation shortcut.".into());
        }
        // The old shortcut was taken, so dictation never started; try the new one.
        if running.is_none() && paths.enabled().is_file() {
            activate(app, &paths).await?;
        }
        Ok(hotkey)
    }

    pub(crate) async fn restore(&self, app: &AppHandle) {
        let _operation = self.0.lock().await;
        if let Ok(paths) = Paths::resolve(app) {
            if paths.enabled().is_file() {
                if let Err(error) = activate(app, &paths).await {
                    tracing::warn!(%error, "dictation could not start");
                }
            }
        }
    }
}

async fn activate(app: &AppHandle, paths: &Paths) -> Result<Readiness, String> {
    if !CohereRecognizer::runtime_available() {
        return Ok(Readiness::RuntimeUnavailable);
    }
    if !verified(paths.model()).await {
        return Ok(Readiness::Missing);
    }
    let runtime = if let Some(runtime) = controller(app) {
        runtime
    } else {
        let runtime = Controller::new(
            CohereAssets::new(paths.model()),
            Arc::clone(&app.state::<crate::voice::VoiceController>().store),
            paths.polish(),
            paths.language(),
        )
        .map_err(|_| "Couldn't start the local dictation worker.")?;
        app.manage(Arc::clone(&runtime));
        runtime
    };
    if !runtime.register(app.clone(), &paths.saved_hotkey()).await {
        return Ok(Readiness::ShortcutUnavailable);
    }
    if tokio::fs::write(paths.enabled(), b"enabled\n")
        .await
        .is_err()
    {
        runtime.disable(app).await;
        return Err("Couldn't save the dictation preference.".into());
    }
    Ok(Readiness::On)
}

#[cfg(test)]
mod tests {
    use super::{
        chunk_fits, saved_language, spoken_language, trusted_host, usable_hotkey, usable_language,
        DEFAULT_HOTKEY,
    };

    #[test]
    fn dictation_language_defaults_to_english_and_auto_means_detect() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("language");
        assert_eq!(spoken_language(&path).as_deref(), Some("en"));
        std::fs::write(&path, "fr\n").unwrap();
        assert_eq!(spoken_language(&path).as_deref(), Some("fr"));
        std::fs::write(&path, "auto").unwrap();
        assert_eq!(saved_language(&path), "auto");
        assert_eq!(spoken_language(&path), None);
        std::fs::write(&path, "ur").unwrap();
        assert_eq!(spoken_language(&path).as_deref(), Some("en"));
        assert_eq!(usable_language("../x"), None);
    }

    #[test]
    fn dictation_hotkey_is_canonical_and_never_a_plain_key() {
        assert_eq!(usable_hotkey(DEFAULT_HOTKEY).as_deref(), Ok(DEFAULT_HOTKEY));
        assert_eq!(
            usable_hotkey("shift+ctrl+space\n").as_deref(),
            Ok("Ctrl+Shift+Space")
        );
        assert_eq!(usable_hotkey("F9").as_deref(), Ok("F9"));
        assert!(usable_hotkey("D").is_err());
        assert!(usable_hotkey("Shift+D").is_err());
        assert!(usable_hotkey("").is_err());
    }

    #[test]
    fn dictation_model_rejects_overlong_download_before_writing() {
        assert_eq!(chunk_fits(2, 3, 5), Some(5));
        assert_eq!(chunk_fits(2, 4, 5), None);
        assert_eq!(chunk_fits(u64::MAX, 1, u64::MAX), None);
    }

    #[test]
    fn dictation_model_redirects_stay_on_hugging_face_hosts() {
        assert!(trusted_host("huggingface.co"));
        assert!(trusted_host("cdn-lfs.hf.co"));
        assert!(trusted_host("cas-bridge.xethub.hf.co"));
        assert!(!trusted_host("evilhf.co"));
        assert!(!trusted_host("huggingface.co.example.com"));
    }
}
