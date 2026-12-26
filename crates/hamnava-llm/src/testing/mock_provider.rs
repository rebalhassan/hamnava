//! A scripted, deterministic `Provider` double. Consumed by
//! `hamnava-core`'s own tests and by `hamnava-agent`'s (M6) E2E tests —
//! neither rebuilds its own fake, per `DESIGN_Core.md` §11's
//! `testing`-feature convention.

use std::collections::VecDeque;
use std::sync::Mutex;

use futures_core::stream::BoxStream;

use crate::error::ProviderError;
use crate::provider::Provider;
use crate::types::{Capabilities, ChatEvent, ChatRequest, ProviderId};

/// One scripted answer to a single `complete()` call: either a canned
/// sequence of events to stream back, or an error to return before the
/// stream would have opened.
#[derive(Debug)]
pub enum MockResponse {
    /// Stream these events, in order, then end the stream.
    Events(Vec<ChatEvent>),
    /// Fail the call outright, as if the request was rejected before
    /// streaming started.
    Error(ProviderError),
    /// Stream these events, then fail mid-stream (e.g. a cut-off reply).
    EventsThenError(Vec<ChatEvent>, ProviderError),
}

/// A `Provider` that answers from a pre-loaded script instead of a real
/// backend.
///
/// Each call to [`Self::complete`] consumes and returns the next
/// [`MockResponse`] in the queue, in the order [`Self::push`] added them —
/// a single instance can drive a multi-step scripted agent run (M6's
/// "three-step task" exit criterion), not just one canned response
/// replayed forever.
///
/// # Panics
///
/// `complete()` panics if the script is empty when it is called — a test
/// that calls `complete()` more times than it scripted responses is a
/// test bug, not a runtime condition this type should paper over with a
/// silent default response.
pub struct MockProvider {
    id: ProviderId,
    capabilities: Capabilities,
    data_leaves_device: bool,
    script: Mutex<VecDeque<MockResponse>>,
    last_request: Mutex<Option<ChatRequest>>,
}

impl MockProvider {
    /// An empty-script `MockProvider` reporting `id`. Call [`Self::push`]
    /// at least once before any `complete()` call a test actually drives.
    ///
    /// # Examples
    /// ```
    /// use hamnava_llm::testing::{MockProvider, MockResponse};
    /// use hamnava_llm::{ChatEvent, ProviderId, StopReason};
    ///
    /// let mock = MockProvider::new(ProviderId::Ollama);
    /// mock.push(MockResponse::Events(vec![
    ///     ChatEvent::TextDelta { text: "hi".to_string() },
    ///     ChatEvent::Done { stop_reason: StopReason::EndTurn },
    /// ]));
    /// ```
    #[must_use]
    pub const fn new(id: ProviderId) -> Self {
        Self {
            id,
            capabilities: Capabilities {
                vision: true,
                tools: true,
                streaming: true,
                max_context: 128_000,
            },
            data_leaves_device: false,
            script: Mutex::new(VecDeque::new()),
            last_request: Mutex::new(None),
        }
    }

    /// Overrides `data_leaves_device()` — `false` by default (Ollama-like);
    /// set `true` to test SEC-12's disclosure-gate/in-flight-indicator path
    /// against a mocked cloud provider.
    #[must_use]
    pub const fn with_data_leaves_device(mut self, value: bool) -> Self {
        self.data_leaves_device = value;
        self
    }

    /// Appends one scripted response to the end of the queue.
    pub fn push(&self, response: MockResponse) {
        self.script
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push_back(response);
    }

