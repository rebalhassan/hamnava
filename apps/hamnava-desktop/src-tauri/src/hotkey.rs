//! Wires global chat, snip, voice and stop shortcuts (owned by [`HotkeyControl`]
//! so Settings can re-register them live) and the two ways
//! `CoreCommand::OpenPanel` gets sent: the C3 global
//! hotkey (`GlobalShortcuts` portal, via `hamnava-platform`'s
//! `HotkeyRegistrar`) and a `hamnava-ipc` trigger arriving from a second
//! process launch (the single-instance fallback per §5.6/§13 spike S3).
//! Both paths converge on the same `OpenPanel` send and also show/focus
//! the panel directly, since that reaction is a pure presentation
//! concern that shouldn't wait on a round trip through the actor.

use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::mpsc;

use hamnava_core::{CoreCommand, TriggerSource};
use hamnava_platform::{Accelerator, HotkeyCallback, HotkeyError, HotkeyRegistrar};

use crate::state::AppState;

/// The two tasks `install` spawns, kept so `run()` can abort them on
/// shutdown instead of leaking fire-and-forget tasks (per CLAUDE.md's
/// spawned-task rule). Neither is joined on the app's normal path — both
/// run for the life of the app — so `abort` is the only shutdown action
/// that makes sense for them.
///
/// The registrars themselves live in [`HotkeyControl`] (app-managed state)
/// and are dropped on exit, which unregisters them on Windows.
///
/// The Wayland `GlobalShortcuts` activation loop that `install_hotkey`'s
/// task binds (`hamnava-platform-wayland`'s `hotkey.rs`) is a deeper,
/// separately-spawned task reached through the `HotkeyRegistrar` trait
/// boundary; surfacing its handle here would mean threading a Tokio type
/// through a platform-abstraction trait that otherwise has no runtime
/// dependency, so it stays un-joined, as its own doc comment already
/// explains — a documented exception, not an oversight.
pub struct HotkeyTasks {
    register: tauri::async_runtime::JoinHandle<()>,
    ipc_listener: tauri::async_runtime::JoinHandle<()>,
}

impl HotkeyTasks {
    /// Aborts both tasks. Safe to call even if one has already finished
    /// on its own (`install_hotkey`'s task normally exits right after
    /// registering; only the portal activation loop it hands off to
    /// runs indefinitely).
    pub fn abort(&self) {
        self.register.abort();
        self.ipc_listener.abort();
    }
}

impl Drop for HotkeyTasks {
    fn drop(&mut self) {
        self.abort();
    }
}

/// Registers the global hotkey where the platform supports it, and
/// spawns a task that forwards `hamnava-ipc` triggers arriving on
/// `ipc_trigger` (fed by the socket server `main.rs` already spawned
/// ahead of the Tauri app). Both paths converge on the same `OpenPanel`
/// send so the panel opens identically regardless of which path fired.
///
/// Neither path can fail synchronously here: a missing hotkey capability
/// is logged and skipped (§6.1 — a missing capability is a value, not an
/// error), registration failures are reported asynchronously through
/// `install_hotkey`'s spawned task, and `hamnava-ipc`'s socket is
/// already bound by `main.rs` before this runs.
/// Call only after `RunEvent::Ready`, when setup-managed voice state exists.
#[must_use]
pub fn install(app: &AppHandle, ipc_trigger: mpsc::Receiver<()>) -> HotkeyTasks {
    HotkeyTasks {
        register: install_hotkey(app),
        ipc_listener: install_ipc_listener(app, ipc_trigger),
    }
}

/// Consumes startup input exactly once, after Tauri has run its setup hook.
pub fn start_on_ready<T>(event: &tauri::RunEvent, pending: &mut Option<T>, start: impl FnOnce(T)) {
    if matches!(event, tauri::RunEvent::Ready) {
        if let Some(input) = pending.take() {
            start(input);
        }
    }
}

