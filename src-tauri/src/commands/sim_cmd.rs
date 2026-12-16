//! Simulator switch — IPC shim over the feed source manager.
//!
//! Exactly one traffic source is active (hardware / simulated / OSINT / recorded);
//! see `hardware::source_manager`. These commands are kept for the existing UI:
//! `sim_set_enabled(true)` selects the labelled simulator; `false` leaves the
//! simulator (to the empty real-receiver state) if it is the active source.

use tauri::State;

use crate::commands::AppShared;
use crate::hardware::feeds::{self, SharedOsintCache};
use crate::hardware::source_manager::{self, FeedSource, SharedSourceManager};

/// True while the simulator is the active source.
#[tauri::command]
pub fn sim_status(mgr: State<'_, SharedSourceManager>) -> Result<bool, String> {
    Ok(source_manager::lock(&mgr).active() == FeedSource::Simulated)
}

#[tauri::command]
pub fn sim_set_enabled(
    enabled: bool,
    mgr: State<'_, SharedSourceManager>,
    cache: State<'_, SharedOsintCache>,
    app: State<'_, AppShared>,
) -> Result<String, String> {
    let active = source_manager::lock(&mgr).active();
    let sw = if enabled {
        feeds::request_switch(&mgr, FeedSource::Simulated, feeds::legacy_ctx(false))?
    } else if active == FeedSource::Simulated {
        feeds::request_switch(&mgr, FeedSource::Hardware, feeds::legacy_ctx(false))?
    } else {
        return Ok(format!("simulator already off (active source: {})", active.code()));
    };
    if sw.flush_engine {
        let _ = feeds::drain_osint_cache(&cache);
        if let Ok(mut e) = app.engine.lock() {
            e.clear_tracks();
        }
    }
    Ok(format!("source: {} -> {}", sw.from.code(), sw.to.code()))
}
