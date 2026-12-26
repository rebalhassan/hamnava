//! Run-scoped MCP discovery. Only explicitly enabled tools enter the registry.
use crate::{
    connectors::{self, Access, Connector, ConnectorState},
    ConfirmDetails, McpConfig, McpServerConfig,
};
use hamnava_agent::{
    role::AgentRole,
    schema::{McpToolRegistry, RegisteredMcpTool},
    ToolCall,
};
use hamnava_mcp::{Connection, McpClient, McpError, McpTool, ServerSpec};
use hamnava_secrets::{SecretKey, SecretStore};
use std::{collections::HashMap, sync::Arc, time::Duration};

/// Longest a connected app may hold up the start of a run.
const CONNECTOR_BUDGET: Duration = Duration::from_secs(4);
/// Longest one tool of the user's own servers may take.
const SERVER_CALL: Duration = Duration::from_secs(30);

pub(crate) type ConfigPersistence = (std::path::PathBuf, Arc<tokio::sync::Mutex<()>>);

pub(crate) async fn persist_allow(
    persistence: Option<&ConfigPersistence>,
    server: &str,
    tool: &str,
) -> bool {
    let Some((path, gate)) = persistence else {
        return false;
    };
    let guard = gate.lock().await;
    let path = path.clone();
    let server = server.to_owned();
    let tool = tool.to_owned();
    let saved = tokio::task::spawn_blocking(move || {
        let mut config = crate::load_config(&path).map_err(|_| ())?;
        let auto_tools = if let Some(connector) = connectors::by_server(&server) {
            connector
                .rule(&tool)
                .filter(|rule| rule.access == Access::Ask)
                .ok_or(())?;
            let mut connected = config.mcp.connectors.iter_mut();
            let state = connected.find(|state| state.id == connector.id);
            &mut state.ok_or(())?.auto_tools
        } else {
            let entry = config
                .mcp
                .servers
                .iter_mut()
                .find(|entry| entry.name == server && entry.enabled_tools.contains(&tool));
            &mut entry.ok_or(())?.auto_tools
        };
        if !auto_tools.contains(&tool) {
            auto_tools.push(tool);
        }
        config.mcp.validate().map_err(|_| ())?;
        crate::save_config(&path, &config).map_err(|_| ())
    })
    .await
    .is_ok_and(|result| result.is_ok());
    drop(guard);
    saved
}

/// Longest request text a permission card shows.
const SHOWN_ARGUMENTS: usize = 2000;

/// What the permission card shows for a pending call to a server or app.
pub(crate) fn confirm_details(call: Option<&ToolCall>) -> Option<ConfirmDetails> {
    let Some(ToolCall::Mcp {
        server,
        tool,
        arguments,
    }) = call
    else {
        return None;
    };
    let full = serde_json::to_string_pretty(arguments).unwrap_or_default();
    let mut shown: String = full.chars().take(SHOWN_ARGUMENTS).collect();
    if shown.len() < full.len() {
        // Nobody should approve a script believing they saw all of it.
        shown.push_str("… (shortened)");
    }
    let app = connectors::by_server(server);
    let rule = app.and_then(|app| app.rule(tool));
    Some(ConfirmDetails {
        server: server.clone(),
        tool: tool.clone(),
        arguments_json: shown,
        label: rule.map(|rule| rule.label.to_owned()),
        can_always_allow: app.is_none() || rule.is_some_and(|rule| rule.access == Access::Ask),
    })
}

/// Runs one MCP tool call on its server and returns its text: the result
/// on success, the server's error text as `Err` when it reports one.
// The lint treats a connection like a held lock; it must live this long.
#[allow(clippy::significant_drop_tightening)]
pub(crate) async fn call(
    clients: &HashMap<String, Connection>,
    server: &str,
    tool: &str,
    arguments: &serde_json::Value,
) -> Result<String, String> {
    let client = clients.get(server).ok_or("MCP server unavailable")?;
    let result = client
        .call_tool(
            tool,
            arguments.clone(),
            connectors::by_server(server).map_or(SERVER_CALL, |app| app.call_timeout),
        )
        .await
        .map_err(|error| match error {
            McpError::SignInRequired => "The user must connect this app again in Settings",
            _ => "MCP call failed or timed out",
        })?;
    if result.is_error {
        Err(result.text)
    } else {
        Ok(result.text)
    }
}

