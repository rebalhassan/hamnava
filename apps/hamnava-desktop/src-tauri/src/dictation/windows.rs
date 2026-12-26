use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

use hamnava_audio::{
    cohere::{CohereAssets, CohereMicWorker},
    models::ModelStore,
    AudioError,
};
use hamnava_platform::{HotkeyEdge, HotkeyRegistrar};
use hamnava_platform_windows::{dictation as native, WindowsHotkeyRegistrar};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Notify;

use super::{
    insert::{self, Typed},
    polish::{self, Polished},
    setup,
};
use crate::speech::SpeechController;
use hamnava_core::dictation_polish::FieldProfile;

/// At most this often the pet hears how loud the microphone is.
const LEVEL_EVERY: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Idle,
    Preparing,
    Listening,
    Finishing,
    /// No field took the text; it is on the clipboard.
    Copied,
    /// Part of the text may be in the field; all of it is on the clipboard.
    CopiedPartial,
    Error,
}

#[derive(Clone, Copy, serde::Serialize)]
struct Event {
    generation: u64,
    status: Status,
}

fn emit(app: &AppHandle, generation: u64, status: Status) {
    let _ = app.emit_to("panel", "dictation-status", Event { generation, status });
}

struct Press {
    generation: u64,
    released: OnceLock<Instant>,
    cancelled: Arc<AtomicBool>,
    changed: Notify,
}

impl Press {
    fn new(generation: u64) -> Self {
        Self {
            generation,
            released: OnceLock::new(),
            cancelled: Arc::new(AtomicBool::new(false)),
            changed: Notify::new(),
        }
    }

    fn release(&self) {
        let _ = self.released.set(Instant::now());
        self.changed.notify_one();
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.changed.notify_one();
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    fn still_held(&self) -> bool {
        self.released.get().is_none() && !self.is_cancelled()
    }

    async fn wait_until_released(&self) {
        while self.still_held() {
            self.changed.notified().await;
        }
    }
}

#[derive(Default)]
struct State {
    generation: u64,
    active: Option<Arc<Press>>,
    task: Option<tauri::async_runtime::JoinHandle<()>>,
    closed: bool,
    enabled: bool,
}

pub struct Controller {
    mic: CohereMicWorker,
    /// Marker file; present while the user has opted into LLM polishing.
    polish: PathBuf,
    /// Holds the spoken language, read afresh for every take.
    language: PathBuf,
    registrar: tokio::sync::Mutex<WindowsHotkeyRegistrar>,
    state: Mutex<State>,
}

impl Controller {
    pub(super) fn new(
        assets: CohereAssets,
        voice_models: Arc<ModelStore>,
        polish: PathBuf,
        language: PathBuf,
    ) -> Result<Arc<Self>, AudioError> {
        Ok(Arc::new(Self {
            mic: CohereMicWorker::spawn(assets, voice_models)?,
            polish,
            language,
            registrar: tokio::sync::Mutex::new(WindowsHotkeyRegistrar::new()),
            state: Mutex::new(State::default()),
        }))
    }

    pub(super) fn enabled(&self) -> bool {
        self.state
            .lock()
            .is_ok_and(|state| state.enabled && !state.closed)
    }

    #[allow(clippy::significant_drop_tightening)] // The registrar lock serializes register, disable and shutdown.
    pub(super) async fn register(self: &Arc<Self>, app: AppHandle, hotkey: &str) -> bool {
        let controller = Arc::downgrade(self);
        let callback_app = app.clone();
        let mut registrar = self.registrar.lock().await;
        if self.enabled() {
            return true;
        }
        if self.state.lock().map_or(true, |state| state.closed) {
            return false;
        }
        if let Err(error) = registrar
            .register_hold(
                hotkey,
                Box::new(move |edge| {
                    if let Some(controller) = controller.upgrade() {
                        controller.edge(&callback_app, edge);
                    }
                }),
            )
            .await
        {
            tracing::warn!(%error, "dictation shortcut unavailable");
            return false;
        }
        if let Ok(mut state) = self.state.lock() {
            state.enabled = !state.closed;
            return state.enabled;
        }
        false
    }

    #[allow(clippy::significant_drop_tightening)] // The registrar lock serializes register, disable and shutdown.
    pub(super) async fn disable(&self, app: &AppHandle) {
        let mut registrar = self.registrar.lock().await;
        if let Ok(mut state) = self.state.lock() {
            state.enabled = false;
            if let Some(active) = state.active.as_ref() {
                active.cancel();
            }
            emit(app, state.generation, Status::Idle);
        }
        registrar.unregister().await;
    }

    /// Moves the shortcut to `hotkey`, or back to `previous` if it is taken.
    pub(super) async fn rebind(
        self: &Arc<Self>,
        app: &AppHandle,
        hotkey: &str,
        previous: &str,
    ) -> bool {
        self.disable(app).await;
        if self.register(app.clone(), hotkey).await {
            return true;
        }
        self.register(app.clone(), previous).await;
        false
    }

    fn edge(self: &Arc<Self>, app: &AppHandle, edge: HotkeyEdge) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if state.closed || !state.enabled {
            return;
        }
        match edge {
            HotkeyEdge::Released => {
                if let Some(active) = state.active.as_ref() {
                    active.release();
                }
            }
            HotkeyEdge::Pressed => {
                if let Some(active) = state.active.as_ref() {
                    if active.released.get().is_some() {
                        active.cancel();
                    }
                    return;
                }
                state.generation = state.generation.saturating_add(1);
                let press = Arc::new(Press::new(state.generation));
                state.active = Some(Arc::clone(&press));
                emit(app, press.generation, Status::Preparing);
                let controller = Arc::clone(self);
                let app = app.clone();
                state.task = Some(tauri::async_runtime::spawn(async move {
                    let status = match controller.capture(&app, &press).await {
                        Outcome::Status(status) => status,
                        Outcome::Copy(_, _) if press.is_cancelled() => Status::Idle,
                        Outcome::Copy(text, partial) => match (insert::copy(text).await, partial) {
                            (false, _) => Status::Error,
                            (true, true) => Status::CopiedPartial,
                            (true, false) => Status::Copied,
                        },
                    };
                    controller.complete(&app, &press, status);
                }));
            }
        }
    }

