//! S5 spike: grab a single frame from the `ScreenCast` portal fast enough
//! for the Talk flow, and prove — via strace, not assertion — that no temp
//! file is ever created in the process. See
//! `docs/adr/0005-c4-screen-capture.md` for the outcome
//! and `tools/bench/s5-results.md` for where to record numbers.
//!
//! strace verification (external tool, not done in-process — run this
//! wrapping the binary, then grep the log for any path under /tmp,
//! $XDG_CACHE_HOME, or the app data dir this app doesn't already own):
//!   strace -f -e trace=open,openat,creat,unlink \
//!     -o /tmp/s5-strace.log \
//!     ./target/debug/s5_screencast_capture cycles 20
//!
//! Run modes:
//!   s5_screencast_capture single       # one capture, print latency + size
//!   s5_screencast_capture cycles N     # N captures in one process — the
//!                                      # restore_token from cycle 1 is
//!                                      # reused in-process for cycles 2..N,
//!                                      # so only the first should prompt

use std::cell::RefCell;
use std::env;
use std::io::Cursor;
use std::rc::Rc;
use std::time::{Duration, Instant};

use ashpd::desktop::screencast::{CursorMode, Screencast, SourceType};
use ashpd::desktop::PersistMode;

use pipewire::context::ContextBox;
use pipewire::main_loop::MainLoopBox;
use pipewire::spa::param::format::{FormatProperties, MediaSubtype, MediaType};
use pipewire::spa::param::ParamType;
use pipewire::spa::pod::deserialize::PodDeserializer;
use pipewire::spa::pod::serialize::PodSerializer;
use pipewire::spa::pod::{object, property, Pod, Value};
use pipewire::spa::utils::{Direction, SpaTypes};
use pipewire::stream::{StreamBox, StreamFlags};

fn serialize_pod(value: &Value) -> Vec<u8> {
    let (cursor, _len) =
        PodSerializer::serialize(Cursor::new(Vec::new()), value).expect("serialize pod");
    cursor.into_inner()
}

/// Pulls (width, height) out of a negotiated `SPA_PARAM_Format` pod's
/// `SPA_FORMAT_VIDEO_size` property. Best-effort — `None` if the pod
/// doesn't parse the way we expect.
fn video_size_from_format_pod(pod: &Pod) -> Option<(u32, u32)> {
    let (_, value) = PodDeserializer::deserialize_from::<Value>(pod.as_bytes()).ok()?;
    let Value::Object(object) = value else {
        return None;
    };
    object.properties.into_iter().find_map(|prop| {
        if prop.key != FormatProperties::VideoSize.as_raw() {
            return None;
        }
        match prop.value {
            Value::Rectangle(rect) => Some((rect.width, rect.height)),
            _ => None,
        }
    })
}

struct CaptureResult {
    elapsed: Duration,
    frame_bytes: u32,
    video_size: Option<(u32, u32)>,
}

