//! The canvas window, where model-written three.js and 2D code runs.
//!
//! The page lives on its own `canvas` origin under a `sandbox` CSP, so the
//! code has no Tauri IPC (a non-local origin has no ACL), no network and no
//! navigation. Rust pushes each element in with `eval` and reads its result:
//! the error, if the code threw. The page cannot start a conversation itself.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use base64::Engine as _;
use hamnava_core::{
    CanvasLookReply, CanvasMode, CanvasReply, CanvasResult, CanvasSize, CanvasView,
};
use tauri::http::{header, Response, StatusCode};
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

/// Window label of the canvas.
pub const CANVAS_LABEL: &str = "canvas";
/// URI scheme the canvas page is served from.
pub const CANVAS_SCHEME: &str = "canvas";

// Windows serves custom schemes as `http://<scheme>.localhost`.
#[cfg(windows)]
const PAGE_URL: &str = "http://canvas.localhost/";
#[cfg(not(windows))]
const PAGE_URL: &str = "canvas://localhost/";

const PAGE: &str = include_str!("canvas.html");
const RUNTIME_PATH: &str = "/canvas-runtime.js";
/// Largest snapshot side the page sends; anything bigger is not ours.
const MAX_LOOK_SIDE: u32 = 2048;
/// Largest snapshot accepted, as base64 text.
const MAX_LOOK_CHARS: usize = 4 << 20;

/// `sandbox` gives the page an opaque origin; `default-src 'none'` leaves it
/// no network. `unsafe-eval` is what lets the runtime run each element.
const CSP: &str = "sandbox allow-scripts; default-src 'none'; \
    script-src canvas: http://canvas.localhost 'unsafe-eval'; \
    style-src 'unsafe-inline'; img-src data: blob:";

/// Elements that arrived before the page finished loading.
#[derive(Default)]
struct Delivery {
    ready: bool,
    pending: Vec<Element>,
    /// Logical size of the 2D board the window was last shaped for.
    board: Option<(u32, u32)>,
    /// The script that sets up an empty stage, held until the page can run it.
    stage: Option<String>,
}

/// Share of the board's logical size the window shows it at.
const BOARD_DISPLAY: f64 = 0.75;
/// Most of the monitor's work area the window may take, each way.
const MAX_SCREEN_SHARE: f64 = 0.9;

/// Logical inner size that shows a whole `board` (width, height) without letterboxing,
/// within `screen` (the logical work area).
fn window_for(board: (u32, u32), screen: (f64, f64)) -> (f64, f64) {
    let (width, height) = (f64::from(board.0), f64::from(board.1));
    let scale = BOARD_DISPLAY
        .min(screen.0 * MAX_SCREEN_SHARE / width)
        .min(screen.1 * MAX_SCREEN_SHARE / height);
    (width * scale, height * scale)
}

/// Gives the window the board's shape, so a tall or large board is not shown small inside a letterbox.
fn shape_for(window: &WebviewWindow, board: (u32, u32)) {
    let Ok(Some(monitor)) = window.current_monitor() else {
        return;
    };
    let area = monitor
        .work_area()
        .size
        .to_logical::<f64>(monitor.scale_factor());
    let (width, height) = window_for(board, (area.width, area.height));
    if let Err(err) = window.set_size(tauri::LogicalSize::new(width, height)) {
        tracing::warn!(%err, "canvas window could not be resized");
        return;
    }
    // A bigger window may now run off the screen where it was.
    let _ = window.center();
}

/// One element's script, committed title, and where its result goes.
type Element = (String, String, CanvasReply);

impl Delivery {
    /// Returns the script if the page can run it now, else holds it.
    fn submit(&mut self, element: Element) -> Option<Element> {
        if self.ready {
            Some(element)
        } else {
            self.pending.push(element);
            None
        }
    }

    /// The board a fresh 2D element is drawn on. A first part that names no size
    /// keeps the board that was `opened` for it.
    fn board_for(&self, size: Option<CanvasSize>, opened: bool) -> (u32, u32) {
        let open = self.board.filter(|_| opened && size.is_none());
        open.unwrap_or_else(|| size.unwrap_or(CanvasSize::Wide).dimensions())
    }

    /// Returns the stage script if the page can run it now, else holds it.
    fn prepare(&mut self, script: String) -> Option<String> {
        if self.ready {
            return Some(script);
        }
        self.stage = Some(script);
        None
    }

    fn ready(&mut self) -> Vec<Element> {
        self.ready = true;
        std::mem::take(&mut self.pending)
    }
}

/// Canvas delivery state, managed once at startup. The flag is true while the
/// window was opened ahead of its first part and nothing is drawn yet; it is
/// not under the lock because `flush` holds that while elements run.
#[derive(Default)]
pub struct CanvasState(Mutex<Delivery>, AtomicBool);

