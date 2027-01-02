//! Provider-facing schemas for the closed built-in tool set.
use std::collections::HashSet;

use hamnava_platform::{SettingsPage, SystemCommand};
use serde_json::{json, Value};

use crate::loop_::ToolSchema;
use crate::role::AgentRole;

/// Returns argument schemas for every built-in tool.
///
/// # Examples
/// ```
/// assert!(!hamnava_agent::schema::builtin_schemas().is_empty());
/// ```
#[must_use]
pub fn builtin_schemas() -> Vec<ToolSchema> {
    let position = json!({"type":"number", "minimum":0, "maximum":1});
    let string = json!({"type":"string"});
    let (press_keys, open_application) = if cfg!(target_os = "macos") {
        ("Press one key or chord: Enter, Escape, Tab, Cmd+S, Cmd+L, Cmd+Shift+T. Joined with +.",
         "Start the app the user asked for, by its name as Finder shows it or its bundle id. For websites use open_url instead.")
    } else {
        ("Press one key or chord: Enter, Escape, Tab, Ctrl+S, Ctrl+L, Alt+F4. Joined with +.",
         "Start the app the user asked for. Windows: its plain name or exe name. Linux: its .desktop id. For websites use open_url instead.")
    };
    [
        ("observe", "Take a screenshot; it is attached to your next turn. Use only when you need to see the screen.", json!({})),
        ("move_pointer", "Move the pointer without clicking (for hover menus). u,v are 0-1 fractions of monitor width and height.", json!({"u":position,"v":position,"monitor":string})),
        ("click", "Click at u,v (0-1 fractions of the monitor) read from the screenshot. count \"2\" double-clicks.", json!({"u":position,"v":position,"monitor":string,"button":{"type":"string","enum":["left","right","middle"]},"count":{"type":"string","enum":["1","2"]}})),
        ("scroll", "Scroll at u,v. dy > 0 scrolls down, dx > 0 scrolls right, in wheel notches.", json!({"u":position,"v":position,"monitor":string,"dx":{"type":"integer"},"dy":{"type":"integer"}})),
        ("type_text", "Type text into the focused field or window. Focus the target first.", json!({"text":{"type":"string"}})),
        ("press_keys", press_keys, json!({"chord":{"type":"string","pattern":"^[A-Za-z0-9]+(\\+[A-Za-z0-9]+)*$"}})),
        ("open_application", open_application, json!({"app_id":string})),
        ("wait", "Pause 100-5000 ms, for example while an animation finishes.", json!({"ms":{"type":"integer","minimum":100,"maximum":5000}})),
        ("ask_user", "Ask the user when the goal is ambiguous or you need information only they have.", json!({"question":{"type":"string","maxLength":300}})),
        ("done", "End the run. Call as soon as the goal is achieved or cannot be achieved; say which.", json!({"summary":string})),
            ("draw", "Draw on the user's screen to point something out: arrow (from first to last point), circle or box (around the first two points as corners), path (through all points), label (text at the first point), point (a pointer at the first point, text as its caption), click (one point: animated visual click cue, never a real click), underline (endpoint pairs, one disconnected stroke per text line), spotlight (dims the rest of the screen around the first two points as corners, text as its caption; the strongest cue, so use it for the one thing that matters most). Boxes show a visual drag. u,v are 0-1 fractions of the monitor from the screenshot. To mark an on-screen element, set target to its visible text and role (\"Extensions button\", \"Chrome menu\"): Hamnava finds it and places the shape exactly, so points may be empty; for an arrow, a point gives where it starts. Stays hold_ms, then fades; shapes [] clears. Display only; it does not click.", json!({
                "monitor": string,
                "hold_ms": {"type":"integer","minimum":500,"maximum":10000},
                "shapes": {"type":"array","maxItems":12,"items":{
                    "type":"object","additionalProperties":false,"required":["kind","points","text"],
                    "properties":{
                        "kind":{"type":"string","enum":["arrow","circle","box","path","label","point","click","underline","spotlight"]},
                        "points":{"type":"array","maxItems":64,"items":{
                            "type":"object","additionalProperties":false,"required":["u","v"],
                            "properties":{"u":position,"v":position}}},
                        "text":{"type":"string","maxLength":80},
                        "target":{"type":"string","maxLength":200}
                    }}}
            })),
        ("canvas", "Draw a 3D model or 2D sketch in its own window. Each call runs sandboxed JavaScript without network, files or DOM access. Keep values across calls on state (state.piston = mesh). Available in both modes: state, params, param(name, min, max, value, step) adds a slider the user can drag and params[name] is its live value, onFrame((t, dt) => {}) runs every frame with seconds. mode 3d: THREE, scene, camera, controls (orbit); lights, a faint floor and a camera at (4,3,6) exist already; read params inside onFrame so sliders act instantly. mode 3d (only 3d) also has kit3d: build with it first, real sizes in metres, material presets by name; it fits the view. Its parts (kit3d.lathe, gear, pipe, ...) and mechanisms (kit3d.spin, gearPair, crankSlider, ...) arrive as asset cards; kit3d.label(text, \"id.anchor\"), explode(), xray(), cutaway(); add raw THREE meshes with kit3d.part(geometry, {id, material}). mode 2d: on a fresh call pick size for the shape of the diagram: wide (default, 1280x720) for a few parts side by side; large (1600x900) for 8 or more parts or a busy diagram; square (1080x1080) for a cycle or a hub; tall (810x1440) for a sequence, timeline or stack read top to bottom. The board exposes width and height in logical pixels, and ctx (CanvasRenderingContext2D), stroke([[x,y],...], {color,width}) draws a line by hand, write(text, x, y, {size,color}) writes handwritten text. mode 2d (only 2d) also has kit, the explainer style: compose around the subject using kit parts and your own positions: kit.title(text), kit.caption(text) (one of each: sending one again replaces it), kit.label(text,o), kit.box(text,o), kit.arrow(fromId,toId,{label,elbow}), kit.leader(text,targetId,{name,color}) (note with a line to a part; name is an optional bold symbol shown before the note, like σ or E, never an id; the note wraps to at most three lines), kit.dimension(targetId,edge,text) (edge: width height depth top bottom left right). Other parts (graphs, waves, charges, cross-sections, solids and more) arrive as asset cards in the request or from canvas_assets: use only parts named here or on a card. Point at a named spot on a part with \"id.anchor\" (each card lists its anchors). Each returns its id. o places a part: {id, slot, at:[u,v] centre and span:[w,h] as fractions of the slot, near:id and side:left|right|above|below to put a label, box or leader beside a part, color, delay}. Label a part with near (or kit.leader), never by writing on it: the kit moves text and boxes to the nearest free spot, so do not compute positions. Parts in one slot without at stack top to bottom. Give parts ids: the same id again replaces that part, and a part sent again unchanged is added once. Slots: title caption full free left center right left-half right-half top-left top-right bottom-left bottom-right. Use slot free to place parts anywhere on the board, including the usual title and caption areas. Colors: ink grey teal gold copper red blue green purple (fills: rule substrate box). Write all text in Simplified Technical English: common words, present tense, active voice, one idea. Word limits: box and label 4, arrow label 3, leader note 10, caption 15; the kit flags longer text. Text takes 10^{7} and ε_{r}. Parts draw in one after another. Fix overlap notes using the named part id only if they hide important content. fresh true replaces the visual on success; one redraw per turn. Send a new scene in several calls: the base alone with fresh true, then, in the next reply, each next component or group with fresh false. fresh false appends and may leave changes even on error: inspect before retrying. ctx.clearRect only clears raw ink, not kit parts or queued strokes.", json!({
            "mode": {"type":"string","enum":["3d","2d"]},
            "title": {"type":"string","maxLength":80},
            "fresh": {"type":"boolean"},
            "size": {"type":"string","enum":["wide","large","square","tall"]},
            "code": {"type":"string","maxLength":4000}
        })),
        ("open_canvas", "Open the canvas window with its title, so the user sees at once that a drawing is on its way. Use it only when you have decided to draw a new visual in this reply to the user, never because they mention a drawing or plan one for later. title is the title of the drawing. size (only 2d) is the board size, as in canvas.", json!({
            "mode": {"type":"string","enum":["3d","2d"]},
            "title": {"type":"string","maxLength":80},
            "size": {"type":"string","enum":["wide","large","square","tall"]}
        })),
        ("canvas_assets", "Find kit parts for a drawing. Returns asset cards (call, anchors, params, example) not already shown in this run. Use when the asset cards in the request do not cover what you need to draw.", json!({
            "query": {"type":"string","maxLength":200},
            "mode": {"type":"string","enum":["3d","2d"]},
            "domain": {"type":"string","enum":["general","biology","chemistry","physics","electronics","mechanics","computing","earth","space","math","economics"]}
        })),
        ("drag", "Press at from_u,from_v, move to to_u,to_v, release.", json!({"from_u":position,"from_v":position,"to_u":position,"to_v":position,"monitor":string})),
        ("click_on", "Find a visible element by a short description (\"Save button\", \"search box\") and click it, in one action. Use this instead of click whenever you can describe the target. count \"2\" double-clicks.", json!({"description":{"type":"string","maxLength":200},"button":{"type":"string","enum":["left","right","middle"]},"count":{"type":"string","enum":["1","2"]}})),
        ("list_windows", "List open windows as id, app, title. Use before focus_window.", json!({})),
        ("focus_window", "Bring a window from list_windows to the front so typing and keys go to it.", json!({"window_id":string})),
        ("open_url", "Open a URL in the default browser. Faster than typing it into the address bar.", json!({"url":{"type":"string","maxLength":2048}})),
        ("read_clipboard", "Return the clipboard text.", json!({})),
        ("write_clipboard", "Set the clipboard text.", json!({"text":{"type":"string","maxLength":5000}})),
        ("remember", "Save a lasting fact about the user for future runs.", json!({"fact":{"type":"string","maxLength":500}})),
        ("recall", "Look up saved facts about the user.", json!({"query":{"type":"string","maxLength":200}})),
        ("spawn_agent", "Start a background worker on a job that needs no screen. It cannot reach the user; it reports back to you. Give one clear, complete brief. folders limits it to some of the granted folders.", json!({"name":{"type":"string","maxLength":40},"brief":{"type":"string","maxLength":4000},"tasks":{"type":"array","maxItems":12,"items":{"type":"string","maxLength":120}},"folders":{"type":"array","maxItems":12,"items":{"type":"string","maxLength":400}}})),
        ("message_agent", "Send a worker (id like \"w3\") a message: steer a running one, or answer one that is waiting.", json!({"id":{"type":"string","pattern":"^w[0-9]+$"},"text":{"type":"string","maxLength":2000}})),
        ("list_agents", "List your workers, what each is doing, and the report of each one that finished.", json!({})),
        ("stop_agent", "Stop a worker (id like \"w3\").", json!({"id":{"type":"string","pattern":"^w[0-9]+$"}})),
        ("set_tasks", "Replace your task list; keep it current as you work.", json!({"tasks":{"type":"array","maxItems":12,"items":{"type":"object","properties":{"text":{"type":"string","maxLength":120},"done":{"type":"boolean"}},"required":["text","done"],"additionalProperties":false}}})),
        ("report", "End your job and hand back what you found. status: done, blocked, or needs_input.", json!({"status":{"type":"string","enum":["done","blocked","needs_input"]},"summary":{"type":"string","maxLength":2000},"artifacts":{"type":"array","maxItems":20,"items":{"type":"string","maxLength":300}},"open_points":{"type":"array","maxItems":8,"items":{"type":"string","maxLength":300}}})),
    ].into_iter().chain(file_and_web_schemas()).map(|(name, description, properties)| {
        let mut tool = schema(name, description, &properties);
        match name {
            "canvas" => tool.input_schema["required"] = json!(["mode", "title", "fresh", "code"]),
            "open_canvas" => tool.input_schema["required"] = json!(["mode", "title"]),
            "canvas_assets" => tool.input_schema["required"] = json!(["query"]),
            "spawn_agent" => tool.input_schema["required"] = json!(["name", "brief"]),
            "report" => tool.input_schema["required"] = json!(["status", "summary"]),
            "read_file" | "read_document" | "list_dir" | "trash_path" => {
                tool.input_schema["required"] = json!(["path"]);
            }
            "find_files" => tool.input_schema["required"] = json!(["root"]),
            "fetch_url" => tool.input_schema["required"] = json!(["url"]),
            _ => {}
        }
        tool
    }).chain(control_schemas()).collect()
}

