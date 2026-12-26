//! C3 on Windows: `RegisterHotKey` on a dedicated thread that pumps its own
//! message queue. Registering again (or dropping the registrar) posts
//! `WM_QUIT` to that thread, which unregisters before exiting.

use std::sync::mpsc;
use std::thread::JoinHandle;

use async_trait::async_trait;
use hamnava_platform::{
    Accelerator, HotkeyCallback, HotkeyEdgeCallback, HotkeyError, HotkeyHold, HotkeyRegistrar,
};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, UnregisterHotKey,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetMessageW, PeekMessageW, PostThreadMessageW, MSG, PM_NOREMOVE, PM_REMOVE, WM_HOTKEY, WM_QUIT,
    WM_USER,
};

use crate::keys::{hotkey_bindings, virtual_key};

struct Registrations(Vec<i32>);

impl Registrations {
    fn register(parsed: Accelerator) -> Result<Self, HotkeyError> {
        let mut registrations = Self(Vec::new());
        for (id, (modifiers, vk)) in (1..).zip(hotkey_bindings(parsed)) {
            // SAFETY: each id is unique on this thread; null HWND targets its queue.
            if unsafe { RegisterHotKey(std::ptr::null_mut(), id, modifiers, vk) } == 0 {
                let os = std::io::Error::last_os_error();
                return Err(if os.raw_os_error() == Some(ALREADY_REGISTERED) {
                    HotkeyError::NotGranted
                } else {
                    HotkeyError::Backend(Box::new(os))
                });
            }
            registrations.0.push(id);
        }
        Ok(registrations)
    }
}

impl Drop for Registrations {
    fn drop(&mut self) {
        for id in &self.0 {
            // SAFETY: these ids were registered on this same listener thread.
            unsafe { UnregisterHotKey(std::ptr::null_mut(), *id) };
        }
    }
}

