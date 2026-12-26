//! Read-only native focused-field metadata. Never reads control names or values.
use hamnava_platform::{
    ForegroundWindowInfo, InputSafetySnapshot, InputSensitivity, PlatformError,
};
use std::{sync::Mutex, time::Duration};
use tokio::task::JoinHandle;
use windows::core::VARIANT;
use windows::Win32::{
    Foundation::E_FAIL,
    System::{
        Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_MULTITHREADED, SAFEARRAY,
        },
        Ole::{
            SafeArrayDestroy, SafeArrayGetDim, SafeArrayGetElement, SafeArrayGetLBound,
            SafeArrayGetUBound, SafeArrayGetVartype,
        },
        Variant::{VT_BOOL, VT_I4},
    },
    UI::Accessibility::{
        CUIAutomation8, IUIAutomation2, IUIAutomationElement, UIA_EditControlTypeId,
        UIA_IsPasswordPropertyId,
    },
};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    },
    UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId},
};

// Retain a timed-out/cancelled blocking job. Never start another until it finishes:
// misbehaving accessibility providers cannot create an unbounded thread backlog.
static JOB: Mutex<Option<JoinHandle<InputSafetySnapshot>>> = Mutex::new(None);
static QUERY: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

fn unavailable() -> PlatformError {
    PlatformError::Unavailable("Native focused-input inspection unavailable".into())
}