fn is_canvas_url(url: &Url) -> bool {
    url.as_str().starts_with(PAGE_URL)
}

fn respond(status: StatusCode, mime: &str, body: Vec<u8>) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CONTENT_SECURITY_POLICY, CSP)
        .body(body)
        .unwrap_or_default()
}

/// Serves the canvas page and its runtime to the canvas window only.
#[must_use]
pub fn serve(app: &AppHandle, label: &str, path: &str) -> Response<Vec<u8>> {
    if label != CANVAS_LABEL {
        return respond(StatusCode::FORBIDDEN, "text/plain", Vec::new());
    }
    match path {
        "/" => respond(StatusCode::OK, "text/html", PAGE.into()),
        RUNTIME_PATH => app.asset_resolver().get(RUNTIME_PATH.into()).map_or_else(
            || {
                tracing::warn!("canvas runtime missing; run `npm run build:canvas`");
                respond(StatusCode::NOT_FOUND, "text/plain", Vec::new())
            },
            |asset| respond(StatusCode::OK, "text/javascript", asset.bytes),
        ),
        _ => respond(StatusCode::NOT_FOUND, "text/plain", Vec::new()),
    }
}

fn element_result(result: &str) -> Result<CanvasResult, String> {
    serde_json::from_str(result).map_err(|_| "canvas returned no valid result".into())
}

/// What `window.__look()` returns when the canvas shows something.
#[derive(serde::Deserialize)]
struct Look {
    image: String,
    width: u32,
    height: u32,
    mode: CanvasMode,
    title: String,
    animated: bool,
}

/// The page returns `null` when it shows nothing, else a JPEG data URL of
/// the board. Element code runs in that page, so the answer is checked here.
fn canvas_view(result: &str) -> Option<CanvasView> {
    let look = serde_json::from_str::<Option<Look>>(result).ok()??;
    if look.image.len() > MAX_LOOK_CHARS
        || !(1..=MAX_LOOK_SIDE).contains(&look.width)
        || !(1..=MAX_LOOK_SIDE).contains(&look.height)
    {
        return None;
    }
    let jpeg = look.image.strip_prefix("data:image/jpeg;base64,")?;
    let jpeg_bytes = base64::engine::general_purpose::STANDARD
        .decode(jpeg)
        .ok()?;
    Some(CanvasView {
        image: hamnava_llm::ImagePayload {
            jpeg_bytes,
            width: look.width,
            height: look.height,
        },
        mode: look.mode,
        title: look.title.chars().take(80).collect(),
        animated: look.animated,
    })
}

/// Sends `reply` a snapshot of what the canvas shows, or `None`. Never opens
/// the window: a closed or still-loading canvas has nothing to show.
pub fn look(app: &AppHandle, reply: &CanvasLookReply) {
    let ready = app
        .state::<CanvasState>()
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .ready;
    let Some(window) = app.get_webview_window(CANVAS_LABEL).filter(|_| ready) else {
        reply.send(None);
        return;
    };
    let answer = reply.clone();
    let asked = window.eval_with_callback("window.__look()", move |result| {
        let view = canvas_view(&result);
        tracing::info!(shown = view.is_some(), "canvas snapshot");
        answer.send(view);
    });
    if let Err(err) = asked {
        tracing::warn!(%err, "canvas snapshot was not taken");
        reply.send(None);
    }
}

fn run(window: &WebviewWindow, (script, title, reply): Element) {
    let failed = reply.clone();
    let committed = window.clone();
    let sent = window.eval_with_callback(script, move |result| {
        let result = element_result(&result);
        if let Ok(result) = &result {
            if let Some(error) = &result.error {
                tracing::warn!(%error, "canvas element threw");
            } else {
                let state = committed.state::<CanvasState>();
                state.1.store(false, Ordering::Release);
                let _ = committed.set_title(&format!("Hamnava — {title}"));
            }
        }
        reply.send(result);
    });
    if let Err(err) = sent {
        tracing::warn!(%err, "canvas element was not delivered");
        failed.send(Err("the canvas window is not available".into()));
    }
}

/// Runs everything that arrived while the page was loading.
// The lock is held while running so a new element cannot overtake the backlog.
#[allow(clippy::significant_drop_tightening)]
fn flush(window: &WebviewWindow) {
    let state = window.state::<CanvasState>();
    let mut delivery = state.0.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(script) = delivery.stage.take() {
        prepare(window, &script);
    }
    let backlog = delivery.ready();
    tracing::info!(queued = backlog.len(), "canvas page loaded");
    for element in backlog {
        run(window, element);
    }
}

