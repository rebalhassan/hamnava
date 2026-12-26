//! Spike S6: can a request body be held open while the user speaks?
//!
//! Sends the same vision request three ways and times each from "the
//! transcript is ready" to response headers, `message_start` and the first
//! `text_delta`:
//!
//! - `baseline`: one ordinary POST (upload is on the clock).
//! - `held(h)`: everything but the transcript is streamed, the body pauses
//!   `h` seconds, then the transcript closes it (only the tail is on the clock).
//! - `prewarm`: a 1-token request caches the prefix, then an ordinary POST.
//!
//! Without `ANTHROPIC_API_KEY` only a keyless probe runs: it shows whether
//! the edge answers before the body is complete. Prints timings only.
use std::error::Error;
use std::io::Cursor;
use std::time::{Duration, Instant};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use bytes::Bytes;
use futures_util::StreamExt as _;
use tokio::sync::mpsc;

const URL: &str = "https://api.anthropic.com/v1/messages";
const TRANSCRIPT: &str = "Describe this image in five words.";

type Fallible<T> = Result<T, Box<dyn Error + Send + Sync>>;

/// Milliseconds from "transcript ready" to each mark; `None` if never seen.
#[derive(Default, Debug)]
struct Marks {
    status: u16,
    headers: Option<u128>,
    message_start: Option<u128>,
    first_text: Option<u128>,
    cache_read: Option<u64>,
    /// Headers arrived before the tail was sent (held runs only).
    answered_early: bool,
    /// Milliseconds after opening at which a held request ended on its own.
    ended_early: Option<u128>,
    error: Option<String>,
}

fn env_or(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_owned())
}

/// A valid JPEG whose content varies with `seed`, so no two runs share a cache entry.
fn jpeg(seed: u64) -> Fallible<Vec<u8>> {
    let (width, height, block) = (1280u32, 720u32, 6u32);
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let (cols, rows) = (width.div_ceil(block), height.div_ceil(block));
    let cells: Vec<[u8; 3]> = (0..cols * rows)
        .map(|_| {
            let value = next().to_le_bytes();
            [value[0], value[1], value[2]]
        })
        .collect();
    let image = image::RgbImage::from_fn(width, height, |x, y| {
        let index = (y / block) * cols + (x / block);
        image::Rgb(cells.get(index as usize).copied().unwrap_or([0, 0, 0]))
    });
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut bytes), 60)
        .encode_image(&image)?;
    Ok(bytes)
}