pub async fn snapshot() -> Result<InputSafetySnapshot, PlatformError> {
    let _permit = QUERY.try_acquire().map_err(|_| unavailable())?;
    let retired = {
        let mut job = JOB.lock().map_err(|_| unavailable())?;
        if job.as_ref().is_some_and(|task| !task.is_finished()) {
            return Err(unavailable());
        }
        let retired = job.take();
        *job = Some(tokio::task::spawn_blocking(inspect));
        retired
    };
    if let Some(retired) = retired {
        let _ = retired.await;
    }
    tokio::time::timeout(Duration::from_millis(900), async {
        loop {
            let finished = {
                let mut job = JOB.lock().map_err(|_| unavailable())?;
                if job.as_ref().is_some_and(JoinHandle::is_finished) {
                    job.take()
                } else {
                    None
                }
            };
            if let Some(task) = finished {
                return task.await.map_err(|_| unavailable());
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .map_err(|_| unavailable())?
}

pub struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: created only after successful CoInitializeEx on this same thread;
        // all COM interfaces are dropped before the apartment guard.
        unsafe {
            CoUninitialize();
        }
    }
}
struct Array(*mut SAFEARRAY);
impl Drop for Array {
    fn drop(&mut self) {
        // SAFETY: GetRuntimeId transferred ownership of this non-null SAFEARRAY.
        unsafe {
            let _ = SafeArrayDestroy(self.0);
        }
    }
}

/// Reads only the provider's runtime identity for a UI Automation element.
pub fn runtime_id(element: &IUIAutomationElement) -> windows::core::Result<Vec<i32>> {
    // SAFETY: live COM element; successful GetRuntimeId transfers an owned array.
    let raw = unsafe { element.GetRuntimeId()? };
    if raw.is_null() {
        return Err(windows::core::Error::from_win32());
    }
    let array = Array(raw);
    // SAFETY: owned live SAFEARRAY; validate its dimension and integer element size
    // before passing i32 output storage to SafeArrayGetElement.
    let valid = unsafe {
        SafeArrayGetDim(raw) == 1 && (*raw).cbElements == 4 && SafeArrayGetVartype(raw)? == VT_I4
    };
    if !valid {
        return Err(windows::core::Error::from_win32());
    }
    // SAFETY: validated one-dimensional array; dimension 1 exists.
    let low = unsafe { SafeArrayGetLBound(raw, 1)? };
    // SAFETY: validated one-dimensional array; dimension 1 exists.
    let high = unsafe { SafeArrayGetUBound(raw, 1)? };
    if high
        .checked_sub(low)
        .map_or(true, |length| !(0..64).contains(&length))
    {
        return Err(windows::core::Error::from_win32());
    }
    let mut id = Vec::new();
    for index in low..=high {
        let mut value = 0i32;
        // SAFETY: index is in the validated bound and value is writable i32 storage.
        unsafe {
            SafeArrayGetElement(
                raw,
                std::ptr::from_ref(&index),
                std::ptr::from_mut(&mut value).cast(),
            )?;
        }
        id.push(value);
    }
    drop(array);
    Ok(id)
}

fn inspect() -> InputSafetySnapshot {
    let mut snapshot = InputSafetySnapshot {
        sensitivity: InputSensitivity::Unknown,
        ..InputSafetySnapshot::default()
    };
    // SAFETY: these APIs validate desktop/window handles; output buffers below are
    // live and explicitly bounded. No handles or pointers escape this worker.
    let window = unsafe { GetForegroundWindow() };
    if window.is_null() {
        return snapshot;
    }
    let mut pid = 0;
    // SAFETY: pid is writable storage; window is used only in synchronous metadata APIs.
    unsafe {
        GetWindowThreadProcessId(window, std::ptr::from_mut(&mut pid));
    }
    if pid == 0 {
        return snapshot;
    }
    if pid == std::process::id() {
        snapshot.own_window_focused = true;
        return snapshot;
    }
    let mut title = vec![0u16; 4096];
    // SAFETY: title contains 4096 writable UTF-16 units.
    let length = unsafe { GetWindowTextW(window, title.as_mut_ptr(), 4096) };
    let title = String::from_utf16_lossy(
        title
            .get(..usize::try_from(length).unwrap_or(0))
            .unwrap_or_default(),
    );
    let mut app = String::new();
    // SAFETY: OpenProcess validates pid and requests only read-only query rights.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if !process.is_null() {
        let mut path = vec![0u16; 32768];
        let mut length = 32768;
        // SAFETY: process is live, path is length writable units, and length is writable.
        if unsafe {
            QueryFullProcessImageNameW(
                process,
                0,
                path.as_mut_ptr(),
                std::ptr::from_mut(&mut length),
            )
        } != 0
        {
            let path = String::from_utf16_lossy(
                path.get(..usize::try_from(length).unwrap_or(0))
                    .unwrap_or_default(),
            );
            app = std::path::Path::new(&path)
                .file_stem()
                .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
        }
        // SAFETY: owned successful OpenProcess handle, closed exactly once.
        unsafe {
            CloseHandle(process);
        }
    }
    snapshot.window_id = Some((window as usize).to_string());
    snapshot.foreground = Some(ForegroundWindowInfo {
        title: Some(title),
        app_id: Some(app.clone()),
    });
    match inspect_field(pid) {
        // SAFETY: no arguments; final lookup checks the foreground did not change.
        Ok((sensitivity, focus_id)) if unsafe { GetForegroundWindow() } == window => {
            snapshot.sensitivity = sensitivity;
            snapshot.focus_id = focus_id;
        }
        Ok(_) => tracing::info!(app = %app, "input safety: foreground changed during inspection"),
        // Why native input will be refused; the app name only, never field contents.
        Err(reason) => tracing::info!(app = %app, reason, "input safety: focused field unverified"),
    }
    snapshot
}

/// Accepts only a canonical UI Automation Boolean; unsupported metadata is an error.
pub fn password_flag(value: &VARIANT) -> windows::core::Result<bool> {
    // SAFETY: value is an owned VARIANT. Reading its discriminant is valid;
    // only a real VT_BOOL is accepted, never an unsupported/default/coerced value.
    if unsafe { value.as_raw().Anonymous.Anonymous.vt } != VT_BOOL.0 {
        return Err(windows::core::Error::from_hresult(E_FAIL));
    }
    bool::try_from(value)
}
fn focused_password(element: &IUIAutomationElement) -> windows::core::Result<bool> {
    // SAFETY: live element; ignoreDefaultValue=true preserves NotSupported rather
    // than fabricating false when the provider cannot report the password property.
    let value = unsafe { element.GetCurrentPropertyValueEx(UIA_IsPasswordPropertyId, true)? };
    password_flag(&value).or_else(|error| {
        // Password fields are always Edit controls. A button, link, list or
        // web document that does not report the property cannot be one; an
        // Edit that does not report it stays unverified.
        // SAFETY: read-only property on the same live element.
        if unsafe { element.CurrentControlType()? } == UIA_EditControlTypeId {
            Err(error)
        } else {
            Ok(false)
        }
    })
}
fn inspect_field(pid: u32) -> Result<(InputSensitivity, Vec<i32>), &'static str> {
    inspect_steps(pid).map_err(|(step, _)| step)
}