pub(crate) struct RunServers {
    pub clients: HashMap<String, Connection>,
    pub registry: McpToolRegistry,
    pub failures: Vec<String>,
}

/// Closes every connection of a finished run.
pub(crate) async fn shut_down(clients: HashMap<String, Connection>) {
    futures_util::future::join_all(clients.into_values().map(Connection::shutdown)).await;
}

/// Starts the user's servers and connected apps that `role` may use.
pub(crate) async fn start(
    config: &McpConfig,
    secrets: &Arc<dyn SecretStore>,
    role: AgentRole,
) -> RunServers {
    start_with(
        config,
        secrets,
        role,
        connectors::catalogue(),
        CONNECTOR_BUDGET,
    )
    .await
}

/// Connects to one app and lists the tools it may offer to the model.
async fn start_connector(
    connector: &Connector,
    state: &ConnectorState,
    secrets: Arc<dyn SecretStore>,
    budget: Duration,
) -> Result<(Connection, Vec<RegisteredMcpTool>), String> {
    let connect = async {
        let client = connectors::open(connector, secrets, budget).await?;
        let offered = client.list_tools(budget).await?;
        Ok::<_, McpError>((client, offered))
    };
    let (client, offered) = tokio::time::timeout(budget, connect)
        .await
        .unwrap_or(Err(McpError::Timeout("connect")))
        .map_err(|error| match error {
            McpError::SignInRequired => {
                format!("{} must be connected again in Settings", connector.name)
            }
            _ => connector.unavailable.to_owned(),
        })?;
    let tools: Vec<_> = offered
        .into_iter()
        .filter_map(|tool| {
            let rule = connector.rule(&tool.name)?;
            Some(RegisteredMcpTool {
                server: connector.server.into(),
                auto: state.runs_unasked(rule),
                tool: tool.name,
                description: tool.description,
                input_schema: tool.input_schema,
            })
        })
        .collect();
    if tools.is_empty() {
        client.shutdown().await;
        return Err(format!("{} has no actions Hamnava knows", connector.name));
    }
    Ok((client, tools))
}

/// Starts one server the user added and lists everything it offers.
async fn start_server(
    server: &McpServerConfig,
    env: &Result<HashMap<String, HashMap<String, String>>, String>,
) -> Result<(McpClient, Vec<McpTool>), &'static str> {
    let mut values = Vec::new();
    for key in &server.env_keys {
        let value = env
            .as_ref()
            .ok()
            .and_then(|env| env.get(&server.name))
            .and_then(|env| env.get(key))
            .ok_or("MCP environment secret is missing")?;
        values.push((key.clone(), value.clone()));
    }
    let spec = ServerSpec {
        name: server.name.clone(),
        command: server.command.clone(),
        args: server.args.clone(),
        env: values,
    };
    // Slower than other starts: npx checks the registry on Windows even when cached.
    let client = McpClient::start(&spec, Duration::from_secs(30))
        .await
        .map_err(|_| "MCP server failed to start")?;
    let tools = client
        .list_tools(Duration::from_secs(10))
        .await
        .map_err(|_| "MCP tool discovery failed")?;
    Ok((client, tools))
}

/// What `connector` can do in this run, in the catalogue's own words.
fn offered_actions(connector: &Connector, registry: &McpToolRegistry) -> String {
    let mut labels: Vec<&str> = Vec::new();
    for rule in connector.tools {
        let name = format!("mcp__{}__{}", connector.server, rule.tool);
        if registry.resolve(&name).is_some() && !labels.contains(&rule.label) {
            labels.push(rule.label);
        }
    }
    labels.join(", ")
}

