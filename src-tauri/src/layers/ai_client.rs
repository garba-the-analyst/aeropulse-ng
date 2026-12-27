//! Host-side client for the local AI service (`python-sidecar/ai/service.py`).
//!
//! Safety properties:
//! * The radar loop never blocks on the AI: [`AiClient::observe`] only does cheap checks and a
//!   non-blocking `try_send`; all network I/O happens on a worker thread.
//! * Talks to loopback only (std `TcpStream`, no TLS, no external network).
//! * Every advisory is validated AGAIN here with the Rust guardrails before it is stored or shown;
//!   a rejected advisory is counted and dropped, never displayed.
//! * Citations must be backed by evidence quotes shipped with the advisory.
//! * Advice is journalled (kind `advisory`) with the active feed's provenance.
//! * Triggers are rate-limited so a faulty sensor cannot flood the service or the operator.
//! * If the service is down nothing else changes: health shows it, the deterministic engine carries on.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::json;

use super::ai::{validate, Advisory, AdvisoryRequest, AiServiceStatus, GuardrailPolicy, SituationKind, MAX_MODEL_PARAMS_B};
use super::bridge::{SharedHealth, SharedRecorder};
use super::health::{Health, HealthEvent, LayerId};
use crate::hardware::source_manager::FeedSource;
use crate::models::EngineSnapshot;

pub const MAX_RESPONSE_BYTES: usize = 64 * 1024;
pub const KEEP_ADVISORIES: usize = 50;
pub const MAX_REQUESTS_PER_MIN: usize = 10;
const EMERGENCY_SQUAWKS: [&str; 3] = ["7500", "7600", "7700"];

#[derive(Debug, Clone)]
pub struct AiClientConfig {
    pub addr: SocketAddr,
    pub token: Option<String>,
    pub io_timeout: Duration,
    pub status_every: Duration,
}

impl AiClientConfig {
    /// `AEROPULSE_AI_PORT` (default 8765) on 127.0.0.1; token from `AEROPULSE_AI_TOKEN`. `AEROPULSE_AI_PORT=off` disables.
    pub fn from_env() -> Option<Self> {
        let port = match std::env::var("AEROPULSE_AI_PORT").as_deref() {
            Ok("off") => return None,
            Ok(p) => p.parse().ok()?,
            Err(_) => 8765u16,
        };
        Some(Self {
            addr: SocketAddr::from(([127, 0, 0, 1], port)),
            token: std::env::var("AEROPULSE_AI_TOKEN").ok().filter(|t| !t.is_empty()),
            io_timeout: Duration::from_secs(30),
            status_every: Duration::from_secs(5),
        })
    }
}

#[derive(Debug, Default)]
pub struct AiState {
    pub advisories: VecDeque<Advisory>,
    pub status: Option<AiServiceStatus>,
    pub rejected: u64,
    pub dropped: u64,
    pub failures: u64,
    pub last_error: Option<String>,
}

pub type SharedAi = Arc<Mutex<AiState>>;

// ---------------------------------------------------------------- triggers (pure)

/// Decides which engine events deserve an advisory request. Pure and unit-tested.
#[derive(Default)]
pub struct Triggers {
    seen_alerts: HashSet<String>,
    seen_emergency: HashSet<String>,
    window: VecDeque<u64>,
    pub rate_limited: u64,
    next_id: u64,
}

impl Triggers {
    fn allow(&mut self, now_ms: u64) -> bool {
        while self.window.front().map_or(false, |&t| now_ms.saturating_sub(t) > 60_000) {
            self.window.pop_front();
        }
        if self.window.len() >= MAX_REQUESTS_PER_MIN {
            self.rate_limited += 1;
            return false;
        }
        self.window.push_back(now_ms);
        true
    }

    fn id(&mut self, prefix: &str, now_ms: u64) -> String {
        self.next_id += 1;
        format!("{prefix}-{now_ms}-{}", self.next_id)
    }

