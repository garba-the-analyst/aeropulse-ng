//! Feed plumbing shared by the Tauri commands and the runtime.
//!
//! The command files (`commands/*_cmd.rs`) only exist under the `tauri-host`
//! feature, which needs GTK/WebKit to compile — so logic living there could
//! never be unit-tested in CI or on a headless box. Everything with real
//! behaviour lives here instead, and the commands are thin wrappers.
//!
//! All lock helpers are poison-tolerant: a panic in one task must not turn
//! the replay/OSINT/sim switches into permanent errors.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::hardware::source_manager::{self, FeedSource, SharedSourceManager, SwitchContext, Switched};
use crate::hardware::replay::{
    read_any, OsintConfig, ReplayController, ReplaySample, SharedReplay,
};

/// Hard ceiling on samples accepted from a single replay file. A corrupt or
/// hostile archive must not be able to exhaust memory.
pub const MAX_REPLAY_SAMPLES: usize = 5_000_000;
/// Files larger than this are refused before parsing (decoded size can be far larger for gzip).
pub const MAX_REPLAY_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

// ---- simulator switch ---------------------------------------------------------

/// Shared on/off flag for the engine's internal traffic simulator.
pub type SharedSimEnabled = Arc<Mutex<bool>>;

pub fn default_sim_enabled() -> SharedSimEnabled {
    Arc::new(Mutex::new(true))
}

pub fn sim_enabled(flag: &SharedSimEnabled) -> bool {
    *lock(flag)
}

pub fn set_sim_enabled(flag: &SharedSimEnabled, enabled: bool) -> String {
    *lock(flag) = enabled;
    format!("simulator {}", if enabled { "enabled" } else { "disabled" })
}

// ---- OSINT --------------------------------------------------------------------

pub type SharedOsint = Arc<Mutex<OsintConfig>>;
pub type SharedOsintCache = Arc<Mutex<Vec<ReplaySample>>>;

/// Validates and stores a new OSINT config. Invalid configs are rejected and
/// leave the previous config untouched.
pub fn apply_osint_config(shared: &SharedOsint, cfg: OsintConfig) -> Result<String, String> {
    cfg.validate()?;
    let msg = format!(
        "OSINT {} source={} bbox={:?}",
        if cfg.enabled { "enabled" } else { "disabled" },
        cfg.source,
        cfg.bbox
    );
    *lock(shared) = cfg;
    Ok(msg)
}

pub fn osint_config(shared: &SharedOsint) -> OsintConfig {
    lock(shared).clone()
}

/// Takes everything the poller cached (poison-tolerant; empty cache → empty vec).
pub fn drain_osint_cache(cache: &SharedOsintCache) -> Vec<ReplaySample> {
    std::mem::take(&mut *lock(cache))
}

pub fn store_osint_samples(cache: &SharedOsintCache, samples: Vec<ReplaySample>) {
    *lock(cache) = samples;
}

// ---- source orchestration -----------------------------------------------------

/// Last OSINT poll outcome, for the status line and health registry.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct FeedStatus {
    pub osint_last: Option<String>,
    pub osint_attribution: Option<String>,
    pub osint_consecutive_failures: u32,
}
pub type SharedFeedStatus = Arc<Mutex<FeedStatus>>;

/// Switches the active traffic source. Caller must clear the engine and OSINT
/// cache when `flush_engine` is set (see `commands`).
pub fn request_switch(mgr: &SharedSourceManager, to: FeedSource, ctx: SwitchContext) -> Result<Switched, String> {
    source_manager::lock(mgr).switch(to, ctx).map_err(|e| e.to_string())
}

pub fn osint_switch_ctx(cfg: &OsintConfig) -> SwitchContext {
    SwitchContext {
        hardware_available: true,
        osint_compiled: cfg!(feature = "osint-live"),
        osint_lab_ack: cfg.lab_ack,
        recorded_loaded: true,
    }
}

/// Context for switches initiated by the legacy per-feed commands. "Hardware" here means
/// "no synthetic data": with no receiver attached the picture is simply empty, which is truthful.
pub fn legacy_ctx(recorded_loaded: bool) -> SwitchContext {
    SwitchContext { hardware_available: true, osint_compiled: cfg!(feature = "osint-live"), osint_lab_ack: false, recorded_loaded }
}

pub fn feed_snapshot(mgr: &SharedSourceManager, status: &SharedFeedStatus) -> serde_json::Value {
    let m = source_manager::lock(mgr);
    let st = lock(status).clone();
    serde_json::json!({
        "active": m.active().code(),
        "banner": m.banner(),
        "epoch": m.epoch(),
        "stats": m.stats(),
        "live_observation": m.active().is_live_observation(),
        "osint": st,
    })
}

