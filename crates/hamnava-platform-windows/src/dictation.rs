//! Metadata-only focus checks and bounded, non-submitting Windows dictation input.

use std::{
    mem::size_of,
    path::Path,
    ptr,
    sync::atomic::{AtomicBool, Ordering},
    sync::Arc,
    time::{Duration, Instant},
};

use tokio::sync::Semaphore;
use windows::Win32::{
    System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED},
    UI::Accessibility::{
        CUIAutomation8, IUIAutomation2, IUIAutomationElement, IUIAutomationTextPattern,
        IUIAutomationValuePattern, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
        UIA_IsPasswordPropertyId, UIA_IsReadOnlyAttributeId, UIA_TextPatternId, UIA_ValuePatternId,
    },
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, HWND},
    Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY},
    System::Threading::{
        OpenProcess, OpenProcessToken, QueryFullProcessImageNameW,
        PROCESS_QUERY_LIMITED_INFORMATION,
    },
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
            KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU,
            VK_RETURN, VK_RWIN, VK_SHIFT,
        },
        WindowsAndMessaging::{
            GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowLongPtrW,
            GetWindowThreadProcessId, PostMessageW, ES_MULTILINE, ES_WANTRETURN, GUITHREADINFO,
            GWL_STYLE, WM_CHAR,
        },
    },
};

use crate::input_safety::{password_flag, runtime_id, Apartment};

// A timed-out UIA provider must not leave us spawning unbounded queries.
static ACCESS: Semaphore = Semaphore::const_new(1);
const INSPECTION_TIMEOUT: Duration = Duration::from_millis(850);
const MAX_UNITS: usize = 8_192;
/// Window class of the Windows 11 Notepad text box.
///
/// It looks up injected characters late, so a burst that arrives while it is
/// busy comes out as its last character repeated: a sentence becomes dots.
const LATE_READER: &str = "RichEditD2DPT";

/// Opaque window, process and UI Automation identity for an editable field.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct DictationTarget {
    window: usize,
    process: u32,
    control: Vec<i32>,
    app: String,
    multiline: bool,
    line_breaks: bool,
}

impl DictationTarget {
    /// Returns the executable basename, not a window title or field value.
    ///
    /// # Examples
    /// ```no_run
    /// # fn show(target: &hamnava_platform_windows::dictation::DictationTarget) {
    /// let _app = target.app_name();
    /// # }
    /// ```
    #[must_use]
    pub fn app_name(&self) -> &str {
        &self.app
    }

    /// Returns whether this is an editable document control.
    ///
    /// # Examples
    /// ```no_run
    /// # fn show(target: &hamnava_platform_windows::dictation::DictationTarget) {
    /// let _document = target.is_document();
    /// # }
    /// ```
    #[must_use]
    pub const fn is_document(&self) -> bool {
        self.multiline
    }

    /// Returns whether Enter inserts a new line here rather than submitting.
    ///
    /// True for documents, multi-line Win32 edits that want Return, and fields
    /// that report ARIA `multiline=true`. Only then may text contain `\n`.
    ///
    /// # Examples
    /// ```no_run
    /// # fn show(target: &hamnava_platform_windows::dictation::DictationTarget) {
    /// let _breaks = target.accepts_line_breaks();
    /// # }
    /// ```
    #[must_use]
    pub const fn accepts_line_breaks(&self) -> bool {
        self.line_breaks
    }
}

/// Native dispatch status; none of these outcomes imply a message was submitted.
#[derive(Debug, Eq, PartialEq)]
pub enum DictationInsert {
    /// Windows accepted all events in the Unicode batch.
    Inserted,
    /// No text events were accepted.
    Refused,
    /// Some events may have reached a field; never retry automatically.
    Uncertain,
}

/// Inspects an external, non-elevated, positively writable field without reading its content.
///
/// # Examples
/// ```no_run
/// # async fn example() {
/// let _target = hamnava_platform_windows::dictation::target().await;
/// # }
/// ```
pub async fn target() -> Option<DictationTarget> {
    let permit = ACCESS.try_acquire().ok()?;
    let job = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        inspect()
    });
    tokio::time::timeout(INSPECTION_TIMEOUT, job)
        .await
        .ok()?
        .ok()?
}

