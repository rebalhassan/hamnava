//! Times local dictation engines on a 16 kHz mono WAV.
//!
//! ```text
//! cargo run --release -p hamnava-audio --features cohere --example dictation_bench -- \
//!     --wav tests/fixtures/speech-en.wav --repeat 1 --runs 5 \
//!     cohere=path/to/cohere-transcribe-2.0-nano-Q8_0.gguf \
//!     whisper=path/to/ggml-small.en-q5_1.bin
//! ```
//!
//! `--repeat N` concatenates the clip N times (with 0.5 s gaps) to emulate a
//! longer dictation. Both engines run in one process on purpose: it proves the
//! two ggml builds coexist in a single binary, as they must in the desktop app.
#![allow(clippy::print_stdout, clippy::cast_precision_loss)] // A CLI report.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use hamnava_audio::cohere::{CohereRecognizer, CohereTuning};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;

enum Engine {
    Cohere(PathBuf),
    Whisper(PathBuf),
}

fn main() -> Fallible<()> {
    let mut wav = PathBuf::from("tests/fixtures/speech-en.wav");
    let mut repeat = 1_usize;
    let mut language = Some("en".to_owned());
    let mut runs = 5_usize;
    let mut tuning = CohereTuning::default();
    let mut engines = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--wav" => wav = args.next().ok_or("--wav needs a path")?.into(),
            "--lang" => {
                language = Some(args.next().ok_or("--lang needs a code or auto")?)
                    .filter(|code| code != "auto");
            }
            "--repeat" => repeat = args.next().ok_or("--repeat needs N")?.parse()?,
            "--runs" => runs = args.next().ok_or("--runs needs N")?.parse()?,
            "--threads" => tuning.threads = args.next().ok_or("--threads needs N")?.parse()?,
            "--spec" => tuning.spec_drafts = args.next().ok_or("--spec needs N")?.parse()?,
            other => match other.split_once('=') {
                Some(("cohere", path)) => engines.push(Engine::Cohere(path.into())),
                Some(("whisper", path)) => engines.push(Engine::Whisper(path.into())),
                _ => return Err(format!("unrecognised argument {other}").into()),
            },
        }
    }
    let pcm = load_clip(&wav, repeat)?;
    let seconds = pcm.len() as f64 / 16_000.0;
    println!(
        "clip: {} x{repeat} = {seconds:.2} s audio, {runs} warm runs",
        wav.display()
    );
    println!(
        "threads available: {}",
        std::thread::available_parallelism().map_or(0, std::num::NonZeroUsize::get)
    );
    for engine in engines {
        match engine {
            Engine::Cohere(path) => {
                bench_cohere(&path, tuning, language.clone(), &pcm, seconds, runs)?
            }
            Engine::Whisper(path) => bench_whisper(&path, &pcm, seconds, runs)?,
        }
    }
    Ok(())
}

fn load_clip(path: &Path, repeat: usize) -> Fallible<Vec<f32>> {
    let reader = hound::WavReader::open(path)?;
    let spec = reader.spec();
    if (spec.sample_rate, spec.channels) != (16_000, 1) {
        return Err("expected a 16 kHz mono WAV".into());
    }
    let clip: Vec<f32> = reader
        .into_samples::<i16>()
        .map(|sample| sample.map(|value| f32::from(value) / 32_768.0))
        .collect::<Result<_, _>>()?;
    let mut pcm = Vec::with_capacity((clip.len() + 8_000) * repeat);
    for index in 0..repeat {
        if index > 0 {
            pcm.extend(std::iter::repeat(0.0).take(8_000));
        }
        pcm.extend_from_slice(&clip);
    }
    Ok(pcm)
}

fn report(
    name: &str,
    load: Duration,
    cold: Duration,
    mut warm: Vec<Duration>,
    seconds: f64,
    text: &str,
) {
    warm.sort_unstable();
    let median = warm.get(warm.len() / 2).copied().unwrap_or(cold);
    let best = warm.first().copied().unwrap_or(cold);
    println!("\n== {name}");
    println!("  load        {:>8.0} ms", load.as_secs_f64() * 1e3);
    println!("  first run   {:>8.0} ms", cold.as_secs_f64() * 1e3);
    println!(
        "  warm median {:>8.0} ms   best {:.0} ms   ({:.1}x realtime)",
        median.as_secs_f64() * 1e3,
        best.as_secs_f64() * 1e3,
        seconds / median.as_secs_f64()
    );
    println!("  text: {text}");
}

fn bench_cohere(
    path: &Path,
    tuning: CohereTuning,
    language: Option<String>,
    pcm: &[f32],
    seconds: f64,
    runs: usize,
) -> Fallible<()> {
    let started = Instant::now();
    let mut recognizer = CohereRecognizer::load_tuned(path, tuning)?;
    recognizer.set_language(language);
    let load = started.elapsed();
    let started = Instant::now();
    let text = recognizer.transcribe(pcm)?.unwrap_or_default();
    let cold = started.elapsed();
    let mut warm = Vec::with_capacity(runs);
    for _ in 0..runs {
        let started = Instant::now();
        recognizer.transcribe(pcm)?;
        warm.push(started.elapsed());
    }
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    report(
        &format!(
            "cohere  {name} threads={} spec={}",
            tuning.threads, tuning.spec_drafts
        ),
        load,
        cold,
        warm,
        seconds,
        &text,
    );
    Ok(())
}

fn bench_whisper(path: &Path, pcm: &[f32], seconds: f64, runs: usize) -> Fallible<()> {
    let started = Instant::now();
    let context = WhisperContext::new_with_params(
        path.to_str().ok_or("non-UTF-8 path")?,
        WhisperContextParameters::default(),
    )?;
    let mut state = context.create_state()?;
    let load = started.elapsed();
    let threads = std::thread::available_parallelism()
        .map_or(4, std::num::NonZeroUsize::get)
        .min(8);
    let mut decode = || -> Fallible<String> {
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_language(Some("en"));
        params.set_n_threads(i32::try_from(threads)?);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_special(false);
        params.set_print_timestamps(false);
        params.set_no_context(true);
        state.full(params, pcm)?;
        let mut text = String::new();
        for segment in 0..state.full_n_segments()? {
            text.push_str(&state.full_get_segment_text(segment)?);
        }
        Ok(text.trim().to_owned())
    };
    let started = Instant::now();
    let text = decode()?;
    let cold = started.elapsed();
    let mut warm = Vec::with_capacity(runs);
    for _ in 0..runs {
        let started = Instant::now();
        decode()?;
        warm.push(started.elapsed());
    }
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    report(&format!("whisper {name}"), load, cold, warm, seconds, &text);
    Ok(())
}