async fn start_with(
    config: &McpConfig,
    secrets: &Arc<dyn SecretStore>,
    role: AgentRole,
    catalogue: &[Connector],
    budget: Duration,
) -> RunServers {
    let mut result = RunServers {
        clients: HashMap::new(),
        registry: McpToolRegistry::default(),
        failures: Vec::new(),
    };
    if config.validate().is_err() {
        result.failures.push("invalid MCP configuration".into());
        return result;
    }
    // Ids the catalogue no longer has are skipped here.
    let apps = catalogue
        .iter()
        .filter(|connector| connector.workers || role == AgentRole::Main)
        .filter_map(|connector| {
            let mut connected = config.connectors.iter();
            let state = connected.find(|state| state.id == connector.id)?;
            let started = start_connector(connector, state, Arc::clone(secrets), budget);
            Some(async move { (connector, started.await) })
        });
    let secrets = Arc::clone(secrets);
    let env: Result<HashMap<String, HashMap<String, String>>, String> =
        tokio::task::spawn_blocking(move || {
            let secret = secrets
                .get(SecretKey::McpEnv)
                .map_err(|_| "MCP secrets are unavailable")?;
            secret.map_or_else(
                || Ok(HashMap::new()),
                |secret| {
                    serde_json::from_str(secret.expose())
                        .map_err(|_| "invalid MCP environment secrets".into())
                },
            )
        })
        .await
        .unwrap_or_else(|_| Err("MCP secret loading failed".into()));
    let mut entries = Vec::new();
    let env = &env;
    let launches = config
        .servers
        .iter()
        .filter(|server| !server.enabled_tools.is_empty())
        .enumerate()
        .map(|(index, server)| async move {
            let started = std::time::Instant::now();
            let launch = start_server(server, env).await;
            // The position in the settings file, never the server's name.
            tracing::info!(
                stage = "mcp_server_start",
                index,
                ok = launch.is_ok(),
                elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                "turn progress"
            );
            (server, launch)
        });
    let (launches, apps) = tokio::join!(
        futures_util::future::join_all(launches),
        futures_util::future::join_all(apps)
    );
    for (connector, started) in apps {
        match started {
            Ok((client, tools)) => {
                entries.extend(tools);
                result.clients.insert(connector.server.into(), client);
            }
            // Otherwise the model brings a closed app up in unrelated answers.
            Err(note) => result.failures.push(format!(
                "{note}. Say this only if the task needs {}.",
                connector.name
            )),
        }
    }
    for (server, launch) in launches {
        match launch {
            Ok((client, tools)) => {
                for tool in tools
                    .into_iter()
                    .filter(|tool| server.enabled_tools.contains(&tool.name))
                {
                    entries.push(RegisteredMcpTool {
                        server: server.name.clone(),
                        auto: server.auto_tools.contains(&tool.name),
                        tool: tool.name,
                        description: tool.description,
                        input_schema: tool.input_schema,
                    });
                }
                result.clients.insert(server.name.clone(), client.into());
            }
            Err(message) => result.failures.push(message.into()),
        }
    }
    result.registry = McpToolRegistry::new(entries);
    for connector in catalogue {
        let actions = offered_actions(connector, &result.registry);
        result.registry = result.registry.with_app(connector.server, &actions);
    }
    result
}

#[cfg(test)]
// The lint treats a connection like a held lock; it must live this long.
#[allow(clippy::significant_drop_tightening)]
mod tests {
    use super::*;
    use crate::connectors::{by_id, Link, ToolRule};
    use hamnava_mcp::fixture::{mcp_reply, HttpFixture, Reply, Request};
    use hamnava_secrets::{NullSecretStore, Secret};
    use serde_json::json;
    use std::time::Instant;

    const BUDGET: Duration = Duration::from_secs(4);

