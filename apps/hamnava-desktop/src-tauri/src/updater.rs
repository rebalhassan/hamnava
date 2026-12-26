//! Background self-update from the signed release feed on GitHub.
//!
//! `.github/workflows/release.yml` publishes the installers and a
//! `latest.json` feed for every version tag. The updater checks that feed,
//! downloads a newer installer in the background and verifies it against
//! the public key in `tauri.conf.json` before anything uses it.
//!
//! Applying an update closes Hamnava, so it waits for a quiet moment: no
//! chat bar or reply bubble on the pet, no settings, permission or snip
//! window, and the agent not working. On Windows the installer then
//! reopens Hamnava on the new version. Elsewhere the update is installed
//! in place when the user next quits, and takes effect on the next launch.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tauri::{AppHandle, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::windows::panel::PetLayoutState;
use crate::windows::pet_geometry::PetLayout;

/// Delay before the first check, so launch work has the network to itself.
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(15);
/// How often a running app looks for a newer release.
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
/// How often a downloaded update checks whether the user is still busy.
const QUIET_POLL: Duration = Duration::from_secs(30);
/// Quiet polls in a row before restarting: two minutes without activity.
const QUIET_POLLS_TO_APPLY: u32 = 4;
/// Windows that mean the user or the agent is in the middle of something.
const BUSY_WINDOWS: [&str; 6] = [
    "settings",
    crate::windows::permission::PERMISSION_LABEL,
    crate::windows::snip::SNIP_LABEL,
    crate::windows::driving::DRIVING_LABEL,
    crate::windows::canvas::CANVAS_LABEL,
    crate::windows::draw::DRAW_LABEL,
];

/// A verified installer, held until the app exits.
#[derive(Default)]
pub struct PendingUpdate {
    staged: Mutex<Option<Staged>>,
    apply_on_exit: AtomicBool,
}

struct Staged {
    update: Update,
    bytes: Vec<u8>,
}

impl PendingUpdate {
    fn stage(&self, update: Update, bytes: Vec<u8>) {
        *self.slot() = Some(Staged { update, bytes });
        // Installing in place doesn't reopen the app, so quitting is a
        // fine moment. On Windows the installer reopens Hamnava, which
        // would undo a quit; there only the quiet-moment restart applies.
        if !cfg!(windows) {
            self.apply_on_exit.store(true, Ordering::Release);
        }
    }

    fn is_staged(&self) -> bool {
        self.slot().is_some()
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Staged>> {
        self.staged.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Installs the staged update if it is due. Call last on exit: on
    /// Windows this hands over to the installer and ends the process.
    pub fn apply(&self) {
        if !self.apply_on_exit.load(Ordering::Acquire) {
            return;
        }
        let Some(staged) = self.slot().take() else {
            return;
        };
        tracing::info!(version = %staged.update.version, "installing update");
        if let Err(err) = staged.update.install(&staged.bytes) {
            tracing::warn!(%err, "update install failed; staying on this version");
        }
    }
}

/// Starts checking for updates in release builds; dev builds never update.
pub fn spawn(
    app: AppHandle,
    pending: Arc<PendingUpdate>,
) -> Option<tauri::async_runtime::JoinHandle<()>> {
    if cfg!(debug_assertions) {
        return None;
    }
    Some(tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_CHECK_DELAY).await;
        loop {
            match fetch(&app).await {
                Ok(Some((update, bytes))) => pending.stage(update, bytes),
                Ok(None) => tracing::debug!("no update available"),
                Err(err) => tracing::warn!(%err, "update check failed"),
            }
            if pending.is_staged() {
                if cfg!(windows) {
                    wait_until_quiet(&app).await;
                    tracing::info!("restarting to apply update");
                    pending.apply_on_exit.store(true, Ordering::Release);
                    app.exit(0);
                }
                return;
            }
            tokio::time::sleep(CHECK_INTERVAL).await;
        }
    }))
}

async fn fetch(app: &AppHandle) -> tauri_plugin_updater::Result<Option<(Update, Vec<u8>)>> {
    let Some(update) = app.updater()?.check().await? else {
        return Ok(None);
    };
    tracing::info!(
        current = %update.current_version,
        available = %update.version,
        "update available; downloading"
    );
    let bytes = update.download(|_, _| {}, || {}).await?;
    Ok(Some((update, bytes)))
}

async fn wait_until_quiet(app: &AppHandle) {
    let mut streak = 0;
    while streak < QUIET_POLLS_TO_APPLY {
        tokio::time::sleep(QUIET_POLL).await;
        streak = next_quiet_streak(streak, is_busy(app));
    }
}

const fn next_quiet_streak(streak: u32, busy: bool) -> u32 {
    if busy {
        0
    } else {
        streak.saturating_add(1)
    }
}

fn is_busy(app: &AppHandle) -> bool {
    let pet_busy = app.try_state::<PetLayoutState>().is_some_and(|state| {
        let layout = *state.0.lock().unwrap_or_else(PoisonError::into_inner);
        pet_is_busy(layout)
    });
    pet_busy
        || BUSY_WINDOWS.iter().any(|label| {
            app.get_webview_window(label)
                .is_some_and(|window| window.is_visible().unwrap_or(true))
        })
}

/// Anything beyond the bare sprite (chat bar, reply bubble) is activity.
fn pet_is_busy(layout: PetLayout) -> bool {
    layout != PetLayout::idle(layout.sprite)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_poll_resets_the_quiet_streak() {
        assert_eq!(next_quiet_streak(3, true), 0);
        assert_eq!(next_quiet_streak(3, false), 4);
        assert_eq!(next_quiet_streak(u32::MAX, false), u32::MAX);
    }

    #[test]
    fn only_the_bare_sprite_counts_as_idle() {
        assert!(!pet_is_busy(PetLayout::idle(96)));
        let chat_open = PetLayout {
            below: 40,
            ..PetLayout::idle(96)
        };
        assert!(pet_is_busy(chat_open));
        let bubble = PetLayout {
            above: 120,
            width: 300,
            ..PetLayout::idle(96)
        };
        assert!(pet_is_busy(bubble));
    }

    #[test]
    fn nothing_is_installed_unless_due() {
        let pending = PendingUpdate::default();
        pending.apply();
        assert!(!pending.is_staged());
    }

    #[test]
    fn release_config_points_at_a_signed_https_feed() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap_or_default();
        let updater = &config["plugins"]["updater"];
        assert!(updater["pubkey"]
            .as_str()
            .is_some_and(|key| !key.is_empty()));
        let endpoints = updater["endpoints"].as_array().cloned().unwrap_or_default();
        assert_ne!(endpoints.len(), 0, "tauri.conf.json lists update endpoints");
        for endpoint in endpoints {
            let endpoint = endpoint.as_str().unwrap_or_default();
            assert!(endpoint.starts_with("https://"), "{endpoint}");
            assert!(endpoint.ends_with("/latest.json"), "{endpoint}");
        }
    }

    #[test]
    fn release_workflow_publishes_where_the_app_looks() {
        let workflow = include_str!("../../../../.github/workflows/release.yml");
        let repo = workflow
            .lines()
            .find_map(|line| line.trim().strip_prefix("RELEASES_REPO: "))
            .unwrap_or_default();
        assert_ne!(repo, "", "release.yml sets RELEASES_REPO");
        let feed = format!("https://github.com/{repo}/releases/latest/download/latest.json");
        let config = include_str!("../tauri.conf.json");
        assert!(config.contains(&feed), "tauri.conf.json polls {feed}");
        assert!(workflow.contains(r#""createUpdaterArtifacts":true"#));
    }
}
