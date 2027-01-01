//! Closed desktop tool set, including display-only screen drawing;
//! shell, file and HTTP operations are not built-in tools.
use serde::{Deserialize, Serialize};

use crate::error::AgentError;
use crate::teamwork::{
    TaskItem, WorkerId, WorkerReport, MAX_ARTIFACTS, MAX_BRIEF, MAX_MESSAGE, MAX_OPEN_POINT,
    MAX_OPEN_POINTS, MAX_SUMMARY, MAX_TASKS, MAX_TASK_TEXT, MAX_WORKER_NAME,
};

/// Names of the built-in tools exposed to the planner.
pub const BUILTIN_TOOL_NAMES: [&str; 46] = [
    "observe",
    "move_pointer",
    "click",
    "scroll",
    "type_text",
    "press_keys",
    "open_application",
    "wait",
    "ask_user",
    "done",
    "drag",
    "click_on",
    "list_windows",
    "focus_window",
    "open_url",
    "read_clipboard",
    "write_clipboard",
    "remember",
    "recall",
    "draw",
    "canvas",
    "open_canvas",
    "canvas_assets",
    "spawn_agent",
    "message_agent",
    "list_agents",
    "stop_agent",
    "set_tasks",
    "report",
    "list_dir",
    "read_file",
    "find_files",
    "write_file",
    "edit_file",
    "move_path",
    "trash_path",
    "read_document",
    "save_document",
    "web_search",
    "fetch_url",
    "download_file",
    "find_control",
    "show_part",
    "use_control",
    "wait_for",
    "system_command",
];

/// The file, document and web tools: every role has them.
pub const FILE_AND_WEB_TOOLS: [&str; 12] = [
    "list_dir",
    "read_file",
    "find_files",
    "write_file",
    "edit_file",
    "move_path",
    "trash_path",
    "read_document",
    "save_document",
    "web_search",
    "fetch_url",
    "download_file",
];

const MIN_WAIT_MS: u32 = 100;
const MAX_WAIT_MS: u32 = 5000;
const MAX_DRAW_SHAPES: usize = 12;
const MAX_DRAW_POINTS: usize = 64;
const MAX_DRAW_TEXT_LEN: usize = 80;
const MIN_HOLD_MS: u32 = 500;
const MAX_HOLD_MS: u32 = 10_000;
/// One canvas call carries one part of a scene, so a whole scene does not fit in it.
const MAX_CANVAS_CODE_LEN: usize = 4_000;
const MAX_CANVAS_TITLE_LEN: usize = 80;
/// Longest path a file tool takes, in characters.
pub const MAX_PATH_LEN: usize = 400;
/// Longest file content, Markdown or edit text, in characters.
pub const MAX_BODY_LEN: usize = 200_000;
/// Longest search query or file-search needle, in characters.
pub const MAX_QUERY_LEN: usize = 300;
/// Longest web address, in characters.
pub const MAX_URL_LEN: usize = 2000;
/// Longest control number, name or query, in characters.
const MAX_CONTROL_TARGET_LEN: usize = 200;
/// Longest text one fill puts into a field, or one wait looks for, in characters.
const MAX_FILL_LEN: usize = 5000;
const MIN_WAIT_FOR_MS: u32 = 100;
const MAX_WAIT_FOR_MS: u32 = 10_000;

