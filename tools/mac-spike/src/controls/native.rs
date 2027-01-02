//! The macOS calls the questions need: accessibility, windows and processes.
use std::ffi::{c_int, c_void};
use std::time::{Duration, Instant};

use accessibility_sys::{
    kAXErrorNoValue, kAXErrorSuccess, kAXValueTypeCGPoint, kAXValueTypeCGSize, AXError,
    AXUIElementCopyAttributeValue, AXUIElementCopyElementAtPosition,
    AXUIElementCopyMultipleAttributeValues, AXUIElementCreateApplication,
    AXUIElementCreateSystemWide, AXUIElementGetPid, AXUIElementGetTypeID,
    AXUIElementIsAttributeSettable, AXUIElementPerformAction, AXUIElementRef,
    AXUIElementSetAttributeValue, AXUIElementSetMessagingTimeout, AXValueGetTypeID,
    AXValueGetValue, AXValueRef, AXValueType,
};
use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFHash, CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use core_graphics::geometry::CGRect;
use core_graphics::window::{
    copy_window_info, kCGNullWindowID, kCGWindowBounds, kCGWindowLayer,
    kCGWindowListOptionOnScreenOnly, kCGWindowName, kCGWindowNumber, kCGWindowOwnerName,
    kCGWindowOwnerPID,
};

use super::{Listed, Seen};

/// What the app uses for every call but an action.
pub const TIMEOUT: Duration = Duration::from_millis(250);
/// Where one read stops, as in the app.
const MOST_NODES: usize = 5_000;

/// What the app will ask for, in one call per control. Names are read, so that
/// the time is right, and never leave [`read`].
const ATTRIBUTES: [&str; 17] = [
    "AXRole",
    "AXSubrole",
    "AXChildren",
    "AXVisibleRows",
    "AXTitle",
    "AXDescription",
    "AXPlaceholderValue",
    "AXHelp",
    "AXIdentifier",
    "AXPosition",
    "AXSize",
    "AXEnabled",
    "AXFocused",
    "AXSelected",
    "AXExpanded",
    "AXDisclosing",
    "AXTitleUIElement",
];

/// One accessibility element of some app.
#[derive(Clone, PartialEq)]
pub struct Element(CFType);

impl Element {
    fn adopt(raw: CFType) -> Option<Self> {
        // SAFETY: takes no arguments and returns a constant.
        if raw.type_of() != unsafe { AXUIElementGetTypeID() } {
            return None;
        }
        let element = Self(raw);
        element.wait_at_most(TIMEOUT);
        Some(element)
    }

    /// # Safety
    /// `raw` must be null or a retained element the caller gives up.
    unsafe fn created(raw: AXUIElementRef) -> Option<Self> {
        if raw.is_null() {
            return None;
        }
        // SAFETY: non-null, and ours per this function's contract.
        Self::adopt(unsafe { CFType::wrap_under_create_rule(raw as CFTypeRef) })
    }

    pub fn app(pid: i32) -> Option<Self> {
        // SAFETY: any pid is accepted; the created reference is handed over.
        unsafe { Self::created(AXUIElementCreateApplication(pid)) }
    }

    pub fn system() -> Option<Self> {
        // SAFETY: takes no arguments; the created reference is handed over.
        unsafe { Self::created(AXUIElementCreateSystemWide()) }
    }

    fn raw(&self) -> AXUIElementRef {
        self.0.as_CFTypeRef() as AXUIElementRef
    }

    fn wait_at_most(&self, timeout: Duration) {
        // SAFETY: a live element. A refusal leaves the system's own timeout.
        unsafe { AXUIElementSetMessagingTimeout(self.raw(), timeout.as_secs_f32()) };
    }

