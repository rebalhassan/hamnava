//! The windows the probe opens itself. They belong to a second copy of this
//! program, because an app cannot be asked about its own controls.
use std::io::Read as _;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use block2::RcBlock;
use core_graphics::display::CGDisplay;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSAlert, NSApplication, NSApplicationActivationPolicy, NSBackingStoreType,
    NSButton, NSMenu, NSPopUpButton, NSSavePanel, NSStatusWindowLevel, NSTextField, NSView,
    NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{MainThreadMarker, NSObject, NSPoint, NSRect, NSSize, NSString};

use super::native::Element;

/// The longest any of these windows may stay, whatever happens.
const LIFE: Duration = Duration::from_secs(120);

/// A second copy of this program, ended when this is dropped. It also ends by
/// itself when this process does, or after [`LIFE`].
struct Copy(Child);

impl Copy {
    fn start(arguments: &[String]) -> Result<Self, String> {
        let program = std::env::current_exe().map_err(|error| error.to_string())?;
        Command::new(program)
            .arg("controls")
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .map(Self)
            .map_err(|error| error.to_string())
    }

    fn pid(&self) -> i32 {
        i32::try_from(self.0.id()).unwrap_or(0)
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The open test window.
pub struct Form {
    _copy: Copy,
    pub pid: i32,
    pub app: Element,
    pub window: Element,
}

impl Form {
    pub fn open() -> Result<Self, String> {
        let copy = Copy::start(&["form".into()])?;
        let pid = copy.pid();
        let app = Element::app(pid).ok_or("no element for the test window's process")?;
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
            let Some(window) = app.elements("AXWindows").into_iter().next() else {
                continue;
            };
            if control(&window, "ask").is_some() {
                app.turn_on("AXFrontmost");
                std::thread::sleep(Duration::from_millis(500));
                return Ok(Self {
                    _copy: copy,
                    pid,
                    app,
                    window,
                });
            }
        }
        Err("the test window did not open".into())
    }

    /// One of the form's own controls.
    pub fn control(&self, id: &str) -> Result<Element, String> {
        control(&self.window, id).ok_or_else(|| format!("the test window shows no \"{id}\""))
    }
}

/// By the identifier the form sets or, should macOS not pass that on, by what
/// only this control of the form has.
fn control(window: &Element, id: &str) -> Option<Element> {
    let (name, only) = match id {
        "ask" => ("AXTitle", "Ask"),
        "save" => ("AXTitle", "Save"),
        "menu" => ("AXTitle", "Menu"),
        "popup" => ("AXRole", "AXPopUpButton"),
        _ => ("AXRole", "AXTextField"),
    };
    window.elements("AXChildren").into_iter().find(|child| {
        child.text("AXIdentifier").as_deref() == Some(id)
            || child.text(name).as_deref() == Some(only)
    })
}

/// A window of a third process over `frame`, which lets clicks through or not.
pub struct Cover {
    _copy: Copy,
    pub pid: i32,
}

impl Cover {
    pub fn open(frame: [f64; 4], click_through: bool) -> Result<Self, String> {
        let mut arguments = vec!["cover".to_owned(), click_through.to_string()];
        arguments.extend(frame.iter().map(ToString::to_string));
        let copy = Copy::start(&arguments)?;
        let pid = copy.pid();
        Ok(Self { _copy: copy, pid })
    }
}

/// Shows a window if `arguments` ask for one, and returns only if they do not.
pub fn show_if_asked(arguments: &[String]) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    match arguments {
        [form] if form == "form" => show(mtm, form_window),
        [cover, click_through, frame @ ..] if cover == "cover" => {
            let frame: Vec<f64> = frame.iter().filter_map(|n| n.parse().ok()).collect();
            if let [x, y, w, h] = frame[..] {
                show(mtm, |mtm, _| {
                    cover_window(mtm, [x, y, w, h], click_through == "true")
                });
            }
        }
        _ => {}
    }
}

fn show(
    mtm: MainThreadMarker,
    open: impl FnOnce(MainThreadMarker, &NSApplication) -> Retained<NSWindow>,
) -> ! {
    // The other end closes when the probe ends, however it ends.
    std::thread::spawn(|| {
        let _ = std::io::stdin().read(&mut [0]);
        std::process::exit(0);
    });
    std::thread::spawn(|| {
        std::thread::sleep(LIFE);
        std::process::exit(0);
    });
    let app = NSApplication::sharedApplication(mtm);
    let _window = open(mtm, &app);
    app.run();
    std::process::exit(0)
}

