//! The `Provider` trait. See `DESIGN_Core.md` §8.3.

use futures_core::stream::BoxStream;

use crate::error::ProviderError;
use crate::types::{Capabilities, ChatEvent, ChatPrefix, ChatRequest, ImagePayload, ProviderId};

/// One LLM backend. Implemented by `OllamaProvider`, `AnthropicProvider`,
/// and `OpenAiCompatProvider` (Tasks 6–8), plus `MockProvider` (Task 9,
/// behind the `testing` feature).
#[async_trait::async_trait]
pub trait Provider: Send + Sync {
    /// Which backend this is.
    fn id(&self) -> ProviderId;

    /// What this backend supports.
    fn capabilities(&self) -> Capabilities;

    /// `true` for any provider whose `complete()` call crosses the
    /// network boundary to a third party. Drives SEC-12's disclosure gate
    /// and the in-flight indicator (`CoreEvent::CloudRequestActive`).
    /// `false` for Ollama always, and for an OpenAI-compatible provider
    /// only when its configured `base_url` is loopback.
    fn data_leaves_device(&self) -> bool;

    /// Starts a streaming completion.
    ///
    /// # Errors
    /// Returns `ProviderError` if the request is rejected before the
    /// stream opens (bad auth, host not allowlisted, network failure).
    /// Once the stream has opened, a mid-stream failure is delivered as
    /// an `Err(ProviderError)` item *within* the stream rather than a
    /// panic or a silently truncated stream.
    async fn complete(
        &self,
        req: ChatRequest,
    ) -> Result<BoxStream<'static, Result<ChatEvent, ProviderError>>, ProviderError>;

    /// Opens a request ahead of the user's words, sending what is already
    /// known. `None` (the default) means this backend has nothing to gain,
    /// or could not open one; the caller then uses [`Self::complete`].
    ///
    /// Never fails a turn: a backend that cannot prepare returns `None`.
    async fn prepare(&self, prefix: ChatPrefix) -> Option<Box<dyn PreparedChat>> {
        let _ = prefix;
        None
    }
}

/// A request opened by [`Provider::prepare`] and waiting for the rest.
///
/// Dropping it abandons the open request.
#[async_trait::async_trait]
pub trait PreparedChat: Send {
    /// Sends `image` now, ahead of the user's words, when it was not known
    /// at [`Provider::prepare`]. Does nothing if an image was already sent.
    async fn send_image(&mut self, image: &ImagePayload);

    /// Completes the request with `req` and starts the reply stream.
    ///
    /// `req` is the whole request. Whatever part of it was already sent is
    /// reused only if it is identical; otherwise the open request is
    /// abandoned and `req` is sent as [`Provider::complete`] would send it.
    /// The reply is the same either way.
    ///
    /// # Errors
    /// As [`Provider::complete`].
    async fn finish(
        self: Box<Self>,
        req: ChatRequest,
    ) -> Result<BoxStream<'static, Result<ChatEvent, ProviderError>>, ProviderError>;
}

/// Sends `req` through `prepared` when there is one, else through `provider`.
///
/// # Errors
/// As [`Provider::complete`].
///
/// # Examples
/// ```no_run
/// # async fn example(provider: &dyn hamnava_llm::Provider, req: hamnava_llm::ChatRequest)
/// # -> Result<(), hamnava_llm::ProviderError> {
/// let prepared = provider.prepare(hamnava_llm::ChatPrefix::of(&req)).await;
/// let _reply = hamnava_llm::finish_or_complete(provider, prepared, req).await?;
/// # Ok(()) }
/// ```
pub async fn finish_or_complete(
    provider: &dyn Provider,
    prepared: Option<Box<dyn PreparedChat>>,
    req: ChatRequest,
) -> Result<BoxStream<'static, Result<ChatEvent, ProviderError>>, ProviderError> {
    match prepared {
        Some(prepared) => prepared.finish(req).await,
        None => provider.complete(req).await,
    }
}
