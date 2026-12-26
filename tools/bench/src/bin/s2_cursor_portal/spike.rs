//! S2 spike: latency/CPU cost of tracking the global pointer position via
//! the `ScreenCast` portal's `cursor_mode = Metadata`, plus a Hyprland IPC
//! fast path for comparison. See
//! `docs/adr/0002-c2-wayland-cursor-tracking.md` for the outcome and
//! `tools/bench/s2-results.md` for where to record numbers.
//!
//! Requires a real Wayland session with `xdg-desktop-portal` running, and
//! (for the portal path) `pipewire-devel`/`libpipewire-0.3-dev` installed —
//! this crate will not build without the system PipeWire headers.
//!
//! Run modes:
//!   s2_cursor_portal portal    # ScreenCast portal + PipeWire metadata path
//!   s2_cursor_portal hyprland  # hyprctl -j cursorpos fast path (Hyprland only)

use std::env;
use std::fs;
use std::io::Cursor;
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ashpd::desktop::screencast::{CursorMode, Screencast, SourceType};
use ashpd::desktop::PersistMode;

use pipewire::spa::buffer::meta::MetaCursor;
use pipewire::spa::param::format::{FormatProperties, MediaSubtype, MediaType};
use pipewire::spa::param::ParamType;
use pipewire::spa::pod::serialize::PodSerializer;
use pipewire::spa::pod::{object, property, Pod, Property, PropertyFlags, Value};
use pipewire::spa::sys as spa_sys;
use pipewire::spa::utils::{Direction, Id, SpaTypes};
use pipewire::stream::{StreamBox, StreamFlags};

/// A single cursor position observation, timestamped on arrival so latency
/// can be computed against a known synthetic pointer-move injection time
/// (method step 3a in the spike doc).
#[derive(Debug, Clone, Copy)]
struct CursorSample {
    x: f64,
    y: f64,
}

/// Reads this process's total CPU time (user + system, in clock ticks) from
/// `/proc/self/stat`, per the spike doc's CPU-sampling method (step 3b).
/// Sample before and after a 60s pointer-movement window and divide the
/// delta by elapsed wall time * `sysconf(_SC_CLK_TCK)` (usually 100) to get
/// a CPU% figure.
fn read_cpu_ticks() -> u64 {
    let stat = fs::read_to_string("/proc/self/stat").expect("read /proc/self/stat");
    // comm (field 2) can contain spaces/parens; split past the last ')' to
    // avoid miscounting fields on an unusual process name.
    let after_comm = stat
        .rsplit_once(") ")
        .map(|(_, rest)| rest)
        .unwrap_or(&stat);
    let fields: Vec<&str> = after_comm.split_whitespace().collect();
    // utime is overall field 14, stime is field 15; after_comm starts at
    // overall field 3, so index 11 and 12 respectively.
    let utime: u64 = fields.get(11).and_then(|s| s.parse().ok()).unwrap_or(0);
    let stime: u64 = fields.get(12).and_then(|s| s.parse().ok()).unwrap_or(0);
    utime + stime
}

fn summarize_latency(samples: &[Duration]) {
    if samples.is_empty() {
        println!("no latency samples collected");
        return;
    }
    let mut sorted = samples.to_vec();
    sorted.sort();
    let p50 = sorted[sorted.len() / 2];
    let p95 = sorted[(sorted.len() * 95) / 100.min(sorted.len().saturating_sub(1)).max(1)];
    println!("latency p50={p50:?} p95={p95:?} n={}", sorted.len());
}

/// Serializes a pod `Value` into an owned byte buffer.
///
/// PipeWire's `Pod` is a borrowed view (`Pod::from_bytes`) over raw bytes, so
/// the caller must keep the returned `Vec<u8>` alive for as long as any `Pod`
/// reference built from it is in use (e.g. across a `Stream::connect` call).
fn serialize_pod(value: &Value) -> Vec<u8> {
    let (cursor, _len) =
        PodSerializer::serialize(Cursor::new(Vec::new()), value).expect("serialize pod");
    cursor.into_inner()
}

/// Builds a `SPA_PARAM_Meta` request object asking PipeWire to attach a
/// given meta type (e.g. `SPA_META_Cursor`) of a given size to each buffer.
///
/// There's no typed `libspa::param` helper for meta properties (unlike
/// `FormatProperties` for video format), so the two properties are built
/// directly from the raw `spa_sys` constants instead of the `property!`
/// macro, which expects a key type with an `.as_raw()` method.
fn meta_request_pod(meta_type: u32, meta_size: usize) -> Vec<u8> {
    let value = Value::Object(object! {
        SpaTypes::ObjectParamMeta,
        ParamType::Meta,
        Property {
            key: spa_sys::SPA_PARAM_META_type,
            flags: PropertyFlags::empty(),
            value: Value::Id(Id(meta_type)),
        },
        Property {
            key: spa_sys::SPA_PARAM_META_size,
            flags: PropertyFlags::empty(),
            value: Value::Int(meta_size as i32),
        },
    });
    serialize_pod(&value)
}

