//! Tauri composition root. Desktop (`main.rs`) and mobile (`mobile_entry_point`) both call `run()`.

mod ai;
mod backend;
mod commands;
mod content;
mod diagnostics;
mod files;
mod grammar;
mod links;
mod manage;
mod metrics;
mod native;
mod optimizer;
mod reminders;
mod settings;
mod study;
mod transfer;

use std::path::PathBuf;
use std::sync::Arc;

use backend::Backend;
use diagnostics::SecretService;
use langualinker_application::ports::SecretStore as SecretPort;
use langualinker_contracts::{API_VERSION, AppInfoDto};
use langualinker_infrastructure::logging;
use langualinker_infrastructure::secrets::SecretStore;
use tauri::{AppHandle, Builder, Emitter, Manager, Runtime};

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Build variant (`dev` | `beta` | `release`), validated by `build.rs`.
pub const APP_VARIANT: &str = env!("LL_APP_VARIANT");

/// Event emitted once the shell is ready; the frontend treats it as a signal only.
pub const APP_READY_EVENT: &str = "app-ready";

#[tauri::command]
fn get_app_info() -> AppInfoDto {
    app_info()
}

fn app_info() -> AppInfoDto {
    AppInfoDto {
        api_version: API_VERSION.to_owned(),
        app_name: "LanguaLinker".to_owned(),
        app_version: APP_VERSION.to_owned(),
        mode: APP_VARIANT.to_owned(),
    }
}

fn announce_ready<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    app.emit(APP_READY_EVENT, "ready")
}

/// File logs and crash reports live in the app log directory. Failure is reported on stderr and
/// never prevents the app from starting.
fn start_diagnostics<R: Runtime>(app: &tauri::App<R>) {
    let Some(dir) = log_dir(app) else {
        return;
    };
    logging::install_crash_hook(dir.clone(), APP_VERSION);
    match logging::init_file_logging(&dir) {
        Ok(guard) => {
            app.manage(guard);
            tracing::info!(
                app_version = APP_VERSION,
                app_variant = APP_VARIANT,
                platform = std::env::consts::OS,
                "app started"
            );
        }
        Err(error) => eprintln!("file logging disabled: {error}"),
    }
}

fn log_dir<R: Runtime>(app: &tauri::App<R>) -> Option<PathBuf> {
    app.path()
        .app_log_dir()
        .inspect_err(|error| eprintln!("diagnostics disabled: {error}"))
        .ok()
}

/// The collection lives in the variant's app data directory, so dev/beta/release never share it.
fn open_backend<R: Runtime>(app: &tauri::App<R>) -> Backend {
    let log_dir = log_dir(app);
    // The AI key lives in the platform store (ADR-07); delete-everything removes it there.
    let secrets = SecretStore::native(&app.config().identifier)
        .map(|store| Arc::new(store) as Arc<dyn SecretPort>)
        .inspect_err(|error| tracing::warn!(%error, "no platform secret store"))
        .ok();
    match app.path().app_data_dir() {
        Ok(data_dir) => Backend::open_with(app.handle(), data_dir, log_dir, secrets),
        Err(error) => {
            tracing::error!("app data directory unavailable");
            Backend {
                collection: Err(langualinker_application::AppError::Internal(
                    error.to_string(),
                )),
                log_dir,
            }
        }
    }
}

type BackendFactory<R> = fn(&tauri::App<R>) -> Backend;

/// Registers commands and setup on any runtime, so tests can use the mock runtime.
fn configure<R: Runtime>(
    builder: Builder<R>,
    diagnostics: bool,
    backend: BackendFactory<R>,
) -> Builder<R> {
    let generated: fn(tauri::ipc::Invoke<R>) -> bool = tauri::generate_handler![
        get_app_info,
        commands::get_about_info,
        commands::get_diagnostics_report,
        commands::get_job_status,
        commands::cancel_job,
        commands::get_attributions,
        commands::get_onboarding_state,
        commands::complete_onboarding,
        commands::get_dashboard,
        commands::pick_file,
        commands::preview_deck_import,
        commands::commit_deck_import,
        transfer::preview_import,
        transfer::commit_import,
        transfer::export_deck,
        study::start_study,
        study::resume_study,
        study::update_study_session,
        study::get_rating_preview,
        study::rate_card,
        study::undo_review,
        study::apply_card_action,
        study::get_session_summary,
        study::get_note_content,
        study::set_favorite_association,
        study::resolve_word_link,
        study::add_word_link,
        ai::download_ai_model,
        ai::delete_ai_model,
        manage::get_deck,
        manage::create_deck,
        manage::update_deck,
        manage::delete_deck,
        manage::list_presets,
        manage::save_preset,
        manage::delete_preset,
        optimizer::get_optimizer,
        optimizer::start_optimizer,
        optimizer::apply_optimizer_run,
        optimizer::revert_optimizer_run,
        grammar::get_grammar,
        manage::get_note_details,
        manage::get_editor_data,
        manage::check_duplicate,
        manage::save_note,
        manage::delete_note,
        manage::update_note_content,
        manage::search_words,
        manage::search_cards,
        manage::preview_bulk_action,
        manage::apply_bulk_action,
        settings::get_stats,
        settings::get_settings,
        settings::update_settings,
        settings::preview_reset,
        settings::reset_collection,
        settings::list_backups,
        settings::create_backup,
        settings::delete_backup,
        settings::validate_restore,
        settings::restore_backup,
        settings::share_file,
        settings::request_notification_permission,
        native::speech_status,
        native::speak,
        native::stop_speech,
        native::take_launch_url,
        metrics::report_startup,
        metrics::report_client_error,
        metrics::get_usage_metrics,
        ai::generate_association,
        ai::get_generation_queue,
        ai::update_generation_queue,
        ai::set_ai_api_key,
        diagnostics::probe_secret_store,
        diagnostics::probe_file_open,
        diagnostics::probe_file_save
    ];
    builder
        .setup(move |app| {
            if diagnostics {
                start_diagnostics(app);
            }
            app.manage(SecretService(app.config().identifier.clone()));
            let opened = backend(app);
            // A backup that became due while the app was closed runs now (Phase 12 step 12).
            settings::automatic_backup(&opened);
            app.manage(opened);
            app.manage(files::PickedFiles::default());
            if diagnostics {
                start_outbox_ticker(app.handle().clone());
                // The reminder window rolls forward on every start (Phase 15).
                reminders::sync_in_background(app.handle());
            }
            announce_ready(app.handle())?;
            Ok(())
        })
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::Focused(true) => foreground(window.app_handle()),
            // Leaving the app: the reminders follow today's progress (Phase 15 step 9).
            #[cfg(mobile)]
            tauri::WindowEvent::Suspended => reminders::sync_in_background(window.app_handle()),
            #[cfg(mobile)]
            tauri::WindowEvent::Resumed => foreground(window.app_handle()),
            _ => {}
        })
        .invoke_handler(move |invoke| match commands::reject_pending(invoke) {
            Some(invoke) => generated(invoke),
            None => true,
        })
}

/// How often a running app looks for AI requests waiting for a connection (Phase 13): there is
/// no reliable "back online" signal on every platform, so a cheap periodic check stands in for it.
const OUTBOX_CHECK: std::time::Duration = std::time::Duration::from_secs(60);

/// Periodic outbox check while the app runs (the real app only; tests drive the outbox directly).
fn start_outbox_ticker<R: Runtime>(app: AppHandle<R>) {
    let spawned = std::thread::Builder::new()
        .name("ai-outbox".into())
        .spawn(move || {
            loop {
                std::thread::sleep(OUTBOX_CHECK);
                if let Some(backend) = app.try_state::<Backend>()
                    && let Ok(collection) = backend.collection()
                {
                    backend::resume_outbox(collection);
                }
            }
        });
    if spawned.is_err() {
        tracing::warn!("AI outbox ticker not started");
    }
}

