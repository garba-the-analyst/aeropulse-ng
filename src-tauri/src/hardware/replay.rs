//! Replay ingest — reads real-data archives into the engine.
//!
//! Handles two decoded JSON trace formats (both *not* raw hex):
//! - `readsb-hist`: global snapshots every 5s → `{"now": 1788220800, "aircraft": [{"hex":"a42dfb","lat":..., "lon":..., "alt_baro":..., "gs":..., "track":..., "squawk":"1200", "flight":"CAP2164 "}] }`
//! - `traces`: per-aircraft per-day → `{"icao":"a42dfb","trace": [[ts, lat, lon, alt, ...], ...]}` or readsb `aircraft` array
//!
//! Also handles the CSVs you actually downloaded to `datasources/`:
//! - `ax_arrivals_*.csv` (AirLabs style): `hex, callsign, altitude, speed, ...`
//! - `operations.csv.gz` / `acas.csv.gz` (ADS-B Exchange ops/acas dumps)
//!
//! Decoded traces cannot go through `decode_frame_with_cache` (no raw bytes) —
//! they are injected as synthetic `AdsbPositionUpdate`/`AdsbVelocityUpdate` that
//! bypass the decoder and feed the EKF directly. Raw ACAS `acas.csv.gz` *does*
//! contain `bytes:E20EBA2AC13AD0` hex which *can* go through the production decoder
//! for a true `decode_frame` diff vs `pyModeS`.
//!
//! All paths keep the simulator parallel — this is an additional ingest source.

use std::collections::HashMap;
use std::path::Path;

use serde::Deserialize;

use crate::models::{Track, TrackClass, VerticalTrend};

/// Normalised replay sample — minimal fields the engine needs for a Track.
#[derive(Debug, Clone)]
pub struct ReplaySample {
    pub icao24: String,
    pub callsign: String,
    pub latitude: f64,
    pub longitude: f64,
    pub altitude_ft: f64,
    pub ground_speed_kt: f64,
    pub course_deg: f64,
    pub squawk: String,
    pub timestamp_ms: u64,
}

/// Reads a file that may be plain or gzip-compressed *without* a `.gz` extension
/// (samples.adsbexchange.com convention). Caller must handle the `Result`.
pub fn open_maybe_gzip(path: &Path) -> std::io::Result<Box<dyn std::io::Read>> {
    let f = std::fs::File::open(path)?;
    // Try to read gzip header
    let mut buf = [0u8; 3];
    use std::io::Read;
    let mut reader = std::io::BufReader::new(f);
    let n = reader.read(&mut buf)?;
    if n >= 2 && buf[0] == 0x1f && buf[1] == 0x8b {
        // Gzip
        let f2 = std::fs::File::open(path)?;
        let gz = flate2::read::GzDecoder::new(f2);
        Ok(Box::new(gz))
    } else {
        let f2 = std::fs::File::open(path)?;
        Ok(Box::new(f2))
    }
}

// ---- readsb-hist ------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct ReadsbHistSnapshot {
    now: Option<f64>,
    aircraft: Option<Vec<ReadsbAircraft>>,
}

#[derive(Debug, Deserialize)]
struct ReadsbAircraft {
    hex: Option<String>,
    lat: Option<f64>,
    lon: Option<f64>,
    alt_baro: Option<serde_json::Value>, // can be "ground" or number
    gs: Option<f64>,
    track: Option<f64>,
    squawk: Option<String>,
    flight: Option<String>,
}

/// Parse a single `readsb-hist` file (maybe gzip without extension) into `ReplaySample`s.
pub fn read_readsb_hist(path: &Path) -> std::io::Result<Vec<ReplaySample>> {
    let reader = open_maybe_gzip(path)?;
    let snapshot: ReadsbHistSnapshot = serde_json::from_reader(reader)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let now_ms = snapshot.now.unwrap_or(0.0) as u64 * 1000;
    let mut out = Vec::new();
    if let Some(aircraft) = snapshot.aircraft {
        for ac in aircraft {
            if let (Some(hex), Some(lat), Some(lon)) = (ac.hex, ac.lat, ac.lon) {
                let alt_val = ac.alt_baro.and_then(|v| match v {
                    serde_json::Value::Number(n) => n.as_f64(),
                    serde_json::Value::String(s) if s == "ground" => Some(0.0),
                    _ => None,
                });
                out.push(ReplaySample {
                    icao24: hex.to_lowercase(),
                    callsign: ac.flight.unwrap_or_default().trim().to_string(),
                    latitude: lat,
                    longitude: lon,
                    altitude_ft: alt_val.unwrap_or(0.0),
                    ground_speed_kt: ac.gs.unwrap_or(0.0),
                    course_deg: ac.track.unwrap_or(0.0),
                    squawk: ac.squawk.unwrap_or_else(|| "----".to_string()),
                    timestamp_ms: now_ms,
                });
            }
        }
    }
    Ok(out)
}

