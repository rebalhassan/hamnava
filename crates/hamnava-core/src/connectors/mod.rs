//! Apps the user can connect with a button, instead of setting up a server.
mod catalogue;
mod manage;
mod open;
mod session;

pub use catalogue::{by_id, by_server, catalogue, Access, Connector, Link, ToolRule};
pub use manage::{ConnectFailure, ConnectorCard, Connectors};
pub use open::open;
pub use session::KeychainCredentials;

use serde::{Deserialize, Serialize};

/// A connected app, as saved in the config.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ConnectorState {
    /// Which connector, by its catalogue id.
    pub id: String,
    /// Tools the user chose to always allow.
    #[serde(default)]
    pub auto_tools: Vec<String>,
}

impl ConnectorState {
    /// Whether the tool behind `rule` may run without asking. The catalogue
    /// decides first, so editing the config cannot unlock a tool that must
    /// always ask.
    ///
    /// # Examples
    /// ```
    /// use hamnava_core::connectors::{by_id, ConnectorState};
    /// let state = ConnectorState {
    ///     id: "notion".into(),
    ///     auto_tools: vec!["notion-create-pages".into(), "notion-update-page".into()],
    /// };
    /// let notion = by_id("notion").unwrap();
    /// assert!(state.runs_unasked(notion.rule("notion-search").unwrap()));
    /// assert!(state.runs_unasked(notion.rule("notion-create-pages").unwrap()));
    /// assert!(!state.runs_unasked(notion.rule("notion-update-page").unwrap()));
    /// ```
    #[must_use]
    pub fn runs_unasked(&self, rule: &ToolRule) -> bool {
        match rule.access {
            Access::Read => true,
            Access::Ask => self.auto_tools.iter().any(|allowed| allowed == rule.tool),
            Access::AlwaysAsk => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Config, McpConfig};

    #[test]
    fn old_config_loads_without_connectors() {
        let config: Config =
            toml::from_str("[[mcp.servers]]\nname = \"files\"\ncommand = \"npx\"\n").unwrap();
        assert_eq!(config.mcp.servers.len(), 1);
        assert_eq!(config.mcp.connectors.len(), 0);
    }

    #[test]
    fn user_server_named_notion_still_validates() {
        let mcp: McpConfig = toml::from_str(
            "[[servers]]\nname = \"notion\"\ncommand = \"npx\"\n[[connectors]]\nid = \"notion\"\n",
        )
        .unwrap();
        mcp.validate().unwrap();
        assert!(by_server(&mcp.servers[0].name).is_none());
    }

    #[test]
    fn unknown_connector_is_ignored_not_fatal() {
        let mcp: McpConfig = toml::from_str("[[connectors]]\nid = \"gone\"\n").unwrap();
        mcp.validate().unwrap();
        assert!(by_id("gone").is_none());
    }

    #[test]
    fn always_ask_tools_cannot_be_preapproved() {
        let state = ConnectorState {
            id: "fusion".into(),
            auto_tools: vec!["fusion_mcp_execute".into()],
        };
        let rule = |tool| by_id("fusion").unwrap().rule(tool).unwrap();
        assert!(!state.runs_unasked(rule("fusion_mcp_execute")));
        assert!(state.runs_unasked(rule("fusion_mcp_read")));
    }
}
