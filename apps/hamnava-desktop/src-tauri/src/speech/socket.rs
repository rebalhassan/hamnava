//! One speech socket per streamed reply: opened before the text exists, fed as it arrives.
use super::{requests, Cue, Dependencies, Policy, Route, Spoken};
use bytes::Bytes;
use futures_util::{future, stream, StreamExt as _, TryStreamExt as _};
use hamnava_audio::{
    output::MAX_SPEECH_SECS,
    tts::{PcmStream, SpeechSocket, VoiceId},
    TtsError,
};
use hamnava_secrets::Secret;
use std::{future::Future, sync::Arc, time::Duration};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::Instant,
};
use tracing::instrument::WithSubscriber as _;

/// Outlasts the longest recording plus its transcription; the socket itself idles for 180 s.
pub(super) const READY_FOR: Duration = Duration::from_secs(120);
/// How long a reply with text in hand waits for a socket that is still opening.
const CLAIM_WAIT: Duration = Duration::from_secs(2);
/// Longest wait from the first text to the first audio before speaking over HTTP instead.
pub(super) const FIRST_AUDIO_WAIT: Duration = Duration::from_secs(10);
/// A pause this long inside a reply retires the socket before the provider times it out.
pub(super) const IDLE_WAIT: Duration = Duration::from_secs(60);
/// Longest silence while finished text still owes audio, matching the HTTP read timeout.
const TAIL_WAIT: Duration = Duration::from_secs(60);
const WRITE_WAIT: Duration = Duration::from_secs(10);
/// PCM bytes in the longest allowed reply: mono 16-bit samples at 24 kHz.
#[allow(clippy::cast_possible_truncation)] // 600 s * 48 kB fits every usize.
const MAX_BYTES: usize = (MAX_SPEECH_SECS * 48_000) as usize;

/// What a reply starts with when it was announced early.
pub(super) struct Prepared {
    pub(super) key: Secret,
    /// Absent when no socket could be opened; the reply then speaks over HTTP.
    pub(super) socket: Option<Box<dyn SpeechSocket>>,
}

