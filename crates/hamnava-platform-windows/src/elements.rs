//! Accessible-name lookups so `click_on` and Ask cues land on real controls.
//! Reads control names and bounds of the external foreground window only, on
//! demand; nothing is cached or stored, and logs carry counts, never names.
use hamnava_platform::MonitorBounds;

/// Words naming a control's role rather than the control itself.
const ROLE_WORDS: [&str; 16] = [
    "a", "an", "the", "button", "btn", "box", "field", "input", "link", "tab", "icon", "menu",
    "item", "checkbox", "option", "entry",
];

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn center(bounds: MonitorBounds) -> (i64, i64) {
    (
        i64::from(bounds.x) + i64::from(bounds.width) / 2,
        i64::from(bounds.y) + i64::from(bounds.height) / 2,
    )
}

fn contains(outer: MonitorBounds, (x, y): (i64, i64)) -> bool {
    let (left, top) = (i64::from(outer.x), i64::from(outer.y));
    (left..left + i64::from(outer.width)).contains(&x)
        && (top..top + i64::from(outer.height)).contains(&y)
}

/// The single best name match. Every meaningful description word must be a
/// word of the name, and fewer extra words rank higher. Two different
/// controls tied for best are no match, so vision decides instead of a guess.
fn best_match(
    description: &str,
    candidates: impl IntoIterator<Item = (String, MonitorBounds)>,
) -> Option<MonitorBounds> {
    let wanted: Vec<String> = words(description)
        .into_iter()
        .filter(|word| !ROLE_WORDS.contains(&word.as_str()))
        .collect();
    if wanted.is_empty() {
        return None;
    }
    let mut best: Option<(usize, MonitorBounds)> = None;
    let mut tied = false;
    for (name, bounds) in candidates {
        let have = words(&name);
        if bounds.width == 0 || bounds.height == 0 || !wanted.iter().all(|w| have.contains(w)) {
            continue;
        }
        let extra = have.len().saturating_sub(wanted.len());
        match best {
            Some((score, _)) if extra > score => {}
            Some((score, kept)) if extra == score => {
                // A link wrapping its own label is one target, not a tie.
                if contains(kept, center(bounds)) || contains(bounds, center(kept)) {
                    if u64::from(bounds.width) * u64::from(bounds.height)
                        < u64::from(kept.width) * u64::from(kept.height)
                    {
                        best = Some((score, bounds));
                    }
                } else {
                    tied = true;
                }
            }
            _ => {
                best = Some((extra, bounds));
                tied = false;
            }
        }
    }
    best.filter(|_| !tied).map(|(_, bounds)| bounds)
}

#[cfg(windows)]
pub use native::{element_at, find_element};

#[cfg(windows)]
mod native {
    use std::time::Duration;

    use hamnava_platform::{MonitorBounds, PlatformError};
    use windows::core::VARIANT;
    use windows::Win32::{
        Foundation::{HWND, POINT, RECT},
        System::Com::{
            CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
        },
        UI::Accessibility::{
            CUIAutomation8, IUIAutomation2, IUIAutomationCondition, TreeScope_Descendants,
            UIA_BoundingRectanglePropertyId, UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId,
            UIA_ComboBoxControlTypeId, UIA_ControlTypePropertyId, UIA_EditControlTypeId,
            UIA_HyperlinkControlTypeId, UIA_IsOffscreenPropertyId, UIA_ListItemControlTypeId,
            UIA_MenuItemControlTypeId, UIA_NamePropertyId, UIA_RadioButtonControlTypeId,
            UIA_SplitButtonControlTypeId, UIA_TabItemControlTypeId, UIA_TreeItemControlTypeId,
        },
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };

    use crate::input_safety::Apartment;

    /// Bounds how many matches one lookup reads from a huge page.
    const MAX_CANDIDATES: i32 = 3000;

    // One query at a time: a slow provider makes later lookups skip to vision
    // instead of piling up blocked threads.
    static QUERY: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