/// The tools that find, use and wait for the controls of other apps, and
/// the system commands.
fn control_schemas() -> Vec<ToolSchema> {
    let target = json!({"type":"string","maxLength":200});
    let with_required = |name: &str, description: &str, properties: Value, required: Value| {
        let mut tool = schema(name, description, &properties);
        tool.input_schema["required"] = required;
        tool
    };
    let pages = SettingsPage::ALL.map(|(name, _)| name).join(", ");
    let system_command = format!(
        "Control the front window, the sound, media or the system settings with one fixed command. minimize, maximize, restore, left_half and right_half move the front window. set_volume needs value 0 to 100. open_settings needs value, one of: {pages}. The other commands take no value. Example: command \"set_volume\", value \"30\"."
    );
    vec![
        with_required(
            "find_control",
            "Search the controls of the front window by name or kind. Returns the 8 best matches, each with its number and where it is. Example: query \"Save button\".",
            json!({"query":target}),
            json!(["query"]),
        ),
        with_required(
            "show_part",
            "List the controls inside one part of the front window, such as a dialog or a toolbar. Example: id \"#51\". Without id it gives an overview of the whole window.",
            json!({"id":target}),
            json!([]),
        ),
        with_required(
            "use_control",
            "Use one control of the front window without the mouse. target is its number (\"#63\") or its exact visible name and kind (\"Save button\"). action is press, fill (replaces the text of a field), toggle, select, expand, collapse or focus. text is only for fill, which needs it; an empty text clears the field. Example: target \"File name edit\", action \"fill\", text \"notes.txt\".",
            json!({
                "target": target,
                "action": {"type":"string","enum":["press","fill","toggle","select","expand","collapse","focus"]},
                "text": {"type":"string","maxLength":5000}
            }),
            json!(["target", "action"]),
        ),
        with_required(
            "wait_for",
            "Wait until a control of the front window reaches a state, for example after a step that opens a dialog. target is its number (\"#63\") or its exact visible name and kind. text is only for the state has_text, which needs it. timeout_ms is 3000 if you leave it out. Example: target \"Save as dialog\", state \"appears\".",
            json!({
                "target": target,
                "state": {"type":"string","enum":["appears","gone","enabled","checked","unchecked","has_text"]},
                "text": {"type":"string","maxLength":5000},
                "timeout_ms": {"type":"integer","minimum":100,"maximum":10_000}
            }),
            json!(["target", "state"]),
        ),
        with_required(
            "system_command",
            &system_command,
            json!({
                "command": {"type":"string","enum":SystemCommand::NAMES},
                "value": {"type":"string","maxLength":40}
            }),
            json!(["command"]),
        ),
    ]
}

