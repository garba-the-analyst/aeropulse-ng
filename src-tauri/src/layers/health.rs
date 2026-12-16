//! Layer and component health registry.
//!
//! Every layer (sky, runway drone, aircraft drone, AI, intelligence) and the
//! platform services (feeds, mesh) register their *components* here and report
//! status regularly. The registry:
//!
//! * turns silence into failure (a component that stops reporting within its
//!   heartbeat timeout becomes `Failed("heartbeat lost")` — a dead component
//!   can never look healthy because it simply stopped talking);
//! * rolls components up into a layer state with explicit, documented rules;
//! * emits state-change events (for the alert log and the intelligence journal);
//! * carries an integrity state per layer (model/knowledge/config verification).
//!
//! Safety rule: health is *informational for the operator*. A failed AI or
//! drone layer never blocks the sky layer; only the operator or the sky
//! layer's own components decide what the radar shows.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerId {
    /// Radar picture from receivers / feeds (the built layer).
    Sky,
    RunwayDrone,
    AircraftDrone,
    Ai,
    Intelligence,
    /// Cross-cutting services: feed manager, mesh, storage, clock.
    Platform,
}

impl LayerId {
    pub const ALL: [LayerId; 6] = [
        LayerId::Sky,
        LayerId::RunwayDrone,
        LayerId::AircraftDrone,
        LayerId::Ai,
        LayerId::Intelligence,
        LayerId::Platform,
    ];
    pub fn label(self) -> &'static str {
        match self {
            LayerId::Sky => "Sky",
            LayerId::RunwayDrone => "Runway drone",
            LayerId::AircraftDrone => "Aircraft drone",
            LayerId::Ai => "AI",
            LayerId::Intelligence => "Intelligence",
            LayerId::Platform => "Platform",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    /// Operating normally.
    Ok,
    /// Working with reduced capability (e.g. AI in extractive-only mode).
    Degraded,
    /// Not working; the layer's function is unavailable or unsafe to trust.
    Failed,
    /// Registered but has never reported.
    Unknown,
    /// Scaffolded but not yet implemented (shown honestly, never as OK).
    NotImplemented,
    /// Switched off by the operator or by configuration.
    Disabled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum IntegrityState {
    Unchecked,
    Verified { at_ms: u64 },
    Failed { reason: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComponentHealth {
    pub id: String,
    pub name: String,
    pub critical: bool,
    pub health: Health,
    pub detail: String,
    pub last_report_ms: Option<u64>,
    pub last_ok_ms: Option<u64>,
    pub metrics: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayerHealth {
    pub layer: LayerId,
    pub label: String,
    pub state: Health,
    pub summary: String,
    pub integrity: IntegrityState,
    pub components: Vec<ComponentHealth>,
    pub updated_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthEvent {
    pub at_ms: u64,
    pub layer: LayerId,
    /// `None` when the layer-level state changed.
    pub component: Option<String>,
    pub from: Health,
    pub to: Health,
    pub detail: String,
}

/// Static description of a component, given at registration.
#[derive(Debug, Clone)]
pub struct ComponentSpec {
    pub id: &'static str,
    pub name: &'static str,
    /// A failed critical component fails its layer; a non-critical one only degrades it.
    pub critical: bool,
    /// Silence longer than this marks the component failed. `0` disables the check.
    pub heartbeat_timeout_ms: u64,
    /// Initial state (use `NotImplemented` for scaffolds).
    pub initial: Health,
}

impl ComponentSpec {
    pub const fn new(id: &'static str, name: &'static str, critical: bool, heartbeat_timeout_ms: u64) -> Self {
        Self { id, name, critical, heartbeat_timeout_ms, initial: Health::Unknown }
    }
    pub const fn scaffold(id: &'static str, name: &'static str) -> Self {
        Self { id, name, critical: false, heartbeat_timeout_ms: 0, initial: Health::NotImplemented }
    }
}

struct Entry {
    spec: ComponentSpec,
    health: Health,
    detail: String,
    last_report_ms: Option<u64>,
    last_ok_ms: Option<u64>,
    metrics: BTreeMap<String, f64>,
    /// Effective state as last published (after heartbeat evaluation).
    published: Health,
}

#[derive(Default)]
pub struct HealthRegistry {
    entries: BTreeMap<(LayerId, &'static str), Entry>,
    integrity: BTreeMap<LayerId, IntegrityState>,
    layer_published: BTreeMap<LayerId, Health>,
    events: Vec<HealthEvent>,
}

impl HealthRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, layer: LayerId, spec: ComponentSpec) {
        let h = spec.initial;
        self.entries.insert(
            (layer, spec.id),
            Entry { health: h, detail: String::new(), last_report_ms: None, last_ok_ms: None, metrics: BTreeMap::new(), published: h, spec },
        );
    }

    /// Reports a component's current state. Unknown components are ignored
    /// (returns false) so a typo can never create a phantom "healthy" entry.
    pub fn report(&mut self, layer: LayerId, id: &str, health: Health, detail: impl Into<String>, now_ms: u64) -> bool {
        let Some(e) = self.entries.iter_mut().find(|((l, k), _)| *l == layer && *k == id).map(|(_, e)| e) else {
            return false;
        };
        e.health = health;
        e.detail = detail.into();
        e.last_report_ms = Some(now_ms);
        if health == Health::Ok {
            e.last_ok_ms = Some(now_ms);
        }
        true
    }

    pub fn set_metric(&mut self, layer: LayerId, id: &str, key: &str, value: f64) {
        if let Some(e) = self.entries.iter_mut().find(|((l, k), _)| *l == layer && *k == id).map(|(_, e)| e) {
            e.metrics.insert(key.to_string(), value);
        }
    }

    pub fn set_integrity(&mut self, layer: LayerId, state: IntegrityState) {
        self.integrity.insert(layer, state);
    }

    /// Effective health of one component after the heartbeat rule.
    fn effective(e: &Entry, now_ms: u64) -> (Health, String) {
        let t = e.spec.heartbeat_timeout_ms;
        match (e.health, e.last_report_ms) {
            (Health::NotImplemented, _) | (Health::Disabled, _) => (e.health, e.detail.clone()),
            (_, None) => (Health::Unknown, "never reported".into()),
            (h, Some(last)) => {
                if t > 0 && now_ms.saturating_sub(last) > t {
                    (Health::Failed, format!("heartbeat lost ({} ms silent)", now_ms - last))
                } else {
                    (h, e.detail.clone())
                }
            }
        }
    }

    /// Roll-up rules (documented, tested):
    /// 1. every component NotImplemented → layer NotImplemented;
    /// 2. every component Disabled → layer Disabled;
    /// 3. ignoring NotImplemented/Disabled components: any critical Failed → Failed;
    /// 4. any critical Unknown → Unknown (a layer is not OK until its critical parts have reported);
    /// 5. any non-critical Failed/Unknown or any Degraded → Degraded;
    /// 6. otherwise Ok. Layer integrity Failed forces at least Degraded.
    fn rollup(layer: LayerId, comps: &[(&Entry, Health)], integrity: &IntegrityState) -> (Health, String) {
        if comps.is_empty() {
            return (Health::Unknown, "no components registered".into());
        }
        if comps.iter().all(|(_, h)| *h == Health::NotImplemented) {
            return (Health::NotImplemented, format!("{} scaffold only", layer.label()));
        }
        if comps.iter().all(|(_, h)| *h == Health::Disabled) {
            return (Health::Disabled, "disabled".into());
        }
        let active: Vec<_> = comps.iter().filter(|(_, h)| !matches!(h, Health::NotImplemented | Health::Disabled)).collect();
        let name = |e: &Entry| e.spec.name.to_string();
        let mut state = Health::Ok;
        let mut why = String::from("all active components OK");
        if let Some((e, _)) = active.iter().find(|(e, h)| e.spec.critical && *h == Health::Failed) {
            state = Health::Failed;
            why = format!("critical component failed: {}", name(e));
        } else if let Some((e, _)) = active.iter().find(|(e, h)| e.spec.critical && *h == Health::Unknown) {
            state = Health::Unknown;
            why = format!("waiting for critical component: {}", name(e));
        } else if let Some((e, h)) = active.iter().find(|(_, h)| matches!(h, Health::Failed | Health::Unknown | Health::Degraded)) {
            state = Health::Degraded;
            why = format!("{} {:?}", name(e), h).to_lowercase();
        }
        if let IntegrityState::Failed { reason } = integrity {
            if state == Health::Ok || state == Health::Unknown {
                state = Health::Degraded;
            }
            why = format!("integrity check failed: {reason}");
        }
        (state, why)
    }

    /// Evaluates heartbeats and publishes state-change events.
    /// Call about once per second.
    pub fn evaluate(&mut self, now_ms: u64) -> Vec<LayerHealth> {
        let mut out = Vec::new();
        let mut new_events = Vec::new();
        for layer in LayerId::ALL {
            let integrity = self.integrity.get(&layer).cloned().unwrap_or(IntegrityState::Unchecked);
            let mut comps_eff: Vec<(&Entry, Health, String)> = Vec::new();
            for ((l, _), e) in self.entries.iter() {
                if *l == layer {
                    let (h, d) = Self::effective(e, now_ms);
                    comps_eff.push((e, h, d));
                }
            }
            if comps_eff.is_empty() {
                continue;
            }
            let pairs: Vec<(&Entry, Health)> = comps_eff.iter().map(|(e, h, _)| (*e, *h)).collect();
            let (state, summary) = Self::rollup(layer, &pairs, &integrity);
            let components: Vec<ComponentHealth> = comps_eff
                .iter()
                .map(|(e, h, d)| ComponentHealth {
                    id: e.spec.id.to_string(),
                    name: e.spec.name.to_string(),
                    critical: e.spec.critical,
                    health: *h,
                    detail: d.clone(),
                    last_report_ms: e.last_report_ms,
                    last_ok_ms: e.last_ok_ms,
                    metrics: e.metrics.clone(),
                })
                .collect();
            for (e, h, d) in &comps_eff {
                if e.published != *h {
                    new_events.push(HealthEvent { at_ms: now_ms, layer, component: Some(e.spec.id.to_string()), from: e.published, to: *h, detail: d.clone() });
                }
            }
            let prev = self.layer_published.get(&layer).copied();
            if let Some(p) = prev {
                if p != state {
                    new_events.push(HealthEvent { at_ms: now_ms, layer, component: None, from: p, to: state, detail: summary.clone() });
                }
            }
            self.layer_published.insert(layer, state);
            out.push(LayerHealth { layer, label: layer.label().into(), state, summary, integrity, components, updated_ms: now_ms });
        }
        // commit published states
        let snapshot: Vec<((LayerId, &'static str), Health)> = self
            .entries
            .iter()
            .map(|(k, e)| (*k, Self::effective(e, now_ms).0))
            .collect();
        for (k, h) in snapshot {
            if let Some(e) = self.entries.get_mut(&k) {
                e.published = h;
            }
        }
        self.events.extend(new_events);
        out
    }

    /// Takes accumulated state-change events (for alert log / journal).
    pub fn drain_events(&mut self) -> Vec<HealthEvent> {
        std::mem::take(&mut self.events)
    }
}

/// Registers the full component inventory for every layer. Components that are
/// scaffolds are registered as `NotImplemented` so the UI shows the truth.
pub fn register_default_inventory(r: &mut HealthRegistry) {
    use ComponentSpec as C;
    use LayerId::*;
    // --- Sky (built) ---
    r.register(Sky, C::new("receiver_feed", "Receiver / feed input", true, 5_000));
    r.register(Sky, C::new("decoder", "Mode S / ADS-B decoder", true, 5_000));
    r.register(Sky, C::new("tracker", "Kalman tracker + dead reckoning", true, 3_000));
    r.register(Sky, C::new("stca", "Conflict alerting (STCA)", true, 3_000));
    r.register(Sky, C::new("weather", "Weather fusion", false, 120_000));
    r.register(Sky, C::new("sidecar", "Python sidecar (AWOS, DuckDB)", false, 15_000));
    r.register(Sky, C::new("display", "Display / UI link", false, 5_000));
    // --- Runway drone (scaffold) ---
    r.register(RunwayDrone, C::scaffold("link", "Drone command/telemetry link"));
    r.register(RunwayDrone, C::scaffold("battery", "Battery and power"));
    r.register(RunwayDrone, C::scaffold("navigation", "Navigation / GNSS and geofence"));
    r.register(RunwayDrone, C::scaffold("camera", "Camera and payload"));
    r.register(RunwayDrone, C::scaffold("detector", "Hazard detector (FOD, animals, people)"));
    r.register(RunwayDrone, C::scaffold("clearance_logic", "Runway clearance state machine"));
    // --- Aircraft drone (scaffold) ---
    r.register(AircraftDrone, C::scaffold("link", "Drone command/telemetry link"));
    r.register(AircraftDrone, C::scaffold("battery", "Battery and power"));
    r.register(AircraftDrone, C::scaffold("navigation", "Navigation / proximity safety"));
    r.register(AircraftDrone, C::scaffold("camera", "Camera and payload"));
    r.register(AircraftDrone, C::scaffold("detector", "Surface-damage detector"));
    r.register(AircraftDrone, C::scaffold("inspection_logic", "Inspection state machine"));
    // --- AI ---
    r.register(Ai, C::new("service", "AI service process", false, 10_000));
    r.register(Ai, C::new("model", "Language model (<= 3B parameters)", false, 30_000));
    r.register(Ai, C::new("knowledge_base", "Knowledge base (RAG store)", false, 60_000));
    r.register(Ai, C::new("retrieval", "Retrieval quality self-test", false, 300_000));
    r.register(Ai, C::new("governor", "Resource governor", false, 10_000));
    r.register(Ai, C::new("guardrails", "Output guardrails", false, 60_000));
    // --- Intelligence ---
    r.register(Intelligence, C::new("journal", "Event journal writer", true, 10_000));
    r.register(Intelligence, C::new("chain", "Journal hash-chain verification", false, 3_600_000));
    r.register(Intelligence, C::new("storage", "Storage space and wear", true, 60_000));
    r.register(Intelligence, C::new("analytics", "Analytics store (DuckDB)", false, 60_000));
    r.register(Intelligence, C::new("export", "Dataset export", false, 0));
    // --- Platform ---
    r.register(Platform, C::new("feed_manager", "Feed source manager", true, 5_000));
    r.register(Platform, C::new("clock", "Time source", false, 60_000));
    r.register(Platform, C::new("gnss", "GNSS receiver / station position", false, 10_000));
    r.register(Platform, C::new("compass", "Compass / heading source", false, 10_000));
    r.register(Platform, C::new("node", "ESP32 sensor node link", false, 10_000));
    r.register(Platform, C::scaffold("mesh", "Airfield mesh link"));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reg() -> HealthRegistry {
        let mut r = HealthRegistry::new();
        r.register(LayerId::Sky, ComponentSpec::new("a", "A", true, 1000));
        r.register(LayerId::Sky, ComponentSpec::new("b", "B", false, 1000));
        r
    }
    fn state(r: &mut HealthRegistry, t: u64) -> Health {
        r.evaluate(t).into_iter().find(|l| l.layer == LayerId::Sky).unwrap().state
    }

    #[test]
    fn not_ok_until_critical_reports() {
        let mut r = reg();
        assert_eq!(state(&mut r, 0), Health::Unknown);
        r.report(LayerId::Sky, "b", Health::Ok, "", 10);
        assert_eq!(state(&mut r, 20), Health::Unknown, "critical part has not reported");
        r.report(LayerId::Sky, "a", Health::Ok, "", 30);
        assert_eq!(state(&mut r, 40), Health::Ok);
    }

    #[test]
    fn silence_becomes_failure_and_critical_failure_fails_layer() {
        let mut r = reg();
        r.report(LayerId::Sky, "a", Health::Ok, "", 0);
        r.report(LayerId::Sky, "b", Health::Ok, "", 0);
        assert_eq!(state(&mut r, 500), Health::Ok);
        r.report(LayerId::Sky, "b", Health::Ok, "", 1500);
        assert_eq!(state(&mut r, 1600), Health::Failed, "a is critical and silent for 1.6 s");
        let ev = r.drain_events();
        assert!(ev.iter().any(|e| e.component.as_deref() == Some("a") && e.to == Health::Failed));
        assert!(ev.iter().any(|e| e.component.is_none() && e.to == Health::Failed));
    }

    #[test]
    fn non_critical_failure_only_degrades_and_recovery_is_reported() {
        let mut r = reg();
        r.report(LayerId::Sky, "a", Health::Ok, "", 0);
        r.report(LayerId::Sky, "b", Health::Failed, "weather feed down", 0);
        assert_eq!(state(&mut r, 10), Health::Degraded);
        r.report(LayerId::Sky, "b", Health::Ok, "", 20);
        assert_eq!(state(&mut r, 30), Health::Ok);
        let ev = r.drain_events();
        assert!(ev.iter().any(|e| e.component.is_none() && e.from == Health::Degraded && e.to == Health::Ok));
    }

    #[test]
    fn scaffold_layers_never_look_ok() {
        let mut r = HealthRegistry::new();
        register_default_inventory(&mut r);
        let layers = r.evaluate(1000);
        let rd = layers.iter().find(|l| l.layer == LayerId::RunwayDrone).unwrap();
        assert_eq!(rd.state, Health::NotImplemented);
        assert!(rd.components.iter().all(|c| c.health == Health::NotImplemented));
    }

    #[test]
    fn integrity_failure_forces_degraded_and_unknown_components_are_ignored() {
        let mut r = reg();
        r.report(LayerId::Sky, "a", Health::Ok, "", 0);
        r.report(LayerId::Sky, "b", Health::Ok, "", 0);
        r.set_integrity(LayerId::Sky, IntegrityState::Failed { reason: "model hash mismatch".into() });
        let l = r.evaluate(10).into_iter().find(|l| l.layer == LayerId::Sky).unwrap();
        assert_eq!(l.state, Health::Degraded);
        assert!(l.summary.contains("model hash mismatch"));
        assert!(!r.report(LayerId::Sky, "typo", Health::Ok, "", 10));
    }

    #[test]
    fn inventory_covers_every_layer_with_components() {
        let mut r = HealthRegistry::new();
        register_default_inventory(&mut r);
        let layers = r.evaluate(0);
        for id in LayerId::ALL {
            let l = layers.iter().find(|l| l.layer == id).unwrap();
            assert!(!l.components.is_empty(), "{:?} has no components", id);
        }
    }
}