fn install_hotkey(app: &AppHandle) -> tauri::async_runtime::JoinHandle<()> {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<crate::state::AppState>();
        let speech = app
            .state::<std::sync::Arc<crate::speech::SpeechController>>()
            .inner()
            .clone();
        let config = crate::speech::update_config(
            hamnava_core::config_path(),
            state.config_write.clone(),
            speech,
            |mut config| {
                hamnava_core::upgrade_reserved_hotkeys(&mut config.panel);
                Ok(config)
            },
        )
        .await
        .unwrap_or_default();
        let control = app.state::<HotkeyControl>();
        let release_app = app.clone();
        control.set_snip_edge(std::sync::Arc::new(move |edge| {
            let snip = release_app.state::<crate::windows::snip::SnipState>();
            match edge {
                hamnava_platform::HotkeyEdge::Pressed => snip.press(),
                hamnava_platform::HotkeyEdge::Released => release_snip(&release_app),
            }
        }));
        // One hotkey to talk to Hamnava: hold it, speak, circle if you like, let go.
        for (action, accelerator) in [(HotkeyAction::Snip, config.panel.snip_hotkey)] {
            let status = control
                .apply(action, &accelerator, callback_for(&app, action))
                .await;
            match status.error {
                Some(err) => {
                    tracing::warn!(%err, ?action, accelerator = %status.accelerator, "global hotkey unavailable");
                }
                None => {
                    tracing::info!(?action, accelerator = %status.accelerator, "global hotkey registered");
                }
            }
        }
        // Preserve existing bindings if the new default stop shortcut collides.
        // Settings reports the failure and the square remains available.
        let status = control
            .apply(
                HotkeyAction::Abort,
                &config.panel.abort_hotkey,
                callback_for(&app, HotkeyAction::Abort),
            )
            .await;
        if status.error.is_some() {
            tracing::warn!(accelerator = %status.accelerator, "global stop shortcut unavailable; see Settings");
        }
        let _ = app.emit_to("panel", "voice-config-changed", ());
        #[cfg(windows)]
        if let Some(dictation) = app.try_state::<crate::dictation::Setup>() {
            dictation.restore(&app).await;
        }
    })
}

fn install_ipc_listener(
    app: &AppHandle,
    mut ipc_trigger: mpsc::Receiver<()>,
) -> tauri::async_runtime::JoinHandle<()> {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        while ipc_trigger.recv().await.is_some() {
            open_panel(&app, TriggerSource::Ipc);
        }
        tracing::info!("hamnava-ipc trigger channel closed; listener exiting");
    })
}

/// Sends `OpenPanel` to the actor, shows the panel window and asks it to
/// toggle its chat bar — presentation concerns the UI shouldn't wait on
/// an actor round trip for.
fn open_panel(app: &AppHandle, trigger: TriggerSource) {
    let app_for_send = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app_for_send.state::<AppState>();
        let _ = state
            .commands
            .send(CoreCommand::OpenPanel { trigger })
            .await;
    });

    if let Some(panel) = app.get_webview_window("panel") {
        let _ = panel.show();
        crate::speech::publish_window_visibility(panel);
    }
    // The pet decides how to react: it toggles its chat bar, and opening
    // the bar asks Rust for keyboard focus (`pet_layout` with `typing`).
    if let Err(err) = app.emit_to("panel", "pet-toggle-chat", ()) {
        tracing::warn!(%err, "failed to emit pet-toggle-chat");
    }
}

/// Shown when this desktop has no global-hotkey backend.
pub const NO_BACKEND: &str = "Global hotkeys aren't supported on this desktop yet.";

/// Which global hotkey.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    /// Show the pet and toggle its chat bar.
    Chat,
    /// Show the pet and start a snip (`pet-snip`).
    Snip,
    /// Record a voice draft through the distinct shortcut.
    Voice,
    /// Stop the active response or agent without moving desktop focus.
    Abort,
}