    pub fn from_snapshot(&mut self, snap: &EngineSnapshot, now_ms: u64) -> Vec<AdvisoryRequest> {
        let mut out = Vec::new();
        for a in &snap.stca_alerts {
            if self.seen_alerts.contains(&a.id) || !self.allow(now_ms) {
                continue;
            }
            self.seen_alerts.insert(a.id.clone());
            let facts: BTreeMap<String, String> = [
                ("aircraft_a", a.callsign_a.clone()), ("aircraft_b", a.callsign_b.clone()),
                ("min_horizontal_nm", format!("{:.1}", a.min_horizontal_nm)),
                ("min_vertical_ft", format!("{:.0}", a.min_vertical_ft)),
                ("time_to_closest_s", format!("{:.0}", a.time_to_closest_s)),
            ].into_iter().map(|(k, v)| (k.to_string(), v)).collect();
            out.push(AdvisoryRequest { id: self.id("stca", now_ms), kind: SituationKind::Conflict, facts, max_tokens: 256, fast: true, subject: format!("stca:{}", a.id) });
        }
        for t in &snap.tracks {
            if EMERGENCY_SQUAWKS.contains(&t.squawk.as_str()) && !self.seen_emergency.contains(&t.icao24) {
                if !self.allow(now_ms) {
                    continue;
                }
                self.seen_emergency.insert(t.icao24.clone());
                let facts: BTreeMap<String, String> = [("aircraft", t.callsign.clone()), ("squawk", t.squawk.clone()), ("altitude_ft", format!("{:.0}", t.altitude_ft))]
                    .into_iter().map(|(k, v)| (k.to_string(), v)).collect();
                out.push(AdvisoryRequest { id: self.id("emg", now_ms), kind: SituationKind::Emergency, facts, max_tokens: 256, fast: true, subject: format!("emg:{}", t.icao24) });
            }
        }
        // Bounded memory: forget alerts/aircraft no longer in the picture.
        if self.seen_alerts.len() > 512 {
            let live: HashSet<&str> = snap.stca_alerts.iter().map(|a| a.id.as_str()).collect();
            self.seen_alerts.retain(|k| live.contains(k.as_str()));
        }
        if self.seen_emergency.len() > 512 {
            let live: HashSet<&str> = snap.tracks.iter().map(|t| t.icao24.as_str()).collect();
            self.seen_emergency.retain(|k| live.contains(k.as_str()));
        }
        out
    }

    /// Health failures (to Failed) of non-AI layers become `system_fault`/`drone_fault`/... requests.
    pub fn from_health(&mut self, events: &[HealthEvent], now_ms: u64) -> Vec<AdvisoryRequest> {
        let mut out = Vec::new();
        for e in events {
            if e.to != Health::Failed || e.layer == LayerId::Ai {
                continue; // the AI never advises about itself; its health is shown directly
            }
            let comp = e.component.clone().unwrap_or_else(|| "layer".into());
            let kind = match (e.layer, comp.as_str()) {
                (LayerId::RunwayDrone | LayerId::AircraftDrone, _) => SituationKind::DroneFault,
                (_, "gnss" | "compass" | "node") => SituationKind::PositioningFault,
                (LayerId::Intelligence, "journal" | "chain") => SituationKind::IntegrityFailure,
                _ => SituationKind::SystemFault,
            };
            if !self.allow(now_ms) {
                continue;
            }
            let facts: BTreeMap<String, String> = [("layer", e.layer.label().to_string()), ("component", comp.clone()), ("detail", e.detail.chars().take(80).collect())]
                .into_iter().map(|(k, v)| (k.to_string(), v)).collect();
            let subject = format!("health:{}:{}", e.layer.label(), comp).replace(' ', "_");
            out.push(AdvisoryRequest { id: self.id("hlth", now_ms), kind, facts, max_tokens: 256, fast: true, subject });
        }
        out
    }
}

// ---------------------------------------------------------------- loopback HTTP (std only)

