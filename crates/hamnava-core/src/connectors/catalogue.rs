//! The apps Hamnava can connect to. Adding one is a code change on purpose:
//! each address, tool and permission here was checked by hand.
use hamnava_secrets::SecretKey;
use std::time::Duration;

/// How much a tool may do without asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Only looks things up; never asks.
    Read,
    /// Asks, and the user may choose to always allow it.
    Ask,
    /// Asks every time, whatever is saved in the config.
    AlwaysAsk,
}

/// One tool Hamnava may use. Any tool not listed stays hidden.
#[derive(Debug, Clone, Copy)]
pub struct ToolRule {
    /// The app's own name for the tool.
    pub tool: &'static str,
    /// Completes "Hamnava wants to …".
    pub label: &'static str,
    /// Whether it asks first.
    pub access: Access,
}

/// How an app is reached.
#[derive(Debug, Clone, Copy)]
pub enum Link {
    /// Online, after signing in through the browser.
    SignIn {
        /// Address of the app's MCP server.
        url: &'static str,
        /// Where the sign-in is stored.
        secret: SecretKey,
    },
    /// An app running on this computer.
    Local {
        /// Loopback address of the app's MCP server.
        url: &'static str,
    },
}

/// One app Hamnava can connect to.
#[derive(Debug, Clone, Copy)]
pub struct Connector {
    /// Stable identifier, saved in the config.
    pub id: &'static str,
    /// Name used in tool names. The capital letter keeps it apart from the
    /// user's own servers, whose names must be lowercase.
    pub server: &'static str,
    /// Name shown to the user.
    pub name: &'static str,
    /// Whether background workers may use it too.
    pub workers: bool,
    /// How to reach it.
    pub link: Link,
    /// Every tool Hamnava may use.
    pub tools: &'static [ToolRule],
    /// Longest one tool may take.
    pub call_timeout: Duration,
    /// What the assistant is told when the app cannot be reached.
    pub unavailable: &'static str,
}

impl Connector {
    /// The rule for one of the app's tools, if Hamnava may use it.
    #[must_use]
    pub fn rule(&self, tool: &str) -> Option<&'static ToolRule> {
        self.tools.iter().find(|rule| rule.tool == tool)
    }
}

const fn read(tool: &'static str) -> ToolRule {
    ToolRule {
        tool,
        label: "look something up",
        access: Access::Read,
    }
}
const fn ask(tool: &'static str, label: &'static str) -> ToolRule {
    ToolRule {
        tool,
        label,
        access: Access::Ask,
    }
}
const fn always(tool: &'static str, label: &'static str) -> ToolRule {
    ToolRule {
        tool,
        label,
        access: Access::AlwaysAsk,
    }
}

static CATALOGUE: [Connector; 3] = [
    Connector {
        id: "notion",
        server: "Notion",
        name: "Notion",
        workers: true,
        link: Link::SignIn {
            url: "https://mcp.notion.com/mcp",
            secret: SecretKey::NotionSession,
        },
        tools: &[
            read("notion-search"),
            read("notion-fetch"),
            read("notion-get-comments"),
            read("notion-list-pages"),
            read("notion-query-data-sources"),
            // Notion may finish creating or editing pages in the background.
            read("notion-get-async-task"),
            ask("notion-create-pages", "create pages"),
            ask("notion-duplicate-page", "copy a page"),
            ask("notion-create-database", "create a database"),
            always("notion-update-page", "edit a page"),
            always("notion-move-pages", "move pages"),
            always(
                "notion-update-data-source",
                "change a database or move it to the trash",
            ),
            always("notion-create-comment", "post a comment"),
        ],
        call_timeout: Duration::from_secs(30),
        unavailable: "Notion couldn't be reached",
    },
    Connector {
        id: "fusion",
        server: "Fusion",
        name: "Fusion",
        // It acts on the design open on screen, which belongs to the user.
        workers: false,
        link: Link::Local {
            url: "http://127.0.0.1:27182/mcp",
        },
        tools: &[
            read("fusion_mcp_read"),
            read("fusion_mcp_electronics_read"),
            always(
                "fusion_mcp_execute",
                "run a script in Fusion that can change your design",
            ),
            always("fusion_mcp_update", "change your Fusion design"),
        ],
        call_timeout: Duration::from_secs(90),
        unavailable: "Fusion isn't open or its connection setting is off",
    },
    Connector {
        id: "anki",
        server: "Anki",
        name: "Anki",
        workers: true,
        link: Link::Local {
            url: "http://127.0.0.1:3141/",
        },
        tools: &[
            read("list_decks"),
            read("find_notes"),
            read("notes_info"),
            read("get_due_cards"),
            read("cards_stats"),
            read("tag_list"),
            read("model_names"),
            read("model_field_names"),
            ask("create_deck", "create a deck"),
            ask("add_note", "add a card"),
            ask("add_notes", "add cards"),
            ask("tag_add", "tag cards"),
            ask("gui_browse", "open Anki's card browser"),
            always("update_note_fields", "edit a card"),
        ],
        call_timeout: Duration::from_secs(30),
        unavailable: "Anki isn't open or its add-on is missing",
    },
];