/// What the pet and Settings show about one global hotkey.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyStatus {
    /// The canonical accelerator last applied (empty before the first apply).
    pub accelerator: String,
    /// Whether that accelerator is currently registered with the OS.
    pub active: bool,
    /// Why it isn't, in words for the user.
    pub error: Option<String>,
}

/// Shortcut registration status, as returned by the `hotkey_status` command.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct HotkeysStatus {
    /// Voice shortcut readiness.
    pub voice: HotkeyStatus,
    /// The chat hotkey.
    pub chat: HotkeyStatus,
    /// The snip hotkey.
    pub snip: HotkeyStatus,
    /// Global emergency stop shortcut readiness.
    pub abort: HotkeyStatus,
}

/// Owns one platform registrar per hotkey for the app's lifetime, so a
/// hotkey can be re-registered when Settings saves a new one.
pub struct HotkeyControl {
    chat: tokio::sync::Mutex<Slot>,
    snip: tokio::sync::Mutex<Slot>,
    voice: tokio::sync::Mutex<Slot>,
    abort: tokio::sync::Mutex<Slot>,
    /// Sees both Ask hotkey edges, where the backend reports release.
    snip_edge: std::sync::OnceLock<SnipEdge>,
}

type SnipEdge = std::sync::Arc<dyn Fn(hamnava_platform::HotkeyEdge) + Send + Sync>;

struct Slot {
    registrar: Option<Box<dyn HotkeyRegistrar>>,
    status: HotkeyStatus,
}

impl Slot {
    const fn new(registrar: Option<Box<dyn HotkeyRegistrar>>) -> Self {
        Self {
            registrar,
            status: HotkeyStatus {
                accelerator: String::new(),
                active: false,
                error: None,
            },
        }
    }
}

impl HotkeyControl {
    /// Wraps one registrar per hotkey (`None` where the backend has no
    /// hotkey support).
    #[must_use]
    pub const fn new(
        chat: Option<Box<dyn HotkeyRegistrar>>,
        snip: Option<Box<dyn HotkeyRegistrar>>,
    ) -> Self {
        Self {
            chat: tokio::sync::Mutex::const_new(Slot::new(chat)),
            snip: tokio::sync::Mutex::const_new(Slot::new(snip)),
            voice: tokio::sync::Mutex::const_new(Slot::new(None)),
            abort: tokio::sync::Mutex::const_new(Slot::new(None)),
            snip_edge: std::sync::OnceLock::new(),
        }
    }

    /// Sets what the Ask hotkey's press and release do besides starting Ask;
    /// only the first call counts.
    pub fn set_snip_edge(&self, edge: SnipEdge) {
        let _ = self.snip_edge.set(edge);
    }

    /// Adds an independent registrar for voice without changing chat/snip APIs.
    #[must_use]
    pub fn with_voice(mut self, registrar: Option<Box<dyn HotkeyRegistrar>>) -> Self {
        self.voice = tokio::sync::Mutex::new(Slot::new(registrar));
        self
    }

    /// Adds a registrar dedicated to the global emergency stop shortcut.
    #[must_use]
    pub fn with_abort(mut self, registrar: Option<Box<dyn HotkeyRegistrar>>) -> Self {
        self.abort = tokio::sync::Mutex::new(Slot::new(registrar));
        self
    }

