//! Live native safety context and rolling attempted-input budgets.
use async_trait::async_trait;
use hamnava_agent::{
    ClickCount, ControlAction, PolicyContext, PolicyContextSource, PolicyDecision, ToolCall,
    TrustLevel,
};
use hamnava_platform::{
    ForegroundWindowInfo, InputSafetySnapshot, InputSensitivity, PlatformBackend, PlatformError,
};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Default)]
struct Rates {
    events: VecDeque<(Instant, u32, u32)>,
}
impl Rates {
    fn projected(&mut self, call: &ToolCall, now: Instant) -> (u32, u32) {
        while self.events.front().is_some_and(|(stamp, _, _)| {
            now.saturating_duration_since(*stamp) >= Duration::from_secs(1)
        }) {
            self.events.pop_front();
        }
        let (clicks, chars) = Self::cost(call);
        self.events
            .iter()
            .fold((clicks, chars), |(clicks, chars), (_, c, t)| {
                (clicks.saturating_add(*c), chars.saturating_add(*t))
            })
    }
    fn cost(call: &ToolCall) -> (u32, u32) {
        match call {
            ToolCall::Click { count, .. } | ToolCall::ClickOn { count, .. } => {
                (if *count == ClickCount::Two { 2 } else { 1 }, 0)
            }
            // A drag emits a button-down/up pair, even at identical endpoints.
            // A control used directly counts as the click it replaces.
            ToolCall::Drag { .. } | ToolCall::UseControl { .. } => (1, 0),
            ToolCall::TypeText { text } => {
                (0, u32::try_from(text.chars().count()).unwrap_or(u32::MAX))
            }
            _ => (0, 0),
        }
    }
    fn reserve(&mut self, call: &ToolCall, now: Instant) -> Result<(), String> {
        let (clicks, chars) = self.projected(call, now);
        if clicks > 5 || chars > 200 {
            return Err(
                "Input rate limit exceeded; shorten the action or wait before retrying.".into(),
            );
        }
        let (clicks, chars) = Self::cost(call);
        if clicks != 0 || chars != 0 {
            self.events.push_back((now, clicks, chars));
        }
        Ok(())
    }
}

pub struct KeyboardTarget {
    pub window_id: String,
    pub focus_id: Vec<i32>,
}

/// A window of another program.
#[derive(Debug, Clone)]
pub struct FrontWindow {
    pub id: String,
    /// Untrusted, never logged.
    pub title: String,
    /// Executable stem; empty when the system refused to say.
    pub app: String,
}

pub const NO_FRONT: &str =
    "No window of another program is in front; the screen may be locked. Nothing was done.";

/// What to do about a permission that the system keeps back. Nothing can have
/// been done without it.
pub fn missing_permission(name: &str) -> String {
    format!("Hamnava does not have the {name} permission; the user can turn it on in System Settings > Privacy & Security > {name}")
}

const OTHER_FRONT: &str = "Another window came to the front. Nothing was done.";

/// What has the front now.
pub enum Front {
    Window(FrontWindow),
    /// Hamnava itself, such as its chat box or a permission card.
    Own,
    /// Nothing that can be named, as on a lock or system permission screen.
    Unknown,
}

