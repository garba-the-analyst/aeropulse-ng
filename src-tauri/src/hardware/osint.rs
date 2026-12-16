//! OSINT traffic feed (ONLINE, TEST USE ONLY).
//!
//! Pulls aircraft positions from public open-source ADS-B aggregators so the
//! picture can be exercised with real-world traffic without receivers. It is
//! **not** air-gapped, **not** an operational source and its data carries the
//! providers' own terms (most are non-commercial/personal-use only).
//!
//! Network code is compiled only with the `osint-live` feature. Everything else
//! (provider rules, request planning, parsers, rate budgeting) is pure and tested
//! offline, including against captured response samples in the tests below.
//!
//! Providers:
//! * `adsbfi`         — adsb.fi open data v3 `lat/lon/dist` (1 req/s, personal non-commercial, attribution required)
//! * `airplanes_live` — airplanes.live `point/lat/lon/radius` (1 req/s, non-commercial, no SLA)
//! * `adsblol`        — adsb.lol ADSBexchange-v2-compatible `point` (dynamic limits; endpoint path assumed, verify on first run)
//! * `opensky`        — OpenSky `states/all` bbox (OAuth2 only; anonymous 400 credits/day, 10 s resolution)

use serde_json::Value;

use super::replay::{OsintConfig, ReplaySample};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    AdsbFi,
    AirplanesLive,
    AdsbLol,
    OpenSky,
}

pub const SUPPORTED: &str = "adsbfi, airplanes_live, adsblol, opensky";

/// Point-radius APIs are capped at 250 nautical miles.
pub const MAX_RADIUS_NM: f64 = 250.0;

impl Provider {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "adsbfi" => Provider::AdsbFi,
            "airplanes_live" => Provider::AirplanesLive,
            "adsblol" => Provider::AdsbLol,
            "opensky" => Provider::OpenSky,
            _ => return None,
        })
    }
    pub fn attribution(self) -> &'static str {
        match self {
            Provider::AdsbFi => "Data: adsb.fi (https://adsb.fi) \u{2013} personal, non-commercial use",
            Provider::AirplanesLive => "Data: airplanes.live \u{2013} non-commercial use, no SLA",
            Provider::AdsbLol => "Data: adsb.lol \u{2013} community feeders",
            Provider::OpenSky => "Data: The OpenSky Network (https://opensky-network.org)",
        }
    }
    /// Smallest polite interval between requests, seconds, for this provider and area.
    /// `authenticated` only matters for OpenSky.
    pub fn min_interval_s(self, bbox: [f64; 4], authenticated: bool) -> u64 {
        match self {
            Provider::AdsbFi | Provider::AirplanesLive | Provider::AdsbLol => 5,
            Provider::OpenSky => {
                let per_day: f64 = if authenticated { 4_000.0 } else { 400.0 };
                let secs = 86_400.0 * opensky_cost(bbox) as f64 / per_day;
                // never faster than the data resolution (10 s anon / 5 s auth)
                secs.ceil().max(if authenticated { 5.0 } else { 10.0 }) as u64
            }
        }
    }
}

/// Credits per `states/all` call by bounding-box area (OpenSky REST docs).
pub fn opensky_cost(bbox: [f64; 4]) -> u32 {
    let area = (bbox[2] - bbox[0]).abs() * (bbox[3] - bbox[1]).abs();
    if area <= 25.0 { 1 } else if area <= 100.0 { 2 } else if area <= 400.0 { 3 } else { 4 }
}