    /// Applies the voice binding according to actual release capability and mode.
    pub async fn apply_voice(
        &self,
        app: &AppHandle,
        config: &hamnava_core::VoiceConfig,
    ) -> HotkeyStatus {
        let mut slot = self.voice.lock().await;
        let supported = slot.registrar.as_ref().is_some_and(|r| r.supports_hold());
        app.state::<crate::voice::VoiceController>()
            .set_hold_supported(supported);
        if let Some(registrar) = slot.registrar.as_mut() {
            registrar.unregister().await;
        }
        let error = if !config.enabled {
            None
        } else if let Some(registrar) = slot.registrar.as_mut() {
            let handle = app.clone();
            let result = if config.mode == hamnava_core::VoiceMode::Hold {
                registrar
                    .register_hold(
                        &config.hotkey,
                        Box::new(move |edge| {
                            handle.state::<crate::voice::VoiceController>().edge(edge);
                        }),
                    )
                    .await
            } else {
                registrar
                    .register(
                        &config.hotkey,
                        Box::new(move || {
                            let controller = handle.state::<crate::voice::VoiceController>();
                            controller.edge(hamnava_platform::HotkeyEdge::Pressed);
                            controller.edge(hamnava_platform::HotkeyEdge::Released);
                        }),
                    )
                    .await
            };
            result.err().map(|e| e.to_string())
        } else {
            Some(NO_BACKEND.to_string())
        };
        slot.status = HotkeyStatus {
            accelerator: config.hotkey.clone(),
            active: config.enabled && error.is_none(),
            error,
        };
        slot.status.clone()
    }

    /// Unregisters voice before reapplying all shortcut slots (allows swapping).
    pub async fn release_voice(&self) {
        let mut slot = self.voice.lock().await;
        if let Some(registrar) = slot.registrar.as_mut() {
            registrar.unregister().await;
        }
        slot.status.active = false;
    }

    const fn slot(&self, action: HotkeyAction) -> &tokio::sync::Mutex<Slot> {
        match action {
            HotkeyAction::Chat => &self.chat,
            HotkeyAction::Snip => &self.snip,
            HotkeyAction::Voice => &self.voice,
            HotkeyAction::Abort => &self.abort,
        }
    }

    /// Registers `accelerator` for `action` (replacing any earlier one) and
    /// returns the resulting status. Never fails: failures are reported in
    /// the status.
    pub async fn apply(
        &self,
        action: HotkeyAction,
        accelerator: &str,
        callback: HotkeyCallback,
    ) -> HotkeyStatus {
        let mut slot = self.slot(action).lock().await;
        let (canonical, error) = match accelerator.parse::<Accelerator>() {
            Err(err) => (
                accelerator.to_string(),
                Some(format!("Invalid hotkey: {err}")),
            ),
            Ok(parsed) => {
                let canonical = parsed.to_string();
                let result = match slot.registrar.as_mut() {
                    None => None,
                    // Ask is held: it finishes when the key is let go.
                    Some(registrar)
                        if action == HotkeyAction::Snip && registrar.supports_hold() =>
                    {
                        let on_edge = self.snip_edge.get().cloned();
                        Some(
                            registrar
                                .register_hold(
                                    &canonical,
                                    Box::new(move |edge| {
                                        if let Some(on_edge) = &on_edge {
                                            on_edge(edge);
                                        }
                                        if edge == hamnava_platform::HotkeyEdge::Pressed {
                                            callback();
                                        }
                                    }),
                                )
                                .await,
                        )
                    }
                    Some(registrar) => Some(registrar.register(&canonical, callback).await),
                };
                let error = result.map_or_else(
                    || Some(NO_BACKEND.to_string()),
                    |result| {
                        result.err().map(|err| match err {
                            HotkeyError::NotGranted => format!(
                                "{canonical} is already taken by the system or another app. Pick another."
                            ),
                            other => other.to_string(),
                        })
                    },
                );
                (canonical, error)
            }
        };
        slot.status = HotkeyStatus {
            accelerator: canonical,
            active: error.is_none(),
            error,
        };
        slot.status.clone()
    }

