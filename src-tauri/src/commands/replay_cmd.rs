//! Replay control — IPC shim; logic and tests live in `hardware::feeds`.

use std::path::PathBuf;

use tauri::State;

use crate::commands::AppShared;
use crate::hardware::feeds::{self, SharedOsintCache};
use crate::hardware::replay::SharedReplay;
use crate::hardware::source_manager::{FeedSource, SharedSourceManager};

#[tauri::command]
pub async fn replay_load(
    path: String,
    speed: Option<f64>,
    replay: State<'_, SharedReplay>,
    mgr: State<'_, SharedSourceManager>,
    cache: State<'_, SharedOsintCache>,
    app: State<'_, AppShared>,
) -> Result<String, String> {
    let msg = feeds::load_replay(&replay, &PathBuf::from(path), speed)?;
    // A valid external recording becomes the one active source; other sources' tracks are flushed.
    let sw = feeds::request_switch(&mgr, FeedSource::Recorded, feeds::legacy_ctx(true))?;
    if sw.flush_engine {
        let _ = feeds::drain_osint_cache(&cache);
        if let Ok(mut e) = app.engine.lock() {
            e.clear_tracks();
        }
    }
    Ok(msg)
}

#[tauri::command]
pub fn replay_control(
    paused: Option<bool>,
    speed: Option<f64>,
    replay: State<'_, SharedReplay>,
) -> Result<String, String> {
    feeds::control_replay(&replay, paused, speed)
}

#[tauri::command]
pub fn replay_status(replay: State<'_, SharedReplay>) -> Result<String, String> {
    Ok(feeds::replay_status(&replay))
}

/// Tick helper — wired to engine `now_ms` (60 Hz `sim_ms`), not wall `Instant`.
pub fn drain_replay_at(replay: &SharedReplay, now_ms: u64) -> Vec<crate::hardware::replay::ReplaySample> {
    feeds::drain_replay_at(replay, now_ms)
}

/// Backward-compat wall-clock helper.
pub fn drain_replay(replay: &SharedReplay) -> Vec<crate::hardware::replay::ReplaySample> {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    drain_replay_at(replay, now_ms)
}
