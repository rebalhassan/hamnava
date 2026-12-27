//! The one owner of speech-model downloads, whichever page asked for them.
use std::future::Future;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, MutexGuard, PoisonError,
};

use hamnava_audio::{
    models::{ModelStatus, ModelStore},
    AudioError, ModelId,
};
#[cfg(windows)]
use hamnava_net::NetClient;
use serde::Serialize;
use tauri::{async_runtime::JoinHandle, AppHandle, Emitter};

use crate::voice::VoiceError;

/// A model dictation used in an early trial, about 143 MB.
#[cfg(windows)]
const LEGACY_MOONSHINE: &str = "small-en-quantized_26_11_02";
/// The most a running download reports; 1.0 means installed.
const ALMOST_DONE: f32 = 0.99;

type Progress = Arc<dyn Fn(f32) + Send + Sync>;
type Report = Arc<dyn Fn(ModelUpdate) + Send + Sync>;

/// One step of a download. It has ended at progress 1 or with an error.
#[derive(Clone, Serialize)]
struct ModelUpdate {
    model: ModelId,
    progress: f32,
    error: Option<String>,
}

struct Running {
    model: ModelId,
    progress: f32,
    /// Also tells this download apart from a later one.
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
struct Downloads {
    running: Option<Running>,
    /// The latest download's task, kept until the next one has waited for it.
    task: Option<JoinHandle<()>>,
    failed: Option<(ModelId, String)>,
}

impl Downloads {
    fn current(&mut self, cancel: &Arc<AtomicBool>) -> Option<&mut Running> {
        self.running
            .as_mut()
            .filter(|running| Arc::ptr_eq(&running.cancel, cancel))
    }
}

/// Installs speech models one at a time and says how each one stands.
pub struct VoiceModels {
    store: Arc<ModelStore>,
    /// Folder Transcribe 2 Nano is installed into.
    #[cfg(windows)]
    nano: PathBuf,
    downloads: Mutex<Downloads>,
}

impl VoiceModels {
    /// Reads nothing and downloads nothing.
    pub fn new(store: Arc<ModelStore>, nano: PathBuf, state_file: PathBuf) -> Self {
        drop(state_file);
        #[cfg(not(windows))]
        drop(nano); // Its runtime is only built for Windows.
        Self {
            store,
            #[cfg(windows)]
            nano,
            downloads: Mutex::default(),
        }
    }

    /// The Whisper and voice-detector files.
    pub const fn store(&self) -> &Arc<ModelStore> {
        &self.store
    }

    fn downloads(&self) -> MutexGuard<'_, Downloads> {
        self.downloads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether Transcribe 2 Nano could decode a recording.
    #[cfg(windows)]
    pub fn nano_present(&self) -> bool {
        hamnava_audio::cohere::CohereAssets::new(self.nano.clone()).is_present()
    }
    /// Whether Transcribe 2 Nano could decode a recording: its runtime is only built for Windows.
    #[cfg(not(windows))]
    #[allow(clippy::unused_self)] // Mirrors the Windows signature.
    pub const fn nano_present(&self) -> bool {
        false
    }

    /// The model a recording would use now, if `picked` is the chosen one.
    pub fn in_use(&self, picked: ModelId) -> Option<ModelId> {
        crate::voice::usable_model(&self.store, self.nano_present(), picked)
    }

    /// How `model` stands on disk, and its download if one is running or failed.
    pub fn status(&self, model: ModelId) -> ModelStatus {
        // Checking files can take a while, so it happens outside the lock.
        let mut status = if model == ModelId::CohereNano {
            ModelStatus {
                installed: self.nano_present() && self.store.vad_installed(),
                ..ModelStatus::default()
            }
        } else {
            self.store.status(model)
        };
        let downloads = self.downloads();
        if let Some(running) = downloads.running.as_ref().filter(|r| r.model == model) {
            status.downloading = true;
            status.progress = running.progress;
            status.error = None;
        } else if let Some((_, error)) = downloads.failed.as_ref().filter(|(m, _)| *m == model) {
            if !status.installed {
                status.error = Some(error.clone());
            }
        }
        drop(downloads);
        status
    }

    /// Downloads `model` in the background, resuming what an earlier try left.
    ///
    /// # Errors
    /// Returns [`VoiceError::Busy`] while another model is downloading. Asking
    /// again for the one that is already downloading is fine.
    pub fn start(self: &Arc<Self>, app: &AppHandle, model: ModelId) -> Result<(), VoiceError> {
        let model = if cfg!(windows) {
            model
        } else {
            model.whisper()
        };
        let owner = self.clone();
        let install =
            move |cancel, progress| async move { owner.install(model, cancel, progress).await };
        let app = app.clone();
        let report = move |update| {
            let _ = app.emit_to("settings", "voice-model-progress", update);
        };
        self.start_with(model, install, Arc::new(report))
    }

