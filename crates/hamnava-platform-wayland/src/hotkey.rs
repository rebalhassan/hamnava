//! `HotkeyRegistrar` (C3) over the `org.freedesktop.portal.GlobalShortcuts`
//! D-Bus portal. Reimplements the working path proved by
//! `tools/bench/src/bin/s3_global_hotkey.rs`'s spike behind the
//! `hamnava_platform::HotkeyRegistrar` trait, per §6.3's migration note
//! (the spike itself stays put as executable evidence, unchanged).

use std::sync::{
    atomic::{AtomicU32, Ordering},
    Arc, Mutex,
};

use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
use ashpd::desktop::Session;
use async_trait::async_trait;
use futures_util::StreamExt;

use hamnava_platform::{
    HotkeyCallback, HotkeyEdgeCallback, HotkeyError, HotkeyHold, HotkeyRegistrar,
};

/// Hands each registrar its own shortcut id (`hamnava-hotkey-1` for the
/// first one created, the chat hotkey; `-2` for snip), so the portal and
/// our activation filter can tell them apart.
static NEXT_ID: AtomicU32 = AtomicU32::new(1);

/// Registers a single global hotkey through the `GlobalShortcuts` portal.
///
/// `register` returns as soon as the portal has granted the shortcut; a
/// spawned task then calls `callback` on each `Activated` signal for this
/// registrar's own shortcut id. Registering again (or
/// `unregister`) aborts that task and closes the old portal session, so
/// an old binding never keeps firing.
#[derive(Debug)]
pub struct WaylandHotkeyRegistrar {
    id: String,
    active: Option<Binding>,
}

struct Binding {
    session: Session<'static, GlobalShortcuts<'static>>,
    task: tokio::task::JoinHandle<()>,
    release: Option<Box<dyn Fn() + Send + Sync>>,
}

impl std::fmt::Debug for Binding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Binding")
    }
}

impl Drop for Binding {
    fn drop(&mut self) {
        self.task.abort();
        if let Some(release) = &self.release {
            release();
        }
    }
}

impl WaylandHotkeyRegistrar {
    /// Creates a new, not-yet-registered `WaylandHotkeyRegistrar`.
    ///
    /// # Examples
    ///
    /// ```
    /// use hamnava_platform_wayland::WaylandHotkeyRegistrar;
    ///
    /// let registrar = WaylandHotkeyRegistrar::new();
    /// drop(registrar);
    /// ```
    #[must_use]
    pub fn new() -> Self {
        let n = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        Self {
            id: format!("hamnava-hotkey-{n}"),
            active: None,
        }
    }
}

impl Default for WaylandHotkeyRegistrar {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl HotkeyRegistrar for WaylandHotkeyRegistrar {
    fn supports_hold(&self) -> bool {
        true
    }

    async fn register_hold(
        &mut self,
        accelerator: &str,
        callback: HotkeyEdgeCallback,
    ) -> Result<(), HotkeyError> {
        let trigger = accelerator
            .parse::<hamnava_platform::Accelerator>()
            .map_err(|err| HotkeyError::Backend(Box::new(err)))?
            .xdg_trigger();
        self.unregister().await;
        let proxy: GlobalShortcuts<'static> =
            GlobalShortcuts::new().await.map_err(backend_error)?;
        let session = proxy.create_session().await.map_err(backend_error)?;
        let mut activated = proxy.receive_activated().await.map_err(backend_error)?;
        let mut deactivated = proxy.receive_deactivated().await.map_err(backend_error)?;
        let shortcuts = [NewShortcut::new(self.id.as_str(), "Hamnava voice input")
            .preferred_trigger(trigger.as_str())];
        let bound = proxy
            .bind_shortcuts(&session, &shortcuts, None)
            .await
            .map_err(backend_error)?
            .response()
            .map_err(backend_error)?;
        if bound.shortcuts().is_empty() {
            let _ = session.close().await;
            return Err(HotkeyError::NotGranted);
        }
        let callback: Arc<dyn Fn(hamnava_platform::HotkeyEdge) + Send + Sync> = Arc::from(callback);
        let hold = Arc::new(Mutex::new(HotkeyHold::default()));
        let worker_hold = hold.clone();
        let worker_callback = callback.clone();
        let id = self.id.clone();
        let task = tokio::spawn(async move {
            let _proxy = proxy;
            loop {
                let pressed = tokio::select! {
                    event = activated.next() => {
                        let Some(event) = event else { break; };
                        if event.shortcut_id() != id { continue; }
                        true
                    },
                    event = deactivated.next() => {
                        let Some(event) = event else { break; };
                        if event.shortcut_id() != id { continue; }
                        false
                    }
                };
                let edge = worker_hold
                    .lock()
                    .ok()
                    .and_then(|mut state| state.update(pressed));
                if let Some(edge) = edge {
                    worker_callback(edge);
                }
            }
            let edge = worker_hold
                .lock()
                .ok()
                .and_then(|mut state| state.update(false));
            if let Some(edge) = edge {
                worker_callback(edge);
            }
        });
        self.active = Some(Binding {
            session,
            task,
            release: Some(Box::new(move || {
                let edge = hold.lock().ok().and_then(|mut state| state.update(false));
                if let Some(edge) = edge {
                    callback(edge);
                }
            })),
        });
        Ok(())
    }
    async fn register(
        &mut self,
        accelerator: &str,
        callback: HotkeyCallback,
    ) -> Result<(), HotkeyError> {
        let trigger = accelerator
            .parse::<hamnava_platform::Accelerator>()
            .map_err(|err| HotkeyError::Backend(Box::new(err)))?
            .xdg_trigger();
        self.unregister().await;

        let proxy: GlobalShortcuts<'static> =
            GlobalShortcuts::new().await.map_err(backend_error)?;
        let session = proxy.create_session().await.map_err(backend_error)?;

        let shortcuts = [NewShortcut::new(self.id.as_str(), "A Hamnava hotkey")
            .preferred_trigger(trigger.as_str())];
        let request = proxy
            .bind_shortcuts(&session, &shortcuts, None)
            .await
            .map_err(backend_error)?;
        let bound = request.response().map_err(backend_error)?;
        if bound.shortcuts().is_empty() {
            let _ = session.close().await;
            return Err(HotkeyError::NotGranted);
        }

        let mut activated = proxy.receive_activated().await.map_err(backend_error)?;
        let id = self.id.clone();
        let task = tokio::spawn(async move {
            // `proxy` is moved in so the portal binding stays alive for as
            // long as this task runs. The Activated stream carries every
            // registrar's signals on the shared connection, so filter on
            // this registrar's own shortcut id.
            let _proxy = proxy;
            while let Some(event) = activated.next().await {
                if event.shortcut_id() == id {
                    callback();
                }
            }
            tracing::info!("global-shortcuts portal activation stream ended");
        });
        self.active = Some(Binding {
            session,
            task,
            release: None,
        });
        Ok(())
    }

    async fn unregister(&mut self) {
        if let Some(binding) = self.active.take() {
            binding.task.abort();
            if let Err(err) = binding.session.close().await {
                tracing::warn!(%err, "failed to close the global-shortcuts session");
            }
        }
    }
}

fn backend_error(err: ashpd::Error) -> HotkeyError {
    HotkeyError::Backend(Box::new(err))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_registrar_gets_its_own_shortcut_id() {
        let chat = WaylandHotkeyRegistrar::new();
        let snip = WaylandHotkeyRegistrar::new();
        assert_ne!(chat.id, snip.id);
        assert!(chat.id.starts_with("hamnava-hotkey-"));
    }
}
