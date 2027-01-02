//! Runs the fixed system commands.
use hamnava_agent::ToolCall;
use hamnava_platform::{ActOutcome, PlatformError, SystemCommand};

use super::{super::Actuator, reason};

const NOT_HERE: &str = "system commands are not available on this system";

impl Actuator {
    /// Runs one command of the fixed list. Window commands act on the window
    /// in front, which must be the one the step was planned for.
    pub(super) async fn run_system_command(
        &self,
        call: &ToolCall,
        command: &str,
        value: Option<&str>,
    ) -> Result<String, String> {
        let parsed = SystemCommand::parse(command, value)?;
        let system = self.platform.system().ok_or(NOT_HERE)?;
        let find = async {
            let window = if parsed.needs_window() {
                let controls = self.controls.as_ref().ok_or(NOT_HERE)?;
                Some(controls.window_to_change().await?)
            } else {
                None
            };
            if let Some(controls) = &self.controls {
                controls.before(call).await;
            }
            Ok(window)
        };
        let window = self.unless_taken(find).await?;
        // The guard comes last, right before the command.
        self.safety.guard_control(call, window.as_deref()).await?;
        let outcome = match self.watched(system.run(parsed, window.as_deref())).await {
            Ok(ActOutcome::Confirmed) => "confirmed",
            Ok(ActOutcome::Sent) => "sent",
            Ok(ActOutcome::Unsupported) => {
                return Err("This command does not work here. Nothing was done.".into())
            }
            Err(error @ PlatformError::PermissionDenied(_)) => {
                return Err(format!("{}. Nothing was done.", reason(&error)))
            }
            // A window can have been restored before the rest was refused.
            Err(error) => {
                return Err(format!(
                    "{}. Look at the result before you try again.",
                    reason(&error)
                ))
            }
        };
        let value = value.map_or_else(String::new, |value| format!(" {value}"));
        Ok(format!("{outcome}: {command}{value}"))
    }
}
