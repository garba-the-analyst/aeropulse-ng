//! AeroPulse-NG tactical surveillance engine core.

pub mod defense;
pub mod engine;
pub mod hardware;
pub mod kinematics;
pub mod layers;
pub mod models;
pub mod positioning;
pub mod sidecar;
pub mod weather_fusion;

#[cfg(feature = "tauri-host")]
pub mod commands;
#[cfg(feature = "tauri-host")]
mod runtime;

#[cfg(feature = "tauri-host")]
use commands::AppShared;
#[cfg(feature = "tauri-host")]
use {
    engine::SurveillanceEngine,
    hardware::replay::{OsintConfig, SharedReplay},
    std::sync::{Arc, Mutex},
};
#[cfg(feature = "tauri-host")]
use hardware::feeds::{FeedStatus, SharedFeedStatus};
#[cfg(feature = "tauri-host")]
use hardware::source_manager::{self, SharedSourceManager};

/// Boots the desktop host: dual-window workspace, IPC handlers and the
/// 60 Hz surveillance runtime.
#[cfg(feature = "tauri-host")]
pub fn run() {
    let engine = Arc::new(std::sync::Mutex::new(SurveillanceEngine::new(
        Default::default(),
    )));
    let replay: SharedReplay = Arc::new(Mutex::new(None));
    let osint_cfg = Arc::new(Mutex::new(OsintConfig::default()));
    let osint_cache = Arc::new(Mutex::new(Vec::new()));
    let sources: SharedSourceManager = source_manager::new_shared();
    let feed_status: SharedFeedStatus = Arc::new(Mutex::new(FeedStatus::default()));
    let health = commands::health_cmd::new_shared();
    // Journal directory: AEROPULSE_JOURNAL_DIR, else ./aeropulse-journal. Set AEROPULSE_JOURNAL_DIR=off to disable.
    let recorder = layers::bridge::new_shared_recorder(match std::env::var("AEROPULSE_JOURNAL_DIR").as_deref() {
        Ok("off") => None,
        Ok(d) => Some(d.into()),
        Err(_) => Some("aeropulse-journal".into()),
    });
    let recorder_exit = recorder.clone();
    let ai_client = layers::ai_client::AiClientConfig::from_env().map(|cfg| layers::ai_client::AiClient::start(cfg, health.clone(), recorder.clone()));
    let ai_handle = commands::ai_cmd::AiHandle(ai_client.clone());
    if let Ok(mut r) = recorder.lock() {
        // A session_start with no matching session_stop in the usage log means the previous run ended uncleanly.
        r.record_system_event(now_ms_wall(), hardware::source_manager::FeedSource::Internal, "session_start", env!("CARGO_PKG_VERSION"));
    }
    let positioning = positioning::link::new_shared();
    if let Ok(path) = std::env::var("AEROPULSE_NODE_PORT") {
        let hub = positioning.clone();
        std::thread::spawn(move || positioning::link::run_reader(path, hub));
    }
    let devices: commands::device_cmd::SharedDevices = Arc::new(Mutex::new(hardware::devices::DeviceTracker::new()));

    // Spawn OSINT poller
    {
        let cfg = osint_cfg.clone();
        let cache = osint_cache.clone();
        tauri::async_runtime::spawn(crate::commands::osint_cmd::osint_poller(cfg, cache, sources.clone(), feed_status.clone()));
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppShared::new(engine.clone()))
        .manage(replay.clone())
        .manage(osint_cfg.clone())
        .manage(osint_cache.clone())
        .manage(sources.clone())
        .manage(feed_status.clone())
        .manage(devices.clone())
        .manage(positioning.clone())
        .manage(health.clone())
        .manage(recorder.clone())
        .manage(ai_handle)
        .setup({
            let engine = engine.clone();
            let replay = replay.clone();
            let osint_cache = osint_cache.clone();
            let sources = sources.clone();
            let devices = devices.clone();
            let health = health.clone();
            let recorder = recorder.clone();
            let ai_client = ai_client.clone();
            move |app| {
                tauri::async_runtime::spawn(commands::device_cmd::device_poller(app.handle().clone(), devices.clone()));
                runtime::start(app.handle().clone(), engine.clone(), replay.clone(), osint_cache.clone(), sources.clone(), health.clone(), recorder.clone(), ai_client.clone());
                Ok(())
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::telemetry_cmd::get_latest_snapshot,
            commands::telemetry_cmd::get_engine_status,
            commands::telemetry_cmd::get_hardware_status,
            commands::telemetry_cmd::trigger_emergency_override,
            commands::telemetry_cmd::cancel_emergency_override,
            commands::telemetry_cmd::tracks_by_alert,
            commands::weather_cmd::get_weather_matrix,
            commands::weather_cmd::sample_atmosphere,
            commands::defense_cmd::list_geofences,
            commands::defense_cmd::create_geofence,
            commands::defense_cmd::toggle_geofence,
            commands::defense_cmd::compute_intercept,
            commands::replay_cmd::replay_load,
            commands::replay_cmd::replay_control,
            commands::replay_cmd::replay_status,
            commands::sim_cmd::sim_set_enabled,
            commands::sim_cmd::sim_status,
            commands::osint_cmd::osint_set_config,
            commands::osint_cmd::osint_status,
            commands::osint_cmd::feed_status,
            commands::health_cmd::get_layer_health,
            commands::ai_cmd::get_ai_overview,
            commands::ai_cmd::ai_ask,
            commands::ai_cmd::ai_alerts,
            commands::ai_cmd::ai_acknowledge,
            commands::ai_cmd::log_operator_action,
            commands::positioning_cmd::station_state,
            commands::positioning_cmd::station_set_surveyed,
            commands::positioning_cmd::station_set_orientation,
            commands::positioning_cmd::aircraft_views,
            commands::device_cmd::devices_snapshot,
        ])
        .build(tauri::generate_context!())
        .expect("AeroPulse-NG failed to build")
        .run(move |_app, event| {
            if let tauri::RunEvent::Exit = event {
                if let Ok(mut r) = recorder_exit.lock() {
                    r.record_system_event(now_ms_wall(), hardware::source_manager::FeedSource::Internal, "session_stop", "clean exit");
                    r.flush();
                }
            }
        });
}

/// Engine-only builds (no webkit system libraries) still expose a runnable
/// binary for headless regression benches.
#[cfg(not(feature = "tauri-host"))]
pub fn run() {
    println!("AeroPulse-NG engine core built without the tauri-host feature.");
    println!("Run `cargo test --no-default-features` to execute the suite.");
}

#[cfg(feature = "tauri-host")]
fn now_ms_wall() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}