    fn start_with<F>(
        self: &Arc<Self>,
        model: ModelId,
        install: impl FnOnce(Arc<AtomicBool>, Progress) -> F + Send + 'static,
        report: Report,
    ) -> Result<(), VoiceError>
    where
        F: Future<Output = Result<(), AudioError>> + Send,
    {
        let mut downloads = self.downloads();
        if let Some(running) = &downloads.running {
            return if running.model == model {
                Ok(())
            } else {
                Err(VoiceError::Busy)
            };
        }
        let cancel = Arc::new(AtomicBool::new(false));
        downloads.running = Some(Running {
            model,
            progress: 0.0,
            cancel: cancel.clone(),
        });
        downloads.failed = None;
        // A cancelled download may still be closing its files.
        let previous = downloads.task.take();
        let owner = self.clone();
        downloads.task = Some(tauri::async_runtime::spawn(async move {
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            report(ModelUpdate {
                model,
                progress: 0.0,
                error: None,
            });
            let progress = owner.progress(model, cancel.clone(), report.clone());
            let result = install(cancel.clone(), progress).await;
            if let Err(error) = &result {
                crate::telemetry::audio_failed(error);
            }
            owner.finish(model, &cancel, &result);
            report(ModelUpdate {
                model,
                progress: if result.is_ok() { 1.0 } else { 0.0 },
                error: result.err().map(|error| error.to_string()),
            });
        }));
        drop(downloads);
        Ok(())
    }

    /// Records progress, and reports it once per whole percent.
    fn progress(
        self: &Arc<Self>,
        model: ModelId,
        cancel: Arc<AtomicBool>,
        report: Report,
    ) -> Progress {
        let owner = self.clone();
        Arc::new(move |fraction: f32| {
            let fraction = fraction.min(ALMOST_DONE);
            let percent = |value: f32| (value * 100.0).round();
            let mut downloads = owner.downloads();
            let Some(running) = downloads.current(&cancel) else {
                return;
            };
            let moved = (percent(fraction) - percent(running.progress)).abs() >= 1.0;
            running.progress = fraction;
            drop(downloads);
            if moved {
                report(ModelUpdate {
                    model,
                    progress: fraction,
                    error: None,
                });
            }
        })
    }

    fn finish(&self, model: ModelId, cancel: &Arc<AtomicBool>, result: &Result<(), AudioError>) {
        let mut downloads = self.downloads();
        if downloads.current(cancel).is_none() {
            return; // Cancelled; a later download may be running by now.
        }
        downloads.running = None;
        if let Err(error) = result {
            downloads.failed = Some((model, error.to_string()));
        }
    }

    async fn install(
        &self,
        model: ModelId,
        cancel: Arc<AtomicBool>,
        progress: Progress,
    ) -> Result<(), AudioError> {
        #[cfg(windows)]
        if model == ModelId::CohereNano {
            /// The voice detector's share of the progress; it is 2 MB of 388.
            const DETECTOR: f32 = 0.01;
            self.store.install_vad(&cancel).await?;
            progress(DETECTOR);
            hamnava_audio::cohere::CohereAssets::new(self.nano.clone())
                .install(NetClient::shared()?.as_ref(), &cancel, |fraction| {
                    progress(fraction.mul_add(1.0 - DETECTOR, DETECTOR));
                })
                .await?;
            if let Some(dictation) = self.nano.parent() {
                // Best effort: it only takes up space.
                let _ = tokio::fs::remove_dir_all(dictation.join(LEGACY_MOONSHINE)).await;
            }
            return Ok(());
        }
        self.store
            .install(model, &cancel, |fraction| progress(fraction))
            .await
            .map(drop)
    }

    /// Stops the running download and keeps what it has, so it can resume.
    pub fn cancel(&self) {
        let mut downloads = self.downloads();
        if let Some(running) = downloads.running.take() {
            running.cancel.store(true, Ordering::Release);
        }
    }

