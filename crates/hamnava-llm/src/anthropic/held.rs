//! A request opened before the user's words are known.
//!
//! [`hold`] sends everything known so far and keeps the body open. The
//! provider resets a body that is silent for 15 seconds, so while nothing
//! else is being sent the body carries a space every few seconds. It is
//! always between two JSON tokens then: every piece from [`super::body`]
//! ends where whitespace is allowed, and nothing follows the last one.
//!
//! Anything that goes wrong before the reply starts costs only the head
//! start: the whole request is then sent the ordinary way, once.

use std::io;
use std::time::Duration;

use bytes::Bytes;
use futures_core::stream::{BoxStream, Stream};
use hamnava_net::NetError;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::{body, reply, AnthropicProvider, Route, ANTHROPIC_VERSION};
use crate::error::ProviderError;
use crate::provider::{PreparedChat, Provider as _};
use crate::types::{ChatEvent, ChatPrefix, ChatRequest, ImagePayload};

/// Tells the credits proxy how large the body can get, so it can reserve
/// credits while the body is still arriving. It refuses a longer body.
const RESERVE_BYTES_HEADER: &str = "x-hamnava-reserve-bytes";
/// Room left in that promise for the user's words.
const RESERVE_SLACK: usize = 65_536;
/// More keep-alive spaces than any hold can produce.
const MAX_SPACES: usize = 64;

/// How a held body behaves while it waits.
#[derive(Clone, Copy)]
pub(super) struct Pacing {
    /// Silence before a space is sent.
    pub(super) keep_alive: Duration,
    /// How long a body may stay open before it is given up.
    pub(super) longest_hold: Duration,
}

impl Pacing {
    /// The provider's limit is 15 seconds of silence. Holds were measured up
    /// to 30 seconds, and `hamnava-net` gives up 60 seconds after opening a
    /// request if no response headers came, so stopping at 30 leaves the
    /// provider at least 30 seconds to start its reply.
    pub(super) const DEFAULT: Self = Self {
        keep_alive: Duration::from_secs(3),
        longest_hold: Duration::from_secs(30),
    };
}

enum Piece {
    More(Bytes),
    Last(Bytes),
}

/// The request body: each piece as it comes, spaces in between. Ends in an
/// error, which resets the request, unless a last piece arrived. A dropped
/// sender must never look like a complete body.
fn held_body(
    mut pieces: mpsc::UnboundedReceiver<Piece>,
    pacing: Pacing,
) -> impl Stream<Item = io::Result<Bytes>> + Send + 'static {
    let give_up = tokio::time::Instant::now() + pacing.longest_hold;
    async_stream::stream! {
        loop {
            let piece = tokio::select! {
                biased;
                piece = pieces.recv() => piece,
                () = tokio::time::sleep_until(give_up) => None,
                () = tokio::time::sleep(pacing.keep_alive) => {
                    Some(Piece::More(Bytes::from_static(b" ")))
                }
            };
            match piece {
                Some(Piece::More(bytes)) => yield Ok(bytes),
                Some(Piece::Last(bytes)) => {
                    yield Ok(bytes);
                    return;
                }
                None => {
                    yield Err(io::Error::other("held request abandoned"));
                    return;
                }
            }
        }
    }
}

/// The open request. Dropping it resets the request.
struct Open {
    pieces: mpsc::UnboundedSender<Piece>,
    request: JoinHandle<Result<reqwest::Response, NetError>>,
    /// Exactly what was sent, keep-alive spaces aside.
    sent: Vec<Bytes>,
    /// The size promised to the credits proxy.
    promised: Option<usize>,
}

impl Drop for Open {
    fn drop(&mut self) {
        self.request.abort();
    }
}

impl Open {
    /// Whether `more` bytes still fit in the size promised to the proxy.
    fn fits(&self, more: usize) -> bool {
        let sent: usize = self.sent.iter().map(Bytes::len).sum();
        self.promised
            .map_or(true, |promised| sent + more + MAX_SPACES <= promised)
    }

    /// Whether the pieces sent so far add up to exactly `head`.
    fn sent_exactly(&self, head: &[u8]) -> bool {
        self.sent
            .iter()
            .try_fold(head, |rest, piece| rest.strip_prefix(piece.as_ref()))
            .is_some_and(<[u8]>::is_empty)
    }