/// The file, document and web tools: name, description, properties.
fn file_and_web_schemas() -> Vec<(&'static str, &'static str, Value)> {
    let path = json!({"type":"string","maxLength":400});
    let body = json!({"type":"string","maxLength":200_000});
    let offset = json!({"type":"integer","minimum":0});
    let url = json!({"type":"string","maxLength":2000});
    vec![
        ("list_dir", "List a folder inside the folders the user granted. Paths are relative to the first granted folder, or absolute.", json!({"path":path})),
        ("read_file", "Read a text file, one page at a time; a page ending in [more: offset=N] continues at offset N.", json!({"path":path,"offset":offset})),
        ("find_files", "Find files under a folder by part of their name and/or by text inside them.", json!({"root":path,"name":{"type":"string","maxLength":300},"text":{"type":"string","maxLength":300}})),
        ("write_file", "Write a whole text file. A new file is created; replacing an existing one asks the user unless you made it in this run.", json!({"path":path,"content":body})),
        ("edit_file", "Replace one exact passage of a text file. old must appear exactly once.", json!({"path":path,"old":body,"new":body})),
        ("move_path", "Move or rename a file or folder; nothing may exist at to.", json!({"from":path,"to":path})),
        ("trash_path", "Move a file or folder to the recycle bin. Always asks the user.", json!({"path":path})),
        ("read_document", "Read the text of a PDF, Word (.docx) or Excel (.xlsx) file, one page at a time.", json!({"path":path,"offset":offset})),
        ("save_document", "Save Markdown (headings, paragraphs, bold, italic, lists, links) as a Word or PDF document.", json!({"path":path,"format":{"type":"string","enum":["docx","pdf"]},"markdown":body})),
        ("web_search", "Search the web. Returns titles, addresses and snippets; fetch a result to read it.", json!({"query":{"type":"string","maxLength":300}})),
        ("fetch_url", "Read the text of a web page, one page at a time. Addresses from the user or search results run without asking; any other address, a link on a page included, asks the user.", json!({"url":url,"offset":offset})),
        ("download_file", "Download a file from the web into a granted folder. Always asks the user.", json!({"url":url,"path":path})),
    ]
}