pub fn http_request(cfg: &AiClientConfig, method: &str, path: &str, body: Option<&str>) -> Result<(u16, String), String> {
    let mut s = TcpStream::connect_timeout(&cfg.addr, Duration::from_secs(2)).map_err(|e| format!("connect: {e}"))?;
    s.set_read_timeout(Some(cfg.io_timeout)).ok();
    s.set_write_timeout(Some(Duration::from_secs(5))).ok();
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n");
    if let Some(t) = &cfg.token {
        req.push_str(&format!("Authorization: Bearer {t}\r\n"));
    }
    match body {
        Some(b) => req.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{b}", b.len())),
        None => req.push_str("\r\n"),
    }
    s.write_all(req.as_bytes()).map_err(|e| format!("write: {e}"))?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match s.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() > MAX_RESPONSE_BYTES {
                    return Err("response too large".into());
                }
            }
            Err(e) => return Err(format!("read: {e}")),
        }
    }
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").ok_or("malformed response")?;
    let code = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).ok_or("malformed status line")?;
    Ok((code, body.to_string()))
}

// ---------------------------------------------------------------- validation + processing

/// Rust-side guardrail check of an advisory returned by the service.
pub fn check_advisory(adv: &Advisory, req: &AdvisoryRequest, status_params_b: Option<f32>) -> Result<(), String> {
    if adv.request_id != req.id {
        return Err("advisory does not answer this request".into());
    }
    if status_params_b.map_or(false, |p| p > MAX_MODEL_PARAMS_B) {
        return Err("model exceeds parameter ceiling".into());
    }
    let known = |c: &super::ai::Citation| adv.evidence.iter().any(|e| e.doc_id == c.doc_id && e.passage_id == c.passage_id && !e.quote.trim().is_empty());
    validate(adv, &req.facts, &known, &GuardrailPolicy::default()).map_err(|v| format!("{v:?}"))
}

pub struct AiClient {
    tx: SyncSender<(AdvisoryRequest, FeedSource)>,
    state: SharedAi,
    triggers: Mutex<Triggers>,
    cfg: AiClientConfig,
}

impl AiClient {
    pub fn start(cfg: AiClientConfig, health: SharedHealth, recorder: SharedRecorder) -> Arc<Self> {
        let (tx, rx) = mpsc::sync_channel::<(AdvisoryRequest, FeedSource)>(16);
        let state: SharedAi = Arc::new(Mutex::new(AiState::default()));
        let client = Arc::new(Self { tx, state: state.clone(), triggers: Mutex::new(Triggers::default()), cfg: cfg.clone() });
        std::thread::Builder::new().name("ai-client".into()).spawn(move || worker(cfg, rx, state, health, recorder)).ok();
        client
    }

    pub fn state(&self) -> SharedAi {
        self.state.clone()
    }

    pub fn config(&self) -> &AiClientConfig {
        &self.cfg
    }

    fn submit(&self, reqs: Vec<AdvisoryRequest>, src: FeedSource) {
        for r in reqs {
            if self.tx.try_send((r, src)).is_err() {
                if let Ok(mut s) = self.state.lock() {
                    s.dropped += 1;
                }
            }
        }
    }

    /// Called from the runtime loop; never blocks on I/O.
    pub fn observe(&self, snap: &EngineSnapshot, src: FeedSource, now_ms: u64) {
        let reqs = match self.triggers.lock() {
            Ok(mut t) => t.from_snapshot(snap, now_ms),
            Err(_) => return,
        };
        self.submit(reqs, src);
    }

    pub fn observe_health(&self, events: &[HealthEvent], src: FeedSource, now_ms: u64) {
        let reqs = match self.triggers.lock() {
            Ok(mut t) => t.from_health(events, now_ms),
            Err(_) => return,
        };
        self.submit(reqs, src);
    }

    pub fn ask(&self, question: &str) -> Result<serde_json::Value, String> {
        let body = json!({ "question": question }).to_string();
        let (code, text) = http_request(&self.cfg, "POST", "/ask", Some(&body))?;
        if code != 200 {
            return Err(format!("AI service returned {code}"));
        }
        serde_json::from_str(&text).map_err(|e| e.to_string())
    }