    /// Stops the running download because the app is closing.
    pub fn shutdown(&self) {
        let mut downloads = self.downloads();
        if let Some(running) = downloads.running.take() {
            running.cancel.store(true, Ordering::Release);
        }
        if let Some(task) = downloads.task.take() {
            task.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hamnava_net::NetClient;
    use std::path::Path;
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;

    struct Fixture {
        models: Arc<VoiceModels>,
        dir: tempfile::TempDir,
    }
    fn open(dir: &Path) -> Arc<VoiceModels> {
        let store = ModelStore::new(dir.join("voice"), NetClient::shared().unwrap()).unwrap();
        Arc::new(VoiceModels::new(
            Arc::new(store),
            dir.join("dictation").join("nano"),
            dir.join("voice-setup.json"),
        ))
    }
    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        Fixture {
            models: open(dir.path()),
            dir,
        }
    }
    fn quiet() -> Report {
        Arc::new(|_| {})
    }
    /// Runs until cancelled, like a download on a slow connection.
    async fn slow(cancel: Arc<AtomicBool>) -> Result<(), AudioError> {
        while !cancel.load(Ordering::Acquire) {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        Err(AudioError::Cancelled)
    }
    async fn until(done: impl Fn() -> bool) {
        for _ in 0..1_000 {
            if done() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("the download never got there");
    }

    #[tokio::test]
    async fn starting_the_same_model_twice_is_fine() {
        let Fixture { models, dir: _dir } = fixture();
        let runs = Arc::new(AtomicUsize::new(0));
        for _ in 0..2 {
            let runs = runs.clone();
            let install = move |cancel, _| {
                runs.fetch_add(1, Ordering::SeqCst);
                slow(cancel)
            };
            assert!(models
                .start_with(ModelId::BaseEnQ5, install, quiet())
                .is_ok());
        }
        until(|| runs.load(Ordering::SeqCst) > 0).await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        models.shutdown();
    }

    #[tokio::test]
    async fn a_second_model_waits_for_the_first() {
        let Fixture { models, dir: _dir } = fixture();
        let first = models.start_with(ModelId::BaseEnQ5, |cancel, _| slow(cancel), quiet());
        assert!(first.is_ok());
        let second = models.start_with(ModelId::SmallEnQ5, |cancel, _| slow(cancel), quiet());
        assert!(matches!(second, Err(VoiceError::Busy)));
        assert!(models.status(ModelId::BaseEnQ5).downloading);
        assert!(!models.status(ModelId::SmallEnQ5).downloading);
        models.shutdown();
    }

    #[tokio::test]
    async fn status_reports_progress_while_downloading() {
        let Fixture { models, dir: _dir } = fixture();
        let install = |cancel, progress: Progress| {
            progress(0.4);
            slow(cancel)
        };
        models
            .start_with(ModelId::BaseEnQ5, install, quiet())
            .unwrap();
        until(|| models.status(ModelId::BaseEnQ5).progress > 0.0).await;
        let status = models.status(ModelId::BaseEnQ5);
        assert!(status.downloading);
        assert!((status.progress - 0.4).abs() < 0.001);
        models.shutdown();
    }

    #[tokio::test]
    async fn a_failure_is_kept_until_the_next_try() {
        let Fixture { models, dir: _dir } = fixture();
        let fail = |_, _| async { Err(AudioError::Worker) };
        models.start_with(ModelId::BaseEnQ5, fail, quiet()).unwrap();
        until(|| models.status(ModelId::BaseEnQ5).error.is_some()).await;
        assert!(!models.status(ModelId::BaseEnQ5).downloading);
        assert!(models.status(ModelId::SmallEnQ5).error.is_none());
        models
            .start_with(ModelId::BaseEnQ5, |cancel, _| slow(cancel), quiet())
            .unwrap();
        assert!(models.status(ModelId::BaseEnQ5).error.is_none());
        models.shutdown();
    }

    #[tokio::test]
    async fn a_download_can_start_again_right_after_a_cancel() {
        let Fixture { models, dir: _dir } = fixture();
        models
            .start_with(ModelId::BaseEnQ5, |cancel, _| slow(cancel), quiet())
            .unwrap();
        models.cancel();
        let status = models.status(ModelId::BaseEnQ5);
        assert!(!status.downloading && status.error.is_none());
        let ran = Arc::new(AtomicBool::new(false));
        let again = ran.clone();
        let install = move |cancel, _| {
            again.store(true, Ordering::Release);
            slow(cancel)
        };
        // A different model, too: the cancelled one no longer counts as running.
        models
            .start_with(ModelId::SmallEnQ5, install, quiet())
            .unwrap();
        until(|| ran.load(Ordering::Acquire)).await;
        assert!(models.status(ModelId::SmallEnQ5).downloading);
        models.shutdown();
    }

    #[tokio::test]
    async fn listeners_hear_each_percent_once_and_then_the_end() {
        let Fixture { models, dir: _dir } = fixture();
        let heard = Arc::new(Mutex::new(Vec::new()));
        let sink = heard.clone();
        let report: Report = Arc::new(move |update: ModelUpdate| {
            sink.lock()
                .unwrap()
                .push((update.progress, update.error.is_some()));
        });
        let install = |_, progress: Progress| async move {
            for step in [0.100, 0.101, 0.102, 0.2, 1.0] {
                progress(step);
            }
            Ok(())
        };
        models
            .start_with(ModelId::BaseEnQ5, install, report)
            .unwrap();
        until(|| heard.lock().unwrap().last() == Some(&(1.0, false))).await;
        // 1.0 only ever means finished, so a full file being checked stays just below it.
        assert_eq!(
            *heard.lock().unwrap(),
            [
                (0.0, false),
                (0.1, false),
                (0.2, false),
                (0.99, false),
                (1.0, false)
            ]
        );
    }

    #[cfg(windows)]
    #[test]
    fn nano_is_installed_only_with_the_voice_detector() {
        let Fixture { models, dir } = fixture();
        put_nano(dir.path());
        assert!(models.nano_present());
        assert!(!models.status(ModelId::CohereNano).installed);
    }

    /// A stand-in for Nano: the right size, which is all a presence check reads.
    #[cfg(windows)]
    fn put_nano(dir: &Path) {
        let folder = dir.join("dictation").join("nano");
        let pinned = hamnava_audio::cohere::CohereArtifact::pinned().unwrap();
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::File::create(folder.join(pinned.name))
            .unwrap()
            .set_len(pinned.bytes)
            .unwrap();
    }
}
