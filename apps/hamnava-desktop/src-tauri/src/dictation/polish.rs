//! Streams an LLM clean-up of a transcript into the focused field.
//!
//! Every chunk goes through the same guarded insert as plain dictation and
//! into the same field. If that field stays out of reach mid-sentence, typing
//! stops and the full text is handed back.

use std::{
    sync::{atomic::AtomicBool, Arc},
    time::{Duration, Instant},
};

use futures_util::{stream::BoxStream, StreamExt};
use hamnava_core::dictation_polish::{self, FieldProfile};
use hamnava_llm::Provider;
use hamnava_platform_windows::dictation::{DictationInsert, DictationTarget};
use tauri::{AppHandle, Manager};

use super::insert;

/// The first text must arrive this soon, or the take falls back.
const FIRST_TEXT: Duration = Duration::from_secs(4);
/// A stream that goes quiet this long is abandoned.
const STALL: Duration = Duration::from_secs(5);
/// Hard cap on one polished take.
const TOTAL: Duration = Duration::from_secs(30);
/// Flush once this much text has a word boundary...
const FLUSH_CHARS: usize = 24;
/// ...or once any whole word has waited this long.
const FLUSH_EVERY: Duration = Duration::from_millis(80);

pub(super) enum Polished {
    /// Everything was typed.
    Done,
    /// Typing stopped partway; holds the best full text there is.
    Stopped(String),
    /// Nothing was typed.
    Fallback,
}

/// The user's active provider, if its data disclosure allows dictation to use it.
pub(super) async fn provider(app: &AppHandle) -> Option<Arc<dyn Provider>> {
    let secrets = Arc::clone(&app.state::<crate::state::AppState>().secrets);
    tauri::async_runtime::spawn_blocking(move || {
        let config = hamnava_core::load_config(&hamnava_core::config_path()).ok()?;
        dictation_polish::disclosed_provider(&config.provider, secrets)
            .inspect_err(|error| tracing::warn!(%error, "dictation polish provider unavailable"))
            .ok()
            .flatten()
    })
    .await
    .ok()
    .flatten()
}

/// Streams the polished transcript into `target`, chunk by chunk.
pub(super) async fn stream_into(
    provider: &dyn Provider,
    target: &DictationTarget,
    transcript: &str,
    field: &FieldProfile,
    cancelled: &Arc<AtomicBool>,
) -> Polished {
    let started = Instant::now();
    let first_deadline = started + FIRST_TEXT;
    let opened = tokio::time::timeout_at(
        first_deadline.into(),
        dictation_polish::polish(provider, transcript, field),
    )
    .await;
    let Ok(Ok(mut stream)) = opened else {
        return Polished::Fallback;
    };
    let mut chunker = Chunker::new(field.line_breaks);
    let mut typed = false;
    let mut last_flush = Instant::now();
    loop {
        let wait = if typed {
            Instant::now() + STALL
        } else {
            first_deadline
        }
        .min(started + TOTAL);
        let delta = match tokio::time::timeout_at(wait.into(), stream.next()).await {
            Ok(Some(Ok(delta))) => delta,
            Ok(None) => break,
            Ok(Some(Err(error))) => {
                tracing::warn!(%error, "dictation polish stream failed");
                return if typed {
                    // The reply is cut short; the transcript has every word.
                    Polished::Stopped(transcript.to_owned())
                } else {
                    Polished::Fallback
                };
            }
            Err(_) if typed => return Polished::Stopped(transcript.to_owned()),
            Err(_) => return Polished::Fallback,
        };
        if cancelled.load(std::sync::atomic::Ordering::Acquire) {
            return Polished::Done;
        }
        chunker.push(&delta);
        let min = if last_flush.elapsed() >= FLUSH_EVERY {
            1
        } else {
            FLUSH_CHARS
        };
        if let Some(chunk) = chunker.take(min) {
            if let Some(stopped) =
                type_chunk(target, chunk, cancelled, typed, &mut stream, &mut chunker).await
            {
                return stopped;
            }
            typed = true;
            last_flush = Instant::now();
        }
    }
    match chunker.finish() {
        Some(rest) => {
            if let Some(stopped) =
                type_chunk(target, rest, cancelled, typed, &mut stream, &mut chunker).await
            {
                return stopped;
            }
            Polished::Done
        }
        None if typed => Polished::Done,
        None => Polished::Fallback,
    }
}

