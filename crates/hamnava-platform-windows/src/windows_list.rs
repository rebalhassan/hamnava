//! Visible top-level windows and foreground activation.
use async_trait::async_trait;
use hamnava_platform::{PlatformError, WindowManager, WindowSummary};
use windows_sys::Win32::{
    Foundation::{CloseHandle, BOOL, HWND, LPARAM},
    System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    },
    UI::WindowsAndMessaging::{
        EnumWindows, GetForegroundWindow, GetWindowLongPtrW, GetWindowTextW,
        GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow,
        GWL_EXSTYLE, SW_RESTORE, WS_EX_TOOLWINDOW,
    },
};

/// Enumerates visible Windows application windows.
pub struct WindowsWindowManager;

/// The file name of a process's program without `.exe`; empty when Windows
/// does not tell.
pub fn program_of(pid: u32) -> String {
    let mut path = vec![0_u16; 32768];
    let mut length = 32768;
    // SAFETY: the handle is checked and closed; path holds `length` units.
    let is_named = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return String::new();
        }
        let done = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &raw mut length);
        CloseHandle(process);
        done != 0
    };
    if !is_named {
        return String::new();
    }
    let length = usize::try_from(length).unwrap_or(0);
    let path = String::from_utf16_lossy(path.get(..length).unwrap_or_default());
    std::path::Path::new(&path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default()
}

unsafe extern "system" fn collect(window: HWND, data: LPARAM) -> BOOL {
    // SAFETY: EnumWindows supplies a valid window handle; data points to the
    // exclusively borrowed Vec for this synchronous enumeration call.
    unsafe {
        let Ok(tool_window) = isize::try_from(WS_EX_TOOLWINDOW) else {
            return 0;
        };
        if IsWindowVisible(window) == 0
            || (GetWindowLongPtrW(window, GWL_EXSTYLE) & tool_window) != 0
        {
            return 1;
        }
        let mut text = vec![0_u16; 4096];
        let len = GetWindowTextW(window, text.as_mut_ptr(), 4096);
        let Ok(len) = usize::try_from(len) else {
            return 1;
        };
        if len == 0 {
            return 1;
        }
        let title = String::from_utf16_lossy(text.get(..len).unwrap_or_default());
        let mut pid = 0;
        GetWindowThreadProcessId(window, &raw mut pid);
        let app = program_of(pid);
        let output = &mut *(data as *mut Vec<WindowSummary>);
        output.push(WindowSummary {
            id: (window as usize).to_string(),
            title,
            app,
        });
    }
    1
}

#[async_trait]
impl WindowManager for WindowsWindowManager {
    async fn input_safety(&self) -> Result<hamnava_platform::InputSafetySnapshot, PlatformError> {
        crate::input_safety::snapshot().await
    }
    async fn find_element(
        &self,
        description: &str,
    ) -> Result<Option<hamnava_platform::MonitorBounds>, PlatformError> {
        crate::elements::find_element(description).await
    }
    async fn element_at(
        &self,
        x: i32,
        y: i32,
    ) -> Result<Option<hamnava_platform::MonitorBounds>, PlatformError> {
        crate::elements::element_at(x, y).await
    }
    async fn foreground(&self) -> Result<Option<String>, PlatformError> {
        tokio::task::spawn_blocking(|| {
            // SAFETY: no pointer arguments; the returned handle is used only for lookup.
            let window = unsafe { GetForegroundWindow() };
            if window.is_null() {
                return Ok(None);
            }
            let mut process_id = 0;
            // SAFETY: process_id is a valid writable integer for the synchronous call.
            unsafe {
                GetWindowThreadProcessId(window, &raw mut process_id);
            }
            if process_id == 0 || process_id == std::process::id() {
                return Ok(None);
            }
            Ok(Some((window as usize).to_string()))
        })
        .await
        .map_err(|_| PlatformError::Unavailable("foreground lookup failed".into()))?
    }
    async fn list(&self) -> Result<Vec<WindowSummary>, PlatformError> {
        tokio::task::spawn_blocking(|| {
            let mut windows = Vec::new();
            // SAFETY: the Vec is exclusively borrowed and remains alive while the
            // synchronous callback enumerates; the callback never retains its pointer.
            if unsafe { EnumWindows(Some(collect), (&raw mut windows) as LPARAM) } == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            Ok(windows)
        })
        .await
        .map_err(|error| PlatformError::Unavailable(error.to_string()))?
    }
    async fn focus(&self, id: &str) -> Result<(), PlatformError> {
        let id = id
            .parse::<usize>()
            .map_err(|_| PlatformError::Unavailable("invalid window identifier".into()))?;
        if !self
            .list()
            .await?
            .iter()
            .any(|window| window.id == id.to_string())
        {
            return Err(PlatformError::Unavailable(
                "window is no longer available".into(),
            ));
        }
        tokio::task::spawn_blocking(move || {
            let window = id as HWND;
            // SAFETY: these APIs validate window handles; an enumerated HWND may
            // disappear between calls, in which case the operation reports failure.
            unsafe {
                if IsIconic(window) != 0 {
                    ShowWindow(window, SW_RESTORE);
                }
                if SetForegroundWindow(window) == 0 {
                    return Err(PlatformError::Unavailable(
                        "Windows declined foreground activation".into(),
                    ));
                }
            }
            // Foreground activation can be asynchronous across input queues. Verify it
            // before reporting success; never blindly send keys after a denied focus.
            for _ in 0..20 {
                // SAFETY: GetForegroundWindow has no preconditions or retained pointers.
                if unsafe { GetForegroundWindow() } == window {
                    return Ok(());
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(PlatformError::Unavailable(
                "Windows did not focus the target window".into(),
            ))
        })
        .await
        .map_err(|error| PlatformError::Unavailable(error.to_string()))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    #[ignore = "Open Notepad before running"]
    async fn live_lists_notepad() {
        assert!(WindowsWindowManager
            .list()
            .await
            .unwrap()
            .iter()
            .any(|window| window.app.eq_ignore_ascii_case("notepad")));
    }
}
