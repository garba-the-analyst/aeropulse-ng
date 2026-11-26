//! OSINT fetcher — online alternative to RTL-SDR hardware (not air-gapped).
//! Polls OpenSky for decoded state vectors and caches them for the engine tick.
//! Logic and tests live in `hardware::feeds`; this file is the IPC shim + poller.

use std::time::Duration;

use tauri::State;

use crate::hardware::feeds;
use crate::hardware::replay::{fetch_opensky, OsintConfig, ReplaySample};

pub use crate::hardware::feeds::{SharedOsint, SharedOsintCache};

#[tauri::command]
pub fn osint_set_config(cfg: OsintConfig, osint: State<'_, SharedOsint>) -> Result<String, String> {
    feeds::apply_osint_config(&osint, cfg)
}

#[tauri::command]
pub fn osint_status(osint: State<'_, SharedOsint>) -> Result<OsintConfig, String> {
    Ok(feeds::osint_config(&osint))
}

/// Background poller — spawn once at startup. When enabled, fetches every
/// `poll_interval_s` and replaces the shared cache. Without the `osint-live`
/// feature `fetch_opensky` returns Err, which is logged and the cache is untouched.
pub async fn osint_poller(osint: SharedOsint, cache: SharedOsintCache) {
    loop {
        let cfg = feeds::osint_config(&osint);
        if cfg.enabled {
            match fetch_opensky(cfg.bbox).await {
                Ok(samples) => feeds::store_osint_samples(&cache, samples),
                Err(e) => eprintln!("[osint] fetch failed: {}", e),
            }
        }
        tokio::time::sleep(Duration::from_secs(cfg.poll_interval_s.max(5))).await;
    }
}

pub fn drain_osint(cache: &SharedOsintCache) -> Vec<ReplaySample> {
    feeds::drain_osint_cache(cache)
}
