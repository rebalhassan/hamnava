//! Safe wrappers over the Accessibility API. The only file with its `unsafe` calls.
//!
//! Every call here blocks on another process, so callers run it in
//! `spawn_blocking` or on the controls thread, and never carry an [`Element`]
//! out of there. Nothing here asks for a field's contents (`AXValue`) unless the
//! caller names it.
use std::time::{Duration, Instant};

use accessibility_sys::{
    kAXChildrenAttribute, kAXDescriptionAttribute, kAXErrorAPIDisabled,
    kAXErrorAttributeUnsupported, kAXErrorNoValue, kAXErrorSuccess, kAXFocusedApplicationAttribute,
    kAXPositionAttribute, kAXRaiseAction, kAXRoleAttribute, kAXSizeAttribute, kAXTitleAttribute,
    kAXValueTypeAXError, kAXValueTypeCFRange, kAXValueTypeCGPoint, kAXValueTypeCGSize, AXError,
    AXUIElementCopyActionNames, AXUIElementCopyAttributeValue, AXUIElementCopyElementAtPosition,
    AXUIElementCopyMultipleAttributeValues, AXUIElementCreateApplication,
    AXUIElementCreateSystemWide, AXUIElementGetPid, AXUIElementGetTypeID,
    AXUIElementIsAttributeSettable, AXUIElementPerformAction, AXUIElementRef,
    AXUIElementSetAttributeValue, AXUIElementSetMessagingTimeout, AXValueCreate, AXValueGetTypeID,
    AXValueGetValue, AXValueRef, AXValueType,
};
use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFHash, CFNullGetTypeID, CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;
use hamnava_platform::PlatformError;
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSRunningApplication;

use crate::frame::Frame;
use crate::permissions::{denied, granted, Permission};
use crate::undone::Undone;
use crate::windows_list::on_screen;

/// How long one call may wait for the other app.
pub const MESSAGING_TIMEOUT: Duration = Duration::from_millis(250);

/// One attribute of a bulk read.
#[derive(Debug)]
pub enum Attribute {
    /// The app gave a value.
    Present(CFType),
    /// The app says there is none.
    Absent,
    /// The app could not say.
    Failed,
}

impl Attribute {
    /// The value, if there is one.
    pub const fn value(&self) -> Option<&CFType> {
        match self {
            Self::Present(value) => Some(value),
            Self::Absent | Self::Failed => None,
        }
    }

    /// The value, if it is a text.
    pub fn text(&self) -> Option<String> {
        self.value().and_then(text)
    }

    /// The value, if it is a number or a yes or no, which count as 1 and 0.
    pub fn number(&self) -> Option<f64> {
        let value = self.value()?;
        value
            .downcast::<CFBoolean>()
            .map(|on| f64::from(u8::from(bool::from(on))))
            .or_else(|| value.downcast::<CFNumber>()?.to_f64())
    }

