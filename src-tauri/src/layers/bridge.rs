//! Glue between the live engine and the layer framework (pure logic, no Tauri).
//!
//! * [`Recorder`] turns engine snapshots into journal events: measured track samples (max one
//!   per aircraft per second, coasting/dead-reckoned positions are NOT recorded as observations),
//!   new conflict alerts, and feed-source switches. Every event carries the active feed's
//!   provenance. A write failure never reaches the radar loop: it is counted and surfaced as
//!   journal health instead.
//! * [`report_engine_health`] maps the snapshot onto Sky/Platform/Intelligence components.
//!   A non-hardware feed can never make the receiver look healthy.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::json;

use crate::hardware::source_manager::FeedSource;
use crate::layers::health::{register_default_inventory, Health, HealthRegistry, LayerId};
use crate::layers::intelligence::journal::{Event, EventKind, Journal, JournalConfig};
use crate::models::EngineSnapshot;

pub type SharedHealth = Arc<Mutex<HealthRegistry>>;
pub type SharedRecorder = Arc<Mutex<Recorder>>;

pub fn new_shared_health() -> SharedHealth {
    let mut r = HealthRegistry::new();
    register_default_inventory(&mut r);
    Arc::new(Mutex::new(r))
}

pub fn new_shared_recorder(dir: Option<PathBuf>) -> SharedRecorder {
    Arc::new(Mutex::new(Recorder::open(dir)))
}

/// Minimum spacing between recorded samples of one aircraft.
pub const TRACK_SAMPLE_MS: u64 = 1_000;
/// Samples older than this are predictions, not observations.
pub const MAX_OBSERVATION_AGE_S: f64 = 2.0;

pub struct Recorder {
    journal: Option<Journal>,
    dir: Option<PathBuf>,
    flushes: u64,
    open_error: Option<String>,
    last_sample: HashMap<String, u64>,
    seen_alerts: HashSet<String>,
    last_source: Option<FeedSource>,
    pub written: u64,
    pub failures: u64,
    last_error: Option<String>,
}

impl Recorder {
    /// `dir = None` disables recording (reported as Disabled, never as healthy).
    pub fn open(dir: Option<PathBuf>) -> Self {
        let keep_dir = dir.clone();
        let (journal, open_error) = match dir {
            None => (None, None),
            Some(d) => match Journal::open(JournalConfig::new(d)) {
                Ok(j) => (Some(j), None),
                Err(e) => (None, Some(format!("journal not opened: {e}"))),
            },
        };
        Self { journal, dir: keep_dir, flushes: 0, open_error, last_sample: HashMap::new(), seen_alerts: HashSet::new(), last_source: None, written: 0, failures: 0, last_error: None }
    }

    fn put(&mut self, ev: Event) {
        let Some(j) = self.journal.as_mut() else { return };
        match j.append(&ev) {
            Ok(_) => self.written += 1,
            Err(e) => {
                self.failures += 1;
                self.last_error = Some(e.to_string());
            }
        }
    }

    /// Records what is new in `snap`; returns the number of events written.
    pub fn record(&mut self, snap: &EngineSnapshot, source: FeedSource, now_ms: u64) -> usize {
        if self.journal.is_none() {
            return 0;
        }
        let before = self.written;
        if self.last_source != Some(source) {
            if let Some(prev) = self.last_source {
                self.put(Event::simple(now_ms, EventKind::System, FeedSource::Internal, json!({"event":"feed_switch","from":prev.code(),"to":source.code()})));
            }
            self.last_source = Some(source);
            self.last_sample.clear();
            self.seen_alerts.clear();
        }
        for t in &snap.tracks {
            if t.coasting || t.age_s > MAX_OBSERVATION_AGE_S {
                continue;
            }
            if let Some(&last) = self.last_sample.get(&t.icao24) {
                if now_ms.saturating_sub(last) < TRACK_SAMPLE_MS {
                    continue;
                }
            }
            self.last_sample.insert(t.icao24.clone(), now_ms);
            self.put(Event::track(t.last_update_ms.max(1), source, &t.icao24, &t.callsign, t.latitude, t.longitude, t.altitude_ft, t.ground_speed_kt, t.course_deg, &t.squawk));
        }
        for a in &snap.stca_alerts {
            if self.seen_alerts.insert(a.id.clone()) {
                self.put(Event::simple(
                    a.triggered_ms,
                    EventKind::Alert,
                    source,
                    json!({"type":"stca","id":a.id,"a":a.icao_a,"b":a.icao_b,"min_h_nm":a.min_horizontal_nm,"min_v_ft":a.min_vertical_ft,"tcpa_s":a.time_to_closest_s}),
                ));
            }
        }
        // Forget aircraft that left, so the map cannot grow without bound.
        if self.last_sample.len() > snap.tracks.len() * 2 + 64 {
            let live: HashSet<&str> = snap.tracks.iter().map(|t| t.icao24.as_str()).collect();
            self.last_sample.retain(|k, _| live.contains(k.as_str()));
        }
        (self.written - before) as usize
    }

