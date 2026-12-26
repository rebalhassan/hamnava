use std::cell::RefCell;
use std::ffi::c_void;
use std::time::{Duration, Instant};

use accessibility_sys::{
    kAXErrorSuccess, kAXFocusedUIElementAttribute, kAXRoleAttribute, kAXSubroleAttribute,
    AXIsProcessTrusted, AXUIElementCopyAttributeValue, AXUIElementCreateSystemWide,
    AXUIElementRef, AXUIElementSetMessagingTimeout,
};
use core_foundation::base::{CFRelease, CFType, CFTypeRef, TCFType};
use core_foundation::string::CFString;
use core_graphics::access::ScreenCaptureAccess;
use core_graphics::display::CGDisplay;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager};
use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::platform::macos::MonitorHandleExtMacOS;
use tao::window::WindowBuilder;

/// Where the capture check writes its screenshot.
const CAPTURE_PATH: &str = "/tmp/mac-spike-capture.png";

thread_local! {
    /// The hotkey manager lives on the main thread, where macOS needs it.
    static MANAGER: RefCell<Option<GlobalHotKeyManager>> = const { RefCell::new(None) };
}

pub fn run() {
    println!("== 0. Permissions (of the terminal this runs in) ==");
    println!("screen recording: {}", ScreenCaptureAccess.preflight());
    // SAFETY: takes no arguments and only reads this process's trust state.
    println!("accessibility:    {}", unsafe { AXIsProcessTrusted() });

    let event_loop = EventLoop::new();

    println!("\n== 1 and 5. Displays: CoreGraphics, xcap and tao side by side ==");
    displays(&event_loop);

    // Two windows for the capture-exclusion check; kept alive by the loop.
    let protected = WindowBuilder::new()
        .with_title("PROTECTED - must NOT be in the PNG")
        .with_inner_size(LogicalSize::new(420.0, 240.0))
        .with_position(LogicalPosition::new(80.0, 120.0))
        .with_always_on_top(true)
        .with_content_protection(true)
        .build(&event_loop);
    let visible = WindowBuilder::new()
        .with_title("VISIBLE - must be in the PNG")
        .with_inner_size(LogicalSize::new(420.0, 240.0))
        .with_position(LogicalPosition::new(560.0, 120.0))
        .with_always_on_top(true)
        .build(&event_loop);
    if let Err(err) = protected.as_ref().and(visible.as_ref()) {
        println!("could not create the test windows: {err}");
    }

    println!("\n== 3. Hotkeys ==");
    match GlobalHotKeyManager::new() {
        Ok(manager) => {
            let ask = HotKey::new(Some(Modifiers::ALT), Code::KeyC);
            println!(
                "Option+C registered on the main thread (id {}): {:?}",
                ask.id(),
                manager.register(ask).map_err(|err| err.to_string())
            );
            MANAGER.with(|slot| *slot.borrow_mut() = Some(manager));
        }
        Err(err) => println!("GlobalHotKeyManager::new failed: {err}"),
    }
    println!(">>> Within 25 s: HOLD Option+C for a second, then release. Then tap Ctrl+Option+X.");
    println!(">>> Then click into a PASSWORD field (any site in Safari) and leave the cursor there.");

    let started = Instant::now();
    let mut captured = false;
    let mut registered_off_thread = false;
    let mut read_focus = false;
    event_loop.run(move |event, _, control_flow| {
        // Hold the windows for the life of the loop.
        let _ = (&protected, &visible);
        *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(50));
        if matches!(event, Event::NewEvents(StartCause::Init)) {
            return;
        }
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            println!("hotkey event: id {} {:?}", event.id(), event.state());
        }
        let elapsed = started.elapsed();
        if !captured && elapsed > Duration::from_secs(2) {
            captured = true;
            println!("\n== 1 and 2. Capture ==");
            std::thread::spawn(capture);
        }
        if !registered_off_thread && elapsed > Duration::from_secs(4) {
            registered_off_thread = true;
            std::thread::spawn(register_from_another_thread);
        }
        if !read_focus && elapsed > Duration::from_secs(25) {
            read_focus = true;
            println!("\n== 4. Accessibility: the focused element ==");
            focused_element();
        }
        if elapsed > Duration::from_secs(27) {
            println!("\ndone. Open {CAPTURE_PATH} and record the results");
            *control_flow = ControlFlow::Exit;
        }
    });
}

