//! Safe wrappers over the Accessibility API. The only file with its `unsafe` calls.
//!
//! Every call here blocks on another process, so callers run it in
//! `spawn_blocking` and never carry an [`Element`] out of that closure. Field
//! contents (`AXValue`) are never requested.
use std::time::{Duration, Instant};

use accessibility_sys::{
    kAXChildrenAttribute, kAXDescriptionAttribute, kAXErrorAPIDisabled,
    kAXErrorAttributeUnsupported, kAXErrorNoValue, kAXErrorSuccess, kAXFocusedApplicationAttribute,
    kAXPositionAttribute, kAXRaiseAction, kAXRoleAttribute, kAXSizeAttribute, kAXTitleAttribute,
    kAXValueTypeCGPoint, kAXValueTypeCGSize, AXError, AXUIElementCopyAttributeValue,
    AXUIElementCopyElementAtPosition, AXUIElementCopyMultipleAttributeValues,
    AXUIElementCreateApplication, AXUIElementCreateSystemWide, AXUIElementGetPid,
    AXUIElementGetTypeID, AXUIElementPerformAction, AXUIElementRef, AXUIElementSetAttributeValue,
    AXUIElementSetMessagingTimeout, AXValueGetTypeID, AXValueGetValue, AXValueRef, AXValueType,
};
use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFHash, CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::string::CFString;
use hamnava_platform::PlatformError;

use crate::permissions::{denied, granted, Permission};

/// How long one call may wait for the other app, in seconds.
const MESSAGING_TIMEOUT: f32 = 0.25;

/// A rectangle in points, origin at the main display's top-left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Frame {
    /// Whether the point is inside; the right and bottom edges are not.
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }

    /// The middle point.
    pub fn center(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    /// The shared part; it has no positive size when there is none.
    pub fn intersect(&self, other: &Self) -> Self {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        Self {
            x,
            y,
            w: (self.x + self.w).min(other.x + other.w) - x,
            h: (self.y + self.h).min(other.y + other.h) - y,
        }
    }
}

/// What a tree walk reads from one element, in a single round trip.
pub struct Node {
    pub role: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub frame: Option<Frame>,
    pub children: Vec<Element>,
}

/// One accessibility element. Calls fail once `deadline` has passed, which
/// bounds a whole sequence of them and not only each one.
#[derive(Clone)]
pub struct Element {
    raw: CFType,
    deadline: Instant,
}

/// The same element of the same app.
impl PartialEq for Element {
    fn eq(&self, other: &Self) -> bool {
        self.raw == other.raw
    }
}

fn failed(error: AXError) -> PlatformError {
    if error == kAXErrorAPIDisabled {
        return denied(Permission::Accessibility);
    }
    PlatformError::Unavailable(format!("accessibility query failed (error {error})"))
}

fn check(error: AXError) -> Result<(), PlatformError> {
    if error == kAXErrorSuccess {
        Ok(())
    } else {
        Err(failed(error))
    }
}

fn unexpected() -> PlatformError {
    PlatformError::Unavailable("accessibility returned an unexpected value".into())
}

/// `PermissionDenied` unless the user has granted Accessibility.
pub fn require_permission() -> Result<(), PlatformError> {
    if granted(Permission::Accessibility) {
        Ok(())
    } else {
        Err(denied(Permission::Accessibility))
    }
}

/// Whether this is Hamnava's own process.
pub fn is_own(pid: i32) -> bool {
    u32::try_from(pid).is_ok_and(|pid| pid == std::process::id())
}

/// The app with keyboard focus, or `None` when that is Hamnava itself, whose
/// elements must not be queried from a worker thread.
pub fn frontmost(deadline: Instant) -> Result<Option<(i32, Element)>, PlatformError> {
    let app = Element::system_wide(deadline)?
        .element(kAXFocusedApplicationAttribute)?
        .ok_or_else(|| PlatformError::Unavailable("no app has keyboard focus".into()))?;
    let pid = app.pid()?;
    Ok((!is_own(pid)).then_some((pid, app)))
}

impl Element {
    /// Takes over a value macOS returned, if it really is an element.
    fn adopt(raw: CFType, deadline: Instant) -> Result<Self, PlatformError> {
        // SAFETY: takes no arguments and returns a constant.
        if raw.type_of() != unsafe { AXUIElementGetTypeID() } {
            return Err(unexpected());
        }
        let element = Self { raw, deadline };
        // SAFETY: a live element whose type was checked above.
        check(unsafe { AXUIElementSetMessagingTimeout(element.as_ref(), MESSAGING_TIMEOUT) })?;
        Ok(element)
    }