fn create(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let url = PAGE_URL
        .parse()
        .map_err(|_| tauri::Error::InvalidWebviewUrl("canvas page url"))?;
    let window = WebviewWindowBuilder::new(app, CANVAS_LABEL, WebviewUrl::CustomProtocol(url))
        .additional_browser_args(super::BROWSER_ARGS)
        .title("Hamnava — Canvas")
        .inner_size(900.0, 640.0)
        .min_inner_size(480.0, 360.0)
        .focused(false)
        .on_navigation(is_canvas_url)
        .on_page_load(|window, payload| {
            if payload.event() == PageLoadEvent::Finished {
                flush(&window);
            }
        })
        .build()?;
    let app = app.clone();
    window.on_window_event(move |event| {
        // Closing destroys the window and its GL context; the next element starts clean.
        if matches!(event, tauri::WindowEvent::Destroyed) {
            tracing::info!("canvas window closed");
            let state = app.state::<CanvasState>();
            state.1.store(false, Ordering::Release);
            *state.0.lock().unwrap_or_else(PoisonError::into_inner) = Delivery::default();
        }
    });
    tracing::info!("canvas window opened");
    Ok(window)
}

/// Opens the canvas the first part will land on, already in its final shape. A window that
/// is already open keeps what it shows.
pub fn open_ahead(app: &AppHandle, mode: CanvasMode, title: &str, size: Option<CanvasSize>) {
    if app.get_webview_window(CANVAS_LABEL).is_some() {
        return;
    }
    let window = match create(app) {
        Ok(window) => window,
        Err(err) => {
            // The first part tries again and reports the failure to the model.
            tracing::warn!(%err, "canvas window could not be opened ahead");
            return;
        }
    };
    let state = app.state::<CanvasState>();
    state.1.store(true, Ordering::Release);
    let opened = serde_json::json!({"mode": mode, "title": title, "size": size});
    let script = format!("window.__prepare({opened})");
    let mut delivery = state.0.lock().unwrap_or_else(PoisonError::into_inner);
    if mode == CanvasMode::TwoD {
        let board = delivery.board_for(size, false);
        delivery.board = Some(board);
        shape_for(&window, board);
    }
    // Sent on its own, not through `run`: the model has drawn nothing yet.
    let queued = delivery.prepare(script);
    drop(delivery);
    if let Some(script) = queued {
        prepare(&window, &script);
    }
}

fn prepare(window: &WebviewWindow, script: &str) {
    if let Err(err) = window.eval(script) {
        tracing::warn!(%err, "canvas stage was not prepared");
    }
}

/// Closes a canvas that was opened ahead and never got a part, so a run that
/// ends without drawing leaves no empty window behind.
pub fn close_if_empty(app: &AppHandle) {
    if !app.state::<CanvasState>().1.swap(false, Ordering::AcqRel) {
        return;
    }
    if let Some(window) = app.get_webview_window(CANVAS_LABEL) {
        tracing::info!("canvas closed: nothing was drawn");
        if let Err(err) = window.close() {
            tracing::warn!(%err, "empty canvas window could not be closed");
        }
    }
}