fn listen_hold(
    parsed: Accelerator,
    callback: &HotkeyEdgeCallback,
    ready: &mpsc::Sender<Result<u32, HotkeyError>>,
) {
    // SAFETY: zero is valid initialization for the Win32 MSG POD.
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    // SAFETY: writable MSG and null HWND create this thread's own message queue.
    unsafe {
        PeekMessageW(
            &mut msg,
            std::ptr::null_mut(),
            WM_USER,
            WM_USER,
            PM_NOREMOVE,
        )
    };
    let _registrations = match Registrations::register(parsed) {
        Ok(registrations) => registrations,
        Err(err) => {
            let _ = ready.send(Err(err));
            return;
        }
    };
    // SAFETY: GetCurrentThreadId has no preconditions.
    let thread_id = unsafe { GetCurrentThreadId() };
    let mut edges = HotkeyHold::default();
    let mut held = false;
    if ready.send(Ok(thread_id)).is_ok() {
        loop {
            let got = if held {
                // SAFETY: valid MSG, null HWND reads only this thread's queue.
                unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) }
            } else {
                // SAFETY: valid MSG and no HWND; blocks until hotkey or WM_QUIT.
                let got = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
                if got <= 0 {
                    break;
                }
                got
            };
            if got != 0 {
                if msg.message == WM_QUIT {
                    break;
                }
                if msg.message == WM_HOTKEY {
                    held = true;
                    if let Some(edge) = edges.update(true) {
                        callback(edge);
                    }
                }
            }
            if held && !chord_down(parsed) {
                held = false;
                if let Some(edge) = edges.update(false) {
                    callback(edge);
                }
            }
            if held {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
    if let Some(edge) = edges.update(false) {
        callback(edge);
    }
}

fn chord_down(parsed: Accelerator) -> bool {
    fn down(key: i32) -> bool {
        // SAFETY: Win32 virtual-key query, no pointers or retained keyboard text.
        unsafe { GetAsyncKeyState(key) < 0 }
    }
    let Ok(key) = i32::try_from(virtual_key(parsed.key)) else {
        return false;
    };
    let m = parsed.modifiers;
    (down(key) || (parsed.key == hamnava_platform::Key::Super && down(0x5c)))
        && (!m.ctrl || down(0x11))
        && (!m.alt || down(0x12))
        && (!m.shift || down(0x10))
        && (!m.super_key || down(0x5b) || down(0x5c))
}

/// `ERROR_HOTKEY_ALREADY_REGISTERED`.
const ALREADY_REGISTERED: i32 = 1409;

/// Registers one system-wide hotkey through `RegisterHotKey`.
#[derive(Default)]
pub struct WindowsHotkeyRegistrar {
    active: Option<Listener>,
}

impl WindowsHotkeyRegistrar {
    /// Creates a registrar with nothing registered.
    ///
    /// # Examples
    ///
    /// ```
    /// use hamnava_platform_windows::WindowsHotkeyRegistrar;
    ///
    /// let registrar = WindowsHotkeyRegistrar::new();
    /// drop(registrar);
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

struct Listener {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        // SAFETY: PostThreadMessageW only enqueues a message. `thread_id`
        // came from the listener thread after it created its queue, and
        // that thread runs until it receives this WM_QUIT.
        unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[async_trait]
impl HotkeyRegistrar for WindowsHotkeyRegistrar {
    fn supports_hold(&self) -> bool {
        true
    }

    async fn register_hold(
        &mut self,
        accelerator: &str,
        callback: HotkeyEdgeCallback,
    ) -> Result<(), HotkeyError> {
        let parsed: Accelerator = accelerator
            .parse()
            .map_err(|err| HotkeyError::Backend(Box::new(err)))?;
        self.active = None;
        let (ready_tx, ready_rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("hamnava-voice-hotkey".into())
            .spawn(move || listen_hold(parsed, &callback, &ready_tx))
            .map_err(|err| HotkeyError::Backend(Box::new(err)))?;
        match ready_rx.recv() {
            Ok(Ok(thread_id)) => {
                self.active = Some(Listener {
                    thread_id,
                    thread: Some(thread),
                });
                Ok(())
            }
            Ok(Err(err)) => {
                let _ = thread.join();
                Err(err)
            }
            Err(_) => {
                let _ = thread.join();
                Err(HotkeyError::Backend("voice shortcut thread exited".into()))
            }
        }
    }
    async fn register(
        &mut self,
        accelerator: &str,
        callback: HotkeyCallback,
    ) -> Result<(), HotkeyError> {
        let parsed: Accelerator = accelerator
            .parse()
            .map_err(|err| HotkeyError::Backend(Box::new(err)))?;
        // Unregister the previous combination before claiming the new one.
        self.active = None;
        let (ready_tx, ready_rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("hamnava-hotkey".into())
            .spawn(move || listen(parsed, &callback, &ready_tx))
            .map_err(|err| HotkeyError::Backend(Box::new(err)))?;
        // Blocks only until the listener finishes registering its hotkey.
        match ready_rx.recv() {
            Ok(Ok(thread_id)) => {
                self.active = Some(Listener {
                    thread_id,
                    thread: Some(thread),
                });
                Ok(())
            }
            Ok(Err(err)) => {
                let _ = thread.join();
                Err(err)
            }
            Err(_) => {
                let _ = thread.join();
                Err(HotkeyError::Backend(
                    "hotkey thread exited before registering".into(),
                ))
            }
        }
    }

    async fn unregister(&mut self) {
        self.active = None;
    }
}

fn listen(
    parsed: Accelerator,
    callback: &HotkeyCallback,
    ready: &mpsc::Sender<Result<u32, HotkeyError>>,
) {
    // SAFETY: MSG is a plain C struct; all-zero is a valid value.
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    // SAFETY: `msg` is valid and writable. Peeking forces this thread's
    // message queue to exist before its id is handed out for posting.
    unsafe {
        PeekMessageW(
            &mut msg,
            std::ptr::null_mut(),
            WM_USER,
            WM_USER,
            PM_NOREMOVE,
        )
    };
    let _registrations = match Registrations::register(parsed) {
        Ok(registrations) => registrations,
        Err(err) => {
            let _ = ready.send(Err(err));
            return;
        }
    };
    // SAFETY: no preconditions.
    let thread_id = unsafe { GetCurrentThreadId() };
    if ready.send(Ok(thread_id)).is_ok() {
        loop {
            // SAFETY: `msg` is valid and writable; a null HWND accepts any
            // message for this thread. Returns 0 on WM_QUIT, -1 on error.
            let got = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
            if got <= 0 {
                break;
            }
            if msg.message == WM_HOTKEY {
                callback();
            }
        }
    }
}
