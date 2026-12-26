//! Tauri-managed application state: the handles the shell uses to talk
//! to the `hamnava-core` session actor.

use std::sync::Arc;

use tokio::sync::{broadcast, mpsc};

use hamnava_core::{CoreCommand, CoreEvent, SessionHandle};
use hamnava_secrets::SecretStore;

/// Shared handles into the running `SessionActor`.
///
/// Cloning is cheap: every field is a channel handle, not the actor
/// itself.
#[derive(Clone)]
pub struct AppState {
    /// Send side of the actor's command queue.
    pub commands: mpsc::Sender<CoreCommand>,
    /// Send side of the actor's dedicated abort channel, polled ahead of
    /// every queued command (`DESIGN_Core.md` §5.2, SEC-34's 100 ms abort
    /// budget).
    pub abort: mpsc::Sender<()>,
    /// Send side of the actor's event broadcast; call `.subscribe()` to
    /// get a receiver.
    pub events: broadcast::Sender<CoreEvent>,
    /// Shared platform secret service for independent LLM/speech accounts.
    /// Native consumers may read credentials; no command returns them to a webview.
    pub secrets: Arc<dyn SecretStore>,
    /// Shared serialization gate for every native config read/modify/write operation.
    pub config_write: Arc<tokio::sync::Mutex<()>>,
    /// The whole session handle, for reads such as the worker roster.
    pub session: SessionHandle,
}

impl AppState {
    /// Builds state from a `SessionHandle` and a constructed secrets
    /// backend.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::sync::Arc;
    /// use hamnava_core::{Config, SessionActor};
    /// use hamnava_platform::NullBackend;
    /// use hamnava_secrets::NullSecretStore;
    /// # // state.rs is a binary-crate module, not part of a published
    /// # // library, so this doctest only exercises the upstream type.
    /// let config = Config::default();
    /// let secrets = Arc::new(NullSecretStore::new());
    /// let platform = Arc::new(NullBackend::new("doctest: no platform backend"));
    /// let (_actor, handle) =
    ///     SessionActor::new(256, secrets, &config.provider, config.memory, platform);
    /// drop(handle);
    /// ```
    #[must_use]
    pub fn new(handle: SessionHandle, secrets: Arc<dyn SecretStore>) -> Self {
        let session = handle.clone();
        Self {
            commands: handle.commands,
            abort: handle.abort,
            events: handle.events,
            secrets,
            config_write: Arc::new(tokio::sync::Mutex::new(())),
            session,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_session() -> (hamnava_core::SessionActor, SessionHandle) {
        let config = hamnava_core::Config::default();
        hamnava_core::SessionActor::new(
            8,
            Arc::new(hamnava_secrets::NullSecretStore::new()),
            &config.provider,
            config.memory,
            Arc::new(hamnava_platform::NullBackend::new(
                "test: no platform backend",
            )),
        )
    }

    #[tokio::test]
    async fn app_state_clone_shares_the_same_channels() {
        let (tx, mut rx) = mpsc::channel(8);
        let (abort_tx, _abort_rx) = mpsc::channel(1);
        let (etx, _erx) = broadcast::channel(8);
        let (_actor, session) = test_session();
        let state = AppState {
            commands: tx,
            abort: abort_tx,
            events: etx,
            secrets: Arc::new(hamnava_secrets::NullSecretStore::new()),
            config_write: Arc::new(tokio::sync::Mutex::new(())),
            session,
        };
        let cloned = state.clone();
        assert!(Arc::ptr_eq(&state.config_write, &cloned.config_write));

        cloned
            .commands
            .send(CoreCommand::Abort)
            .await
            .expect("channel has capacity");

        let received = rx.recv().await.expect("sender still alive");
        assert!(matches!(received, CoreCommand::Abort));
    }

    #[tokio::test]
    async fn new_wires_all_three_channels() {
        let secrets: Arc<dyn SecretStore> = Arc::new(hamnava_secrets::NullSecretStore::new());
        let config = hamnava_core::Config::default();
        let platform: Arc<dyn hamnava_platform::PlatformBackend> = Arc::new(
            hamnava_platform::NullBackend::new("test: no platform backend"),
        );
        let (actor, handle) = hamnava_core::SessionActor::new(
            8,
            secrets.clone(),
            &config.provider,
            config.memory,
            platform,
        );
        let join = tokio::spawn(actor.run());

        let state = AppState::new(handle, secrets);
        let mut events = state.events.subscribe();

        state
            .commands
            .send(CoreCommand::Shutdown)
            .await
            .expect("actor is still running");
        join.await.expect("actor task does not panic");
        assert!(
            events.try_recv().is_err(),
            "no events expected from a plain shutdown"
        );
    }
}
