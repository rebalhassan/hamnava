//! `hamnava` desktop shell: a thin Tauri adapter over `hamnava-core`'s
//! `SessionActor`.
//!
//! Owns no session state itself — every Tauri command forwards to the
//! actor over a channel, and a bridge task fans `CoreEvent`s back out to
//! the window(s) that should see them.
#![forbid(unsafe_code)]
#![warn(clippy::pedantic, clippy::nursery, missing_docs, rust_2018_idioms)]
#![deny(unsafe_op_in_unsafe_fn)]

mod backend_select;
// `pub` only so `tests/window_guard.rs` can exercise `require_window`
// against a real (mock) `tauri::Window` (Task 11 / SEC-24); nothing
// outside this crate and its integration tests depends on this being
// `pub`.
pub mod bridge;
pub mod captcha;
pub mod dictation;
mod hotkey;
mod llm_warmup;
mod markdown;
mod pointer;
pub mod speech;
mod state;
pub mod telemetry;
mod updater;
mod vision_cache;
mod voice;
mod voice_models;
mod windows;

use tauri::{Emitter, Manager};

use state::AppState;

/// Saves the voice model an upgrade settled on, before any window reads the config.
fn save_voice_model(model: hamnava_core::ModelId, config_write: &tokio::sync::Mutex<()>) {
    let _guard = tauri::async_runtime::block_on(config_write.lock());
    let path = hamnava_core::config_path();
    let saved = hamnava_core::load_config(&path).and_then(|mut config| {
        config.voice.model = model;
        hamnava_core::save_config(&path, &config)
    });
    if let Err(err) = saved {
        tracing::warn!(%err, "couldn't save the voice model choice");
    }
}

