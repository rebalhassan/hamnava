// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod backend_select;

use hamnava_ipc::SingleInstance;
use hamnava_platform::TierDetector;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--version") {
        println!("hamnava {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    hamnava_lib::telemetry::install();
    tracing::info!(
        pid = std::process::id(),
        display = ?std::env::var_os("DISPLAY"),
        wayland_display = ?std::env::var_os("WAYLAND_DISPLAY"),
        session_type = ?std::env::var_os("XDG_SESSION_TYPE"),
        desktop = ?std::env::var_os("XDG_CURRENT_DESKTOP"),
        gdk_backend = ?std::env::var_os("GDK_BACKEND"),
        webkit_disable_dmabuf = ?std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER"),
        webkit_disable_compositing = ?std::env::var_os("WEBKIT_DISABLE_COMPOSITING_MODE"),
        libgl_always_software = ?std::env::var_os("LIBGL_ALWAYS_SOFTWARE"),
        "starting hamnava desktop shell"
    );

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            tracing::error!(%err, "failed to start the async runtime");
            std::process::exit(1);
        }
    };
    // Tauri lazily builds its own Tokio runtime the first time
    // `tauri::async_runtime::spawn` is called unless one is registered
    // first; without this, `run()`'s spawns would end up on a second,
    // separate thread pool alongside this one.
    tauri::async_runtime::set(runtime.handle().clone());
    tracing::info!("registered application Tokio runtime with Tauri");

    let socket_path = hamnava_ipc::socket_path();
    tracing::info!("acquiring single-instance endpoint");
    match runtime.block_on(hamnava_ipc::acquire(&socket_path)) {
        Ok(SingleInstance::Secondary) => {
            tracing::info!("another instance is already running; sent it a trigger");
            // Falls through to a normal `main` return, i.e. exit code 0.
        }
        Ok(SingleInstance::Primary(server)) => {
            tracing::info!("acquired primary single-instance socket");
            let (trigger_tx, trigger_rx) = tokio::sync::mpsc::channel(8);
            let ipc_task = runtime.spawn(server.serve(trigger_tx));
            let ipc_abort = ipc_task.abort_handle();
            let shutting_down = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let monitor_shutdown = shutting_down.clone();
            let ipc_monitor = runtime.spawn(async move {
                // Observe errors AND panics. A failed ownership task must not leave
                // a live shell without a guard, permitting another primary.
                let _ = ipc_task.await;
                if !monitor_shutdown.load(std::sync::atomic::Ordering::SeqCst) {
                    tracing::error!("IPC server stopped unexpectedly; exiting");
                    std::process::exit(1);
                }
            });

            // Before the first probe, so a fresh install reports "log out and
            // back in". Two small file writes; GNOME loads it at the next login.
            #[cfg(target_os = "linux")]
            if std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| desktop.contains("GNOME")) {
                if let Err(err) = hamnava_platform_wayland::shell::install_extension() {
                    tracing::warn!(%err, "could not install the Hamnava GNOME extension");
                }
            }
            let backend = backend_select::select_backend();
            let report = TierDetector::detect(backend.as_ref());
            tracing::info!(?report, "platform capability report");
            let telemetry = {
                let _runtime = runtime.enter();
                hamnava_lib::telemetry::start(&report)
            };

            tracing::info!("starting Tauri shell");
            let result = hamnava_lib::run(trigger_rx);
            shutting_down.store(true, std::sync::atomic::Ordering::SeqCst);
            ipc_abort.abort();
            let _ = runtime.block_on(ipc_monitor);
            if let Err(err) = &result {
                tracing::error!(%err, "shell exited with an error");
                runtime.block_on(hamnava_lib::telemetry::flush());
            }
            if let Some(telemetry) = telemetry {
                telemetry.abort();
            }
            // A broken native accessibility provider cannot keep a closed Windows
            // shell alive indefinitely. Process exit terminates lingering workers.
            #[cfg(windows)]
            runtime.shutdown_timeout(std::time::Duration::from_secs(2));
            if result.is_err() {
                std::process::exit(1);
            }
        }
        Err(err) => {
            tracing::error!(%err, "failed to acquire the single-instance lock");
            runtime.block_on(hamnava_lib::telemetry::flush());
            std::process::exit(1);
        }
    }
}