/// Every app Hamnava can connect to, in the order shown.
#[must_use]
pub fn catalogue() -> &'static [Connector] {
    &CATALOGUE
}

/// The connector saved under `id`.
#[must_use]
pub fn by_id(id: &str) -> Option<&'static Connector> {
    catalogue().iter().find(|connector| connector.id == id)
}

/// The connector whose tools are named after `server`.
#[must_use]
pub fn by_server(server: &str) -> Option<&'static Connector> {
    catalogue()
        .iter()
        .find(|connector| connector.server == server)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catalogue_is_well_formed() {
        assert_eq!(catalogue().len(), 3);
        let ids: HashSet<_> = catalogue().iter().map(|c| c.id).collect();
        let servers: HashSet<_> = catalogue().iter().map(|c| c.server).collect();
        assert_eq!((ids.len(), servers.len()), (3, 3));
        for connector in catalogue() {
            assert!(connector.server.contains(|c: char| c.is_ascii_uppercase()));
            let tools: HashSet<_> = connector.tools.iter().map(|rule| rule.tool).collect();
            assert_eq!(tools.len(), connector.tools.len());
            for tool in tools {
                assert!(format!("mcp__{}__{tool}", connector.server).len() <= 64);
            }
            assert_eq!(by_id(connector.id).unwrap().server, connector.server);
            assert_eq!(by_server(connector.server).unwrap().id, connector.id);
        }
    }

    /// Read from the real service on 2026-12-23: name, and whether Notion
    /// itself calls it read-only.
    const NOTION: [(&str, bool); 13] = [
        ("notion-search", true),
        ("notion-fetch", true),
        ("notion-get-comments", true),
        ("notion-list-pages", true),
        ("notion-query-data-sources", true),
        ("notion-get-async-task", true),
        ("notion-create-pages", false),
        ("notion-duplicate-page", false),
        ("notion-create-database", false),
        ("notion-update-page", false),
        ("notion-move-pages", false),
        ("notion-update-data-source", false),
        ("notion-create-comment", false),
    ];

    #[test]
    fn notion_rules_match_the_real_service() {
        let notion = by_id("notion").unwrap();
        assert_eq!(notion.tools.len(), NOTION.len());
        for (tool, read_only) in NOTION {
            let rule = notion.rule(tool).expect(tool);
            assert_eq!(rule.access == Access::Read, read_only, "{tool}");
        }
    }

    #[test]
    fn script_tools_always_ask() {
        let rule = by_id("fusion").unwrap().rule("fusion_mcp_execute").unwrap();
        assert_eq!(rule.access, Access::AlwaysAsk);
    }

    #[test]
    fn delete_tools_are_not_listed() {
        assert!(catalogue()
            .iter()
            .flat_map(|connector| connector.tools)
            .all(|rule| !rule.tool.contains("delete")));
    }

    #[test]
    fn online_apps_use_https_and_local_ones_stay_on_this_computer() {
        for connector in catalogue() {
            match connector.link {
                Link::SignIn { url, .. } => assert!(url.starts_with("https://")),
                Link::Local { url } => assert!(url.starts_with("http://127.0.0.1:")),
            }
        }
    }
}