fn new_window(
    mtm: MainThreadMarker,
    frame: NSRect,
    style: NSWindowStyleMask,
) -> Retained<NSWindow> {
    // SAFETY: releasing when closed, which would free it twice, is turned off below.
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            frame,
            style,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    // SAFETY: we keep the only reference for as long as the process lives.
    unsafe { window.setReleasedWhenClosed(false) };
    window
}

/// Accessibility counts down from the main screen's top, windows up from its bottom.
fn cover_window(
    mtm: MainThreadMarker,
    [x, y, w, h]: [f64; 4],
    through: bool,
) -> Retained<NSWindow> {
    let bottom = CGDisplay::main().bounds().size.height - y - h;
    let frame = NSRect::new(NSPoint::new(x, bottom), NSSize::new(w, h));
    let window = new_window(mtm, frame, NSWindowStyleMask::Borderless);
    window.setLevel(NSStatusWindowLevel);
    window.setAlphaValue(0.5);
    window.setIgnoresMouseEvents(through);
    window.orderFrontRegardless();
    window
}

define_class!(
    // SAFETY: NSObject has no rules for subclasses, and this has no `Drop`.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    struct Actions;

    impl Actions {
        /// An alert that holds up the press until it is closed, as many apps do.
        #[unsafe(method(ask:))]
        fn ask(&self, _sender: Option<&AnyObject>) {
            let alert = NSAlert::new(self.mtm());
            alert.setMessageText(&NSString::from_str("Opened by the probe. It closes by itself."));
            alert.runModal();
        }

        /// A Save panel that saves nothing.
        #[unsafe(method(save:))]
        fn save(&self, _sender: Option<&AnyObject>) {
            let mtm = self.mtm();
            let app = NSApplication::sharedApplication(mtm);
            let Some(window) = app.windows().firstObject() else {
                return;
            };
            let panel = NSSavePanel::savePanel(mtm);
            panel.beginSheetModalForWindow_completionHandler(&window, &RcBlock::new(|_| {}));
        }
    }
);

fn form_window(mtm: MainThreadMarker, app: &NSApplication) -> Retained<NSWindow> {
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    let window = new_window(
        mtm,
        NSRect::new(NSPoint::new(240.0, 240.0), NSSize::new(380.0, 220.0)),
        NSWindowStyleMask::Titled,
    );
    window.setTitle(&NSString::from_str("Hamnava probe"));

    // SAFETY: `init` of NSObject takes nothing and returns the object.
    let actions: Retained<Actions> = unsafe { msg_send![Actions::alloc(mtm), init] };
    let text = NSString::from_str;
    // SAFETY: `Actions` has both methods, and each takes one sender.
    let (ask, save, menu) = unsafe {
        let button = |title, action| {
            NSButton::buttonWithTitle_target_action(&text(title), Some(&actions), action, mtm)
        };
        (
            button("Ask", Some(sel!(ask:))),
            button("Save", Some(sel!(save:))),
            button("Menu", None),
        )
    };
    // A button does not keep its target, and this one must live as long as they do.
    std::mem::forget(actions);

    let entries = NSMenu::new(mtm);
    for title in ["One", "Two"] {
        // SAFETY: no action, so there is no selector to be wrong.
        unsafe { entries.addItemWithTitle_action_keyEquivalent(&text(title), None, &text("")) };
    }
    // SAFETY: an ordinary menu that the button keeps.
    unsafe { menu.setMenu(Some(&entries)) };

    let popup =
        NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), NSRect::ZERO, false);
    for title in ["One", "Two", "Three"] {
        popup.addItemWithTitle(&text(title));
    }
    let field = NSTextField::textFieldWithString(&text(""), mtm);

    let Some(content) = window.contentView() else {
        return window;
    };
    let views: [(&str, &NSView); 5] = [
        ("ask", &ask),
        ("save", &save),
        ("menu", &menu),
        ("popup", &popup),
        ("field", &field),
    ];
    let mut bottom = 20.0;
    for (id, view) in views {
        view.setAccessibilityIdentifier(Some(&text(id)));
        view.setFrame(NSRect::new(
            NSPoint::new(20.0, bottom),
            NSSize::new(160.0, 28.0),
        ));
        content.addSubview(view);
        bottom += 36.0;
    }
    window.makeKeyAndOrderFront(None);
    #[allow(deprecated)] // the newer call needs macOS 14
    app.activateIgnoringOtherApps(true);
    window
}