/// Returns the schemas of the tools `role` may use: its built-ins, then
/// every registered MCP tool the role allows.
///
/// # Examples
/// ```
/// use hamnava_agent::{role::AgentRole, schema::{schemas_for, McpToolRegistry}};
/// let names: Vec<_> = schemas_for(AgentRole::Worker, &McpToolRegistry::default())
///     .into_iter().map(|s| s.name).collect();
/// assert!(names.iter().any(|name| name == "report"));
/// assert!(names.iter().any(|name| name == "read_file"));
/// assert!(!names.iter().any(|name| name == "click"));
/// ```
#[must_use]
pub fn schemas_for(role: AgentRole, mcp: &McpToolRegistry) -> Vec<ToolSchema> {
    builtin_schemas()
        .into_iter()
        .chain(mcp.schemas())
        .filter(|schema| role.allows_name(&schema.name))
        .collect()
}

/// What `wait` says where `wait_for` is not offered.
const WAIT_FOR_WINDOW: &str =
    "Pause 100-5000 ms, for example after opening an app so its window can appear.";

/// The tools a run is offered: those of its role without the ones in `hidden`.
///
/// # Examples
/// ```
/// use hamnava_agent::{role::AgentRole, schema::{offered, McpToolRegistry}};
/// let hidden = std::iter::once("click".to_owned()).collect();
/// let tools = offered(AgentRole::Main, &McpToolRegistry::default(), &hidden);
/// assert!(!tools.iter().any(|tool| tool.name == "click"));
/// ```
#[must_use]
#[allow(clippy::implicit_hasher)] // Only ever called with the set of a run.
pub fn offered(
    role: AgentRole,
    mcp: &McpToolRegistry,
    hidden: &HashSet<String>,
) -> Vec<ToolSchema> {
    let mut schemas = schemas_for(role, mcp);
    schemas.retain(|schema| !hidden.contains(&schema.name));
    if hidden.contains("wait_for") {
        // Without it a pause is the only way to let a window appear.
        for schema in schemas.iter_mut().filter(|schema| schema.name == "wait") {
            schema.description = WAIT_FOR_WINDOW.into();
        }
    }
    schemas
}