pub struct LiveSafety {
    platform: Arc<dyn PlatformBackend>,
    pointer_tracking: bool,
    rates: Mutex<Rates>,
    policy: hamnava_agent::policy::rules::PolicyFile,
}
impl LiveSafety {
    pub(super) fn new(
        platform: Arc<dyn PlatformBackend>,
    ) -> Result<Self, hamnava_agent::AgentError> {
        Ok(Self {
            pointer_tracking: platform.pointer().is_some(),
            platform,
            rates: Mutex::new(Rates::default()),
            policy: hamnava_agent::policy::rules::PolicyFile::load_bundled()?,
        })
    }
    async fn snapshot(&self) -> InputSafetySnapshot {
        let fallback = InputSafetySnapshot {
            sensitivity: InputSensitivity::Unknown,
            ..InputSafetySnapshot::default()
        };
        let Some(windows) = self.platform.windows() else {
            return fallback;
        };
        let result = tokio::time::timeout(Duration::from_secs(1), async {
            if let Ok(snapshot) = windows.input_safety().await {
                if snapshot.sensitivity != InputSensitivity::Unsupported
                    || snapshot.own_window_focused
                {
                    return Some(snapshot);
                }
            }
            let first = windows.foreground().await.ok().flatten()?;
            let windows_found = windows.list().await.ok()?;
            let confirmed_foreground = windows.foreground().await.ok().flatten()?;
            if first != confirmed_foreground {
                return None;
            }
            let window = windows_found
                .into_iter()
                .find(|window| window.id == first)?;
            Some(InputSafetySnapshot {
                window_id: Some(first),
                foreground: Some(ForegroundWindowInfo {
                    title: Some(window.title),
                    app_id: Some(window.app),
                }),
                ..InputSafetySnapshot::default()
            })
        })
        .await;
        result.ok().flatten().unwrap_or(fallback)
    }
    fn context_for(
        &self,
        call: &ToolCall,
        snapshot: &InputSafetySnapshot,
        approval: bool,
    ) -> PolicyContext {
        let mut hint = if snapshot.sensitivity == InputSensitivity::Password {
            Some("enter password".into())
        } else {
            snapshot.foreground.as_ref().and_then(|fg| fg.title.clone())
        };
        if self.platform.requires_input_safety()
            && snapshot.sensitivity != InputSensitivity::Password
            && !allows(call, snapshot.sensitivity)
            && !(approval && snapshot.own_window_focused)
        {
            hint = Some(format!(
                "native-input-safety-unavailable\n{}",
                hint.unwrap_or_default()
            ));
        }
        let (clicks, chars) = self.rates.lock().map_or((u32::MAX, u32::MAX), |mut rates| {
            rates.projected(call, Instant::now())
        });
        PolicyContext {
            foreground: snapshot.foreground.clone(),
            last_observation_text: hint,
            trust_level: TrustLevel::Supervised,
            session_clicks_last_second: clicks,
            session_chars_typed_last_second: chars,
            pointer_tracking_available: self.pointer_tracking,
            mcp_auto_approved: false,
            builtin_auto_approved: false,
            builtin_ask_required: false,
            target_exists: false,
            created_by_this_run: false,
            url_known: false,
        }
    }
    pub(super) async fn capture_keyboard_target(
        &self,
        window_id: String,
    ) -> Result<KeyboardTarget, String> {
        let focus_id = if self.platform.requires_input_safety() {
            let snapshot = self.snapshot().await;
            if snapshot.window_id.as_deref() != Some(window_id.as_str())
                || snapshot.sensitivity != InputSensitivity::NonPassword
                || snapshot.focus_id.is_empty()
            {
                return Err(
                    "Cannot verify the original focused input. No native input was sent.".into(),
                );
            }
            snapshot.focus_id
        } else {
            Vec::new()
        };
        Ok(KeyboardTarget {
            window_id,
            focus_id,
        })
    }

    /// Why nothing that can be named has the front.
    pub(super) async fn no_front(&self) -> String {
        if let Some(windows) = self.platform.windows() {
            let asked = tokio::time::timeout(Duration::from_secs(1), windows.foreground()).await;
            if let Ok(Err(PlatformError::PermissionDenied(name))) = asked {
                return format!("{}. Nothing was done.", missing_permission(&name));
            }
        }
        NO_FRONT.into()
    }

    /// What has the front now.
    pub(super) async fn front(&self) -> Front {
        self.front_of(self.snapshot().await)
    }

    fn front_of(&self, snapshot: InputSafetySnapshot) -> Front {
        if snapshot.own_window_focused {
            return Front::Own;
        }
        match (snapshot.window_id, snapshot.foreground) {
            (Some(id), Some(front)) => Front::Window(FrontWindow {
                id,
                title: front.title.unwrap_or_default(),
                app: front.app_id.unwrap_or_default(),
            }),
            // Without native inspection there is no telling the two apart.
            _ if !self.platform.requires_input_safety() => Front::Own,
            _ => Front::Unknown,
        }
    }

    /// Refuses programs that Hamnava neither reads nor uses: those the system
    /// will not name, itself, and lock, sign-in and permission screens. The
    /// policy's own rule for these covers only calls that change something.
    pub(super) fn may_use(&self, title: &str, app: &str) -> Result<(), String> {
        if app.trim().is_empty() {
            return Err(
                "The system does not say which program is in front, so Hamnava leaves it alone."
                    .into(),
            );
        }
        if crate::agent_run::own_app_name().is_some_and(|own| own.eq_ignore_ascii_case(app)) {
            return Err("Hamnava does not use its own windows.".into());
        }
        let stand_in = ToolCall::UseControl {
            target: String::new(),
            action: ControlAction::Press,
            text: None,
        };
        let context = PolicyContext {
            foreground: Some(ForegroundWindowInfo {
                title: Some(title.to_owned()),
                app_id: Some(app.to_owned()),
            }),
            ..crate::agent_run::policy_context()
        };
        match hamnava_agent::evaluate(&stand_in, &context, &self.policy) {
            PolicyDecision::Blocked { reason, .. } => Err(reason),
            _ => Ok(()),
        }
    }