/// The app came back to the foreground: queued AI requests whose retry time has come run now
/// (at most every 15 s), and an automatic backup starts if one became due (checked at most once
/// an hour). Nothing runs while the app is closed (no native scheduler).
fn foreground<R: Runtime>(app: &AppHandle<R>) {
    use std::sync::atomic::{AtomicI64, Ordering};
    static LAST_CHECK: AtomicI64 = AtomicI64::new(0);
    static LAST_OUTBOX: AtomicI64 = AtomicI64::new(0);
    let now = chrono::Utc::now().timestamp_millis();
    let last_outbox = LAST_OUTBOX.load(Ordering::Relaxed);
    if now - last_outbox >= 15_000
        && LAST_OUTBOX
            .compare_exchange(last_outbox, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        && let Some(backend) = app.try_state::<Backend>()
        && let Ok(collection) = backend.collection()
    {
        backend::resume_outbox(collection);
        // The rolling reminder window moves on (and follows a restore, zone or permission change).
        reminders::sync_in_background(app);
    }
    let last = LAST_CHECK.load(Ordering::Relaxed);
    if now - last < 3_600_000
        || LAST_CHECK
            .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_err()
    {
        return;
    }
    if let Some(backend) = app.try_state::<Backend>() {
        settings::automatic_backup(&backend);
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Plugins are registered in every variant, but their commands are reachable only through
    // capabilities: today just the dev-only `diagnostics` one (ADR-12 spikes). Rust code may call
    // them directly (the file probes do). Not part of `configure`, so mock-runtime tests stay lean.
    let builder = Builder::default()
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        // Used from Rust by the navigation guard only: no injected click handler, and the
        // WebView has no opener permission (ADR-21).
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        .plugin(links::guard())
        .plugin(native::init());
    configure(builder, true, open_backend)
        .build(tauri::generate_context!())
        .expect("error while building LanguaLinker")
        .run(|app, event| {
            // Mobile: returning from the background does not always focus a window.
            #[cfg(mobile)]
            if matches!(event, tauri::RunEvent::Resumed) {
                foreground(app);
            }
            #[cfg(not(mobile))]
            let _ = (app, event);
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    use langualinker_application::jobs::{JobKind, NewJob};
    use langualinker_contracts::dto::{
        AboutDto, DiagnosticsReportDto, JobDto, JobEventDto, JobResultDto, JobStatus,
    };
    use langualinker_contracts::{ErrorCode, ErrorDto};
    use langualinker_infrastructure::sqlite::SqliteDatabase;
    use langualinker_infrastructure::system::SystemClock;
    use tauri::ipc::{CallbackFn, InvokeBody};
    use tauri::test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder};
    use tauri::webview::InvokeRequest;
    use tauri::{Listener, Manager, WebviewWindow};

    /// Origin of bundled assets as seen by the ACL ("local" URLs).
    const LOCAL_URL: &str = if cfg!(any(windows, target_os = "android")) {
        "http://tauri.localhost"
    } else {
        "tauri://localhost"
    };

    fn in_memory_backend(app: &tauri::App<MockRuntime>) -> Backend {
        let clock = Arc::new(SystemClock);
        let db = SqliteDatabase::open_in_memory(clock.as_ref())
            .expect("in-memory collection")
            .database;
        let events = Arc::new(backend::TauriEvents(app.handle().clone()));
        Backend {
            collection: backend::Collection::start(Arc::new(db), events, clock),
            log_dir: None,
        }
    }

    fn app() -> tauri::App<MockRuntime> {
        let app = configure(mock_builder(), false, in_memory_backend)
            .build(tauri::generate_context!(test = true))
            .expect("mock app builds");
        // The mock runtime does not run `setup` before the first event-loop iteration.
        app.manage(in_memory_backend(&app));
        app.manage(files::PickedFiles::default());
        app
    }

    fn main_window(app: &tauri::App<MockRuntime>) -> WebviewWindow<MockRuntime> {
        app.get_webview_window("main")
            .or_else(|| {
                tauri::WebviewWindowBuilder::new(app, "main", Default::default())
                    .build()
                    .ok()
            })
            .expect("main window")
    }

    fn invoke(
        window: &WebviewWindow<MockRuntime>,
        cmd: &str,
        body: serde_json::Value,
    ) -> Result<serde_json::Value, serde_json::Value> {
        get_ipc_response(
            window,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: LOCAL_URL.parse().unwrap(),
                body: InvokeBody::Json(body),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
        .map(|response| response.deserialize::<serde_json::Value>().unwrap())
    }

    #[test]
    fn app_info_uses_the_shared_contract() {
        let value = serde_json::to_value(app_info()).unwrap();
        assert_eq!(value["apiVersion"], API_VERSION);
        assert_eq!(value["appName"], "LanguaLinker");
        assert_eq!(value["appVersion"], APP_VERSION);
        assert!(["dev", "beta", "release"].contains(&value["mode"].as_str().unwrap()));
    }

    fn config(json: &str) -> serde_json::Value {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn variants_install_side_by_side() {
        let release = config(include_str!("../tauri.conf.json"));
        let dev = config(include_str!("../tauri.dev.conf.json"));
        let beta = config(include_str!("../tauri.beta.conf.json"));
        let mobile = config(include_str!("../tauri.mobile.conf.json"));
        let base = release["identifier"].as_str().unwrap();
        assert_eq!(base, "com.mila.langualinker");
        // Mobile projects are generated for the base identifier; Gradle adds the variant suffix.
        assert_eq!(mobile["identifier"], base);
        for (overlay, variant) in [(&dev, "dev"), (&beta, "beta")] {
            assert_eq!(overlay["identifier"], format!("{base}.{variant}"));
            assert_ne!(overlay["productName"], release["productName"]);
        }
    }

    #[test]
    fn only_dev_bundles_the_demo_frontend() {
        let frontend = |json: &str| config(json)["build"]["frontendDist"].clone();
        assert_eq!(
            frontend(include_str!("../tauri.conf.json")),
            "../frontend/dist-release"
        );
        assert_eq!(
            frontend(include_str!("../tauri.beta.conf.json")),
            "../frontend/dist-beta"
        );
        assert_eq!(
            frontend(include_str!("../tauri.dev.conf.json")),
            "../frontend/dist"
        );
    }

    #[test]
    fn get_app_info_is_reachable_over_ipc() {
        let app = app();
        let window = main_window(&app);
        let response = invoke(&window, "get_app_info", serde_json::json!({})).expect("allowed");
        assert_eq!(response["apiVersion"], API_VERSION);
        assert_eq!(response["appName"], "LanguaLinker");
    }

    /// The real command answers in the shape frozen in contract v1, which the frontend's
    /// adapter conformance test replays (`frontend/tests/contractV1.test.ts`).
    #[test]
    fn get_app_info_matches_the_frozen_v1_sample() {
        let samples = config(include_str!("../../crates/contracts/v1/samples.json"));
        let sample = samples["calls"]
            .as_array()
            .unwrap()
            .iter()
            .find(|call| call["operation"] == "getAppInfo")
            .expect("getAppInfo sample");
        assert_eq!(sample["command"], "get_app_info");
        let app = app();
        let response =
            invoke(&main_window(&app), "get_app_info", serde_json::json!({})).expect("allowed");
        let keys = |value: &serde_json::Value| {
            value
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(keys(&response), keys(&sample["output"]));
        assert!(
            response
                .as_object()
                .unwrap()
                .values()
                .all(serde_json::Value::is_string)
        );
    }

    #[test]
    fn commands_outside_the_capability_are_rejected() {
        let app = app();
        let window = main_window(&app);
        // core:window is not granted to the main window.
        let denied = invoke(
            &window,
            "plugin:window|close",
            serde_json::json!({ "label": "main" }),
        );
        let message = denied
            .expect_err("window plugin must be denied")
            .to_string();
        assert!(message.contains("not allowed"), "{message}");
        let unknown = invoke(&window, "does_not_exist", serde_json::json!({}));
        assert!(unknown.is_err());
    }

    #[test]
    fn ready_event_reaches_listeners() {
        let app = app();
        let (sender, receiver) = mpsc::channel();
        app.listen_any(APP_READY_EVENT, move |event| {
            sender.send(event.payload().to_owned()).unwrap();
        });
        announce_ready(app.handle()).unwrap();
        let payload = receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(payload, "\"ready\"");
    }

    /// Every callable operation of the frozen catalogue as `(operation, command)`.
    fn catalogue_commands() -> Vec<(String, String)> {
        let catalogue = config(include_str!("../../crates/contracts/v1/catalogue.json"));
        catalogue["operations"]
            .as_object()
            .unwrap()
            .iter()
            .filter(|(_, spec)| spec["kind"] != "subscription")
            .map(|(operation, spec)| {
                let command = spec["command"].as_str().unwrap().to_owned();
                (operation.clone(), command)
            })
            .collect()
    }

    #[test]
    fn capability_grants_exactly_the_contract_commands() {
        let capability = config(include_str!("../capabilities/default.json"));
        let permissions: Vec<&str> = capability["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|permission| permission.as_str().unwrap())
            .collect();
        let mut commands: Vec<String> = catalogue_commands()
            .into_iter()
            .map(|(_, command)| format!("allow-{}", command.replace('_', "-")))
            .collect();
        commands.sort();
        let mut granted: Vec<String> = permissions[1..].iter().map(|p| (*p).to_owned()).collect();
        granted.sort();
        assert_eq!(permissions[0], "core:event:default");
        assert_eq!(granted, commands);
        assert_eq!(capability["windows"], serde_json::json!(["main"]));
    }

    /// The `input` of the first frozen sample of `command`, as the Tauri adapter sends it.
    fn sample_body(command: &str) -> serde_json::Value {
        let samples = config(include_str!("../../crates/contracts/v1/samples.json"));
        samples["calls"]
            .as_array()
            .unwrap()
            .iter()
            .find(|call| call["command"] == command)
            .and_then(|call| call["args"].as_array()?.first().cloned())
            .map_or_else(
                || serde_json::json!({}),
                |input| serde_json::json!({ "input": input }),
            )
    }

    fn error_code(error: serde_json::Value) -> ErrorCode {
        serde_json::from_value::<ErrorDto>(error.clone())
            .unwrap_or_else(|_| panic!("not an ErrorDto: {error}"))
            .code
    }

    /// Integration checklist rule 1: every v1 command is registered and answers with a payload
    /// or an `ErrorDto`; pending ones answer `NOT_IMPLEMENTED` naming their operation.
    #[test]
    fn every_contract_command_answers_with_a_payload_or_an_error_dto() {
        let app = app();
        let window = main_window(&app);
        for (operation, command) in catalogue_commands() {
            let pending = commands::pending().iter().any(|(name, _)| *name == command);
            match invoke(&window, &command, sample_body(&command)) {
                Ok(_) => assert!(!pending, "{command} answered although it is pending"),
                Err(error) => {
                    let dto: ErrorDto = serde_json::from_value(error.clone())
                        .unwrap_or_else(|_| panic!("{command}: not an ErrorDto: {error}"));
                    if pending {
                        assert_eq!(dto.code, ErrorCode::NotImplemented, "{command}");
                        assert_eq!(dto.details.unwrap()["operation"], operation.as_str());
                    } else {
                        assert_ne!(dto.code, ErrorCode::NotImplemented, "{command}");
                    }
                }
            }
        }
        assert_eq!(
            commands::pending().len() + commands::IMPLEMENTED.len(),
            catalogue_commands().len(),
            "every implemented command is a catalogue command"
        );
    }

    #[test]
    fn about_info_and_diagnostics_answer_in_the_frozen_shape() {
        let app = app();
        let window = main_window(&app);
        let about = invoke(&window, "get_about_info", serde_json::json!({})).unwrap();
        let about: AboutDto = serde_json::from_value(about).unwrap();
        assert_eq!(about.schema_version, Some(11));
        assert_eq!(about.api_version, API_VERSION);
        assert_eq!(
            (about.fsrs_version.as_str(), about.content_version.as_str()),
            ("FSRS-6", "none")
        );
        let report = invoke(&window, "get_diagnostics_report", serde_json::json!({})).unwrap();
        let report: DiagnosticsReportDto = serde_json::from_value(report).unwrap();
        assert!(report.lines.is_empty());
        assert_eq!(report.generated_at.len(), 24);
    }

    /// Phase 18 over IPC: the optimizer view of a preset without history, the refusal to start
    /// below the minimum and the errors of apply/revert, all in contract shapes.
    #[test]
    fn optimizer_commands_answer_in_the_contract_shapes() {
        use langualinker_contracts::dto::{OptimizerDto, PresetDto};
        let app = app();
        let window = main_window(&app);
        let call = |command: &str, input: serde_json::Value| {
            invoke(&window, command, serde_json::json!({ "input": input }))
        };
        let presets: Vec<PresetDto> =
            serde_json::from_value(call("list_presets", serde_json::json!(null)).unwrap()).unwrap();
        let preset = &presets[0];
        let view: OptimizerDto = serde_json::from_value(
            call(
                "get_optimizer",
                serde_json::json!({ "presetId": preset.id }),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(view.preset_id, preset.id);
        assert_eq!(view.preset_version, preset.version);
        assert_eq!(view.current_weights, preset.config.weights);
        assert_eq!(view.default_weights.len(), 21);
        assert_eq!((view.dataset.usable, view.minimum_reviews), (0, 200));
        assert_eq!(view.recommended_reviews, 1000);
        assert!(view.runs.is_empty() && view.running_job_id.is_none());

        let refused = call(
            "start_optimizer",
            serde_json::json!({ "operationId": "o1", "presetId": preset.id }),
        )
        .unwrap_err();
        let refused: ErrorDto = serde_json::from_value(refused).unwrap();
        assert_eq!(refused.code, ErrorCode::ValidationFailed);
        assert_eq!(refused.details.unwrap()["reason"], "notEnoughReviews");

        for command in ["apply_optimizer_run", "revert_optimizer_run"] {
            let missing = call(
                command,
                serde_json::json!({ "operationId": format!("{command}-1"), "runId": "99",
                "expectedVersion": preset.version }),
            )
            .unwrap_err();
            assert_eq!(error_code(missing), ErrorCode::NotFound, "{command}");
        }
        let unknown = call("get_optimizer", serde_json::json!({ "presetId": "999" })).unwrap_err();
        assert_eq!(error_code(unknown), ErrorCode::NotFound);
        let malformed = call("get_optimizer", serde_json::json!({ "presetId": "x" })).unwrap_err();
        assert_eq!(error_code(malformed), ErrorCode::ValidationFailed);
    }

    /// Phase 8 over IPC: onboarding installs the bundled decks through the prepare job, and the
    /// dashboard and licences read them back in the contract shapes.
    #[test]
    fn onboarding_installs_bundled_decks_and_the_dashboard_lists_them() {
        use langualinker_contracts::dto::{AttributionDto, DashboardDto, OnboardingStateDto};
        let app = app();
        let window = main_window(&app);
        let state: OnboardingStateDto = serde_json::from_value(
            invoke(&window, "get_onboarding_state", serde_json::json!({})).unwrap(),
        )
        .unwrap();
        assert!(!state.completed);
        assert_eq!(state.available_decks.len(), 6);
        let guids: Vec<String> = state
            .available_decks
            .iter()
            .map(|deck| deck.guid.clone())
            .collect();
        let input = serde_json::json!({ "input": {
            "operationId": "op-onboarding", "nativeLanguage": "pl", "targetLanguages": ["de", "en", "es"],
            "dailyGoal": 30, "deckGuids": guids,
        }});
        let job: JobDto =
            serde_json::from_value(invoke(&window, "complete_onboarding", input).unwrap()).unwrap();
        let mut status = job.clone();
        for _ in 0..400 {
            status = serde_json::from_value(
                invoke(
                    &window,
                    "get_job_status",
                    serde_json::json!({ "input": job.job_id }),
                )
                .unwrap(),
            )
            .unwrap();
            if matches!(status.status, JobStatus::Succeeded | JobStatus::Failed) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            matches!(status.result, Some(JobResultDto::PrepareContent { created: 5024, ref deck_ids, .. }) if deck_ids.len() == 6),
            "{status:?}"
        );
        let dashboard: DashboardDto = serde_json::from_value(
            invoke(&window, "get_dashboard", serde_json::json!({})).unwrap(),
        )
        .unwrap();
        assert_eq!(dashboard.decks.len(), 6);
        assert_eq!(dashboard.daily_goal, 30);
        assert_eq!(
            dashboard
                .decks
                .iter()
                .map(|deck| deck.counts.total)
                .sum::<u32>(),
            10048
        );
        // New cards shown for today respect the preset's daily limit (Phase 10).
        assert!(dashboard.decks.iter().all(|deck| deck.counts.new <= 20));
        // Contract 1.6: every bundled deck carries its CEFR level (Spanish spans A1–A2).
        assert!(dashboard.decks.iter().all(|deck| {
            let expected = if deck.guid.starts_with("bundled-es-") {
                "A1-A2"
            } else {
                "A1"
            };
            deck.level.as_deref() == Some(expected)
        }));
        let grammar: langualinker_contracts::dto::GrammarDto = serde_json::from_value(
            invoke(
                &window,
                "get_grammar",
                serde_json::json!({ "input": { "deckId": null } }),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(grammar.decks.len(), 3, "the three sentence decks have tips");
        let counts: Vec<u32> = grammar
            .decks
            .iter()
            .map(|deck| deck.section_count)
            .collect();
        // 35–38 chapters per book; a chapter without tips (e.g. a review) is not counted.
        assert!(counts.iter().all(|count| *count >= 30), "{counts:?}");
        let first = grammar.deck.expect("the first deck is returned");
        assert_eq!(first.deck_id, grammar.decks[0].deck_id);
        assert!(first.sections.iter().all(|section| section.title.is_some()));
        let missing = invoke(
            &window,
            "get_grammar",
            serde_json::json!({ "input": { "deckId": "999999" } }),
        )
        .unwrap_err();
        assert_eq!(error_code(missing), ErrorCode::NotFound);
        let state: OnboardingStateDto = serde_json::from_value(
            invoke(&window, "get_onboarding_state", serde_json::json!({})).unwrap(),
        )
        .unwrap();
        assert!(state.completed);
        assert_eq!(state.installed_deck_guids.len(), 6);
        let licences: Vec<AttributionDto> = serde_json::from_value(
            invoke(&window, "get_attributions", serde_json::json!({})).unwrap(),
        )
        .unwrap();
        assert!(
            licences
                .iter()
                .any(|item| item.license.contains("rights audit pending"))
        );
        let error = invoke(
            &window,
            "complete_onboarding",
            serde_json::json!({ "input": { "operationId": "op-bad", "nativeLanguage": "pl",
                "targetLanguages": ["de"], "dailyGoal": 0, "deckGuids": [] } }),
        )
        .unwrap_err();
        assert_eq!(error_code(error), ErrorCode::ValidationFailed);
    }

    /// Phase 11 over IPC: deck, preset, editor, details, browser and bulk commands accept the
    /// contract inputs, answer the contract shapes and keep the editing rules (two cards for a
    /// reversed note, idempotent retries, conflicts on stale versions, stale bulk selections).
    #[test]
    fn content_management_runs_end_to_end_over_ipc() {
        use langualinker_contracts::dto::{
            BulkPreviewDto, BulkResultDto, CardPageDto, DeckOverviewDto, DeleteDeckResultDto,
            EditorDataDto, NoteDetailsDto, PresetDto, WordMatchDto,
        };
        let app = app();
        let window = main_window(&app);
        let call = |cmd: &str, input: serde_json::Value| {
            invoke(&window, cmd, serde_json::json!({ "input": input }))
        };
        let deck: DeckOverviewDto = serde_json::from_value(
            call(
                "create_deck",
                serde_json::json!({ "operationId": "d1", "name": "Hiszpański",
                "parentId": null, "targetLanguage": "es", "deckType": "Linguistic" }),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(deck.type_options.len(), 3);
        let deck_id = deck.deck.id.clone();
        let editor: EditorDataDto =
            serde_json::from_value(call("get_editor_data", serde_json::json!(null)).unwrap())
                .unwrap();
        assert_eq!(editor.note_types.len(), 4);
        assert!(editor.decks.iter().any(|option| option.id == deck_id));

        let save = serde_json::json!({ "operationId": "n1", "noteId": null,
            "expectedVersion": null, "deckId": deck_id, "noteTypeKind": "BasicAndReversed",
            "front": "el perro", "back": "pies", "tags": ["zwierzęta"],
            "manualAssociation": "Pero ro — pies szczeka", "grammarTips": ["el perro, los perros"],
            "wordLinks": null });
        let note: NoteDetailsDto =
            serde_json::from_value(call("save_note", save.clone()).unwrap()).unwrap();
        assert_eq!(note.cards.len(), 2);
        assert_eq!(
            note.target_language,
            langualinker_contracts::dto::TargetLanguage::Es
        );
        let retried: NoteDetailsDto =
            serde_json::from_value(call("save_note", save).unwrap()).unwrap();
        assert_eq!(
            retried.note.id, note.note.id,
            "a retry returns the first note"
        );

        let words: Vec<WordMatchDto> = serde_json::from_value(
            call(
                "search_words",
                serde_json::json!({ "targetLanguage": "es", "text": "perro",
                "limit": 5 }),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(words.len(), 1);

        let details: NoteDetailsDto = serde_json::from_value(
            invoke(
                &window,
                "get_note_details",
                serde_json::json!({ "input": note.cards[1].id }),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(details.grammar_tips.len(), 1);
        let stale = call(
            "delete_note",
            serde_json::json!({ "operationId": "del-stale",
            "noteId": note.note.id, "expectedVersion": 99 }),
        )
        .unwrap_err();
        assert_eq!(error_code(stale), ErrorCode::VersionConflict);

        let page: CardPageDto = serde_json::from_value(
            call(
                "search_cards",
                serde_json::json!({ "query": "perro", "deckId": null,
                "tag": null, "states": [], "flags": [], "sort": "due", "direction": "asc",
                "cursor": null, "pageSize": 50 }),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(page.total, 2);
        let selection = serde_json::json!({ "kind": "query", "filterVersion": page.filter_version,
            "excludedCardIds": [] });
        let preview: BulkPreviewDto = serde_json::from_value(
            call(
                "preview_bulk_action",
                serde_json::json!({ "selection": selection,
                "action": { "type": "flag", "flag": "red" } }),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!((preview.affected, preview.notes), (2, 1));
        let applied: BulkResultDto = serde_json::from_value(
            call(
                "apply_bulk_action",
                serde_json::json!({ "operationId": "b1",
                "selection": selection, "action": { "type": "flag", "flag": "red" } }),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(applied.affected, 2);
        let stale = call(
            "preview_bulk_action",
            serde_json::json!({ "selection": selection,
            "action": { "type": "suspend" } }),
        )
        .unwrap_err();
        assert_eq!(error_code(stale), ErrorCode::PreviewStale);

        let presets: Vec<PresetDto> =
            serde_json::from_value(call("list_presets", serde_json::json!(null)).unwrap()).unwrap();
        assert!(presets[0].built_in);
        let mut config = serde_json::to_value(&presets[0].config).unwrap();
        config["newPerDay"] = serde_json::json!(5);
        let clone: PresetDto = serde_json::from_value(
            call(
                "save_preset",
                serde_json::json!({ "operationId": "p1", "presetId": null,
                "expectedVersion": null, "name": "Powoli", "config": config }),
            )
            .unwrap(),
        )
        .unwrap();
        let moved: DeckOverviewDto = serde_json::from_value(
            call(
                "update_deck",
                serde_json::json!({ "operationId": "u1", "deckId": deck_id,
                "expectedVersion": deck.deck.version, "patch": { "presetId": clone.id } }),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(moved.preset_name, "Powoli");
        let deleted: DeleteDeckResultDto = serde_json::from_value(
            call(
                "delete_deck",
                serde_json::json!({ "operationId": "x1", "deckId": deck_id,
                "expectedVersion": moved.deck.version }),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!((deleted.deleted_decks, deleted.deleted_cards), (1, 2));
        let gone =
            invoke(&window, "get_deck", serde_json::json!({ "input": deck_id })).unwrap_err();
        assert_eq!(error_code(gone), ErrorCode::Deleted);
        let removed = call(
            "delete_preset",
            serde_json::json!({ "operationId": "dp1", "presetId": clone.id,
            "expectedVersion": clone.version }),
        )
        .unwrap();
        assert_eq!(removed, serde_json::json!({ "movedDecks": 0 }));
    }

    /// A mock app over a collection file in `dir`, opened as the real app opens it.
    fn app_at(dir: &std::path::Path) -> tauri::App<MockRuntime> {
        let app = configure(mock_builder(), false, in_memory_backend)
            .build(tauri::generate_context!(test = true))
            .expect("mock app builds");
        app.manage(Backend::open(app.handle(), dir.to_path_buf(), None));
        app.manage(files::PickedFiles::default());
        app
    }

    fn wait_for_job(window: &WebviewWindow<MockRuntime>, job: &JobDto) -> JobDto {
        let mut status = job.clone();
        for _ in 0..400 {
            status = serde_json::from_value(
                invoke(
                    window,
                    "get_job_status",
                    serde_json::json!({ "input": job.job_id }),
                )
                .unwrap(),
            )
            .unwrap();
            if matches!(status.status, JobStatus::Succeeded | JobStatus::Failed) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        status
    }

    /// Phase 10 DoD over IPC: fresh install → onboarding (DE) → 20 ratings with an undo →
    /// restart → the session, its history and every card's due date are as committed, and the
    /// bundled content is not imported again.
    #[test]
    fn twenty_ratings_survive_a_restart_with_their_due_dates_and_history() {
        use langualinker_application::repositories::UnitOfWork;
        use langualinker_contracts::dto::{
            DashboardDto, OnboardingStateDto, RatingPreviewDto, ReviewResultDto, SessionSummaryDto,
            StudySessionDto, StudySessionStatus, TargetLanguage,
        };
        use langualinker_domain::CardId;

        let dir = std::env::temp_dir().join(format!("ll-phase10-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut due_by_card: std::collections::HashMap<String, Option<String>> = Default::default();
        let session_id;
        {
            let app = app_at(&dir);
            let window = main_window(&app);
            let state: OnboardingStateDto = serde_json::from_value(
                invoke(&window, "get_onboarding_state", serde_json::json!({})).unwrap(),
            )
            .unwrap();
            let german: Vec<String> = state
                .available_decks
                .iter()
                .filter(|deck| deck.target_language == TargetLanguage::De)
                .map(|deck| deck.guid.clone())
                .collect();
            let job: JobDto = serde_json::from_value(
                invoke(
                    &window,
                    "complete_onboarding",
                    serde_json::json!({ "input": {
                        "operationId": "op-onboarding", "nativeLanguage": "pl",
                        "targetLanguages": ["de"], "dailyGoal": 20, "deckGuids": german,
                    }}),
                )
                .unwrap(),
            )
            .unwrap();
            assert_eq!(wait_for_job(&window, &job).status, JobStatus::Succeeded);

            let session: StudySessionDto = serde_json::from_value(
                invoke(
                    &window,
                    "start_study",
                    serde_json::json!({ "input": { "operationId": "op-start", "deckId": null } }),
                )
                .unwrap(),
            )
            .unwrap();
            session_id = session.session_id.clone();
            let mut current = session.current.expect("a first card");
            let mut rated = 0;
            while rated < 20 {
                let preview: RatingPreviewDto = serde_json::from_value(
                    invoke(
                        &window,
                        "get_rating_preview",
                        serde_json::json!({ "input": {
                            "sessionId": session_id, "cardId": current.card_id,
                            "cardVersion": current.version,
                        }}),
                    )
                    .unwrap(),
                )
                .unwrap();
                let rating = if rated % 5 == 0 { "Again" } else { "Good" };
                let body = serde_json::json!({ "input": {
                    "operationId": format!("op-rate-{rated}"), "sessionId": session_id,
                    "cardId": current.card_id, "cardVersion": current.version,
                    "previewToken": preview.preview_token, "rating": rating, "answerMs": 2500,
                }});
                let result: ReviewResultDto =
                    serde_json::from_value(invoke(&window, "rate_card", body.clone()).unwrap())
                        .unwrap();
                // A double tap (same operationId) does not rate twice.
                let again: ReviewResultDto =
                    serde_json::from_value(invoke(&window, "rate_card", body).unwrap()).unwrap();
                assert_eq!(again.reviewed_count, result.reviewed_count);
                rated += 1;
                assert_eq!(result.reviewed_count, rated);
                if rated == 20 {
                    // Undo the last rating and make it again.
                    let undone: ReviewResultDto = serde_json::from_value(
                        invoke(
                            &window,
                            "undo_review",
                            serde_json::json!({ "input": {
                                "operationId": "op-undo", "sessionId": session_id,
                            }}),
                        )
                        .unwrap(),
                    )
                    .unwrap();
                    assert_eq!(undone.reviewed_count, 19);
                    let card = undone.next.expect("the undone card is shown again");
                    assert_eq!(card.card_id, result.reviewed.card_id);
                    let preview: RatingPreviewDto = serde_json::from_value(
                        invoke(
                            &window,
                            "get_rating_preview",
                            serde_json::json!({ "input": {
                                "sessionId": session_id, "cardId": card.card_id,
                                "cardVersion": card.version,
                            }}),
                        )
                        .unwrap(),
                    )
                    .unwrap();
                    let redo: ReviewResultDto = serde_json::from_value(
                        invoke(
                            &window,
                            "rate_card",
                            serde_json::json!({ "input": {
                                "operationId": "op-redo", "sessionId": session_id,
                                "cardId": card.card_id, "cardVersion": card.version,
                                "previewToken": preview.preview_token, "rating": "Easy",
                                "answerMs": 1000,
                            }}),
                        )
                        .unwrap(),
                    )
                    .unwrap();
                    assert_eq!(redo.reviewed_count, 20);
                    due_by_card.insert(redo.reviewed.card_id.clone(), redo.reviewed.due_at);
                    break;
                }
                due_by_card.insert(result.reviewed.card_id.clone(), result.reviewed.due_at);
                current = result.next.expect("more than 20 German cards are due");
            }
        }

        // Restart: a new process opens the same file.
        let app = app_at(&dir);
        let window = main_window(&app);
        let dashboard: DashboardDto = serde_json::from_value(
            invoke(&window, "get_dashboard", serde_json::json!({})).unwrap(),
        )
        .unwrap();
        assert_eq!(dashboard.decks.len(), 2, "content is not imported again");
        assert_eq!(dashboard.studied_today, 20);
        assert_eq!(dashboard.streak_days, 1);
        let open = dashboard.resumable.expect("the open session is offered");
        assert_eq!(open.session_id, session_id);
        assert_eq!(open.reviewed_count, 20);

        let resumed: StudySessionDto = serde_json::from_value(
            invoke(
                &window,
                "resume_study",
                serde_json::json!({ "input": session_id }),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(resumed.reviewed_count, 20);
        assert_ne!(resumed.status, StudySessionStatus::Finished);

        let summary: SessionSummaryDto = serde_json::from_value(
            invoke(
                &window,
                "get_session_summary",
                serde_json::json!({ "input": session_id }),
            )
            .unwrap(),
        )
        .unwrap();
        let ratings = summary.ratings;
        assert_eq!((ratings.again, ratings.good, ratings.easy), (4, 15, 1));
        assert_eq!(summary.again_cards.len(), 4);

        let backend = app.state::<Backend>();
        let db = backend.collection.as_ref().unwrap().db.clone();
        for (card, due) in due_by_card {
            let id = CardId(card.parse().unwrap());
            let (stored, logs) = db
                .read(move |tx| Ok((tx.card(id)?.unwrap(), tx.review_logs(id)?)))
                .unwrap();
            assert_eq!(stored.due_at.map(backend::iso), due, "card {card}");
            let valid = logs
                .iter()
                .filter(|log| log.invalidated_at.is_none())
                .count();
            assert_eq!(valid, 1, "card {card}: one valid rating");
        }
        drop(app);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A package as `apkg-convert` writes it: one note with review progress and history.
    fn tiny_package() -> Vec<u8> {
        let body = concat!(
            r#"{"guid":"anki-tiny-1","front":"das Fenster","back":"okno","#,
            r#""cards":[{"ordinal":0,"state":"review","queue":"review","dueAtMs":1800000000000,"position":null,"scheduledDays":6,"stability":6.5,"difficulty":4.0,"ease":2500,"reps":3,"lapses":0,"lastReviewAtMs":1770000000000,"flag":0}],"#,
            r#""reviews":[{"ordinal":0,"reviewedAtMs":1770000000000,"rating":3,"kind":"review","scheduledDays":6,"ease":2500,"durationMs":4000}]}"#,
            "\n"
        );
        let manifest = serde_json::json!({
            "schemaVersion": 2, "source": "import", "deckGuid": "anki-deck-tiny", "contentVersion": "2026.11.04",
            "name": "Tiny", "description": "Import z Anki: tiny.apkg", "level": "A1", "nativeLanguage": "pl",
            "targetLanguage": "de", "deckType": "Linguistic", "noteType": "Basic", "contentKind": "words",
            "notesFile": "notes.ndjson", "sha256": langualinker_content::reader::sha256_hex(body.as_bytes()),
            "expectedNotes": 1, "expectedCards": 1,
            "license": {"name": "Personal", "attribution": null, "url": null, "rightsConfirmed": false},
            "review": {"status": "pending", "reviewer": null, "reviewedAt": null}
        });
        let mut package =
            serde_json::to_vec(&serde_json::json!({ "package": 1, "manifest": manifest })).unwrap();
        package.push(b'\n');
        package.extend_from_slice(body.as_bytes());
        package
    }

    /// Contract 1.2 over IPC: a picked package is previewed, imported with its progress and
    /// history, and a stale or foreign file is refused.
    #[test]
    fn deck_packages_are_previewed_and_imported_with_progress() {
        use langualinker_contracts::dto::{DashboardDto, DeckImportPreviewDto};
        let app = app();
        let window = main_window(&app);
        let files = app.state::<files::PickedFiles>();
        let picked = files.register("tiny.ndjson".into(), tiny_package());
        let preview: DeckImportPreviewDto = serde_json::from_value(
            invoke(
                &window,
                "preview_deck_import",
                serde_json::json!({ "input": { "fileToken": picked.token } }),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            (preview.notes, preview.scheduled_cards, preview.reviews),
            (1, 1, 1)
        );
        assert_eq!(preview.existing_deck_id, None);
        let job: JobDto = serde_json::from_value(
            invoke(
                &window,
                "commit_deck_import",
                serde_json::json!({ "input": { "operationId": "op-deck", "previewToken": preview.preview_token } }),
            )
            .unwrap(),
        )
        .unwrap();
        let mut status = job.clone();
        for _ in 0..400 {
            status = serde_json::from_value(
                invoke(
                    &window,
                    "get_job_status",
                    serde_json::json!({ "input": job.job_id }),
                )
                .unwrap(),
            )
            .unwrap();
            if matches!(status.status, JobStatus::Succeeded | JobStatus::Failed) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            matches!(status.result, Some(JobResultDto::Import { create: 1, .. })),
            "{status:?}"
        );
        let dashboard: DashboardDto = serde_json::from_value(
            invoke(&window, "get_dashboard", serde_json::json!({})).unwrap(),
        )
        .unwrap();
        let deck = dashboard
            .decks
            .iter()
            .find(|deck| deck.name == "Tiny")
            .expect("imported deck");
        assert!(!deck.bundled);
        assert_eq!(
            (deck.counts.total, deck.counts.new),
            (1, 0),
            "the card arrives with its progress"
        );

        let stale = invoke(
            &window,
            "commit_deck_import",
            serde_json::json!({ "input": { "operationId": "op-other", "previewToken": "nope" } }),
        )
        .unwrap_err();
        assert_eq!(error_code(stale), ErrorCode::PreviewStale);
        let zip = files.register("deck.apkg".into(), b"PK\x03\x04rest".to_vec());
        let unsupported = invoke(
            &window,
            "preview_deck_import",
            serde_json::json!({ "input": { "fileToken": zip.token } }),
        )
        .unwrap_err();
        assert_eq!(
            error_code(unsupported.clone()),
            ErrorCode::UnsupportedFormat
        );
        assert_eq!(unsupported["details"]["format"], "apkg");
        let missing = invoke(
            &window,
            "preview_deck_import",
            serde_json::json!({ "input": { "fileToken": "gone" } }),
        )
        .unwrap_err();
        assert_eq!(error_code(missing), ErrorCode::NotFound);
    }

    /// Phase 12 over IPC on a collection file: settings are versioned and idempotent, statistics
    /// answer in the contract shape, a backup is listed, validated and restored (the restore job
    /// stays readable across the swap), and a reset needs the phrase from its preview.
    #[test]
    fn settings_statistics_backup_restore_and_reset_run_over_ipc() {
        use langualinker_contracts::dto::{
            BackupDto, JobResultDto, ResetPreviewDto, RestorePreviewDto, SettingsDto, StatsDto,
        };
        let dir = std::env::temp_dir().join(format!("ll-phase12-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let app = app_at(&dir);
        let window = main_window(&app);
        let call = |cmd: &str, input: serde_json::Value| {
            invoke(&window, cmd, serde_json::json!({ "input": input }))
        };

        let settings: SettingsDto =
            serde_json::from_value(invoke(&window, "get_settings", serde_json::json!({})).unwrap())
                .unwrap();
        assert_eq!(settings.version, 1);
        assert_eq!(settings.backup.retention, 3);
        let providers: Vec<&str> = settings
            .ai
            .providers
            .iter()
            .map(|provider| provider.id.as_str())
            .collect();
        assert_eq!(providers, ["anthropic", "gemini", "openaiCompatible"]);
        assert!(!settings.ai.has_api_key);
        let update = serde_json::json!({ "operationId": "s1", "expectedVersion": 1,
            "patch": { "dailyGoal": 25, "uiLanguage": "en", "dayCutoffHour": 5, "aiEndpoint": null } });
        let updated: SettingsDto =
            serde_json::from_value(call("update_settings", update.clone()).unwrap()).unwrap();
        assert_eq!(
            (updated.daily_goal, updated.day_cutoff_hour, updated.version),
            (25, 5, 2)
        );
        // A retry does not apply the patch again (and does not conflict).
        let retried: SettingsDto =
            serde_json::from_value(call("update_settings", update).unwrap()).unwrap();
        assert_eq!(retried.version, 2);
        let stale = call(
            "update_settings",
            serde_json::json!({ "operationId": "s2", "expectedVersion": 1, "patch": { "dailyGoal": 5 } }),
        )
        .unwrap_err();
        assert_eq!(error_code(stale), ErrorCode::VersionConflict);
        let invalid = call(
            "update_settings",
            serde_json::json!({ "operationId": "s3", "expectedVersion": 2, "patch": { "timeZone": "Nowhere/City" } }),
        )
        .unwrap_err();
        assert_eq!(error_code(invalid), ErrorCode::ValidationFailed);

        let deck: langualinker_contracts::dto::DeckOverviewDto = serde_json::from_value(
            call(
                "create_deck",
                serde_json::json!({ "operationId": "d1", "name": "Angielski", "parentId": null,
                    "targetLanguage": "en", "deckType": "Simple" }),
            )
            .unwrap(),
        )
        .unwrap();
        let note = serde_json::json!({ "operationId": "n1", "noteId": null, "expectedVersion": null,
            "deckId": deck.deck.id, "noteTypeKind": "BasicAndReversed", "front": "the dog",
            "back": "pies", "tags": [], "manualAssociation": null, "grammarTips": [], "wordLinks": null });
        call("save_note", note).unwrap();

        let stats: StatsDto = serde_json::from_value(
            call(
                "get_stats",
                serde_json::json!({ "deckId": deck.deck.id, "range": "1m" }),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(stats.reviews_by_day.len(), 30);
        assert_eq!(stats.card_states.new, 2);
        assert_eq!(stats.true_retention.young, None);
        let missing = call(
            "get_stats",
            serde_json::json!({ "deckId": "999", "range": "all" }),
        )
        .unwrap_err();
        assert_eq!(error_code(missing), ErrorCode::NotFound);

        let job: JobDto = serde_json::from_value(
            call("create_backup", serde_json::json!({ "operationId": "b1" })).unwrap(),
        )
        .unwrap();
        let done = wait_for_job(&window, &job);
        let Some(JobResultDto::Backup { backup_id }) = done.result else {
            panic!("{done:?}");
        };
        let list: Vec<BackupDto> =
            serde_json::from_value(invoke(&window, "list_backups", serde_json::json!({})).unwrap())
                .unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(
            (list[0].id.as_str(), list[0].card_count),
            (backup_id.as_str(), 2)
        );
        assert!(list[0].created_at.ends_with('Z'));

        // Delete the note after the backup; the restore brings it back.
        let page: langualinker_contracts::dto::CardPageDto = serde_json::from_value(
            call(
                "search_cards",
                serde_json::json!({ "query": "dog", "deckId": null,
                "tag": null, "states": [], "flags": [], "sort": "due", "direction": "asc",
                "cursor": null, "pageSize": 10 }),
            )
            .unwrap(),
        )
        .unwrap();
        let details: langualinker_contracts::dto::NoteDetailsDto = serde_json::from_value(
            invoke(
                &window,
                "get_note_details",
                serde_json::json!({ "input": page.items[0].card_id }),
            )
            .unwrap(),
        )
        .unwrap();
        call(
            "delete_note",
            serde_json::json!({ "operationId": "del", "noteId": details.note.id,
                "expectedVersion": details.note.version }),
        )
        .unwrap();
        let preview: RestorePreviewDto = serde_json::from_value(
            call(
                "validate_restore",
                serde_json::json!({ "source": { "kind": "backup", "backupId": backup_id } }),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!((preview.counts.cards, preview.current.cards), (2, 0));
        let restore: JobDto = serde_json::from_value(
            call(
                "restore_backup",
                serde_json::json!({ "operationId": "r1", "previewToken": preview.preview_token }),
            )
            .unwrap(),
        )
        .unwrap();
        let restored = wait_for_job(&window, &restore);
        assert_eq!(restored.status, JobStatus::Succeeded, "{restored:?}");
        assert!(matches!(
            restored.result,
            Some(JobResultDto::Restore { .. })
        ));
        let stats: StatsDto = serde_json::from_value(
            call(
                "get_stats",
                serde_json::json!({ "deckId": null, "range": "all" }),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(stats.card_states.new, 2, "the note is back");
        let corrupt = call(
            "validate_restore",
            serde_json::json!({ "source": { "kind": "file", "fileToken": "unknown" } }),
        )
        .unwrap_err();
        assert_eq!(error_code(corrupt), ErrorCode::NotFound);

        let reset: ResetPreviewDto = serde_json::from_value(
            call(
                "preview_reset",
                serde_json::json!({ "scope": "everything" }),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            reset.confirmation_phrase, "DELETE EVERYTHING",
            "the UI language is English"
        );
        assert!(reset.latest_backup_at.is_some());
        let wrong = call(
            "reset_collection",
            serde_json::json!({ "operationId": "x1", "previewToken": reset.preview_token,
                "safetyBackupId": null, "confirmationPhrase": "nope" }),
        )
        .unwrap_err();
        assert_eq!(error_code(wrong), ErrorCode::ValidationFailed);
        let job: JobDto = serde_json::from_value(
            call(
                "reset_collection",
                serde_json::json!({ "operationId": "x2", "previewToken": reset.preview_token,
                    "safetyBackupId": null, "confirmationPhrase": "DELETE EVERYTHING" }),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(wait_for_job(&window, &job).status, JobStatus::Succeeded);
        let after: SettingsDto =
            serde_json::from_value(invoke(&window, "get_settings", serde_json::json!({})).unwrap())
                .unwrap();
        assert_eq!(after.daily_goal, 20, "settings are back to their defaults");
        assert_eq!(
            after.ui_language,
            langualinker_contracts::dto::UiLanguage::En
        );
        let list: Vec<BackupDto> =
            serde_json::from_value(invoke(&window, "list_backups", serde_json::json!({})).unwrap())
                .unwrap();
        assert!(
            list.len() >= 2,
            "backups and the restore's safety copy stay"
        );
        drop(app);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn job_status_is_read_from_the_database_and_events_reach_listeners() {
        let app = app();
        let window = main_window(&app);
        let (sender, receiver) = mpsc::channel();
        app.listen_any(backend::JOB_PROGRESS_EVENT, move |event| {
            sender.send(event.payload().to_owned()).unwrap();
        });
        let jobs = app.state::<Backend>().collection().unwrap().jobs.clone();
        let job = jobs
            .start(
                NewJob {
                    kind: JobKind::Export,
                    operation_id: Some("op-ipc".into()),
                    total: Some(1),
                },
                Box::new(|ctx| {
                    ctx.progress(1, 1)?;
                    Ok(Some(
                        r#"{"type":"export","fileName":"x.csv","cardCount":1}"#.into(),
                    ))
                }),
            )
            .unwrap();
        let next = || -> JobEventDto {
            let payload = receiver.recv_timeout(Duration::from_secs(2)).unwrap();
            serde_json::from_str(&payload).unwrap()
        };
        let first = next();
        assert_eq!(
            (first.job_id.as_str(), first.sequence),
            (job.id.0.as_str(), 0)
        );
        let mut last = first;
        while last.status != JobStatus::Succeeded {
            last = next();
        }
        let status = invoke(
            &window,
            "get_job_status",
            serde_json::json!({ "input": job.id.0 }),
        );
        let status: JobDto = serde_json::from_value(status.unwrap()).unwrap();
        assert_eq!(
            status.sequence, last.sequence,
            "the stored state equals the last event"
        );
        assert!(matches!(
            status.result,
            Some(JobResultDto::Export { card_count: 1, .. })
        ));
    }

    #[test]
    fn malformed_and_unknown_job_ids_are_error_dtos() {
        let app = app();
        let window = main_window(&app);
        let code = |input: serde_json::Value| {
            let body = serde_json::json!({ "input": input });
            error_code(invoke(&window, "get_job_status", body).unwrap_err())
        };
        assert_eq!(code(serde_json::json!("123456")), ErrorCode::NotFound);
        assert_eq!(code(serde_json::json!(7)), ErrorCode::ValidationFailed);
        assert_eq!(code(serde_json::json!("")), ErrorCode::ValidationFailed);
        assert_eq!(
            code(serde_json::json!("x".repeat(65))),
            ErrorCode::ValidationFailed
        );
        let cancel = invoke(&window, "cancel_job", serde_json::json!({ "input": "99" }));
        assert_eq!(error_code(cancel.unwrap_err()), ErrorCode::NotFound);
    }

    #[test]
    fn diagnostics_capability_is_enabled_only_in_dev() {
        let enabled = |json: &str| config(json)["app"]["security"]["capabilities"].clone();
        let release = enabled(include_str!("../tauri.conf.json"));
        assert_eq!(
            release,
            serde_json::json!(["default", "platform", "metrics"])
        );
        // Beta inherits the release list; only the dev overlay adds diagnostics.
        assert!(enabled(include_str!("../tauri.beta.conf.json")).is_null());
        assert_eq!(
            enabled(include_str!("../tauri.dev.conf.json")),
            serde_json::json!(["default", "platform", "metrics", "diagnostics"])
        );
        let metrics = config(include_str!("../capabilities/metrics.json"));
        assert_eq!(
            metrics["permissions"],
            serde_json::json!([
                "allow-report-startup",
                "allow-report-client-error",
                "allow-get-usage-metrics"
            ])
        );
        let platform = config(include_str!("../capabilities/platform.json"));
        assert_eq!(
            platform["permissions"],
            serde_json::json!([
                "allow-speech-status",
                "allow-speak",
                "allow-stop-speech",
                "allow-take-launch-url"
            ])
        );
        let diagnostics = config(include_str!("../capabilities/diagnostics.json"));
        assert_eq!(
            diagnostics["permissions"],
            serde_json::json!([
                "allow-probe-secret-store",
                "allow-probe-file-open",
                "allow-probe-file-save",
                "notification:allow-is-permission-granted",
                "notification:allow-request-permission",
                "notification:allow-notify",
                "notification:allow-get-pending",
                "notification:allow-cancel",
                "notification:allow-register-listener",
                "notification:allow-remove-listener"
            ])
        );
    }

    /// Phase 16 step 18/21: the release WebView runs only bundled code, talks only to the IPC
    /// bridge, gets no plugin permissions beyond events, and ships without devtools.
    #[test]
    fn release_security_surface_is_minimal() {
        let release = config(include_str!("../tauri.conf.json"));
        let security = &release["app"]["security"];
        let csp = security["csp"].as_str().expect("a CSP is set");
        let directives: std::collections::HashMap<&str, Vec<&str>> = csp
            .split(';')
            .filter_map(|directive| {
                let mut parts = directive.split_whitespace();
                Some((parts.next()?, parts.collect()))
            })
            .collect();
        assert_eq!(directives["default-src"], ["'self'"]);
        // No script-src override: scripts fall back to 'self' (no inline, no eval, no CDN).
        assert!(!directives.contains_key("script-src"), "{csp}");
        assert!(!csp.contains("unsafe-eval") && !csp.contains('*'), "{csp}");
        // The WebView never reaches the network: AI calls go through Rust.
        assert_eq!(directives["connect-src"], ["ipc:", "http://ipc.localhost"]);
        for (directive, sources) in &directives {
            for source in sources {
                let remote = source.starts_with("https:") || source.starts_with("http://");
                assert!(
                    !remote || *source == "http://ipc.localhost",
                    "{directive} allows {source}"
                );
            }
        }
        for key in [
            "dangerousDisableAssetCspModification",
            "dangerousRemoteDomainIpcAccess",
            "assetProtocol",
        ] {
            assert!(security[key].is_null(), "{key} is set");
        }
        assert!(release["app"]["withGlobalTauri"].is_null());
        for window in release["app"]["windows"].as_array().unwrap() {
            assert!(window["devtools"].is_null(), "devtools in a release window");
        }
        // Release capabilities: own commands and core events only — no fs/shell/http/dialog.
        for capability in [
            include_str!("../capabilities/default.json"),
            include_str!("../capabilities/platform.json"),
            include_str!("../capabilities/metrics.json"),
        ] {
            for permission in config(capability)["permissions"].as_array().unwrap() {
                let permission = permission.as_str().unwrap();
                assert!(
                    permission.starts_with("allow-") || permission == "core:event:default",
                    "{permission}"
                );
            }
        }
        // The tauri crate is built without the devtools feature in every variant.
        let manifest = include_str!("../Cargo.toml");
        let dependencies = manifest
            .split("[dependencies]")
            .nth(1)
            .and_then(|rest| rest.split("\n[").next())
            .unwrap();
        let tauri = dependencies
            .lines()
            .find(|line| line.starts_with("tauri = "))
            .unwrap();
        assert!(!tauri.contains("devtools"), "{tauri}");
    }

    #[test]
    fn diagnostics_commands_are_denied_without_the_dev_capability() {
        // The test context is the release configuration, which enables `default` only.
        let app = app();
        let window = main_window(&app);
        for (command, body) in [
            ("probe_secret_store", serde_json::json!({})),
            ("probe_file_open", serde_json::json!({ "filtered": true })),
            ("probe_file_save", serde_json::json!({})),
            (
                "plugin:notification|notify",
                serde_json::json!({ "options": { "title": "x" } }),
            ),
        ] {
            let denied = invoke(&window, command, body);
            let message = denied.expect_err(command).to_string();
            assert!(message.contains("not allowed"), "{command}: {message}");
        }
    }

    #[test]
    fn platform_adapters_answer_without_a_native_engine_on_desktop() {
        let app = app();
        let window = main_window(&app);
        let status = invoke(
            &window,
            "speech_status",
            serde_json::json!({ "input": { "lang": "de-DE" } }),
        )
        .unwrap();
        assert_eq!(
            status,
            serde_json::json!({ "engine": false, "voice": false, "offline": false })
        );
        let bad = invoke(
            &window,
            "speech_status",
            serde_json::json!({ "input": { "lang": "de;x" } }),
        );
        assert_eq!(error_code(bad.unwrap_err()), ErrorCode::ValidationFailed);
        let rate = invoke(
            &window,
            "speak",
            serde_json::json!({ "input": { "text": "Hallo", "lang": "de-DE", "rate": 3.0 } }),
        );
        assert_eq!(error_code(rate.unwrap_err()), ErrorCode::ValidationFailed);
        assert!(invoke(&window, "stop_speech", serde_json::json!({})).is_ok());
        let url = invoke(&window, "take_launch_url", serde_json::json!({})).unwrap();
        assert!(url.is_null());
        // Desktop cannot schedule notifications: the permission stays `unsupported`.
        let settings = invoke(
            &window,
            "request_notification_permission",
            serde_json::json!({ "input": { "operationId": "op-permission-1" } }),
        )
        .unwrap();
        assert_eq!(settings["notifications"], "unsupported");
        let settings = invoke(&window, "get_settings", serde_json::json!({})).unwrap();
        assert_eq!(settings["notifications"], "unsupported");
    }

    /// Phase 16: metrics are empty without consent, follow the opt-in, accept only numbers and
    /// error kinds from the WebView, and are deleted on opt-out.
    #[test]
    fn usage_metrics_follow_the_consent_over_ipc() {
        let app = app();
        let window = main_window(&app);
        let metrics = || invoke(&window, "get_usage_metrics", serde_json::json!({})).unwrap();
        assert_eq!(
            metrics(),
            serde_json::json!({ "enabled": false, "installId": null, "summary": null })
        );
        let opt = |value: bool, op: &str| {
            let version =
                invoke(&window, "get_settings", serde_json::json!({})).unwrap()["version"].clone();
            invoke(
                &window,
                "update_settings",
                serde_json::json!({ "input": {
                    "operationId": op,
                    "expectedVersion": version,
                    "patch": { "telemetryOptIn": value },
                } }),
            )
            .unwrap()
        };
        assert_eq!(opt(true, "op-telemetry-on")["telemetryOptIn"], true);
        invoke(
            &window,
            "report_startup",
            serde_json::json!({ "input": { "coldStartMs": 1234 } }),
        )
        .unwrap();
        invoke(
            &window,
            "report_client_error",
            serde_json::json!({ "input": { "kind": "error" } }),
        )
        .unwrap();
        let rejected = invoke(
            &window,
            "report_client_error",
            serde_json::json!({ "input": { "kind": "error", "message": "der Hund" } }),
        );
        assert_eq!(
            error_code(rejected.unwrap_err()),
            ErrorCode::ValidationFailed
        );
        let too_long = invoke(
            &window,
            "report_startup",
            serde_json::json!({ "input": { "coldStartMs": 3_600_000 } }),
        );
        assert_eq!(
            error_code(too_long.unwrap_err()),
            ErrorCode::ValidationFailed
        );

        let on = metrics();
        assert_eq!(on["enabled"], true);
        assert_eq!(on["installId"].as_str().unwrap().len(), 32);
        assert_eq!(on["summary"]["appStarts"], 1);
        assert_eq!(on["summary"]["coldStartMedianMs"], 1234);
        assert_eq!(on["summary"]["clientErrors"], 1);
        assert!(!on.to_string().contains("Hund"));

        opt(false, "op-telemetry-off");
        assert_eq!(metrics()["enabled"], false);
        let backend = app.state::<Backend>();
        let store = backend.collection().unwrap().telemetry.clone();
        assert_eq!(store.event_count().unwrap(), 0);
    }

    /// Answers every call with a fixed association; a card containing "offline" never leaves
    /// the device.
    struct ScriptedLlm;

    impl langualinker_application::ports::LlmClient for ScriptedLlm {
        fn generate(
            &self,
            request: &langualinker_application::ports::LlmRequest,
            key: Option<&langualinker_application::ports::ApiKey>,
            _: &dyn Fn() -> bool,
        ) -> Result<
            langualinker_application::ports::LlmResponse,
            langualinker_application::ports::LlmFailure,
        > {
            assert_eq!(key.map(|key| key.0.as_str()), Some("sk-ipc-test-key"));
            if request.user.contains("offline") {
                return Err(langualinker_application::ports::LlmFailure::NotSent);
            }
            Ok(langualinker_application::ports::LlmResponse {
                text: r#"{"association":"„dog” jak „dok”: pies śpi w doku."}"#.into(),
                model: "claude-haiku-5-5".into(),
            })
        }
    }

    fn ai_backend(app: &tauri::App<MockRuntime>) -> Backend {
        let clock = Arc::new(SystemClock);
        let db = SqliteDatabase::open_in_memory(clock.as_ref())
            .expect("in-memory collection")
            .database;
        let events = Arc::new(backend::TauriEvents(app.handle().clone()));
        let secrets: Arc<dyn langualinker_application::ports::SecretStore> = Arc::new(
            langualinker_infrastructure::secrets::SecretStore::with_store(
                keyring_core::mock::Store::new().unwrap(),
                "ipc-test",
            ),
        );
        let dir = std::env::temp_dir().join(format!("ll-phase13-{}", std::process::id()));
        Backend {
            collection: backend::Collection::start_in(
                Arc::new(db),
                events,
                clock,
                langualinker_infrastructure::backup::BackupDirs::under(&dir),
                Some(secrets),
                Arc::new(ScriptedLlm),
                Arc::new(
                    langualinker_infrastructure::telemetry::LocalTelemetry::in_memory(
                        Arc::new(SystemClock),
                        Arc::new(langualinker_infrastructure::system::OsRng),
                    ),
                ),
                backend::LocalModels::none(&dir),
            ),
            log_dir: None,
        }
    }

    /// Phase 13 over IPC: consent and key gate generation, the key is stored but never returned,
    /// a generated association reaches the card, an offline request shows as a queued
    /// placeholder that can be dismissed, and the daily call count is reported.
    #[test]
    fn ai_associations_run_over_ipc() {
        use langualinker_contracts::dto::{AssociationStatus, NoteContentDto, SettingsDto};
        let app = configure(mock_builder(), false, ai_backend)
            .build(tauri::generate_context!(test = true))
            .expect("mock app builds");
        app.manage(ai_backend(&app));
        app.manage(files::PickedFiles::default());
        let window = main_window(&app);
        let call = |cmd: &str, input: serde_json::Value| {
            invoke(&window, cmd, serde_json::json!({ "input": input }))
        };
        let settings = || -> SettingsDto {
            serde_json::from_value(invoke(&window, "get_settings", serde_json::json!({})).unwrap())
                .unwrap()
        };

        let deck: langualinker_contracts::dto::DeckOverviewDto = serde_json::from_value(
            call(
                "create_deck",
                serde_json::json!({ "operationId": "d1", "name": "Angielski", "parentId": null,
                    "targetLanguage": "en", "deckType": "TextWithAssociations" }),
            )
            .unwrap(),
        )
        .unwrap();
        let save = |operation: &str, front: &str| -> String {
            let note = serde_json::json!({ "operationId": operation, "noteId": null,
                "expectedVersion": null, "deckId": deck.deck.id, "noteTypeKind": "BasicAndReversed",
                "front": front, "back": "pies", "tags": [], "manualAssociation": null,
                "grammarTips": [], "wordLinks": null });
            let saved = call("save_note", note).unwrap();
            saved["note"]["id"].as_str().unwrap().to_owned()
        };
        let note = save("n1", "the dog");
        let generate = |operation: &str, note: &str| {
            call(
                "generate_association",
                serde_json::json!({ "operationId": operation, "noteId": note, "variants": 1 }),
            )
        };

        // No consent yet: refused before anything is queued.
        let denied = generate("g0", &note).unwrap_err();
        assert_eq!(denied["details"]["reason"], "aiConsent");
        assert_eq!(error_code(denied), ErrorCode::PermissionDenied);
        let initial = settings();
        let quota = initial.ai.quota.clone().expect("local daily limit");
        assert_eq!((quota.used, quota.limit), (0, 100));
        call(
            "update_settings",
            serde_json::json!({ "operationId": "s1", "expectedVersion": initial.version,
                "patch": { "aiConsent": "granted", "aiProvider": "anthropic" } }),
        )
        .unwrap();
        let no_key = generate("g1", &note).unwrap_err();
        assert_eq!(no_key["details"]["reason"], "apiKey");

        // The key goes to the secret store; only its presence comes back.
        let invalid = call(
            "set_ai_api_key",
            serde_json::json!({ "operationId": "k0", "apiKey": "has space" }),
        )
        .unwrap_err();
        assert!(!invalid.to_string().contains("has space"));
        assert_eq!(error_code(invalid), ErrorCode::ValidationFailed);
        let before = settings().version;
        let stored = call(
            "set_ai_api_key",
            serde_json::json!({ "operationId": "k1", "apiKey": "sk-ipc-test-key" }),
        )
        .unwrap();
        assert!(
            !stored.to_string().contains("sk-ipc-test-key"),
            "never returned"
        );
        let stored: langualinker_contracts::dto::AiSettingsDto =
            serde_json::from_value(stored).unwrap();
        assert!(stored.has_api_key);
        let after = settings().version;
        assert_eq!(
            after,
            before + 1,
            "an open form re-reads after a key change"
        );
        let _: langualinker_contracts::dto::AiSettingsDto = serde_json::from_value(
            call(
                "set_ai_api_key",
                serde_json::json!({ "operationId": "k1", "apiKey": "sk-ipc-test-key" }),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(settings().version, after, "a retry changes nothing");

        let job: JobDto = serde_json::from_value(generate("g2", &note).unwrap()).unwrap();
        assert_eq!(job.kind, langualinker_contracts::dto::JobKind::Llm);
        assert_eq!(wait_for_job(&window, &job).status, JobStatus::Succeeded);
        let content: NoteContentDto = serde_json::from_value(
            invoke(
                &window,
                "get_note_content",
                serde_json::json!({ "input": note }),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(content.associations.len(), 1);
        let generated = &content.associations[0];
        assert_eq!(generated.status, AssociationStatus::Ready);
        assert_eq!(generated.model.as_deref(), Some("claude-haiku-5-5"));
        assert!(generated.text.contains("dok"));

        // Offline: a queued placeholder that the card can remove.
        let offline = save("n2", "offline word");
        let job: JobDto = serde_json::from_value(generate("g3", &offline).unwrap()).unwrap();
        let finished = wait_for_job(&window, &job);
        assert_eq!(finished.status, JobStatus::Failed);
        assert_eq!(
            finished.error.map(|error| error.code),
            Some(ErrorCode::NetworkUnavailable)
        );
        let content: NoteContentDto = serde_json::from_value(
            invoke(
                &window,
                "get_note_content",
                serde_json::json!({ "input": offline }),
            )
            .unwrap(),
        )
        .unwrap();
        let placeholder = &content.associations[0];
        assert_eq!(placeholder.status, AssociationStatus::OfflineQueued);
        assert!(placeholder.id.starts_with("llm-"));
        call(
            "update_note_content",
            serde_json::json!({ "operationId": "c1", "noteId": offline,
                "change": { "type": "deleteAssociation", "associationId": placeholder.id } }),
        )
        .unwrap();
        let content: NoteContentDto = serde_json::from_value(
            invoke(
                &window,
                "get_note_content",
                serde_json::json!({ "input": offline }),
            )
            .unwrap(),
        )
        .unwrap();
        assert!(content.associations.is_empty());

        let quota = settings().ai.quota.expect("local daily limit");
        assert_eq!(quota.used, 1, "the offline try did not reach the provider");
    }
}
