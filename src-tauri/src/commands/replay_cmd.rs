//! Replay control — IPC shim; logic and tests live in `hardware::feeds`.

use std::path::PathBuf;

use tauri::State;

use crate::hardware::feeds;
use crate::hardware::replay::SharedReplay;

#[tauri::command]
pub async fn replay_load(
    path: String,
    speed: Option<f64>,
    replay: State<'_, SharedReplay>,
) -> Result<String, String> {
    feeds::load_replay(&replay, &PathBuf::from(path), speed)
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