/// Runs one element in the canvas window, opening the window on first use.
/// `reply` receives the confirmed outcome or a delivery error.
pub fn present(
    app: &AppHandle,
    mode: CanvasMode,
    title: &str,
    fresh: bool,
    size: Option<CanvasSize>,
    code: &str,
    reply: &CanvasReply,
) {
    let window = match app
        .get_webview_window(CANVAS_LABEL)
        .map_or_else(|| create(app), Ok)
    {
        Ok(window) => window,
        Err(err) => {
            tracing::warn!(%err, "canvas window could not be opened");
            reply.send(Err("the canvas window could not be opened".into()));
            return;
        }
    };
    if fresh {
        let _ = window.unminimize();
        let _ = window.show();
    }
    // JSON is a JavaScript literal, so the code travels as data, not source.
    let element = serde_json::json!({"mode": mode, "title": title, "fresh": fresh, "size": size, "code": code});
    let script = format!("window.__canvas({element})");
    let state = app.state::<CanvasState>();
    let mut delivery = state.0.lock().unwrap_or_else(PoisonError::into_inner);
    if fresh && mode == CanvasMode::TwoD {
        let board = delivery.board_for(size, state.1.load(Ordering::Acquire));
        if delivery.board != Some(board) {
            delivery.board = Some(board);
            shape_for(&window, board);
        }
    }
    // The code itself is never logged; its size is enough to follow a run.
    tracing::info!(
        ?mode,
        fresh,
        code_chars = code.chars().count(),
        ready = delivery.ready,
        "canvas element"
    );
    if let Some(element) = delivery.submit((script, title.to_owned(), reply.clone())) {
        run(&window, element);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_takes_the_board_shape_and_stays_on_screen() {
        let roomy = (2560.0, 1400.0);
        assert_eq!(window_for((1280, 720), roomy), (960.0, 540.0));
        assert_eq!(window_for((1600, 900), roomy), (1200.0, 675.0));
        // A tall board on a 1080p work area is held to 90% of its height, keeping its shape.
        let (width, height) = window_for((810, 1440), (1920.0, 1032.0));
        // 90% of 1032.
        assert!((height - 928.8).abs() < 1e-9);
        assert!((width / height - 810.0 / 1440.0).abs() < 1e-9);
    }

    #[test]
    fn elements_wait_for_the_page_and_keep_their_order() {
        let element = |script: &str| (script.to_owned(), String::new(), CanvasReply::default());
        let scripts = |elements: Vec<Element>| -> Vec<String> {
            elements.into_iter().map(|(script, _, _)| script).collect()
        };
        let mut delivery = Delivery::default();
        assert!(delivery.submit(element("a")).is_none());
        assert!(delivery.submit(element("b")).is_none());
        assert_eq!(scripts(delivery.ready()), ["a", "b"]);
        assert_eq!(
            delivery.submit(element("c")).map(|(s, _, _)| s).as_deref(),
            Some("c")
        );
        assert_eq!(delivery.ready().len(), 0);
    }

    #[test]
    fn a_first_part_keeps_the_board_that_was_opened_for_it() {
        let delivery = Delivery {
            board: Some((810, 1440)),
            ..Delivery::default()
        };
        assert_eq!(delivery.board_for(None, true), (810, 1440));
        assert_eq!(delivery.board_for(None, false), (1280, 720));
        assert_eq!(
            delivery.board_for(Some(CanvasSize::Square), true),
            (1080, 1080)
        );
    }

    #[test]
    fn a_stage_waits_for_the_page_and_is_sent_at_once_after_it() {
        let mut delivery = Delivery::default();
        assert_eq!(delivery.prepare("stage".into()), None);
        assert_eq!(delivery.stage.take().as_deref(), Some("stage"));
        delivery.ready();
        assert_eq!(delivery.prepare("stage".into()).as_deref(), Some("stage"));
    }

    #[test]
    fn notes_are_not_errors_and_invalid_replies_do_not_confirm_delivery() {
        let result = element_result(r#"{"error":null,"notes":["old frame failed"]}"#).unwrap();
        assert_eq!(result.error, None);
        assert_eq!(result.notes, ["old frame failed"]);
        for invalid in ["null", "", "{}"] {
            assert!(element_result(invalid).is_err());
        }
    }

    #[test]
    fn a_snapshot_is_taken_only_from_a_well_formed_jpeg_answer() {
        let answer = |image: &str, width: u32| {
            serde_json::json!({"image": image, "width": width, "height": 720,
                "mode": "2d", "title": "t".repeat(200), "animated": true})
            .to_string()
        };
        let view = canvas_view(&answer("data:image/jpeg;base64,/9j/", 1280)).unwrap();
        assert_eq!(view.image.jpeg_bytes, [0xff, 0xd8, 0xff]);
        assert_eq!((view.image.width, view.image.height), (1280, 720));
        assert_eq!(view.mode, CanvasMode::TwoD);
        assert_eq!(view.title.chars().count(), 80);
        assert!(view.animated);
        assert!(canvas_view("null").is_none());
        assert!(canvas_view("").is_none());
        assert!(canvas_view(&answer("data:image/png;base64,/9j/", 1280)).is_none());
        assert!(canvas_view(&answer("data:image/jpeg;base64,/9j/", 0)).is_none());
        assert!(canvas_view(&answer("data:image/jpeg;base64,/9j/", 4096)).is_none());
    }

    #[test]
    fn only_the_canvas_origin_may_be_navigated_to() {
        let url = |text: &str| text.parse::<Url>().unwrap();
        assert!(is_canvas_url(&url(PAGE_URL)));
        for other in [
            "https://example.com/",
            "tauri://localhost/",
            "http://canvas.localhost.example.com/",
            "canvas://example.com/",
        ] {
            assert!(!is_canvas_url(&url(other)), "{other}");
        }
    }

    #[test]
    fn every_response_is_sandboxed_and_offline() {
        let response = respond(StatusCode::OK, "text/html", PAGE.into());
        let csp = response.headers()[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap();
        assert!(csp.starts_with("sandbox allow-scripts;"));
        assert!(csp.contains("default-src 'none'"));
        for loose in [
            "connect-src",
            "allow-same-origin",
            "allow-popups",
            "https:",
            "*",
        ] {
            assert!(!csp.contains(loose), "{loose}");
        }
        assert!(PAGE.contains(RUNTIME_PATH));
    }
}
