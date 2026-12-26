//! The file, document and web tools both drivers share.
//!
//! [`perform_tool`] runs one of them and says what the run learned: a file
//! it created (so later edits need no approval) and addresses it may now
//! open (search hits and a fetched page's links).

use std::path::PathBuf;
use std::sync::Arc;

use hamnava_agent::teamwork::WorkerId;
use hamnava_agent::ToolCall;
use hamnava_secrets::{SecretKey, SecretStore};
use hamnava_tools::net::WebClient;
use hamnava_tools::search::{NoSearch, ProxySearch, SearchAuth, SearchProvider, TavilySearch};
use hamnava_tools::PathGuard;

use crate::agents::supervisor::SupervisorLink;

/// Said for `download_file`, which is switched off for now.
pub(crate) const DOWNLOAD_OFF: &str = "Downloading files is not available.";

/// What one of the shared tools did, for the model and the run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToolOutcome {
    /// The result the model reads.
    pub text: String,
    /// The path, as the model wrote it, of a file this call created.
    pub created: Option<String>,
    /// Addresses the run may now open without asking.
    pub learned_urls: Vec<String>,
}

impl ToolOutcome {
    /// A plain result.
    pub(crate) fn text(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            created: None,
            learned_urls: Vec::new(),
        }
    }

    /// A result that created `path`.
    pub(crate) fn created(text: &str, path: &str) -> Self {
        Self {
            created: Some(path.to_owned()),
            ..Self::text(text)
        }
    }
}

/// Everything the shared tools need for one run.
#[derive(Clone)]
pub(crate) struct ToolBox {
    /// The folders file tools may touch.
    pub guard: PathGuard,
    /// The checked web client; `None` when it could not start.
    pub web: Option<WebClient>,
    /// Web search, or `None` when it is switched off.
    pub search: Option<Arc<dyn SearchProvider>>,
    /// Claims files so two agents never write the same one; `None` when no
    /// supervisor runs (then there are no other agents).
    pub supervisor: Option<SupervisorLink>,
    /// The worker this run is, or `None` for the main agent.
    pub worker: Option<WorkerId>,
}

impl std::fmt::Debug for ToolBox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolBox")
            .field("worker", &self.worker)
            .finish_non_exhaustive()
    }
}

/// Runs `call` when it is one of the shared tools; `None` otherwise.
pub(crate) async fn perform_tool(
    tools: &ToolBox,
    call: &ToolCall,
) -> Option<Result<ToolOutcome, String>> {
    if matches!(call, ToolCall::DownloadFile { .. }) {
        return Some(Err(DOWNLOAD_OFF.to_owned()));
    }
    if let Some(error) = claim(tools, call).await {
        return Some(Err(error));
    }
    if let Some(result) = super::files::perform(&tools.guard, call).await {
        return Some(result);
    }
    super::web::perform(tools.web.as_ref(), tools.search.as_ref(), call).await
}

/// The Hamnava proxy's search route and the account sign-in it needs.
#[derive(Clone)]
pub struct SearchProxy {
    /// The proxy's base URL.
    pub url: String,
    /// The signed-in account's token.
    pub auth: Arc<dyn SearchAuth>,
}

/// What every run's [`ToolBox`] is built from; kept by the session.
#[derive(Clone)]
pub struct ToolDeps {
    /// The checked web client; `None` when it could not start.
    pub web: Option<WebClient>,
    /// Search through the proxy, when the app wired it.
    pub search_proxy: Option<SearchProxy>,
    /// Holds the user's own Tavily key.
    pub secrets: Arc<dyn SecretStore>,
    /// A fixed search provider, replacing the choice below (tests).
    pub search_override: Option<Arc<dyn SearchProvider>>,
}

/// The saved settings a run's tools follow.
#[derive(Debug, Clone)]
pub(crate) struct ToolSettings {
    /// The granted folders.
    pub files: crate::FilesConfig,
    /// Whether web search is on.
    pub search: crate::config::SearchConfig,
    /// Whether Hamnava credits pay for the model (and search).
    pub credits: bool,
}

impl ToolSettings {
    /// The settings as saved now, or `self` without a saved config (or
    /// when it cannot be read).
    pub(crate) async fn reread(
        self,
        persistence: Option<&crate::agent_tools::mcp::ConfigPersistence>,
    ) -> Self {
        let Some((path, gate)) = persistence else {
            return self;
        };
        let path = path.clone();
        let writer = gate.lock().await;
        let loaded = tokio::task::spawn_blocking(move || crate::load_config(&path)).await;
        drop(writer);
        if let Ok(Ok(config)) = loaded {
            Self {
                files: config.files,
                search: config.search,
                credits: config.provider.credits_enabled,
            }
        } else {
            tracing::warn!("the saved config could not be reread; tools keep the start settings");
            self
        }
    }
}

impl ToolDeps {
    /// Deps with a product web client and no proxy.
    pub(crate) fn new(secrets: Arc<dyn SecretStore>) -> Self {
        let web = WebClient::new()
            .map_err(|error| tracing::warn!(%error, "the web client could not start"))
            .ok();
        Self {
            web,
            search_proxy: None,
            secrets,
            search_override: None,
        }
    }

    /// A run's tools under `settings`, confined to `guard`.
    pub(crate) async fn toolbox(
        &self,
        settings: &ToolSettings,
        guard: PathGuard,
        supervisor: Option<SupervisorLink>,
        worker: Option<WorkerId>,
    ) -> ToolBox {
        ToolBox {
            guard,
            web: self.web.clone(),
            search: self.search(settings).await,
            supervisor,
            worker,
        }
    }