// ---- traces (per-aircraft) --------------------------------------------------

/// Parse a `traces` file (per-aircraft, per-day). Handles both
/// `{"icao":"a42dfb","trace":[[ts,lat,lon,alt,...]]}` and `{"aircraft":[...]}` forms.
pub fn read_traces(path: &Path) -> std::io::Result<Vec<ReplaySample>> {
    let reader = open_maybe_gzip(path)?;
    let value: serde_json::Value = serde_json::from_reader(reader)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

    // Form 1: {"icao":"...","trace":[[ts,lat,lon,alt,gs,track,squawk,flight],...]}
    if let Some(trace) = value.get("trace").and_then(|v| v.as_array()) {
        let icao = value.get("icao").and_then(|v| v.as_str()).unwrap_or("unknown").to_lowercase();
        // readsb/globe_history traces store each entry's time as *seconds after*
        // the file-level `timestamp` (epoch seconds). Without the base every
        // sample lands in 1970 and cross-file ordering is lost.
        let base_ms = (value.get("timestamp").and_then(|v| v.as_f64()).unwrap_or(0.0).max(0.0) * 1000.0) as u64;
        let mut out = Vec::new();
        for entry in trace {
            if let Some(arr) = entry.as_array() {
                if arr.len() >= 4 {
                    let off_ms = (arr[0].as_f64().unwrap_or(0.0).max(0.0) * 1000.0) as u64;
                    let ts = base_ms.saturating_add(off_ms);
                    let lat = arr[1].as_f64();
                    let lon = arr[2].as_f64();
                    // altitude is a number, or the string "ground"
                    let alt = match &arr[3] {
                        serde_json::Value::Number(n) => n.as_f64(),
                        serde_json::Value::String(t) if t == "ground" => Some(0.0),
                        _ => None,
                    };
                    if let (Some(lat), Some(lon)) = (lat, lon) {
                        out.push(ReplaySample {
                            icao24: icao.clone(),
                            callsign: String::new(),
                            latitude: lat,
                            longitude: lon,
                            altitude_ft: alt.unwrap_or(0.0),
                            ground_speed_kt: arr.get(4).and_then(|v| v.as_f64()).unwrap_or(0.0),
                            course_deg: arr.get(5).and_then(|v| v.as_f64()).unwrap_or(0.0),
                            squawk: arr.get(6).and_then(|v| v.as_str()).unwrap_or("----").to_string(),
                            timestamp_ms: ts,
                        });
                    }
                }
            }
        }
        return Ok(out);
    }

    // Form 2: {"aircraft":[...]} — same as readsb-hist
    if let Ok(snapshot) = serde_json::from_value::<ReadsbHistSnapshot>(value.clone()) {
        if let Some(aircraft) = snapshot.aircraft {
            let now_ms = snapshot.now.unwrap_or(0.0) as u64 * 1000;
            let mut out = Vec::new();
            for ac in aircraft {
                if let (Some(hex), Some(lat), Some(lon)) = (ac.hex, ac.lat, ac.lon) {
                    out.push(ReplaySample {
                        icao24: hex.to_lowercase(),
                        callsign: ac.flight.unwrap_or_default().trim().to_string(),
                        latitude: lat,
                        longitude: lon,
                        altitude_ft: ac.alt_baro.and_then(|v| match v {
                            serde_json::Value::Number(n) => n.as_f64(),
                            _ => None,
                        }).unwrap_or(0.0),
                        ground_speed_kt: ac.gs.unwrap_or(0.0),
                        course_deg: ac.track.unwrap_or(0.0),
                        squawk: ac.squawk.unwrap_or_else(|| "----".to_string()),
                        timestamp_ms: now_ms,
                    });
                }
            }
            return Ok(out);
        }
    }

    Ok(vec![])
}

// ---- CSV loaders for your actual datasources/ --------------------------------

/// `ax_arrivals_*.csv` — AirLabs-style arrivals: hex, callsign, altitude, speed.
/// The file carries no latitude/longitude, so it is an inventory only and
/// yields no replayable samples. It is still parsed so a corrupt file is
/// reported as an error instead of silently "loading" nothing.
pub fn read_ax_arrivals_csv(path: &Path) -> std::io::Result<Vec<ReplaySample>> {
    let reader = open_maybe_gzip(path)?;
    let mut rdr = csv::Reader::from_reader(reader);
    for result in rdr.deserialize::<HashMap<String, String>>() {
        result.map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    }
    Ok(Vec::new())
}