/// A single validated tool invocation. There is deliberately no shell,
/// file, or HTTP variant — the type itself is the SEC-30 boundary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "name", content = "input", rename_all = "snake_case")]
pub enum ToolCall {
    /// Invoke an enabled external server tool.
    Mcp {
        /// Registry server identifier.
        server: String,
        /// Original server tool name.
        tool: String,
        /// Bounded JSON object of arguments.
        arguments: serde_json::Value,
    },
    /// Capture the screen and report what is visible.
    Observe,
    /// Move the pointer to a normalized position on a monitor.
    MovePointer {
        /// Normalized horizontal position.
        u: f64,
        /// Normalized vertical position.
        v: f64,
        /// Target monitor identifier.
        monitor: String,
    },
    /// Click at a normalized position on a monitor.
    Click {
        /// Normalized horizontal position.
        u: f64,
        /// Normalized vertical position.
        v: f64,
        /// Target monitor identifier.
        monitor: String,
        /// Which button to press.
        button: ClickButton,
        /// Single or double click.
        count: ClickCount,
    },
    /// Scroll at a normalized position on a monitor.
    Scroll {
        /// Normalized horizontal position.
        u: f64,
        /// Normalized vertical position.
        v: f64,
        /// Target monitor identifier.
        monitor: String,
        /// Horizontal scroll delta.
        dx: i32,
        /// Vertical scroll delta.
        dy: i32,
    },
    /// Type literal text.
    TypeText {
        /// The text to type.
        text: String,
    },
    /// Press a key chord such as `Ctrl+S`.
    PressKeys {
        /// The chord, `+`-joined alphanumeric tokens.
        chord: String,
    },
    /// Launch an application by its identifier.
    OpenApplication {
        /// Application identifier (e.g. a `.desktop` id).
        app_id: String,
    },
    /// Pause for a bounded interval.
    Wait {
        /// Milliseconds to wait, `100..=5000`.
        ms: u32,
    },
    /// Ask the user a question and wait for the answer.
    AskUser {
        /// The question to show.
        question: String,
    },
    /// Drag between normalized positions.
    Drag {
        /// Starting horizontal position.
        from_u: f64,
        /// Starting vertical position.
        from_v: f64,
        /// Ending horizontal position.
        to_u: f64,
        /// Ending vertical position.
        to_v: f64,
        /// Target monitor.
        monitor: String,
    },
    /// Find a visible element by description and click its centre, in
    /// one action: the screen is captured when the call runs, so the
    /// position is never stale.
    ClickOn {
        /// Element description.
        description: String,
        /// Which button to press.
        button: ClickButton,
        /// Single or double click.
        count: ClickCount,
    },
    /// List visible windows.
    ListWindows,
    /// Focus a previously enumerated window.
    FocusWindow {
        /// Platform window identifier.
        window_id: String,
    },
    /// Open a web link in the default browser.
    OpenUrl {
        /// HTTP or HTTPS URL.
        url: String,
    },
    /// Read clipboard text.
    ReadClipboard,
    /// Replace clipboard text.
    WriteClipboard {
        /// Literal clipboard text.
        text: String,
    },
    /// Save a fact in persistent memory.
    Remember {
        /// Fact to remember.
        fact: String,
    },
    /// Retrieve relevant facts from memory.
    Recall {
        /// Search query.
        query: String,
    },
    /// Find asset cards (kit parts) for a canvas drawing.
    CanvasAssets {
        /// What to draw, in words.
        query: String,
        /// Only cards for this canvas mode.
        #[serde(default)]
        mode: Option<CanvasMode>,
        /// Only cards from this domain, like `physics`.
        #[serde(default)]
        domain: Option<String>,
    },
    /// Draw shapes on a monitor for the user to see; `shapes: []` clears.
    Draw {
        /// Target monitor identifier.
        monitor: String,
        /// Shapes to draw, at most 12.
        shapes: Vec<Shape>,
        /// How long the drawing stays before fading, `500..=10000` ms.
        hold_ms: u32,
    },
    /// Add one element to the canvas window: a chunk of JavaScript that runs
    /// in a sandboxed page with no access to the app, files or network.
    Canvas {
        /// Whether the canvas is a three.js scene or a 2D sketch.
        mode: CanvasMode,
        /// Window title, at most 80 characters.
        title: String,
        /// Replace the canvas with this chunk.
        fresh: bool,
        /// Optional logical size for a fresh 2D board.
        #[serde(skip_serializing_if = "Option::is_none")]
        size: Option<CanvasSize>,
        /// JavaScript for this element, at most 4000 characters.
        code: String,
    },
    /// Open the canvas window with an empty stage, before the first part of a
    /// new scene is worked out. A canvas that is already open is left alone.
    OpenCanvas {
        /// Whether a three.js scene or a 2D sketch comes next.
        mode: CanvasMode,
        /// Title of the drawing, at most 80 characters.
        title: String,
        /// Optional logical size of a 2D board.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<CanvasSize>,
    },
    /// Declare the task finished.
    Done {
        /// Summary of what was accomplished.
        summary: String,
    },
    /// Start a background worker on a job that needs no screen.
    SpawnAgent {
        /// Short label the user sees on the worker's tab.
        name: String,
        /// Everything the worker needs to know to do the job.
        brief: String,
        /// The first task list, in order.
        #[serde(default)]
        tasks: Vec<String>,
        /// Granted folders the worker is limited to; empty means all.
        #[serde(default)]
        folders: Vec<String>,
    },
    /// List a folder inside the granted folders.
    ListDir {
        /// Folder path, relative to the first granted folder or absolute.
        path: String,
    },
    /// Read one page of a text file.
    ReadFile {
        /// File path.
        path: String,
        /// Character offset of the page; 0 when absent.
        #[serde(default)]
        offset: Option<u32>,
    },
    /// Find files by name and/or by text inside them.
    FindFiles {
        /// Folder to search under.
        root: String,
        /// Part of the file name.
        #[serde(default)]
        name: Option<String>,
        /// Text the file contains.
        #[serde(default)]
        text: Option<String>,
    },
    /// Write a text file, creating it or replacing it.
    WriteFile {
        /// File path.
        path: String,
        /// The whole new content.
        content: String,
    },
    /// Replace one exact passage of a text file.
    EditFile {
        /// File path.
        path: String,
        /// Text that occurs exactly once in the file.
        old: String,
        /// Its replacement.
        new: String,
    },
    /// Move or rename a file or folder.
    MovePath {
        /// Current path.
        from: String,
        /// New path; nothing may exist there.
        to: String,
    },
    /// Move a file or folder to the recycle bin.
    TrashPath {
        /// Path to trash.
        path: String,
    },
    /// Read one page of the text of a PDF, Word or Excel file.
    ReadDocument {
        /// Document path.
        path: String,
        /// Character offset of the page; 0 when absent.
        #[serde(default)]
        offset: Option<u32>,
    },
    /// Save Markdown as a Word or PDF document.
    SaveDocument {
        /// Document path.
        path: String,
        /// The document format.
        format: DocumentFormat,
        /// The content, as Markdown.
        markdown: String,
    },
    /// Search the web.
    WebSearch {
        /// What to search for.
        query: String,
    },
    /// Read one page of the text of a web page.
    FetchUrl {
        /// HTTP or HTTPS URL.
        url: String,
        /// Character offset of the page; 0 when absent.
        #[serde(default)]
        offset: Option<u32>,
    },
    /// Download a file from the web into a granted folder.
    DownloadFile {
        /// HTTP or HTTPS URL.
        url: String,
        /// Where to save it; nothing may exist there.
        path: String,
    },
    /// Send a running or finished worker a message.
    MessageAgent {
        /// The worker, as `w<N>`.
        id: WorkerId,
        /// What to tell it.
        text: String,
    },
    /// List the workers and what each is doing.
    ListAgents,
    /// Stop a worker.
    StopAgent {
        /// The worker, as `w<N>`.
        id: WorkerId,
    },
    /// A worker replaces its task list.
    SetTasks {
        /// The whole list, in order.
        tasks: Vec<TaskItem>,
    },
    /// A worker ends its job and hands back what it found.
    Report(WorkerReport),
    /// Search the controls of the front window.
    FindControl {
        /// Words from the control's name or kind.
        query: String,
    },
    /// List the controls inside one part of the front window.
    ShowPart {
        /// The part's number, like `#51`; the whole window in outline when absent.
        #[serde(default)]
        id: Option<String>,
    },
    /// Use one control of the front window without the mouse.
    UseControl {
        /// The control's number, like `#63`, or its visible name and kind.
        target: String,
        /// What to do to it.
        action: ControlAction,
        /// The new text for [`ControlAction::Fill`]; empty clears the field.
        #[serde(default)]
        text: Option<String>,
    },
    /// Wait until a control of the front window reaches a state.
    WaitFor {
        /// The control's number, like `#63`, or its visible name and kind.
        target: String,
        /// The state to wait for.
        state: ControlState,
        /// The text for [`ControlState::HasText`].
        #[serde(default)]
        text: Option<String>,
        /// Longest wait, `100..=10000` ms; the driver's default when absent.
        #[serde(default)]
        timeout_ms: Option<u32>,
    },
    /// Run one command from the fixed list in [`hamnava_platform::SystemCommand`].
    SystemCommand {
        /// The command's name.
        command: String,
        /// The settings page or the volume, for the commands that need one.
        #[serde(default)]
        value: Option<String>,
    },
}

/// What [`ToolCall::UseControl`] does to a control.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ControlAction {
    /// Press it, as a click would.
    Press,
    /// Replace its text.
    Fill,
    /// Switch it on or off.
    Toggle,
    /// Choose it.
    Select,
    /// Open it.
    Expand,
    /// Close it.
    Collapse,
    /// Give it the keyboard.
    Focus,
}

/// The state [`ToolCall::WaitFor`] waits for.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ControlState {
    /// It is there.
    Appears,
    /// It is not there any more.
    Gone,
    /// It can be used.
    Enabled,
    /// It is ticked or chosen.
    Checked,
    /// It is not ticked or chosen.
    Unchecked,
    /// It holds the given text.
    HasText,
}

/// The format [`ToolCall::SaveDocument`] writes.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DocumentFormat {
    /// A Word document.
    Docx,
    /// A PDF.
    Pdf,
}

/// Mouse button for [`ToolCall::Click`].
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ClickButton {
    /// Primary button.
    Left,
    /// Secondary button.
    Right,
    /// Middle button.
    Middle,
}

/// Click multiplicity for [`ToolCall::Click`].
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum ClickCount {
    /// Single click.
    #[serde(rename = "1")]
    One,
    /// Double click.
    #[serde(rename = "2")]
    Two,
}

/// What the canvas window renders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CanvasMode {
    /// A three.js scene.
    #[serde(rename = "3d")]
    ThreeD,
    /// A 2D sketch.
    #[serde(rename = "2d")]
    TwoD,
}

/// Logical board size for a 2D visual.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CanvasSize {
    /// 1280 by 720 logical pixels.
    Wide,
    /// 1600 by 900 logical pixels: the wide shape with more room, for busy diagrams.
    Large,
    /// 1080 by 1080 logical pixels.
    Square,
    /// 810 by 1440 logical pixels.
    Tall,
}

impl CanvasSize {
    /// The board's logical width and height in pixels.
    ///
    /// # Examples
    ///
    /// ```
    /// use hamnava_agent::CanvasSize;
    /// assert_eq!(CanvasSize::Large.dimensions(), (1600, 900));
    /// ```
    #[must_use]
    pub const fn dimensions(self) -> (u32, u32) {
        match self {
            Self::Wide => (1280, 720),
            Self::Large => (1600, 900),
            Self::Square => (1080, 1080),
            Self::Tall => (810, 1440),
        }
    }
}

