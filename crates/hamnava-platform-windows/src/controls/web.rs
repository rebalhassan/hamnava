//! Tells which text fields of a web page may be filled directly.
//!
//! Chromium sends the page an input event when the value of an `input` or a
//! `textarea` is set. In an editor made with `contenteditable` it only replaces
//! the text: that reads back as done, but the page never hears of it and may send
//! an empty message. The two look the same to UI Automation except for:
//! - `IsDataValidForForm`, which is reported for real form fields, and for any
//!   element that the page gives an `aria-invalid`;
//! - the contents: a form field hides them, an editor with text shows them.
//!
//! So an empty editor can look exactly like an empty `input`, and an empty field
//! is never proven to be a plain one.
use hamnava_platform::PlatformError;
use windows::Win32::UI::Accessibility::{
    IUIAutomationElement, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
    UIA_IsDataValidForFormPropertyId,
};

use super::read::{failed, Client};
use crate::input_safety::password_flag;

/// The most levels looked at to find the page around a field.
const MAX_LEVELS: usize = 64;

/// A control on the way from a field up to its window.
#[derive(Clone, Copy)]
struct Level {
    document: bool,
    chromium: bool,
}

impl Level {
    fn of(element: &IUIAutomationElement) -> Self {
        // SAFETY: live element; the client's request cached these with it.
        let (kind, framework, class) = unsafe {
            (
                element.CachedControlType(),
                element.CachedFrameworkId().unwrap_or_default(),
                element.CachedClassName().unwrap_or_default(),
            )
        };
        Self {
            document: kind.is_ok_and(|kind| kind == UIA_DocumentControlTypeId),
            chromium: framework == "Chrome" || class.to_string().starts_with("Chrome_"),
        }
    }
}

/// Whether the first of these is in a page that Chromium shows. One that is too
/// deep to tell counts as in a page.
fn in_web_page(up: impl Iterator<Item = Level>) -> bool {
    let (mut document, mut chromium, mut levels) = (false, false, 0);
    for level in up.take(MAX_LEVELS) {
        document |= level.document;
        chromium |= level.chromium;
        if document && chromium {
            return true;
        }
        levels += 1;
    }
    chromium && levels == MAX_LEVELS
}

/// What a field of a page shows of itself.
#[allow(clippy::struct_excessive_bools)] // Four separate facts.
#[derive(Clone, Copy)]
struct Field {
    edit: bool,
    /// It says whether its text is valid.
    form_control: bool,
    /// It shows nothing inside it.
    leaf: bool,
    /// It has a text.
    filled: bool,
}

impl Field {
    /// Whether this can only be an `input` or a `textarea`.
    const fn is_plain(self) -> bool {
        self.edit && self.form_control && self.leaf && self.filled
    }
}

impl Client {
    /// Whether setting the text of this field could pass a web page by, so that
    /// it has to be typed.
    pub(super) fn must_be_typed(
        &self,
        element: &IUIAutomationElement,
    ) -> Result<bool, PlatformError> {
        let field = Level::of(element);
        let around = self.above(element).map(|above| Level::of(&above));
        if !in_web_page(std::iter::once(field).chain(around)) {
            return Ok(false);
        }
        let unread = |error| failed("that control cannot be used", &error);
        // SAFETY: live interfaces; read-only. `true` keeps "not reported" apart
        // from a default, and no child comes back as an error with a success code.
        let (kind, valid, child) = unsafe {
            (
                element.CachedControlType().map_err(unread)?,
                element
                    .GetCurrentPropertyValueEx(UIA_IsDataValidForFormPropertyId, true)
                    .map_err(unread)?,
                self.raw.GetFirstChildElement(element),
            )
        };
        let field = Field {
            edit: kind == UIA_EditControlTypeId,
            form_control: password_flag(&valid).is_ok(),
            leaf: child.is_err_and(|error| error.code().is_ok()),
            filled: self.value(element).is_some_and(|text| !text.is_empty()),
        };
        Ok(!field.is_plain())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn level(document: bool, chromium: bool) -> Level {
        Level { document, chromium }
    }

    #[test]
    fn a_field_below_a_chromium_document_is_in_a_web_page() {
        let plain = level(false, false);
        // The field, a group, the page, the window.
        let page = [
            level(false, true),
            level(false, true),
            level(true, true),
            plain,
        ];
        assert!(in_web_page(page.into_iter()));
        // An older app whose elements do not say Chromium: its window does.
        assert!(in_web_page(
            [plain, level(true, false), level(false, true)].into_iter()
        ));
        // The page itself can be the editor.
        assert!(in_web_page([level(true, true)].into_iter()));
    }

    #[test]
    fn the_address_bar_and_other_apps_are_no_web_page() {
        let plain = level(false, false);
        assert!(!in_web_page([level(false, true), plain].into_iter()));
        assert!(!in_web_page([plain, level(true, false), plain].into_iter()));
        assert!(!in_web_page(std::iter::empty()));
    }

    #[test]
    fn a_chromium_field_that_is_too_deep_counts_as_in_a_page() {
        let deep = std::iter::repeat(level(false, true));
        assert!(in_web_page(deep));
        assert!(!in_web_page(std::iter::repeat(level(false, false))));
    }

    #[test]
    fn only_a_proven_form_field_is_filled_in_a_page() {
        let field = Field {
            edit: true,
            form_control: true,
            leaf: true,
            filled: true,
        };
        assert!(field.is_plain());
        for unproven in [
            Field {
                edit: false,
                ..field
            },
            Field {
                form_control: false,
                ..field
            },
            Field {
                leaf: false,
                ..field
            },
            Field {
                filled: false,
                ..field
            },
        ] {
            assert!(!unproven.is_plain());
        }
    }
}
