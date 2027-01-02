//! Finding, using and waiting for app controls, through the real driver.
use std::{
    collections::{HashMap, VecDeque},
    sync::atomic::{AtomicUsize, Ordering},
};

use hamnava_platform::{
    ActOutcome, ControlKey, ControlNode, ControlRole, ControlSource, ControlTarget, ControlVerb,
    InputSensitivity, MonitorBounds, SystemCommand, SystemControl, WindowControls, WindowSummary,
};

mod safety;

use super::*;
use crate::control_map::fixtures::{node, window};

/// The platform's own type says so, not these words.
const UNKNOWN: &str = "the app did not answer";
/// The same: a permission that is missing.
const NO_PERMISSION: &str = "Accessibility";

type Read = Result<WindowControls, String>;
type Acted = Result<ActOutcome, String>;

/// How the platform says that an action ended with this error.
fn failure(error: String) -> PlatformError {
    match error.as_str() {
        UNKNOWN => PlatformError::ResultUnknown(error),
        NO_PERMISSION => PlatformError::PermissionDenied(error),
        _ => PlatformError::Unavailable(error),
    }
}

/// A scripted app. Every list is used from the front, and the last read of a
/// window repeats.
// Each switch is one thing that can go wrong in an app, in any combination.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Default)]
pub(super) struct FakeControls {
    reads: Arc<Mutex<HashMap<String, VecDeque<Read>>>>,
    /// Answers to part reads; without one the part is as it was read last.
    parts: Arc<Mutex<VecDeque<Read>>>,
    /// The lines in the picture of any window; an error without any.
    text: Option<Vec<ControlNode>>,
    /// Answers to actions; `Sent` when none is left.
    outcomes: Arc<Mutex<VecDeque<Acted>>>,
    /// `read:editor`, `part:editor`, `act:Press:Save:None` and so on.
    pub log: Arc<Mutex<Vec<String>>>,
    /// Windows that are open besides the usual ones.
    windows: Vec<WindowSummary>,
    /// What is at any point of the screen.
    pub hit: Option<MonitorBounds>,
    /// The window in front after an action.
    front_after_act: Option<String>,
    /// The same after a program was opened.
    front_after_launch: Option<String>,
    /// A window of the editor that is open after an action.
    opens: Option<String>,
    /// The window in front after that many reads.
    front_after_read: Option<(usize, String)>,
    /// The window in front after that many looks at the windows.
    front_after_look: Option<(usize, String)>,
    looks: Arc<AtomicUsize>,
    /// The window in front once the system was asked what is at a point.
    pub front_after_hit: Option<String>,
    /// The window in front once the pointer moved.
    front_after_move: Option<String>,
    /// Whether the extra windows are in front of the usual ones.
    pub windows_first: bool,
    /// What the editor holds once a permission card is open.
    after_card: Option<Vec<ControlNode>>,
    /// Whether a click reaches the window; `None` for what fits the pet.
    takes_click: Option<Result<bool, &'static str>>,
    /// The same for the windows of Hamnava.
    hamnava_takes_click: Option<Result<bool, &'static str>>,
    /// A window of Hamnava that takes the pointer a moment after it arrives.
    pet: bool,
    arrived: Arc<Mutex<Option<std::time::Instant>>>,
    /// Where the pointer is. Without it the pointer never moves.
    pub hand: Option<Arc<Mutex<(f64, f64)>>>,
    /// Whether nothing is known about the pointer until the user grabs it.
    hand_is_new: bool,
    grabbed: Arc<std::sync::atomic::AtomicBool>,
    /// Whether the read is over as soon as the grab was sampled.
    ends_with_grab: bool,
    /// How often the pointer was sampled.
    samples: Arc<AtomicUsize>,
    /// How often the run took in what was sampled.
    looked_at: Arc<AtomicUsize>,
    /// The user takes the mouse while the first action is tried.
    grab_at_act: bool,
    /// The same while the system is asked what is at a point.
    grab_at_hit: bool,
    /// The user takes the mouse with that read.
    grab_at_read: Option<usize>,
    /// The same with that look at the windows.
    grab_at_look: Option<usize>,
    /// The looks at the list of windows before the first system command.
    lists: Arc<Mutex<Vec<usize>>>,
    /// Whether only the first picture of a window can be taken.
    one_picture: bool,
    /// Whether the system does not let Hamnava look at other programs.
    pub no_permission: bool,
    /// How often a source was started.
    pub starts: Arc<AtomicUsize>,
}

impl FakeControls {
    fn of(nodes: Vec<ControlNode>) -> Self {
        Self::default().then("editor", nodes)
    }

    /// Adds the next read of a window.
    fn then(self, id: &str, nodes: Vec<ControlNode>) -> Self {
        self.then_read(id, Ok(window(id, nodes)))
    }

    fn then_read(self, id: &str, read: Read) -> Self {
        let mut reads = self.reads.lock().unwrap();
        reads.entry(id.into()).or_default().push_back(read);
        drop(reads);
        self
    }

    fn acting(self, outcome: Acted) -> Self {
        self.outcomes.lock().unwrap().push_back(outcome);
        self
    }

    fn with_window(mut self, id: &str, app: &str) -> Self {
        self.windows.push(WindowSummary {
            id: id.into(),
            title: "Secret title".into(),
            app: app.into(),
        });
        self
    }

    pub(super) fn windows(&self) -> Vec<WindowSummary> {
        let opened = self
            .opens
            .iter()
            .filter(|_| !self.logged("act:").is_empty())
            .map(|id| WindowSummary {
                id: id.clone(),
                title: "Save as".into(),
                app: "editor".into(),
            });
        self.windows.iter().cloned().chain(opened).collect()
    }

    /// Counts a look at the windows, after which the user may switch.
    pub(super) fn looked(&self, foreground: &Mutex<String>) {
        let look = self.looks.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some((count, front)) = &self.front_after_look {
            if look == *count {
                foreground.lock().unwrap().clone_from(front);
            }
        }
    }

    /// Logs when something meant for one window is done with another, or
    /// with a system permission screen, in front.
    fn used(&self, meant: Option<&str>, foreground: &Mutex<String>) {
        let front = foreground.lock().unwrap().clone();
        if front == "privileged" || meant.is_some_and(|meant| meant != front) {
            self.log.lock().unwrap().push("misuse".into());
        }
    }

    pub(super) fn clicked(&self, foreground: &Mutex<String>) {
        // A click says no window; the action tried before it does.
        let tried = self.logged("act:").pop();
        let meant = tried.as_deref().and_then(|line| line.split(':').nth(1));
        self.used(meant, foreground);
        self.log.lock().unwrap().push("click".into());
    }

