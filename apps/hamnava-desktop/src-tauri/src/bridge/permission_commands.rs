//! Commands behind the Permissions section of Settings: the macOS privacy
//! permissions Hamnava needs. Other systems have none to grant.
use serde::Serialize;
use tauri::{command, Runtime, Window};

use super::window_guard::{require_window, WindowError};

/// Only Settings may see or ask for permissions.
pub const PERMISSIONS_ONLY: &[&str] = &["settings"];

/// Where one permission stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionState {
    /// The user has allowed it.
    Granted,
    /// It is needed and not allowed yet.
    Missing,
    /// This system has no such permission.
    NotNeeded,
}

/// Every permission Hamnava uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemPermissions {
    /// Reading the screen.
    pub screen_recording: PermissionState,
    /// Clicking, typing and reading other apps' controls.
    pub accessibility: PermissionState,
}

/// A permission named by the frontend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    ScreenRecording,
    Accessibility,
}

impl Kind {
    fn parse(kind: &str) -> Result<Self, WindowError> {
        match kind {
            "screen_recording" => Ok(Self::ScreenRecording),
            "accessibility" => Ok(Self::Accessibility),
            _ => Err(WindowError::InvalidInput("Unknown permission.".into())),
        }
    }

    #[cfg(target_os = "macos")]
    const fn native(self) -> hamnava_platform_macos::permissions::Permission {
        use hamnava_platform_macos::permissions::Permission;
        match self {
            Self::ScreenRecording => Permission::ScreenRecording,
            Self::Accessibility => Permission::Accessibility,
        }
    }

    // Only macOS asks the system, so elsewhere this is a constant that ignores `self`.
    #[cfg_attr(
        not(target_os = "macos"),
        allow(clippy::unused_self, clippy::missing_const_for_fn)
    )]
    fn state(self) -> PermissionState {
        #[cfg(target_os = "macos")]
        {
            if hamnava_platform_macos::permissions::granted(self.native()) {
                PermissionState::Granted
            } else {
                PermissionState::Missing
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            PermissionState::NotNeeded
        }
    }
}

/// Where each permission stands right now.
///
/// # Errors
/// [`WindowError::Forbidden`] outside `settings`.
#[allow(clippy::needless_pass_by_value)]
#[command]
pub fn system_permissions<R: Runtime>(window: Window<R>) -> Result<SystemPermissions, WindowError> {
    require_window(&window, PERMISSIONS_ONLY)?;
    Ok(SystemPermissions {
        screen_recording: Kind::ScreenRecording.state(),
        accessibility: Kind::Accessibility.state(),
    })
}

/// Shows the system prompt for `kind` and returns whether it is granted now.
///
/// # Errors
/// [`WindowError::Forbidden`] outside `settings`, or
/// [`WindowError::InvalidInput`] for an unknown `kind`.
#[allow(clippy::needless_pass_by_value)]
#[command]
pub fn request_system_permission<R: Runtime>(
    window: Window<R>,
    kind: String,
) -> Result<bool, WindowError> {
    require_window(&window, PERMISSIONS_ONLY)?;
    let kind = Kind::parse(&kind)?;
    #[cfg(target_os = "macos")]
    {
        Ok(hamnava_platform_macos::permissions::request(kind.native()))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = kind;
        Ok(true)
    }
}

/// Opens the page of System Settings where `kind` is granted.
///
/// # Errors
/// [`WindowError::Forbidden`] outside `settings`, or
/// [`WindowError::InvalidInput`] for an unknown `kind` or a failed launch.
#[allow(clippy::needless_pass_by_value)]
#[command]
pub fn open_system_permission_settings<R: Runtime>(
    window: Window<R>,
    kind: String,
) -> Result<(), WindowError> {
    require_window(&window, PERMISSIONS_ONLY)?;
    let kind = Kind::parse(&kind)?;
    #[cfg(target_os = "macos")]
    {
        open::that_detached(hamnava_platform_macos::permissions::settings_url(
            kind.native(),
        ))
        .map_err(|_| WindowError::InvalidInput("Couldn't open System Settings.".into()))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = kind;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_permissions_are_accepted() {
        assert_eq!(
            Kind::parse("screen_recording").ok(),
            Some(Kind::ScreenRecording)
        );
        assert_eq!(Kind::parse("accessibility").ok(), Some(Kind::Accessibility));
        assert!(Kind::parse("camera").is_err());
    }

    #[test]
    fn the_wire_names_match_the_frontend() {
        let sent = serde_json::to_value(SystemPermissions {
            screen_recording: PermissionState::Missing,
            accessibility: PermissionState::NotNeeded,
        });
        assert_eq!(
            sent.ok(),
            Some(serde_json::json!({
                "screenRecording": "missing",
                "accessibility": "not_needed"
            }))
        );
    }
}