/// An early key read and open socket, holding no reply text; dropping it releases both.
pub(super) struct Ready {
    setup: u64,
    voice: VoiceId,
    claim: Option<oneshot::Sender<()>>,
    task: JoinHandle<Option<Prepared>>,
}
impl Ready {
    /// Starts preparing if the current setup may speak on the user's own key.
    pub(super) fn start(deps: &Arc<Dependencies>, policy: &Policy) -> Option<Self> {
        let voice = policy.may_prepare().ok()?;
        let setup = policy.setup;
        let (claim, claimed) = oneshot::channel();
        let task = deps
            .runtime
            .spawn(prepare(deps.clone(), setup, voice.clone(), claimed).with_current_subscriber());
        Some(Self {
            setup,
            voice,
            claim: Some(claim),
            task,
        })
    }
    /// Still held, and prepared for exactly the setup in force now.
    pub(super) fn usable(&self, policy: &Policy) -> bool {
        self.setup == policy.setup
            && !self.task.is_finished()
            && policy.may_prepare().as_ref() == Ok(&self.voice)
    }
    /// Hands the preparation to a reply; `None` sends the reply to read the key itself.
    pub(super) async fn claim(mut self) -> Option<Prepared> {
        if let Some(claim) = self.claim.take() {
            let _ = claim.send(());
        }
        (&mut self.task).await.ok().flatten()
    }
    /// Releases everything and waits until it is gone.
    pub(super) async fn release(mut self) {
        self.task.abort();
        let _ = (&mut self.task).await;
    }
}
impl Drop for Ready {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn prepare(
    deps: Arc<Dependencies>,
    setup: u64,
    voice: VoiceId,
    mut claimed: oneshot::Receiver<()>,
) -> Option<Prepared> {
    let expiry = tokio::time::sleep(READY_FOR);
    tokio::pin!(expiry);
    let key = tokio::select! {
        key = deps.key() => key.ok()?,
        () = &mut expiry => return None,
    };
    let started = Instant::now();
    let opening = deps.setup_future(
        setup,
        deps.provider
            .open_socket(Secret::new(key.expose().to_owned()), voice),
    );
    tokio::pin!(opening);
    let mut waiting = true;
    let opened = tokio::select! { biased;
        opened = &mut opening => opened,
        _ = &mut claimed => {
            waiting = false;
            tokio::time::timeout(CLAIM_WAIT, &mut opening)
                .await
                .unwrap_or(Err(TtsError::Timeout))
        }
    };
    let elapsed_ms = started.elapsed().as_millis();
    let mut socket = match opened {
        Ok(socket) => {
            if socket.is_some() {
                tracing::info!(stage = "socket_open", elapsed_ms, "speech progress");
            }
            socket
        }
        Err(error) => {
            tracing::info!(
                stage = "socket_unavailable",
                code = error.code(),
                elapsed_ms,
                "speech progress"
            );
            None
        }
    };
    while waiting {
        tokio::select! { biased;
            // Reading answers the provider's pings. Nothing is due before any text, so
            // whatever arrives means the socket is spent.
            () = spent(&mut socket) => socket = None,
            _ = &mut claimed => waiting = false,
            () = &mut expiry => return None,
        }
    }
    Some(Prepared { key, socket })
}

async fn spent(socket: &mut Option<Box<dyn SpeechSocket>>) {
    match socket {
        Some(socket) => drop(socket.next().await),
        None => std::future::pending().await,
    }
}

/// Audio on its way to playback, with the cue to run as it starts.
type Chunk = Result<(Option<Cue>, Bytes), TtsError>;

/// Speaks a reply over `socket`: the audio to play, and the work that must run beside it.
///
/// Only the reply's first segment may run its cue here, because its audio is the first
/// audio. The provider does not mark where later segments begin, so the first later one
/// with a cue ends the socket's text and it and everything after it are spoken by HTTP
/// requests, which keep one audio stream per segment.
pub(super) fn speak(
    route: Arc<Route>,
    socket: Box<dyn SpeechSocket>,
    first: Spoken,
    segments: mpsc::UnboundedReceiver<Spoken>,
) -> (PcmStream, impl Future<Output = ()> + Send) {
    let (audio, heard) = mpsc::unbounded_channel::<Chunk>();
    let (rest, remainder) = oneshot::channel::<PcmStream>();
    let relay = Relay {
        route,
        socket,
        audio,
        unheard: Vec::new(),
        heard: false,
        finished: false,
        bytes: 0,
        started: Instant::now(),
        deadline: Instant::now() + FIRST_AUDIO_WAIT,
    };
    let heard = stream::unfold(heard, |mut heard| async move {
        heard.recv().await.map(|chunk| (chunk, heard))
    })
    .map_ok(|(cue, pcm)| {
        if let Some(cue) = cue {
            cue();
        }
        pcm
    });
    let remainder = stream::once(remainder)
        .filter_map(|rest| future::ready(rest.ok()))
        .flatten();
    (
        Box::pin(heard.chain(remainder)),
        relay.run(first, segments, rest),
    )
}

enum Event {
    Segment(Option<Spoken>),
    Audio(Result<Option<Bytes>, TtsError>),
    Late,
}

struct Relay {
    route: Arc<Route>,
    socket: Box<dyn SpeechSocket>,
    audio: mpsc::UnboundedSender<Chunk>,
    /// Text sent while no audio at all has come back; the only text that may be resent.
    unheard: Vec<Spoken>,
    heard: bool,
    finished: bool,
    bytes: usize,
    started: Instant,
    deadline: Instant,
}
impl Relay {
    async fn run(
        mut self,
        first: Spoken,
        mut segments: mpsc::UnboundedReceiver<Spoken>,
        rest: oneshot::Sender<PcmStream>,
    ) {
        let mut upcoming = None;
        let mut step = self.send(first).await;
        while step.is_ok() && !(self.heard && self.finished) {
            let event = tokio::select! { biased;
                segment = segments.recv(), if !self.finished => Event::Segment(segment),
                audio = self.route.authorized(self.socket.next()) => Event::Audio(audio),
                () = tokio::time::sleep_until(self.deadline) => Event::Late,
            };
            step = match event {
                Event::Segment(Some(segment)) if segment.cue.is_none() => self.send(segment).await,
                Event::Segment(segment) => {
                    upcoming = segment;
                    self.finish().await
                }
                Event::Audio(Ok(Some(pcm))) => self.hear(pcm),
                Event::Audio(Ok(None)) => Err(TtsError::MalformedAudio),
                Event::Audio(Err(error)) => Err(error),
                Event::Late if self.heard => self.finish().await,
                Event::Late => Err(TtsError::Timeout),
            };
        }
        let route = self.route.clone();
        if let Err(error) = step {
            let revoked = matches!(error, TtsError::Cancelled | TtsError::DisclosureRequired);
            if self.heard || revoked {
                let _ = self.audio.send(Err(error));
                return;
            }
            // Not one byte of audio came back, so nothing sent so far was heard.
            tracing::info!(
                generation = route.generation,
                stage = "socket_fallback",
                code = error.code(),
                "speech progress"
            );
            let mut texts = std::mem::take(&mut self.unheard);
            texts.extend(upcoming);
            drop(self);
            let _ = rest.send(Box::pin(requests(route, texts, segments).try_flatten()));
            return;
        }
        // Everything the socket was given is on its way. Request what follows it now, so
        // it is ready to play; its audio is not read, nor its cue run, before its turn.
        let follow = async move {
            let mut following = requests(route, upcoming.into_iter().collect(), segments);
            if let Some(next) = following.next().await {
                let following = stream::once(future::ready(next)).chain(following);
                let _ = rest.send(Box::pin(following.try_flatten()));
            }
            Ok(())
        };
        // A failed drain has already told playback, and abandons what would have followed.
        let _ = tokio::try_join!(self.drain(), follow);
    }

