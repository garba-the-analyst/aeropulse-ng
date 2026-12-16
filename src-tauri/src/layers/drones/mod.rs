//! Drone layers (scaffolding): runway sweep and aircraft inspection.
//!
//! STATUS: researched, awaiting implementation. What exists here is the
//! *decision logic and safety envelope* that the flight/vision code will plug
//! into later — state machines, human-confirmation rules, audit events and the
//! shared drone health model. There is no flight control, no radio link and no
//! computer vision in this module, and nothing here is shown to operators as
//! operational until the health registry reports the layer's components.
//!
//! Principles (apply to both drones):
//! * the system raises **flags**; a person decides (tower for runways,
//!   certified engineer for aircraft);
//! * a drone failure can never *remove* a restriction: when in doubt the
//!   state falls back to "unknown / not cleared";
//! * every transition is an auditable event.

pub mod aircraft;
pub mod runway;

use serde::{Deserialize, Serialize};

use crate::layers::health::Health;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlightMode {
    Disarmed,
    Armed,
    Takeoff,
    Mission,
    Hold,
    ReturnToHome,
    Landing,
    Failsafe,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DroneTelemetry {
    pub battery_pct: f32,
    /// 0 none, 2 = 2D, 3 = 3D, 4+ = RTK/DGPS.
    pub gnss_fix: u8,
    pub satellites: u8,
    pub lat: f64,
    pub lon: f64,
    pub alt_agl_m: f32,
    pub link_rssi_dbm: Option<f32>,
    /// Milliseconds since the last telemetry packet arrived.
    pub link_age_ms: u64,
    pub mode: FlightMode,
    pub inside_geofence: bool,
    pub camera_ok: bool,
    pub detector_ok: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct DroneThresholds {
    pub link_stale_ms: u64,
    pub battery_degraded_pct: f32,
    pub battery_failed_pct: f32,
    pub min_sats: u8,
}

impl Default for DroneThresholds {
    fn default() -> Self {
        Self { link_stale_ms: 3_000, battery_degraded_pct: 35.0, battery_failed_pct: 20.0, min_sats: 8 }
    }
}

/// Maps telemetry to the per-component health ids registered for both drone
/// layers: `link`, `battery`, `navigation`, `camera`, `detector`.
pub fn evaluate_telemetry(t: &DroneTelemetry, th: &DroneThresholds) -> Vec<(&'static str, Health, String)> {
    let link = if t.link_age_ms > th.link_stale_ms {
        (Health::Failed, format!("no telemetry for {} ms", t.link_age_ms))
    } else if t.link_rssi_dbm.map(|r| r < -95.0).unwrap_or(false) {
        (Health::Degraded, format!("weak link {:.0} dBm", t.link_rssi_dbm.unwrap_or(0.0)))
    } else {
        (Health::Ok, "link good".into())
    };
    let battery = if t.battery_pct <= th.battery_failed_pct {
        (Health::Failed, format!("battery {:.0}% \u{2013} return/land", t.battery_pct))
    } else if t.battery_pct <= th.battery_degraded_pct {
        (Health::Degraded, format!("battery {:.0}%", t.battery_pct))
    } else {
        (Health::Ok, format!("battery {:.0}%", t.battery_pct))
    };
    let nav = if !t.inside_geofence {
        (Health::Failed, "outside geofence".into())
    } else if t.gnss_fix < 3 {
        (Health::Failed, format!("GNSS fix {}", t.gnss_fix))
    } else if t.satellites < th.min_sats {
        (Health::Degraded, format!("{} satellites", t.satellites))
    } else {
        (Health::Ok, format!("3D fix, {} satellites", t.satellites))
    };
    vec![
        ("link", link.0, link.1),
        ("battery", battery.0, battery.1),
        ("navigation", nav.0, nav.1),
        ("camera", if t.camera_ok { Health::Ok } else { Health::Failed }, if t.camera_ok { "camera streaming".into() } else { "camera fault".into() }),
        ("detector", if t.detector_ok { Health::Ok } else { Health::Failed }, if t.detector_ok { "detector running".into() } else { "detector not running".into() }),
    ]
}

/// A mission may start only when every flight-critical component is OK.
pub fn preflight_ok(t: &DroneTelemetry, th: &DroneThresholds) -> Result<(), Vec<String>> {
    let bad: Vec<String> = evaluate_telemetry(t, th)
        .into_iter()
        .filter(|(_, h, _)| *h != Health::Ok)
        .map(|(id, _, d)| format!("{id}: {d}"))
        .collect();
    if bad.is_empty() { Ok(()) } else { Err(bad) }
}

#[cfg(test)]
pub(crate) fn good_telemetry() -> DroneTelemetry {
    DroneTelemetry { battery_pct: 80.0, gnss_fix: 3, satellites: 14, lat: 9.0, lon: 7.0, alt_agl_m: 20.0, link_rssi_dbm: Some(-70.0), link_age_ms: 100, mode: FlightMode::Mission, inside_geofence: true, camera_ok: true, detector_ok: true }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn healthy_drone_passes_preflight() {
        assert!(preflight_ok(&good_telemetry(), &DroneThresholds::default()).is_ok());
    }

    #[test]
    fn each_fault_maps_to_the_right_component() {
        let th = DroneThresholds::default();
        let find = |t: &DroneTelemetry, id: &str| evaluate_telemetry(t, &th).into_iter().find(|x| x.0 == id).unwrap().1;
        let mut t = good_telemetry();
        t.link_age_ms = 5_000;
        assert_eq!(find(&t, "link"), Health::Failed);
        t = good_telemetry();
        t.battery_pct = 30.0;
        assert_eq!(find(&t, "battery"), Health::Degraded);
        t.battery_pct = 15.0;
        assert_eq!(find(&t, "battery"), Health::Failed);
        t = good_telemetry();
        t.inside_geofence = false;
        assert_eq!(find(&t, "navigation"), Health::Failed);
        t = good_telemetry();
        t.gnss_fix = 2;
        assert_eq!(find(&t, "navigation"), Health::Failed);
        t = good_telemetry();
        t.detector_ok = false;
        assert_eq!(find(&t, "detector"), Health::Failed);
        assert!(preflight_ok(&t, &th).unwrap_err()[0].starts_with("detector"));
    }
}