    fn get(&self, name: &str) -> Result<CFType, AXError> {
        let name = CFString::new(name);
        let mut value: CFTypeRef = std::ptr::null();
        // SAFETY: a live element and string, and a valid place for the result.
        let code = unsafe {
            AXUIElementCopyAttributeValue(self.raw(), name.as_concrete_TypeRef(), &raw mut value)
        };
        if code != kAXErrorSuccess {
            return Err(code);
        }
        if value.is_null() {
            return Err(kAXErrorNoValue);
        }
        // SAFETY: a successful copy returns a non-null object we now own.
        Ok(unsafe { CFType::wrap_under_create_rule(value) })
    }

    pub fn text(&self, name: &str) -> Option<String> {
        string(&self.get(name).ok()?)
    }

    /// An attribute that names another element, or the code of the failure.
    pub fn element(&self, name: &str) -> Result<Self, AXError> {
        Self::adopt(self.get(name)?).ok_or(kAXErrorNoValue)
    }

    pub fn elements(&self, name: &str) -> Vec<Self> {
        self.get(name)
            .map(|value| elements(&value))
            .unwrap_or_default()
    }

    pub fn frame(&self) -> Option<[f64; 4]> {
        let [x, y] = pair(&self.get("AXPosition").ok()?, kAXValueTypeCGPoint)?;
        let [w, h] = pair(&self.get("AXSize").ok()?, kAXValueTypeCGSize)?;
        Some([x, y, w, h])
    }

    pub fn pid(&self) -> Option<i32> {
        let mut pid = 0;
        // SAFETY: a live element and a valid place for the result.
        let code = unsafe { AXUIElementGetPid(self.raw(), &raw mut pid) };
        (code == kAXErrorSuccess).then_some(pid)
    }

    /// What this element, an app or the whole system, finds at a point.
    #[allow(clippy::cast_possible_truncation)] // screen coordinates fit an f32
    pub fn at(&self, x: f64, y: f64) -> Result<Self, AXError> {
        let mut found: AXUIElementRef = std::ptr::null_mut();
        // SAFETY: a live element and a valid place for the result.
        let code = unsafe {
            AXUIElementCopyElementAtPosition(self.raw(), x as f32, y as f32, &raw mut found)
        };
        if code != kAXErrorSuccess {
            return Err(code);
        }
        // SAFETY: a successful copy returns null or an element we now own.
        unsafe { Self::created(found) }.ok_or(kAXErrorNoValue)
    }

    pub fn settable(&self, name: &str) -> bool {
        let name = CFString::new(name);
        let mut settable = 0;
        // SAFETY: a live element and string, and a valid place for the result.
        let code = unsafe {
            AXUIElementIsAttributeSettable(
                self.raw(),
                name.as_concrete_TypeRef(),
                &raw mut settable,
            )
        };
        code == kAXErrorSuccess && settable != 0
    }

    pub fn turn_on(&self, name: &str) -> AXError {
        let name = CFString::new(name);
        // SAFETY: a live element, string and boolean for the whole call.
        unsafe {
            AXUIElementSetAttributeValue(
                self.raw(),
                name.as_concrete_TypeRef(),
                CFBoolean::true_value().as_CFTypeRef(),
            )
        }
    }

    /// Does `action` once. Gives its code and how long that took. Only for
    /// elements of a window that this probe opened.
    pub fn perform(&self, action: &str, timeout: Duration) -> (AXError, Duration) {
        let action = CFString::new(action);
        self.wait_at_most(timeout);
        let started = Instant::now();
        // SAFETY: a live element and string for the whole call.
        let code = unsafe { AXUIElementPerformAction(self.raw(), action.as_concrete_TypeRef()) };
        let took = started.elapsed();
        self.wait_at_most(TIMEOUT);
        (code, took)
    }
}

fn string(value: &CFType) -> Option<String> {
    value.downcast::<CFString>().map(|text| text.to_string())
}