/// `operations.csv.gz` — header: time,icao,operation,airport,registration,flight,ac_type,runway,flight_link,squawk,...
/// No lat/lon — inventory only, not directly replayable as Track.
pub fn read_operations_csv(path: &Path) -> std::io::Result<Vec<ReplaySample>> {
    // Operations is event-based (landing/takeoff at airport), not position traces.
    // Return empty but allow caller to see file was handled.
    let _ = open_maybe_gzip(path)?;
    Ok(vec![])
}

/// `acas.csv.gz` — header: time,icao,DF:,bytes:,lat,lon,alt, ... — this *is* replayable
/// Example: 2026-01-01,00:07:53.8, ab9345,DF:,17,bytes:,E2E000069F380C,  32.948364, -96.788947, 1775,ft, ...
pub fn read_acas_csv(path: &Path) -> std::io::Result<Vec<ReplaySample>> {
    let reader = open_maybe_gzip(path)?;
    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(true)
        .flexible(true)
        .from_reader(reader);
    let mut out = Vec::new();
    for result in rdr.records() {
        let record = result.map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        // acas.csv.gz has no header row in some files — handle flexibly
        // For files with header, csv crate will map; for those without, we parse by index
        // Simplified: look for lat/lon/alt in cols 6,7,8 if DF:17
        if record.len() < 10 {
            continue;
        }
        // Try to find icao (col 2), DF (col 4), bytes (col 6), lat (col 7), lon (col 8), alt (col 9)
        let icao = record.get(2).unwrap_or("").trim();
        let df = record.get(4).unwrap_or("").trim();
        let bytes = record.get(6).unwrap_or("").trim();
        let lat_str = record.get(7).unwrap_or("").trim();
        let lon_str = record.get(8).unwrap_or("").trim();
        let alt_str = record.get(9).unwrap_or("").trim();
        if icao.is_empty() || bytes.is_empty() || lat_str.is_empty() {
            continue;
        }
        // Only replay DF17 ACAS that already has decoded lat/lon (for engine Track)
        if df != "17" {
            continue;
        }
        if let (Ok(lat), Ok(lon), Ok(alt)) = (
            lat_str.parse::<f64>(),
            lon_str.parse::<f64>(),
            alt_str.parse::<f64>(),
        ) {
            out.push(ReplaySample {
                icao24: icao.to_lowercase(),
                callsign: String::new(),
                latitude: lat,
                longitude: lon,
                altitude_ft: alt,
                ground_speed_kt: 0.0,
                course_deg: 0.0,
                squawk: String::new(),
                // Without a real time every sample is "due" at t=0 and the whole
                // file is dumped in one tick instead of being paced.
                timestamp_ms: parse_acas_time(record.get(0).unwrap_or(""), record.get(1).unwrap_or("")).unwrap_or(0),
            });
        }
    }
    Ok(out)
}

/// Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Parses ADS-B Exchange ACAS columns `2026-01-01` + `00:07:53.8` (UTC) to epoch ms.
pub fn parse_acas_time(date: &str, time: &str) -> Option<u64> {
    let mut d = date.trim().split('-');
    let (y, m, day) = (
        d.next()?.parse::<i64>().ok()?,
        d.next()?.parse::<i64>().ok()?,
        d.next()?.parse::<i64>().ok()?,
    );
    if d.next().is_some() || !(1970..=2200).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&day) {
        return None;
    }
    let mut t = time.trim().split(':');
    let h = t.next()?.parse::<u64>().ok()?;
    let mi = t.next()?.parse::<u64>().ok()?;
    let sec = t.next()?.parse::<f64>().ok()?;
    if t.next().is_some() || h > 23 || mi > 59 || !(0.0..61.0).contains(&sec) {
        return None;
    }
    let days = days_from_civil(y, m, day);
    if days < 0 {
        return None;
    }
    Some(days as u64 * 86_400_000 + h * 3_600_000 + mi * 60_000 + (sec * 1000.0).round() as u64)
}

/// Drops samples with impossible geometry and clamps the rest into sane
/// physical ranges, so a corrupt row can never place a track at lat 999 or
/// feed the filter NaN. Returns `(clean, dropped)`.
pub fn sanitize_samples(samples: Vec<ReplaySample>) -> (Vec<ReplaySample>, usize) {
    let total = samples.len();
    let clean: Vec<ReplaySample> = samples
        .into_iter()
        .filter_map(|mut s| {
            if !s.latitude.is_finite()
                || !s.longitude.is_finite()
                || !(-90.0..=90.0).contains(&s.latitude)
                || !(-180.0..=180.0).contains(&s.longitude)
                || s.icao24.is_empty()
            {
                return None;
            }
            s.altitude_ft = if s.altitude_ft.is_finite() { s.altitude_ft.clamp(-2_000.0, 100_000.0) } else { 0.0 };
            s.ground_speed_kt = if s.ground_speed_kt.is_finite() { s.ground_speed_kt.clamp(0.0, 2_000.0) } else { 0.0 };
            s.course_deg = if s.course_deg.is_finite() { s.course_deg.rem_euclid(360.0) } else { 0.0 };
            Some(s)
        })
        .collect();
    let dropped = total - clean.len();
    (clean, dropped)
}