/// Types one chunk. If that fails partway, drains the rest to hand back the full text.
async fn type_chunk(
    target: &DictationTarget,
    chunk: String,
    cancelled: &Arc<AtomicBool>,
    typed: bool,
    stream: &mut BoxStream<'static, Result<String, hamnava_llm::ProviderError>>,
    chunker: &mut Chunker,
) -> Option<Polished> {
    match insert::into_target(target, &chunk, cancelled).await {
        DictationInsert::Inserted => None,
        DictationInsert::Refused if !typed => Some(Polished::Fallback),
        _ => {
            let drain_until = Instant::now() + STALL;
            while let Ok(Some(Ok(delta))) =
                tokio::time::timeout_at(drain_until.into(), stream.next()).await
            {
                chunker.push(&delta);
            }
            Some(Polished::Stopped(chunker.text()))
        }
    }
}

/// Accumulates deltas and releases text only at word boundaries.
struct Chunker {
    line_breaks: bool,
    all: String,
    pending: String,
    started: bool,
}

impl Chunker {
    const fn new(line_breaks: bool) -> Self {
        Self {
            line_breaks,
            all: String::new(),
            pending: String::new(),
            started: false,
        }
    }

    /// Adds a delta, turning control characters the field can't take into spaces.
    fn push(&mut self, delta: &str) {
        for c in delta.chars() {
            let c = match c {
                '\r' => continue,
                '\n' if self.line_breaks => '\n',
                c if c.is_control() => ' ',
                c => c,
            };
            self.all.push(c);
            self.pending.push(c);
        }
        if !self.started {
            let trimmed = self.pending.trim_start();
            if trimmed.len() != self.pending.len() {
                self.pending = trimmed.to_owned();
            }
        }
    }

    /// Takes complete words once at least `min` bytes end on whitespace.
    fn take(&mut self, min: usize) -> Option<String> {
        let boundary = self
            .pending
            .char_indices()
            .rev()
            .find(|(_, c)| c.is_whitespace())
            .map(|(index, c)| index + c.len_utf8())?;
        if boundary < min || self.pending.get(..boundary)?.trim().is_empty() {
            return None;
        }
        let rest = self.pending.split_off(boundary);
        self.started = true;
        Some(std::mem::replace(&mut self.pending, rest))
    }

    /// Takes whatever remains, without trailing whitespace.
    fn finish(&mut self) -> Option<String> {
        let rest = std::mem::take(&mut self.pending);
        let rest = rest.trim_end();
        (!rest.is_empty()).then(|| rest.to_owned())
    }

    /// Everything received so far.
    fn text(&self) -> String {
        self.all.trim().to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::Chunker;

    #[test]
    fn dictation_polish_chunks_only_at_word_boundaries() {
        let mut chunker = Chunker::new(false);
        chunker.push("  Hel");
        assert_eq!(chunker.take(1), None);
        chunker.push("lo wor");
        assert_eq!(chunker.take(1).as_deref(), Some("Hello "));
        chunker.push("ld.");
        assert_eq!(chunker.take(1), None);
        assert_eq!(chunker.finish().as_deref(), Some("world."));
        assert_eq!(chunker.text(), "Hello world.");
    }

    #[test]
    fn dictation_polish_waits_for_enough_text_unless_told_otherwise() {
        let mut chunker = Chunker::new(false);
        chunker.push("Hi there ");
        assert_eq!(chunker.take(24), None);
        assert_eq!(chunker.take(1).as_deref(), Some("Hi there "));
    }

    #[test]
    fn dictation_polish_keeps_breaks_only_where_the_field_takes_them() {
        let mut single = Chunker::new(false);
        single.push("one\r\ntwo\tthree");
        assert_eq!(single.finish().as_deref(), Some("one two three"));
        let mut multi = Chunker::new(true);
        multi.push("- one\r\n- two");
        assert_eq!(multi.finish().as_deref(), Some("- one\n- two"));
    }
}