    async fn capture(&self, app: &AppHandle, press: &Press) -> Outcome {
        // Browsers and Electron only expose their fields after a first query, so
        // ask now; the field that counts is the one focused when text is ready.
        let wake = tauri::async_runtime::spawn(native::target());
        let speech = app.state::<Arc<SpeechController>>().inner().clone();
        let Ok(Ok(lease)) =
            tauri::async_runtime::spawn_blocking(move || speech.before_capture()).await
        else {
            return Outcome::Status(Status::Error);
        };
        if !press.still_held() {
            return Outcome::Status(Status::Idle);
        }
        let (levels, meter) = tokio::sync::mpsc::channel(1);
        let Ok(session) = self
            .mic
            .start(levels, setup::spoken_language(&self.language))
        else {
            return Outcome::Status(Status::Error);
        };
        emit(app, press.generation, Status::Listening);
        report_levels(app, press, meter).await;
        let _ = wake.await;
        let cancelled = press.is_cancelled();
        if cancelled {
            session.cancel();
        } else {
            session.stop();
            emit(app, press.generation, Status::Finishing);
        }
        // Finish is the cancellation acknowledgement too; only then may Ask reuse the mic.
        let result = session.finish().await;
        drop(lease);
        if press.is_cancelled() {
            return Outcome::Status(Status::Idle);
        }
        let text = match result {
            Ok(Some(text)) => text,
            Ok(None) | Err(AudioError::Cancelled) => return Outcome::Status(Status::Idle),
            Err(error) => {
                tracing::warn!(%error, "local dictation could not finish");
                return Outcome::Status(Status::Error);
            }
        };
        if self.polish.is_file() {
            if let (Some(provider), Some(target)) =
                (polish::provider(app).await, native::target().await)
            {
                let field = FieldProfile::new(target.app_name(), target.accepts_line_breaks());
                match polish::stream_into(
                    provider.as_ref(),
                    &target,
                    &text,
                    &field,
                    &press.cancelled,
                )
                .await
                {
                    Polished::Done => return Outcome::Status(Status::Idle),
                    Polished::Stopped(text) => return Outcome::Copy(text, true),
                    // Nothing was typed: use the plain transcript instead.
                    Polished::Fallback => {}
                }
            }
        }
        match insert::into_focused(&text, &press.cancelled).await {
            Typed::Done => Outcome::Status(Status::Idle),
            Typed::Partial(text) => Outcome::Copy(text, true),
            Typed::Nowhere(text) => Outcome::Copy(text, false),
        }
    }

    fn complete(&self, app: &AppHandle, press: &Press, status: Status) {
        let generation = press.generation;
        let closed = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            if state.active.as_ref().map(|active| active.generation) != Some(generation) {
                return;
            }
            state.active = None;
            state.closed
        };
        let status = if closed || press.is_cancelled() {
            Status::Idle
        } else {
            status
        };
        emit(app, generation, status);
    }

    pub(crate) fn cancel_now(&self, app: &AppHandle) {
        if let Ok(state) = self.state.lock() {
            if let Some(active) = state.active.as_ref() {
                active.cancel();
            }
            emit(app, state.generation, Status::Idle);
        }
    }

    pub(crate) async fn shutdown(&self, app: &AppHandle) {
        let task = self.state.lock().ok().and_then(|mut state| {
            state.closed = true;
            if let Some(active) = state.active.as_ref() {
                active.cancel();
            }
            emit(app, state.generation, Status::Idle);
            state.task.take()
        });
        self.registrar.lock().await.unregister().await;
        if let Some(task) = task {
            let _ = task.await;
        }
    }
}

enum Outcome {
    Status(Status),
    /// Text that must go to the clipboard; the flag marks a possible partial insert.
    Copy(String, bool),
}

/// Tells the pet how loud the microphone is until the shortcut is let go.
async fn report_levels(
    app: &AppHandle,
    press: &Press,
    mut meter: tokio::sync::mpsc::Receiver<f32>,
) {
    let released = press.wait_until_released();
    tokio::pin!(released);
    let mut open = true;
    let mut reported: Option<Instant> = None;
    loop {
        tokio::select! {
            () = &mut released => return,
            level = meter.recv(), if open => match level {
                Some(level) if reported.map_or(true, |at| at.elapsed() >= LEVEL_EVERY) => {
                    reported = Some(Instant::now());
                    let _ = app.emit_to("panel", "dictation-level", level);
                }
                Some(_) => {}
                None => open = false,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn dictation_session_early_release_is_not_lost() {
        let press = Press::new(1);
        press.release();
        tokio::time::timeout(Duration::from_millis(50), press.wait_until_released())
            .await
            .unwrap();
        assert!(!press.still_held());
        let first = press.released.get().copied();
        press.release();
        assert_eq!(press.released.get().copied(), first);
    }

    #[tokio::test]
    async fn dictation_session_cancel_wakes_capture() {
        let press = Arc::new(Press::new(1));
        let waiter = Arc::clone(&press);
        let task = tokio::spawn(async move { waiter.wait_until_released().await });
        press.cancel();
        tokio::time::timeout(Duration::from_millis(150), task)
            .await
            .unwrap()
            .unwrap();
        assert!(press.is_cancelled());
        assert!(press.released.get().is_none());
    }
}