/// Unified dispatcher — tries each format in order.
pub fn read_any(path: &Path) -> std::io::Result<Vec<ReplaySample>> {
    read_any_raw(path).map(|v| sanitize_samples(v).0)
}

fn read_any_raw(path: &Path) -> std::io::Result<Vec<ReplaySample>> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    // Try JSON first
    if name.ends_with(".json") || name.contains("readsb") || name.contains("trace") {
        if let Ok(samples) = read_readsb_hist(path) {
            if !samples.is_empty() {
                return Ok(samples);
            }
        }
        if let Ok(samples) = read_traces(path) {
            if !samples.is_empty() {
                return Ok(samples);
            }
        }
    }
    // Try CSV
    if name.contains("ax_arrivals") {
        return read_ax_arrivals_csv(path);
    }
    if name.contains("operations") {
        return read_operations_csv(path);
    }
    if name.contains("acas") {
        return read_acas_csv(path);
    }
    // Fallback: try JSON then CSV
    if let Ok(samples) = read_readsb_hist(path) {
        if !samples.is_empty() {
            return Ok(samples);
        }
    }
    read_acas_csv(path)
}

/// Convert `ReplaySample` to `Track` for direct engine injection (bypasses decoder).
pub fn sample_to_track(s: &ReplaySample) -> Track {
    Track {
        icao24: s.icao24.clone(),
        callsign: if s.callsign.is_empty() {
            format!("UNK-{}", s.icao24)
        } else {
            s.callsign.clone()
        },
        class: if s.callsign.starts_with("NAF") || s.callsign.starts_with("NGA") {
            TrackClass::Military
        } else {
            TrackClass::Civil
        },
        alert: crate::models::AlertState::None,
        latitude: s.latitude,
        longitude: s.longitude,
        altitude_ft: s.altitude_ft,
        ground_speed_kt: s.ground_speed_kt,
        course_deg: s.course_deg,
        vertical_rate_fpm: 0.0,
        vertical_trend: VerticalTrend::Level,
        squawk: s.squawk.clone(),
        on_ground: s.altitude_ft == 0.0,
        last_update_ms: s.timestamp_ms,
        age_s: 0.0,
        coasting: false,
        position_sigma_m: 41.0,
        leader_line: vec![],
        mode_s_capable: true,
        last_baro_altitude_ft: Some(s.altitude_ft),
    }
}

// ---- Real-time playback controller ------------------------------------------

use std::sync::{Arc, Mutex};

pub const MIN_REPLAY_SPEED: f64 = 0.1;
pub const MAX_REPLAY_SPEED: f64 = 64.0;

/// NaN/inf/out-of-range speeds fall back into [0.1, 64]; NaN → 1.0.
pub fn clamp_speed(speed: f64) -> f64 {
    if speed.is_nan() {
        1.0
    } else {
        speed.clamp(MIN_REPLAY_SPEED, MAX_REPLAY_SPEED)
    }
}

/// Controls real-time replay of a pre-recorded file. Sorts by timestamp and
/// emits at engine wall-clock `now_ms` speed (1.0 = real-time, 2.0 = 2×, 0.5 = half).
/// This keeps STCA 120s lookahead and EKF `now_ms` deterministic.
pub struct ReplayController {
    samples: Vec<ReplaySample>,
    index: usize,
    start_engine_ms: Option<u64>,
    start_timestamp_ms: u64,
    speed: f64,
    paused: bool,
}

impl ReplayController {
    pub fn new(samples: Vec<ReplaySample>, speed: f64) -> Self {
        let mut sorted = samples;
        sorted.sort_by_key(|s| s.timestamp_ms);
        let start_ts = sorted.first().map(|s| s.timestamp_ms).unwrap_or(0);
        Self {
            samples: sorted,
            index: 0,
            start_engine_ms: None,
            start_timestamp_ms: start_ts,
            speed: clamp_speed(speed),
            paused: false,
        }
    }