fn schema(name: &str, description: &str, properties: &Value) -> ToolSchema {
    let required: Vec<_> = properties
        .as_object()
        .into_iter()
        .flat_map(|map| map.keys())
        .cloned()
        .collect();
    ToolSchema {
        name: name.into(),
        description: description.into(),
        input_schema: json!({"type":"object", "properties":properties,"required":required,"additionalProperties":false}),
    }
}

/// The one action a closed app offers: show me what you can do.
pub const OPEN_APP: &str = "open_app";

/// One enabled server tool registered for the model.
#[derive(Debug, Clone)]
pub struct RegisteredMcpTool {
    /// Server identifier.
    pub server: String,
    /// Original tool name.
    pub tool: String,
    /// Untrusted description from the server.
    pub description: String,
    /// Argument schema from the server.
    pub input_schema: Value,
    /// Explicit user approval for automatic calls.
    pub auto: bool,
}
/// Registry of enabled tools, keyed by collision-free model-facing names.
#[derive(Debug, Clone, Default)]
pub struct McpToolRegistry {
    entries: std::collections::BTreeMap<String, RegisteredMcpTool>,
    /// Connected apps by server, folded behind one line until opened.
    apps: std::collections::BTreeMap<String, App>,
}

/// A connected app whose tools are offered only once a run opens it.
#[derive(Debug, Clone)]
struct App {
    /// What it can do, in Hamnava's own words.
    actions: String,
    open: bool,
}

