//! The two macOS privacy permissions Hamnava needs, checked and requested.
use hamnava_platform::PlatformError;

/// A permission the user grants in System Settings, Privacy & Security.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    /// Reading the screen's contents.
    ScreenRecording,
    /// Sending input and reading other apps' controls.
    Accessibility,
}

/// Whether the permission is granted right now; always `false` off macOS.
///
/// # Examples
/// ```
/// use hamnava_platform_macos::permissions::{granted, Permission};
///
/// let can_see = granted(Permission::ScreenRecording);
/// # let _ = can_see;
/// ```
#[must_use]
// Could be const only where it has nothing to ask.
#[cfg_attr(not(target_os = "macos"), allow(clippy::missing_const_for_fn))]
pub fn granted(permission: Permission) -> bool {
    #[cfg(target_os = "macos")]
    {
        match permission {
            Permission::ScreenRecording => core_graphics::access::ScreenCaptureAccess.preflight(),
            // SAFETY: takes no arguments and only reads this process's trust state.
            Permission::Accessibility => unsafe { accessibility_sys::AXIsProcessTrusted() },
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = permission;
        false
    }
}

/// Asks macOS to show its permission prompt, and returns [`granted`].
///
/// macOS shows each prompt once; after that the user has to use System
/// Settings (see [`settings_url`]).
///
/// # Examples
/// ```no_run
/// use hamnava_platform_macos::permissions::{request, Permission};
///
/// let allowed = request(Permission::Accessibility);
/// # let _ = allowed;
/// ```
#[must_use]
// Could be const only where it has nothing to ask.
#[cfg_attr(not(target_os = "macos"), allow(clippy::missing_const_for_fn))]
pub fn request(permission: Permission) -> bool {
    #[cfg(target_os = "macos")]
    match permission {
        Permission::ScreenRecording => {
            core_graphics::access::ScreenCaptureAccess.request();
        }
        Permission::Accessibility => prompt_for_accessibility(),
    }
    granted(permission)
}

#[cfg(target_os = "macos")]
fn prompt_for_accessibility() {
    use core_foundation::base::TCFType;
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::string::CFString;

    // SAFETY: the key is a constant string the framework owns, so it is
    // retained (get rule), never over-released.
    let key =
        unsafe { CFString::wrap_under_get_rule(accessibility_sys::kAXTrustedCheckOptionPrompt) };
    let options = CFDictionary::from_CFType_pairs(&[(key, CFBoolean::true_value())]);
    // SAFETY: `options` is a live dictionary for the whole call.
    unsafe { accessibility_sys::AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef()) };
}

/// The error every call returns when `permission` is missing.
///
/// # Examples
/// ```
/// use hamnava_platform_macos::permissions::{denied, Permission};
///
/// assert_eq!(
///     denied(Permission::Accessibility).to_string(),
///     "permission denied: Accessibility"
/// );
/// ```
#[must_use]
pub fn denied(permission: Permission) -> PlatformError {
    PlatformError::PermissionDenied(
        match permission {
            Permission::ScreenRecording => "Screen Recording",
            Permission::Accessibility => "Accessibility",
        }
        .into(),
    )
}

/// The link that opens this permission's page in System Settings.
///
/// # Examples
/// ```
/// use hamnava_platform_macos::permissions::{settings_url, Permission};
///
/// assert!(settings_url(Permission::Accessibility).ends_with("Privacy_Accessibility"));
/// ```
#[must_use]
pub const fn settings_url(permission: Permission) -> &'static str {
    match permission {
        Permission::ScreenRecording => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
        }
        Permission::Accessibility => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    #[ignore = "live: needs Accessibility and Screen Recording for the program that runs the tests"]
    fn live_ci_both_permissions_are_granted() {
        let both = [Permission::Accessibility, Permission::ScreenRecording].map(granted);
        assert_eq!(both, [true, true], "[Accessibility, Screen Recording]");
    }
}