    /// Sends the rest of the request. `None` means it has to be sent again
    /// the ordinary way.
    async fn close(mut self, head: &[u8], tail: Vec<u8>) -> Option<reqwest::Response> {
        if !self.sent_exactly(head) {
            tracing::debug!("prepared LLM request differs from the final one");
            return None;
        }
        if !self.fits(tail.len()) {
            tracing::debug!("prepared LLM request outgrew its reservation");
            return None;
        }
        let answered_early = self.request.is_finished();
        let delivered = self.pieces.send(Piece::Last(tail.into())).is_ok();
        let response = match (&mut self.request).await {
            Ok(Ok(response)) => response,
            Ok(Err(error)) => {
                tracing::debug!(%error, "prepared LLM request failed before its reply");
                return None;
            }
            Err(_) => return None,
        };
        let status = response.status();
        // An answer to an incomplete request says nothing about the whole one.
        // The proxy's 402 and 413 can come from the reservation made ahead of
        // the body, which is larger than the one an ordinary request needs; it
        // sends both before the model is asked, so nothing was generated.
        let refused_reservation = self.promised.is_some() && matches!(status.as_u16(), 402 | 413);
        if !delivered || (!status.is_success() && (answered_early || refused_reservation)) {
            tracing::debug!(
                status = status.as_u16(),
                "prepared LLM request was refused early"
            );
            return None;
        }
        Some(response)
    }
}

/// [`PreparedChat`] for Anthropic, direct or through the credits proxy.
pub(super) struct HeldRequest {
    /// For the ordinary request, which looks its credential up again.
    provider: AnthropicProvider,
    /// `None` once the open request cannot be used any more.
    open: Option<Open>,
    has_image: bool,
}

/// Opens a request and sends what `prefix` holds.
///
/// The credential lives only as long as this call; after that it exists only
/// inside the open request's headers.
pub(super) async fn hold(
    provider: &AnthropicProvider,
    prefix: &ChatPrefix,
    pacing: Pacing,
) -> Result<HeldRequest, ProviderError> {
    let host = provider.host()?;
    let ((auth_header, auth_value), ()) = tokio::try_join!(provider.credential(), async {
        provider.net.revive(&host).await.map_err(Into::into)
    })?;
    let head = Bytes::from(body::head(&provider.model, &provider.effort, prefix)?);

    let promised = matches!(provider.route, Route::Credits(_)).then(|| head.len() + RESERVE_SLACK);
    let promised_value = promised.map(|bytes| bytes.to_string());
    let mut headers = vec![
        (auth_header, auth_value.expose()),
        ("anthropic-version", ANTHROPIC_VERSION),
    ];
    if let Some(value) = &promised_value {
        headers.push((RESERVE_BYTES_HEADER, value));
    }

    let (pieces, receiver) = mpsc::unbounded_channel();
    let request = tokio::spawn(provider.net.post_json_stream_with_headers(
        &host,
        held_body(receiver, pacing),
        &headers,
    ));
    // Cannot fail yet, and if it did `finish` would notice.
    let _ = pieces.send(Piece::More(head.clone()));
    tracing::debug!(bytes = head.len(), "LLM request opened ahead of the turn");
    Ok(HeldRequest {
        provider: provider.clone(),
        open: Some(Open {
            pieces,
            request,
            sent: vec![head],
            promised,
        }),
        has_image: prefix.image.is_some(),
    })
}

#[async_trait::async_trait]
impl PreparedChat for HeldRequest {
    async fn send_image(&mut self, image: &ImagePayload) {
        if self.has_image {
            return;
        }
        self.has_image = true;
        let Some(mut open) = self.open.take() else {
            return;
        };
        // Leaving `open` empty drops the request now, so the proxy releases
        // its reservation before the ordinary request needs one.
        let Ok(piece) = body::image(image).map(Bytes::from) else {
            return;
        };
        if !open.fits(piece.len()) {
            tracing::debug!("image does not fit the prepared LLM request's reservation");
            return;
        }
        if open.pieces.send(Piece::More(piece.clone())).is_ok() {
            open.sent.push(piece);
            self.open = Some(open);
        }
    }

    async fn finish(
        mut self: Box<Self>,
        req: ChatRequest,
    ) -> Result<BoxStream<'static, Result<ChatEvent, ProviderError>>, ProviderError> {
        if let Some(open) = self.open.take() {
            let head = body::head(
                &self.provider.model,
                &self.provider.effort,
                &ChatPrefix::of(&req),
            )?;
            if let Some(response) = open.close(&head, body::tail(&req)?).await {
                return reply(response).await;
            }
        }
        self.provider.complete(req).await
    }
}

// Gated like the registry's tests: `NullSecretStore` needs the feature.
#[cfg(all(test, feature = "testing"))]
#[path = "held_tests.rs"]
mod tests;