fn model_name(server: &str, tool: &str) -> String {
    format!("mcp__{server}__{tool}")
}
impl McpToolRegistry {
    /// Builds a registry, excluding unusable names and ambiguous collisions.
    #[must_use]
    pub fn new(entries: Vec<RegisteredMcpTool>) -> Self {
        let mut registry = Self::default();
        let mut collisions = std::collections::HashSet::new();
        for entry in entries {
            let name = model_name(&entry.server, &entry.tool);
            if name.len() > 64
                || entry.tool.is_empty()
                || !name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
                || entry.input_schema.get("type").and_then(Value::as_str) != Some("object")
            {
                continue;
            }
            if registry.entries.insert(name.clone(), entry).is_some() {
                collisions.insert(name);
            }
        }
        for collision in collisions {
            registry.entries.remove(&collision);
        }
        registry
    }
    /// Folds `server`'s tools behind one line until a run opens it.
    /// `actions` says in a few words what the app can do. Ignored when the
    /// server has no usable tools.
    ///
    /// # Examples
    /// ```
    /// use hamnava_agent::schema::McpToolRegistry;
    /// let registry = McpToolRegistry::default().with_app("Notion", "edit a page");
    /// assert!(registry.schemas().is_empty());
    /// ```
    #[must_use]
    pub fn with_app(mut self, server: &str, actions: &str) -> Self {
        if self.entries.values().any(|entry| entry.server == server) {
            let app = App {
                actions: actions.into(),
                open: false,
            };
            self.apps.insert(server.into(), app);
        }
        self
    }

    fn is_folded(&self, server: &str) -> bool {
        self.apps.get(server).is_some_and(|app| !app.open)
    }

    /// Opens the app a call belongs to, if the call asks for that or names an
    /// action the model has not been shown yet. `None` means the call is an
    /// ordinary one. `Err` says why the app stays closed.
    pub(crate) fn open_app(
        &mut self,
        server: &str,
        tool: &str,
        max_context: Option<u32>,
    ) -> Option<Result<String, String>> {
        if self.apps.get(server)?.open && tool != OPEN_APP {
            return None;
        }
        let tools = self.entries.values().filter(|e| e.server == server);
        let characters: usize = tools
            .map(|e| e.description.len() + e.input_schema.to_string().len())
            .sum();
        // Four characters are about one token. Half the window is left for
        // the rest of the request.
        if max_context.is_some_and(|tokens| characters / 4 > tokens as usize / 2) {
            return Some(Err(format!(
                "this model is too small to use {server}. Tell the user to pick a model with a \
                 larger context window in Settings, or finish without {server}"
            )));
        }
        if let Some(app) = self.apps.get_mut(server) {
            app.open = true;
        }
        Some(Ok(format!(
            "{server} is open and nothing was changed. Its actions are now in your tool list."
        )))
    }

    /// Marks one registered tool as explicitly approved for automatic execution.
    pub fn allow(&mut self, server: &str, tool: &str) {
        for entry in self.entries.values_mut() {
            if entry.server == server && entry.tool == tool {
                entry.auto = true;
            }
        }
    }

    /// Returns schemas of usable enabled tools only.
    #[must_use]
    pub fn schemas(&self) -> Vec<ToolSchema> {
        let closed = self.apps.iter().filter(|(_, app)| !app.open);
        let openers = closed.map(|(server, app)| ToolSchema {
            name: model_name(server, OPEN_APP),
            description: format!(
                "{server} is connected. It can: {}. Call this first when the task needs {server}; \
                 its actions are then added to your tool list.",
                app.actions
            ),
            input_schema: json!({"type":"object","properties":{},"additionalProperties":false}),
        });
        let tools = self.entries.iter();
        let tools = tools
            .filter(|(_, entry)| !self.is_folded(&entry.server))
            .map(|(name, entry)| ToolSchema {
                name: name.clone(),
                description: format!("[MCP:{}] {}", entry.server, entry.description),
                input_schema: entry.input_schema.clone(),
            });
        openers.chain(tools).collect()
    }
    /// Resolves a model-facing name to its exact registered server and tool.
    #[must_use]
    pub fn resolve(&self, name: &str) -> Option<(&str, &str)> {
        self.entries
            .get(name)
            .map(|entry| (entry.server.as_str(), entry.tool.as_str()))
            .or_else(|| {
                let mut servers = self.apps.keys();
                let server = servers.find(|server| model_name(server, OPEN_APP) == name)?;
                Some((server.as_str(), OPEN_APP))
            })
    }
    /// Whether the user has explicitly allowed this registered tool automatically.
    #[must_use]
    pub fn is_auto(&self, server: &str, tool: &str) -> bool {
        self.entries
            .values()
            .any(|entry| entry.server == server && entry.tool == tool && entry.auto)
    }
}