    /// # Safety
    /// `raw` must be null or a retained element the caller gives up.
    unsafe fn from_created(raw: AXUIElementRef, deadline: Instant) -> Result<Self, PlatformError> {
        if raw.is_null() {
            return Err(unexpected());
        }
        // SAFETY: non-null, and owned by us per this function's contract.
        Self::adopt(
            unsafe { CFType::wrap_under_create_rule(raw as CFTypeRef) },
            deadline,
        )
    }

    /// The element that knows what has keyboard focus on the whole system.
    pub fn system_wide(deadline: Instant) -> Result<Self, PlatformError> {
        // SAFETY: takes no arguments; the created reference is handed over.
        unsafe { Self::from_created(AXUIElementCreateSystemWide(), deadline) }
    }

    /// The top element of one app. Never call it with our own pid.
    pub fn application(pid: i32, deadline: Instant) -> Result<Self, PlatformError> {
        // SAFETY: any pid is accepted; the created reference is handed over.
        unsafe { Self::from_created(AXUIElementCreateApplication(pid), deadline) }
    }

    fn as_ref(&self) -> AXUIElementRef {
        self.raw.as_CFTypeRef() as AXUIElementRef
    }

    /// Whether the time for this sequence of calls is used up.
    pub fn expired(&self) -> bool {
        Instant::now() >= self.deadline
    }

    fn in_time(&self) -> Result<(), PlatformError> {
        if self.expired() {
            Err(PlatformError::Unavailable(
                "accessibility query timed out".into(),
            ))
        } else {
            Ok(())
        }
    }

    /// One attribute. `None` only when the app says there is none; every other
    /// failure is an error, so callers can tell "absent" from "unknown".
    fn attribute(&self, name: &str) -> Result<Option<CFType>, PlatformError> {
        self.in_time()?;
        let name = CFString::new(name);
        let mut value: CFTypeRef = std::ptr::null();
        // SAFETY: a live element and string, and a valid place for the result.
        let error = unsafe {
            AXUIElementCopyAttributeValue(self.as_ref(), name.as_concrete_TypeRef(), &raw mut value)
        };
        if error == kAXErrorNoValue || error == kAXErrorAttributeUnsupported {
            return Ok(None);
        }
        check(error)?;
        if value.is_null() {
            return Ok(None);
        }
        // SAFETY: a successful copy returns a non-null object we now own.
        Ok(Some(unsafe { CFType::wrap_under_create_rule(value) }))
    }

    /// A string attribute; a value of another type is an error.
    pub fn text(&self, name: &str) -> Result<Option<String>, PlatformError> {
        self.attribute(name)?
            .map(|value| text(&value).ok_or_else(unexpected))
            .transpose()
    }

    /// An attribute that names another element.
    pub fn element(&self, name: &str) -> Result<Option<Self>, PlatformError> {
        self.attribute(name)?
            .map(|value| Self::adopt(value, self.deadline))
            .transpose()
    }

    /// An attribute that lists elements; empty when the app has none.
    pub fn elements(&self, name: &str) -> Result<Vec<Self>, PlatformError> {
        Ok(self
            .attribute(name)?
            .map(|value| elements(&value, self.deadline))
            .unwrap_or_default())
    }

    /// Position and size, when the element has both.
    pub fn frame(&self) -> Result<Option<Frame>, PlatformError> {
        let position = self.attribute(kAXPositionAttribute)?;
        let size = self.attribute(kAXSizeAttribute)?;
        Ok(frame(position.as_ref(), size.as_ref()))
    }

    /// Everything a tree walk needs, in one call to the app.
    pub fn node(&self) -> Result<Node, PlatformError> {
        self.in_time()?;
        let names = [
            kAXRoleAttribute,
            kAXTitleAttribute,
            kAXDescriptionAttribute,
            kAXPositionAttribute,
            kAXSizeAttribute,
            kAXChildrenAttribute,
        ]
        .map(CFString::new);
        let names = CFArray::from_CFTypes(&names);
        let mut values: CFArrayRef = std::ptr::null();
        // SAFETY: a live element and array of strings, and a valid place for the result.
        check(unsafe {
            AXUIElementCopyMultipleAttributeValues(
                self.as_ref(),
                names.as_concrete_TypeRef(),
                0,
                &raw mut values,
            )
        })?;
        if values.is_null() {
            return Err(unexpected());
        }
        // SAFETY: a successful copy returns a non-null array we now own.
        let values = items(&unsafe { CFArray::wrap_under_create_rule(values) });
        // One value per name, in order; a missing one is an error object, which
        // the type checks below turn into `None`.
        let [role, title, description, position, size, children] = values.as_slice() else {
            return Err(unexpected());
        };
        Ok(Node {
            role: text(role),
            title: text(title),
            description: text(description),
            frame: frame(Some(position), Some(size)),
            children: elements(children, self.deadline),
        })
    }