    pub fn speed(&self) -> f64 {
        self.speed
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Human-readable *resulting* state (what the controller is doing now).
    pub fn status_line(&self) -> String {
        format!(
            "replay {} speed {:.1} progress {:.0}%",
            if self.is_finished() {
                "finished"
            } else if self.paused {
                "paused"
            } else {
                "playing"
            },
            self.speed,
            self.progress() * 100.0
        )
    }

    pub fn sample_count(&self) -> usize {
        self.samples.len()
    }

    pub fn set_speed(&mut self, speed: f64) {
        self.speed = clamp_speed(speed);
        self.start_engine_ms = None; // resync on next tick
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if !paused {
            self.start_engine_ms = None;
        }
    }

    /// Tick wired to engine `now_ms` (60 Hz `sim_ms`), not `Instant::now()`.
    pub fn tick_at(&mut self, now_ms: u64) -> Vec<ReplaySample> {
        if self.paused || self.samples.is_empty() {
            return vec![];
        }
        if self.start_engine_ms.is_none() {
            self.start_engine_ms = Some(now_ms);
            if let Some(first) = self.samples.get(self.index) {
                self.start_timestamp_ms = first.timestamp_ms;
            }
        }
        let start_ms = match self.start_engine_ms {
            Some(v) => v,
            None => return vec![],
        };
        let elapsed = now_ms.saturating_sub(start_ms);
        let scaled_elapsed = (elapsed as f64 * self.speed) as u64;
        let target_ts = self.start_timestamp_ms + scaled_elapsed;

        let mut out = Vec::new();
        while self.index < self.samples.len() && self.samples[self.index].timestamp_ms <= target_ts {
            out.push(self.samples[self.index].clone());
            self.index += 1;
        }
        out
    }

    /// Backward-compat wall-clock tick (uses `Instant::now()` → `now_ms`).
    pub fn tick(&mut self, now: std::time::Instant) -> Vec<ReplaySample> {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let _ = now;
        self.tick_at(now_ms)
    }

    pub fn is_finished(&self) -> bool {
        self.index >= self.samples.len()
    }

    pub fn progress(&self) -> f64 {
        if self.samples.is_empty() {
            1.0
        } else {
            self.index as f64 / self.samples.len() as f64
        }
    }
}

/// Global replay controller (Tauri state).
pub type SharedReplay = Arc<Mutex<Option<ReplayController>>>;

// ---- OSINT (online, no hardware) --------------------------------------------

/// OSINT source — fetches decoded state vectors from open APIs when online.
/// This is *online* and *not* air-gapped; it is an alternative to RTL-SDR hardware.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct OsintConfig {
    pub enabled: bool,
    pub source: String, // "opensky" | "adsblol" | "adsbx"
    pub bbox: [f64; 4], // [lamin, lomin, lamax, lomax] — e.g. Nigeria FIR
    pub poll_interval_s: u64,
}

impl OsintConfig {
    /// Rejects configs the poller cannot honour. Only `opensky` is implemented;
    /// accepting "adsblol"/"adsbx" would silently query OpenSky instead.
    pub fn validate(&self) -> Result<(), String> {
        if self.source != "opensky" {
            return Err(format!("unsupported OSINT source '{}' (supported: opensky)", self.source));
        }
        let [lamin, lomin, lamax, lomax] = self.bbox;
        if self.bbox.iter().any(|v| !v.is_finite()) {
            return Err("bbox contains a non-finite value".into());
        }
        if !(-90.0..=90.0).contains(&lamin) || !(-90.0..=90.0).contains(&lamax) {
            return Err("bbox latitude must be within [-90, 90]".into());
        }
        if !(-180.0..=180.0).contains(&lomin) || !(-180.0..=180.0).contains(&lomax) {
            return Err("bbox longitude must be within [-180, 180]".into());
        }
        if lamin >= lamax || lomin >= lomax {
            return Err("bbox must satisfy lamin < lamax and lomin < lomax".into());
        }
        if !(5..=3600).contains(&self.poll_interval_s) {
            return Err("poll_interval_s must be within 5..=3600 (OpenSky rate limit)".into());
        }
        Ok(())
    }
}

impl Default for OsintConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            source: "opensky".to_string(),
            bbox: [4.0, 2.5, 14.0, 15.0], // Nigeria approx
            poll_interval_s: 10,
        }
    }
}

