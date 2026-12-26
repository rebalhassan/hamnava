//! Launch registered application names without shell arguments.
use async_trait::async_trait;
use hamnava_platform::{valid_app_id, AppLauncher, PlatformError};
use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

/// Launches applications through the Windows app-name resolver.
pub struct WindowsAppLauncher;

#[async_trait]
impl AppLauncher for WindowsAppLauncher {
    async fn launch(&self, app_id: &str) -> Result<(), PlatformError> {
        if !valid_app_id(app_id) {
            return Err(PlatformError::Unavailable(
                "invalid application identifier".into(),
            ));
        }
        let file: Vec<u16> = app_id.encode_utf16().chain(Some(0)).collect();
        tokio::task::spawn_blocking(move || {
            let verb: Vec<u16> = "open".encode_utf16().chain(Some(0)).collect();
            // SAFETY: file and verb are NUL-terminated and live through this call;
            // other pointer arguments are explicitly optional and null.
            let result = unsafe {
                ShellExecuteW(
                    std::ptr::null_mut(),
                    verb.as_ptr(),
                    file.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    SW_SHOWNORMAL,
                )
            };
            if result as isize <= 32 {
                Err(PlatformError::Unavailable(
                    "Windows couldn't find or launch that app".into(),
                ))
            } else {
                Ok(())
            }
        })
        .await
        .map_err(|error| PlatformError::Unavailable(error.to_string()))?
    }
}