    /// The last check before a control of `window_id`, or the window itself,
    /// is used directly; without a window, before a command that needs none.
    /// Nothing goes to the focused field, so that field needs no check.
    /// Reserves the call's place in the rate limit.
    pub(super) async fn guard_control(
        &self,
        call: &ToolCall,
        window_id: Option<&str>,
    ) -> Result<(), String> {
        let snapshot = self.snapshot().await;
        match (self.front_of(snapshot.clone()), window_id) {
            (Front::Window(front), Some(id)) if front.id != id => return Err(OTHER_FRONT.into()),
            (Front::Window(front), _) => self.may_use(&front.title, &front.app)?,
            (Front::Own | Front::Unknown, Some(_)) => return Err(OTHER_FRONT.into()),
            (Front::Own, None) => {}
            (Front::Unknown, None) => return Err(self.no_front().await),
        }
        let context = self.context_for(call, &snapshot, false);
        if let PolicyDecision::Blocked { reason, .. } =
            hamnava_agent::evaluate(call, &context, &self.policy)
        {
            return Err(format!("Blocked before execution: {reason}"));
        }
        self.rates
            .lock()
            .map_err(|_| "Input budget unavailable")?
            .reserve(call, Instant::now())
    }

    pub(super) async fn approval_context(&self, call: &ToolCall) -> PolicyContext {
        let snapshot = if matches!(call, ToolCall::Mcp { .. }) {
            InputSafetySnapshot::default()
        } else {
            self.snapshot().await
        };
        self.context_for(call, &snapshot, true)
    }
    pub(super) async fn guard(
        &self,
        call: &ToolCall,
        target: Option<&KeyboardTarget>,
    ) -> Result<(), String> {
        if matches!(call, ToolCall::Mcp { .. }) || !call.is_state_changing() {
            return Ok(());
        }
        let snapshot = self.snapshot().await;
        let context = self.context_for(call, &snapshot, false);
        if let PolicyDecision::Blocked { reason, .. } =
            hamnava_agent::evaluate(call, &context, &self.policy)
        {
            return Err(format!("Blocked before execution: {reason}"));
        }
        if matches!(
            call,
            ToolCall::TypeText { .. }
                | ToolCall::PressKeys { .. }
                | ToolCall::Click { .. }
                | ToolCall::Drag { .. }
                | ToolCall::Scroll { .. }
        ) {
            if target.is_some_and(|target| {
                snapshot.window_id.as_deref() != Some(target.window_id.as_str())
            }) {
                return Err("The original input target changed. No input was sent.".into());
            }
            if self.platform.requires_input_safety() {
                if !allows(call, snapshot.sensitivity) || snapshot.focus_id.is_empty() {
                    return Err(
                        "Cannot verify focused input safety. No native input was sent.".into(),
                    );
                }
                if matches!(call, ToolCall::TypeText { .. } | ToolCall::PressKeys { .. })
                    && target.map_or(true, |target| target.focus_id != snapshot.focus_id)
                {
                    return Err("Focused input changed since approval was requested. No keyboard input was sent.".into());
                }
                let final_snapshot = self.snapshot().await;
                if final_snapshot != snapshot {
                    return Err(
                        "Focused input changed during verification. No native input was sent."
                            .into(),
                    );
                }
            }
        }
        // Reserve before emission, even if the OS later reports partial failure.
        self.rates
            .lock()
            .map_err(|_| "Input budget unavailable")?
            .reserve(call, Instant::now())
    }
}
/// Whether `call` may run with this focus. A focused container says nothing
/// about where keys would go, but a click there is how a field gets focus.
const fn allows(call: &ToolCall, sensitivity: InputSensitivity) -> bool {
    match sensitivity {
        InputSensitivity::NonPassword => true,
        InputSensitivity::NoField => {
            !matches!(call, ToolCall::TypeText { .. } | ToolCall::PressKeys { .. })
        }
        InputSensitivity::Unsupported | InputSensitivity::Unknown | InputSensitivity::Password => {
            false
        }
    }
}

