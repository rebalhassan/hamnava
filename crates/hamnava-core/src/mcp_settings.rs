//! Settings-only server probing and write-only environment secrets.
use crate::{McpConfig, McpServerConfig};
use hamnava_secrets::{Secret, SecretKey, SecretStore};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
type Environment = BTreeMap<String, BTreeMap<String, String>>;

fn environment(store: &dyn SecretStore) -> Result<Environment, String> {
    let secret = store
        .get(SecretKey::McpEnv)
        .map_err(|_| "MCP secrets are unavailable")?;
    secret.map_or_else(
        || Ok(BTreeMap::new()),
        |secret| {
            serde_json::from_str(secret.expose())
                .map_err(|_| "MCP environment secrets are invalid".into())
        },
    )
}
fn validate_name(name: &str) -> Result<(), String> {
    McpConfig {
        servers: vec![McpServerConfig {
            name: name.into(),
            command: "placeholder".into(),
            args: Vec::new(),
            env_keys: Vec::new(),
            enabled_tools: Vec::new(),
            auto_tools: Vec::new(),
        }],
        connectors: Vec::new(),
    }
    .validate()
}
/// Updates environment values in the keychain, never in config.toml.
/// Empty values remove a stored variable. Caller serializes read-modify-write.
///
/// # Errors
/// Returns curated validation or keychain errors, never secret values.
///
/// # Examples
/// ```
/// let store = hamnava_secrets::NullSecretStore::new();
/// hamnava_core::mcp_settings::set_env(&store, "demo", Vec::new()).unwrap();
/// ```
pub fn set_env(
    store: &dyn SecretStore,
    server: &str,
    values: Vec<(String, String)>,
) -> Result<(), String> {
    validate_name(server)?;
    if values
        .iter()
        .any(|(key, value)| key.is_empty() || key.contains(['=', '\0']) || value.contains('\0'))
    {
        return Err("invalid environment variable".into());
    }
    let mut env = environment(store)?;
    let entry = env.entry(server.into()).or_default();
    for (key, value) in values {
        if value.is_empty() {
            entry.remove(&key);
        } else {
            entry.insert(key, value);
        }
    }
    let encoded = serde_json::to_string(&env).map_err(|_| "could not encode MCP environment")?;
    store
        .set(SecretKey::McpEnv, &Secret::new(encoded))
        .map_err(|_| "could not save MCP environment secrets".into())
}
/// Imports configurations after rejecting collisions, saving all secrets in one write.
///
/// # Errors
/// Returns redacted validation or keychain errors, without writing on validation failure.
///
/// # Examples
/// ```
/// let store = hamnava_secrets::NullSecretStore::new();
/// let servers = hamnava_core::mcp_settings::import_servers(&store,
///     r#"{"mcpServers":{"demo":{"command":"node"}}}"#, &[]).unwrap();
/// assert_eq!(servers[0].name, "demo");
/// ```
pub fn import_servers(
    store: &dyn SecretStore,
    text: &str,
    existing: &[String],
) -> Result<Vec<McpServerConfig>, String> {
    let imported = crate::parse_claude_desktop_json(text)?;
    if existing.len().saturating_add(imported.len()) > 20
        || imported
            .iter()
            .any(|(server, _)| existing.contains(&server.name))
    {
        return Err("MCP import contains duplicate names or too many servers".into());
    }
    if imported.iter().all(|(_, env)| env.is_empty()) {
        return Ok(imported.into_iter().map(|(server, _)| server).collect());
    }
    let mut environment = environment(store)?;
    let mut servers = Vec::new();
    for (server, env) in imported {
        if env.iter().any(|(_, value)| value.contains('\0')) {
            return Err("invalid MCP environment value".into());
        }
        let entry = environment.entry(server.name.clone()).or_default();
        for (key, value) in env {
            entry.insert(key, value);
        }
        servers.push(server);
    }
    let encoded =
        serde_json::to_string(&environment).map_err(|_| "could not encode MCP environment")?;
    store
        .set(SecretKey::McpEnv, &Secret::new(encoded))
        .map_err(|_| "could not save MCP environment secrets")?;
    Ok(servers)
}

/// Returns stored environment variable names only, never their values.
///
/// # Errors
/// Returns curated validation or keychain errors.
///
/// # Examples
/// ```
/// let store = hamnava_secrets::NullSecretStore::new();
/// assert!(hamnava_core::mcp_settings::env_keys(&store, "demo").unwrap().is_empty());
/// ```
pub fn env_keys(store: &dyn SecretStore, server: &str) -> Result<Vec<String>, String> {
    validate_name(server)?;
    Ok(environment(store)?
        .remove(server)
        .unwrap_or_default()
        .into_keys()
        .collect())
}
/// One probed server tool and whether its name/schema is usable by the model.
#[derive(Debug, serde::Serialize)]
pub struct ProbeTool {
    /// Original tool name.
    pub name: String,
    /// Server-provided description, treated as untrusted display text.
    pub description: String,
    /// Whether the registry can expose this name and schema.
    pub usable: bool,
}
/// Reason a server failed to start. Only an exited server's own stderr tail is shown,
/// with stored env values already redacted, so the user can see why it crashed.
fn start_error(error: &hamnava_mcp::McpError) -> String {
    match error {
        hamnava_mcp::McpError::Spawn(_) => {
            "Couldn't run the server command. If it is npx, install Node.js and restart Hamnava."
                .into()
        }
        hamnava_mcp::McpError::Timeout(_) => {
            "The server took too long to start. Check your internet connection and try again."
                .into()
        }
        hamnava_mcp::McpError::Exited(output) if !output.is_empty() => {
            format!("The server exited right after starting. It said:\n{output}")
        }
        hamnava_mcp::McpError::Exited(_) | hamnava_mcp::McpError::Closed => {
            "The server exited right after starting. Run its command in a terminal to see why."
                .into()
        }
        hamnava_mcp::McpError::Server(_) => "The server rejected Hamnava's setup request.".into(),
        hamnava_mcp::McpError::Protocol(_) => {
            "The server started but didn't respond like an MCP server.".into()
        }
        hamnava_mcp::McpError::Unreachable => {
            "Nothing answered at the server's address. Check that it is running.".into()
        }
        hamnava_mcp::McpError::SignInRequired => "The server needs you to sign in.".into(),
    }
}