    async fn send(&mut self, segment: Spoken) -> Result<(), TtsError> {
        let sending = write(self.socket.send(&segment.text));
        let sent = self.route.authorized(sending).await;
        if self.heard {
            self.deadline = Instant::now() + IDLE_WAIT;
        } else {
            if self.unheard.is_empty() && sent.is_ok() {
                self.progress("first_text_sent");
                self.deadline = Instant::now() + FIRST_AUDIO_WAIT;
            }
            self.unheard.push(segment);
        }
        sent
    }

    async fn finish(&mut self) -> Result<(), TtsError> {
        self.finished = true;
        if self.heard {
            self.deadline = Instant::now() + TAIL_WAIT;
        }
        self.route.authorized(write(self.socket.finish())).await
    }

    fn hear(&mut self, pcm: Bytes) -> Result<(), TtsError> {
        self.bytes = self.bytes.saturating_add(pcm.len());
        if self.bytes > MAX_BYTES {
            return Err(TtsError::Limit);
        }
        let cue = if self.heard {
            None
        } else {
            self.heard = true;
            self.progress("first_audio_received");
            let first = std::mem::take(&mut self.unheard).into_iter().next();
            first.and_then(|first| first.cue)
        };
        let wait = if self.finished { TAIL_WAIT } else { IDLE_WAIT };
        self.deadline = Instant::now() + wait;
        // Playback that stopped listening also stops this work.
        let _ = self.audio.send(Ok((cue, pcm)));
        Ok(())
    }

    /// Passes on the remaining audio; playback moves on once this returns.
    async fn drain(mut self) -> Result<(), ()> {
        loop {
            let next = self.route.authorized(self.socket.next());
            let next = tokio::time::timeout_at(self.deadline, next).await;
            let step = match next.unwrap_or(Err(TtsError::Timeout)) {
                Ok(Some(pcm)) => self.hear(pcm),
                Ok(None) => return Ok(()),
                Err(error) => Err(error),
            };
            if let Err(error) = step {
                let _ = self.audio.send(Err(error));
                return Err(());
            }
        }
    }

    fn progress(&self, stage: &'static str) {
        tracing::info!(
            generation = self.route.generation,
            stage,
            elapsed_ms = self.started.elapsed().as_millis(),
            "speech progress"
        );
    }
}

async fn write(writing: impl Future<Output = Result<(), TtsError>>) -> Result<(), TtsError> {
    tokio::time::timeout(WRITE_WAIT, writing)
        .await
        .unwrap_or(Err(TtsError::Timeout))
}