#[async_trait]
impl PolicyContextSource for LiveSafety {
    async fn context(&self, call: &ToolCall) -> PolicyContext {
        // External programs have their own explicit MCP permissions. Native metadata
        // does not authenticate or sandbox them; never grant them a native exception.
        let snapshot = if matches!(call, ToolCall::Mcp { .. }) {
            InputSafetySnapshot::default()
        } else {
            self.snapshot().await
        };
        self.context_for(call, &snapshot, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hamnava_agent::{ClickButton, ClickCount};
    fn click(count: ClickCount) -> ToolCall {
        ToolCall::Click {
            u: 0.5,
            v: 0.5,
            monitor: "0".into(),
            button: ClickButton::Left,
            count,
        }
    }
    #[test]
    fn proposed_sixth_click_is_refused_and_double_click_counts_twice() {
        let now = Instant::now();
        let mut rates = Rates::default();
        for _ in 0..2 {
            rates.reserve(&click(ClickCount::Two), now).unwrap();
        }
        rates.reserve(&click(ClickCount::One), now).unwrap();
        assert!(rates.reserve(&click(ClickCount::One), now).is_err());
        assert_eq!(rates.projected(&ToolCall::Observe, now), (5, 0));
    }
    #[test]
    fn using_a_control_counts_as_one_click() {
        let now = Instant::now();
        let mut rates = Rates::default();
        let fill = ToolCall::UseControl {
            target: "#1".into(),
            action: ControlAction::Fill,
            text: Some("x".repeat(5_000)),
        };
        for _ in 0..5 {
            rates.reserve(&fill, now).unwrap();
        }
        assert_eq!(rates.projected(&ToolCall::Observe, now), (5, 0));
        assert!(rates.reserve(&fill, now).is_err());
    }
    #[test]
    fn unicode_budget_includes_the_entire_candidate_and_expires_at_one_second() {
        let now = Instant::now();
        let mut rates = Rates::default();
        rates
            .reserve(
                &ToolCall::TypeText {
                    text: "🦊".repeat(200),
                },
                now,
            )
            .unwrap();
        assert!(rates
            .reserve(&ToolCall::TypeText { text: "x".into() }, now)
            .is_err());
        assert_eq!(rates.projected(&ToolCall::Observe, now), (0, 200));
        assert_eq!(
            rates.projected(&ToolCall::Observe, now + Duration::from_secs(1)),
            (0, 0)
        );
    }
    #[test]
    fn oversized_candidate_never_spends_or_partially_reserves_budget() {
        let now = Instant::now();
        let mut rates = Rates::default();
        assert!(rates
            .reserve(
                &ToolCall::TypeText {
                    text: "a".repeat(201)
                },
                now
            )
            .is_err());
        assert_eq!(rates.projected(&ToolCall::Observe, now), (0, 0));
    }
    proptest::proptest! {
        #[test]
        fn projected_character_limit_cannot_be_bypassed(first in 0usize..=200, second in 0usize..=500) {
            let now = Instant::now();
            let mut rates = Rates::default();
            rates.reserve(&ToolCall::TypeText { text: "é".repeat(first) }, now).unwrap();
            let allowed = rates.reserve(&ToolCall::TypeText { text: "🦊".repeat(second) }, now).is_ok();
            proptest::prop_assert_eq!(allowed, first + second <= 200);
        }
    }

    #[test]
    fn a_focused_container_allows_clicks_but_never_keys() {
        let click = ToolCall::Click {
            u: 0.5,
            v: 0.5,
            monitor: "0".into(),
            button: hamnava_agent::ClickButton::Left,
            count: hamnava_agent::ClickCount::One,
        };
        let text = ToolCall::TypeText { text: "x".into() };
        let keys = ToolCall::PressKeys {
            chord: "Enter".into(),
        };
        assert!(allows(&click, InputSensitivity::NoField));
        assert!(!allows(&text, InputSensitivity::NoField));
        assert!(!allows(&keys, InputSensitivity::NoField));
        for refused in [InputSensitivity::Unknown, InputSensitivity::Password] {
            assert!(!allows(&click, refused));
        }
        assert!(allows(&text, InputSensitivity::NonPassword));
    }
}