/// Fetch from OpenSky Network REST API (no key, anonymous, rate-limited).
/// Returns `ReplaySample`s for direct Track injection. Call from a `tokio::spawn` loop.
///
/// ONLINE-ONLY: compiled only with `osint-live` feature. Default air-gap
/// builds return an explanatory error instead of touching the network.
#[cfg(feature = "osint-live")]
pub async fn fetch_opensky(bbox: [f64; 4]) -> Result<Vec<ReplaySample>, String> {
    let url = format!(
        "https://opensky-network.org/api/states/all?lamin={}&lomin={}&lamax={}&lomax={}",
        bbox[0], bbox[1], bbox[2], bbox[3]
    );
    let client = reqwest::Client::new();
    let resp = client
        .get(&url)
        .header("User-Agent", "AeroPulse-NG/2.4")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("OpenSky HTTP {}", resp.status()));
    }
    let v: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    let states = v.get("states").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let mut out = Vec::new();
    for s in states {
        if let Some(arr) = s.as_array() {
            // OpenSky state vector: [icao24, callsign, origin_country, time_pos, last_contact, lon, lat, baro_alt, on_ground, velocity, true_track, vertical_rate, sensors, geo_alt, squawk, spi, pos_src]
            let icao = arr.get(0).and_then(|v| v.as_str()).unwrap_or("").trim().to_lowercase();
            let callsign = arr.get(1).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            let lon = arr.get(5).and_then(|v| v.as_f64());
            let lat = arr.get(6).and_then(|v| v.as_f64());
            let alt = arr.get(7).and_then(|v| v.as_f64());
            let (lat, lon) = match (lat, lon) {
                (Some(la), Some(lo)) => (la, lo),
                _ => continue,
            };
            if icao.is_empty() {
                continue;
            }
            out.push(ReplaySample {
                icao24: icao,
                callsign,
                latitude: lat,
                longitude: lon,
                altitude_ft: alt.unwrap_or(0.0) * 3.28084,
                ground_speed_kt: arr.get(9).and_then(|v| v.as_f64()).unwrap_or(0.0) * 1.94384,
                course_deg: arr.get(10).and_then(|v| v.as_f64()).unwrap_or(0.0),
                squawk: arr.get(14).and_then(|v| v.as_str()).unwrap_or("----").to_string(),
                timestamp_ms: now,
            });
        }
    }
    Ok(out)
}

