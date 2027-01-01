//! Agent roles and the tool surface each one has.

use crate::tool::{ToolCall, FILE_AND_WEB_TOOLS};

/// Built-in tools an unattended main run may not use: everything that
/// touches, reads or draws on the screen, and the clipboard.
const UNATTENDED_DENIED: [&str; 23] = [
    "observe",
    "move_pointer",
    "click",
    "scroll",
    "type_text",
    "press_keys",
    "open_application",
    "drag",
    "click_on",
    "list_windows",
    "focus_window",
    "open_url",
    "read_clipboard",
    "write_clipboard",
    "draw",
    "canvas",
    "open_canvas",
    "canvas_assets",
    "find_control",
    "show_part",
    "use_control",
    "wait_for",
    "system_command",
];

/// Tools only a worker has: the main agent manages workers, it is not one.
const WORKER_ONLY: [&str; 2] = ["set_tasks", "report"];

/// Who a run works for, which decides the tools that exist for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentRole {
    /// The user's foreground agent: every tool but a worker's own.
    #[default]
    Main,
    /// The main agent on a turn the user did not start: no screen,
    /// pointer, keyboard, window, drawing or clipboard tool.
    MainUnattended,
    /// A background worker: memory reads, the file, document and web
    /// tools, MCP tools, `set_tasks` and `report`.
    Worker,
}

impl AgentRole {
    /// Whether `call` is part of this role's tool surface.
    ///
    /// # Examples
    /// ```
    /// use hamnava_agent::{role::AgentRole, ToolCall};
    /// assert!(!AgentRole::Worker.allows(&ToolCall::Observe));
    /// assert!(AgentRole::Main.allows(&ToolCall::Observe));
    /// ```
    #[must_use]
    pub const fn allows(self, call: &ToolCall) -> bool {
        let worker_only = matches!(call, ToolCall::SetTasks { .. } | ToolCall::Report(_));
        match self {
            Self::Main => !worker_only,
            Self::MainUnattended => {
                !worker_only
                    && !call.controls_computer()
                    && !matches!(
                        call,
                        ToolCall::Observe
                            | ToolCall::ListWindows
                            | ToolCall::Draw { .. }
                            | ToolCall::Canvas { .. }
                            | ToolCall::OpenCanvas { .. }
                            | ToolCall::CanvasAssets { .. }
                            | ToolCall::ReadClipboard
                            | ToolCall::WriteClipboard { .. }
                            | ToolCall::FindControl { .. }
                            | ToolCall::ShowPart { .. }
                            | ToolCall::WaitFor { .. }
                    )
            }
            Self::Worker => {
                worker_only
                    || call.is_file_or_web()
                    || matches!(call, ToolCall::Recall { .. } | ToolCall::Mcp { .. })
            }
        }
    }

    /// Whether the tool named `name` (as in `policy.toml`; `mcp__` names
    /// are MCP tools) is part of this role's tool surface.
    ///
    /// # Examples
    /// ```
    /// use hamnava_agent::role::AgentRole;
    /// assert!(AgentRole::Worker.allows_name("mcp__mail__send"));
    /// assert!(!AgentRole::Worker.allows_name("click"));
    /// ```
    #[must_use]
    pub fn allows_name(self, name: &str) -> bool {
        let worker_only = WORKER_ONLY.contains(&name);
        match self {
            Self::Main => !worker_only,
            Self::MainUnattended => !worker_only && !UNATTENDED_DENIED.contains(&name),
            Self::Worker => {
                worker_only
                    || name == "recall"
                    || FILE_AND_WEB_TOOLS.contains(&name)
                    || name.starts_with("mcp__")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{schemas_for, McpToolRegistry};

    mod stage2_tools;

    #[test]
    fn a_worker_has_no_screen_user_or_memory_writing_tool() {
        for name in [
            "observe",
            "move_pointer",
            "click",
            "scroll",
            "type_text",
            "press_keys",
            "open_application",
            "drag",
            "click_on",
            "list_windows",
            "focus_window",
            "open_url",
            "read_clipboard",
            "write_clipboard",
            "draw",
            "canvas",
            "canvas_assets",
            "find_control",
            "show_part",
            "use_control",
            "wait_for",
            "system_command",
            "ask_user",
            "remember",
            "done",
            "wait",
        ] {
            assert!(!AgentRole::Worker.allows_name(name), "{name}");
        }
        assert!(AgentRole::Worker.allows_name("recall"));
        assert!(AgentRole::Worker.allows_name("mcp__mail__send"));
    }

    #[test]
    fn an_unattended_main_cannot_touch_or_read_the_screen_but_can_ask() {
        for name in [
            "observe",
            "click",
            "type_text",
            "press_keys",
            "open_url",
            "open_application",
            "list_windows",
            "draw",
            "canvas",
            "read_clipboard",
            "find_control",
            "show_part",
            "use_control",
            "wait_for",
            "system_command",
        ] {
            assert!(!AgentRole::MainUnattended.allows_name(name), "{name}");
        }
        for name in ["ask_user", "done", "recall", "remember"] {
            assert!(AgentRole::MainUnattended.allows_name(name), "{name}");
        }
    }

    #[test]
    fn schemas_for_a_role_list_only_its_surface() {
        let names: Vec<_> = schemas_for(AgentRole::Worker, &McpToolRegistry::default())
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert!(names.contains(&"recall".to_string()));
        assert!(!names.contains(&"click".to_string()));
    }

    #[test]
    fn only_an_attended_main_run_may_call_the_control_tools() {
        use crate::tool::{ControlAction, ControlState};
        for call in [
            ToolCall::FindControl { query: "a".into() },
            ToolCall::ShowPart { id: None },
            ToolCall::UseControl {
                target: "#1".into(),
                action: ControlAction::Press,
                text: None,
            },
            ToolCall::WaitFor {
                target: "#1".into(),
                state: ControlState::Gone,
                text: None,
                timeout_ms: None,
            },
            ToolCall::SystemCommand {
                command: "mute".into(),
                value: None,
            },
        ] {
            assert!(AgentRole::Main.allows(&call), "{}", call.name());
            assert!(!AgentRole::MainUnattended.allows(&call), "{}", call.name());
            assert!(!AgentRole::Worker.allows(&call), "{}", call.name());
        }
    }
}