/// Rechecks the exact focused control and dispatches literal Unicode only.
///
/// Focus can change between the last verification and the native call. An
/// uncertain result must not be retried; a refused one typed nothing. `\n` is
/// typed as Shift+Enter only into a field whose
/// [`DictationTarget::accepts_line_breaks`] is true; there, and for any other
/// control character, the text is refused.
///
/// # Examples
/// ```no_run
/// # async fn example(target: hamnava_platform_windows::dictation::DictationTarget) {
/// use std::{sync::{Arc, atomic::AtomicBool}, time::{Duration, Instant}};
/// let _status = hamnava_platform_windows::dictation::insert(target, "Hello".into(),
/// Instant::now() + Duration::from_millis(1500), Arc::new(AtomicBool::new(false))).await;
/// # }
/// ```
pub async fn insert(
    target: DictationTarget,
    text: String,
    deadline: Instant,
    cancelled: Arc<AtomicBool>,
) -> DictationInsert {
    let Some(units) = text_units(&text, target.line_breaks) else {
        return DictationInsert::Refused;
    };
    let Ok(permit) = ACCESS.try_acquire() else {
        return DictationInsert::Refused;
    };
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        insert_checked(&target, &units, deadline, &cancelled)
    })
    .await
    .unwrap_or(DictationInsert::Uncertain)
}

fn matches_target(expected: &DictationTarget, current: Option<&DictationTarget>) -> bool {
    current == Some(expected)
}

/// One dispatchable step: a literal UTF-16 unit, or a Shift+Enter soft break.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Text(u16),
    LineBreak,
}

/// Plans literal Unicode input. `\n` becomes a Shift+Enter break only when the
/// field accepts line breaks; every other control character is refused.
fn text_units(text: &str, line_breaks: bool) -> Option<Vec<Unit>> {
    if text.is_empty()
        || text
            .chars()
            .any(|c| c.is_control() && !(c == '\n' && line_breaks))
    {
        return None;
    }
    let mut units = Vec::new();
    for line in text.split('\n') {
        units.extend(line.encode_utf16().map(Unit::Text));
        units.push(Unit::LineBreak);
        if units.len() > MAX_UNITS.saturating_add(1) {
            return None;
        }
    }
    // `split` yields one more line than there are separators.
    units.pop();
    (units.len() <= MAX_UNITS).then_some(units)
}

const fn write_outcome(written: u32, requested: u32) -> DictationInsert {
    if written == 0 {
        DictationInsert::Refused
    } else if written == requested {
        DictationInsert::Inserted
    } else {
        DictationInsert::Uncertain
    }
}

fn modifiers_down() -> bool {
    [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN]
        .into_iter()
        .any(|key| {
            // SAFETY: query-only global key state for a fixed virtual-key value.
            unsafe { GetAsyncKeyState(i32::from(key)) < 0 }
        })
}

fn insert_checked(
    expected: &DictationTarget,
    units: &[Unit],
    deadline: Instant,
    cancelled: &AtomicBool,
) -> DictationInsert {
    let too_late = || cancelled.load(Ordering::Acquire) || Instant::now() >= deadline;
    let modifier_wait = Instant::now() + Duration::from_millis(160);
    while modifiers_down() && Instant::now() < modifier_wait && !too_late() {
        std::thread::sleep(Duration::from_millis(5));
    }
    if too_late() || modifiers_down() {
        return DictationInsert::Refused;
    }
    let events = input_events(units);
    let (Ok(count), Ok(size)) = (
        u32::try_from(events.len()),
        i32::try_from(size_of::<INPUT>()),
    ) else {
        return DictationInsert::Refused;
    };
    if too_late() || !matches_target(expected, inspect().as_ref()) || modifiers_down() {
        return DictationInsert::Refused;
    }
    // SAFETY: Read-only foreground recheck; HWND is compared, not dereferenced.
    if unsafe { GetForegroundWindow() } as usize != expected.window || too_late() {
        return DictationInsert::Refused;
    }
    if let Some(field) = late_reader(expected.window as HWND) {
        return post_units(field, units);
    }
    // SAFETY: buffer contains exactly count initialized INPUT events. Every
    // entry is a literal Unicode unit, or one of the four Shift/Return events of
    // a soft line break that `text_units` only plans for multi-line fields.
    let written = unsafe { SendInput(count, events.as_ptr(), size) };
    if written != count && units.contains(&Unit::LineBreak) {
        let release = [virtual_key_event(VK_SHIFT, true)];
        // SAFETY: one initialized key-up event; never leave Shift logically down
        // after a partially accepted batch.
        unsafe { SendInput(1, release.as_ptr(), size) };
    }
    write_outcome(written, count)
}