    /// The user takes the mouse while the windows are listed.
    pub(super) async fn grab_while_looking(&self) {
        if self.logged("system:").is_empty() {
            let look = self.looks.load(Ordering::SeqCst);
            self.lists.lock().unwrap().push(look);
        }
        if self.grab_at_look == Some(self.looks.load(Ordering::SeqCst)) {
            self.grab().await;
        }
    }

    pub(super) async fn grab_at_hit(&self) {
        if self.grab_at_hit {
            self.grab().await;
        }
    }

    async fn grab(&self) {
        self.grabbed.store(true, Ordering::SeqCst);
        let Some(hand) = &self.hand else {
            return;
        };
        // The user is noticed by a change, so the run must know the place before.
        self.noticed().await;
        let look = self.looks.load(Ordering::SeqCst);
        let line = format!("grab at look {look}");
        self.log.lock().unwrap().push(line);
        *hand.lock().unwrap() = (900.0, 900.0);
        if self.ends_with_grab {
            self.sampled().await;
        } else {
            self.noticed().await;
        }
    }

    /// Waits until the run took in where the pointer is now, or for a second
    /// if nothing looks at the mouse at this moment.
    async fn noticed(&self) {
        let before = self.looked_at.load(Ordering::SeqCst);
        for _ in 0..200 {
            // The first of the two can have been under way already.
            if self.looked_at.load(Ordering::SeqCst) >= before + 2 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Waits until the pointer was sampled where it is now.
    async fn sampled(&self) {
        let before = self.samples.load(Ordering::SeqCst);
        for _ in 0..200 {
            if self.samples.load(Ordering::SeqCst) >= before + 2 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    pub(super) fn moved(&self, u: f64, v: f64, foreground: &Mutex<String>) {
        if let Some(front) = &self.front_after_move {
            foreground.lock().unwrap().clone_from(front);
        }
        self.log.lock().unwrap().push("move".into());
        *self.arrived.lock().unwrap() = Some(std::time::Instant::now());
        if let Some(hand) = &self.hand {
            *hand.lock().unwrap() = (u * 1000.0, v * 1000.0);
        }
    }

    pub(super) fn card_opened(&self) {
        if let Some(nodes) = &self.after_card {
            let read = Ok(window("editor", nodes.clone()));
            let mut reads = self.reads.lock().unwrap();
            reads.insert("editor".into(), VecDeque::from([read]));
        }
    }

    fn pet_is_solid(&self) -> bool {
        let arrived = *self.arrived.lock().unwrap();
        self.pet && arrived.is_some_and(|at| at.elapsed() >= Duration::from_millis(100))
    }

    fn logged(&self, start: &str) -> Vec<String> {
        let log = self.log.lock().unwrap();
        log.iter()
            .filter(|line| line.starts_with(start))
            .cloned()
            .collect()
    }
}

pub(super) struct FakeSource {
    pub fake: FakeControls,
    pub foreground: Arc<Mutex<String>>,
}

impl FakeSource {
    fn log(&self, line: String) {
        self.fake.log.lock().unwrap().push(line);
    }
}

#[async_trait]
impl ControlSource for FakeSource {
    async fn read(&self, window_id: &str) -> Result<WindowControls, PlatformError> {
        self.log(format!("read:{window_id}"));
        if let Some((count, front)) = &self.fake.front_after_read {
            if self.fake.logged("read:").len() == *count {
                self.foreground.lock().unwrap().clone_from(front);
            }
        }
        if self.fake.grab_at_read == Some(self.fake.logged("read:").len()) {
            self.fake.grab().await;
        }
        let mut reads = self.fake.reads.lock().unwrap();
        let queue = reads.get_mut(window_id);
        let read = match queue {
            Some(queue) if queue.len() > 1 => queue.pop_front(),
            Some(queue) => queue.front().cloned(),
            None => None,
        };
        drop(reads);
        read.unwrap_or_else(|| Err("the window is gone".into()))
            .map_err(PlatformError::Unavailable)
    }

    async fn read_part(
        &self,
        window_id: &str,
        key: &ControlKey,
    ) -> Result<WindowControls, PlatformError> {
        self.log(format!("part:{window_id}"));
        let scripted = self.fake.parts.lock().unwrap().pop_front();
        let read = scripted.unwrap_or_else(|| {
            let reads = self.fake.reads.lock().unwrap();
            let mut read = reads
                .get(window_id)
                .and_then(VecDeque::front)
                .cloned()
                .unwrap_or_else(|| Err("the window is gone".into()))?;
            drop(reads);
            read.nodes.retain(|node| node.key == *key);
            Ok(read)
        });
        read.map_err(PlatformError::Unavailable)
    }

    async fn recognise_text(&self, window_id: &str) -> Result<Vec<ControlNode>, PlatformError> {
        self.log(format!("text:{window_id}"));
        let is_later = self.fake.one_picture && self.fake.logged("text:").len() > 1;
        let lines = self.fake.text.clone().filter(|_| !is_later);
        lines.ok_or_else(|| PlatformError::Unavailable("the window is not in front".into()))
    }

    async fn takes_click(&self, window_id: &str, _x: i32, _y: i32) -> Result<bool, PlatformError> {
        self.log(format!("takes_click:{window_id}"));
        self.fake
            .takes_click
            .unwrap_or_else(|| Ok(!self.fake.pet_is_solid()))
            .map_err(|error| PlatformError::Unavailable(error.into()))
    }

    async fn hamnava_takes_click(&self, _x: i32, _y: i32) -> Result<bool, PlatformError> {
        self.log("hamnava_takes_click".into());
        self.fake
            .hamnava_takes_click
            .unwrap_or_else(|| Ok(self.fake.pet_is_solid()))
            .map_err(|error| PlatformError::Unavailable(error.into()))
    }

    async fn act(
        &self,
        target: &ControlTarget,
        verb: ControlVerb,
        text: Option<&str>,
    ) -> Result<ActOutcome, PlatformError> {
        self.log(format!(
            "act:{}:{verb:?}:{}:{text:?}",
            target.window_id, target.name
        ));
        if self.fake.grab_at_act {
            self.fake.grab().await;
        }
        self.fake.used(Some(&target.window_id), &self.foreground);
        if let Some(front) = &self.fake.front_after_act {
            self.foreground.lock().unwrap().clone_from(front);
        }
        let outcome = self.fake.outcomes.lock().unwrap().pop_front();
        outcome.unwrap_or(Ok(ActOutcome::Sent)).map_err(failure)
    }
}

/// Logs `system:Maximize:Some("editor")` and answers like an action.
pub(super) struct FakeSystem(pub FakeControls, pub Arc<Mutex<String>>);

#[async_trait]
impl SystemControl for FakeSystem {
    async fn run(
        &self,
        command: SystemCommand,
        window_id: Option<&str>,
    ) -> Result<ActOutcome, PlatformError> {
        let line = format!("system:{command:?}:{window_id:?}");
        self.0.log.lock().unwrap().push(line);
        if self.0.grab_at_act {
            self.0.grab().await;
        }
        self.0.used(window_id, &self.1);
        if let Some(front) = &self.0.front_after_act {
            self.1.lock().unwrap().clone_from(front);
        }
        let outcome = self.0.outcomes.lock().unwrap().pop_front();
        outcome.unwrap_or(Ok(ActOutcome::Sent)).map_err(failure)
    }
}

/// Opens programs, which then show their window.
pub(super) struct FakeLauncher(pub FakeControls, pub Arc<Mutex<String>>);

#[async_trait]
impl hamnava_platform::AppLauncher for FakeLauncher {
    async fn launch(&self, _app_id: &str) -> Result<(), PlatformError> {
        if let Some(front) = &self.0.front_after_launch {
            self.1.lock().unwrap().clone_from(front);
        }
        Ok(())
    }
}

/// The user's hand on the mouse, sampled as the real one is.
pub(super) struct HandPointer {
    hand: Arc<Mutex<(f64, f64)>>,
    /// Nothing is sampled before this.
    known: Arc<std::sync::atomic::AtomicBool>,
    samples: Arc<AtomicUsize>,
    looked_at: Arc<AtomicUsize>,
}

impl HandPointer {
    pub(super) fn of(fake: &FakeControls) -> Option<Self> {
        let hand = fake.hand.clone()?;
        let known = if fake.hand_is_new {
            Arc::clone(&fake.grabbed)
        } else {
            Arc::new(true.into())
        };
        Some(Self {
            hand,
            known,
            samples: Arc::clone(&fake.samples),
            looked_at: Arc::clone(&fake.looked_at),
        })
    }
}

#[async_trait]
impl hamnava_platform::PointerTracker for HandPointer {
    async fn subscribe(
        &self,
    ) -> Result<mpsc::Receiver<hamnava_platform::PointerSample>, PlatformError> {
        let (tx, rx) = mpsc::channel(64);
        let (hand, known) = (Arc::clone(&self.hand), Arc::clone(&self.known));
        let samples = Arc::clone(&self.samples);
        let looked_at = Arc::clone(&self.looked_at);
        tokio::spawn(async move {
            while !tx.is_closed() {
                let (x, y) = *hand.lock().unwrap();
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap();
                if known.load(Ordering::SeqCst) {
                    if samples.load(Ordering::SeqCst) > 0 && tx.capacity() == tx.max_capacity() {
                        looked_at.fetch_add(1, Ordering::SeqCst);
                    }
                    let _ = tx.try_send(hamnava_platform::PointerSample {
                        x,
                        y,
                        monitor: 0,
                        timestamp_ms: u64::try_from(now.as_millis()).unwrap(),
                    });
                    samples.fetch_add(1, Ordering::SeqCst);
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });
        Ok(rx)
    }
}

/// A window with a few buttons and a field, so that it is not blind.
fn app() -> Vec<ControlNode> {
    let mut nodes = vec![node(1, None, ControlRole::Window, "App")];
    for (key, name) in [(2, "Save"), (3, "Cancel"), (4, "Help"), (5, "Print")] {
        nodes.push(node(key, Some(0), ControlRole::Button, name));
    }
    nodes.push(node(6, Some(0), ControlRole::Edit, "File name"));
    for (node, x) in nodes.iter_mut().zip((0..).step_by(100)).skip(1) {
        node.bounds.x = x;
    }
    nodes
}

fn with(
    mut nodes: Vec<ControlNode>,
    change: impl FnOnce(&mut Vec<ControlNode>),
) -> Vec<ControlNode> {
    change(&mut nodes);
    nodes
}

fn typed_over() -> String {
    format!("editor:{}", super::super::controls::act::SELECT_ALL)
}

fn use_control(target: &str, action: &str) -> (&'static str, serde_json::Value) {
    ("use_control", json!({"target": target, "action": action}))
}

fn fill(target: &str, text: &str) -> (&'static str, serde_json::Value) {
    (
        "use_control",
        json!({"target": target, "action": "fill", "text": text}),
    )
}

fn wait_for(target: &str, state: &str, timeout_ms: u32) -> (&'static str, serde_json::Value) {
    (
        "wait_for",
        json!({"target": target, "state": state, "timeout_ms": timeout_ms}),
    )
}

/// One reply of the model with all these calls.
fn batch(calls: Vec<(&str, serde_json::Value)>) -> MockResponse {
    let mut events: Vec<_> = (0..)
        .zip(calls)
        .map(|(at, (name, input))| ChatEvent::ToolCall {
            id: format!("c-{at}"),
            name: name.into(),
            input,
        })
        .collect();
    events.push(ChatEvent::Done {
        stop_reason: StopReason::ToolUse,
    });
    MockResponse::Events(events)
}

struct Run {
    fake: FakeControls,
    run: DesktopRun,
}

impl Run {
    fn acts(&self) -> Vec<String> {
        self.fake.logged("act:")
    }

    fn outcome(&self, step: usize) -> &str {
        self.run.summary.rows[step].outcome.as_deref().unwrap()
    }

    fn clicks(&self) -> usize {
        let events = self.run.events.iter();
        events.filter(|event| *event == "native-click").count()
    }

    /// The prompt after the last batch.
    fn prompt(&self) -> String {
        self.run.mock.last_request().unwrap().user_turn
    }
}

/// Runs these batches with the session's permission given.
async fn run_batches(
    fake: FakeControls,
    options: FocusOptions,
    front: &str,
    batches: Vec<Vec<(&str, serde_json::Value)>>,
) -> Run {
    let mut responses: Vec<_> = batches.into_iter().map(batch).collect();
    responses.push(call("done", json!({"summary": "finished"})));
    let options = FocusOptions {
        controls: Some(fake.clone()),
        always_allow_input: true,
        ..options
    };
    let run = drive_desktop(true, true, front, options, responses).await;
    Run { fake, run }
}

async fn steps(fake: FakeControls, calls: Vec<(&str, serde_json::Value)>) -> Run {
    run_batches(fake, FocusOptions::default(), "editor", vec![calls]).await
}

fn native() -> FocusOptions {
    FocusOptions {
        native: Some(InputSensitivity::NonPassword),
        ..FocusOptions::default()
    }
}

#[tokio::test]
async fn a_press_by_name_uses_the_control_and_not_the_mouse() {
    let run = steps(
        FakeControls::of(app()),
        vec![use_control("Save button", "press")],
    )
    .await;
    assert_eq!(run.acts(), ["act:editor:Press:Save:None"]);
    assert_eq!(run.clicks(), 0);
    assert_eq!(run.outcome(0), "executed: sent: pressed #2");
    run.run.summary.verified.unwrap();
}

#[tokio::test]
async fn a_fill_that_was_read_back_is_confirmed() {
    let fake = FakeControls::of(app()).acting(Ok(ActOutcome::Confirmed));
    let run = steps(fake, vec![fill("File name edit", "a.txt")]).await;
    assert_eq!(run.acts(), ["act:editor:Fill:File name:Some(\"a.txt\")"]);
    assert_eq!(run.outcome(0), "executed: confirmed: filled #6");
}

#[tokio::test]
async fn a_control_without_actions_is_clicked() {
    let fake = FakeControls::of(app()).acting(Ok(ActOutcome::Unsupported));
    let run = steps(fake, vec![use_control("Save", "press")]).await;
    assert_eq!(run.clicks(), 1);
    assert_eq!(run.acts().len(), 1);
    assert!(run.outcome(0).contains("sent: clicked #2"));
}

#[tokio::test]
async fn equal_names_press_nothing() {
    let nodes = with(app(), |nodes| {
        let mut second = node(7, Some(0), ControlRole::Button, "Save");
        second.bounds.x = 700;
        nodes.push(second);
    });
    let run = steps(
        FakeControls::of(nodes),
        vec![use_control("Save button", "press")],
    )
    .await;
    assert_eq!((run.acts().len(), run.clicks()), (0, 0));
    assert!(run.outcome(0).contains("Several controls"));
    let prompt = run.prompt();
    assert!(
        prompt.contains("#2 button") && prompt.contains("#7 button"),
        "{prompt}"
    );
}

#[tokio::test]
async fn a_gone_id_is_refused_with_the_closest_match() {
    let without = with(app(), |nodes| {
        nodes.retain(|node| node.name != "Save");
        nodes.push(node(9, Some(0), ControlRole::Button, "Save"));
        nodes[5].automation_id = "other".into();
    });
    let fake = FakeControls::of(app()).then("editor", without);
    let run = run_batches(
        fake,
        FocusOptions::default(),
        "editor",
        vec![
            vec![("find_control", json!({"query": "save"}))],
            vec![use_control("#2", "press"), use_control("Help", "press")],
        ],
    )
    .await;
    assert_eq!(run.acts().len(), 0);
    assert!(run.outcome(1).contains("#2 is not there any more"));
    // The rest of the plan is not run, and the next one gets a new view.
    assert!(run.run.summary.rows.len() == 3 && run.prompt().contains("Screen now:"));
    assert!(run.prompt().contains("Most like #2: #7 button"));
}

#[tokio::test]
async fn a_longer_name_is_suggested_and_not_pressed() {
    let nodes = with(app(), |nodes| nodes[1].name = "Save all files".into());
    let run = steps(
        FakeControls::of(nodes),
        vec![use_control("Save button", "press")],
    )
    .await;
    assert_eq!(run.acts().len(), 0);
    assert!(run.outcome(0).contains("No control has exactly that name"));
    assert!(run.prompt().contains("#2 button"));
}

#[tokio::test]
async fn another_front_window_refuses_the_step() {
    // The user switches to another program while the first step is read back.
    let mut fake = FakeControls::of(app())
        .then("mail", app())
        .with_window("mail", "mail");
    fake.front_after_read = Some((2, "mail".into()));
    let run = steps(
        fake,
        vec![use_control("Save", "press"), use_control("Cancel", "press")],
    )
    .await;
    assert_eq!(run.acts(), ["act:editor:Press:Save:None"]);
    assert!(run.outcome(1).contains("Another window is in front"));
}

#[tokio::test]
async fn a_window_that_comes_up_while_looking_gets_nothing() {
    let mut fake = FakeControls::of(app())
        .then("mail", app())
        .with_window("mail", "mail");
    fake.front_after_read = Some((1, "mail".into()));
    let run = steps(fake, vec![use_control("Save", "press")]).await;
    assert_eq!(run.acts().len(), 0);
    assert!(run.outcome(0).contains("Another window came to the front"));
}

#[tokio::test]
async fn a_slow_press_is_sent_once() {
    let fake = FakeControls::of(app()).acting(Ok(ActOutcome::Sent));
    let run = steps(fake, vec![use_control("Save", "press")]).await;
    assert_eq!((run.acts().len(), run.clicks()), (1, 0));
    assert!(run.outcome(0).starts_with("executed: sent"));
}

#[tokio::test]
async fn an_error_is_never_tried_another_way() {
    for (error, says) in [
        ("that control is now a different one", "Nothing was done."),
        (UNKNOWN, "It may have worked: look at the window"),
    ] {
        let fake = FakeControls::of(app()).acting(Err(error.into()));
        let run = steps(fake, vec![use_control("Save", "press")]).await;
        assert_eq!((run.acts().len(), run.clicks()), (1, 0));
        assert!(run.outcome(0).contains(says), "{}", run.outcome(0));
    }
}

fn says_what_is_missing(outcome: &str) {
    for part in [
        "the Accessibility permission",
        "System Settings > Privacy & Security > Accessibility",
        "Nothing was done.",
    ] {
        assert!(outcome.contains(part), "{outcome}");
    }
    assert!(!outcome.contains("It may have worked"), "{outcome}");
    assert!(!outcome.contains("Look at the result"), "{outcome}");
}

#[tokio::test]
async fn a_missing_permission_says_where_to_turn_it_on() {
    // Taken away after the window was read.
    for call in [use_control("Save", "press"), system("mute", None)] {
        let fake = FakeControls::of(app()).acting(Err(NO_PERMISSION.into()));
        let run = steps(fake, vec![call]).await;
        says_what_is_missing(run.outcome(0));
    }
    // Never given.
    for call in [
        use_control("Save", "press"),
        system("mute", None),
        system("maximize", None),
    ] {
        let mut fake = FakeControls::of(app());
        fake.no_permission = true;
        let run = run_batches(fake, native(), "editor", vec![vec![call]]).await;
        assert!(run.acts().is_empty() && run.fake.logged("system:").is_empty());
        says_what_is_missing(run.outcome(0));
    }
}

#[tokio::test]
async fn without_the_permission_the_agent_still_sees_the_screen() {
    let mut fake = FakeControls::of(app());
    fake.no_permission = true;
    let options = FocusOptions {
        has_capturer: true,
        ..native()
    };
    let run = run_batches(
        fake,
        options,
        "editor",
        vec![vec![wait_for("Save", "appears", 100)]],
    )
    .await;
    says_what_is_missing(run.outcome(0));
    assert!(run.run.mock.last_request().unwrap().image.is_some());
}

#[tokio::test]
async fn a_press_whose_dialog_blocks_reading_did_not_fail() {
    let fake = FakeControls::of(app()).then_read("editor", Err("busy".into()));
    let run = steps(fake, vec![use_control("Save", "press")]).await;
    assert_eq!(run.acts().len(), 1);
    assert!(run.outcome(0).starts_with("executed: sent: pressed"));
}

#[tokio::test]
async fn a_password_field_is_never_filled() {
    let nodes = with(app(), |nodes| nodes[5].password = true);
    let run = steps(FakeControls::of(nodes), vec![fill("File name", "hello")]).await;
    assert!(run.acts().is_empty() && run.run.events.is_empty());
    assert!(run.outcome(0).contains("password"));
}

#[tokio::test]
async fn a_disabled_control_is_not_used() {
    let nodes = with(app(), |nodes| nodes[1].enabled = false);
    let run = steps(FakeControls::of(nodes), vec![use_control("Save", "press")]).await;
    assert_eq!(run.acts().len(), 0);
    assert!(run.outcome(0).contains("disabled"));
}

#[tokio::test]
async fn a_planned_name_waits_for_its_dialog() {
    let with_dialog = with(app(), |nodes| {
        nodes.push(node(20, Some(0), ControlRole::Dialog, "Save as"));
        nodes.push(node(21, Some(6), ControlRole::Edit, "New name"));
    });
    let fake = FakeControls::of(app())
        .then("editor", app())
        .then("editor", with_dialog);
    let run = steps(fake, vec![fill("New name edit", "a")]).await;
    assert_eq!(run.acts(), ["act:editor:Fill:New name:Some(\"a\")"]);
}

#[tokio::test]
async fn a_dialog_in_its_own_window_is_followed() {
    let mut dialog = app();
    dialog[0].role = ControlRole::Dialog;
    dialog[0].name = "Save as".into();
    let mut fake = FakeControls::of(app()).then("dialog", dialog);
    fake.front_after_act = Some("dialog".into());
    fake.opens = Some("dialog".into());
    let run = steps(
        fake,
        vec![
            use_control("Save", "press"),
            wait_for("Save as dialog", "appears", 300),
            fill("File name edit", "a.txt"),
        ],
    )
    .await;
    assert_eq!(
        run.acts(),
        [
            "act:editor:Press:Save:None",
            "act:dialog:Fill:File name:Some(\"a.txt\")"
        ]
    );
}

#[tokio::test]
async fn wait_for_sees_a_state_change() {
    let ready = app();
    let busy = with(app(), |nodes| nodes[1].enabled = false);
    let fake = FakeControls::of(busy.clone())
        .then("editor", busy)
        .then("editor", ready);
    let run = steps(fake, vec![wait_for("Save button", "enabled", 2_000)]).await;
    assert!(run.outcome(0).contains("confirmed: #2 can be used"));
}

#[tokio::test]
async fn wait_for_times_out_with_what_is_there_now() {
    let run = steps(
        FakeControls::of(app()),
        vec![wait_for("Save dialog", "appears", 300)],
    )
    .await;
    assert!(run.outcome(0).contains("Waited 300 ms: it is not there"));
    let prompt = run.prompt();
    let (_, now) = prompt.split_once("What fits now:").unwrap();
    assert!(now.contains("#2 button \"Save\""), "{now}");
}

#[tokio::test]
async fn gone_is_only_said_when_every_window_was_read() {
    let fake = FakeControls::of(app()).then_read("editor", Err("busy".into()));
    let run = steps(
        fake,
        vec![use_control("Save", "press"), wait_for("Save", "gone", 300)],
    )
    .await;
    assert!(run.outcome(1).contains("could not be read"));
}

#[tokio::test]
async fn an_earlier_value_is_not_taken_for_the_text() {
    let old = with(app(), |nodes| nodes[5].value = Some("draft".into()));
    let fake = FakeControls::of(old).then("editor", app());
    let wait = (
        "wait_for",
        json!({"target": "File name", "state": "has_text", "text": "draft", "timeout_ms": 300}),
    );
    let run = run_batches(
        fake,
        FocusOptions::default(),
        "editor",
        vec![
            vec![("find_control", json!({"query": "file name"}))],
            vec![wait],
        ],
    )
    .await;
    assert!(run.outcome(1).contains("what text it has is not known"));
    assert!(!run.fake.logged("part:").is_empty(), "asked for the value");
}

#[tokio::test]
async fn a_large_window_reads_the_part_first() {
    let mut read = window(
        "editor",
        with(app(), |nodes| {
            nodes.push(node(30, Some(0), ControlRole::Toolbar, "Tools"));
            nodes.push(node(31, Some(6), ControlRole::Button, "Bold"));
        }),
    );
    read.read_ms = 301;
    let fake = FakeControls::default().then_read("editor", Ok(read));
    let run = steps(fake, vec![use_control("Bold button", "press")]).await;
    let log = run.fake.log.lock().unwrap().clone();
    let act = log
        .iter()
        .position(|line| line.starts_with("act:"))
        .unwrap();
    assert_eq!(log[act + 1..act + 3], ["part:editor", "read:editor"]);
    assert_eq!(run.fake.logged("part:").len(), 1);
}

#[tokio::test]
async fn nothing_is_read_or_used_on_a_lock_or_sign_in_screen() {
    for (id, app_name) in [
        ("lock", "LockApp"),
        ("sign-in", "CredentialUIBroker"),
        ("nameless", ""),
        ("own", own_app_name().unwrap().as_str()),
    ] {
        let fake = FakeControls::default()
            .then(id, app())
            .with_window(id, app_name);
        let run = run_batches(
            fake,
            FocusOptions::default(),
            id,
            vec![
                vec![("find_control", json!({"query": "Save"}))],
                vec![wait_for("Save", "appears", 100)],
                vec![use_control("Save", "press")],
            ],
        )
        .await;
        assert!(run.fake.log.lock().unwrap().is_empty(), "{id}");
        for row in &run.run.summary.rows[..3] {
            let outcome = row.outcome.as_deref().unwrap();
            assert!(!outcome.starts_with("executed"), "{id}: {outcome}");
        }
    }
}

#[tokio::test]
async fn nothing_is_read_when_the_system_names_no_front_window() {
    let options = FocusOptions {
        slow_inspection: true,
        ..native()
    };
    let find = ("find_control", json!({"query": "Save"}));
    let run = run_batches(FakeControls::of(app()), options, "editor", vec![vec![find]]).await;
    assert_eq!(run.fake.log.lock().unwrap().len(), 0);
    assert!(run.outcome(0).contains("the screen may be locked"));
}

#[tokio::test]
async fn a_control_without_a_size_or_off_the_screen_is_not_clicked() {
    for (x, width) in [(100, 0), (-500, 10)] {
        let nodes = with(app(), |nodes| {
            nodes[1].bounds.x = x;
            nodes[1].bounds.width = width;
        });
        let fake = FakeControls::of(nodes).acting(Ok(ActOutcome::Unsupported));
        let run = steps(fake, vec![use_control("Save", "press")]).await;
        assert_eq!(run.clicks(), 0);
        assert!(run.outcome(0).contains("Nothing was done"));
    }
}

#[tokio::test]
async fn a_covered_control_is_not_clicked() {
    let mut fake = FakeControls::of(app()).acting(Ok(ActOutcome::Unsupported));
    fake.hit = Some(MonitorBounds {
        x: 0,
        y: 0,
        width: 900,
        height: 900,
    });
    let run = steps(fake, vec![use_control("Save", "press")]).await;
    assert_eq!(run.clicks(), 0);
    assert!(run.outcome(0).contains("in front of that control"));
}

#[tokio::test]
async fn a_field_is_typed_into_only_when_it_has_the_keyboard() {
    let focused = with(app(), |nodes| nodes[5].focused = true);
    for (nodes, typed) in [(focused, true), (app(), false)] {
        let fake = FakeControls::of(nodes)
            .acting(Ok(ActOutcome::Unsupported))
            .acting(Ok(ActOutcome::Confirmed));
        let run = steps(fake, vec![fill("File name", "a.txt")]).await;
        let keys: Vec<_> = run
            .run
            .events
            .iter()
            .filter(|event| event.starts_with("editor:"))
            .collect();
        if typed {
            assert_eq!(keys, [&typed_over(), "editor:a.txt"]);
            assert!(run.outcome(0).contains("sent: typed, not confirmed: #6"));
        } else {
            assert_eq!(keys.len(), 0);
            assert!(run.outcome(0).contains("Nothing was typed"));
        }
    }
}

#[tokio::test]
async fn the_keyboard_must_be_in_the_field_on_a_native_desktop() {
    // The focused element has the identity 1, which is not the field.
    let mut fake = FakeControls::of(app())
        .acting(Ok(ActOutcome::Unsupported))
        .acting(Ok(ActOutcome::Confirmed));
    fake.hit = Some(app()[5].bounds);
    let run = run_batches(
        fake,
        native(),
        "editor",
        vec![vec![fill("File name", "a.txt")]],
    )
    .await;
    assert_eq!(run.acts().len(), 2);
    assert!(!run
        .run
        .events
        .iter()
        .any(|event| event.starts_with("editor:")));
}

#[tokio::test]
async fn a_long_or_many_line_text_is_not_typed() {
    for text in ["x".repeat(201), "one\ntwo".into()] {
        let fake = FakeControls::of(app()).acting(Ok(ActOutcome::Unsupported));
        let run = steps(fake, vec![fill("File name", &text)]).await;
        assert_eq!(run.run.events.len(), 0);
        // A second fill would replace the first part, so another way is named.
        let keys = if cfg!(target_os = "macos") {
            ["Cmd+Down to add at the end", "Cmd+A to replace"]
        } else {
            ["Ctrl+End to add at the end", "Ctrl+A to replace"]
        };
        assert!(!run.outcome(0).contains("adds to what is there"));
        for part in ["one line of 200 characters", "type_text", "may send"]
            .into_iter()
            .chain(keys)
        {
            assert!(run.outcome(0).contains(part), "{}", run.outcome(0));
        }
    }
}

#[tokio::test]
async fn one_source_serves_the_whole_run() {
    let fake = FakeControls::of(app());
    let run = run_batches(
        fake,
        FocusOptions::default(),
        "editor",
        vec![
            vec![("find_control", json!({"query": "save"}))],
            vec![use_control("#2", "press")],
            vec![use_control("#3", "press")],
        ],
    )
    .await;
    assert_eq!(run.acts().len(), 2);
    // One more only asks whether the tools can be offered.
    assert_eq!(run.fake.starts.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_bare_number_is_a_visible_name() {
    let nodes = with(app(), |nodes| nodes[2].name = "4".into());
    let run = steps(FakeControls::of(nodes), vec![use_control("4", "press")]).await;
    assert_eq!(run.acts(), ["act:editor:Press:4:None"]);
}

#[tokio::test]
async fn results_and_errors_hold_no_screen_text() {
    let nodes = with(app(), |nodes| {
        nodes[5].value = Some("private words".into());
    });
    let run = run_batches(
        FakeControls::of(nodes),
        FocusOptions::default(),
        "editor",
        vec![
            vec![("find_control", json!({"query": "file"}))],
            vec![("show_part", json!({}))],
            vec![wait_for("Nowhere", "appears", 100)],
        ],
    )
    .await;
    for row in &run.run.summary.rows {
        let outcome = row.outcome.as_deref().unwrap();
        assert!(!outcome.contains("private words") && !outcome.contains("File name"));
    }
}

#[tokio::test]
async fn click_on_finds_the_control_in_the_map_first() {
    let click = || {
        (
            "click_on",
            json!({"description": "Cancel button", "button": "left", "count": "1"}),
        )
    };
    let run = steps(FakeControls::of(app()), vec![click()]).await;
    assert_eq!(run.clicks(), 1);
    assert!(run.outcome(0).contains("clicked at u=0.205"));
    let two = with(app(), |nodes| nodes[1].name = "Cancel".into());
    let run = steps(FakeControls::of(two), vec![click()]).await;
    assert_eq!(run.clicks(), 0);
}

#[tokio::test]
async fn platforms_without_controls_are_not_offered_the_tools() {
    let names = ["find_control", "show_part", "use_control", "wait_for"];
    let script = || {
        vec![
            batch(vec![use_control("Save", "press")]),
            call("done", json!({"summary": "finished"})),
        ]
    };
    let bare = drive_desktop(true, true, "editor", FocusOptions::default(), script()).await;
    let offered = |run: &DesktopRun| {
        let request = run.mock.last_request().unwrap();
        let tools: Vec<String> = request
            .tool_schema
            .unwrap()
            .into_iter()
            .map(|tool| tool.name)
            .collect();
        (tools, request.system_prompt)
    };
    let (tools, prompt) = offered(&bare);
    for name in names {
        assert!(!tools.iter().any(|tool| tool == name) && !prompt.contains(name));
    }
    assert!(!prompt.contains("Screen now"), "the old playbook");
    assert!(prompt.contains("A screenshot follows every batch"));
    let run = steps(FakeControls::of(app()), vec![use_control("Save", "press")]).await;
    let (tools, prompt) = offered(&run.run);
    for name in names {
        assert!(tools.iter().any(|tool| tool == name), "{name}");
    }
    assert!(prompt.contains("Screen now"));
}

#[tokio::test]
async fn an_approved_press_goes_to_the_window_it_was_planned_for() {
    let fake = FakeControls::of(app());
    let options = FocusOptions {
        controls: Some(fake.clone()),
        ..FocusOptions::default()
    };
    let script = vec![
        batch(vec![use_control("Save", "press"), fill("File name", "hi")]),
        call("done", json!({"summary": "finished"})),
    ];
    let run = drive_desktop(true, true, "editor", options, script).await;
    // Each card takes the focus, and each approval gives it back.
    assert_eq!(run.events, ["focus:editor", "focus:editor"]);
    assert_eq!(
        *fake.logged("act:"),
        [
            "act:editor:Press:Save:None",
            "act:editor:Fill:File name:Some(\"hi\")"
        ]
    );
    assert!(run.msgs.iter().any(|msg| matches!(
        msg,
        RunMsg::Event(CoreEvent::ConfirmRequested { steps, .. }) if steps.len() == 2
    )));
}

#[tokio::test]
async fn the_card_names_a_control_number() {
    let fake = FakeControls::of(app());
    let options = FocusOptions {
        controls: Some(fake),
        ..FocusOptions::default()
    };
    let script = vec![
        call("find_control", json!({"query": "file"})),
        batch(vec![fill("#6", "hi"), use_control("#2", "press")]),
        call("done", json!({"summary": "finished"})),
    ];
    let run = drive_desktop(true, true, "editor", options, script).await;
    let steps = run
        .msgs
        .iter()
        .find_map(|msg| match msg {
            RunMsg::Event(CoreEvent::ConfirmRequested { steps, .. }) => Some(steps.as_ref()),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        steps,
        ["Fill “File name edit” with “hi”", "Press “Save button”"]
    );
}

fn system(command: &str, value: Option<&str>) -> (&'static str, serde_json::Value) {
    (
        "system_command",
        json!({"command": command, "value": value}),
    )
}

#[tokio::test]
async fn system_commands_say_how_they_ended() {
    let fake = FakeControls::of(app())
        .acting(Ok(ActOutcome::Confirmed))
        .acting(Ok(ActOutcome::Sent))
        .acting(Err("the screen could not be read".into()));
    let run = steps(
        fake,
        vec![
            system("set_volume", Some("30")),
            system("maximize", None),
            system("left_half", None),
        ],
    )
    .await;
    assert_eq!(
        run.fake.logged("system:"),
        [
            "system:SetVolume(30):None",
            "system:Maximize:Some(\"editor\")",
            "system:LeftHalf:Some(\"editor\")"
        ]
    );
    assert_eq!(run.outcome(0), "executed: confirmed: set_volume 30");
    assert_eq!(run.outcome(1), "executed: sent: maximize");
    assert!(run.outcome(2).contains("Look at the result before"));
}

#[tokio::test]
async fn a_window_command_never_changes_a_window_the_user_switched_to() {
    let mut fake = FakeControls::of(app()).with_window("mail", "mail");
    fake.front_after_read = Some((2, "mail".into()));
    let run = steps(
        fake,
        vec![use_control("Save", "press"), system("minimize", None)],
    )
    .await;
    assert_eq!(run.fake.logged("system:").len(), 0);
    assert!(run.outcome(1).contains("Another window is in front"));
}

#[tokio::test]
async fn system_commands_stay_off_lock_and_nameless_windows() {
    for (id, app_name) in [("lock", "LockApp"), ("nameless", "")] {
        let fake = FakeControls::default().with_window(id, app_name);
        let run = run_batches(
            fake,
            FocusOptions::default(),
            id,
            vec![vec![system("maximize", None)], vec![system("mute", None)]],
        )
        .await;
        assert_eq!(run.fake.log.lock().unwrap().len(), 0, "{id}");
    }
}

#[tokio::test]
async fn nothing_is_used_until_the_opened_program_is_in_front() {
    let run = steps(
        FakeControls::of(app()),
        vec![
            system("open_settings", Some("display")),
            use_control("Save", "press"),
        ],
    )
    .await;
    assert_eq!(run.fake.logged("system:").len(), 1);
    assert_eq!(run.acts().len(), 0);
    assert!(run.outcome(1).contains("has not come to the front"));
}

fn capturing() -> FocusOptions {
    FocusOptions {
        has_capturer: true,
        ..FocusOptions::default()
    }
}

#[tokio::test]
async fn a_readable_window_sends_text_and_no_screenshot() {
    let empty = with(app(), |nodes| nodes[5].value = Some(String::new()));
    let changed = with(app(), |nodes| nodes[5].value = Some("a.txt".into()));
    let fake = FakeControls::of(empty.clone())
        .then("editor", empty)
        .then("editor", changed);
    let run = run_batches(
        fake,
        capturing(),
        "editor",
        vec![
            vec![("find_control", json!({"query": "save"}))],
            vec![use_control("Save", "press")],
        ],
    )
    .await;
    let prompt = run.prompt();
    let (_, view) = prompt.split_once("Screen now:").unwrap();
    assert!(view.contains("#2 button"), "{view}");
    assert!(view.contains("Changed: ~ #6 edit"), "{view}");
    assert!(!prompt.contains("auto_observe"));
    assert!(run.run.mock.last_request().unwrap().image.is_none());
}

#[tokio::test]
async fn a_blind_window_still_sends_a_screenshot() {
    let few = app().into_iter().take(3).collect();
    let fake = FakeControls::of(app())
        .then("editor", app())
        .then("editor", few);
    let run = run_batches(
        fake,
        capturing(),
        "editor",
        vec![
            vec![("find_control", json!({"query": "save"}))],
            vec![use_control("Save", "press")],
        ],
    )
    .await;
    assert!(
        !run.prompt().contains("Screen now:"),
        "the old view is gone"
    );
    assert!(run.run.mock.last_request().unwrap().image.is_some());
}

#[tokio::test]
async fn a_target_that_was_not_found_adds_a_screenshot() {
    let run = run_batches(
        FakeControls::of(app()),
        capturing(),
        "editor",
        vec![vec![wait_for("Nowhere", "appears", 100)]],
    )
    .await;
    assert!(run.prompt().contains("Screen now:"));
    assert!(run.run.mock.last_request().unwrap().image.is_some());
}

#[tokio::test]
async fn looking_refreshes_the_view_without_a_screenshot() {
    let run = run_batches(
        FakeControls::of(app()),
        capturing(),
        "editor",
        vec![vec![("find_control", json!({"query": "save"}))]],
    )
    .await;
    assert!(run.prompt().contains("Screen now:"));
    assert!(run.run.mock.last_request().unwrap().image.is_none());
    assert_eq!(run.fake.logged("read:").len(), 1);
}

#[tokio::test]
async fn a_name_without_a_control_is_looked_for_by_sight() {
    // The next reply is the vision model's answer.
    let script = vec![
        batch(vec![use_control("Round knob", "press")]),
        MockResponse::Events(vec![
            ChatEvent::TextDelta {
                text: r#"{"found":true,"u":0.5,"v":0.5}"#.into(),
            },
            ChatEvent::Done {
                stop_reason: StopReason::EndTurn,
            },
        ]),
        call("done", json!({"summary": "finished"})),
    ];
    let fake = FakeControls::of(with(app(), |nodes| {
        nodes[0].bounds = MonitorBounds {
            x: 0,
            y: 0,
            width: 1000,
            height: 1000,
        };
    }));
    let options = FocusOptions {
        controls: Some(fake.clone()),
        always_allow_input: true,
        ..capturing()
    };
    let run = drive_desktop(true, true, "editor", options, script).await;
    assert_eq!(run.events, ["native-click"]);
    assert_eq!(fake.logged("act:").len(), 0);
    let outcome = run.summary.rows[0].outcome.as_deref().unwrap();
    assert!(outcome.contains("sent: clicked where it was seen"));
}

/// A game: one picture, and two lines in it.
fn game() -> FakeControls {
    let mut play = node(i32::MIN, None, ControlRole::Text, "Play  now\n");
    play.bounds = MonitorBounds {
        x: 400,
        y: 400,
        width: 200,
        height: 20,
    };
    let menu = node(i32::MIN + 1, None, ControlRole::Text, "File Edit View");
    let mut fake = FakeControls::of(vec![node(1, None, ControlRole::Window, "Game")]);
    fake.text = Some(vec![play, menu]);
    fake
}

#[tokio::test]
async fn a_blind_window_uses_text_before_vision() {
    let run = steps(game(), vec![use_control("Play now button", "press")]).await;
    assert_eq!((run.clicks(), run.acts().len()), (1, 0));
    assert!(run.outcome(0).contains("sent: clicked #2"));
    // A word in a longer line is no button.
    let run = steps(game(), vec![use_control("Edit", "press")]).await;
    assert_eq!(run.clicks(), 0);
}

#[tokio::test]
async fn readable_windows_never_run_text_recognition() {
    let mut fake = FakeControls::of(app());
    fake.text = Some(Vec::new());
    let run = run_batches(
        fake,
        capturing(),
        "editor",
        vec![
            vec![("find_control", json!({"query": "Nowhere"}))],
            vec![("show_part", json!({}))],
            vec![wait_for("Nowhere", "appears", 100)],
            vec![fill("Nowhere", "x")],
            vec![use_control("Save", "press")],
        ],
    )
    .await;
    assert_eq!(run.fake.logged("text:").len(), 0);
}

#[tokio::test]
async fn a_line_keeps_its_number_and_can_only_be_pressed() {
    let run = run_batches(
        game(),
        FocusOptions::default(),
        "editor",
        vec![
            vec![("find_control", json!({"query": "play"}))],
            vec![use_control("#2", "press")],
            vec![fill("#2", "x")],
        ],
    )
    .await;
    assert_eq!(run.clicks(), 1);
    assert!(run.outcome(1).contains("clicked #2"));
    assert!(run.outcome(2).contains("only be pressed"));
}

#[tokio::test]
async fn a_line_under_another_window_is_not_clicked() {
    let mut fake = game();
    fake.hit = Some(MonitorBounds {
        x: -50,
        y: 0,
        width: 600,
        height: 600,
    });
    let run = steps(fake, vec![use_control("Play now", "press")]).await;
    assert_eq!(run.clicks(), 0);
    assert!(run.outcome(0).contains("in front of that control"));
}

#[tokio::test]
async fn a_window_that_cannot_be_read_falls_back_to_its_text() {
    let mut fake = game();
    fake.reads = Arc::default();
    let fake = fake.then_read("editor", Err("busy".into()));
    let run = run_batches(
        fake,
        capturing(),
        "editor",
        vec![
            vec![("find_control", json!({"query": "play"}))],
            vec![wait_for("Play now", "gone", 100)],
            vec![wait_for("Play now", "appears", 100)],
        ],
    )
    .await;
    assert!(run.outcome(0).starts_with("executed"));
    assert!(run.outcome(1).contains("still there"));
    assert!(run.outcome(2).contains("is there"));
    assert!(!run.prompt().contains("Screen now:"));
    assert!(run.run.mock.last_request().unwrap().image.is_some());
}

#[tokio::test]
async fn no_picture_is_read_on_a_lock_screen() {
    let mut fake = game().with_window("lock", "LockApp");
    fake.text = Some(Vec::new());
    let run = run_batches(
        fake,
        FocusOptions::default(),
        "lock",
        vec![
            vec![("find_control", json!({"query": "play"}))],
            vec![wait_for("Play now", "appears", 100)],
        ],
    )
    .await;
    assert_eq!(run.fake.log.lock().unwrap().len(), 0);
}

#[tokio::test]
async fn a_line_is_not_clicked_when_the_system_cannot_say_what_is_there() {
    // Windows answers nothing where Hamnava's own window is on top.
    let run = run_batches(
        game(),
        native(),
        "editor",
        vec![vec![use_control("Play now", "press")]],
    )
    .await;
    assert_eq!(run.clicks(), 0);
    assert!(run.outcome(0).contains("in front of that control"));
}

#[tokio::test]
async fn a_place_seen_outside_the_window_is_not_clicked() {
    // The window ends at 300, and the vision model points at 500.
    let nodes = with(app(), |nodes| {
        nodes[0].bounds = MonitorBounds {
            x: 0,
            y: 0,
            width: 300,
            height: 300,
        };
    });
    let script = vec![
        batch(vec![use_control("Round knob", "press")]),
        MockResponse::Events(vec![
            ChatEvent::TextDelta {
                text: r#"{"found":true,"u":0.5,"v":0.5}"#.into(),
            },
            ChatEvent::Done {
                stop_reason: StopReason::EndTurn,
            },
        ]),
        call("done", json!({"summary": "finished"})),
    ];
    let options = FocusOptions {
        controls: Some(FakeControls::of(nodes)),
        always_allow_input: true,
        ..capturing()
    };
    let run = drive_desktop(true, true, "editor", options, script).await;
    assert_eq!(run.events.len(), 0);
    let outcome = run.summary.rows[0].outcome.as_deref().unwrap();
    assert!(outcome.contains("outside the window"), "{outcome}");
}