/// Runs the PipeWire side of the spike: connects to the portal-provided
/// remote, negotiates a video stream against `node_id` with cursor metadata
/// requested, and forwards every cursor position observed in the stream's
/// `process` callback to `tx`.
///
/// Blocks forever on `mainloop.run()` — call this on its own OS thread, not
/// on a tokio task. PipeWire's stream callbacks fire on whatever thread
/// drives the mainloop, which is not tokio-aware, so the producer side uses
/// a plain `std::sync::mpsc::SyncSender` rather than `tokio::sync::mpsc`.
fn run_pipewire_thread(
    pw_fd: std::os::fd::OwnedFd,
    node_id: u32,
    tx: mpsc::SyncSender<CursorSample>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    println!(
        "reference: ParamType::Meta={} ParamType::Format={} ParamType::EnumFormat={}",
        ParamType::Meta.as_raw(),
        ParamType::Format.as_raw(),
        ParamType::EnumFormat.as_raw(),
    );

    let mainloop = pipewire::main_loop::MainLoopBox::new(None)?;
    let context = pipewire::context::ContextBox::new(mainloop.loop_(), None)?;
    let core = context.connect_fd(pw_fd, None)?;

    let stream = StreamBox::new(
        &core,
        "screencast-cursor-tracker",
        pipewire::properties::properties! {
            *pipewire::keys::MEDIA_TYPE => "Video",
            *pipewire::keys::MEDIA_CATEGORY => "Capture",
            *pipewire::keys::MEDIA_ROLE => "Screen",
        },
    )?;

    // Register listeners before connect() so we don't miss early events.
    // add_local_listener::<D>()'s D is the callback user-data slot, not the
    // stream type — we don't use custom user data (tx is captured via
    // `move` instead), so D is () ("no data"), spelled out explicitly since
    // there's nothing else here for the compiler to infer it from.
    let mut buffers_seen = 0u32;
    let _listener = stream
        .add_local_listener::<()>()
        .state_changed(|_stream, _user_data, old, new| {
            println!("stream state: {old:?} -> {new:?}");
        })
        .param_changed(|_stream, _user_data, id, param| {
            println!(
                "param_changed: id={id} (Meta={}, Format={}) bytes={:?}",
                id == ParamType::Meta.as_raw(),
                id == ParamType::Format.as_raw(),
                param.map(Pod::as_bytes),
            );
        })
        .process(move |stream, _| {
            let Some(buffer) = stream.dequeue_buffer() else {
                return;
            };
            // Buffer is returned to PipeWire automatically when dropped at
            // the end of this scope (see pipewire::buffer::Buffer's Drop
            // impl) — no manual requeue, no raw pointer walk needed.
            let cursor_meta = buffer.find_meta::<MetaCursor>();
            // Diagnostic: log the first few buffers regardless of whether
            // cursor metadata was attached, so we can tell "no buffers at
            // all" (negotiation stuck) apart from "buffers, no cursor meta"
            // (compositor isn't honoring cursor_mode=Metadata as expected).
            buffers_seen += 1;
            if buffers_seen <= 5 {
                println!(
                    "buffer #{buffers_seen}: cursor_meta={}",
                    cursor_meta.is_some()
                );
            }
            if let Some(cursor) = cursor_meta {
                let pos = cursor.position();
                let _ = tx.try_send(CursorSample {
                    x: f64::from(pos.x),
                    y: f64::from(pos.y),
                });
            }
        })
        .register()?;

    // Reserve headroom past the bare spa_meta_cursor header for a trailing
    // cursor bitmap (spa_meta_bitmap + pixel data) — some compositors won't
    // attach SPA_META_Cursor at all if the requested size only fits the
    // header, since they can't fit the bitmap they want to write there too.
    // 64x64 ARGB is the conventional allowance other PipeWire screen-capture
    // clients use for this.
    const CURSOR_BITMAP_ALLOWANCE: usize = 64 * 64 * 4;
    let cursor_meta_bytes = meta_request_pod(
        spa_sys::SPA_META_Cursor,
        std::mem::size_of::<spa_sys::spa_meta_cursor>()
            + std::mem::size_of::<spa_sys::spa_meta_bitmap>()
            + CURSOR_BITMAP_ALLOWANCE,
    );
    let header_meta_bytes = meta_request_pod(
        spa_sys::SPA_META_Header,
        std::mem::size_of::<spa_sys::spa_meta_header>(),
    );
    let format_bytes = serialize_pod(&Value::Object(object! {
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        property!(FormatProperties::MediaType, Id, MediaType::Video),
        property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
    }));

    let mut params = vec![
        Pod::from_bytes(&cursor_meta_bytes).expect("valid cursor meta pod"),
        Pod::from_bytes(&header_meta_bytes).expect("valid header meta pod"),
        Pod::from_bytes(&format_bytes).expect("valid format pod"),
    ];

    let flags = StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS;
    stream.connect(Direction::Input, Some(node_id), flags, &mut params)?;

    mainloop.run();
    Ok(())
}