    /// The `ChatRequest` most recently passed to [`Self::complete`], if
    /// any. Lets a test inspect what the caller actually built (e.g.
    /// whether `image`/`system_prompt` reflect `attach_screen`) without
    /// the mock needing to expose anything about how the response was
    /// produced.
    #[must_use]
    pub fn last_request(&self) -> Option<ChatRequest> {
        self.last_request
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

#[async_trait::async_trait]
impl Provider for MockProvider {
    fn id(&self) -> ProviderId {
        self.id
    }

    fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    fn data_leaves_device(&self) -> bool {
        self.data_leaves_device
    }

    async fn complete(
        &self,
        req: ChatRequest,
    ) -> Result<BoxStream<'static, Result<ChatEvent, ProviderError>>, ProviderError> {
        *self
            .last_request
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(req);
        let next = self
            .script
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_front()
            .expect(
                "MockProvider::complete called with an empty script — push a MockResponse first",
            );
        match next {
            MockResponse::Error(err) => Err(err),
            MockResponse::Events(events) => Ok(Box::pin(futures_util::stream::iter(
                events.into_iter().map(Ok),
            ))),
            MockResponse::EventsThenError(events, err) => Ok(Box::pin(futures_util::stream::iter(
                events.into_iter().map(Ok).chain(std::iter::once(Err(err))),
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::StopReason;
    use futures_util::StreamExt;

    fn req(text: &str) -> ChatRequest {
        ChatRequest {
            system_prompt: String::new(),
            memory_context: None,
            user_turn: text.to_string(),
            image: None,
            tool_schema: None,
            max_tokens: 100,
        }
    }

    #[tokio::test]
    async fn replays_scripted_events_in_order() {
        let mock = MockProvider::new(ProviderId::Ollama);
        mock.push(MockResponse::Events(vec![
            ChatEvent::TextDelta {
                text: "hi".to_string(),
            },
            ChatEvent::Done {
                stop_reason: StopReason::EndTurn,
            },
        ]));

        let mut stream = mock
            .complete(req("hello"))
            .await
            .expect("scripted response is Ok");
        let first = stream
            .next()
            .await
            .expect("first event present")
            .expect("first event is Ok");
        assert!(matches!(first, ChatEvent::TextDelta { text } if text == "hi"));
    }

    #[tokio::test]
    async fn last_request_records_the_most_recent_completed_call() {
        let mock = MockProvider::new(ProviderId::Ollama);
        assert!(
            mock.last_request().is_none(),
            "no request recorded before any complete() call"
        );

        mock.push(MockResponse::Events(vec![ChatEvent::Done {
            stop_reason: StopReason::EndTurn,
        }]));
        let _ = mock.complete(req("first")).await.expect("scripted Ok");
        assert_eq!(
            mock.last_request()
                .expect("recorded after first call")
                .user_turn,
            "first"
        );

        mock.push(MockResponse::Events(vec![ChatEvent::Done {
            stop_reason: StopReason::EndTurn,
        }]));
        let _ = mock.complete(req("second")).await.expect("scripted Ok");
        assert_eq!(
            mock.last_request()
                .expect("recorded after second call")
                .user_turn,
            "second"
        );
    }

    #[tokio::test]
    async fn drives_a_multi_step_script_in_order() {
        let mock = MockProvider::new(ProviderId::Anthropic);
        mock.push(MockResponse::Events(vec![ChatEvent::Done {
            stop_reason: StopReason::EndTurn,
        }]));
        mock.push(MockResponse::Error(ProviderError::Timeout));

        assert!(mock.complete(req("step 1")).await.is_ok());
        assert!(mock.complete(req("step 2")).await.is_err());
    }

    #[tokio::test]
    #[should_panic(expected = "MockProvider::complete called with an empty script")]
    async fn complete_panics_on_an_empty_script() {
        let mock = MockProvider::new(ProviderId::Ollama);
        // Deliberately never pushed a response. `#[tokio::test]` (rather
        // than a plain `#[test]`) is required here: `Provider::complete`
        // is an `async fn`, and an async function's body — including the
        // `.expect()` that panics — does not run at all until the
        // returned future is polled. A plain `#[test]` that constructs
        // the future without `.await`ing it would never observe the
        // panic; only driving it to completion does.
        let _ = mock.complete(req("unscripted")).await;
    }
}