    /// Journals an accepted advisory (what the AI said, on which facts, with which evidence ids).
    pub fn record_advisory(&mut self, now_ms: u64, source: FeedSource, req: &crate::layers::ai::AdvisoryRequest, adv: &crate::layers::ai::Advisory) {
        self.put(Event::simple(now_ms, EventKind::Advisory, source, json!({
            "request_id": req.id, "kind": req.kind, "subject": req.subject, "facts": req.facts,
            "advisory_id": adv.id, "severity": adv.severity, "headline": adv.headline, "rationale": adv.rationale,
            "actions": adv.suggested_actions, "citations": adv.citations, "confidence": adv.confidence,
            "mode": adv.mode, "model": adv.model, "facts_only": adv.facts_only,
            "stage": adv.stage, "upgrade_pending": adv.upgrade_pending,
        })));
    }

    /// Journals an operator action (acknowledgement, override, configuration change). Actor is mandatory.
    pub fn record_operator_action(&mut self, now_ms: u64, source: FeedSource, actor: &str, action: &str, detail: &str) -> Result<(), String> {
        if actor.trim().is_empty() || action.trim().is_empty() {
            return Err("actor and action are required".into());
        }
        if self.journal.is_none() {
            return Err("recording is disabled; the action was not logged".into());
        }
        let before = self.failures;
        self.put(Event::simple(now_ms, EventKind::OperatorAction, source, json!({
            "actor": actor.chars().take(64).collect::<String>(), "action": action.chars().take(64).collect::<String>(),
            "detail": detail.chars().take(300).collect::<String>(),
        })));
        if self.failures > before { Err("journal write failed; the action was not logged".into()) } else { Ok(()) }
    }

    /// Records a session/system event (session_start, session_stop, config_change ...).
    pub fn record_system_event(&mut self, now_ms: u64, source: FeedSource, event: &str, detail: &str) {
        self.put(Event::simple(now_ms, EventKind::System, source, json!({"event": event, "detail": detail.chars().take(200).collect::<String>()})));
    }

    /// Disk budget for sealed journal segments (oldest removed first; the chain stays verifiable).
    pub const DISK_BUDGET_BYTES: u64 = 2 * 1024 * 1024 * 1024;

    pub fn flush(&mut self) {
        self.flushes += 1;
        if self.flushes % 600 == 0 {
            if let Some(d) = &self.dir {
                let _ = crate::layers::intelligence::journal::prune_to_budget(d, Self::DISK_BUDGET_BYTES);
            }
        }
        if let Some(j) = self.journal.as_mut() {
            if let Err(e) = j.sync() {
                self.failures += 1;
                self.last_error = Some(e.to_string());
            }
        }
    }

    pub fn health(&self) -> (Health, String) {
        if let Some(e) = &self.open_error {
            return (Health::Failed, e.clone());
        }
        if self.journal.is_none() {
            return (Health::Disabled, "recording disabled (no journal directory configured)".into());
        }
        if self.failures > 0 {
            return (Health::Degraded, format!("{} write failures; last: {}", self.failures, self.last_error.clone().unwrap_or_default()));
        }
        (Health::Ok, format!("{} events written", self.written))
    }
}