/// The members of an array of CF objects, each retained.
fn items(array: &CFArray) -> Vec<CFType> {
    array
        .get_all_values()
        .into_iter()
        .filter(|item| !item.is_null())
        // SAFETY: arrays macOS returns hold live CF objects; the get rule
        // retains each one past the array's own life.
        .map(|item| unsafe { CFType::wrap_under_get_rule(item) })
        .collect()
}

fn elements(value: &CFType) -> Vec<Element> {
    value
        .downcast::<CFArray>()
        .map(|array| {
            items(&array)
                .into_iter()
                .filter_map(Element::adopt)
                .collect()
        })
        .unwrap_or_default()
}

/// Unpacks a `CGPoint` or `CGSize`, both of which are two doubles.
fn pair(value: &CFType, kind: AXValueType) -> Option<[f64; 2]> {
    // SAFETY: takes no arguments and returns a constant.
    if value.type_of() != unsafe { AXValueGetTypeID() } {
        return None;
    }
    let mut out = [0.0_f64; 2];
    // SAFETY: the type was checked; macOS writes only when the value holds
    // `kind`, and callers name only kinds that are two doubles.
    let ok = unsafe {
        AXValueGetValue(
            value.as_CFTypeRef() as AXValueRef,
            kind,
            out.as_mut_ptr().cast(),
        )
    };
    ok.then_some(out)
}

/// A whole read, from some element down.
pub struct Read {
    pub controls: Vec<Seen>,
    pub elements: Vec<Element>,
    /// The roles from the top to each control, for the question about menus.
    pub paths: Vec<Vec<String>>,
    pub took: Duration,
    /// Controls that did not answer.
    pub failed: usize,
    /// Whether it ended at the deadline or the most controls it may read.
    pub stopped: bool,
    /// Whether a web page with something in it was there.
    pub page: bool,
}

/// Reads `start` and everything in it the way the app will, leaving out the
/// children of an app that `skip` names by role.
pub fn read(start: &Element, skip: &[&str], deadline: Instant) -> Read {
    let started = Instant::now();
    let names: Vec<_> = ATTRIBUTES.iter().map(|name| CFString::new(name)).collect();
    let names = CFArray::from_CFTypes(&names);
    let mut read = Read {
        controls: Vec::new(),
        elements: Vec::new(),
        paths: Vec::new(),
        took: Duration::ZERO,
        failed: 0,
        stopped: false,
        page: false,
    };
    let mut waiting = vec![(start.clone(), Vec::new(), Vec::new())];
    while let Some((element, place, mut path)) = waiting.pop() {
        if read.controls.len() >= MOST_NODES || Instant::now() >= deadline {
            read.stopped = true;
            break;
        }
        let mut values: CFArrayRef = std::ptr::null();
        // SAFETY: a live element and array of strings, and a valid place for the result.
        let code = unsafe {
            AXUIElementCopyMultipleAttributeValues(
                element.raw(),
                names.as_concrete_TypeRef(),
                0,
                &raw mut values,
            )
        };
        if code != kAXErrorSuccess || values.is_null() {
            read.failed += 1;
            continue;
        }
        // SAFETY: a successful copy returns a non-null array we now own.
        let values = items(&unsafe { CFArray::wrap_under_create_rule(values) });
        let [role, subrole, children, rows, ..] = values.as_slice() else {
            read.failed += 1;
            continue;
        };
        let role = string(role).unwrap_or_default();
        if skip.contains(&role.as_str()) {
            continue;
        }
        let rows = elements(rows);
        let children = if rows.is_empty() {
            elements(children)
        } else {
            rows
        };
        read.page |= role == "AXWebArea" && !children.is_empty();
        path.push(role.clone());
        for (index, child) in (0_u32..).zip(children) {
            let mut below = place.clone();
            below.push(index);
            waiting.push((child, below, path.clone()));
        }
        let role = match string(subrole) {
            Some(subrole) => format!("{role}/{subrole}"),
            None => role,
        };
        // SAFETY: a live object.
        let hash = unsafe { CFHash(element.0.as_CFTypeRef()) };
        read.controls.push(Seen { place, role, hash });
        read.paths.push(path);
        read.elements.push(element);
    }
    read.took = started.elapsed();
    read
}

