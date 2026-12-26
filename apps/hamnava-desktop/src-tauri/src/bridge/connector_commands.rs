//! Commands behind the Connectors page. The page only ever sends an app's id;
//! addresses, tools and permissions come from the catalogue in
//! `hamnava_core::connectors`.
use hamnava_core::connectors::{ConnectFailure, ConnectorCard, Connectors};
use hamnava_core::CoreCommand;
use tauri::{Runtime, State, Window};

use super::window_guard::require_window;
use crate::state::AppState;

/// Only Settings may see or change connections.
pub const CONNECTORS_ONLY: &[&str] = &["settings"];

fn guard<R: Runtime>(window: &Window<R>) -> Result<(), ConnectFailure> {
    require_window(window, CONNECTORS_ONLY).map_err(|_| ConnectFailure::Forbidden)
}

/// Every app Hamnava can connect to, with its saved state.
///
/// # Errors
/// `Forbidden` outside the Settings window.
#[tauri::command]
pub async fn connectors_list<R: Runtime>(
    window: Window<R>,
    connectors: State<'_, Connectors>,
) -> Result<Vec<ConnectorCard>, ConnectFailure> {
    guard(&window)?;
    Ok(connectors.list().await)
}

/// Connects one app, opening the browser when it needs a sign-in.
///
/// # Errors
/// Why the app could not be connected; nothing is saved then.
#[tauri::command]
pub async fn connector_connect<R: Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    connectors: State<'_, Connectors>,
    id: String,
) -> Result<(), ConnectFailure> {
    guard(&window)?;
    let browser = |page: &str| open::that_detached(page).map_err(|error| error.to_string());
    connectors.connect(&id, browser).await?;
    let _ = state.commands.send(CoreCommand::ReloadConfig).await;
    Ok(())
}

/// Cancels the connection attempt in progress.
///
/// # Errors
/// `Forbidden` outside the Settings window.
// Tauri hands commands an owned window and state.
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
pub fn connector_cancel<R: Runtime>(
    window: Window<R>,
    connectors: State<'_, Connectors>,
) -> Result<(), ConnectFailure> {
    guard(&window)?;
    connectors.cancel();
    Ok(())
}

/// Disconnects one app and deletes its sign-in from this computer.
///
/// # Errors
/// `NotSaved` when something could not be removed.
#[tauri::command]
pub async fn connector_disconnect<R: Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    connectors: State<'_, Connectors>,
    id: String,
) -> Result<(), ConnectFailure> {
    guard(&window)?;
    let result = connectors.disconnect(&id).await;
    let _ = state.commands.send(CoreCommand::ReloadConfig).await;
    result
}

/// Makes every action of one app ask again.
///
/// # Errors
/// `NotSaved` when the settings could not be written.
#[tauri::command]
pub async fn connector_reset_permissions<R: Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    connectors: State<'_, Connectors>,
    id: String,
) -> Result<(), ConnectFailure> {
    guard(&window)?;
    connectors.reset_permissions(&id).await?;
    let _ = state.commands.send(CoreCommand::ReloadConfig).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tauri::Manager;

    #[test]
    fn other_windows_are_forbidden() {
        let secrets = Arc::new(hamnava_secrets::NullSecretStore::new());
        let config = hamnava_core::Config::default();
        let (_actor, handle) = hamnava_core::SessionActor::new(
            8,
            secrets.clone(),
            &config.provider,
            config.memory,
            Arc::new(hamnava_platform::NullBackend::new("test")),
        );
        let app = tauri::test::mock_app();
        let missing = std::path::PathBuf::from("no-such-folder/config.toml");
        app.manage(Connectors::new(missing, Arc::default(), secrets.clone()));
        app.manage(AppState::new(handle, secrets));
        let webview = tauri::WebviewWindowBuilder::new(&app, "panel", tauri::WebviewUrl::default())
            .build()
            .unwrap();
        let window = || AsRef::<tauri::Webview<_>>::as_ref(&webview).window();
        let id = || "notion".to_owned();
        let forbidden = Some(ConnectFailure::Forbidden);
        tauri::async_runtime::block_on(async {
            let listed = connectors_list(window(), app.state()).await;
            assert_eq!(listed.err(), forbidden);
            let connected = connector_connect(window(), app.state(), app.state(), id()).await;
            assert_eq!(connected.err(), forbidden);
            let gone = connector_disconnect(window(), app.state(), app.state(), id()).await;
            assert_eq!(gone.err(), forbidden);
            let reset = connector_reset_permissions(window(), app.state(), app.state(), id()).await;
            assert_eq!(reset.err(), forbidden);
        });
        assert_eq!(connector_cancel(window(), app.state()).err(), forbidden);
    }
}