    /// Brings the selected shortcuts in line with `wanted` after a Settings save.
    ///
    /// Only hotkeys that changed or aren't active are touched, so a hotkey
    /// that failed earlier is retried. Every touched hotkey is released
    /// before any is registered, so swapping or reusing the other
    /// hotkey's combination doesn't collide with our own old binding.
    pub async fn reapply<const N: usize>(
        &self,
        wanted: [(HotkeyAction, String, HotkeyCallback); N],
    ) -> HotkeysStatus {
        let mut touched = Vec::new();
        for (action, accelerator, callback) in wanted {
            let current = self.status(action).await;
            if !current.active || current.accelerator != accelerator {
                touched.push((action, accelerator, callback));
            }
        }
        for (action, _, _) in &touched {
            let mut slot = self.slot(*action).lock().await;
            if let Some(registrar) = slot.registrar.as_mut() {
                registrar.unregister().await;
            }
            slot.status.active = false;
        }
        for (action, accelerator, callback) in touched {
            self.apply(action, &accelerator, callback).await;
        }
        self.statuses().await
    }

    /// The status from the most recent [`apply`](Self::apply) for `action`.
    pub async fn status(&self, action: HotkeyAction) -> HotkeyStatus {
        self.slot(action).lock().await.status.clone()
    }

    /// All shortcuts' current status.
    pub async fn statuses(&self) -> HotkeysStatus {
        HotkeysStatus {
            voice: self.status(HotkeyAction::Voice).await,
            chat: self.status(HotkeyAction::Chat).await,
            snip: self.status(HotkeyAction::Snip).await,
            abort: self.status(HotkeyAction::Abort).await,
        }
    }
}

fn queue_abort(sender: &mpsc::Sender<()>) -> Result<(), mpsc::error::TrySendError<()>> {
    match sender.try_send(()) {
        Ok(()) | Err(mpsc::error::TrySendError::Full(())) => Ok(()),
        Err(error) => Err(error),
    }
}

/// Stops native speech/voice and queues an abort without waiting on the command FIFO.
///
/// # Errors
/// Returns a closed-channel error if the core has already shut down.
pub fn request_abort(app: &AppHandle) -> Result<(), mpsc::error::TrySendError<()>> {
    // No webview or focused panel is required for an emergency stop.
    if let Some(speech) = app.try_state::<std::sync::Arc<crate::speech::SpeechController>>() {
        speech.new_prompt_attempt();
    }
    if let Some(voice) = app.try_state::<crate::voice::VoiceController>() {
        voice.cancel_now();
    }
    #[cfg(windows)]
    if let Some(dictation) = app.try_state::<std::sync::Arc<crate::dictation::Controller>>() {
        dictation.cancel_now(app);
    }
    let state = app
        .try_state::<AppState>()
        .ok_or(mpsc::error::TrySendError::Closed(()))?;
    queue_abort(&state.abort)
}

/// The callback a hotkey registration for `action` uses.
pub fn callback_for(app: &AppHandle, action: HotkeyAction) -> HotkeyCallback {
    let app = app.clone();
    match action {
        HotkeyAction::Abort => Box::new(move || {
            if request_abort(&app).is_err() {
                tracing::warn!("cannot stop response: core is unavailable");
            }
        }),
        HotkeyAction::Chat => Box::new(move || {
            tracing::info!("chat hotkey fired");
            open_panel(&app, TriggerSource::Hotkey);
        }),
        HotkeyAction::Voice => Box::new(move || {
            let controller = app.state::<crate::voice::VoiceController>();
            controller.edge(hamnava_platform::HotkeyEdge::Pressed);
            controller.edge(hamnava_platform::HotkeyEdge::Released);
        }),
        HotkeyAction::Snip => Box::new(move || {
            tracing::info!("snip hotkey fired");
            start_snip(&app);
        }),
    }
}

/// The Ask hotkey was let go: a hold finishes the selection, a quick tap
/// leaves it open until the next press.
fn release_snip(app: &AppHandle) {
    let Some(held) = app.state::<crate::windows::snip::SnipState>().release() else {
        return;
    };
    if !crate::windows::snip::snip_window_open(app) {
        return;
    }
    let event = if held < crate::windows::snip::TAP {
        "snip-tap"
    } else {
        "snip-finish"
    };
    let _ = app.emit_to(crate::windows::snip::SNIP_LABEL, event, ());
}