/// The body split at the transcript: `(first, second)`.
fn body(model: &str, seed: u64, max_tokens: u32, cache: bool) -> Fallible<(Bytes, Bytes)> {
    // Roughly the size of a real system prompt with tool definitions, and
    // large enough to clear every model's minimum cacheable prefix.
    let system = "You are a terse assistant. Answer in at most five words. ".repeat(400);
    let image = STANDARD.encode(jpeg(seed)?);
    let marker = if cache {
        r#","cache_control":{"type":"ephemeral"}"#
    } else {
        ""
    };
    let first = format!(
        concat!(
            r#"{{"model":{model},"max_tokens":{max_tokens},"stream":true,"#,
            r#""thinking":{{"type":"disabled"}},"#,
            r#""system":[{{"type":"text","text":{system}}}],"#,
            r#""messages":[{{"role":"user","content":["#,
            // Ends between two array elements, where JSON allows whitespace:
            // the trickle runs pad the pause with spaces from here.
            r#"{{"type":"image","source":{{"type":"base64","media_type":"image/jpeg","data":"{image}"}}{marker}}},"#,
        ),
        model = serde_json::to_string(model)?,
        max_tokens = max_tokens,
        system = serde_json::to_string(&system)?,
        image = image,
        marker = marker,
    );
    let second = format!(r#"{{"type":"text","text":"{TRANSCRIPT}"}}]}}]}}"#);
    Ok((Bytes::from(first), Bytes::from(second)))
}

fn request(client: &reqwest::Client, key: &str, body: reqwest::Body) -> reqwest::RequestBuilder {
    client
        .post(URL)
        .header("x-api-key", key)
        .header("anthropic-version", "2023-06-01")
        .header("content-type", "application/json")
        .body(body)
}

/// Reads the reply, stamping each mark relative to `ready`.
async fn read(response: reqwest::Response, ready: Instant, marks: &mut Marks) {
    marks.status = response.status().as_u16();
    marks.headers = Some(ready.elapsed().as_millis());
    let ok = response.status().is_success();
    let mut stream = response.bytes_stream();
    let mut text = String::new();
    while let Some(chunk) = stream.next().await {
        let chunk = match chunk {
            Ok(chunk) => chunk,
            Err(error) => {
                marks.error = Some(format!("reply stream: {error}"));
                return;
            }
        };
        text.push_str(&String::from_utf8_lossy(&chunk));
        if !ok {
            continue;
        }
        if marks.message_start.is_none() && text.contains("\"message_start\"") {
            marks.message_start = Some(ready.elapsed().as_millis());
        }
        if marks.cache_read.is_none() {
            marks.cache_read = text
                .split("\"cache_read_input_tokens\":")
                .nth(1)
                .and_then(|rest| {
                    rest.chars()
                        .take_while(char::is_ascii_digit)
                        .collect::<String>()
                        .parse()
                        .ok()
                });
        }
        if marks.first_text.is_none() && text.contains("\"text_delta\"") {
            marks.first_text = Some(ready.elapsed().as_millis());
        }
    }
    if !ok {
        // Error type only; never the whole body.
        let kind = text
            .split("\"type\":\"")
            .nth(2)
            .and_then(|rest| rest.split('"').next())
            .unwrap_or("unknown");
        marks.error = Some(format!("http {}: {kind}", marks.status));
    }
}

async fn baseline(
    client: &reqwest::Client,
    key: &str,
    model: &str,
    seed: u64,
    max_tokens: u32,
    cache: bool,
) -> Marks {
    let mut marks = Marks::default();
    let (first, second) = match body(model, seed, max_tokens, cache) {
        Ok(parts) => parts,
        Err(error) => {
            marks.error = Some(error.to_string());
            return marks;
        }
    };
    let whole = [first, second].concat();
    let ready = Instant::now();
    match request(client, key, whole.into()).send().await {
        Ok(response) => read(response, ready, &mut marks).await,
        Err(error) => marks.error = Some(format!("send: {error}")),
    }
    marks
}

/// Streams the first part, pauses `hold`, then sends the tail. With `trickle`,
/// one space is sent at that interval during the pause.
async fn held(
    client: &reqwest::Client,
    key: &str,
    model: &str,
    seed: u64,
    hold: Duration,
    trickle: Option<Duration>,
) -> Marks {
    let mut marks = Marks::default();
    let (first, second) = match body(model, seed, 64, false) {
        Ok(parts) => parts,
        Err(error) => {
            marks.error = Some(error.to_string());
            return marks;
        }
    };
    let (sender, receiver) = mpsc::channel::<Result<Bytes, std::io::Error>>(2);
    let stream = futures_util::stream::unfold(receiver, |mut receiver| async move {
        receiver.recv().await.map(|item| (item, receiver))
    });
    let mut pending = tokio::spawn(request(client, key, reqwest::Body::wrap_stream(stream)).send());
    let opened = Instant::now();
    if sender.send(Ok(first)).await.is_err() {
        marks.error = Some("request ended before the first part was taken".into());
    }
    let deadline = tokio::time::sleep(hold);
    tokio::pin!(deadline);
    let mut tick = tokio::time::interval(trickle.unwrap_or(Duration::from_secs(86_400)));
    tick.tick().await; // the first tick is immediate
    let early = loop {
        tokio::select! {
            () = &mut deadline => break None,
            result = &mut pending => break Some(result),
            _ = tick.tick(), if trickle.is_some() => {
                let _ = sender.send(Ok(Bytes::from_static(b" "))).await;
            }
        }
    };
    let ready = Instant::now();
    let (result, tail_sent) = if let Some(result) = early {
        marks.answered_early = true;
        marks.ended_early = Some(opened.elapsed().as_millis());
        (result, false)
    } else {
        let tail_sent = sender.send(Ok(second)).await.is_ok();
        drop(sender);
        (pending.await, tail_sent)
    };
    match result {
        Ok(Ok(response)) => read(response, ready, &mut marks).await,
        Ok(Err(error)) => {
            marks.error = Some(format!(
                "send (tail delivered: {tail_sent}): {}",
                chain(&error)
            ));
        }
        Err(error) => marks.error = Some(format!("task: {error}")),
    }
    marks
}

/// An error and every cause beneath it; the top-level message alone hides the reset reason.
fn chain(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(" <- ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

fn show(label: &str, marks: &Marks) {
    let cell = |value: Option<u128>| value.map_or_else(|| "-".to_owned(), |ms| ms.to_string());
    println!(
        "| {label} | {} | {} | {} | {} | {} | {} | {} | {} |",
        marks.status,
        cell(marks.headers),
        cell(marks.message_start),
        cell(marks.first_text),
        marks
            .cache_read
            .map_or_else(|| "-".to_owned(), |n| n.to_string()),
        if marks.answered_early { "yes" } else { "no" },
        cell(marks.ended_early),
        marks.error.as_deref().unwrap_or(""),
    );
}

#[tokio::main]
async fn main() -> Fallible<()> {
    let key = std::env::var("ANTHROPIC_API_KEY")
        .ok()
        .filter(|key| !key.trim().is_empty());
    let model = env_or("SPIKE_MODEL", "claude-haiku-5-5");
    let reps: u64 = env_or("SPIKE_REPS", "5").parse()?;
    let holds: Vec<u64> = env_or("SPIKE_HOLDS", "2,5,10,20,40")
        .split(',')
        .map(|hold| hold.trim().parse())
        .collect::<Result<_, _>>()?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(90))
        .build()?;
    let (first, second) = body(&model, 0, 64, false)?;
    println!(
        "model: {model}; first part {} bytes; tail {} bytes",
        first.len(),
        second.len()
    );

    // One throwaway request so every timed run starts on a live connection.
    let started = Instant::now();
    let warm = client.head("https://api.anthropic.com/").send().await;
    println!(
        "connection warm-up: {} ms ({})",
        started.elapsed().as_millis(),
        warm.map_or_else(|error| error.to_string(), |r| format!("{:?}", r.version())),
    );

    println!("| run | status | headers ms | message_start ms | first text ms | cache read | answered before tail | ended early at ms | error |");
    println!("|---|---|---|---|---|---|---|---|---|");
    let modes = env_or("SPIKE_MODES", "baseline,held,trickle,prewarm");
    let on = |mode: &str| modes.split(',').any(|item| item.trim() == mode);
    let trickle = Duration::from_secs(env_or("SPIKE_TRICKLE_SECS", "3").parse()?);
    let Some(key) = key else {
        let marks = held(
            &client,
            "sk-ant-spike-invalid",
            &model,
            1,
            Duration::from_secs(5),
            None,
        )
        .await;
        show("keyless held(5)", &marks);
        println!("\nNo ANTHROPIC_API_KEY set: only the keyless probe ran.");
        return Ok(());
    };
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let mut fresh = || {
        seed = seed.wrapping_add(1);
        seed
    };
    for rep in 0..reps {
        if !on("baseline") {
            break;
        }
        show(
            &format!("baseline #{rep}"),
            &baseline(&client, &key, &model, fresh(), 64, false).await,
        );
    }
    for (mode, pace) in [("held", None), ("trickle", Some(trickle))] {
        if !on(mode) {
            continue;
        }
        for &hold in &holds {
            for rep in 0..reps {
                let marks = held(
                    &client,
                    &key,
                    &model,
                    fresh(),
                    Duration::from_secs(hold),
                    pace,
                )
                .await;
                show(&format!("{mode}({hold}) #{rep}"), &marks);
            }
        }
    }
    for rep in 0..reps {
        if !on("prewarm") {
            break;
        }
        let image = fresh();
        let warm = baseline(&client, &key, &model, image, 1, true).await;
        show(&format!("prewarm write #{rep}"), &warm);
        show(
            &format!("prewarm read #{rep}"),
            &baseline(&client, &key, &model, image, 64, true).await,
        );
    }
    Ok(())
}
