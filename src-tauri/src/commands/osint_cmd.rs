//! OSINT feed — IPC shim and poller (online, TEST USE ONLY, not air-gapped).
//!
//! Provider rules, parsers and rate budgeting live in `hardware::osint`;
//! source switching and gating in `hardware::source_manager` / `hardware::feeds`.

use std::time::Duration;

use tauri::State;

use crate::commands::AppShared;
use crate::hardware::feeds::{self, SharedFeedStatus};
use crate::hardware::osint::{self, Provider};
use crate::hardware::replay::{OsintConfig, ReplaySample};
use crate::hardware::source_manager::{self, FeedSource, SharedSourceManager};

pub use crate::hardware::feeds::{SharedOsint, SharedOsintCache};

/// Enables/disables the OSINT feed. Enabling switches the whole picture to the
/// OSINT source (flushing other sources' tracks) and requires `lab_ack` and an
/// online-capable build; disabling returns to the empty/real-receiver state.
#[tauri::command]
pub fn osint_set_config(
    cfg: OsintConfig,
    osint: State<'_, SharedOsint>,
    cache: State<'_, SharedOsintCache>,
    mgr: State<'_, SharedSourceManager>,
    app: State<'_, AppShared>,
) -> Result<String, String> {
    cfg.validate()?;
    let sw = if cfg.enabled {
        feeds::request_switch(&mgr, FeedSource::Osint, feeds::osint_switch_ctx(&cfg))?
    } else if source_manager::lock(&mgr).active() == FeedSource::Osint {
        feeds::request_switch(&mgr, FeedSource::Hardware, feeds::legacy_ctx(false))?
    } else {
        source_manager::Switched { from: FeedSource::Hardware, to: FeedSource::Hardware, epoch: 0, flush_engine: false }
    };
    let msg = feeds::apply_osint_config(&osint, cfg)?;
    if sw.flush_engine {
        let _ = feeds::drain_osint_cache(&cache);
        if let Ok(mut e) = app.engine.lock() {
            e.clear_tracks();
        }
    }
    Ok(msg)
}

#[tauri::command]
pub fn osint_status(osint: State<'_, SharedOsint>) -> Result<OsintConfig, String> {
    Ok(feeds::osint_config(&osint))
}

/// Active source, banner, epoch, admit/reject counters and the last OSINT poll outcome.
#[tauri::command]
pub fn feed_status(mgr: State<'_, SharedSourceManager>, st: State<'_, SharedFeedStatus>) -> Result<serde_json::Value, String> {
    Ok(feeds::feed_snapshot(&mgr, &st))
}

/// Background poller — spawn once at startup. Fetches only while OSINT is the
/// active source; every batch is gated by the source manager (provenance + epoch),
/// so a response that arrives after the operator switched away is dropped.
pub async fn osint_poller(osint: SharedOsint, cache: SharedOsintCache, mgr: SharedSourceManager, status: SharedFeedStatus) {
    let mut failures: u32 = 0;
    loop {
        let cfg = feeds::osint_config(&osint);
        let (active, epoch) = {
            let m = source_manager::lock(&mgr);
            (m.active() == FeedSource::Osint, m.epoch())
        };
        let mut wait = cfg.poll_interval_s.max(5);
        if cfg.enabled && active {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
            match osint::fetch(&cfg, now).await {
                Ok((samples, rep)) => {
                    failures = 0;
                    let n = samples.len();
                    let admitted = source_manager::lock(&mgr).admit(FeedSource::Osint, epoch, n);
                    if admitted {
                        feeds::store_osint_samples(&cache, samples);
                    }
                    if let Ok(mut s) = status.lock() {
                        s.osint_last = Some(format!("ok: {n} aircraft from {}", rep.provider));
                        s.osint_attribution = Provider::parse(&cfg.source).map(|p| p.attribution().to_string());
                        s.osint_consecutive_failures = 0;
                    }
                }
                Err(rep) => {
                    failures = failures.saturating_add(1);
                    wait = rep.retry_after_s.unwrap_or_else(|| osint::backoff_s(wait, failures));
                    eprintln!("[osint] {} (next try in {wait}s)", rep.message);
                    if let Ok(mut s) = status.lock() {
                        s.osint_last = Some(format!("error: {}", rep.message));
                        s.osint_consecutive_failures = failures;
                    }
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(wait)).await;
    }
}

pub fn drain_osint(cache: &SharedOsintCache) -> Vec<ReplaySample> {
    feeds::drain_osint_cache(cache)
}