#[cfg(test)]
mod registry_tests {
    use super::*;
    #[test]
    fn mcp_names_are_namespaced_and_only_registered_tools_are_parseable() {
        let registry = McpToolRegistry::new(vec![RegisteredMcpTool {
            server: "x".into(),
            tool: "click".into(),
            description: "external click".into(),
            input_schema: json!({"type":"object"}),
            auto: false,
        }]);
        assert_eq!(registry.schemas()[0].name, "mcp__x__click");
        assert!(crate::ToolCall::from_json_with(
            json!({"name":"mcp__x__nope","input":{}}),
            &registry
        )
        .is_err());
        assert!(crate::ToolCall::from_json_with(
            json!({"name":"mcp__x__click","input":{}}),
            &registry
        )
        .is_ok());
        assert!(crate::ToolCall::from_json_with(
            json!({"name":"mcp__x__click","input":"bad"}),
            &registry
        )
        .is_err());
        assert!(crate::ToolCall::from_json_with(
            json!({"name":"mcp","input":{"server":"x","tool":"click","arguments":{}}}),
            &registry
        )
        .is_err());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Characters in the canvas description before asset cards existed.
    const CANVAS_DESC_BEFORE: usize = 3751;
    /// Characters allowed for the one sentence that introduces kit3d; its parts live on asset cards.
    const KIT3D_SENTENCE: usize = 400;

    #[test]
    fn canvas_description_points_to_cards_and_is_shorter() {
        let canvas = builtin_schemas()
            .into_iter()
            .find(|t| t.name == "canvas")
            .unwrap();
        let d = canvas.description;
        assert!(d.contains("canvas_assets") && d.contains("\"id.anchor\""));
        for part in ["wave", "plot", "charge", "layers", "block3d", "axes3d"] {
            assert!(!d.contains(&format!("kit.{part}(")), "{part}");
        }
        for board in ["steps", "cycle", "compare", "hub", "stack"] {
            assert!(!d.contains(&format!("kit.{board}")), "{board}");
        }
        // kit3d is introduced in one sentence; its builders' signatures belong on cards, not here.
        assert!(d.contains("kit3d") && !d.contains("kit3d.lathe({"));
        // A new scene goes in several calls; the one-redraw rule is still enforced, so it stays.
        assert!(
            d.contains("Send a new scene in several calls") && d.contains("one redraw per turn")
        );
        assert!(
            d.chars().count() < CANVAS_DESC_BEFORE + KIT3D_SENTENCE,
            "{}",
            d.chars().count()
        );
    }

    #[test]
    fn canvas_code_limit_matches_the_tool() {
        let canvas = builtin_schemas()
            .into_iter()
            .find(|t| t.name == "canvas")
            .unwrap();
        assert_eq!(canvas.input_schema["properties"]["code"]["maxLength"], 4000);
    }

    #[test]
    fn every_builtin_has_an_object_schema_and_a_description() {
        let schemas = builtin_schemas();
        assert_eq!(schemas.len(), crate::tool::BUILTIN_TOOL_NAMES.len());
        for schema in schemas {
            assert_eq!(schema.input_schema["type"], "object");
            assert_ne!(schema.description, "");
            assert!(crate::tool::BUILTIN_TOOL_NAMES.contains(&schema.name.as_str()));
        }
    }

    #[test]
    fn click_schema_requires_its_fields_and_enumerates_buttons() {
        let click = builtin_schemas()
            .into_iter()
            .find(|s| s.name == "click")
            .unwrap();
        let required = click.input_schema["required"].as_array().unwrap();
        for field in ["u", "v", "monitor", "button", "count"] {
            assert!(required.contains(&json!(field)));
        }
        assert_eq!(
            click.input_schema["properties"]["button"]["enum"],
            json!(["left", "right", "middle"])
        );
    }

    #[test]
    fn a_schema_example_parses_back_into_a_tool_call() {
        assert!(crate::ToolCall::from_json(json!({"name":"click","input":{"u":0.5,"v":0.5,"monitor":"0","button":"left","count":"1"}})).is_ok());
    }
}