    /// This app's element at a position in points.
    #[allow(clippy::cast_possible_truncation)] // screen coordinates fit an f32
    pub fn at(&self, x: f64, y: f64) -> Result<Option<Self>, PlatformError> {
        self.in_time()?;
        let mut found: AXUIElementRef = std::ptr::null_mut();
        // SAFETY: a live element and a valid place for the result.
        let error = unsafe {
            AXUIElementCopyElementAtPosition(self.as_ref(), x as f32, y as f32, &raw mut found)
        };
        if error == kAXErrorNoValue {
            return Ok(None);
        }
        check(error)?;
        // SAFETY: a successful copy returns null or an element we now own.
        unsafe { Self::from_created(found, self.deadline) }.map(Some)
    }

    /// The owning process; answered locally, without asking the app.
    pub fn pid(&self) -> Result<i32, PlatformError> {
        let mut pid = 0;
        // SAFETY: a live element and a valid place for the result.
        check(unsafe { AXUIElementGetPid(self.as_ref(), &raw mut pid) })?;
        Ok(pid)
    }

    /// Equal elements have equal hashes, so this is the same on every read.
    pub fn hash(&self) -> usize {
        // SAFETY: a live object.
        unsafe { CFHash(self.raw.as_CFTypeRef()) }
    }

    /// Asks the app to turn a boolean attribute on.
    pub fn set_true(&self, name: &str) -> Result<(), PlatformError> {
        self.in_time()?;
        let name = CFString::new(name);
        // SAFETY: a live element, string and boolean for the whole call.
        check(unsafe {
            AXUIElementSetAttributeValue(
                self.as_ref(),
                name.as_concrete_TypeRef(),
                CFBoolean::true_value().as_CFTypeRef(),
            )
        })
    }

    /// Asks the app to bring this window in front of its others.
    pub fn raise(&self) -> Result<(), PlatformError> {
        self.in_time()?;
        let action = CFString::new(kAXRaiseAction);
        // SAFETY: a live element and string for the whole call.
        check(unsafe { AXUIElementPerformAction(self.as_ref(), action.as_concrete_TypeRef()) })
    }
}

fn text(value: &CFType) -> Option<String> {
    value.downcast::<CFString>().map(|text| text.to_string())
}

/// The members of an array of CF objects, each retained.
pub fn items(array: &CFArray) -> Vec<CFType> {
    array
        .get_all_values()
        .into_iter()
        .filter(|item| !item.is_null())
        // SAFETY: arrays macOS returns hold live CF objects; the get rule
        // retains each one past the array's own life.
        .map(|item| unsafe { CFType::wrap_under_get_rule(item) })
        .collect()
}

fn elements(value: &CFType, deadline: Instant) -> Vec<Element> {
    value
        .downcast::<CFArray>()
        .map(|array| {
            items(&array)
                .into_iter()
                .filter_map(|item| Element::adopt(item, deadline).ok())
                .collect()
        })
        .unwrap_or_default()
}

fn frame(position: Option<&CFType>, size: Option<&CFType>) -> Option<Frame> {
    let [x, y] = pair(position?, kAXValueTypeCGPoint)?;
    let [w, h] = pair(size?, kAXValueTypeCGSize)?;
    Some(Frame { x, y, w, h })
}

/// Unpacks a `CGPoint` or `CGSize`, both of which are two doubles.
fn pair(value: &CFType, kind: AXValueType) -> Option<[f64; 2]> {
    debug_assert!(kind == kAXValueTypeCGPoint || kind == kAXValueTypeCGSize);
    // SAFETY: takes no arguments and returns a constant.
    if value.type_of() != unsafe { AXValueGetTypeID() } {
        return None;
    }
    let mut out = [0.0_f64; 2];
    // SAFETY: the type was checked; macOS writes only when the value holds
    // `kind`, and both kinds have exactly the size and layout of `out`.
    let ok = unsafe {
        AXValueGetValue(
            value.as_CFTypeRef() as AXValueRef,
            kind,
            out.as_mut_ptr().cast(),
        )
    };
    ok.then_some(out)
}

/// A deadline this far from now.
pub fn within(budget: Duration) -> Instant {
    Instant::now() + budget
}