async fn run_portal_path() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let proxy = Screencast::new().await?;
    let available_cursor_modes = proxy.available_cursor_modes().await?;
    println!("portal-advertised cursor modes: {available_cursor_modes:?}");
    let session = proxy.create_session().await?;

    proxy
        .select_sources(
            &session,
            CursorMode::Metadata,
            SourceType::Monitor.into(),
            false, // multiple: one monitor is enough for this spike
            None,  // restore_token: first run has none; pass the printed
            // token back in on a second run to test persistence
            PersistMode::ExplicitlyRevoked,
        )
        .await?;

    let response = proxy.start(&session, None).await?.response()?;
    let stream_info = response
        .streams()
        .first()
        .expect("portal returned no streams");
    let node_id = stream_info.pipe_wire_node_id();
    let restore_token = response.restore_token();

    println!("portal session started: node_id={node_id} restore_token={restore_token:?}");
    println!(
        "re-run with the printed restore_token wired into select_sources() above; \
         if no consent dialog appears second time, persistence works (method step 3c)"
    );

    let pw_fd = proxy.open_pipe_wire_remote(&session).await?;

    // Bounded sync channel: the producer (PipeWire's process callback) runs
    // on a plain OS thread with no tokio runtime available, so it needs
    // try_send (non-blocking, no .await) rather than tokio::sync::mpsc.
    let (tx, rx) = mpsc::sync_channel::<CursorSample>(20);

    // PipeWire's mainloop.run() blocks forever with no cooperative
    // cancellation point. A plain OS thread models that honestly — unlike
    // tokio::task::spawn_blocking, it isn't drawn from a pool meant for
    // bounded work, and we're not asking tokio to manage its lifecycle.
    let pipewire_thread = std::thread::Builder::new()
        .name("pipewire-runner".into())
        .spawn(move || run_pipewire_thread(pw_fd, node_id, tx))?;

    // Smoke-test: block on the first sample with a timeout, off the tokio
    // worker thread (std::sync::mpsc::Receiver::recv_timeout is blocking).
    println!("Waiting for cursor frames...");
    let sample =
        tokio::task::spawn_blocking(move || rx.recv_timeout(Duration::from_secs(10))).await??;
    println!("Stream live! Cursor at ({}, {})", sample.x, sample.y);

    // The pipewire thread keeps running past this point — there's no
    // mainloop.quit() wired up yet. Fine for this smoke test (process exit
    // reaps it); the real 60s latency/CPU measurement loop (spike doc step
    // 3) will need a shutdown signal into run_pipewire_thread before it can
    // rejoin pipewire_thread cleanly instead of leaking it.
    let _ = pipewire_thread;

    Ok(())
}

fn run_hyprland_path() {
    // Hyprland IPC fast path: `hyprctl -j cursorpos` polling, the
    // comparison leg from the spike doc's step 4. Each call's wall time is
    // the floor latency cost of this path (subprocess spawn + IPC
    // round-trip); there's no cheaper way to sample it without linking
    // against Hyprland's socket protocol directly.
    let mut latencies = Vec::new();
    let start_ticks = read_cpu_ticks();
    let wall_start = Instant::now();

    for _ in 0..600 {
        let call_start = Instant::now();
        let output = Command::new("hyprctl")
            .args(["-j", "cursorpos"])
            .output()
            .expect("run hyprctl -j cursorpos (is this Hyprland?)");
        latencies.push(call_start.elapsed());

        let stdout = String::from_utf8_lossy(&output.stdout);
        if latencies.len() <= 3 {
            println!("sample: {stdout}");
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    let end_ticks = read_cpu_ticks();
    let wall_elapsed = wall_start.elapsed();
    let clk_tck = 100.0; // sysconf(_SC_CLK_TCK) is 100 on virtually all Linux distros
    let cpu_pct = ((end_ticks - start_ticks) as f64 / clk_tck) / wall_elapsed.as_secs_f64() * 100.0;

    summarize_latency(&latencies);
    println!("cpu%={cpu_pct:.2} over {wall_elapsed:?}");
}

#[tokio::main]
pub async fn main() {
    tracing_subscriber::fmt::init();
    let mode = env::args().nth(1).unwrap_or_else(|| "portal".to_string());
    match mode.as_str() {
        "portal" => run_portal_path().await.expect("portal path failed"),
        "hyprland" => run_hyprland_path(),
        other => eprintln!("unknown mode {other:?}, expected 'portal' or 'hyprland'"),
    }
}