/// Shows the pet and asks it to start a snip (wired up in M4.5).
fn start_snip(app: &AppHandle) {
    if let Some(panel) = app.get_webview_window("panel") {
        let _ = panel.show();
        crate::speech::publish_window_visibility(panel);
    }
    if let Err(err) = app.emit_to("panel", "pet-snip", ()) {
        tracing::warn!(%err, "failed to emit pet-snip");
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use hamnava_platform::{HotkeyCallback, HotkeyError, HotkeyRegistrar};

    use super::*;

    #[test]
    fn startup_waits_for_ready_and_consumes_the_receiver_only_once() {
        let mut pending = Some(7);
        let mut starts = Vec::new();
        start_on_ready(&tauri::RunEvent::Exit, &mut pending, |value| {
            starts.push(value);
        });
        assert_eq!(pending, Some(7));
        assert_eq!(starts, [] as [i32; 0]);
        start_on_ready(&tauri::RunEvent::Ready, &mut pending, |value| {
            starts.push(value);
        });
        start_on_ready(&tauri::RunEvent::Ready, &mut pending, |value| {
            starts.push(value);
        });
        assert_eq!(starts, vec![7]);
        assert!(pending.is_none());
    }

    #[test]
    fn ready_registration_observes_setup_managed_state_in_tauri_event_loop() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct SetupManagedVoice;
        let starts = Arc::new(AtomicUsize::new(0));
        let observed = starts.clone();
        let app = tauri::test::mock_builder()
            .setup(|app| {
                app.manage(SetupManagedVoice);
                tauri::WebviewWindowBuilder::new(
                    app,
                    "startup-probe",
                    tauri::WebviewUrl::default(),
                )
                .build()?;
                Ok(())
            })
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        assert!(app.try_state::<SetupManagedVoice>().is_none());
        let mut pending = Some(());
        app.run_return(move |handle, event| {
            start_on_ready(&event, &mut pending, |()| {
                assert!(handle.try_state::<SetupManagedVoice>().is_some());
                observed.fetch_add(1, Ordering::SeqCst);
                handle
                    .get_webview_window("startup-probe")
                    .unwrap()
                    .close()
                    .unwrap();
            });
        });
        assert_eq!(starts.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn dropping_owned_hotkey_tasks_aborts_both_pending_futures() {
        struct Notice(Option<tokio::sync::oneshot::Sender<()>>);
        impl Drop for Notice {
            fn drop(&mut self) {
                if let Some(sender) = self.0.take() {
                    let _ = sender.send(());
                }
            }
        }
        fn task() -> (
            tauri::async_runtime::JoinHandle<()>,
            tokio::sync::oneshot::Receiver<()>,
        ) {
            let (sender, receiver) = tokio::sync::oneshot::channel();
            let notice = Notice(Some(sender));
            let handle = tauri::async_runtime::spawn(async move {
                let _notice = notice;
                std::future::pending::<()>().await;
            });
            (handle, receiver)
        }
        let (register, registered) = task();
        let (ipc_listener, listened) = task();
        drop(HotkeyTasks {
            register,
            ipc_listener,
        });
        tokio::time::timeout(std::time::Duration::from_secs(1), registered)
            .await
            .unwrap()
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(1), listened)
            .await
            .unwrap()
            .unwrap();
    }

    struct FakeRegistrar {
        grant: bool,
        calls: Arc<Mutex<Vec<String>>>,
    }

    #[async_trait]
    impl HotkeyRegistrar for FakeRegistrar {
        async fn register(
            &mut self,
            accelerator: &str,
            _cb: HotkeyCallback,
        ) -> Result<(), HotkeyError> {
            self.calls.lock().unwrap().push(accelerator.to_string());
            if self.grant {
                Ok(())
            } else {
                Err(HotkeyError::NotGranted)
            }
        }
    }

    fn noop() -> HotkeyCallback {
        Box::new(|| {})
    }

    fn fake(grant: bool) -> (Box<dyn HotkeyRegistrar>, Arc<Mutex<Vec<String>>>) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let registrar = FakeRegistrar {
            grant,
            calls: calls.clone(),
        };
        (Box::new(registrar), calls)
    }

    fn control(grant: bool) -> (HotkeyControl, Arc<Mutex<Vec<String>>>) {
        let (chat, calls) = fake(grant);
        (HotkeyControl::new(Some(chat), None), calls)
    }

    #[tokio::test]
    async fn abort_binding_is_independent_and_can_swap_with_chat() {
        let held = Arc::new(Mutex::new(Vec::new()));
        let control = shared_control(&held);
        control.apply(HotkeyAction::Chat, "Ctrl+K", noop()).await;
        control.apply(HotkeyAction::Snip, "Alt+S", noop()).await;
        control
            .apply(HotkeyAction::Abort, "Ctrl+Alt+X", noop())
            .await;
        let status = control
            .reapply([
                (HotkeyAction::Chat, "Ctrl+Alt+X".into(), noop()),
                (HotkeyAction::Snip, "Alt+S".into(), noop()),
                (HotkeyAction::Abort, "Ctrl+K".into(), noop()),
            ])
            .await;
        assert!(status.chat.active && status.snip.active && status.abort.active);
        assert_eq!(status.abort.accelerator, "Ctrl+K");
        assert_eq!(held.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn priority_abort_coalesces_repeated_presses_and_reports_closed_core() {
        let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
        queue_abort(&sender).unwrap();
        queue_abort(&sender).unwrap();
        assert_eq!(receiver.recv().await, Some(()));
        assert!(receiver.try_recv().is_err());
        drop(receiver);
        assert!(queue_abort(&sender).is_err());
    }

    #[tokio::test]
    async fn apply_without_a_backend_reports_unsupported() {
        let status = HotkeyControl::new(None, None)
            .apply(HotkeyAction::Chat, "Ctrl+Space", noop())
            .await;
        assert!(!status.active);
        assert_eq!(status.error.as_deref(), Some(NO_BACKEND));
    }

    #[tokio::test]
    async fn apply_registers_the_canonical_form() {
        let (control, calls) = control(true);
        let status = control
            .apply(HotkeyAction::Chat, "shift+ctrl+space", noop())
            .await;
        assert!(status.active);
        assert_eq!(status.accelerator, "Ctrl+Shift+Space");
        assert_eq!(*calls.lock().unwrap(), vec!["Ctrl+Shift+Space".to_string()]);
    }

    #[tokio::test]
    async fn apply_reports_not_granted_with_the_combo() {
        let (control, _) = control(false);
        let status = control
            .apply(HotkeyAction::Chat, "Super+Space", noop())
            .await;
        assert!(!status.active);
        assert!(status
            .error
            .unwrap()
            .contains("Super+Space is already taken"));
    }

    #[tokio::test]
    async fn apply_rejects_invalid_without_calling_the_backend() {
        let (control, calls) = control(true);
        let status = control.apply(HotkeyAction::Chat, "Ctrl+", noop()).await;
        assert!(!status.active);
        assert!(status.error.unwrap().starts_with("Invalid hotkey"));
        assert!(calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn status_tracks_the_latest_apply() {
        let (control, _) = control(true);
        control
            .apply(HotkeyAction::Chat, "Ctrl+Space", noop())
            .await;
        control.apply(HotkeyAction::Chat, "Alt+K", noop()).await;
        assert_eq!(
            control.status(HotkeyAction::Chat).await.accelerator,
            "Alt+K"
        );
    }

    /// Models the OS: one owner per accelerator, released on unregister.
    struct SharedRegistrar {
        held: Arc<Mutex<Vec<String>>>,
        mine: Option<String>,
    }

    #[async_trait]
    impl HotkeyRegistrar for SharedRegistrar {
        async fn register(
            &mut self,
            accelerator: &str,
            _cb: HotkeyCallback,
        ) -> Result<(), HotkeyError> {
            self.unregister().await;
            {
                let mut held = self.held.lock().unwrap();
                if held.iter().any(|h| h == accelerator) {
                    return Err(HotkeyError::NotGranted);
                }
                held.push(accelerator.to_string());
            }
            self.mine = Some(accelerator.to_string());
            Ok(())
        }

        async fn unregister(&mut self) {
            if let Some(mine) = self.mine.take() {
                self.held.lock().unwrap().retain(|h| *h != mine);
            }
        }
    }

    fn shared_control(held: &Arc<Mutex<Vec<String>>>) -> HotkeyControl {
        let make = || -> Box<dyn HotkeyRegistrar> {
            Box::new(SharedRegistrar {
                held: held.clone(),
                mine: None,
            })
        };
        HotkeyControl::new(Some(make()), Some(make())).with_abort(Some(make()))
    }

    #[tokio::test]
    async fn reapply_can_swap_the_two_hotkeys() {
        let held = Arc::new(Mutex::new(Vec::new()));
        let control = shared_control(&held);
        control
            .apply(HotkeyAction::Chat, "Ctrl+Space", noop())
            .await;
        control.apply(HotkeyAction::Snip, "Alt+S", noop()).await;

        let all = control
            .reapply([
                (HotkeyAction::Chat, "Alt+S".to_string(), noop()),
                (HotkeyAction::Snip, "Ctrl+Space".to_string(), noop()),
            ])
            .await;

        assert!(all.chat.active, "{:?}", all.chat.error);
        assert!(all.snip.active, "{:?}", all.snip.error);
        assert_eq!(all.chat.accelerator, "Alt+S");
    }

    #[tokio::test]
    async fn reapply_retries_a_hotkey_that_failed_with_the_same_value() {
        let held = Arc::new(Mutex::new(vec!["Alt+K".to_string()]));
        let control = shared_control(&held);
        assert!(
            !control
                .apply(HotkeyAction::Chat, "Alt+K", noop())
                .await
                .active
        );

        held.lock().unwrap().clear(); // the other app quit
        let all = control
            .reapply([
                (HotkeyAction::Chat, "Alt+K".to_string(), noop()),
                (HotkeyAction::Snip, "Alt+S".to_string(), noop()),
            ])
            .await;

        assert!(all.chat.active);
    }

    #[tokio::test]
    async fn reapply_leaves_an_active_unchanged_hotkey_alone() {
        let (chat, calls) = fake(true);
        let control = HotkeyControl::new(Some(chat), None);
        control
            .apply(HotkeyAction::Chat, "Ctrl+Space", noop())
            .await;
        control
            .reapply([
                (HotkeyAction::Chat, "Ctrl+Space".to_string(), noop()),
                (HotkeyAction::Snip, "Alt+S".to_string(), noop()),
            ])
            .await;
        assert_eq!(calls.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn chat_and_snip_are_independent_slots() {
        let (chat, chat_calls) = fake(true);
        let (snip, snip_calls) = fake(true);
        let control = HotkeyControl::new(Some(chat), Some(snip));
        control
            .apply(HotkeyAction::Chat, "Ctrl+Space", noop())
            .await;
        control
            .apply(HotkeyAction::Snip, "Alt+Shift+S", noop())
            .await;
        let all = control.statuses().await;
        assert_eq!(all.chat.accelerator, "Ctrl+Space");
        assert_eq!(all.snip.accelerator, "Alt+Shift+S");
        assert_eq!(chat_calls.lock().unwrap().len(), 1);
        assert_eq!(snip_calls.lock().unwrap().len(), 1);
    }
}
