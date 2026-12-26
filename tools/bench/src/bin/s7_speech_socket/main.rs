//! Spike S7: is one pre-opened speech socket faster than one POST per sentence?
//!
//! Feeds the same three sentences, one every 400 ms, to the app's own `ElevenLabs`
//! provider in two ways and times audio from "first sentence available":
//!
//! - `post`: one HTTPS request per sentence, two in flight, as the app did before.
//! - `socket`: one streaming-input `WebSocket`, opened before the first sentence.
//!
//! Audio is read as fast as it arrives; nothing is played. Prints timings only.
use std::error::Error;
use std::time::{Duration, Instant};

use futures_util::{stream, StreamExt as _, TryStreamExt as _};
use hamnava_audio::tts::{ElevenLabsProvider, SpokenText, TtsProvider, VoiceId};
use hamnava_audio::TtsError;
use hamnava_net::NetClient;
use hamnava_secrets::Secret;
use tokio::sync::mpsc;

const SENTENCES: [&str; 3] = [
    "The settings you want are in the top right corner of this window.",
    "Open the second tab, and you will see a switch labelled notifications.",
    "Turn it off, and the sounds will stop straight away.",
];
const PACE: Duration = Duration::from_millis(400);

type Fallible<T> = Result<T, Box<dyn Error + Send + Sync>>;

/// Milliseconds after the first sentence was available, and the audio received.
struct Marks {
    first: u128,
    last: u128,
    bytes: usize,
}

struct Clock {
    ready: Instant,
    first: Option<u128>,
    last: u128,
    bytes: usize,
}
impl Clock {
    fn start() -> Self {
        Self {
            ready: Instant::now(),
            first: None,
            last: 0,
            bytes: 0,
        }
    }
    fn heard(&mut self, bytes: usize) {
        self.last = self.ready.elapsed().as_millis();
        self.first.get_or_insert(self.last);
        self.bytes += bytes;
    }
    fn marks(self) -> Result<Marks, TtsError> {
        Ok(Marks {
            first: self.first.ok_or(TtsError::MalformedAudio)?,
            last: self.last,
            bytes: self.bytes,
        })
    }
}

fn texts() -> Result<Vec<SpokenText>, TtsError> {
    SENTENCES
        .iter()
        .map(|text| SpokenText::from_reply((*text).to_owned())?.ok_or(TtsError::Rejected))
        .collect()
}

/// Delivers a sentence now and then one every [`PACE`], as a streaming model would.
async fn feed(texts: Vec<SpokenText>, sender: mpsc::UnboundedSender<SpokenText>) {
    for (index, text) in texts.into_iter().enumerate() {
        if index > 0 {
            tokio::time::sleep(PACE).await;
        }
        if sender.send(text).is_err() {
            return;
        }
    }
}

async fn post(provider: &dyn TtsProvider, key: &str, voice: &VoiceId) -> Result<Marks, TtsError> {
    let (sender, receiver) = mpsc::unbounded_channel();
    let texts = texts()?;
    let mut clock = Clock::start();
    let audio = stream::unfold(receiver, |mut receiver| async move {
        receiver.recv().await.map(|text| (text, receiver))
    })
    .map(|text| provider.synthesize(Secret::new(key.to_owned()), voice.clone(), text))
    .buffered(2)
    .try_flatten();
    let listen = async {
        tokio::pin!(audio);
        while let Some(pcm) = audio.try_next().await? {
            clock.heard(pcm.len());
        }
        clock.marks()
    };
    tokio::join!(feed(texts, sender), listen).1
}

/// Also returns how long the socket took to open, which is off the clock.
async fn socket(
    provider: &dyn TtsProvider,
    key: &str,
    voice: &VoiceId,
) -> Result<(Marks, u128), TtsError> {
    let opening = Instant::now();
    let mut socket = provider
        .open_socket(Secret::new(key.to_owned()), voice.clone())
        .await?
        .ok_or(TtsError::Unavailable)?;
    let opened = opening.elapsed().as_millis();
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let texts = texts()?;
    let mut clock = Clock::start();
    let speak = async {
        let mut open = true;
        loop {
            tokio::select! { biased;
                text = receiver.recv(), if open => match text {
                    Some(text) => socket.send(&text).await?,
                    None => {
                        open = false;
                        socket.finish().await?;
                    }
                },
                pcm = socket.next() => match pcm? {
                    Some(pcm) => clock.heard(pcm.len()),
                    None => return clock.marks(),
                },
            }
        }
    };
    let marks = tokio::join!(feed(texts, sender), speak).1?;
    Ok((marks, opened))
}

fn show(label: &str, marks: &Result<Marks, TtsError>, opened: Option<u128>) {
    let opened = opened.map_or_else(|| "-".to_owned(), |ms| ms.to_string());
    match marks {
        Ok(marks) => println!(
            "| {label} | {opened} | {} | {} | {} |  |",
            marks.first, marks.last, marks.bytes
        ),
        Err(error) => println!("| {label} | {opened} | - | - | - | {} |", error.code()),
    }
}

fn median(mut values: Vec<u128>) -> String {
    values.sort_unstable();
    values
        .get(values.len() / 2)
        .map_or_else(|| "-".to_owned(), u128::to_string)
}

fn setting(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
}

#[tokio::main]
async fn main() -> Fallible<()> {
    let (Some(key), Some(voice)) = (
        setting("ELEVENLABS_API_KEY"),
        setting("ELEVENLABS_VOICE_ID"),
    ) else {
        println!("Set ELEVENLABS_API_KEY and ELEVENLABS_VOICE_ID, then run:");
        println!("  cargo run -p bench --bin s7_speech_socket");
        println!("Optional: SPIKE_REPS (default 5). Every run is billed by ElevenLabs.");
        return Ok(());
    };
    let voice = VoiceId::parse(voice)?;
    let reps: usize = setting("SPIKE_REPS").map_or(Ok(5), |reps| reps.parse())?;
    let provider = ElevenLabsProvider::new(NetClient::shared()?);
    let characters: usize = SENTENCES.iter().map(|text| text.chars().count()).sum();
    println!(
        "{reps} runs each way, about {} characters billed. The first POST also connects.",
        characters * reps * 2
    );
    println!("| run | socket open ms | first audio ms | last audio ms | bytes | error |");
    println!("|---|---|---|---|---|---|");
    let (mut posts, mut sockets) = (Vec::new(), Vec::new());
    for rep in 0..reps {
        let marks = post(&provider, &key, &voice).await;
        show(&format!("post #{rep}"), &marks, None);
        posts.extend(marks.ok());
        let (marks, opened) = match socket(&provider, &key, &voice).await {
            Ok((marks, opened)) => (Ok(marks), Some(opened)),
            Err(error) => (Err(error), None),
        };
        show(&format!("socket #{rep}"), &marks, opened);
        sockets.extend(marks.ok());
    }
    println!();
    for (label, runs) in [("post", posts), ("socket", sockets)] {
        println!(
            "{label}: median first audio {} ms, median last audio {} ms",
            median(runs.iter().map(|run| run.first).collect()),
            median(runs.iter().map(|run| run.last).collect()),
        );
    }
    Ok(())
}