/// A normalized point on a monitor: `u`, `v` are 0–1 fractions of width and height.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DrawPoint {
    /// Horizontal fraction.
    pub u: f64,
    /// Vertical fraction.
    pub v: f64,
}

/// What a drawn shape is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShapeKind {
    /// From the first point to the last.
    Arrow,
    /// Ellipse inside the box spanned by the first two points.
    Circle,
    /// Rectangle spanned by the first two points.
    Box,
    /// Smooth line through every point.
    Path,
    /// `text` at the first point.
    Label,
    /// A pointer at the first point, `text` as its optional caption.
    Point,
    /// A display-only click indication at a single point; never injects input.
    Click,
    /// Disconnected underlines, one stroke per pair of endpoints.
    Underline,
    /// Dims the rest of the screen around the area spanned by the first two points.
    Spotlight,
}

/// Longest description a drawn shape may target.
const MAX_TARGET_LEN: usize = 200;

/// One shape the agent draws.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shape {
    /// The shape's kind.
    pub kind: ShapeKind,
    /// Its points, meaning depends on `kind`.
    pub points: Vec<DrawPoint>,
    /// Label text; empty for other kinds.
    pub text: String,
    /// A visible element to draw at ("Extensions button"). Hamnava finds it
    /// on screen and places the shape there, replacing guessed points.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target: String,
}

impl Shape {
    fn check(&self) -> Result<(), String> {
        if self.target.chars().count() > MAX_TARGET_LEN {
            return Err(format!(
                "draw target must be at most {MAX_TARGET_LEN} characters"
            ));
        }
        let targeted = !self.target.trim().is_empty();
        let needed = match self.kind {
            ShapeKind::Label | ShapeKind::Point | ShapeKind::Click => 1,
            ShapeKind::Arrow
            | ShapeKind::Circle
            | ShapeKind::Box
            | ShapeKind::Path
            | ShapeKind::Underline
            | ShapeKind::Spotlight => 2,
        };
        // A targeted shape is placed by Hamnava; its points are only a hint.
        let needed = if targeted { 0 } else { needed };
        if self.points.len() < needed || self.points.len() > MAX_DRAW_POINTS {
            return Err(format!(
                "{:?} needs {needed}..={MAX_DRAW_POINTS} points",
                self.kind
            ));
        }
        if !targeted
            && ((self.kind == ShapeKind::Click && self.points.len() != 1)
                || (self.kind == ShapeKind::Underline && self.points.len() % 2 != 0))
        {
            return Err("click needs one point; underline needs complete endpoint pairs".into());
        }
        if self
            .points
            .iter()
            .any(|p| !(0.0..=1.0).contains(&p.u) || !(0.0..=1.0).contains(&p.v))
        {
            return Err("draw points must be finite 0-1 fractions".into());
        }
        if self.text.chars().count() > MAX_DRAW_TEXT_LEN {
            return Err(format!(
                "draw text must be at most {MAX_DRAW_TEXT_LEN} characters"
            ));
        }
        if self.kind == ShapeKind::Label && self.text.trim().is_empty() {
            return Err("label text must not be blank".into());
        }
        Ok(())
    }
}