    fn leak(text: String) -> &'static str {
        Box::leak(text.into_boxed_str())
    }
    fn secrets() -> Arc<dyn SecretStore> {
        Arc::new(NullSecretStore::new())
    }
    fn state(id: &str, auto: &[&str]) -> ConnectorState {
        ConnectorState {
            id: id.into(),
            auto_tools: auto.iter().map(ToString::to_string).collect(),
        }
    }
    fn connected(states: Vec<ConnectorState>) -> McpConfig {
        McpConfig {
            connectors: states,
            ..McpConfig::default()
        }
    }
    /// The real connector, pointed at `url`.
    fn at(id: &str, url: String) -> Connector {
        Connector {
            link: Link::Local { url: leak(url) },
            ..*by_id(id).unwrap()
        }
    }
    async fn serving(tools: &'static [&'static str]) -> HttpFixture {
        HttpFixture::start(move |_, request| mcp_reply(request, tools, false))
            .await
            .unwrap()
    }
    async fn closed_port() -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        format!("http://{}/mcp", listener.local_addr().unwrap())
    }
    fn names(run: &RunServers) -> Vec<String> {
        run.registry.schemas().into_iter().map(|s| s.name).collect()
    }

    fn details(server: &str, tool: &str, arguments: serde_json::Value) -> ConfirmDetails {
        confirm_details(Some(&ToolCall::Mcp {
            server: server.into(),
            tool: tool.into(),
            arguments,
        }))
        .unwrap()
    }

    #[test]
    fn connector_confirmation_uses_catalogue_label() {
        let script = details("Fusion", "fusion_mcp_execute", json!({}));
        assert_eq!(
            script.label.as_deref(),
            Some("run a script in Fusion that can change your design")
        );
        assert!(!script.can_always_allow);
        assert!(details("Anki", "add_note", json!({})).can_always_allow);
        let own = details("fusion", "fusion_mcp_execute", json!({}));
        assert_eq!((own.label, own.can_always_allow), (None, true));
        assert!(confirm_details(Some(&ToolCall::Observe)).is_none());
    }

    #[tokio::test]
    async fn an_app_is_offered_as_one_line_saying_what_it_can_do() {
        let server = serving(&["add_note", "find_notes", "list_decks"]).await;
        let app = [at("anki", server.origin.clone())];
        let config = connected(vec![state("anki", &[])]);
        let run = start_with(&config, &secrets(), AgentRole::Main, &app, BUDGET).await;
        let offered = run.registry.schemas();
        assert_eq!(offered.len(), 1);
        let line = &offered[0].description;
        assert!(
            line.contains("It can: look something up, add a card."),
            "{line}"
        );
        shut_down(run.clients).await;
    }

    #[test]
    fn cut_arguments_say_so() {
        let long = details(
            "Fusion",
            "fusion_mcp_execute",
            json!({"s": "é".repeat(3000)}),
        );
        assert!(long.arguments_json.ends_with("… (shortened)"));
        let short = details("Fusion", "fusion_mcp_execute", json!({"s": "é"}));
        assert!(!short.arguments_json.contains("shortened"));
    }

    #[tokio::test]
    async fn connector_registers_only_listed_tools() {
        const RULES: &[ToolRule] = &[ToolRule {
            tool: "echo",
            label: "echo",
            access: Access::Ask,
        }];
        let server = serving(&["echo", "surprise"]).await;
        let app = Connector {
            tools: RULES,
            ..at("anki", server.origin.clone())
        };
        let config = connected(vec![state("anki", &[])]);
        let run = start_with(&config, &secrets(), AgentRole::Main, &[app], BUDGET).await;
        assert_eq!(names(&run), ["mcp__Anki__open_app"]);
        assert!(run.registry.resolve("mcp__Anki__echo").is_some());
        assert!(run.registry.resolve("mcp__Anki__surprise").is_none());
        assert_eq!(run.failures.len(), 0);
        shut_down(run.clients).await;
    }

    #[tokio::test]
    async fn read_tools_are_automatic_and_others_are_not() {
        let server = serving(&["list_decks", "add_note", "update_note_fields"]).await;
        let app = [at("anki", server.origin.clone())];
        let config = connected(vec![state("anki", &[])]);
        let run = start_with(&config, &secrets(), AgentRole::Main, &app, BUDGET).await;
        assert!(run.registry.is_auto("Anki", "list_decks"));
        assert!(!run.registry.is_auto("Anki", "add_note"));
        assert!(!run.registry.is_auto("Anki", "update_note_fields"));
    }

    #[tokio::test]
    async fn saved_choice_makes_an_ask_tool_automatic() {
        let server = serving(&["add_note", "update_note_fields"]).await;
        let app = [at("anki", server.origin.clone())];
        let config = connected(vec![state("anki", &["add_note", "update_note_fields"])]);
        let run = start_with(&config, &secrets(), AgentRole::Main, &app, BUDGET).await;
        assert!(run.registry.is_auto("Anki", "add_note"));
        assert!(!run.registry.is_auto("Anki", "update_note_fields"));
    }

    #[tokio::test]
    async fn closed_app_is_mentioned_only_when_needed() {
        let app = [at("fusion", closed_port().await)];
        let config = connected(vec![state("fusion", &[])]);
        let run = start_with(&config, &secrets(), AgentRole::Main, &app, BUDGET).await;
        assert_eq!(
            run.failures,
            ["Fusion isn't open or its connection setting is off. Say this only if the task needs Fusion."]
        );
    }

    #[tokio::test]
    async fn closed_app_does_not_delay_the_run() {
        let app = [at("fusion", closed_port().await)];
        let config = connected(vec![state("fusion", &[])]);
        let begun = Instant::now();
        let run = start_with(&config, &secrets(), AgentRole::Main, &app, BUDGET).await;
        assert!(begun.elapsed() < Duration::from_secs(1));
        assert_eq!(
            run.failures,
            ["Fusion isn't open or its connection setting is off. Say this only if the task needs Fusion."]
        );
    }

    #[tokio::test]
    async fn slow_connector_is_dropped_when_its_budget_ends() {
        assert_eq!(CONNECTOR_BUDGET, BUDGET);
        let slow = HttpFixture::start(|_, _| Reply::hang()).await.unwrap();
        let quick = serving(&["list_decks"]).await;
        let apps = [
            at("fusion", slow.origin.clone()),
            at("anki", quick.origin.clone()),
        ];
        let config = connected(vec![state("fusion", &[]), state("anki", &[])]);
        let budget = Duration::from_millis(1500);
        let begun = Instant::now();
        let run = start_with(&config, &secrets(), AgentRole::Main, &apps, budget).await;
        assert!(begun.elapsed() < Duration::from_secs(3));
        assert_eq!(names(&run), ["mcp__Anki__open_app"]);
        assert_eq!(run.failures.len(), 1);
    }

    #[tokio::test]
    async fn app_without_known_tools_is_a_failure() {
        let server = serving(&["renamed"]).await;
        let app = [at("anki", server.origin.clone())];
        let config = connected(vec![state("anki", &[])]);
        let run = start_with(&config, &secrets(), AgentRole::Main, &app, BUDGET).await;
        assert_eq!(run.clients.len(), 0);
        assert_eq!(
            run.failures,
            ["Anki has no actions Hamnava knows. Say this only if the task needs Anki."]
        );
    }

    #[tokio::test]
    async fn always_allow_is_refused_for_scripts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut config = crate::Config::default();
        config.mcp.connectors = vec![state("fusion", &[]), state("notion", &[])];
        crate::save_config(&path, &config).unwrap();
        let persistence = (path.clone(), Arc::new(tokio::sync::Mutex::new(())));
        let allow = |server, tool| persist_allow(Some(&persistence), server, tool);
        assert!(!allow("Fusion", "fusion_mcp_execute").await);
        assert!(!allow("Anki", "add_note").await, "Anki is not connected");
        assert_eq!(crate::load_config(&path).unwrap(), config);
        assert!(allow("Notion", "notion-create-pages").await);
        let saved = crate::load_config(&path).unwrap().mcp;
        assert_eq!(saved.connectors[1].auto_tools, ["notion-create-pages"]);
    }

    #[tokio::test]
    async fn workers_get_notion_but_not_fusion() {
        let notion = serving(&["notion-search"]).await;
        let fusion = serving(&["fusion_mcp_read"]).await;
        let apps = [
            at("notion", notion.origin.clone()),
            at("fusion", fusion.origin.clone()),
        ];
        let config = connected(vec![state("notion", &[]), state("fusion", &[])]);
        for role in [AgentRole::Worker, AgentRole::MainUnattended] {
            let run = start_with(&config, &secrets(), role, &apps, BUDGET).await;
            assert_eq!(names(&run), ["mcp__Notion__open_app"]);
        }
        assert_eq!(fusion.requests().len(), 0);
        let run = start_with(&config, &secrets(), AgentRole::Main, &apps, BUDGET).await;
        assert_eq!(names(&run).len(), 2);
    }

    #[cfg(feature = "mcp-e2e")]
    #[tokio::test]
    async fn user_server_and_connector_coexist() {
        let name = format!("fake-mcp-server{}", std::env::consts::EXE_SUFFIX);
        let executable = std::env::current_exe()
            .unwrap()
            .ancestors()
            .map(|dir| dir.join(&name))
            .find(|path| path.exists())
            .expect("build hamnava-mcp --features test-server --bin fake-mcp-server first");
        let notion = serving(&["notion-search"]).await;
        let mut config = connected(vec![state("notion", &[])]);
        config.servers = vec![crate::McpServerConfig {
            name: "notion".into(),
            command: executable.to_string_lossy().into_owned(),
            args: vec![],
            env_keys: vec![],
            enabled_tools: vec!["echo".into()],
            auto_tools: vec![],
        }];
        let app = [at("notion", notion.origin.clone())];
        let run = start_with(&config, &secrets(), AgentRole::Main, &app, BUDGET).await;
        assert!(run.clients.contains_key("notion") && run.clients.contains_key("Notion"));
        assert_eq!(names(&run).len(), 2);
        shut_down(run.clients).await;
    }

    /// A signed-in service whose saved access token has expired and whose
    /// refresh token works only once.
    fn online(origin: &str, request: &Request, renewals: &std::sync::atomic::AtomicU32) -> Reply {
        match request.path.as_str() {
            "/.well-known/oauth-protected-resource/mcp" => Reply::json(
                200,
                &json!({"resource": format!("{origin}/mcp"), "authorization_servers": [origin]}),
            ),
            "/.well-known/oauth-authorization-server" => Reply::json(
                200,
                &json!({"issuer": origin,
                    "authorization_endpoint": format!("{origin}/authorize"),
                    "token_endpoint": format!("{origin}/token"),
                    "code_challenge_methods_supported": ["S256"]}),
            ),
            "/token" if renewals.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 => {
                Reply::json(
                    200,
                    &json!({"access_token": "fresh", "token_type": "Bearer",
                        "expires_in": 3600, "refresh_token": "next"}),
                )
            }
            "/token" => Reply::json(400, &json!({"error": "invalid_grant"})),
            "/mcp"
                if request.headers.get("authorization").map(String::as_str)
                    == Some("Bearer fresh") =>
            {
                mcp_reply(request, &["notion-search"], false)
            }
            _ => Reply::status(401),
        }
    }

    #[tokio::test]
    async fn parallel_runs_refresh_the_sign_in_once() {
        let renewals = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let counter = Arc::clone(&renewals);
        let server = HttpFixture::start(move |origin, request| online(origin, request, &counter))
            .await
            .unwrap();
        let store = NullSecretStore::new();
        let saved = json!({
            "client_id": "client-1",
            "token_response": {"access_token": "old", "token_type": "bearer",
                "expires_in": 1, "refresh_token": "first"},
            "granted_scopes": [], "token_received_at": 1, "issuer": server.origin,
        });
        store
            .set(SecretKey::NotionSession, &Secret::new(saved.to_string()))
            .unwrap();
        let store: Arc<dyn SecretStore> = Arc::new(store);
        let app = Connector {
            link: Link::SignIn {
                url: leak(format!("{}/mcp", server.origin)),
                secret: SecretKey::NotionSession,
            },
            ..*by_id("notion").unwrap()
        };
        let open = || connectors::open(&app, Arc::clone(&store), BUDGET);
        let (first, second) = tokio::join!(open(), open());
        assert_eq!(first.unwrap().list_tools(BUDGET).await.unwrap().len(), 1);
        assert_eq!(second.unwrap().list_tools(BUDGET).await.unwrap().len(), 1);
        assert_eq!(renewals.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn signed_out_app_asks_to_be_connected_again() {
        let app = [Connector {
            link: Link::SignIn {
                url: "http://127.0.0.1:9/mcp",
                secret: SecretKey::NotionSession,
            },
            ..*by_id("notion").unwrap()
        }];
        let config = connected(vec![state("notion", &[])]);
        let run = start_with(&config, &secrets(), AgentRole::Main, &app, BUDGET).await;
        assert_eq!(run.failures, ["Notion must be connected again in Settings. Say this only if the task needs Notion."]);
    }
}