/// Offline stub when `osint-live` is disabled (default air-gap build).
/// Preserves the type signature so `osint_cmd` compiles without network deps.
#[cfg(not(feature = "osint-live"))]
pub async fn fetch_opensky(_bbox: [f64; 4]) -> Result<Vec<ReplaySample>, String> {
    Err("OSINT live fetch disabled in air-gap build (enable feature `osint-live`)".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tmp(name: &str, body: &[u8]) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("aeropulse-replay-{}-{}", std::process::id(), name));
        std::fs::File::create(&p).unwrap().write_all(body).unwrap();
        p
    }

    fn gz(data: &str) -> Vec<u8> {
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(data.as_bytes()).unwrap();
        e.finish().unwrap()
    }

    fn s(icao: &str, ts: u64) -> ReplaySample {
        ReplaySample {
            icao24: icao.into(),
            callsign: String::new(),
            latitude: 9.0,
            longitude: 7.0,
            altitude_ft: 1000.0,
            ground_speed_kt: 100.0,
            course_deg: 0.0,
            squawk: String::new(),
            timestamp_ms: ts,
        }
    }

    // ---- time parsing ----
    #[test]
    fn acas_time_matches_known_epoch() {
        // 2026-01-01T00:00:00Z = 1767225600
        assert_eq!(parse_acas_time("2026-01-01", "00:00:00.0"), Some(1_767_225_600_000));
        assert_eq!(parse_acas_time("2026-01-01", "00:07:53.8"), Some(1_767_225_600_000 + 473_800));
        // leap day and a later month
        assert_eq!(parse_acas_time("2024-02-29", "12:00:00"), Some(1_709_208_000_000));
    }

    #[test]
    fn acas_time_rejects_garbage() {
        for (d, t) in [("", ""), ("2026-13-01", "00:00:00"), ("2026-01-01", "25:00:00"), ("2026-01-01", "00:61:00"), ("1969-12-31", "00:00:00"), ("2026-01", "00:00:00"), ("x-y-z", "a:b:c")] {
            assert_eq!(parse_acas_time(d, t), None, "{d} {t}");
        }
    }

    // ---- sanitising ----
    #[test]
    fn sanitize_drops_impossible_positions_and_clamps_the_rest() {
        let mut bad_lat = s("a", 1);
        bad_lat.latitude = 91.0;
        let mut bad_lon = s("b", 1);
        bad_lon.longitude = -181.0;
        let mut nan = s("c", 1);
        nan.latitude = f64::NAN;
        let no_icao = s("", 1);
        let mut wild = s("d", 1);
        wild.altitude_ft = 9e9;
        wild.ground_speed_kt = f64::INFINITY;
        wild.course_deg = -90.0;
        let (clean, dropped) = sanitize_samples(vec![bad_lat, bad_lon, nan, no_icao, wild, s("e", 2)]);
        assert_eq!(dropped, 4);
        assert_eq!(clean.len(), 2);
        assert_eq!(clean[0].altitude_ft, 100_000.0);
        assert_eq!(clean[0].ground_speed_kt, 0.0);
        assert_eq!(clean[0].course_deg, 270.0);
    }

    // ---- readers ----
    #[test]
    fn readsb_hist_handles_ground_missing_fields_and_callsign_trim() {
        let p = tmp(
            "hist.json",
            br#"{"now":1788220800,"aircraft":[
              {"hex":"A42DFB","lat":9.1,"lon":7.2,"alt_baro":"ground","gs":12.5,"track":271,"squawk":"1200","flight":"CAP2164 "},
              {"hex":"ABCDEF","lat":9.1},
              {"lat":1.0,"lon":1.0}]}"#,
        );
        let v = read_readsb_hist(&p).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].icao24, "a42dfb");
        assert_eq!(v[0].callsign, "CAP2164");
        assert_eq!(v[0].altitude_ft, 0.0);
        assert_eq!(v[0].timestamp_ms, 1_788_220_800_000);
    }

    #[test]
    fn gzip_is_detected_without_extension() {
        let p = tmp("gz-no-ext", &gz(r#"{"now":5,"aircraft":[{"hex":"123456","lat":1.0,"lon":2.0,"alt_baro":100}]}"#));
        assert_eq!(read_readsb_hist(&p).unwrap().len(), 1);
    }

    #[test]
    fn malformed_json_is_invalid_data_not_a_panic() {
        let p = tmp("bad.json", b"{not json");
        assert_eq!(read_readsb_hist(&p).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(read_traces(&p).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    }

    #[test]
    fn traces_use_base_timestamp_plus_offsets() {
        let p = tmp(
            "trace.json",
            br#"{"icao":"A42DFB","timestamp":1700000000,"trace":[
              [0.0, 9.0, 7.0, 30000, 400, 90, "1200"],
              [5.5, 9.1, 7.1, "ground"],
              [10.0, null, 7.0, 100]]}"#,
        );
        let v = read_traces(&p).unwrap();
        assert_eq!(v.len(), 2, "row with null latitude is skipped");
        assert_eq!(v[0].timestamp_ms, 1_700_000_000_000);
        assert_eq!(v[1].timestamp_ms, 1_700_000_005_500);
        assert_eq!(v[1].altitude_ft, 0.0);
        assert_eq!(v[0].squawk, "1200");
    }

    #[test]
    fn acas_csv_replays_df17_rows_with_real_timestamps() {
        let csv = "date,time,icao,tag,df,tag2,bytes,lat,lon,alt,unit\n\
                   2026-01-01,00:00:10.0, ab9345,DF:,17,bytes:,E2E000069F380C,32.948364,-96.788947,1775,ft\n\
                   2026-01-01,00:00:20.0, ab9345,DF:,11,bytes:,5DAB9345AABBCC,32.9,-96.7,1800,ft\n\
                   2026-01-01,00:00:30.0, cd0001,DF:,17,bytes:,E2E000069F380C,33.0,-96.8,2000,ft\n";
        let p = tmp("acas.csv", csv.as_bytes());
        let v = read_acas_csv(&p).unwrap();
        assert_eq!(v.len(), 2, "only DF17 rows are replayed");
        assert_eq!(v[0].icao24, "ab9345");
        assert_eq!(v[1].timestamp_ms - v[0].timestamp_ms, 20_000, "rows must be paced, not all at t=0");
        assert!(v[0].timestamp_ms > 1_700_000_000_000);
    }

    #[test]
    fn ax_arrivals_is_inventory_only_but_reports_corruption() {
        let ok = tmp("ax_arrivals_ok.csv", b"hex,callsign,altitude\nabc123,CAP1,1000\n");
        assert!(read_ax_arrivals_csv(&ok).unwrap().is_empty());
        let bad = tmp("ax_arrivals_bad.csv", b"hex,callsign\nabc123,CAP1,EXTRA,COLUMNS\n");
        assert!(read_ax_arrivals_csv(&bad).is_err());
    }

    #[test]
    fn read_any_dispatches_and_sanitises() {
        let p = tmp(
            "readsb-any.json",
            br#"{"now":10,"aircraft":[{"hex":"AAAAAA","lat":9,"lon":7,"alt_baro":500},{"hex":"BBBBBB","lat":200,"lon":7,"alt_baro":500}]}"#,
        );
        let v = read_any(&p).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].icao24, "aaaaaa");
    }

    // ---- sample → track ----
    #[test]
    fn sample_to_track_classifies_and_names() {
        let mut m = s("abcdef", 1);
        m.callsign = "NAF911".into();
        assert!(matches!(sample_to_track(&m).class, TrackClass::Military));
        let c = sample_to_track(&s("abcdef", 1));
        assert!(matches!(c.class, TrackClass::Civil));
        assert_eq!(c.callsign, "UNK-abcdef");
        let mut g = s("abcdef", 1);
        g.altitude_ft = 0.0;
        assert!(sample_to_track(&g).on_ground);
    }

    // ---- controller ----
    #[test]
    fn controller_emits_in_time_order_at_real_time() {
        let mut c = ReplayController::new(vec![s("c", 3000), s("a", 0), s("b", 1000)], 1.0);
        assert!(c.tick_at(100_000).iter().map(|x| x.icao24.as_str()).eq(["a"]), "first tick syncs clock; only t=0 due");
        assert!(c.tick_at(100_999).is_empty());
        assert_eq!(c.tick_at(101_000).len(), 1);
        assert_eq!(c.tick_at(103_000).len(), 1);
        assert!(c.is_finished());
        assert_eq!(c.progress(), 1.0);
    }

    #[test]
    fn controller_speed_scales_time() {
        let mut c = ReplayController::new(vec![s("a", 0), s("b", 10_000)], 4.0);
        assert_eq!(c.tick_at(0).len(), 1);
        assert!(c.tick_at(2_400).is_empty());
        assert_eq!(c.tick_at(2_500).len(), 1, "10 s of data at 4x = 2.5 s");
    }

    #[test]
    fn controller_pause_emits_nothing_and_resume_resyncs_without_burst() {
        let mut c = ReplayController::new(vec![s("a", 0), s("b", 5_000), s("c", 6_000)], 1.0);
        assert_eq!(c.tick_at(0).len(), 1);
        c.set_paused(true);
        assert!(c.is_paused());
        assert!(c.tick_at(60_000).is_empty());
        c.set_paused(false);
        // after a long pause the next sample is due immediately, but not the one after it
        assert_eq!(c.tick_at(120_000).len(), 1);
        assert!(c.tick_at(120_500).is_empty());
        assert_eq!(c.tick_at(121_000).len(), 1);
    }

    #[test]
    fn speed_is_clamped_and_nan_safe() {
        assert_eq!(clamp_speed(f64::NAN), 1.0);
        assert_eq!(clamp_speed(0.0), MIN_REPLAY_SPEED);
        assert_eq!(clamp_speed(-5.0), MIN_REPLAY_SPEED);
        assert_eq!(clamp_speed(1e9), MAX_REPLAY_SPEED);
        assert_eq!(clamp_speed(f64::INFINITY), MAX_REPLAY_SPEED);
        let mut c = ReplayController::new(vec![s("a", 0)], 2.0);
        c.set_speed(f64::NAN);
        assert_eq!(c.speed(), 1.0);
    }

    #[test]
    fn empty_controller_is_finished_and_silent() {
        let mut c = ReplayController::new(vec![], 1.0);
        assert!(c.tick_at(1).is_empty());
        assert!(c.is_finished());
        assert_eq!(c.progress(), 1.0);
        assert_eq!(c.sample_count(), 0);
    }

    #[test]
    fn status_line_reports_resulting_state() {
        let mut c = ReplayController::new(vec![s("a", 0), s("b", 1000)], 2.0);
        assert_eq!(c.status_line(), "replay playing speed 2.0 progress 0%");
        c.set_paused(true);
        assert!(c.status_line().contains("paused"));
    }

    // ---- OSINT validation ----
    #[test]
    fn osint_default_is_valid_and_each_rule_bites() {
        assert!(OsintConfig::default().validate().is_ok());
        let mut c = OsintConfig::default();
        c.source = "adsbx".into();
        assert!(c.validate().is_err());
        c = OsintConfig::default();
        c.bbox[0] = f64::NAN;
        assert!(c.validate().is_err());
        c = OsintConfig::default();
        c.bbox = [4.0, 2.5, 95.0, 15.0];
        assert!(c.validate().is_err());
        c = OsintConfig::default();
        c.bbox = [4.0, 2.5, 14.0, 181.0];
        assert!(c.validate().is_err());
        c = OsintConfig::default();
        c.bbox = [4.0, 15.0, 14.0, 2.5];
        assert!(c.validate().is_err());
        c = OsintConfig::default();
        c.poll_interval_s = 1;
        assert!(c.validate().is_err());
        c.poll_interval_s = 100_000;
        assert!(c.validate().is_err());
    }

    #[cfg(not(feature = "osint-live"))]
    #[tokio::test]
    async fn air_gap_build_refuses_network() {
        let e = fetch_opensky([4.0, 2.5, 14.0, 15.0]).await.unwrap_err();
        assert!(e.contains("air-gap"));
    }
}