/// Starts a user-selected local server, discovers tools, then shuts it down.
///
/// # Errors
/// Returns redacted setup or transport errors.
///
/// # Examples
/// ```no_run
/// # async fn example(server: hamnava_core::McpServerConfig) -> Result<(),String> {
/// let store = std::sync::Arc::new(hamnava_secrets::NullSecretStore::new());
/// let tools = hamnava_core::mcp_settings::probe(server, store).await?;
/// assert!(tools.iter().all(|tool| !tool.name.is_empty()));
/// # Ok(()) }
/// ```
pub async fn probe(
    server: McpServerConfig,
    store: Arc<dyn SecretStore>,
) -> Result<Vec<ProbeTool>, String> {
    McpConfig {
        servers: vec![server.clone()],
        connectors: Vec::new(),
    }
    .validate()?;
    let name = server.name.clone();
    let keys = server.env_keys.clone();
    let env = tokio::task::spawn_blocking(move || {
        let environment = environment(store.as_ref())?;
        keys.into_iter()
            .map(|key| {
                let value = environment
                    .get(&name)
                    .and_then(|env| env.get(&key))
                    .ok_or("MCP environment secret is missing")?;
                Ok((key, value.clone()))
            })
            .collect::<Result<Vec<_>, String>>()
    })
    .await
    .map_err(|_| "MCP environment lookup failed")??;
    let client = hamnava_mcp::McpClient::start(
        &hamnava_mcp::ServerSpec {
            name: server.name.clone(),
            command: server.command,
            args: server.args,
            env,
        },
        // The first `npx -y` start downloads the package, which is slow on Windows.
        Duration::from_secs(120),
    )
    .await
    .map_err(|error| start_error(&error))?;
    let tools = client.list_tools(Duration::from_secs(10)).await;
    client.shutdown().await;
    let tools = tools.map_err(|_| "MCP tools could not be listed")?;
    let registry = hamnava_agent::schema::McpToolRegistry::new(
        tools
            .iter()
            .map(|tool| hamnava_agent::schema::RegisteredMcpTool {
                server: server.name.clone(),
                tool: tool.name.clone(),
                description: tool.description.clone(),
                input_schema: tool.input_schema.clone(),
                auto: false,
            })
            .collect(),
    );
    Ok(tools
        .into_iter()
        .map(|tool| ProbeTool {
            usable: registry
                .resolve(&format!("mcp__{}__{}", server.name, tool.name))
                .is_some(),
            name: tool.name,
            description: tool.description.chars().take(4000).collect(),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn start_errors_are_curated_and_point_at_the_fix() {
        let missing = start_error(&hamnava_mcp::McpError::Spawn(
            "os error 2 C:\\secret".into(),
        ));
        assert!(missing.contains("Node.js"));
        assert!(!missing.contains("secret"));
        assert!(start_error(&hamnava_mcp::McpError::Timeout("start")).contains("too long"));
    }
    #[test]
    fn duplicate_import_cannot_overwrite_existing_credentials() {
        let store = hamnava_secrets::NullSecretStore::new();
        set_env(&store, "fs", vec![("TOKEN".into(), "existing".into())]).unwrap();
        let before = store
            .get(SecretKey::McpEnv)
            .unwrap()
            .unwrap()
            .expose()
            .to_owned();
        assert!(import_servers(
            &store,
            r#"{"mcpServers":{"fs":{"command":"node","env":{"TOKEN":"replacement"}}}}"#,
            &["fs".into()]
        )
        .is_err());
        assert_eq!(
            store.get(SecretKey::McpEnv).unwrap().unwrap().expose(),
            before
        );
    }

    #[test]
    fn env_values_merge_in_keychain_and_only_names_are_returned() {
        let store = hamnava_secrets::NullSecretStore::new();
        set_env(&store, "fs", vec![("TOKEN".into(), "s3cret".into())]).unwrap();
        assert_eq!(env_keys(&store, "fs").unwrap(), ["TOKEN"]);
        set_env(
            &store,
            "other",
            vec![("OTHER".into(), "other-secret".into())],
        )
        .unwrap();
        assert_eq!(env_keys(&store, "fs").unwrap(), ["TOKEN"]);
        set_env(&store, "fs", vec![("TOKEN".into(), String::new())]).unwrap();
        assert_eq!(
            env_keys(&store, "fs").unwrap(),
            [] as [std::string::String; 0]
        );
    }
}