/// The focused text box of the foreground `window`, if it is a [`LATE_READER`].
fn late_reader(window: HWND) -> Option<HWND> {
    // SAFETY: an all-zero GUITHREADINFO is valid; its size is set before use.
    let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
    info.cbSize = u32::try_from(size_of::<GUITHREADINFO>()).ok()?;
    // SAFETY: read-only thread lookup, then a writable record of the stated size.
    let found = unsafe {
        let thread = GetWindowThreadProcessId(window, ptr::null_mut());
        thread != 0 && GetGUIThreadInfo(thread, &raw mut info) != 0
    };
    (found && !info.hwndFocus.is_null() && class_name(info.hwndFocus) == LATE_READER)
        .then_some(info.hwndFocus)
}

/// Queues each unit as its own message, which carries the character with it.
fn post_units(field: HWND, units: &[Unit]) -> DictationInsert {
    let posted = units.iter().take_while(|unit| {
        let character = match unit {
            Unit::Text(unit) => *unit,
            Unit::LineBreak => u16::from(b'\r'),
        };
        // SAFETY: WM_CHAR carries plain integers; a stale HWND makes this fail.
        unsafe { PostMessageW(field, WM_CHAR, usize::from(character), 1) != 0 }
    });
    match posted.count() {
        0 => DictationInsert::Refused,
        count if count == units.len() => DictationInsert::Inserted,
        _ => DictationInsert::Uncertain,
    }
}

fn class_name(window: HWND) -> String {
    let mut class = [0_u16; 64];
    // SAFETY: read-only query into a writable buffer of the stated length.
    let len = unsafe { GetClassNameW(window, class.as_mut_ptr(), 64) };
    usize::try_from(len)
        .ok()
        .and_then(|len| class.get(..len))
        .map(String::from_utf16_lossy)
        .unwrap_or_default()
}

fn input_events(units: &[Unit]) -> Vec<INPUT> {
    units
        .iter()
        .flat_map(|&unit| match unit {
            Unit::Text(unit) => vec![unicode_event(unit, false), unicode_event(unit, true)],
            Unit::LineBreak => vec![
                virtual_key_event(VK_SHIFT, false),
                virtual_key_event(VK_RETURN, false),
                virtual_key_event(VK_RETURN, true),
                virtual_key_event(VK_SHIFT, true),
            ],
        })
        .collect()
}

const fn unicode_event(unit: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: 0,
                wScan: unit,
                dwFlags: KEYEVENTF_UNICODE | if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

const fn virtual_key_event(key: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

struct OwnedHandle(HANDLE);
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: constructors below create this guard only for owned successful handles.
        unsafe { CloseHandle(self.0) };
    }
}

fn inspect_process(pid: u32) -> Option<String> {
    // SAFETY: read-only process query; null indicates refusal.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return None;
    }
    let process = OwnedHandle(process);
    let mut token = ptr::null_mut();
    // SAFETY: valid process handle and writable token slot; no token modification requested.
    if unsafe { OpenProcessToken(process.0, TOKEN_QUERY, &raw mut token) } == 0 || token.is_null() {
        return None;
    }
    let token = OwnedHandle(token);
    let mut elevated = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut returned = 0;
    let size = u32::try_from(size_of::<TOKEN_ELEVATION>()).ok()?;
    // SAFETY: writable elevation record and length, matching TokenElevation.
    if unsafe {
        GetTokenInformation(
            token.0,
            TokenElevation,
            (&raw mut elevated).cast(),
            size,
            &raw mut returned,
        )
    } == 0
        || returned != size
        || elevated.TokenIsElevated != 0
    {
        return None;
    }
    let mut path = vec![0; 32_768];
    let mut len = u32::try_from(path.len()).ok()?;
    // SAFETY: valid handle and matching allocated UTF-16 output buffer length.
    if unsafe { QueryFullProcessImageNameW(process.0, 0, path.as_mut_ptr(), &raw mut len) } == 0 {
        return None;
    }
    let path = String::from_utf16(path.get(..usize::try_from(len).ok()?)?).ok()?;
    let app = Path::new(&path).file_stem()?.to_str()?.to_ascii_lowercase();
    if matches!(
        app.as_str(),
        "consent" | "logonui" | "lockapp" | "winlogon" | "credentialuibroker"
    ) {
        return None;
    }
    Some(app)
}