/// Prints every display three ways, and whether tao's numbers follow the
/// plan's Coordinate Rule (points times that display's scale factor).
fn displays(event_loop: &EventLoop<()>) {
    let ids = CGDisplay::active_displays().unwrap_or_default();
    for id in &ids {
        let display = CGDisplay::new(*id);
        let bounds = display.bounds();
        let scale = display.display_mode().map_or(0.0, |mode| {
            mode.pixel_width() as f64 / bounds.size.width.max(1.0)
        });
        println!(
            "CG   id {id}: origin ({}, {}) size {}x{} points, scale {scale}",
            bounds.origin.x, bounds.origin.y, bounds.size.width, bounds.size.height
        );
    }
    match xcap::Monitor::all() {
        Ok(monitors) => {
            for monitor in monitors {
                println!(
                    "xcap id {:?}: origin ({:?}, {:?}) size {:?}x{:?}, scale {:?}, primary {:?}",
                    monitor.id().ok(),
                    monitor.x().ok(),
                    monitor.y().ok(),
                    monitor.width().ok(),
                    monitor.height().ok(),
                    monitor.scale_factor().ok(),
                    monitor.is_primary().ok(),
                );
            }
        }
        Err(err) => println!("xcap::Monitor::all failed: {err}"),
    }
    for monitor in event_loop.available_monitors() {
        let id = monitor.native_id();
        let (position, size, scale) = (monitor.position(), monitor.size(), monitor.scale_factor());
        let bounds = CGDisplay::new(id).bounds();
        let expected = (
            (bounds.origin.x * scale).round() as i32,
            (bounds.origin.y * scale).round() as i32,
            (bounds.size.width * scale).round() as u32,
            (bounds.size.height * scale).round() as u32,
        );
        let rule = if expected == (position.x, position.y, size.width, size.height) {
            "MATCHES the Coordinate Rule"
        } else {
            "DOES NOT MATCH the Coordinate Rule"
        };
        println!(
            "tao  id {id}: position ({}, {}) size {}x{} physical, scale {scale} -> {rule} (expected {expected:?})",
            position.x, position.y, size.width, size.height
        );
    }
}

/// Captures the primary display and saves it for a person to look at.
fn capture() {
    let primary = xcap::Monitor::all().ok().and_then(|monitors| {
        monitors
            .into_iter()
            .find(|monitor| monitor.is_primary().unwrap_or(false))
    });
    let Some(monitor) = primary else {
        println!("no primary display found");
        return;
    };
    let began = Instant::now();
    match monitor.capture_image() {
        Ok(image) => {
            println!(
                "captured {}x{} pixels in {:?} (display is {:?}x{:?} points at scale {:?})",
                image.width(),
                image.height(),
                began.elapsed(),
                monitor.width().ok(),
                monitor.height().ok(),
                monitor.scale_factor().ok(),
            );
            match image.save(CAPTURE_PATH) {
                Ok(()) => println!("saved {CAPTURE_PATH}"),
                Err(err) => println!("could not save the capture: {err}"),
            }
        }
        Err(err) => println!("capture failed: {err}"),
    }
}

/// Registers a second hotkey from a worker thread by hopping to the main one.
fn register_from_another_thread() {
    let stop = HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyX);
    let result: Result<(), String> = dispatch2::run_on_main(move |_| {
        MANAGER.with(|slot| match slot.borrow().as_ref() {
            Some(manager) => manager.register(stop).map_err(|err| err.to_string()),
            None => Err("no manager".to_string()),
        })
    });
    println!(
        "Ctrl+Option+X registered from another thread (id {}): {result:?}",
        stop.id()
    );
}

/// Prints the role and subrole of whatever has keyboard focus.
fn focused_element() {
    // SAFETY: the system-wide element is created here and released below; the
    // focused element is returned retained and released below. Attribute
    // names are live `CFString`s for the duration of each call.
    unsafe {
        let system = AXUIElementCreateSystemWide();
        if system.is_null() {
            println!("no system-wide accessibility element");
            return;
        }
        AXUIElementSetMessagingTimeout(system, 0.25);
        let mut focused: CFTypeRef = std::ptr::null();
        let name = CFString::new(kAXFocusedUIElementAttribute);
        let err = AXUIElementCopyAttributeValue(system, name.as_concrete_TypeRef(), &mut focused);
        if err != kAXErrorSuccess || focused.is_null() {
            println!("could not read the focused element (AXError {err}); is Accessibility granted?");
        } else {
            let element = focused as AXUIElementRef;
            println!("role:    {:?}", attribute(element, kAXRoleAttribute));
            println!("subrole: {:?}  (a password field must say AXSecureTextField)", attribute(element, kAXSubroleAttribute));
            CFRelease(focused);
        }
        CFRelease(system as *const c_void);
    }
}

/// Reads one string attribute of `element`.
///
/// # Safety
/// `element` must be a live `AXUIElementRef`.
unsafe fn attribute(element: AXUIElementRef, name: &str) -> Option<String> {
    let name = CFString::new(name);
    let mut value: CFTypeRef = std::ptr::null();
    // SAFETY: `element` is live per this function's contract, and `value` is
    // a valid place to write the returned reference.
    let err = unsafe { AXUIElementCopyAttributeValue(element, name.as_concrete_TypeRef(), &mut value) };
    if err != kAXErrorSuccess || value.is_null() {
        return None;
    }
    // SAFETY: a successful copy returns a retained object we now own.
    let value = unsafe { CFType::wrap_under_create_rule(value) };
    value.downcast::<CFString>().map(|text| text.to_string())
}