/// Connects to PipeWire, grabs exactly one buffer's worth of data, then
/// quits the loop and returns — a bounded single-shot capture, not a
/// forever-running stream like the S2 spike. `mainloop.quit()` is called
/// from inside the `process` callback, safe because it runs on the same
/// thread that's blocked in `mainloop.run()` below, not a different one.
///
/// Blocking — must run on a dedicated thread (`spawn_blocking`), same
/// reasoning as S2: PipeWire's mainloop is synchronous and not tokio-aware.
fn capture_one_frame_blocking(
    pw_fd: std::os::fd::OwnedFd,
    node_id: u32,
) -> Result<CaptureResult, Box<dyn std::error::Error + Send + Sync>> {
    let start = Instant::now();
    let mainloop = Rc::new(MainLoopBox::new(None)?);
    let context = ContextBox::new(mainloop.loop_(), None)?;
    let core = context.connect_fd(pw_fd, None)?;

    let stream = StreamBox::new(
        &core,
        "screencast-frame-grab",
        pipewire::properties::properties! {
            *pipewire::keys::MEDIA_TYPE => "Video",
            *pipewire::keys::MEDIA_CATEGORY => "Capture",
            *pipewire::keys::MEDIA_ROLE => "Screen",
        },
    )?;

    let result: Rc<RefCell<Option<CaptureResult>>> = Rc::new(RefCell::new(None));
    let result_cb = Rc::clone(&result);
    let video_size: Rc<RefCell<Option<(u32, u32)>>> = Rc::new(RefCell::new(None));
    // Two independent closures both need a handle to `video_size` — each
    // needs its own clone of the Rc, not the same one moved into both.
    let video_size_param_changed = Rc::clone(&video_size);
    let video_size_process = Rc::clone(&video_size);
    let mainloop_cb = Rc::clone(&mainloop);

    let mut process_calls = 0u32;
    let _listener = stream
        .add_local_listener::<()>()
        .state_changed(|_stream, _user_data, old, new| {
            println!("stream state: {old:?} -> {new:?}");
        })
        .param_changed(move |_stream, _user_data, id, pod| {
            println!(
                "param_changed: id={id} (Format={})",
                id == ParamType::Format.as_raw()
            );
            if id == ParamType::Format.as_raw() {
                if let Some(pod) = pod {
                    *video_size_param_changed.borrow_mut() = video_size_from_format_pod(pod);
                }
            }
        })
        .process(move |stream, _| {
            process_calls += 1;
            if result_cb.borrow().is_some() {
                return; // already captured this cycle, ignore further buffers
            }
            let Some(mut buffer) = stream.dequeue_buffer() else {
                println!("process #{process_calls}: dequeue_buffer() returned None");
                return;
            };
            let Some(data) = buffer.datas_mut().first_mut() else {
                println!("process #{process_calls}: buffer had no datas entries");
                return;
            };
            let frame_bytes = data.chunk().size();
            println!("process #{process_calls}: got buffer, frame_bytes={frame_bytes}");
            *result_cb.borrow_mut() = Some(CaptureResult {
                elapsed: start.elapsed(),
                frame_bytes,
                video_size: *video_size_process.borrow(),
            });
            mainloop_cb.quit();
        })
        .register()?;

    let format_bytes = serialize_pod(&Value::Object(object! {
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        property!(FormatProperties::MediaType, Id, MediaType::Video),
        property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
    }));
    let mut params = vec![Pod::from_bytes(&format_bytes).expect("valid format pod")];
    stream.connect(
        Direction::Input,
        Some(node_id),
        StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS,
        &mut params,
    )?;

    mainloop.run(); // returns once the process callback above calls quit()

    // Not Rc::try_unwrap: `_listener` is still alive here and still holds
    // its own clone of `result` inside the process closure, so strong_count
    // is 2, not 1 — try_unwrap would (and did) spuriously fail even after a
    // real successful capture. Reach into the RefCell instead; that works
    // regardless of how many Rc clones are still around.
    //
    // Bound to `captured` rather than returned directly: as a tail
    // expression, the RefMut temporary from borrow_mut() would otherwise
    // still be considered borrowed from `result` at the same point `result`
    // itself drops at the end of this scope. Binding first forces the
    // RefMut to drop at the end of this statement, before that happens.
    let captured = result
        .borrow_mut()
        .take()
        .ok_or_else(|| "no frame captured before mainloop exited".into());
    captured
}

/// One full capture cycle: portal session negotiation (reusing
/// `restore_token` if given, so only the first cycle in a run should
/// prompt) through to a captured frame.
async fn run_one_cycle(
    restore_token: Option<String>,
) -> Result<(CaptureResult, Option<String>), Box<dyn std::error::Error + Send + Sync>> {
    let proxy = Screencast::new().await?;
    let session = proxy.create_session().await?;
    proxy
        .select_sources(
            &session,
            CursorMode::Hidden, // don't care about cursor for this spike
            SourceType::Monitor.into(),
            false,
            restore_token.as_deref(),
            PersistMode::ExplicitlyRevoked,
        )
        .await?;
    let response = proxy.start(&session, None).await?.response()?;
    let node_id = response
        .streams()
        .first()
        .expect("portal returned no streams")
        .pipe_wire_node_id();
    let new_restore_token = response.restore_token().map(str::to_string);
    let pw_fd = proxy.open_pipe_wire_remote(&session).await?;

    let result =
        tokio::task::spawn_blocking(move || capture_one_frame_blocking(pw_fd, node_id)).await??;
    Ok((result, new_restore_token))
}

async fn run() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut args = env::args().skip(1);
    let mode = args.next().unwrap_or_else(|| "single".to_string());
    let cycles: u32 = match mode.as_str() {
        "single" => 1,
        "cycles" => args
            .next()
            .and_then(|s| s.parse().ok())
            .expect("usage: s5_screencast_capture cycles <N>"),
        other => {
            eprintln!("unknown mode {other:?}, expected 'single' or 'cycles <N>'");
            return Ok(());
        }
    };

    let mut restore_token = None;
    let mut latencies = Vec::with_capacity(cycles as usize);
    for i in 1..=cycles {
        let cycle_start = Instant::now();
        let (result, new_token) = run_one_cycle(restore_token.take()).await?;
        restore_token = new_token;
        latencies.push(result.elapsed);
        println!(
            "cycle {i}/{cycles}: capture_elapsed={:?} wall_elapsed={:?} frame_bytes={} video_size={:?}",
            result.elapsed,
            cycle_start.elapsed(),
            result.frame_bytes,
            result.video_size,
        );
    }

    if cycles > 1 {
        let mut sorted = latencies.clone();
        sorted.sort();
        let p50 = sorted[sorted.len() / 2];
        let p95 = sorted[(sorted.len() * 95 / 100).min(sorted.len() - 1)];
        println!("capture latency p50={p50:?} p95={p95:?} n={}", sorted.len());
    }

    Ok(())
}

#[tokio::main]
pub async fn main() {
    tracing_subscriber::fmt::init();
    run().await.expect("S5 spike failed");
}