// ---- replay -------------------------------------------------------------------

/// Reads and validates a replay archive and installs it as the active replay.
pub fn load_replay(shared: &SharedReplay, path: &Path, speed: Option<f64>) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|_| format!("file not found: {}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("not a file: {}", path.display()));
    }
    if meta.len() > MAX_REPLAY_FILE_BYTES {
        return Err(format!("file too large ({} bytes, limit {})", meta.len(), MAX_REPLAY_FILE_BYTES));
    }
    // The Recorded source is for EXTERNAL recordings only: refuse AeroPulse's own exports.
    {
        use std::io::Read;
        let mut head = vec![0u8; 4096];
        let n = crate::hardware::replay::open_maybe_gzip(path)
            .and_then(|mut r| r.read(&mut head))
            .unwrap_or(0);
        source_manager::refuse_own_export(&String::from_utf8_lossy(&head[..n]))?;
    }
    let samples = read_any(path).map_err(|e| e.to_string())?;
    if samples.is_empty() {
        return Err("no replay samples found (unsupported format, empty, or every row invalid)".to_string());
    }
    if samples.len() > MAX_REPLAY_SAMPLES {
        return Err(format!("too many samples ({}, limit {})", samples.len(), MAX_REPLAY_SAMPLES));
    }
    let count = samples.len();
    let ctrl = ReplayController::new(samples, speed.unwrap_or(1.0));
    *lock(shared) = Some(ctrl);
    Ok(format!("loaded {} samples from {}", count, path.display()))
}

/// Applies pause/speed changes and reports the *resulting* state (not the request).
pub fn control_replay(shared: &SharedReplay, paused: Option<bool>, speed: Option<f64>) -> Result<String, String> {
    let mut guard = lock(shared);
    let ctrl = guard.as_mut().ok_or_else(|| "no replay loaded".to_string())?;
    if let Some(p) = paused {
        ctrl.set_paused(p);
    }
    if let Some(s) = speed {
        ctrl.set_speed(s);
    }
    Ok(ctrl.status_line())
}

pub fn replay_status(shared: &SharedReplay) -> String {
    match lock(shared).as_ref() {
        Some(c) => format!("{:.0}% {}", c.progress() * 100.0, if c.is_finished() { "done" } else { "playing" }),
        None => "idle".to_string(),
    }
}