    async fn query<T: Send + 'static>(
        job: impl FnOnce() -> windows::core::Result<Option<T>> + Send + 'static,
    ) -> Result<Option<T>, PlatformError> {
        let Ok(permit) = QUERY.try_acquire() else {
            tracing::debug!("UI Automation busy with an earlier lookup; skipped");
            return Ok(None);
        };
        let task = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            job()
        });
        match tokio::time::timeout(Duration::from_secs(2), task).await {
            Ok(Ok(result)) => result
                .map_err(|error| PlatformError::Unavailable(format!("UI Automation: {error}"))),
            Ok(Err(_)) => Err(PlatformError::Unavailable(
                "UI Automation worker failed".into(),
            )),
            Err(_) => {
                tracing::warn!("UI Automation lookup timed out after 2 s");
                Ok(None)
            }
        }
    }

    /// Joins this thread to COM and opens UI Automation with native deadlines.
    /// The caller must keep the returned apartment alive longer than every interface.
    fn automation() -> windows::core::Result<(Apartment, IUIAutomation2)> {
        // SAFETY: worker-local COM apartment; failure does not construct the guard.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        let apartment = Apartment;
        // SAFETY: in-process UI Automation class in the initialized MTA, owned interface.
        let automation: IUIAutomation2 =
            unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)? };
        // SAFETY: live owned interface. Deadlines bound every cross-process call.
        unsafe {
            automation.SetConnectionTimeout(500)?;
            automation.SetTransactionTimeout(1500)?;
        }
        Ok((apartment, automation))
    }

    fn bounds(rect: RECT) -> MonitorBounds {
        MonitorBounds {
            x: rect.left,
            y: rect.top,
            width: u32::try_from(rect.right.saturating_sub(rect.left)).unwrap_or(0),
            height: u32::try_from(rect.bottom.saturating_sub(rect.top)).unwrap_or(0),
        }
    }

    fn own(pid: u32) -> bool {
        pid == std::process::id()
    }

    /// Visible named controls a user would click or type into.
    fn interactive(automation: &IUIAutomation2) -> windows::core::Result<IUIAutomationCondition> {
        let kinds = [
            UIA_ButtonControlTypeId,
            UIA_SplitButtonControlTypeId,
            UIA_HyperlinkControlTypeId,
            UIA_MenuItemControlTypeId,
            UIA_TabItemControlTypeId,
            UIA_EditControlTypeId,
            UIA_ComboBoxControlTypeId,
            UIA_CheckBoxControlTypeId,
            UIA_RadioButtonControlTypeId,
            UIA_ListItemControlTypeId,
            UIA_TreeItemControlTypeId,
        ];
        // SAFETY: live interface; conditions are owned values.
        unsafe {
            let any = kinds
                .iter()
                .map(|kind| {
                    automation
                        .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(kind.0))
                        .map(Some)
                })
                .collect::<windows::core::Result<Vec<_>>>()?;
            let any = automation.CreateOrConditionFromNativeArray(&any)?;
            let visible = automation
                .CreatePropertyCondition(UIA_IsOffscreenPropertyId, &VARIANT::from(false))?;
            automation.CreateAndCondition(&any, &visible)
        }
    }

    fn find(description: &str) -> windows::core::Result<Option<MonitorBounds>> {
        let (_apartment, automation) = automation()?;
        // SAFETY: no arguments; the handle is only passed to validating APIs.
        let window = unsafe { GetForegroundWindow() };
        let mut pid = 0;
        // SAFETY: the API validates the handle; pid is writable.
        unsafe { GetWindowThreadProcessId(window, &mut pid) };
        if window.is_null() || own(pid) {
            tracing::info!(
                own = !window.is_null(),
                "UI Automation skipped: no external foreground window"
            );
            return Ok(None);
        }
        let condition = interactive(&automation)?;
        // SAFETY: live interfaces; UIA validates the window handle. One cached
        // FindAll keeps the lookup to a single cross-process round trip.
        let found = unsafe {
            let root = automation.ElementFromHandle(HWND(window as isize))?;
            let cache = automation.CreateCacheRequest()?;
            cache.AddProperty(UIA_NamePropertyId)?;
            cache.AddProperty(UIA_BoundingRectanglePropertyId)?;
            root.FindAllBuildCache(TreeScope_Descendants, &condition, &cache)?
        };
        // SAFETY: live element array.
        let count = unsafe { found.Length()? }.clamp(0, MAX_CANDIDATES);
        let mut candidates = Vec::new();
        for index in 0..count {
            // SAFETY: index is within the array's reported length; cached
            // properties were requested above.
            let (name, rect) = unsafe {
                let element = found.GetElement(index)?;
                (element.CachedName()?, element.CachedBoundingRectangle()?)
            };
            candidates.push((name.to_string(), bounds(rect)));
        }
        let total = candidates.len();
        let found = super::best_match(description, candidates);
        tracing::info!(
            candidates = total,
            matched = found.is_some(),
            "UI Automation read the foreground window"
        );
        Ok(found)
    }

    fn at(x: i32, y: i32) -> windows::core::Result<Option<MonitorBounds>> {
        let (_apartment, automation) = automation()?;
        // SAFETY: live interface; read-only properties of the returned element.
        let (pid, rect) = unsafe {
            let element = automation.ElementFromPoint(POINT { x, y })?;
            (
                element.CurrentProcessId()?,
                element.CurrentBoundingRectangle()?,
            )
        };
        Ok((!u32::try_from(pid).is_ok_and(own)).then(|| bounds(rect)))
    }

    pub async fn find_element(description: &str) -> Result<Option<MonitorBounds>, PlatformError> {
        let description = description.to_owned();
        query(move || find(&description)).await
    }

    pub async fn element_at(x: i32, y: i32) -> Result<Option<MonitorBounds>, PlatformError> {
        query(move || at(x, y)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, width: u32, height: u32) -> MonitorBounds {
        MonitorBounds {
            x,
            y,
            width,
            height,
        }
    }

    fn found(description: &str, names: &[(&str, MonitorBounds)]) -> Option<MonitorBounds> {
        best_match(
            description,
            names
                .iter()
                .map(|(name, bounds)| ((*name).to_owned(), *bounds)),
        )
    }

    #[test]
    fn role_words_are_ignored_and_the_closest_name_wins() {
        let save = rect(10, 10, 40, 20);
        let names = [
            ("Save as…", rect(60, 10, 40, 20)),
            ("Save", save),
            ("Open", rect(0, 0, 9, 9)),
        ];
        assert_eq!(found("Save button", &names), Some(save));
        assert_eq!(found("the search box", &[("Search", save)]), Some(save));
    }

    #[test]
    fn ambiguity_role_only_or_empty_bounds_is_no_match() {
        let names = [
            ("Close", rect(0, 0, 10, 10)),
            ("Close", rect(100, 0, 10, 10)),
        ];
        assert_eq!(found("Close button", &names), None);
        assert_eq!(found("button", &[("Button", rect(0, 0, 10, 10))]), None);
        assert_eq!(found("Save", &[("Save", rect(0, 0, 0, 10))]), None);
        assert_eq!(found("Save", &[("Open", rect(0, 0, 10, 10))]), None);
    }

    #[test]
    fn a_wrapper_and_its_own_label_are_one_target() {
        let inner = rect(12, 12, 30, 10);
        let names = [("Docs", rect(10, 10, 40, 20)), ("Docs", inner)];
        assert_eq!(found("Docs link", &names), Some(inner));
    }
}