fn is_writable(element: &IUIAutomationElement) -> Option<bool> {
    // SAFETY: query read-only metadata on the owned UIA element and pattern interfaces.
    unsafe {
        if let Ok(value) =
            element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
        {
            return Some(!value.CurrentIsReadOnly().ok()?.as_bool());
        }
        let text = element
            .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
            .ok()?;
        let readonly = text
            .DocumentRange()
            .ok()?
            .GetAttributeValue(UIA_IsReadOnlyAttributeId)
            .ok()?;
        Some(!password_flag(&readonly).ok()?)
    }
}

fn inspect() -> Option<DictationTarget> {
    // SAFETY: read-only foreground lookup and writable PID out parameter.
    let window = unsafe { GetForegroundWindow() };
    if window.is_null() {
        return None;
    }
    let mut pid = 0;
    // SAFETY: read-only lookup for the HWND and a valid writable PID slot.
    unsafe { GetWindowThreadProcessId(window, &raw mut pid) };
    if pid == 0 || pid == std::process::id() {
        return None;
    }
    let app = inspect_process(pid)?;
    // SAFETY: COM is initialized and scoped to the current blocking worker.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()? };
    let _apartment = Apartment;
    // SAFETY: all interfaces remain in this COM apartment; metadata only.
    let (automation, field, multiline) = unsafe {
        let automation: IUIAutomation2 =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
        automation.SetConnectionTimeout(110).ok()?;
        automation.SetTransactionTimeout(110).ok()?;
        let field = automation.GetFocusedElement().ok()?;
        if u32::try_from(field.CurrentProcessId().ok()?).ok()? != pid
            || !field.CurrentHasKeyboardFocus().ok()?.as_bool()
            || !field.CurrentIsEnabled().ok()?.as_bool()
        {
            return None;
        }
        let control = field.CurrentControlType().ok()?;
        if control != UIA_EditControlTypeId && control != UIA_DocumentControlTypeId {
            return None;
        }
        let password = field
            .GetCurrentPropertyValueEx(UIA_IsPasswordPropertyId, true)
            .ok()?;
        if password_flag(&password).ok()? {
            return None;
        }
        let multiline = control == UIA_DocumentControlTypeId;
        (automation, field, multiline)
    };
    let line_breaks = multiline || edit_accepts_line_breaks(&field);
    if !is_writable(&field)? {
        return None;
    }
    let control = runtime_id(&field).ok()?;
    // SAFETY: recheck foreground and compare live UIA identities; never read text.
    unsafe {
        let current = automation.GetFocusedElement().ok()?;
        if GetForegroundWindow() != window
            || !automation.CompareElements(&field, &current).ok()?.as_bool()
            || !current.CurrentHasKeyboardFocus().ok()?.as_bool()
            || control.is_empty()
        {
            return None;
        }
    }
    Some(DictationTarget {
        window: window as usize,
        process: pid,
        control,
        app,
        multiline,
        line_breaks,
    })
}

/// Metadata-only check that an Edit control inserts a newline for Enter.
///
/// Win32 edits need both `ES_MULTILINE` and `ES_WANTRETURN` (otherwise Enter
/// activates a dialog's default button). Chromium and Electron fields report
/// `multiline=true` in their ARIA properties. Anything else is single-line.
fn edit_accepts_line_breaks(field: &IUIAutomationElement) -> bool {
    // SAFETY: read-only metadata on the owned UIA element; the HWND is only passed
    // to read-only user32 queries and never dereferenced.
    unsafe {
        if let Ok(hwnd) = field.CurrentNativeWindowHandle() {
            let hwnd = hwnd.0 as *mut core::ffi::c_void;
            let class = class_name(hwnd);
            if is_win32_edit_class(&class) {
                let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
                return win32_edit_breaks(style);
            }
        }
        field
            .CurrentAriaProperties()
            .is_ok_and(|aria| aria_multiline(&aria.to_string()))
    }
}

fn is_win32_edit_class(class: &str) -> bool {
    let class = class.to_ascii_lowercase();
    class == "edit" || class.starts_with("richedit")
}

fn win32_edit_breaks(style: isize) -> bool {
    let required = isize::try_from(ES_MULTILINE | ES_WANTRETURN).unwrap_or(isize::MAX);
    style & required == required
}

fn aria_multiline(properties: &str) -> bool {
    properties
        .split(';')
        .any(|pair| pair.trim().eq_ignore_ascii_case("multiline=true"))
}

#[cfg(test)]
mod tests;