/// Spawns the `hamnava-core` session actor, wires it into Tauri managed
/// state, and runs the application until the window system requests
/// shutdown.
///
/// `ipc_trigger` receives a `()` each time `hamnava-ipc`'s server (spawned
/// by `main.rs`, ahead of this call) accepts a `Trigger` from a second
/// process launch; `hotkey::install` forwards it to the panel the same way
/// it forwards the C3 global hotkey (§5.6/§13 spike S3's single-instance
/// fallback).
///
/// # Errors
///
/// Returns an error if Tauri fails to build or start the event loop (for
/// example, no display server is reachable).
// Mostly the `generate_handler!` command list, which can't be split.
#[allow(clippy::too_many_lines)]
pub fn run(ipc_trigger: tokio::sync::mpsc::Receiver<()>) -> anyhow::Result<()> {
    tracing::info!("entering Tauri shell setup");
    let secrets: std::sync::Arc<dyn hamnava_secrets::SecretStore> =
        std::sync::Arc::new(hamnava_secrets::KeyringSecretStore::new());
    let config_path = hamnava_core::config_path();
    // Nothing has been saved yet, so the Duet opens instead of Settings.
    let first_launch = !config_path.exists();
    let config = match hamnava_core::load_config(&config_path) {
        Ok(config) => {
            tracing::info!(
                path = %config_path.display(),
                anchor = %config.panel.anchor,
                width = config.panel.width,
                height = config.panel.height,
                hotkey = %config.panel.hotkey,
                "loaded desktop configuration"
            );
            config
        }
        Err(err) => {
            tracing::warn!(
                path = %config_path.display(),
                %err,
                "failed to load desktop configuration; using defaults"
            );
            hamnava_core::Config::default()
        }
    };
    let platform: std::sync::Arc<dyn hamnava_platform::PlatformBackend> =
        std::sync::Arc::from(backend_select::select_backend());
    let hotkey_control = hotkey::HotkeyControl::new(platform.hotkeys(), platform.hotkeys())
        .with_voice(platform.hotkeys())
        .with_abort(platform.hotkeys());
    let voice_config = config.voice.clone();
    let tts_config = config.tts.clone();
    let credits_enabled = config.provider.credits_enabled;
    let platform_for_snip = std::sync::Arc::clone(&platform);
    let platform_for_consent = std::sync::Arc::clone(&platform);
    let consent_secrets = secrets.clone();
    let (actor, handle) = hamnava_core::SessionActor::new(
        256,
        secrets.clone(),
        &config.provider,
        config.memory,
        platform,
    );
    let actor = actor
        .with_agent_config(config.agent)
        .with_agents_config(config.agents)
        .with_files_config(config.files.clone())
        .with_mcp_config(config.mcp.clone())
        .with_prompt_config(config.prompt);
    let snip_state = windows::snip::SnipState::new(platform_for_snip, handle.snip.clone());
    let replies = handle.replies.clone();
    // Subscribed at startup so no reply segment is missed.
    let segments = handle.segments.subscribe();
    let account = bridge::account_commands::Account::from_build(secrets.clone());
    let credits_voice: Option<std::sync::Arc<dyn hamnava_audio::tts::TtsProvider>> =
        match (account.shared(), hamnava_net::NetClient::shared()) {
            (Some(client), Ok(net)) => Some(std::sync::Arc::new(
                hamnava_audio::tts::CreditsVoiceProvider::new(
                    net,
                    std::sync::Arc::new(speech::AccountCreditsAuth(client)),
                ),
            )),
            _ => None,
        };
    let actor = match account.shared() {
        Some(client) => actor.with_search_proxy(hamnava_core::SearchProxy {
            url: client.proxy_url(),
            auth: std::sync::Arc::new(speech::AccountSearchAuth(client)),
        }),
        None => actor,
    };
    let credits_proxy = account.shared().map(|client| client.proxy_url());
    let app_state = AppState::new(handle, secrets);
    let actor = actor.with_config_persistence(config_path, app_state.config_write.clone());
    let shutdown_commands = app_state.commands.clone();
    let speech_bootstrap = std::sync::Arc::new(speech::SpeechBootstrap::default());
    let setup_bootstrap = speech_bootstrap.clone();
    let actor_join = tauri::async_runtime::spawn(actor.run());
    tracing::info!("session actor task spawned");
    // Canvas requests match asset cards by keywords until the card vectors are ready.
    let canvas_assets_task = tauri::async_runtime::spawn(async {
        let model_dir = hamnava_memory::embeddings::model_dir_for(
            &hamnava_core::memory_extraction::memory_db_path(),
        );
        let cache = hamnava_core::paths::data_dir().join("canvas-assets.vectors");
        if let Err(err) = hamnava_core::canvas_assets::warm(model_dir, cache).await {
            tracing::warn!(%err, "canvas asset warm-up task failed");
        }
    });

    let connectors = hamnava_core::connectors::Connectors::new(
        hamnava_core::config_path(),
        app_state.config_write.clone(),
        app_state.secrets.clone(),
    );
    let app_result = tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(connectors)
        .manage(app_state)
        .manage(std::sync::Arc::new(speech::NativeVisibility::default()))
        .manage(hotkey_control)
        .manage(snip_state)
        .manage(account)
        .manage(captcha::BrowserCheck::default())
        .manage(windows::canvas::CanvasState::default())
        .manage(windows::agents::TabsState::default())
        .manage(windows::stage::StageState::default())
        .register_uri_scheme_protocol(windows::canvas::CANVAS_SCHEME, |ctx, request| {
            windows::canvas::serve(ctx.app_handle(), ctx.webview_label(), request.uri().path())
        })
        .invoke_handler(tauri::generate_handler![
            bridge::files_commands::files_granted,
            bridge::files_commands::files_pick_folder,
            bridge::files_commands::files_grant,
            bridge::files_commands::files_revoke,
            bridge::files_commands::search_key_status,
            bridge::files_commands::search_key_set,
            bridge::files_commands::search_key_clear,
            bridge::account_commands::account_status,
            bridge::account_commands::account_browser_check,
            bridge::account_commands::account_send_code,
            bridge::account_commands::account_verify_code,
            bridge::account_commands::account_sign_out,
            bridge::account_commands::credits_enable,
            bridge::account_commands::credits_disable,
            bridge::account_commands::credits_balance,
            bridge::draw_commands::draw_hide,
            bridge::draw_commands::draw_ready,
            bridge::draw_commands::draw_route,
            bridge::tts_commands::tts_status,
            bridge::tts_commands::tts_set_key,
            bridge::tts_commands::tts_delete_key,
            bridge::tts_commands::tts_acknowledge_disclosure,
            bridge::tts_commands::tts_set_preferences,
            bridge::tts_commands::tts_voices_refresh,
            bridge::tts_commands::tts_voices_load_more,
            bridge::tts_commands::tts_preview,
            bridge::tts_commands::tts_stop,
            bridge::tts_commands::tts_new_prompt_attempt,
            bridge::voice_commands::voice_start,
            bridge::voice_commands::voice_reject,
            bridge::voice_commands::voice_stop,
            bridge::voice_commands::voice_cancel,
            bridge::voice_commands::voice_status,
            dictation::dictation_readiness,
            dictation::dictation_set_enabled,
            dictation::dictation_polish,
            dictation::dictation_set_polish,
            dictation::dictation_hotkey,
            dictation::dictation_set_hotkey,
            dictation::dictation_language,
            dictation::dictation_set_language,
            bridge::voice_commands::voice_model_download,
            bridge::voice_commands::voice_model_download_cancel,
            bridge::voice_commands::voice_setup_decline,
            bridge::voice_commands::open_voice_settings,
            bridge::model_setup::model_credentials_available,
            bridge::model_setup::fetch_provider_models,
            bridge::model_setup::probe_provider_model_vision,
            bridge::commands::submit_prompt,
            bridge::threads::thread_read,
            windows::permission::notch_notice,
            windows::permission::notch_reply,
            bridge::threads::thread_files,
            bridge::threads::thread_delete,
            bridge::commands::confirm_action,
            bridge::commands::answer_question,
            bridge::connector_commands::connectors_list,
            bridge::connector_commands::connector_connect,
            bridge::connector_commands::connector_cancel,
            bridge::connector_commands::connector_disconnect,
            bridge::connector_commands::connector_reset_permissions,
            bridge::commands::mcp_probe_tools,
            bridge::commands::mcp_install_preset,
            bridge::commands::mcp_set_env,
            bridge::commands::mcp_env_keys,
            bridge::commands::mcp_import_json,
            bridge::commands::abort,
            bridge::commands::stop_worker,
            bridge::commands::stop_all_workers,
            bridge::commands::user_composing,
            bridge::commands::dismiss_worker,
            bridge::commands::workers_snapshot,
            bridge::commands::agents_set_interactive,
            bridge::commands::agents_roster_empty,
            bridge::commands::agents_tab_rects,
            bridge::commands::circled_clear,
            bridge::commands::close_panel,
            bridge::commands::config_get,
            bridge::commands::config_set,
            bridge::commands::set_api_key,
            bridge::commands::probe_capabilities,
            bridge::commands::memory_list,
            bridge::commands::memory_search,
            bridge::commands::memory_delete,
            bridge::commands::open_settings,
            bridge::commands::quit_app,
            bridge::commands::open_help_link,
            bridge::commands::open_inspector,
            bridge::commands::render_markdown,
            bridge::commands::disclosure_status,
            bridge::commands::acknowledge_disclosure,
            bridge::commands::set_provider,
            bridge::commands::pet_config,
            bridge::commands::pet_uses_layer_shell,
            bridge::commands::pet_drag_start,
            bridge::commands::pet_drag_delta,
            bridge::commands::pet_layout,
            bridge::commands::pet_input_region,
            bridge::commands::save_pet_position,
            bridge::commands::hotkey_status,
            bridge::commands::pet_hide,
            bridge::commands::pet_snip_available,
            bridge::commands::pet_snip_start,
            bridge::commands::pet_snip_clear,
            bridge::commands::snip_commit,
            bridge::commands::snip_cancel,
            bridge::stage_commands::stage_open,
            bridge::stage_commands::stage_ready,
            bridge::stage_commands::stage_listen,
            bridge::stage_commands::stage_hush,
            bridge::stage_commands::stage_step_back,
            bridge::stage_commands::stage_close,
            bridge::stage_commands::guide_point,
            bridge::stage_commands::guide_clear,
            bridge::permission_commands::system_permissions,
            bridge::permission_commands::request_system_permission,
            bridge::permission_commands::open_system_permission_settings,
            telemetry::telemetry_status,
            telemetry::telemetry_set_enabled,
            telemetry::telemetry_ui_error,
        ])
        .setup(move |app| {
            let runtime = tauri::async_runtime::handle();
            let entered = runtime.inner().enter();
            let visibility = app
                .state::<std::sync::Arc<speech::NativeVisibility>>()
                .inner()
                .clone();
            let speech_app = app.handle().clone();
            let app_state = app.state::<AppState>();
            let vision_cache_path = app.path().app_data_dir()?.join("vision-capabilities.json");
            app.manage(vision_cache::VisionCache::open(vision_cache_path));
            let speech = std::sync::Arc::new(speech::SpeechController::new(
                tts_config,
                app_state.secrets.clone(),
                std::sync::Arc::new(hamnava_audio::tts::ElevenLabsProvider::new(
                    hamnava_net::NetClient::shared()?,
                )),
                credits_voice,
                std::sync::Arc::new(hamnava_audio::output::CpalOutputFactory::new()),
                std::sync::Arc::new(speech::AudioInterlock::new()),
                std::sync::Arc::new(move |label| visibility.visible(label)),
                std::sync::Arc::new(move |event| {
                    let owner = match event.owner {
                        speech::SpeechOwner::Reply { .. } => "panel",
                        speech::SpeechOwner::Preview => "settings",
                    };
                    let _ = speech_app.emit_to(owner, "speech-event", event);
                }),
            ));
            let settings = std::sync::Arc::new(speech::SpeechSettings::new(
                hamnava_core::config_path(),
                app_state.config_write.clone(),
                speech.clone(),
            ));
            let pointer_app = app.handle().clone();
            let pointer =
                pointer::Pointer::new(std::sync::Arc::new(move |cue: hamnava_core::PointCue| {
                    windows::draw::present(&pointer_app, cue.bounds, &cue.shapes, pointer::HOLD_MS);
                }));
            let listener = std::sync::Arc::new(speech::ReplyListener::with_pointer(
                replies,
                segments,
                speech.clone(),
                Some(std::sync::Arc::new(pointer)),
            ));
            setup_bootstrap.install((speech.clone(), settings.clone(), listener.clone()));
            drop(entered);
            speech.set_credits(credits_enabled);
            app.manage(speech.clone());
            app.manage(settings);
            app.manage(listener);
            let store = std::sync::Arc::new(hamnava_audio::models::ModelStore::new(
                app.path().app_data_dir()?.join("voice-models"),
                hamnava_net::NetClient::shared()?,
            )?);
            let local_data = app.path().app_local_data_dir()?;
            let voice_models = std::sync::Arc::new(voice_models::VoiceModels::new(
                store,
                dictation::model_dir(&local_data),
                local_data.join("voice-setup.json"),
            ));
            app.manage(voice_models.clone());
            let mut voice_config = voice_config;
            let model = voice_models.upgraded(voice_config.model);
            if model != voice_config.model {
                voice_config.model = model;
                save_voice_model(model, &app_state.config_write);
            }
            voice_models.first_launch(app.handle(), &voice_config);
            app.manage(windows::driving::StatusBar::default());
            app.manage(bridge::threads::Transcript::new(
                bridge::threads::threads_dir(app.handle()).ok(),
            ));
            let event_app = app.handle().clone();
            let request_app = app.handle().clone();
            let controller = voice::VoiceController::new(
                voice_models,
                dictation::model_dir(&local_data),
                dictation::language_file(&local_data),
                voice_config,
                std::sync::Arc::new(move |event: voice::VoiceEvent| {
                    let listening = matches!(event.event, voice::VoiceEventKind::Recording { .. });
                    // The first recording event is the earliest sign a prompt is coming.
                    if matches!(
                        event.event,
                        voice::VoiceEventKind::Recording { elapsed_ms: 0, .. }
                    ) {
                        // A full queue only costs the head start, never the turn.
                        let _ = event_app
                            .state::<AppState>()
                            .commands
                            .try_send(hamnava_core::CoreCommand::TurnComing);
                        event_app
                            .state::<std::sync::Arc<speech::SpeechController>>()
                            .reply_coming();
                    }
                    event_app
                        .state::<windows::driving::StatusBar>()
                        .listening(&event_app, listening);
                    let _ = event_app.emit_to("panel", "voice-event", event);
                }),
                std::sync::Arc::new(move |request_id| {
                    let _ = request_app.emit_to(
                        "panel",
                        "voice-start-request",
                        serde_json::json!({ "requestId": request_id }),
                    );
                }),
                std::sync::Arc::new(move || Ok(Box::new(speech.before_capture()?))),
            )?;
            app.manage(controller);
            #[cfg(windows)]
            app.manage(dictation::Setup::default());
            // Before the first portal call (hotkeys register on Ready), on the
            // runtime that lives as long as the app.
            #[cfg(target_os = "linux")]
            if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                tauri::async_runtime::block_on(hamnava_platform_wayland::register_app_id());
            }
            tracing::info!("Tauri setup hook entered; creating panel window");
            #[cfg(target_os = "macos")]
            windows::macos::configure_app(app.handle());
            let capture_app = app.handle().clone();
            hamnava_platform::watch_captures(move |phase| {
                windows::around_own_capture(&capture_app, phase);
            });
            // Before the panel, whose page may ask for Settings at once: a request that
            // arrived while this was being built would build a second window.
            windows::settings::create_settings_window(app.handle(), !first_launch)?;
            let panel = windows::panel::create_panel_window(app.handle())?;
            windows::follow::start(app.handle());
            windows::draw::create_draw_window(app.handle())?;
            windows::driving::create_driving_window(app.handle())?;
            windows::permission::create_permission_window(app.handle())?;
            windows::snip::create_snip_window(app.handle())?;
            tracing::info!(label = %panel.label(), "panel window created and shown");
            app.state::<std::sync::Arc<speech::NativeVisibility>>()
                .observe(
                    "panel".into(),
                    panel.is_visible().unwrap_or(false),
                    panel.is_minimized().unwrap_or(true),
                );
            let lifecycle_app = app.handle().clone();
            let lifecycle_panel = panel.clone();
            panel.on_window_event(move |event| {
                let visible = !matches!(
                    event,
                    tauri::WindowEvent::Destroyed | tauri::WindowEvent::CloseRequested { .. }
                ) && lifecycle_panel.is_visible().unwrap_or(false)
                    && !lifecycle_panel.is_minimized().unwrap_or(true);
                lifecycle_app
                    .state::<std::sync::Arc<speech::NativeVisibility>>()
                    .observe("panel".into(), visible, false);
                if !visible {
                    lifecycle_app
                        .state::<std::sync::Arc<speech::SpeechController>>()
                        .owner_hidden("panel".into());
                    lifecycle_app.state::<voice::VoiceController>().cancel_now();
                }
            });
            telemetry::capture("app_ready", &serde_json::json!({}));
            Ok(())
        })
        .build(tauri::generate_context!());
    let app = match app_result {
        Ok(app) => {
            speech_bootstrap.release();
            app
        }
        Err(error) => {
            tauri::async_runtime::block_on(async {
                let _ = speech_bootstrap.shutdown().await;
                let _ = shutdown_commands
                    .send(hamnava_core::CoreCommand::Shutdown)
                    .await;
                let _ = actor_join.await;
            });
            return Err(anyhow::anyhow!("tauri build failed: {error}"));
        }
    };
    tracing::info!("Tauri application built successfully");

    let llm_warmup_task = llm_warmup::spawn(&config.provider, credits_proxy.as_deref());
    let event_bridge_task = bridge::events::spawn_event_bridge(app.handle().clone());
    let telemetry_task = telemetry::watch(app.state::<AppState>().events.subscribe());
    let pending_update = std::sync::Arc::new(updater::PendingUpdate::default());
    let update_task = updater::spawn(app.handle().clone(), pending_update.clone());
    // Only Wayland's portal asks; elsewhere this would be a wasted capture each launch.
    let consent_task = tauri::async_runtime::spawn(async move {
        if std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return;
        }
        if let Some(capturer) = platform_for_consent.capturer() {
            hamnava_core::request_screen_consent(capturer.as_ref(), consent_secrets).await;
        }
    });
    // build() does not run setup: VoiceController only exists once Ready arrives.
    let mut hotkey_tasks = None;
    let mut ipc_trigger = Some(ipc_trigger);

    app.run(move |app_handle, event| {
        hotkey::start_on_ready(&event, &mut ipc_trigger, |trigger| {
            hotkey_tasks = Some(hotkey::install(app_handle, trigger));
        });
        // No Dock icon and no tray: opening the app again is the way back to Settings.
        #[cfg(target_os = "macos")]
        if matches!(event, tauri::RunEvent::Reopen { .. }) {
            if let Err(err) = windows::settings::get_or_create_settings_window(app_handle) {
                tracing::warn!(%err, "could not open Settings");
            }
        }
        if matches!(event, tauri::RunEvent::Exit) {
            if let Some(task) = &llm_warmup_task {
                task.abort();
            }
            if let Some(task) = &update_task {
                task.abort();
            }
            if let Some(tasks) = hotkey_tasks.take() {
                tasks.abort();
            }
            if let Some(follow) = app_handle.try_state::<windows::follow::PetFollow>() {
                follow.shutdown();
            }
            app_handle
                .state::<std::sync::Arc<voice_models::VoiceModels>>()
                .shutdown();
            let controller = app_handle.state::<std::sync::Arc<speech::SpeechController>>();
            controller.new_prompt_attempt();
            let visibility = app_handle.state::<std::sync::Arc<speech::NativeVisibility>>();
            visibility.observe("panel".into(), false, false);
            visibility.observe("settings".into(), false, false);
            app_handle.state::<voice::VoiceController>().cancel_now();
            tauri::async_runtime::block_on(async {
                #[cfg(windows)]
                if let Some(dictation) =
                    app_handle.try_state::<std::sync::Arc<dictation::Controller>>()
                {
                    dictation.shutdown(app_handle).await;
                }
                let listener = app_handle.state::<std::sync::Arc<speech::ReplyListener>>();
                let settings = app_handle.state::<std::sync::Arc<speech::SpeechSettings>>();
                let _ = listener.shutdown().await;
                let _ = settings.shutdown().await;
                let _ = app_handle
                    .state::<voice::VoiceController>()
                    .shutdown()
                    .await;
                if let Err(error) = controller.shutdown().await {
                    tracing::warn!(code = error.code(), "speech cleanup did not finish");
                }
            });
            let commands = shutdown_commands.clone();
            tauri::async_runtime::block_on(async move {
                // A send error here just means the actor already shut
                // itself down; nothing left to notify.
                let _ = commands.send(hamnava_core::CoreCommand::Shutdown).await;
            });
            tauri::async_runtime::block_on(telemetry::finish());
            // `App::run` exits the process after this callback, so this is
            // the last point to install, after the cleanup above.
            pending_update.apply();
        }
    });

    // The event bridge has no natural completion; abort it after the window
    // system exits. Hotkey tasks are owned by the Ready callback and aborted
    // on Exit (or when that callback is dropped).
    event_bridge_task.abort();
    telemetry_task.abort();
    consent_task.abort();
    canvas_assets_task.abort();

    tauri::async_runtime::block_on(async {
        if let Err(err) = actor_join.await {
            tracing::warn!(%err, "session actor task panicked");
        }
    });

    Ok(())
}