    /// Search through credits when they are on and the proxy is wired, else
    /// with the user's Tavily key, else a provider that says what is
    /// missing; `None` when search is off.
    async fn search(&self, settings: &ToolSettings) -> Option<Arc<dyn SearchProvider>> {
        if !settings.search.enabled {
            return None;
        }
        if let Some(fixed) = &self.search_override {
            return Some(Arc::clone(fixed));
        }
        if settings.credits {
            if let Some(proxy) = &self.search_proxy {
                match ProxySearch::new(proxy.url.clone(), Arc::clone(&proxy.auth)) {
                    Ok(search) => return Some(Arc::new(search)),
                    Err(error) => tracing::warn!(%error, "proxy search could not start"),
                }
            }
        }
        let secrets = Arc::clone(&self.secrets);
        let key = tokio::task::spawn_blocking(move || secrets.get(SecretKey::TavilyApiKey)).await;
        if let Ok(Ok(Some(key))) = key {
            match TavilySearch::new(zeroize::Zeroizing::new(key.expose().to_owned())) {
                Ok(search) => return Some(Arc::new(search)),
                Err(error) => tracing::warn!(%error, "Tavily search could not start"),
            }
        }
        Some(Arc::new(NoSearch))
    }
}

/// The guard for `files`, or one that refuses every path when the folders
/// cannot be set up (each tool then says so).
pub(crate) fn guard_for(files: &crate::FilesConfig) -> PathGuard {
    crate::config::effective_guard(files).unwrap_or_else(|error| {
        tracing::warn!(%error, "the granted folders are unavailable");
        PathGuard::new(Vec::new(), Vec::new())
    })
}

/// Claims the files a writing call changes; the refusal sentence when
/// another agent already writes one of them.
async fn claim(tools: &ToolBox, call: &ToolCall) -> Option<String> {
    let supervisor = tools.supervisor.as_ref()?;
    let paths: Vec<&str> = match call {
        ToolCall::WriteFile { path, .. }
        | ToolCall::EditFile { path, .. }
        | ToolCall::SaveDocument { path, .. }
        | ToolCall::TrashPath { path } => vec![path],
        ToolCall::MovePath { from, to } => vec![from, to],
        _ => return None,
    };
    for path in paths {
        let Some(resolved) = resolve(&tools.guard, path) else {
            // The tool itself refuses a path outside the grant.
            continue;
        };
        if let Err(error) = supervisor.claim_write(tools.worker, resolved).await {
            return Some(error.to_string());
        }
    }
    None
}

/// The canonical form of `path`, existing or about to be created.
fn resolve(guard: &PathGuard, path: &str) -> Option<PathBuf> {
    guard.existing(path).or_else(|_| guard.creatable(path)).ok()
}

/// The policy facts a file call needs, on top of another context source
/// (the main agent's live safety) or a fixed context (a worker's).
pub(crate) struct FileFacts {
    /// Where the rest of the context comes from, if anywhere.
    pub inner: Option<Arc<dyn hamnava_agent::PolicyContextSource>>,
    /// The context used without `inner`.
    pub base: hamnava_agent::PolicyContext,
    /// The run's granted folders.
    pub guard: PathGuard,
}

#[async_trait::async_trait]
impl hamnava_agent::PolicyContextSource for FileFacts {
    async fn context(&self, call: &ToolCall) -> hamnava_agent::PolicyContext {
        let mut context = match &self.inner {
            Some(inner) => inner.context(call).await,
            None => self.base.clone(),
        };
        let guard = self.guard.clone();
        let call = call.clone();
        context.target_exists = tokio::task::spawn_blocking(move || target_exists(&guard, &call))
            .await
            .unwrap_or(false);
        context
    }
}

/// Whether the file a writing call targets exists now, for the policy.
pub(crate) fn target_exists(guard: &PathGuard, call: &ToolCall) -> bool {
    match call {
        ToolCall::WriteFile { path, .. } | ToolCall::SaveDocument { path, .. } => {
            guard.existing(path).is_ok()
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toolbox() -> (tempfile::TempDir, ToolBox) {
        let dir = tempfile::tempdir().unwrap();
        let tools = ToolBox {
            guard: PathGuard::new(vec![dir.path().to_path_buf()], Vec::new()),
            web: WebClient::new().ok(),
            search: None,
            supervisor: None,
            worker: None,
        };
        (dir, tools)
    }

    #[tokio::test]
    async fn download_file_is_refused_without_touching_the_network() {
        let (_dir, tools) = toolbox();
        let call = ToolCall::DownloadFile {
            url: "https://example.com/a.zip".into(),
            path: "a.zip".into(),
        };
        let error = perform_tool(&tools, &call).await.unwrap().unwrap_err();
        assert_eq!(error, DOWNLOAD_OFF);
    }

    #[tokio::test]
    async fn the_target_exists_only_once_the_file_does() {
        let (dir, tools) = toolbox();
        let call = ToolCall::WriteFile {
            path: "a.txt".into(),
            content: "x".into(),
        };
        assert!(!target_exists(&tools.guard, &call));
        std::fs::write(dir.path().join("a.txt"), "x").unwrap();
        assert!(target_exists(&tools.guard, &call));
    }

    #[tokio::test]
    async fn calls_that_are_not_shared_tools_pass_through() {
        let (_dir, tools) = toolbox();
        assert!(perform_tool(&tools, &ToolCall::Observe).await.is_none());
    }
}