    /// The value, if it is a yes or no.
    pub fn flag(&self) -> Option<bool> {
        self.number().map(|number| number != 0.0)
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

fn timed_out() -> PlatformError {
    PlatformError::Unavailable("accessibility query timed out".into())
}

fn check(error: AXError) -> Result<(), PlatformError> {
    if error == kAXErrorSuccess {
        Ok(())
    } else {
        Err(failed(error))
    }
}

/// Whether an app answers with this code that it has no such value.
const fn absent(error: AXError) -> bool {
    error == kAXErrorNoValue || error == kAXErrorAttributeUnsupported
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
///
/// A browser whose controls nobody has read yet is missing here: macOS then says
/// that no app has the focus (seen with Chrome on GitHub's Mac). The app that it
/// calls active is taken instead. That says only whose window is in front; what has
/// the keyboard is for the caller to find out.
pub fn frontmost(deadline: Instant) -> Result<Option<(i32, Element)>, PlatformError> {
    let named = Element::system_wide(deadline)?.element(kAXFocusedApplicationAttribute)?;
    let (pid, app) = if let Some(app) = named {
        (app.pid()?, app)
    } else {
        let pid = active_owner()?
            .ok_or_else(|| PlatformError::Unavailable("no app has keyboard focus".into()))?;
        (pid, Element::application(pid, deadline)?)
    };
    Ok((!is_own(pid)).then_some((pid, app)))
}

/// The active app, if it has a window on the screen. Never Hamnava.
fn active_owner() -> Result<Option<i32>, PlatformError> {
    let windows = on_screen()?;
    // Worker threads have no pool of their own to empty.
    Ok(autoreleasepool(|_| {
        windows.iter().map(|window| window.pid).find(|pid| {
            NSRunningApplication::runningApplicationWithProcessIdentifier(*pid)
                .is_some_and(|app| app.isActive())
        })
    }))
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
        check(unsafe {
            AXUIElementSetMessagingTimeout(element.as_ref(), MESSAGING_TIMEOUT.as_secs_f32())
        })?;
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
            Err(timed_out())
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
        if absent(error) {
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

    /// Several attributes in one call to the app: one answer per name, in order.
    pub fn many(&self, names: &[&str]) -> Result<Vec<Attribute>, PlatformError> {
        self.in_time()?;
        let wanted: Vec<_> = names.iter().map(|name| CFString::new(name)).collect();
        let wanted = CFArray::from_CFTypes(&wanted);
        let mut values: CFArrayRef = std::ptr::null();
        // SAFETY: a live element and array of strings, and a valid place for the result.
        check(unsafe {
            AXUIElementCopyMultipleAttributeValues(
                self.as_ref(),
                wanted.as_concrete_TypeRef(),
                0,
                &raw mut values,
            )
        })?;
        if values.is_null() {
            return Err(unexpected());
        }
        // SAFETY: a successful copy returns a non-null array we now own.
        let values = items(&unsafe { CFArray::wrap_under_create_rule(values) });
        if values.len() != names.len() {
            return Err(unexpected());
        }
        Ok(values.into_iter().map(attribute).collect())
    }

    /// Everything a tree walk needs, in one call to the app.
    pub fn node(&self) -> Result<Node, PlatformError> {
        let values = self.many(&[
            kAXRoleAttribute,
            kAXTitleAttribute,
            kAXDescriptionAttribute,
            kAXPositionAttribute,
            kAXSizeAttribute,
            kAXChildrenAttribute,
        ])?;
        let [role, title, description, position, size, children] = values.as_slice() else {
            return Err(unexpected());
        };
        Ok(Node {
            role: role.text(),
            title: title.text(),
            description: description.text(),
            frame: frame(position.value(), size.value()),
            children: self.listed_in(children),
        })
    }

    /// The elements that an attribute of this one lists.
    pub fn listed_in(&self, attribute: &Attribute) -> Vec<Self> {
        attribute
            .value()
            .map(|value| elements(value, self.deadline))
            .unwrap_or_default()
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
        self.set_bool(name, true).map_err(Undone::error)
    }

    /// Asks the app to turn a boolean attribute on or off.
    pub fn set_bool(&self, name: &str, on: bool) -> Result<(), Undone> {
        self.set(name, &CFBoolean::from(on).as_CFType())
    }

    /// Sends one value.
    fn set(&self, name: &str, value: &CFType) -> Result<(), Undone> {
        if self.expired() {
            return Err(Undone::NeverSent);
        }
        let name = CFString::new(name);
        // SAFETY: a live element, string and value for the whole call.
        code(unsafe {
            AXUIElementSetAttributeValue(
                self.as_ref(),
                name.as_concrete_TypeRef(),
                value.as_CFTypeRef(),
            )
        })
    }

    /// Does one action, once.
    pub fn perform(&self, action: &str) -> Result<(), Undone> {
        if self.expired() {
            return Err(Undone::NeverSent);
        }
        let action = CFString::new(action);
        // SAFETY: a live element and string for the whole call.
        code(unsafe { AXUIElementPerformAction(self.as_ref(), action.as_concrete_TypeRef()) })
    }

    /// Asks the app to bring this window in front of its others.
    pub fn raise(&self) -> Result<(), PlatformError> {
        self.in_time()?;
        self.perform(kAXRaiseAction).map_err(Undone::error)
    }
}

// The control map and the system commands are the callers.
impl Element {
    /// The same element, ready for new calls: they fail after `deadline`, and
    /// each may wait `timeout` for the app. The timeout also holds for the
    /// element this was made from, because both are one object to macOS.
    pub fn until(&self, deadline: Instant, timeout: Duration) -> Result<Self, PlatformError> {
        let element = Self {
            raw: self.raw.clone(),
            deadline,
        };
        // SAFETY: a live element, whose type was checked when it was adopted.
        check(unsafe { AXUIElementSetMessagingTimeout(element.as_ref(), timeout.as_secs_f32()) })?;
        Ok(element)
    }

    /// Until when its calls are made.
    pub const fn deadline(&self) -> Instant {
        self.deadline
    }

    /// The element that an attribute of this one names.
    pub fn named_in(&self, attribute: &Attribute) -> Option<Self> {
        Self::adopt(attribute.value()?.clone(), self.deadline).ok()
    }

    /// Whether the app lets others change this attribute.
    pub fn settable(&self, name: &str) -> Result<bool, PlatformError> {
        self.in_time()?;
        let name = CFString::new(name);
        let mut settable = 0;
        // SAFETY: a live element and string, and a valid place for the result.
        let error = unsafe {
            AXUIElementIsAttributeSettable(
                self.as_ref(),
                name.as_concrete_TypeRef(),
                &raw mut settable,
            )
        };
        if absent(error) {
            return Ok(false);
        }
        check(error)?;
        Ok(settable != 0)
    }

    /// Asks the app to replace a text attribute.
    pub fn set_text(&self, name: &str, text: &str) -> Result<(), Undone> {
        self.set(name, &CFString::new(text).as_CFType())
    }

    /// Asks the app to select a part of the text, in UTF-16 units.
    pub fn select(&self, start: usize, length: usize) -> Result<(), Undone> {
        let range = range_value(start, length).ok_or(Undone::NeverSent)?;
        self.set("AXSelectedTextRange", &range)
    }

    /// The start and length of the selected text, in UTF-16 units.
    pub fn selected(&self) -> Option<[usize; 2]> {
        range_in(&self.attribute("AXSelectedTextRange").ok()??)
    }

    /// Asks the app to move and resize this window. The size goes first and
    /// last: macOS limits it to the screen the window is on at that moment. A
    /// window whose size is fixed is moved all the same, and the answer says so.
    pub fn set_frame(&self, frame: Frame) -> Result<Placed, PlatformError> {
        self.in_time()?;
        let position = pack([frame.x, frame.y], kAXValueTypeCGPoint)?;
        let size = pack([frame.w, frame.h], kAXValueTypeCGSize)?;
        Ok(Placed {
            resized_first: self.set(kAXSizeAttribute, &size),
            moved: self.set(kAXPositionAttribute, &position),
            resized: self.set(kAXSizeAttribute, &size),
        })
    }

    /// The names of the actions this element offers.
    pub fn actions(&self) -> Result<Vec<String>, PlatformError> {
        self.in_time()?;
        let mut names: CFArrayRef = std::ptr::null();
        // SAFETY: a live element and a valid place for the result.
        let error = unsafe { AXUIElementCopyActionNames(self.as_ref(), &raw mut names) };
        if absent(error) {
            return Ok(Vec::new());
        }
        check(error)?;
        if names.is_null() {
            return Ok(Vec::new());
        }
        // SAFETY: a successful copy returns a non-null array we now own.
        let names = items(&unsafe { CFArray::wrap_under_create_rule(names) });
        Ok(names.iter().filter_map(text).collect())
    }
}

impl Undone {
    pub fn error(self) -> PlatformError {
        match self {
            Self::NeverSent => timed_out(),
            Self::Answered(code) => failed(code),
        }
    }
}

/// What became of a new frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    pub resized_first: Result<(), Undone>,
    pub moved: Result<(), Undone>,
    pub resized: Result<(), Undone>,
}

const fn code(error: AXError) -> Result<(), Undone> {
    if error == kAXErrorSuccess {
        Ok(())
    } else {
        Err(Undone::Answered(error))
    }
}

/// Sorts one value of a bulk read. In place of a value it could not give, macOS
/// puts an `AXValue` that holds the error code.
fn attribute(value: CFType) -> Attribute {
    // SAFETY: takes no arguments and returns a constant.
    if value.type_of() == unsafe { CFNullGetTypeID() } {
        return Attribute::Absent;
    }
    match error_in(&value) {
        Some(error) if absent(error) => Attribute::Absent,
        Some(_) => Attribute::Failed,
        None => Attribute::Present(value),
    }
}

/// The error code in an `AXValue`, if it holds one.
fn error_in(value: &CFType) -> Option<AXError> {
    // SAFETY: takes no arguments and returns a constant.
    if value.type_of() != unsafe { AXValueGetTypeID() } {
        return None;
    }
    let mut error = kAXErrorSuccess;
    // SAFETY: the type was checked; macOS writes only when the value holds an
    // error code, which has the size and layout of `error`.
    let ok = unsafe {
        AXValueGetValue(
            value.as_CFTypeRef() as AXValueRef,
            kAXValueTypeAXError,
            (&raw mut error).cast(),
        )
    };
    ok.then_some(error)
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

/// The frame that a position and a size make.
pub fn frame(position: Option<&CFType>, size: Option<&CFType>) -> Option<Frame> {
    let [x, y] = pair(position?, kAXValueTypeCGPoint)?;
    let [w, h] = pair(size?, kAXValueTypeCGSize)?;
    Some(Frame { x, y, w, h })
}

/// The reverse of [`pair`].
fn pack(pair: [f64; 2], kind: AXValueType) -> Result<CFType, PlatformError> {
    debug_assert!(kind == kAXValueTypeCGPoint || kind == kAXValueTypeCGSize);
    // SAFETY: both kinds have exactly the size and layout of `pair`, which macOS
    // copies during the call.
    let value = unsafe { AXValueCreate(kind, pair.as_ptr().cast()) };
    if value.is_null() {
        return Err(unexpected());
    }
    // SAFETY: a created, non-null object that we now own.
    Ok(unsafe { CFType::wrap_under_create_rule(value as CFTypeRef) })
}

/// Packs a `CFRange`, which is two signed sizes.
fn range_value(start: usize, length: usize) -> Option<CFType> {
    let range = [isize::try_from(start).ok()?, isize::try_from(length).ok()?];
    // SAFETY: a `CFRange` has exactly the size and layout of `range`, which macOS
    // copies during the call.
    let value = unsafe { AXValueCreate(kAXValueTypeCFRange, range.as_ptr().cast()) };
    if value.is_null() {
        return None;
    }
    // SAFETY: a created, non-null object that we now own.
    Some(unsafe { CFType::wrap_under_create_rule(value as CFTypeRef) })
}

/// The reverse of [`range_value`].
fn range_in(value: &CFType) -> Option<[usize; 2]> {
    // SAFETY: takes no arguments and returns a constant.
    if value.type_of() != unsafe { AXValueGetTypeID() } {
        return None;
    }
    let mut range = [0_isize; 2];
    // SAFETY: the type was checked; macOS writes only when the value holds a
    // `CFRange`, which has exactly the size and layout of `range`.
    let ok = unsafe {
        AXValueGetValue(
            value.as_CFTypeRef() as AXValueRef,
            kAXValueTypeCFRange,
            range.as_mut_ptr().cast(),
        )
    };
    let [start, length] = range;
    ok.then_some([usize::try_from(start).ok()?, usize::try_from(length).ok()?])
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

#[cfg(test)]
mod tests {
    use accessibility_sys::{
        kAXErrorCannotComplete, kAXErrorFailure, kAXErrorInvalidUIElement, kAXPressAction,
    };
    use core_foundation::base::kCFNull;

    use super::*;

    /// What macOS puts in the place of a value it could not give.
    fn error_value(error: AXError) -> CFType {
        // SAFETY: macOS copies the code during the call, and the created object
        // is ours.
        unsafe {
            let value = AXValueCreate(kAXValueTypeAXError, (&raw const error).cast());
            assert!(!value.is_null());
            CFType::wrap_under_create_rule(value as CFTypeRef)
        }
    }

    #[test]
    fn a_missing_attribute_is_absent_and_a_failed_one_is_not() {
        for missing in [kAXErrorNoValue, kAXErrorAttributeUnsupported] {
            let read = attribute(error_value(missing));
            assert!(matches!(read, Attribute::Absent), "{missing}");
        }
        // SAFETY: a constant object that lives as long as the process.
        let null = unsafe { CFType::wrap_under_get_rule(kCFNull.cast()) };
        assert!(matches!(attribute(null), Attribute::Absent));
        for failure in [
            kAXErrorCannotComplete,
            kAXErrorFailure,
            kAXErrorInvalidUIElement,
        ] {
            let read = attribute(error_value(failure));
            assert!(matches!(read, Attribute::Failed), "{failure}");
        }
    }

    #[test]
    fn a_value_is_present_whatever_its_type() {
        let name = attribute(CFString::new("").as_CFType());
        assert_eq!(name.value().and_then(text).as_deref(), Some(""));
        let off = attribute(CFBoolean::false_value().as_CFType());
        assert!(matches!(off, Attribute::Present(_)));
        let place = attribute(pack([1.5, -2.0], kAXValueTypeCGPoint).unwrap());
        assert!(matches!(place, Attribute::Present(_)));
    }

    #[test]
    fn a_packed_frame_reads_back() {
        let position = pack([-1920.0, 25.5], kAXValueTypeCGPoint).unwrap();
        let size = pack([800.0, 600.0], kAXValueTypeCGSize).unwrap();
        let expected = Frame {
            x: -1920.0,
            y: 25.5,
            w: 800.0,
            h: 600.0,
        };
        assert_eq!(frame(Some(&position), Some(&size)), Some(expected));
        // A size is no position.
        assert_eq!(frame(Some(&size), Some(&size)), None);
    }

    #[test]
    fn the_codes_are_those_of_macos() {
        use crate::undone::{
            ACTION_UNSUPPORTED, ATTRIBUTE_UNSUPPORTED, CANNOT_COMPLETE, INVALID_ELEMENT,
        };
        assert_eq!(INVALID_ELEMENT, kAXErrorInvalidUIElement);
        assert_eq!(CANNOT_COMPLETE, kAXErrorCannotComplete);
        assert_eq!(ATTRIBUTE_UNSUPPORTED, kAXErrorAttributeUnsupported);
        assert_eq!(
            ACTION_UNSUPPORTED,
            accessibility_sys::kAXErrorActionUnsupported
        );
    }

    #[test]
    fn nothing_is_sent_once_the_time_is_up() {
        // Not an element: a call that reached macOS would be a test failure.
        let late = Element {
            raw: CFString::new("").as_CFType(),
            deadline: Instant::now(),
        };
        let never = Err(Undone::NeverSent);
        assert_eq!(late.perform(kAXPressAction), never);
        assert_eq!(late.set_text("AXValue", "x"), never);
        assert_eq!(late.set_bool("AXFocused", true), never);
        // An answer from macOS is never taken for that.
        assert_eq!(
            code(kAXErrorFailure),
            Err(Undone::Answered(kAXErrorFailure))
        );
        assert!(late.many(&[kAXRoleAttribute]).is_err());
        assert!(late.settable("AXValue").is_err());
        assert!(late.actions().is_err());
    }
}