/// A window on the screen, of any program and on any layer.
pub struct Window {
    pub number: i64,
    pub pid: i32,
    pub layer: i32,
    /// For comparing only.
    pub owner: String,
    pub listed: Listed,
}

/// Every window on the screen, front to back.
pub fn windows() -> Vec<Window> {
    copy_window_info(kCGWindowListOptionOnScreenOnly, kCGNullWindowID)
        .map(|list| {
            items(&list)
                .iter()
                .filter_map(|item| window(&item.downcast::<CFDictionary>()?))
                .collect()
        })
        .unwrap_or_default()
}

fn window(info: &CFDictionary) -> Option<Window> {
    // SAFETY: constant strings the framework owns for the whole process.
    let (layer, pid, number, owner, title, bounds) = unsafe {
        (
            kCGWindowLayer,
            kCGWindowOwnerPID,
            kCGWindowNumber,
            kCGWindowOwnerName,
            kCGWindowName,
            kCGWindowBounds,
        )
    };
    let number_of = |key| field(info, key)?.downcast::<CFNumber>();
    let text_of = |key| string(&field(info, key)?);
    let rect = CGRect::from_dict_representation(&field(info, bounds)?.downcast()?)?;
    Some(Window {
        number: number_of(number)?.to_i64()?,
        pid: number_of(pid)?.to_i32()?,
        layer: number_of(layer)?.to_i32()?,
        owner: text_of(owner).unwrap_or_default(),
        listed: Listed {
            frame: [
                rect.origin.x,
                rect.origin.y,
                rect.size.width,
                rect.size.height,
            ],
            title: text_of(title).unwrap_or_default(),
        },
    })
}

fn field(info: &CFDictionary, key: CFStringRef) -> Option<CFType> {
    let value = *info.find(key.cast::<c_void>())?;
    if value.is_null() {
        return None;
    }
    // SAFETY: window dictionaries hold live CF objects; the get rule retains it.
    Some(unsafe { CFType::wrap_under_get_rule(value) })
}

extern "C" {
    /// With no buffer, about how many processes there are; else how many ids it
    /// wrote. `size` is in bytes.
    fn proc_listallpids(buffer: *mut c_void, size: c_int) -> c_int;
    /// The length of the path it wrote, or 0.
    fn proc_pidpath(pid: c_int, buffer: *mut c_void, size: u32) -> c_int;
}

/// Every process id.
pub fn processes() -> Vec<i32> {
    // SAFETY: a null buffer asks for the number only.
    let about = unsafe { proc_listallpids(std::ptr::null_mut(), 0) };
    let mut pids = vec![0_i32; usize::try_from(about).unwrap_or(0) + 64];
    let size = c_int::try_from(pids.len() * size_of::<i32>()).unwrap_or(0);
    // SAFETY: `pids` is writable for `size` bytes.
    let written = unsafe { proc_listallpids(pids.as_mut_ptr().cast(), size) };
    pids.truncate(usize::try_from(written).unwrap_or(0));
    pids.retain(|pid| *pid > 0);
    pids
}

/// Where the program of a process is. Never printed as it is.
pub fn program(pid: i32) -> Option<String> {
    /// `PROC_PIDPATHINFO_MAXSIZE`; a smaller buffer may be refused.
    const SIZE: u32 = 4096;
    let mut path = vec![0_u8; SIZE as usize];
    // SAFETY: `path` is writable for `SIZE` bytes.
    let length = unsafe { proc_pidpath(pid, path.as_mut_ptr().cast(), SIZE) };
    path.truncate(usize::try_from(length).ok().filter(|length| *length > 0)?);
    String::from_utf8(path).ok()
}