/// Maps one engine snapshot onto the registry. Components nobody can observe stay unreported.
pub fn report_engine_health(reg: &mut HealthRegistry, snap: &EngineSnapshot, source: FeedSource, rec: &Recorder, now_ms: u64) {
    use LayerId::*;
    let st = &snap.status;
    let hw_online = st.hardware.iter().any(|h| h.online);
    let (feed_h, feed_d) = match source {
        FeedSource::Hardware if hw_online => (Health::Ok, "receiver online".to_string()),
        FeedSource::Hardware => (Health::Failed, "no receiver online".to_string()),
        other => (Health::Degraded, format!("non-operational feed active: {}", other.code())),
    };
    reg.report(Sky, "receiver_feed", feed_h, feed_d, now_ms);
    if source == FeedSource::Hardware {
        let mps: f64 = st.hardware.iter().map(|h| h.messages_per_second).sum();
        let (h, d) = if mps > 0.0 { (Health::Ok, format!("{mps:.0} msg/s")) } else { (Health::Degraded, "receiver online but no messages".into()) };
        reg.report(Sky, "decoder", h, d, now_ms);
    } else {
        reg.report(Sky, "decoder", Health::Disabled, "not used by the active feed", now_ms);
    }
    let (th, td) = if st.ekf_active { (Health::Ok, format!("{} tracks, {:.0} us/tick", st.tracks_total, st.ekf_latency_us)) } else { (Health::Failed, "tracker inactive".into()) };
    reg.report(Sky, "tracker", th, td.clone(), now_ms);
    reg.report(Sky, "stca", th, if st.ekf_active { format!("{} active pairs", st.stca_pairs_active) } else { td }, now_ms);
    reg.report(Sky, "sidecar", if st.sidecar_online { Health::Ok } else { Health::Degraded }, if st.sidecar_online { "online" } else { "offline (analytics/AWOS unavailable)" }, now_ms);
    reg.report(Sky, "display", Health::Ok, "snapshot published", now_ms);
    reg.set_metric(Sky, "tracker", "tracks", st.tracks_total as f64);
    reg.set_metric(Sky, "tracker", "latency_us", st.ekf_latency_us);

    let (jh, jd) = rec.health();
    reg.report(Intelligence, "journal", jh, jd, now_ms);
    reg.set_metric(Intelligence, "journal", "events_written", rec.written as f64);
    reg.set_metric(Intelligence, "journal", "write_failures", rec.failures as f64);

    reg.report(Platform, "feed_manager", Health::Ok, format!("active: {}", source.code()), now_ms);
    reg.report(Platform, "clock", Health::Ok, "system clock (not GNSS-disciplined)", now_ms);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::intelligence::journal::{read_all, verify_dir};
    use crate::models::*;

    fn tmp(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ap-bridge-{}-{}", std::process::id(), n));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn track(id: &str, coasting: bool, age: f64) -> Track {
        Track {
            icao24: id.into(), callsign: "T1".into(), class: TrackClass::Civil, alert: AlertState::None,
            latitude: 9.0, longitude: 7.0, altitude_ft: 3000.0, ground_speed_kt: 150.0, course_deg: 90.0,
            vertical_rate_fpm: 0.0, vertical_trend: VerticalTrend::Level, squawk: "1200".into(), on_ground: false,
            last_update_ms: 5_000, age_s: age, coasting, position_sigma_m: 20.0, leader_line: vec![],
            mode_s_capable: true, last_baro_altitude_ft: None,
        }
    }

    fn snap(tracks: Vec<Track>, alerts: Vec<STCAAlert>, hw_online: bool) -> EngineSnapshot {
        let mut s = (*crate::engine::SurveillanceEngine::new(crate::engine::EngineConfig::default()).tick(1_000)).clone();
        s.tracks = tracks;
        s.stca_alerts = alerts;
        s.status.hardware = vec![HardwareStatus { channel_id: "SDR-1".into(), role: "adsb".into(), serial_lock: "1".into(), frequency_hz: 1090000000, sample_rate_sps: 2400000, gain_db: 40.0, messages_per_second: if hw_online { 100.0 } else { 0.0 }, ppm_error: 0.0, online: hw_online, usb_port: None }];
        s.status.ekf_active = true;
        s
    }

    fn alert(id: &str) -> STCAAlert {
        STCAAlert { id: id.into(), icao_a: "a".into(), callsign_a: "A".into(), icao_b: "b".into(), callsign_b: "B".into(), min_horizontal_nm: 2.1, min_vertical_ft: 300.0, time_to_closest_s: 95.0, triggered_ms: 6_000 }
    }

    #[test]
    fn records_measured_tracks_throttled_and_skips_predictions() {
        let d = tmp("rec");
        let mut r = Recorder::open(Some(d.clone()));
        let s = snap(vec![track("aaa111", false, 0.2), track("bbb222", true, 0.2), track("ccc333", false, 9.0)], vec![], true);
        assert_eq!(r.record(&s, FeedSource::Hardware, 10_000), 1, "only the measured, fresh track");
        assert_eq!(r.record(&s, FeedSource::Hardware, 10_400), 0, "throttled to 1/s per aircraft");
        assert_eq!(r.record(&s, FeedSource::Hardware, 11_100), 1);
        r.flush();
        assert!(verify_dir(&d).unwrap().ok);
        assert!(read_all(&d).unwrap().iter().all(|x| x.s == "hw"));
    }

    #[test]
    fn alerts_recorded_once_and_source_switch_is_logged_with_provenance() {
        let d = tmp("alert");
        let mut r = Recorder::open(Some(d.clone()));
        let s = snap(vec![], vec![alert("A1")], true);
        assert_eq!(r.record(&s, FeedSource::Simulated, 1_000), 1);
        assert_eq!(r.record(&s, FeedSource::Simulated, 2_000), 0, "same alert not duplicated");
        r.record(&s, FeedSource::Hardware, 3_000);
        r.flush();
        let recs = read_all(&d).unwrap();
        assert_eq!(recs[0].s, "sim");
        assert!(recs.iter().any(|x| x.k == "sys" && x.d["event"] == "feed_switch"));
        assert_eq!(recs.last().unwrap().s, "hw", "alert re-recorded after a switch, tagged hardware");
    }

    #[test]
    fn disabled_or_broken_journal_never_looks_healthy() {
        assert_eq!(Recorder::open(None).health().0, Health::Disabled);
        let f = std::env::temp_dir().join(format!("ap-bridge-file-{}", std::process::id()));
        std::fs::write(&f, b"x").unwrap();
        assert_eq!(Recorder::open(Some(f.join("sub"))).health().0, Health::Failed);
    }

    #[test]
    fn operator_actions_require_actor_and_a_working_journal() {
        let d = tmp("op");
        let mut r = Recorder::open(Some(d.clone()));
        assert!(r.record_operator_action(1_000, FeedSource::Hardware, "", "alert_acknowledge", "k").is_err());
        assert!(r.record_operator_action(1_000, FeedSource::Hardware, "ATCO-1", "alert_acknowledge", "stca:1").is_ok());
        r.record_system_event(2_000, FeedSource::Internal, "session_start", "t");
        r.flush();
        let recs = read_all(&d).unwrap();
        assert_eq!(recs.iter().filter(|x| x.k == "op" && x.d["actor"] == "ATCO-1").count(), 1);
        assert!(recs.iter().any(|x| x.k == "sys" && x.d["event"] == "session_start"));
        assert!(verify_dir(&d).unwrap().ok);
        let mut off = Recorder::open(None);
        assert!(off.record_operator_action(1, FeedSource::Hardware, "a", "b", "c").is_err(), "an unloggable action must be reported, not silently accepted");
    }

    #[test]
    fn non_hardware_feed_cannot_make_receiver_healthy() {
        let mut reg = HealthRegistry::new();
        register_default_inventory(&mut reg);
        let r = Recorder::open(None);
        let s = snap(vec![], vec![], true);
        report_engine_health(&mut reg, &s, FeedSource::Simulated, &r, 1_000);
        let sky = reg.evaluate(1_100).into_iter().find(|l| l.layer == LayerId::Sky).unwrap();
        let feed = sky.components.iter().find(|c| c.id == "receiver_feed").unwrap();
        assert_eq!(feed.health, Health::Degraded);
        report_engine_health(&mut reg, &snap(vec![], vec![], false), FeedSource::Hardware, &r, 2_000);
        let sky = reg.evaluate(2_100).into_iter().find(|l| l.layer == LayerId::Sky).unwrap();
        assert_eq!(sky.components.iter().find(|c| c.id == "receiver_feed").unwrap().health, Health::Failed);
        assert_eq!(sky.state, Health::Failed, "critical receiver feed down fails the Sky layer");
    }
}