pub fn drain_replay_at(shared: &SharedReplay, now_ms: u64) -> Vec<ReplaySample> {
    match lock(shared).as_mut() {
        Some(c) => c.tick_at(now_ms),
        None => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tmp(name: &str, body: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("aeropulse-feeds-{}-{}", std::process::id(), name));
        std::fs::File::create(&p).unwrap().write_all(body.as_bytes()).unwrap();
        p
    }

    fn sample(icao: &str, ts: u64) -> ReplaySample {
        ReplaySample {
            icao24: icao.into(),
            callsign: String::new(),
            latitude: 9.0,
            longitude: 7.0,
            altitude_ft: 30_000.0,
            ground_speed_kt: 400.0,
            course_deg: 90.0,
            squawk: "1200".into(),
            timestamp_ms: ts,
        }
    }

    #[test]
    fn sim_flag_defaults_on_and_toggles() {
        let f = default_sim_enabled();
        assert!(sim_enabled(&f));
        assert_eq!(set_sim_enabled(&f, false), "simulator disabled");
        assert!(!sim_enabled(&f));
        assert_eq!(set_sim_enabled(&f, true), "simulator enabled");
        assert!(sim_enabled(&f));
    }

    #[test]
    fn sim_flag_survives_a_poisoned_lock() {
        let f = default_sim_enabled();
        let f2 = f.clone();
        let _ = std::thread::spawn(move || {
            let _g = f2.lock().unwrap();
            panic!("poison it");
        })
        .join();
        assert!(f.is_poisoned());
        assert!(sim_enabled(&f));
        set_sim_enabled(&f, false);
        assert!(!sim_enabled(&f));
    }

    #[test]
    fn osint_config_rejects_bad_input_and_keeps_old() {
        let shared: SharedOsint = Arc::new(Mutex::new(OsintConfig::default()));
        let mut bad = OsintConfig::default();
        bad.bbox = [14.0, 2.5, 4.0, 15.0]; // lamin > lamax
        assert!(apply_osint_config(&shared, bad).is_err());
        let mut other_src = OsintConfig::default();
        other_src.source = "adsbx".into();
        assert!(apply_osint_config(&shared, other_src).unwrap_err().contains("unsupported"));
        assert_eq!(osint_config(&shared).source, "adsbfi");
        let mut good = OsintConfig::default();
        good.enabled = true;
        assert!(apply_osint_config(&shared, good).unwrap().contains("enabled"));
        assert!(osint_config(&shared).enabled);
    }

    #[test]
    fn osint_cache_drains_once() {
        let cache: SharedOsintCache = Arc::new(Mutex::new(Vec::new()));
        assert!(drain_osint_cache(&cache).is_empty());
        store_osint_samples(&cache, vec![sample("abc123", 1)]);
        assert_eq!(drain_osint_cache(&cache).len(), 1);
        assert!(drain_osint_cache(&cache).is_empty());
    }

    #[test]
    fn replay_load_errors_are_specific() {
        let shared: SharedReplay = Arc::new(Mutex::new(None));
        assert!(load_replay(&shared, Path::new("/nonexistent/x.json"), None).unwrap_err().contains("not found"));
        let dir = std::env::temp_dir();
        assert!(load_replay(&shared, &dir, None).unwrap_err().contains("not a file"));
        let empty = tmp("empty.json", r#"{"now":1,"aircraft":[]}"#);
        assert!(load_replay(&shared, &empty, None).unwrap_err().contains("no replay samples"));
        assert_eq!(replay_status(&shared), "idle");
    }

    #[test]
    fn replay_loads_paces_and_reports_resulting_state() {
        let shared: SharedReplay = Arc::new(Mutex::new(None));
        let body = r#"{"now": 1000, "aircraft": [
            {"hex":"AAAAAA","lat":9.0,"lon":7.0,"alt_baro":30000,"gs":400,"track":90,"flight":"ABC1  "},
            {"hex":"BBBBBB","lat":999.0,"lon":7.0,"alt_baro":30000}]}"#;
        let p = tmp("snap.json", body);
        let msg = load_replay(&shared, &p, Some(2.0)).unwrap();
        assert!(msg.contains("loaded 1 samples"), "invalid-latitude row must be dropped: {msg}");

        // pause only → status must say paused and keep speed 2.0 (previously reported 1.0/"playing")
        let s = control_replay(&shared, Some(true), None).unwrap();
        assert!(s.contains("paused") && s.contains("speed 2.0"), "{s}");
        let s = control_replay(&shared, Some(false), Some(4.0)).unwrap();
        assert!(s.contains("playing") && s.contains("speed 4.0"), "{s}");

        assert_eq!(drain_replay_at(&shared, 10_000).len(), 1);
        assert!(drain_replay_at(&shared, 20_000).is_empty());
        assert_eq!(replay_status(&shared), "100% done");
    }

    #[test]
    fn control_without_replay_is_an_error() {
        let shared: SharedReplay = Arc::new(Mutex::new(None));
        assert_eq!(control_replay(&shared, Some(true), None).unwrap_err(), "no replay loaded");
    }

    #[test]
    fn recorded_source_refuses_aeropulse_exports_but_loads_external_files() {
        let own = tmp("own.json", r#"{"aeropulse_export":{"provenance":"hardware"},"now":1,"aircraft":[{"hex":"06a0b1","lat":9.0,"lon":7.0}]}"#);
        let shared: SharedReplay = Arc::new(Mutex::new(None));
        let e = load_replay(&shared, &own, None).unwrap_err();
        assert!(e.contains("produced by AeroPulse-NG itself"), "{e}");
        assert!(lock(&shared).is_none());
        let ext = tmp("ext.json", r#"{"now":1797206400,"ac":[{"hex":"06a0b1","lat":9.0,"lon":7.0,"alt_baro":3000}]}"#);
        assert!(load_replay(&shared, &ext, None).is_ok(), "ADSBx-v2 `ac` recordings must load");
    }

    #[test]
    fn switch_orchestration_obeys_preconditions_and_reports_status() {
        let mgr = source_manager::new_shared();
        let status: SharedFeedStatus = Arc::new(Mutex::new(FeedStatus::default()));
        let mut cfg = OsintConfig::default();
        let err = request_switch(&mgr, FeedSource::Osint, osint_switch_ctx(&cfg)).unwrap_err();
        assert!(err.contains("acknowledge") || err.contains("air-gapped"), "{err}");
        assert_eq!(source_manager::lock(&mgr).active(), FeedSource::Simulated);
        cfg.lab_ack = true;
        if cfg!(feature = "osint-live") {
            assert!(request_switch(&mgr, FeedSource::Osint, osint_switch_ctx(&cfg)).unwrap().flush_engine);
        }
        let snap = feed_snapshot(&mgr, &status);
        assert!(snap["banner"].is_string() && snap["live_observation"] == false);
    }
}