/// Great-circle distance in nautical miles.
pub fn haversine_nm(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let dphi = p2 - p1;
    let dl = (lon2 - lon1).to_radians();
    let a = (dphi / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    2.0 * 3440.065 * a.sqrt().asin()
}

/// Circle covering the bbox centre, clamped to the API maximum.
/// Returns `(lat, lon, radius_nm, clamped)`.
pub fn bbox_to_point(bbox: [f64; 4]) -> (f64, f64, f64, bool) {
    let (lat, lon) = ((bbox[0] + bbox[2]) / 2.0, (bbox[1] + bbox[3]) / 2.0);
    let need = haversine_nm(lat, lon, bbox[0], bbox[1]).max(haversine_nm(lat, lon, bbox[2], bbox[3]));
    let r = need.min(MAX_RADIUS_NM);
    (lat, lon, (r * 10.0).round() / 10.0, need > MAX_RADIUS_NM)
}

/// Request URL for a provider (no secrets in URLs).
pub fn request_url(p: Provider, bbox: [f64; 4]) -> String {
    let (lat, lon, r, _) = bbox_to_point(bbox);
    match p {
        Provider::AdsbFi => format!("https://opendata.adsb.fi/api/v3/lat/{lat:.4}/lon/{lon:.4}/dist/{r:.0}"),
        Provider::AirplanesLive => format!("https://api.airplanes.live/v2/point/{lat:.4}/{lon:.4}/{r:.0}"),
        Provider::AdsbLol => format!("https://api.adsb.lol/v2/point/{lat:.4}/{lon:.4}/{r:.0}"),
        Provider::OpenSky => format!(
            "https://opensky-network.org/api/states/all?lamin={}&lomin={}&lamax={}&lomax={}",
            bbox[0], bbox[1], bbox[2], bbox[3]
        ),
    }
}

fn in_bbox(s: &ReplaySample, b: [f64; 4]) -> bool {
    s.latitude >= b[0] && s.latitude <= b[2] && s.longitude >= b[1] && s.longitude <= b[3]
}

/// Parses ADSBexchange-v2-style JSON (`ac` or `aircraft` array) as returned by
/// adsb.fi, airplanes.live and adsb.lol. Rows without a position are skipped.
pub fn parse_adsbx_v2(v: &Value, fetch_ms: u64) -> Vec<ReplaySample> {
    let list = v.get("ac").or_else(|| v.get("aircraft")).and_then(|a| a.as_array());
    let now_ms = match v.get("now").and_then(|n| n.as_f64()) {
        Some(n) if n > 1.0e11 => n as u64, // already milliseconds
        Some(n) if n > 0.0 => (n * 1000.0) as u64,
        _ => fetch_ms,
    };
    let mut out = Vec::new();
    for ac in list.into_iter().flatten() {
        let (Some(hex), Some(lat), Some(lon)) = (ac["hex"].as_str(), ac["lat"].as_f64(), ac["lon"].as_f64()) else { continue };
        let hex = hex.trim().to_lowercase();
        // '~' marks non-ICAO (TIS-B/anonymous) addresses: not real transponder identities, skipped.
        if hex.len() != 6 || hex.starts_with('~') {
            continue;
        }
        let alt = match &ac["alt_baro"] {
            Value::Number(n) => n.as_f64().unwrap_or(0.0),
            Value::String(s) if s == "ground" => 0.0,
            _ => ac["alt_geom"].as_f64().unwrap_or(0.0),
        };
        let seen_pos_ms = (ac["seen_pos"].as_f64().unwrap_or(0.0).max(0.0) * 1000.0) as u64;
        out.push(ReplaySample {
            icao24: hex,
            callsign: ac["flight"].as_str().unwrap_or("").trim().to_string(),
            latitude: lat,
            longitude: lon,
            altitude_ft: alt,
            ground_speed_kt: ac["gs"].as_f64().unwrap_or(0.0),
            course_deg: ac["track"].as_f64().unwrap_or(0.0),
            squawk: ac["squawk"].as_str().unwrap_or("----").to_string(),
            timestamp_ms: now_ms.saturating_sub(seen_pos_ms),
        });
    }
    out
}

/// Parses an OpenSky `states/all` response. Units are converted (m→ft, m/s→kt).
pub fn parse_opensky(v: &Value, fetch_ms: u64) -> Vec<ReplaySample> {
    let mut out = Vec::new();
    for s in v.get("states").and_then(|s| s.as_array()).into_iter().flatten() {
        let Some(a) = s.as_array() else { continue };
        let icao = a.first().and_then(|x| x.as_str()).unwrap_or("").trim().to_lowercase();
        let (Some(lon), Some(lat)) = (a.get(5).and_then(|x| x.as_f64()), a.get(6).and_then(|x| x.as_f64())) else { continue };
        if icao.len() != 6 {
            continue;
        }
        let on_ground = a.get(8).and_then(|x| x.as_bool()).unwrap_or(false);
        let alt_m = a.get(7).and_then(|x| x.as_f64()).or_else(|| a.get(13).and_then(|x| x.as_f64())).unwrap_or(0.0);
        let ts = a.get(3).and_then(|x| x.as_u64()).or_else(|| a.get(4).and_then(|x| x.as_u64())).map(|t| t * 1000).unwrap_or(fetch_ms);
        out.push(ReplaySample {
            icao24: icao,
            callsign: a.get(1).and_then(|x| x.as_str()).unwrap_or("").trim().to_string(),
            latitude: lat,
            longitude: lon,
            altitude_ft: if on_ground { 0.0 } else { alt_m * 3.28084 },
            ground_speed_kt: a.get(9).and_then(|x| x.as_f64()).unwrap_or(0.0) * 1.94384,
            course_deg: a.get(10).and_then(|x| x.as_f64()).unwrap_or(0.0),
            squawk: a.get(14).and_then(|x| x.as_str()).unwrap_or("----").to_string(),
            timestamp_ms: ts,
        });
    }
    out
}

/// Provider-aware parse, then drop anything outside the requested bbox
/// (point-radius APIs return a circle that spills outside the box).
pub fn parse_response(p: Provider, v: &Value, bbox: [f64; 4], fetch_ms: u64) -> Vec<ReplaySample> {
    let all = match p {
        Provider::OpenSky => parse_opensky(v, fetch_ms),
        _ => parse_adsbx_v2(v, fetch_ms),
    };
    all.into_iter().filter(|s| in_bbox(s, bbox)).collect()
}

/// Outcome of one poll, for status/health reporting.
#[derive(Debug, Clone, Default)]
pub struct PollReport {
    pub ok: bool,
    pub provider: String,
    pub samples: usize,
    pub http_status: Option<u16>,
    pub message: String,
    /// Seconds the poller must wait before the next attempt (429 / backoff).
    pub retry_after_s: Option<u64>,
}

/// Backoff after consecutive failures: 2×, capped at 15 min, never below the provider minimum.
pub fn backoff_s(base: u64, consecutive_failures: u32) -> u64 {
    (base.saturating_mul(1u64 << consecutive_failures.min(8))).min(900).max(base)
}

#[cfg(feature = "osint-live")]
pub async fn fetch(cfg: &OsintConfig, fetch_ms: u64) -> Result<(Vec<ReplaySample>, PollReport), PollReport> {
    use std::time::Duration;
    let p = Provider::parse(&cfg.source).ok_or_else(|| PollReport { message: format!("unknown provider {}", cfg.source), ..Default::default() })?;
    let url = request_url(p, cfg.bbox);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent("AeroPulse-NG/2.5 (OSINT test use; contact bolte.tech0@gmail.com)")
        .build()
        .map_err(|e| PollReport { message: e.to_string(), ..Default::default() })?;
    let mut req = client.get(&url);
    if p == Provider::OpenSky {
        if let Some(tok) = opensky_token(&client).await {
            req = req.bearer_auth(tok);
        }
    }
    let resp = req.send().await.map_err(|e| PollReport { provider: cfg.source.clone(), message: format!("network: {e}"), ..Default::default() })?;
    let status = resp.status().as_u16();
    if status == 429 {
        let wait = resp.headers().get("x-rate-limit-retry-after-seconds").and_then(|h| h.to_str().ok()).and_then(|s| s.parse().ok()).or_else(|| resp.headers().get("retry-after").and_then(|h| h.to_str().ok()).and_then(|s| s.parse().ok())).unwrap_or(60);
        return Err(PollReport { provider: cfg.source.clone(), http_status: Some(429), message: "rate limited".into(), retry_after_s: Some(wait), ..Default::default() });
    }
    if !resp.status().is_success() {
        return Err(PollReport { provider: cfg.source.clone(), http_status: Some(status), message: format!("HTTP {status}"), ..Default::default() });
    }
    let v: Value = resp.json().await.map_err(|e| PollReport { provider: cfg.source.clone(), http_status: Some(status), message: format!("bad JSON: {e}"), ..Default::default() })?;
    let samples = parse_response(p, &v, cfg.bbox, fetch_ms);
    let rep = PollReport { ok: true, provider: cfg.source.clone(), samples: samples.len(), http_status: Some(status), message: "ok".into(), retry_after_s: None };
    Ok((samples, rep))
}

/// Optional OpenSky OAuth2 client-credentials token (env `OPENSKY_CLIENT_ID` / `OPENSKY_CLIENT_SECRET`).
/// Anonymous access is used when they are not set. Token endpoint per OpenSky docs; verify when first enabling.
#[cfg(feature = "osint-live")]
async fn opensky_token(client: &reqwest::Client) -> Option<String> {
    let id = std::env::var("OPENSKY_CLIENT_ID").ok()?;
    let secret = std::env::var("OPENSKY_CLIENT_SECRET").ok()?;
    let r = client
        .post("https://auth.opensky-network.org/auth/realms/opensky-network/protocol/openid-connect/token")
        .form(&[("grant_type", "client_credentials"), ("client_id", id.as_str()), ("client_secret", secret.as_str())])
        .send()
        .await
        .ok()?;
    r.json::<Value>().await.ok()?["access_token"].as_str().map(|s| s.to_string())
}

#[cfg(not(feature = "osint-live"))]
pub async fn fetch(_cfg: &OsintConfig, _fetch_ms: u64) -> Result<(Vec<ReplaySample>, PollReport), PollReport> {
    Err(PollReport { message: "OSINT is disabled in this air-gapped build (enable feature `osint-live` for testing)".into(), ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NIGERIA: [f64; 4] = [4.0, 2.5, 14.0, 15.0];

    #[test]
    fn adsbx_v2_parses_ground_missing_position_and_tisb() {
        let v = json!({"now": 1_797_206_400_000u64, "ac": [
            {"hex":"06a0b1","flight":"NGA101  ","lat":9.0,"lon":7.2,"alt_baro":31000,"gs":420.5,"track":91.0,"squawk":"2000","seen_pos":2.5},
            {"hex":"06a0b2","flight":"ABC12","lat":9.1,"lon":7.3,"alt_baro":"ground","gs":0},
            {"hex":"06a0b3","flight":"NOPOS"},
            {"hex":"~123456","lat":9.0,"lon":7.0},
            {"hex":"zz","lat":9.0,"lon":7.0}]});
        let s = parse_adsbx_v2(&v, 1);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].callsign, "NGA101");
        assert_eq!(s[0].timestamp_ms, 1_797_206_400_000 - 2500);
        assert_eq!(s[1].altitude_ft, 0.0);
        assert_eq!(s[1].squawk, "----");
    }

    #[test]
    fn adsbx_now_in_seconds_and_aircraft_key_are_accepted() {
        let v = json!({"now": 1_797_206_400.5, "aircraft": [{"hex":"06a0b1","lat":9.0,"lon":7.0,"alt_baro":100}]});
        let s = parse_adsbx_v2(&v, 1);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].timestamp_ms, 1_797_206_400_500);
    }

    #[test]
    fn opensky_units_ground_and_timestamps() {
        let v = json!({"time": 1, "states": [
            ["06a0b1","NGA101  ","Nigeria",1797206390,1797206395,7.2,9.0,9448.8,false,216.3,91.0,0.0,null,9500.0,"2000",false,0],
            ["06a0b2","ABC12","Nigeria",null,1797206395,7.3,9.1,null,true,0.0,10.0,0.0,null,null,null,false,0],
            ["06a0b3","NOPOS","X",null,null,null,null,null,false,0,0,0,null,null,null,false,0]]});
        let s = parse_opensky(&v, 5);
        assert_eq!(s.len(), 2);
        assert!((s[0].altitude_ft - 31_000.0).abs() < 1.0);
        assert!((s[0].ground_speed_kt - 420.4).abs() < 0.5);
        assert_eq!(s[0].timestamp_ms, 1_797_206_390_000);
        assert_eq!((s[1].altitude_ft, s[1].timestamp_ms), (0.0, 1_797_206_395_000), "on-ground → 0 ft; falls back to last_contact");
    }

    #[test]
    fn point_radius_is_clamped_and_results_are_cut_to_bbox() {
        let (lat, lon, r, clamped) = bbox_to_point(NIGERIA);
        assert!((lat - 9.0).abs() < 1e-9 && (lon - 8.75).abs() < 1e-9);
        assert!(clamped && r == 250.0, "Nigeria is wider than 250 nm: {r}");
        let (_, _, r2, c2) = bbox_to_point([8.0, 6.0, 10.0, 8.0]);
        assert!(!c2 && r2 < 250.0);
        let v = json!({"ac":[{"hex":"06a0b1","lat":9.0,"lon":7.0},{"hex":"06a0b2","lat":40.0,"lon":7.0}]});
        assert_eq!(parse_response(Provider::AdsbFi, &v, NIGERIA, 1).len(), 1, "outside-bbox row dropped");
    }

    #[test]
    fn urls_follow_each_providers_scheme() {
        let u = request_url(Provider::AdsbFi, [8.0, 6.0, 10.0, 8.0]);
        assert!(u.starts_with("https://opendata.adsb.fi/api/v3/lat/9.0000/lon/7.0000/dist/"), "{u}");
        assert!(request_url(Provider::AirplanesLive, NIGERIA).contains("/v2/point/9.0000/8.7500/250"));
        assert!(request_url(Provider::OpenSky, NIGERIA).contains("lamin=4&lomin=2.5&lamax=14&lomax=15"));
    }

    #[test]
    fn opensky_budget_makes_anonymous_nigeria_polling_slow_and_says_so() {
        assert_eq!(opensky_cost(NIGERIA), 3);
        let anon = Provider::OpenSky.min_interval_s(NIGERIA, false);
        assert_eq!(anon, 648, "400 credits/day at 3 credits per call");
        assert!(Provider::OpenSky.min_interval_s(NIGERIA, true) < anon);
        assert_eq!(Provider::AdsbFi.min_interval_s(NIGERIA, false), 5);
    }

    #[test]
    fn backoff_grows_and_caps() {
        assert_eq!(backoff_s(10, 0), 10);
        assert_eq!(backoff_s(10, 3), 80);
        assert_eq!(backoff_s(10, 30), 900);
    }

    #[cfg(not(feature = "osint-live"))]
    #[tokio::test]
    async fn air_gapped_build_never_touches_the_network() {
        let e = fetch(&OsintConfig::default(), 0).await.unwrap_err();
        assert!(e.message.contains("air-gapped"));
    }
}