    pub fn acknowledge(&self, key: &str, operator: &str) -> Result<bool, String> {
        let body = json!({ "key": key, "operator": operator }).to_string();
        let (code, _) = http_request(&self.cfg, "POST", "/ack", Some(&body))?;
        Ok(code == 200)
    }

    pub fn alerts(&self) -> Result<serde_json::Value, String> {
        let (code, text) = http_request(&self.cfg, "GET", "/alerts", None)?;
        if code != 200 {
            return Err(format!("AI service returned {code}"));
        }
        serde_json::from_str(&text).map_err(|e| e.to_string())
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Fast-path requests whose model upgrade has not arrived yet: request_id -> (request, source, since).
type PendingUpgrades = HashMap<String, (AdvisoryRequest, FeedSource, Instant)>;

fn worker(cfg: AiClientConfig, rx: mpsc::Receiver<(AdvisoryRequest, FeedSource)>, state: SharedAi, health: SharedHealth, recorder: SharedRecorder) {
    let mut last_status = Instant::now() - cfg.status_every;
    let mut pending: PendingUpgrades = HashMap::new();
    loop {
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok((req, src)) => {
                let upgrade_pending = handle(&cfg, &req, src, &state, &health, &recorder);
                if upgrade_pending {
                    pending.insert(req.id.clone(), (req, src, Instant::now()));
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        poll_upgrades(&cfg, &state, &health, &recorder, &mut pending);
        if last_status.elapsed() >= cfg.status_every {
            last_status = Instant::now();
            poll_status(&cfg, &state, &health);
        }
    }
}

fn note_rejected(state: &SharedAi, health: &SharedHealth, why: String) {
    if let Ok(mut s) = state.lock() {
        s.rejected += 1;
        s.last_error = Some(format!("advisory rejected by host guardrails: {why}"));
    }
    if let Ok(mut h) = health.lock() {
        let rejected = state.lock().map(|s| s.rejected).unwrap_or(0);
        h.report(LayerId::Ai, "guardrails", Health::Degraded, format!("{rejected} advisories rejected by host guardrails"), now_ms());
    }
}

/// Journals and stores an accepted advisory. An "upgraded" fast-path advisory replaces the
/// initial one for the same request in place; anything else goes to the front of the list.
fn store_advisory(state: &SharedAi, recorder: &SharedRecorder, src: FeedSource, req: &AdvisoryRequest, adv: Advisory) {
    if let Ok(mut rec) = recorder.lock() {
        rec.record_advisory(now_ms(), src, req, &adv);
    }
    if let Ok(mut s) = state.lock() {
        let replaced = adv.stage == "upgraded" && s.advisories.iter_mut().find(|a| a.request_id == adv.request_id).map_or(false, |slot| {
            *slot = adv.clone();
            true
        });
        if !replaced {
            s.advisories.push_front(adv);
        }
        s.advisories.truncate(KEEP_ADVISORIES);
    }
}

/// Returns true when the stored advisory is a fast-path initial expecting a model upgrade.
fn handle(cfg: &AiClientConfig, req: &AdvisoryRequest, src: FeedSource, state: &SharedAi, health: &SharedHealth, recorder: &SharedRecorder) -> bool {
    let fail = |msg: String| {
        if let Ok(mut s) = state.lock() {
            s.failures += 1;
            s.last_error = Some(msg);
        }
    };
    let body = match serde_json::to_string(req) {
        Ok(b) => b,
        Err(e) => {
            fail(e.to_string());
            return false;
        }
    };
    let (code, text) = match http_request(cfg, "POST", "/advise", Some(&body)) {
        Ok(r) => r,
        Err(e) => {
            fail(e);
            return false;
        }
    };
    if code != 200 {
        fail(format!("service returned {code}"));
        return false;
    }
    let adv: Advisory = match serde_json::from_str(&text) {
        Ok(a) => a,
        Err(e) => {
            fail(format!("bad advisory JSON: {e}"));
            return false;
        }
    };
    let params = state.lock().ok().and_then(|s| s.status.as_ref().map(|st| st.model_params_b));
    if let Err(why) = check_advisory(&adv, req, params) {
        note_rejected(state, health, why);
        return false;
    }
    let upgrade_pending = adv.upgrade_pending;
    store_advisory(state, recorder, src, req, adv);
    if let Ok(mut h) = health.lock() {
        h.report(LayerId::Ai, "guardrails", Health::Ok, "host guardrails passed", now_ms());
    }
    upgrade_pending
}

/// Collects completed fast-path upgrades from the service and replaces their initials.
/// Upgrades for requests we no longer track (expired, or from before a restart) are dropped;
/// the initial advisory stays on screen either way.
fn poll_upgrades(cfg: &AiClientConfig, state: &SharedAi, health: &SharedHealth, recorder: &SharedRecorder, pending: &mut PendingUpgrades) {
    pending.retain(|_, (_, _, since)| since.elapsed() < Duration::from_secs(120));
    if pending.is_empty() {
        return;
    }
    let Ok((code, text)) = http_request(cfg, "GET", "/upgrades", None) else { return };
    if code != 200 {
        return;
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return };
    let Some(list) = v.get("upgrades").and_then(|u| u.as_array()) else { return };
    for item in list {
        let Ok(adv) = serde_json::from_value::<Advisory>(item.clone()) else { continue };
        let Some((req, src, _)) = pending.remove(&adv.request_id) else { continue };
        let params = state.lock().ok().and_then(|s| s.status.as_ref().map(|st| st.model_params_b));
        if let Err(why) = check_advisory(&adv, &req, params) {
            note_rejected(state, health, why);
            continue;
        }
        store_advisory(state, recorder, src, &req, adv);
        if let Ok(mut h) = health.lock() {
            h.report(LayerId::Ai, "guardrails", Health::Ok, "host guardrails passed", now_ms());
        }
    }
}

fn poll_status(cfg: &AiClientConfig, state: &SharedAi, health: &SharedHealth) {
    let t = now_ms();
    let res = http_request(cfg, "GET", "/status", None).and_then(|(c, b)| if c == 200 { serde_json::from_str::<AiServiceStatus>(&b).map_err(|e| e.to_string()) } else { Err(format!("status {c}")) });
    let (comps, status) = match res {
        Ok(st) => (super::ai::status_to_component_health(&st), Some(st)),
        Err(e) => (vec![("service", Health::Failed, format!("AI service not responding: {e}"))], None),
    };
    if let Ok(mut s) = state.lock() {
        s.status = status;
    }
    if let Ok(mut h) = health.lock() {
        for (id, hl, d) in comps {
            h.report(LayerId::Ai, id, hl, d, t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::ai::{AiMode, Citation, Evidence, Severity};
    use crate::models::*;
    use std::net::TcpListener;

    fn snap_with(alerts: Vec<STCAAlert>) -> EngineSnapshot {
        let mut s = (*crate::engine::SurveillanceEngine::new(crate::engine::EngineConfig::default()).tick(1_000)).clone();
        s.stca_alerts = alerts;
        s
    }
    fn alert(id: &str) -> STCAAlert {
        STCAAlert { id: id.into(), icao_a: "a".into(), callsign_a: "NGA1".into(), icao_b: "b".into(), callsign_b: "NGA2".into(), min_horizontal_nm: 2.1, min_vertical_ft: 300.0, time_to_closest_s: 95.0, triggered_ms: 6_000 }
    }
    fn req() -> AdvisoryRequest {
        AdvisoryRequest { id: "r1".into(), kind: SituationKind::Conflict, facts: [("min_horizontal_nm".to_string(), "2.1".to_string())].into(), max_tokens: 256, fast: false, subject: String::new() }
    }
    fn adv(rationale: &str, with_evidence: bool) -> Advisory {
        Advisory {
            id: "adv-r1".into(), request_id: "r1".into(), severity: Severity::Warning, headline: "Predicted loss of separation".into(),
            rationale: rationale.into(), suggested_actions: vec!["Consider checking the picture".into()],
            citations: vec![Citation { doc_id: "SYN-SEP".into(), passage_id: "1".into() }], confidence: 0.5, mode: AiMode::Extractive, model: "none".into(), generated_ms: 0, facts_only: false,
            evidence: if with_evidence { vec![Evidence { doc_id: "SYN-SEP".into(), passage_id: "1".into(), quote: "q".into(), version: "1".into(), authority: 3 }] } else { vec![] },
            stage: String::new(), upgrade_pending: false,
        }
    }

    #[test]
    fn alert_triggers_once_and_is_rate_limited() {
        let mut t = Triggers::default();
        assert_eq!(t.from_snapshot(&snap_with(vec![alert("A1")]), 1_000).len(), 1);
        assert_eq!(t.from_snapshot(&snap_with(vec![alert("A1")]), 2_000).len(), 0, "same alert not re-requested");
        let many: Vec<_> = (0..30).map(|i| alert(&format!("B{i}"))).collect();
        let got = t.from_snapshot(&snap_with(many), 3_000).len();
        assert_eq!(got, MAX_REQUESTS_PER_MIN - 1, "budget shared across triggers within a minute");
        assert!(t.rate_limited > 0);
        assert_eq!(t.from_snapshot(&snap_with(vec![alert("C1")]), 70_000).len(), 1, "window slides");
    }

    #[test]
    fn health_failures_map_to_kinds_and_ai_is_excluded() {
        let ev = |layer, comp: &str, to| HealthEvent { at_ms: 1, layer, component: Some(comp.into()), from: Health::Ok, to, detail: "x".into() };
        let mut t = Triggers::default();
        let r = t.from_health(&[ev(LayerId::RunwayDrone, "battery", Health::Failed), ev(LayerId::Platform, "gnss", Health::Failed),
            ev(LayerId::Intelligence, "chain", Health::Failed), ev(LayerId::Sky, "decoder", Health::Failed),
            ev(LayerId::Ai, "model", Health::Failed), ev(LayerId::Sky, "tracker", Health::Degraded)], 1_000);
        let kinds: Vec<_> = r.iter().map(|x| x.kind).collect();
        assert_eq!(kinds, vec![SituationKind::DroneFault, SituationKind::PositioningFault, SituationKind::IntegrityFailure, SituationKind::SystemFault]);
    }

    #[test]
    fn host_guardrails_reject_bad_advisories() {
        assert!(check_advisory(&adv("Horizontal separation 2.1 NM predicted.", true), &req(), None).is_ok());
        assert!(check_advisory(&adv("Invented 9.9 NM.", true), &req(), None).is_err(), "number not in facts");
        assert!(check_advisory(&adv("Fine.", false), &req(), None).is_err(), "citation without evidence");
        assert!(check_advisory(&adv("Aircraft is cleared to land.", true), &req(), None).is_err(), "clearance wording");
        let mut other = req();
        other.id = "r2".into();
        assert!(check_advisory(&adv("Fine.", true), &other, None).is_err(), "answers a different request");
        assert!(check_advisory(&adv("Fine.", true), &req(), Some(7.0)).is_err(), "model above 3B");
    }

    fn fake_server(responses: Vec<(u16, String)>) -> (SocketAddr, std::thread::JoinHandle<()>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let h = std::thread::spawn(move || {
            for (code, body) in responses {
                let (mut s, _) = l.accept().unwrap();
                let mut buf = [0u8; 8192];
                let _ = s.read(&mut buf);
                let _ = write!(s, "HTTP/1.0 {code} X\r\nContent-Length: {}\r\n\r\n{body}", body.len());
            }
        });
        (addr, h)
    }
    fn cfg(addr: SocketAddr) -> AiClientConfig {
        AiClientConfig { addr, token: Some("tok".into()), io_timeout: Duration::from_secs(2), status_every: Duration::from_secs(60) }
    }

    #[test]
    fn http_client_roundtrip_and_errors() {
        let (addr, h) = fake_server(vec![(200, "{\"ok\":1}".into()), (404, "{}".into())]);
        assert_eq!(http_request(&cfg(addr), "GET", "/status", None).unwrap(), (200, "{\"ok\":1}".to_string()));
        assert_eq!(http_request(&cfg(addr), "POST", "/x", Some("{}")).unwrap().0, 404);
        h.join().unwrap();
        let dead = SocketAddr::from(([127, 0, 0, 1], 1));
        assert!(http_request(&cfg(dead), "GET", "/status", None).is_err());
    }

    #[test]
    fn worker_stores_valid_and_drops_invalid_advisories() {
        let good = serde_json::to_string(&adv("Horizontal separation 2.1 NM predicted.", true)).unwrap();
        let bad = serde_json::to_string(&adv("Aircraft is cleared to land.", true)).unwrap();
        let (addr, h) = fake_server(vec![(200, good), (200, bad)]);
        let state: SharedAi = Arc::new(Mutex::new(AiState::default()));
        let health = crate::layers::bridge::new_shared_health();
        let dir = std::env::temp_dir().join(format!("ap-aiclient-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rec = crate::layers::bridge::new_shared_recorder(Some(dir.clone()));
        handle(&cfg(addr), &req(), FeedSource::Hardware, &state, &health, &rec);
        handle(&cfg(addr), &req(), FeedSource::Hardware, &state, &health, &rec);
        h.join().unwrap();
        let s = state.lock().unwrap();
        assert_eq!(s.advisories.len(), 1);
        assert_eq!(s.rejected, 1);
        drop(s);
        rec.lock().unwrap().flush();
        let recs = crate::layers::intelligence::journal::read_all(&dir).unwrap();
        assert_eq!(recs.iter().filter(|r| r.k == "advisory").count(), 1, "only the accepted advisory is journalled");
        assert_eq!(recs[0].s, "hw");
    }

    #[test]
    fn upgrade_replaces_initial_in_place() {
        let state: SharedAi = Arc::new(Mutex::new(AiState::default()));
        let health = crate::layers::bridge::new_shared_health();
        let rec = crate::layers::bridge::new_shared_recorder(None);
        let mut initial = adv("Horizontal separation 2.1 NM predicted.", true);
        initial.stage = "initial".into();
        initial.upgrade_pending = true;
        state.lock().unwrap().advisories.push_front(initial);
        let mut upgraded = adv("Consider reviewing the conflict picture; separation is 2.1 NM.", true);
        upgraded.mode = AiMode::Full;
        upgraded.stage = "upgraded".into();
        let body = json!({ "upgrades": [upgraded] }).to_string();
        let (addr, h) = fake_server(vec![(200, body)]);
        let mut pending: PendingUpgrades = HashMap::new();
        pending.insert("r1".into(), (req(), FeedSource::Hardware, Instant::now()));
        poll_upgrades(&cfg(addr), &state, &health, &rec, &mut pending);
        h.join().unwrap();
        let s = state.lock().unwrap();
        assert_eq!(s.advisories.len(), 1, "upgrade replaces, never duplicates");
        assert_eq!(s.advisories[0].stage, "upgraded");
        assert_eq!(s.advisories[0].mode, AiMode::Full);
        assert!(pending.is_empty());
    }

    #[test]
    fn service_down_is_counted_not_fatal() {
        let state: SharedAi = Arc::new(Mutex::new(AiState::default()));
        let health = crate::layers::bridge::new_shared_health();
        let rec = crate::layers::bridge::new_shared_recorder(None);
        let dead = SocketAddr::from(([127, 0, 0, 1], 1));
        handle(&cfg(dead), &req(), FeedSource::Hardware, &state, &health, &rec);
        assert_eq!(state.lock().unwrap().failures, 1);
        poll_status(&cfg(dead), &state, &health);
        let ai = health.lock().unwrap().evaluate(now_ms()).into_iter().find(|l| l.layer == LayerId::Ai).unwrap();
        assert_eq!(ai.components.iter().find(|c| c.id == "service").unwrap().health, Health::Failed);
    }
}