/// Matches a chord like `Ctrl+Alt+Delete` or `Cmd+Shift+Q`: one or more
/// modifier/key tokens joined by `+`, each token alphanumeric or a known
/// modifier name, no leading/trailing `+`, no whitespace.
fn is_valid_chord(chord: &str) -> bool {
    if chord.is_empty() || chord.starts_with('+') || chord.ends_with('+') {
        return false;
    }
    chord
        .split('+')
        .all(|tok| !tok.is_empty() && tok.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// Refuses a canvas call whose code is a whole scene, and says how to send it in parts.
/// Refuses a board size for a 3D canvas.
fn check_canvas(call: &ToolCall) -> Result<(), AgentError> {
    if let ToolCall::OpenCanvas {
        mode: CanvasMode::ThreeD,
        size: Some(_),
        ..
    } = call
    {
        return Err(AgentError::InvalidToolCall(
            "canvas size is only for a 2d board".into(),
        ));
    }
    let ToolCall::Canvas { code, fresh, .. } = call else {
        return Ok(());
    };
    let actual = code.chars().count();
    if actual > MAX_CANVAS_CODE_LEN {
        // An addition to an open scene must never be told to start the scene again.
        let how = if *fresh {
            "Send the scene as several smaller calls in one reply: the first with fresh true, \
             each next one with fresh false"
        } else {
            "Send this addition as several smaller calls in one reply, all with fresh false"
        };
        return Err(AgentError::OutOfBounds(format!(
            "canvas code is {actual} characters; one call takes at most {MAX_CANVAS_CODE_LEN}. \
             {how}"
        )));
    }
    Ok(())
}

/// Fails with [`AgentError::TextTooLong`] when `text` is longer than `max` characters.
fn cap_text(text: &str, max: usize) -> Result<(), AgentError> {
    let actual = text.chars().count();
    if actual > max {
        return Err(AgentError::TextTooLong { max, actual });
    }
    Ok(())
}

/// Fails with [`AgentError::OutOfBounds`] when a list holds more than `max` items.
fn cap_count(what: &str, len: usize, max: usize) -> Result<(), AgentError> {
    if len > max {
        return Err(AgentError::OutOfBounds(format!(
            "{what} takes at most {max} items, got {len}"
        )));
    }
    Ok(())
}

/// Fails with [`AgentError::OutOfBounds`] when a required text is blank.
fn require_text(what: &str, text: &str) -> Result<(), AgentError> {
    if text.trim().is_empty() {
        return Err(AgentError::OutOfBounds(format!("{what} must not be empty")));
    }
    Ok(())
}

/// Enforces the size caps on the teamwork tools.
fn check_teamwork(call: &ToolCall) -> Result<(), AgentError> {
    match call {
        ToolCall::SpawnAgent {
            name,
            brief,
            tasks,
            folders,
        } => {
            require_text("spawn_agent.name", name)?;
            cap_text(name, MAX_WORKER_NAME)?;
            require_text("spawn_agent.brief", brief)?;
            cap_text(brief, MAX_BRIEF)?;
            cap_count("spawn_agent.tasks", tasks.len(), MAX_TASKS)?;
            cap_count("spawn_agent.folders", folders.len(), MAX_TASKS)?;
            folders
                .iter()
                .try_for_each(|folder| cap_text(folder, MAX_PATH_LEN))?;
            tasks
                .iter()
                .try_for_each(|task| cap_text(task, MAX_TASK_TEXT))
        }
        ToolCall::MessageAgent { text, .. } => {
            require_text("message_agent.text", text)?;
            cap_text(text, MAX_MESSAGE)
        }
        ToolCall::SetTasks { tasks } => {
            cap_count("set_tasks.tasks", tasks.len(), MAX_TASKS)?;
            tasks
                .iter()
                .try_for_each(|task| cap_text(&task.text, MAX_TASK_TEXT))
        }
        ToolCall::Report(report) => {
            cap_text(&report.summary, MAX_SUMMARY)?;
            cap_count("report.artifacts", report.artifacts.len(), MAX_ARTIFACTS)?;
            cap_count(
                "report.open_points",
                report.open_points.len(),
                MAX_OPEN_POINTS,
            )?;
            report
                .artifacts
                .iter()
                .chain(&report.open_points)
                .try_for_each(|text| cap_text(text, MAX_OPEN_POINT))
        }
        _ => Ok(()),
    }
}

/// Providers send `"input": {}` for a tool with no parameters, but a unit
/// variant only parses from an absent or null `input`. `show_part` is the
/// reverse: its only field is optional, and it parses from an empty object.
/// The fields of `system_command` are turned into text, so that a number is
/// a volume and anything wrong gets an error the model can plan again on.
fn normalize_input(raw: &mut serde_json::Value) {
    let Some(obj) = raw.as_object_mut() else {
        return;
    };
    let name = obj.get("name").and_then(serde_json::Value::as_str);
    let is_system = name == Some("system_command");
    let needs_object = is_system || name == Some("show_part");
    let input = obj.get("input");
    if needs_object {
        if input.map_or(true, serde_json::Value::is_null) {
            obj.insert("input".into(), serde_json::json!({}));
        }
        let fields = obj
            .get_mut("input")
            .and_then(serde_json::Value::as_object_mut);
        if let Some(fields) = fields.filter(|_| is_system) {
            fields.entry("command").or_insert_with(|| "".into());
            for field in ["command", "value"] {
                if let Some(value) = fields.get_mut(field) {
                    let left_out = field == "value" && value.is_null();
                    if !left_out && !value.is_string() {
                        *value = value.to_string().into();
                    }
                }
            }
        }
    } else if input
        .and_then(serde_json::Value::as_object)
        .is_some_and(serde_json::Map::is_empty)
    {
        obj.remove("input");
    }
}

/// Providers often send an empty string for an optional field they leave out.
fn drop_blank(field: &mut Option<String>) {
    if field.as_ref().is_some_and(|text| text.trim().is_empty()) {
        *field = None;
    }
}

/// Treats blank optional fields of the control tools as absent, then
/// enforces their limits. The errors are ones the model can plan again on.
fn check_controls(call: &mut ToolCall) -> Result<(), AgentError> {
    let required = |what: &str, text: &str| {
        require_text(what, text)?;
        cap_text(text, MAX_CONTROL_TARGET_LEN)
    };
    match call {
        ToolCall::FindControl { query } => required("find_control.query", query),
        ToolCall::ShowPart { id } => {
            drop_blank(id);
            id.as_ref()
                .map_or(Ok(()), |id| cap_text(id, MAX_CONTROL_TARGET_LEN))
        }
        ToolCall::UseControl {
            target,
            action,
            text,
        } => {
            required("use_control.target", target)?;
            if *action != ControlAction::Fill {
                drop_blank(text);
            }
            match text {
                Some(text) if *action == ControlAction::Fill => cap_text(text, MAX_FILL_LEN),
                Some(_) => Err(AgentError::OutOfBounds(
                    "use_control.text is only for the action fill".into(),
                )),
                None if *action == ControlAction::Fill => Err(AgentError::OutOfBounds(
                    "use_control with the action fill needs text; an empty text clears the field"
                        .into(),
                )),
                None => Ok(()),
            }
        }
        ToolCall::WaitFor {
            target,
            state,
            text,
            timeout_ms,
        } => {
            required("wait_for.target", target)?;
            drop_blank(text);
            match text {
                Some(text) => cap_text(text, MAX_FILL_LEN)?,
                None if *state == ControlState::HasText => {
                    return Err(AgentError::OutOfBounds(
                        "wait_for with the state has_text needs text".into(),
                    ));
                }
                None => {}
            }
            match timeout_ms {
                Some(ms) if !(MIN_WAIT_FOR_MS..=MAX_WAIT_FOR_MS).contains(ms) => {
                    Err(AgentError::OutOfBounds(format!(
                        "wait_for.timeout_ms must be {MIN_WAIT_FOR_MS} to {MAX_WAIT_FOR_MS}, got {ms}"
                    )))
                }
                _ => Ok(()),
            }
        }
        ToolCall::SystemCommand { command, value } => {
            drop_blank(value);
            hamnava_platform::SystemCommand::parse(command, value.as_deref())
                .map(|_| ())
                .map_err(AgentError::OutOfBounds)
        }
        _ => Ok(()),
    }
}

/// Enforces the size caps on the file, document and web tools.
fn check_files_and_web(call: &ToolCall) -> Result<(), AgentError> {
    let (paths, bodies, query, url): (
        Vec<&String>,
        Vec<&String>,
        Option<&String>,
        Option<&String>,
    ) = match call {
        ToolCall::ListDir { path }
        | ToolCall::ReadFile { path, .. }
        | ToolCall::TrashPath { path }
        | ToolCall::ReadDocument { path, .. } => (vec![path], vec![], None, None),
        ToolCall::FindFiles { root, .. } => (vec![root], vec![], None, None),
        ToolCall::WriteFile { path, content } => (vec![path], vec![content], None, None),
        ToolCall::EditFile { path, old, new } => (vec![path], vec![old, new], None, None),
        ToolCall::MovePath { from, to } => (vec![from, to], vec![], None, None),
        ToolCall::SaveDocument { path, markdown, .. } => (vec![path], vec![markdown], None, None),
        ToolCall::WebSearch { query } => (vec![], vec![], Some(query), None),
        ToolCall::FetchUrl { url, .. } => (vec![], vec![], None, Some(url)),
        ToolCall::DownloadFile { url, path } => (vec![path], vec![], None, Some(url)),
        _ => return Ok(()),
    };
    for path in paths {
        require_text("path", path)?;
        cap_text(path, MAX_PATH_LEN)?;
    }
    for body in bodies {
        cap_text(body, MAX_BODY_LEN)?;
    }
    if let ToolCall::FindFiles { name, text, .. } = call {
        for needle in [name, text].into_iter().flatten() {
            cap_text(needle, MAX_QUERY_LEN)?;
        }
    } else if let Some(query) = query {
        require_text("web_search.query", query)?;
        cap_text(query, MAX_QUERY_LEN)?;
    }
    if let Some(url) = url {
        cap_text(url, MAX_URL_LEN)?;
        if !url::Url::parse(url).is_ok_and(|url| matches!(url.scheme(), "http" | "https")) {
            return Err(AgentError::InvalidToolCall(
                "only http and https addresses can be fetched".into(),
            ));
        }
    }
    Ok(())
}

impl ToolCall {
    /// Parses and validates a raw `{name, input}` JSON value from a
    /// provider's tool-call payload.
    ///
    /// # Errors
    /// Returns [`AgentError::InvalidToolCall`] if the shape does not match
    /// the closed schema, [`AgentError::TextTooLong`] if a text field
    /// (e.g. `remember.fact`) exceeds its cap, or [`AgentError::ChordFormat`] if
    /// `press_keys.chord` is malformed. `wait.ms` outside `100..=5000` is
    /// also rejected as [`AgentError::InvalidToolCall`].
    pub fn from_json(mut raw: serde_json::Value) -> Result<Self, AgentError> {
        if raw
            .get("name")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|name| name == "mcp" || name.starts_with("mcp__"))
        {
            return Err(AgentError::InvalidToolCall("unknown tool".into()));
        }
        normalize_input(&mut raw);
        let mut call: Self =
            serde_json::from_value(raw).map_err(|e| AgentError::InvalidToolCall(e.to_string()))?;
        let text = match &call {
            Self::WriteClipboard { text } => Some((text, 5000)),
            Self::Remember { fact } => Some((fact, 500)),
            Self::Recall { query } | Self::CanvasAssets { query, .. } => Some((query, 200)),
            Self::ClickOn { description, .. } => Some((description, 200)),
            Self::AskUser { question } => Some((question, 300)),
            Self::OpenUrl { url } => Some((url, 2048)),
            _ => None,
        };
        if let Some((text, max)) = text {
            let actual = text.chars().count();
            if actual > max {
                return Err(AgentError::TextTooLong { max, actual });
            }
        }
        check_canvas(&call)?;
        check_teamwork(&call)?;
        check_files_and_web(&call)?;
        check_controls(&mut call)?;
        let positions = match &call {
            Self::MovePointer { u, v, .. }
            | Self::Click { u, v, .. }
            | Self::Scroll { u, v, .. } => vec![*u, *v],
            Self::Drag {
                from_u,
                from_v,
                to_u,
                to_v,
                ..
            } => vec![*from_u, *from_v, *to_u, *to_v],
            _ => Vec::new(),
        };
        if positions
            .iter()
            .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
        {
            return Err(AgentError::InvalidToolCall(
                "coordinates must be finite and normalized".into(),
            ));
        }
        if let Self::OpenUrl { url } = &call {
            if !url::Url::parse(url).is_ok_and(|url| matches!(url.scheme(), "http" | "https")) {
                return Err(AgentError::InvalidToolCall(
                    "only http and https links can be opened".into(),
                ));
            }
        }
        match &call {
            Self::PressKeys { chord } if !is_valid_chord(chord) => {
                Err(AgentError::ChordFormat(chord.clone()))
            }
            Self::Wait { ms } if !(MIN_WAIT_MS..=MAX_WAIT_MS).contains(ms) => Err(
                AgentError::InvalidToolCall(format!("wait.ms {ms} out of range")),
            ),
            Self::Canvas {
                mode,
                fresh,
                size: Some(_),
                ..
            } if *mode != CanvasMode::TwoD || !fresh => Err(AgentError::InvalidToolCall(
                "canvas size is only for a fresh 2d board".into(),
            )),
            Self::Canvas { title, .. } | Self::OpenCanvas { title, .. }
                if title.chars().count() > MAX_CANVAS_TITLE_LEN =>
            {
                Err(AgentError::InvalidToolCall(format!(
                    "canvas title must be at most {MAX_CANVAS_TITLE_LEN} characters"
                )))
            }
            Self::Draw { shapes, .. } if shapes.len() > MAX_DRAW_SHAPES => Err(
                AgentError::InvalidToolCall(format!("draw takes at most {MAX_DRAW_SHAPES} shapes")),
            ),
            Self::Draw { hold_ms, .. } if !(MIN_HOLD_MS..=MAX_HOLD_MS).contains(hold_ms) => Err(
                AgentError::InvalidToolCall(format!("draw.hold_ms {hold_ms} out of range")),
            ),
            Self::Draw { shapes, .. } => match shapes.iter().try_for_each(Shape::check) {
                Ok(()) => Ok(call),
                Err(reason) => Err(AgentError::InvalidToolCall(reason)),
            },
            _ => Ok(call),
        }
    }

    /// Parses a tool call against the enabled external-tool registry.
    ///
    /// # Errors
    /// Returns an error for unknown names or arguments that are not objects ≤16 KiB.
    pub fn from_json_with(
        raw: serde_json::Value,
        registry: &crate::schema::McpToolRegistry,
    ) -> Result<Self, AgentError> {
        if let Some(name) = raw
            .get("name")
            .and_then(serde_json::Value::as_str)
            .filter(|name| name.starts_with("mcp__"))
        {
            let (server, tool) = registry
                .resolve(name)
                .ok_or_else(|| AgentError::InvalidToolCall("unknown tool".into()))?;
            let arguments = raw.get("input").cloned().unwrap_or(serde_json::Value::Null);
            if !arguments.is_object()
                || serde_json::to_vec(&arguments).map_or(true, |bytes| bytes.len() > 16_384)
            {
                return Err(AgentError::InvalidToolCall(
                    "MCP arguments must be an object no larger than 16 KiB".into(),
                ));
            }
            return Ok(Self::Mcp {
                server: server.into(),
                tool: tool.into(),
                arguments,
            });
        }
        Self::from_json(raw)
    }

    /// The tool's name as it appears in `policy.toml` (`match.tool`).
    #[must_use]
    pub fn name(&self) -> std::borrow::Cow<'_, str> {
        if let Self::Mcp { server, tool, .. } = self {
            return format!("mcp__{server}__{tool}").into();
        }
        let name = match self {
            Self::Mcp { .. } => "mcp",
            Self::Observe => "observe",
            Self::MovePointer { .. } => "move_pointer",
            Self::Click { .. } => "click",
            Self::Scroll { .. } => "scroll",
            Self::TypeText { .. } => "type_text",
            Self::PressKeys { .. } => "press_keys",
            Self::OpenApplication { .. } => "open_application",
            Self::Wait { .. } => "wait",
            Self::AskUser { .. } => "ask_user",
            Self::Done { .. } => "done",
            Self::Draw { .. } => "draw",
            Self::Canvas { .. } => "canvas",
            Self::Drag { .. } => "drag",
            Self::ClickOn { .. } => "click_on",
            Self::ListWindows => "list_windows",
            Self::FocusWindow { .. } => "focus_window",
            Self::OpenUrl { .. } => "open_url",
            Self::ReadClipboard => "read_clipboard",
            Self::WriteClipboard { .. } => "write_clipboard",
            Self::Remember { .. } => "remember",
            Self::Recall { .. } => "recall",
            Self::OpenCanvas { .. } => "open_canvas",
            Self::CanvasAssets { .. } => "canvas_assets",
            Self::SpawnAgent { .. } => "spawn_agent",
            Self::MessageAgent { .. } => "message_agent",
            Self::ListAgents => "list_agents",
            Self::StopAgent { .. } => "stop_agent",
            Self::SetTasks { .. } => "set_tasks",
            Self::Report(_) => "report",
            Self::ListDir { .. } => "list_dir",
            Self::ReadFile { .. } => "read_file",
            Self::FindFiles { .. } => "find_files",
            Self::WriteFile { .. } => "write_file",
            Self::EditFile { .. } => "edit_file",
            Self::MovePath { .. } => "move_path",
            Self::TrashPath { .. } => "trash_path",
            Self::ReadDocument { .. } => "read_document",
            Self::SaveDocument { .. } => "save_document",
            Self::WebSearch { .. } => "web_search",
            Self::FetchUrl { .. } => "fetch_url",
            Self::DownloadFile { .. } => "download_file",
            Self::FindControl { .. } => "find_control",
            Self::ShowPart { .. } => "show_part",
            Self::UseControl { .. } => "use_control",
            Self::WaitFor { .. } => "wait_for",
            Self::SystemCommand { .. } => "system_command",
        };
        name.into()
    }

    /// Whether a user moving the pointer or typing could misdirect this
    /// call: pointer and keyboard input. Launching an app, opening a link,
    /// focusing a window or writing the clipboard cannot be.
    #[must_use]
    pub const fn needs_pointer_watch(&self) -> bool {
        self.is_state_changing()
            && !matches!(
                self,
                Self::OpenApplication { .. }
                    | Self::OpenUrl { .. }
                    | Self::FocusWindow { .. }
                    | Self::WriteClipboard { .. }
                    | Self::Remember { .. }
                    | Self::WriteFile { .. }
                    | Self::EditFile { .. }
                    | Self::MovePath { .. }
                    | Self::TrashPath { .. }
                    | Self::SaveDocument { .. }
                    | Self::DownloadFile { .. }
            )
    }

    /// True for tools that change desktop state — used by the interrupt
    /// monitor's downgrade path (§9.4) and the proptest invariant.
    #[must_use]
    pub const fn is_state_changing(&self) -> bool {
        matches!(
            self,
            Self::Mcp { .. }
                | Self::Click { .. }
                | Self::ClickOn { .. }
                | Self::TypeText { .. }
                | Self::PressKeys { .. }
                | Self::Scroll { .. }
                | Self::OpenApplication { .. }
                | Self::Drag { .. }
                | Self::FocusWindow { .. }
                | Self::OpenUrl { .. }
                | Self::WriteClipboard { .. }
                | Self::Remember { .. }
                | Self::WriteFile { .. }
                | Self::EditFile { .. }
                | Self::MovePath { .. }
                | Self::TrashPath { .. }
                | Self::SaveDocument { .. }
                | Self::DownloadFile { .. }
                | Self::UseControl { .. }
                | Self::SystemCommand { .. }
        )
    }

    /// True for the file, document and web tools.
    #[must_use]
    pub const fn is_file_or_web(&self) -> bool {
        matches!(
            self,
            Self::ListDir { .. }
                | Self::ReadFile { .. }
                | Self::FindFiles { .. }
                | Self::WriteFile { .. }
                | Self::EditFile { .. }
                | Self::MovePath { .. }
                | Self::TrashPath { .. }
                | Self::ReadDocument { .. }
                | Self::SaveDocument { .. }
                | Self::WebSearch { .. }
                | Self::FetchUrl { .. }
                | Self::DownloadFile { .. }
        )
    }

    /// The path a file-changing call writes to, for the policy facts
    /// "does it exist" and "did this run create it".
    #[must_use]
    pub fn target_path(&self) -> Option<&str> {
        match self {
            Self::WriteFile { path, .. }
            | Self::EditFile { path, .. }
            | Self::TrashPath { path }
            | Self::SaveDocument { path, .. }
            | Self::DownloadFile { path, .. } => Some(path),
            Self::MovePath { from, .. } => Some(from),
            _ => None,
        }
    }

    /// The web address a call opens or fetches, for the known-URL rule.
    #[must_use]
    pub fn web_address(&self) -> Option<&str> {
        match self {
            Self::OpenUrl { url } | Self::FetchUrl { url, .. } | Self::DownloadFile { url, .. } => {
                Some(url)
            }
            _ => None,
        }
    }

    /// True for tools whose effect shows on screen, so the next plan
    /// should see the screen afresh. `wait` and `wait_for` count: the screen
    /// may have changed while they ran.
    #[must_use]
    pub const fn changes_screen(&self) -> bool {
        matches!(
            self,
            Self::MovePointer { .. }
                | Self::Click { .. }
                | Self::ClickOn { .. }
                | Self::TypeText { .. }
                | Self::PressKeys { .. }
                | Self::Scroll { .. }
                | Self::OpenApplication { .. }
                | Self::Drag { .. }
                | Self::FocusWindow { .. }
                | Self::OpenUrl { .. }
                | Self::Wait { .. }
                | Self::UseControl { .. }
                | Self::WaitFor { .. }
                | Self::SystemCommand { .. }
        )
    }

    /// True for built-in computer-use tools, which need the session's one-time
    /// permission. Looking, pointing, drawing and memory reads never do; MCP
    /// tools have their own per-tool approvals.
    #[must_use]
    pub const fn controls_computer(&self) -> bool {
        !matches!(
            self,
            Self::Mcp { .. }
                | Self::Observe
                | Self::Wait { .. }
                | Self::ListWindows
                | Self::Recall { .. }
                | Self::Remember { .. }
                | Self::Draw { .. }
                | Self::Canvas { .. }
                | Self::OpenCanvas { .. }
                | Self::CanvasAssets { .. }
                | Self::AskUser { .. }
                | Self::Done { .. }
                | Self::SpawnAgent { .. }
                | Self::MessageAgent { .. }
                | Self::ListAgents
                | Self::StopAgent { .. }
                | Self::SetTasks { .. }
                | Self::Report(_)
                | Self::ListDir { .. }
                | Self::ReadFile { .. }
                | Self::FindFiles { .. }
                | Self::WriteFile { .. }
                | Self::EditFile { .. }
                | Self::MovePath { .. }
                | Self::TrashPath { .. }
                | Self::ReadDocument { .. }
                | Self::SaveDocument { .. }
                | Self::WebSearch { .. }
                | Self::FetchUrl { .. }
                | Self::DownloadFile { .. }
                | Self::FindControl { .. }
                | Self::ShowPart { .. }
                | Self::WaitFor { .. }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::teamwork::{ReportStatus, WorkerId, WorkerReport};
    use serde_json::json;

    mod controls;
    mod stage2_tools;

    #[test]
    fn teamwork_calls_parse_and_enforce_their_caps() {
        let ok = ToolCall::from_json(json!({"name":"spawn_agent","input":
            {"name":"Essay","brief":"Write 800 words on tidal power","tasks":["outline","draft"]}}))
        .unwrap();
        assert_eq!(
            ok,
            ToolCall::SpawnAgent {
                name: "Essay".into(),
                brief: "Write 800 words on tidal power".into(),
                tasks: vec!["outline".into(), "draft".into()],
                folders: Vec::new(),
            }
        );
        assert!(ToolCall::from_json(json!({"name":"spawn_agent","input":
            {"name":"n","brief":"x".repeat(4001),"tasks":[]}}))
        .is_err());
        assert!(ToolCall::from_json(json!({"name":"spawn_agent","input":
            {"name":"n".repeat(41),"brief":"b","tasks":[]}}))
        .is_err());
        assert_eq!(
            ToolCall::from_json(json!({"name":"message_agent","input":{"id":"w2","text":"hi"}}))
                .unwrap(),
            ToolCall::MessageAgent {
                id: WorkerId(2),
                text: "hi".into()
            }
        );
        assert!(ToolCall::from_json(
            json!({"name":"message_agent","input":{"id":"w2","text":"x".repeat(2001)}})
        )
        .is_err());
        assert_eq!(
            ToolCall::from_json(json!({"name":"list_agents","input":{}})).unwrap(),
            ToolCall::ListAgents
        );
        assert_eq!(
            ToolCall::from_json(json!({"name":"stop_agent","input":{"id":"w5"}})).unwrap(),
            ToolCall::StopAgent { id: WorkerId(5) }
        );
        let twelve: Vec<_> = (0..12)
            .map(|i| json!({"text":format!("t{i}"),"done":false}))
            .collect();
        assert!(ToolCall::from_json(json!({"name":"set_tasks","input":{"tasks":twelve}})).is_ok());
        let thirteen: Vec<_> = (0..13)
            .map(|i| json!({"text":format!("t{i}"),"done":false}))
            .collect();
        assert!(
            ToolCall::from_json(json!({"name":"set_tasks","input":{"tasks":thirteen}})).is_err()
        );
        assert!(ToolCall::from_json(json!({"name":"set_tasks","input":
            {"tasks":[{"text":"x".repeat(121),"done":false}]}}))
        .is_err());
        assert!(ToolCall::from_json(json!({"name":"report","input":
            {"status":"done","summary":"s".repeat(2001),"artifacts":[],"open_points":[]}}))
        .is_err());
    }

    #[test]
    fn a_report_round_trips_and_names_itself() {
        let raw = json!({"name":"report","input":{"status":"needs_input",
            "summary":"Need the recipient","artifacts":[],"open_points":["Who is Sam?"]}});
        let call = ToolCall::from_json(raw).unwrap();
        assert_eq!(call.name(), "report");
        assert_eq!(
            call,
            ToolCall::Report(WorkerReport {
                status: ReportStatus::NeedsInput,
                summary: "Need the recipient".into(),
                artifacts: vec![],
                open_points: vec!["Who is Sam?".into()],
            })
        );
    }

    fn draw(shapes: serde_json::Value, hold_ms: u32) -> Result<ToolCall, AgentError> {
        let mut raw = json!({"name":"draw","input":{"monitor":"0","hold_ms":hold_ms}});
        raw["input"]["shapes"] = shapes;
        ToolCall::from_json(raw)
    }

    #[test]
    fn draw_parses_every_shape_kind() {
        let call = draw(json!([
            {"kind":"arrow","points":[{"u":0.1,"v":0.1},{"u":0.5,"v":0.5}],"text":""},
            {"kind":"circle","points":[{"u":0.4,"v":0.4},{"u":0.6,"v":0.6}],"text":""},
            {"kind":"box","points":[{"u":0.0,"v":0.0},{"u":1.0,"v":1.0}],"text":""},
            {"kind":"path","points":[{"u":0.1,"v":0.2},{"u":0.2,"v":0.3},{"u":0.3,"v":0.2}],"text":""},
            {"kind":"label","points":[{"u":0.5,"v":0.5}],"text":"Click here"}
        ]), 3000).unwrap();
        assert!(
            matches!(call, ToolCall::Draw { ref shapes, hold_ms: 3000, .. } if shapes.len() == 5)
        );
    }

    #[test]
    fn display_click_and_wrapped_underlines_are_validated() {
        let p = json!({"u":0.25,"v":0.75});
        assert!(draw(json!([{"kind":"click","points":[p],"text":"Save"}]), 1000).is_ok());
        assert!(draw(json!([{"kind":"click","points":[p,p],"text":""}]), 1000).is_err());
        for count in [2, 4, 64] {
            assert!(draw(
                json!([{"kind":"underline","points":vec![p.clone(); count],"text":""}]),
                1000
            )
            .is_ok());
        }
        for count in [0, 1, 3, 65, 66] {
            assert!(draw(
                json!([{"kind":"underline","points":vec![p.clone(); count],"text":""}]),
                1000
            )
            .is_err());
        }
        let schema = crate::schema::builtin_schemas()
            .into_iter()
            .find(|s| s.name == "draw")
            .unwrap();
        let kinds =
            &schema.input_schema["properties"]["shapes"]["items"]["properties"]["kind"]["enum"];
        assert!(kinds.as_array().unwrap().contains(&json!("click")));
        assert!(kinds.as_array().unwrap().contains(&json!("underline")));
        assert!(kinds.as_array().unwrap().contains(&json!("spotlight")));
    }

    #[test]
    fn spotlights_need_two_corners_unless_targeted() {
        let p = json!({"u":0.25,"v":0.75});
        assert!(draw(
            json!([{"kind":"spotlight","points":[p,p],"text":"Save"}]),
            1000
        )
        .is_ok());
        assert!(draw(json!([{"kind":"spotlight","points":[p],"text":""}]), 1000).is_err());
        assert!(draw(
            json!([{"kind":"spotlight","points":[],"text":"","target":"Save button"}]),
            1000
        )
        .is_ok());
    }

    #[test]
    fn empty_shapes_clear_the_drawing() {
        assert!(draw(json!([]), 500).is_ok());
    }

    #[test]
    fn draw_limits_are_enforced() {
        let p = json!({"u":0.5,"v":0.5});
        let arrow = json!({"kind":"arrow","points":[p, p],"text":""});
        assert!(
            draw(json!(vec![arrow.clone(); 13]), 1000).is_err(),
            "too many shapes"
        );
        assert!(
            draw(
                json!([{"kind":"path","points":vec![p.clone(); 65],"text":""}]),
                1000
            )
            .is_err(),
            "too many points"
        );
        assert!(
            draw(json!([{"kind":"arrow","points":[p],"text":""}]), 1000).is_err(),
            "arrow needs two points"
        );
        assert!(
            draw(json!([{"kind":"label","points":[p],"text":""}]), 1000).is_err(),
            "label needs text"
        );
        assert!(
            draw(
                json!([{"kind":"label","points":[p],"text":"x".repeat(81)}]),
                1000
            )
            .is_err(),
            "label too long"
        );
        assert!(draw(json!([arrow]), 499).is_err(), "hold too short");
        assert!(draw(json!([arrow]), 10_001).is_err(), "hold too long");
    }

    #[test]
    fn non_finite_or_out_of_range_points_are_rejected() {
        assert!(draw(
            json!([{"kind":"label","points":[{"u":1.2,"v":0.5}],"text":"x"}]),
            1000
        )
        .is_err());
        assert!(draw(
            json!([{"kind":"label","points":[{"u":-0.1,"v":0.5}],"text":"x"}]),
            1000
        )
        .is_err());
    }

    #[test]
    fn draw_bounds_text_for_every_shape_kind() {
        for kind in ["arrow", "circle", "box", "path", "label"] {
            let shape = |text: String| {
                json!({
                    "kind": kind,
                    "points": [{"u":0.0,"v":0.0},{"u":1.0,"v":1.0}],
                    "text": text,
                })
            };
            assert!(draw(json!([shape("界".repeat(80))]), 500).is_ok(), "{kind}");
            assert!(
                draw(json!([shape("界".repeat(81))]), 500).is_err(),
                "{kind}"
            );
        }
    }

    proptest::proptest! {
        #[test]
        fn draw_rejects_oversized_non_label_text(
            kind in proptest::sample::select(vec!["arrow", "circle", "box", "path"]),
            chars in proptest::collection::vec(proptest::char::any(), 81..160)
        ) {
            let text: String = chars.into_iter().collect();
            let result = draw(json!([{
                "kind":kind,
                "points":[{"u":0.0,"v":0.0},{"u":1.0,"v":1.0}],
                "text":text,
            }]), 500);
            proptest::prop_assert!(result.is_err());
        }
    }

    #[test]
    fn computer_use_covers_input_but_not_looking_drawing_or_memory() {
        let drag = ToolCall::Drag {
            from_u: 0.1,
            from_v: 0.1,
            to_u: 0.5,
            to_v: 0.5,
            monitor: "0".into(),
        };
        assert!(drag.controls_computer());
        assert!(ToolCall::TypeText { text: "hi".into() }.controls_computer());
        assert!(!ToolCall::Observe.controls_computer());
        assert!(!ToolCall::Remember {
            fact: "likes tea".into()
        }
        .controls_computer());
        assert!(!ToolCall::Recall {
            query: "tea".into()
        }
        .controls_computer());
    }

    #[test]
    fn canvas_is_bounded_display_only_and_never_computer_use() {
        let canvas = |mode: &str, title: String, code: String| {
            ToolCall::from_json(json!({"name":"canvas","input":{
                "mode":mode,"title":title,"fresh":true,"code":code}}))
        };
        let call = canvas("3d", "Engine".into(), "x".repeat(4_000)).unwrap();
        assert_eq!(call.name(), "canvas");
        assert!(!call.controls_computer() && !call.is_state_changing() && !call.changes_screen());
        assert!(canvas("2d", "t".repeat(80), String::new()).is_ok());
        // A whole scene does not fit one call, and the refusal says how to split it.
        let err = canvas("3d", String::new(), "x".repeat(4_001)).unwrap_err();
        assert!(
            matches!(&err, AgentError::OutOfBounds(m)
                if m.contains("4001") && m.contains("4000") && m.contains("fresh false")),
            "{err}"
        );
        // An addition to an open scene is never told to start over.
        let addition = ToolCall::from_json(json!({"name":"canvas","input":{
            "mode":"3d","title":"Engine","fresh":false,"code":"x".repeat(4_001)}}))
        .unwrap_err();
        assert!(
            matches!(&addition, AgentError::OutOfBounds(m)
                if m.contains("all with fresh false") && !m.contains("fresh true")),
            "{addition}"
        );
        assert!(canvas("3d", "t".repeat(81), String::new()).is_err());
        assert!(canvas("4d", String::new(), String::new()).is_err());
    }

    #[test]
    fn every_asset_card_example_fits_one_canvas_call() {
        fn examples(value: &serde_json::Value, found: &mut Vec<String>) {
            match value {
                serde_json::Value::Object(map) => {
                    for (key, inner) in map {
                        match inner.as_str() {
                            Some(text) if key == "example" => found.push(text.to_owned()),
                            _ => examples(inner, found),
                        }
                    }
                }
                serde_json::Value::Array(items) => {
                    for item in items {
                        examples(item, found);
                    }
                }
                _ => {}
            }
        }
        let catalog: serde_json::Value = serde_json::from_str(include_str!(
            "../../../apps/hamnava-desktop/src/canvas/assets/catalog.json"
        ))
        .unwrap();
        let mut found = Vec::new();
        examples(&catalog, &mut found);
        assert!(found.len() > 20, "{}", found.len());
        for example in found {
            assert!(
                example.chars().count() <= MAX_CANVAS_CODE_LEN / 2,
                "{example}"
            );
        }
    }

    #[test]
    fn canvas_size_is_optional_and_only_for_a_fresh_2d_board() {
        let parse = |mode, fresh, size| {
            ToolCall::from_json(json!({"name":"canvas","input":{
                "mode":mode,"title":"Board","fresh":fresh,"code":"","size":size}}))
        };
        for size in ["wide", "large", "square", "tall"] {
            assert!(parse("2d", true, size).is_ok());
        }
        assert!(parse("2d", true, "huge").is_err());
        assert!(parse("2d", false, "tall").is_err());
        assert!(parse("3d", true, "tall").is_err());
    }

    #[test]
    fn open_canvas_needs_a_mode_and_title_and_no_approval() {
        let parse = |input| ToolCall::from_json(json!({"name":"open_canvas","input":input}));
        let call = parse(json!({"mode":"3d","title":"Engine"})).unwrap();
        assert_eq!(call.name(), "open_canvas");
        assert!(!call.controls_computer() && !call.is_state_changing() && !call.changes_screen());
        assert!(crate::PREAPPROVABLE_TOOLS.contains(&"open_canvas"));
        assert!(crate::role::AgentRole::Main.allows(&call));
        assert!(!crate::role::AgentRole::MainUnattended.allows(&call));
        assert!(!crate::role::AgentRole::Worker.allows(&call));
        assert!(parse(json!({"mode":"2d","title":"Heat","size":"tall"})).is_ok());
        for wrong in [
            json!({"title":"Engine"}),
            json!({"mode":"3d"}),
            json!({"mode":"3d","title":"Engine","size":"tall"}),
            json!({"mode":"3d","title":"x".repeat(81)}),
        ] {
            assert!(parse(wrong.clone()).is_err(), "{wrong}");
        }
    }

    #[test]
    fn canvas_assets_parses_and_is_not_computer_control() {
        let call = ToolCall::from_json(
            serde_json::json!({"name":"canvas_assets","input":{"query":"heart"}}),
        )
        .unwrap();
        assert_eq!(call.name(), "canvas_assets");
        assert!(!call.controls_computer() && !call.is_state_changing() && !call.changes_screen());
        let filtered = ToolCall::from_json(serde_json::json!({
            "name":"canvas_assets","input":{"query":"heart","mode":"3d","domain":"biology"}
        }))
        .unwrap();
        assert!(matches!(
            filtered,
            ToolCall::CanvasAssets { mode: Some(CanvasMode::ThreeD), domain: Some(ref d), .. } if d == "biology"
        ));
        assert!(ToolCall::from_json(
            serde_json::json!({"name":"canvas_assets","input":{"query":"a".repeat(201)}})
        )
        .is_err());
        assert!(crate::PREAPPROVABLE_TOOLS.contains(&"canvas_assets"));
    }

    #[test]
    fn draw_is_offered_and_preapprovable() {
        assert!(crate::schema::builtin_schemas()
            .iter()
            .any(|t| t.name == "draw"));
        assert!(crate::PREAPPROVABLE_TOOLS.contains(&"draw"));
    }

    #[test]
    fn press_keys_rejects_malformed_chord() {
        let raw = serde_json::json!({"name": "press_keys", "input": {"chord": "not a chord!!"}});
        let err = ToolCall::from_json(raw).unwrap_err();
        assert!(matches!(err, AgentError::ChordFormat(_)));
    }

    #[test]
    fn wait_ms_out_of_range_is_rejected() {
        let raw = serde_json::json!({"name": "wait", "input": {"ms": 50}});
        assert!(ToolCall::from_json(raw).is_err());
        let raw = serde_json::json!({"name": "wait", "input": {"ms": 6000}});
        assert!(ToolCall::from_json(raw).is_err());
    }

    #[test]
    fn every_builtin_has_a_schema_and_new_calls_validate() {
        assert_eq!(BUILTIN_TOOL_NAMES.len(), 46);
        assert_eq!(crate::schema::builtin_schemas().len(), 46);
        for (name, input) in [
            ("recall", serde_json::json!({"query":"hello"})),
            ("open_url", serde_json::json!({"url":"https://example.org"})),
            ("list_windows", serde_json::json!({})),
        ] {
            assert!(ToolCall::from_json(serde_json::json!({"name":name,"input":input})).is_ok());
        }
        for bad in ["file:///etc/passwd", "javascript:alert(1)", "ms-settings:"] {
            assert!(ToolCall::from_json(
                serde_json::json!({"name":"open_url","input":{"url":bad}})
            )
            .is_err());
        }
        assert!(ToolCall::from_json(
            serde_json::json!({"name":"move_pointer","input":{"u":-0.1,"v":0.5,"monitor":"0"}})
        )
        .is_err());
        assert!(ToolCall::from_json(
            serde_json::json!({"name":"recall","input":{"query":"a".repeat(201)}})
        )
        .is_err());
    }

    #[test]
    fn valid_tool_calls_parse() {
        let raw = serde_json::json!({"name": "observe", "input": null});
        assert!(matches!(
            ToolCall::from_json(raw).unwrap(),
            ToolCall::Observe
        ));
    }

    #[test]
    fn empty_object_input_is_accepted_for_a_no_argument_tool() {
        // Providers send `"input": {}` for tools with no parameters.
        for raw in [
            serde_json::json!({"name": "observe", "input": {}}),
            serde_json::json!({"name": "observe"}),
        ] {
            assert!(matches!(
                ToolCall::from_json(raw).unwrap(),
                ToolCall::Observe
            ));
        }
    }

    #[test]
    fn non_empty_input_is_still_rejected_for_a_no_argument_tool() {
        let raw = serde_json::json!({"name": "observe", "input": {"x": 1}});
        assert!(ToolCall::from_json(raw).is_err());
    }
}
