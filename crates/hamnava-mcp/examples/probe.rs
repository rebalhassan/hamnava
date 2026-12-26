//! Lists the tools a server or program offers, without calling any of them.
//! `cargo run -p hamnava-mcp --example probe -- [--sign-in] <url or program path>`
//! With `--sign-in`, open the printed address in a browser and approve. The
//! sign-in is kept in memory only.
use hamnava_mcp::{
    restore, sign_in, Connection, CredentialStore, HttpClient, InMemoryCredentialStore, McpClient,
    McpError, ServerSpec,
};
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(30);

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), McpError> {
    let target = std::env::args().next_back().unwrap_or_default();
    let client: Connection = if std::env::args().any(|arg| arg == "--sign-in") {
        signed_in(&target).await?.into()
    } else if target.starts_with("http") {
        HttpClient::connect(&target, None, WAIT).await?.into()
    } else {
        let spec = ServerSpec {
            name: "probe".into(),
            command: target,
            args: Vec::new(),
            env: Vec::new(),
        };
        McpClient::start(&spec, WAIT).await?.into()
    };
    print_tools(&client).await?;
    client.shutdown().await;
    Ok(())
}

async fn signed_in(url: &str) -> Result<HttpClient, McpError> {
    let store = InMemoryCredentialStore::new();
    let (_keep, cancel) = tokio::sync::oneshot::channel();
    let open = |page: &str| {
        println!("Open this page and approve:\n{page}\n");
        Ok(())
    };
    if let Err(error) = sign_in(url, store.clone(), open, cancel).await {
        return Err(McpError::Protocol(error.to_string()));
    }
    let saved = store.load().await.ok().flatten();
    let length = serde_json::to_string(&saved).map_or(0, |text| text.len());
    println!("Signed in. Saved sign-in is {length} characters.\n");
    HttpClient::connect(url, Some(restore(url, store).await?), WAIT).await
}

async fn print_tools(client: &Connection) -> Result<(), McpError> {
    for tool in client.list_tools(WAIT).await? {
        println!(
            "{}\n  hints  {}\n  schema {}",
            tool.name, tool.annotations, tool.input_schema
        );
    }
    Ok(())
}