fn inspect_steps(
    pid: u32,
) -> Result<(InputSensitivity, Vec<i32>), (&'static str, windows::core::Error)> {
    let fail = |step: &'static str| move |error| (step, error);
    let refuse = |step: &'static str| (step, windows::core::Error::from_hresult(E_FAIL));
    // SAFETY: worker-local COM apartment; failures do not construct the guard.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(fail("COM unavailable"))?;
    }
    let _apartment = Apartment;
    // SAFETY: in-process UI Automation class, initialized MTA, owned interface.
    let automation: IUIAutomation2 =
        unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER) }
            .map_err(fail("UI Automation unavailable"))?;
    // SAFETY: live owned UIA interface. Native RPC deadlines bound provider calls.
    unsafe {
        automation
            .SetConnectionTimeout(150)
            .map_err(fail("UI Automation unavailable"))?;
        automation
            .SetTransactionTimeout(150)
            .map_err(fail("UI Automation unavailable"))?;
    }
    // SAFETY: live UIA interface, returns an owned focused-element reference.
    let first = unsafe { automation.GetFocusedElement() }.map_err(fail("no focused element"))?;
    // SAFETY: read-only properties on live element; never asks for its Name or Value.
    let (process, focused) = unsafe {
        (
            first
                .CurrentProcessId()
                .map_err(fail("focused element unreadable"))?,
            first
                .CurrentHasKeyboardFocus()
                .map_err(fail("focused element unreadable"))?,
        )
    };
    let password =
        focused_password(&first).map_err(fail("text field hides whether it is a password"))?;
    if u32::try_from(process).ok() != Some(pid) {
        return Err(refuse("focused element belongs to another process"));
    }
    if !focused.as_bool() {
        return Err(refuse("focused element lacks keyboard focus"));
    }
    let focus_id = runtime_id(&first).map_err(fail("focused element has no runtime id"))?;
    // SAFETY: same live UIA interface; compare two owned references, then ensure the
    // verified element still reports keyboard focus before declaring its property safe.
    let second =
        unsafe { automation.GetFocusedElement() }.map_err(fail("focus moved during inspection"))?;
    // SAFETY: live references from this apartment; query-only comparisons/properties.
    let moved = fail("focus moved during inspection");
    if unsafe {
        !automation
            .CompareElements(&first, &second)
            .map_err(moved)?
            .as_bool()
            || !second.CurrentHasKeyboardFocus().map_err(moved)?.as_bool()
    } {
        return Err(refuse("focus moved during inspection"));
    }
    if focused_password(&second).map_err(moved)? != password {
        return Err(refuse("focus moved during inspection"));
    }
    Ok((
        if password {
            InputSensitivity::Password
        } else {
            InputSensitivity::NonPassword
        },
        focus_id,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unsupported_or_coercible_values_are_never_a_safe_password_property() {
        assert!(password_flag(&VARIANT::new()).is_err());
        assert!(password_flag(&VARIANT::from("false")).is_err());
        assert!(!password_flag(&VARIANT::from(false)).unwrap());
        assert!(password_flag(&VARIANT::from(true)).unwrap());
    }
    #[tokio::test]
    #[ignore = "Focus a native or browser password field; never enter a real credential"]
    async fn live_password_property_is_detected_without_reading_its_value() {
        let snapshot = snapshot().await.unwrap();
        assert_eq!(snapshot.sensitivity, InputSensitivity::Password);
        assert_ne!(snapshot.focus_id, [] as [i32; 0]);
    }
}
