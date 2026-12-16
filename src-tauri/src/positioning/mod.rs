//! Positioning: where AeroPulse-NG is, which way it faces, and where every
//! aircraft is relative to it.
//!
//! Hardware path: ESP32 sensor node (GNSS receiver + magnetometer/IMU, ideally
//! on a mast away from electronics) → framed serial link (`node_proto`) → Pi.
//! Software path: `nmea` + `compass` + `station` + `geo` turn that stream into a
//! trusted station state; with no node attached an operator can still enter a
//! surveyed position and an installation heading manually.
//!
//! Heading source priority (best accuracy first):
//! 1. `DualAntenna` — true heading (NMEA HDT) from a dual-antenna GNSS receiver (~0.5°, immune to magnetic disturbance);
//! 2. `Magnetometer` — tilt-compensated, calibrated, corrected by magnetic declination (typically 2–5°);
//! 3. `Manual` — installation heading entered by the operator (fixed antenna/screen orientation).
//! Stale or disturbed sources are skipped, and a disagreement between the
//! magnetometer and a dual-antenna heading is surfaced as a warning.
//!
//! Note on altitude: ADS-B altitude is *barometric* (pressure altitude), not
//! height above the ellipsoid. Elevation angles computed from it are
//! approximate; the geometry (bearing, ground range) is unaffected.

pub mod compass;
pub mod geo;
pub mod nmea;
pub mod link;
pub mod node_proto;
pub mod station;

use serde::{Deserialize, Serialize};

use crate::layers::health::Health;
use compass::{FieldQuality, MagCalibration};
use geo::{angle_diff_deg, cardinal, look_angles, magnetic_to_true, relative_bearing_deg, Geodetic, FT_TO_M, M_TO_NM};
use node_proto::NodeMsg;
use station::{AveragingConfig, PositionSource, StationAverager, StationPosition};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeadingSource {
    DualAntenna,
    Magnetometer,
    Manual,
    None,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Heading {
    pub true_deg: f64,
    pub magnetic_deg: Option<f64>,
    pub source: HeadingSource,
    pub accuracy_deg: f64,
    pub age_ms: u64,
}

/// What the operator sees about one aircraft, relative to the station.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AircraftView {
    pub bearing_true_deg: f64,
    pub bearing_magnetic_deg: Option<f64>,
    pub cardinal8: String,
    pub cardinal16: String,
    /// Relative to the station's facing direction (0 = straight ahead, +90 = right). `None` if heading unknown.
    pub relative_bearing_deg: Option<f64>,
    pub ground_range_km: f64,
    pub slant_range_km: f64,
    pub ground_range_nm: f64,
    pub elevation_deg: f64,
    /// False when the station position is only provisional or unknown: treat numbers as approximate.
    pub position_trusted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StationState {
    pub position: Option<StationPosition>,
    pub heading: Option<Heading>,
    pub declination_deg: Option<f64>,
    pub utc_unix_ms: Option<u64>,
    pub time_valid: bool,
    pub satellites: u8,
    pub hdop: Option<f64>,
    pub warnings: Vec<String>,
}

const GNSS_STALE_MS: u64 = 5_000;
const IMU_STALE_MS: u64 = 2_000;
const HDT_STALE_MS: u64 = 3_000;
const NODE_STALE_MS: u64 = 3_000;

#[derive(Clone, Copy)]
struct Stamped<T: Copy> {
    v: Option<T>,
    at: u64,
}
impl<T: Copy> Default for Stamped<T> {
    fn default() -> Self {
        Self { v: None, at: 0 }
    }
}
impl<T: Copy> Stamped<T> {
    fn set(&mut self, v: T, now: u64) {
        self.v = Some(v);
        self.at = now;
    }
    fn fresh(&self, now: u64, max_age: u64) -> Option<T> {
        self.v.filter(|_| now.saturating_sub(self.at) <= max_age)
    }
}

pub struct PositioningHub {
    avg: StationAverager,
    cal: MagCalibration,
    manual_heading: Option<f64>,
    manual_declination: Option<f64>,
    rx_declination: Stamped<f64>,
    gnss_quality: Stamped<(u8, u8, f64)>,
    utc: Stamped<u64>,
    imu_heading_mag: Stamped<f64>,
    imu_field: Stamped<FieldQuality>,
    hdt: Stamped<f64>,
    node_hb: Stamped<(bool, bool, bool)>,
    pub bad_sentences: u64,
}

impl PositioningHub {
    pub fn new() -> Self {
        Self {
            avg: StationAverager::new(AveragingConfig::default()),
            cal: MagCalibration::default(),
            manual_heading: None,
            manual_declination: None,
            rx_declination: Stamped::default(),
            gnss_quality: Stamped::default(),
            utc: Stamped::default(),
            imu_heading_mag: Stamped::default(),
            imu_field: Stamped::default(),
            hdt: Stamped::default(),
            node_hb: Stamped::default(),
            bad_sentences: 0,
        }
    }

    // ---- configuration (operator / installer) ----
    pub fn set_surveyed(&mut self, lat: f64, lon: f64, height_m: f64, accuracy_m: f64) {
        self.avg.set_surveyed(lat, lon, height_m, accuracy_m);
    }
    pub fn set_manual_heading(&mut self, true_deg: Option<f64>) {
        self.manual_heading = true_deg.map(|h| h.rem_euclid(360.0));
    }
    /// Magnetic declination for the site, degrees, positive east. Entered from a current WMM value for the site.
    pub fn set_declination(&mut self, deg: Option<f64>) {
        self.manual_declination = deg;
    }
    pub fn set_mag_calibration(&mut self, c: MagCalibration) {
        self.cal = c;
    }

    // ---- ingest ----
    pub fn ingest_nmea(&mut self, sentence: &str, now_ms: u64) {
        match nmea::parse(sentence) {
            Ok(nmea::Nmea::Gga { lat: Some(la), lon: Some(lo), quality, sats, hdop: Some(h), alt_msl_m, geoid_sep_m, .. }) => {
                self.gnss_quality.set((quality, sats, h), now_ms);
                let height = alt_msl_m.unwrap_or(0.0) + geoid_sep_m.unwrap_or(0.0);
                self.avg.add_fix(la, lo, height, h, sats, quality);
            }
            Ok(nmea::Nmea::Gga { quality, sats, hdop, .. }) => self.gnss_quality.set((quality, sats, hdop.unwrap_or(99.0)), now_ms),
            Ok(nmea::Nmea::Rmc { unix_ms: Some(t), valid: true, mag_var_deg, .. }) => {
                self.utc.set(t, now_ms);
                if let Some(v) = mag_var_deg {
                    self.rx_declination.set(v, now_ms);
                }
            }
            Ok(nmea::Nmea::Hdt { heading_true }) => self.hdt.set(heading_true.rem_euclid(360.0), now_ms),
            Ok(_) => {}
            Err(_) => self.bad_sentences += 1,
        }
    }

    pub fn ingest_imu(&mut self, accel_mg: [i16; 3], mag_cut: [i16; 3], now_ms: u64) {
        let accel = accel_mg.map(|v| v as f64 / 1000.0);
        let raw = mag_cut.map(|v| v as f64 / 100.0);
        let cal = compass::apply(&self.cal, raw);
        if let Some(h) = compass::heading_magnetic(cal, accel) {
            self.imu_heading_mag.set(h, now_ms);
            self.imu_field.set(compass::field_quality(&self.cal, cal), now_ms);
        }
    }

    pub fn ingest_node(&mut self, m: &NodeMsg, now_ms: u64) {
        match m {
            NodeMsg::Nmea(s) => self.ingest_nmea(s, now_ms),
            NodeMsg::Imu { accel_mg, mag_cut, .. } => self.ingest_imu(*accel_mg, *mag_cut, now_ms),
            NodeMsg::Heartbeat { gnss_ok, imu_ok, pps_seen, .. } => self.node_hb.set((*gnss_ok, *imu_ok, *pps_seen), now_ms),
            NodeMsg::Pps { .. } => {}
        }
    }

    fn declination(&self, now: u64) -> Option<f64> {
        self.manual_declination.or_else(|| self.rx_declination.fresh(now, 3_600_000))
    }

    pub fn heading(&self, now: u64) -> Option<Heading> {
        if let Some(h) = self.hdt.fresh(now, HDT_STALE_MS) {
            return Some(Heading { true_deg: h, magnetic_deg: self.declination(now).map(|d| geo::true_to_magnetic(h, d)), source: HeadingSource::DualAntenna, accuracy_deg: 0.5, age_ms: now - self.hdt.at });
        }
        if let (Some(m), Some(q), Some(decl)) = (self.imu_heading_mag.fresh(now, IMU_STALE_MS), self.imu_field.fresh(now, IMU_STALE_MS), self.declination(now)) {
            if q == FieldQuality::Good {
                return Some(Heading { true_deg: magnetic_to_true(m, decl), magnetic_deg: Some(m), source: HeadingSource::Magnetometer, accuracy_deg: 3.0, age_ms: now - self.imu_heading_mag.at });
            }
        }
        self.manual_heading.map(|h| Heading { true_deg: h, magnetic_deg: self.declination(now).map(|d| geo::true_to_magnetic(h, d)), source: HeadingSource::Manual, accuracy_deg: 5.0, age_ms: 0 })
    }

    pub fn snapshot(&self, now: u64) -> StationState {
        let mut warnings = Vec::new();
        let q = self.gnss_quality.fresh(now, GNSS_STALE_MS);
        let pos = self.avg.position();
        match pos.map(|p| p.source) {
            None | Some(PositionSource::None) => warnings.push("no station position: enter a surveyed position or wait for a GNSS fix".into()),
            Some(PositionSource::GnssProvisional) => warnings.push("station position still averaging; bearings and ranges are approximate".into()),
            _ => {}
        }
        if self.cal.field_magnitude <= 0.0 && self.imu_heading_mag.v.is_some() {
            warnings.push("compass not calibrated".into());
        }
        if self.imu_field.fresh(now, IMU_STALE_MS) == Some(FieldQuality::Disturbed) {
            warnings.push("magnetic interference detected; compass heading not used".into());
        }
        if let (Some(h), Some(m), Some(d)) = (self.hdt.fresh(now, HDT_STALE_MS), self.imu_heading_mag.fresh(now, IMU_STALE_MS), self.declination(now)) {
            if angle_diff_deg(magnetic_to_true(m, d), h).abs() > 10.0 {
                warnings.push("compass and GNSS heading disagree by more than 10 degrees: check calibration and declination".into());
            }
        }
        if self.manual_declination.is_none() && self.rx_declination.v.is_none() && self.imu_heading_mag.v.is_some() {
            warnings.push("magnetic declination not set: magnetometer heading unavailable".into());
        }
        StationState {
            position: pos,
            heading: self.heading(now),
            declination_deg: self.declination(now),
            utc_unix_ms: self.utc.fresh(now, 10_000).map(|t| t + (now - self.utc.at)),
            time_valid: self.utc.fresh(now, 10_000).is_some(),
            satellites: q.map(|x| x.1).unwrap_or(0),
            hdop: q.map(|x| x.2),
            warnings,
        }
    }

    /// Aircraft geometry from the station. `alt_ft` is barometric altitude (see module note).
    pub fn aircraft_view(&self, lat: f64, lon: f64, alt_ft: f64, now: u64) -> Option<AircraftView> {
        let p = self.avg.position()?;
        let la = look_angles(p.geodetic(), Geodetic { lat_deg: lat, lon_deg: lon, h_m: alt_ft * FT_TO_M });
        let decl = self.declination(now);
        let heading = self.heading(now);
        Some(AircraftView {
            bearing_true_deg: la.bearing_true_deg,
            bearing_magnetic_deg: decl.map(|d| geo::true_to_magnetic(la.bearing_true_deg, d)),
            cardinal8: cardinal(la.bearing_true_deg, false).into(),
            cardinal16: cardinal(la.bearing_true_deg, true).into(),
            relative_bearing_deg: heading.map(|h| relative_bearing_deg(la.bearing_true_deg, h.true_deg)),
            ground_range_km: la.ground_range_m / 1000.0,
            slant_range_km: la.slant_range_m / 1000.0,
            ground_range_nm: la.ground_range_m * M_TO_NM,
            elevation_deg: la.elevation_deg,
            position_trusted: matches!(p.source, PositionSource::Surveyed | PositionSource::GnssAveraged),
        })
    }

    /// Health for Platform components `gnss`, `compass`, `node`.
    pub fn health(&self, now: u64) -> Vec<(&'static str, Health, String)> {
        let q = self.gnss_quality.fresh(now, GNSS_STALE_MS);
        let gnss = match (q, self.avg.position().map(|p| p.source)) {
            (_, Some(PositionSource::Surveyed)) if q.is_none() => (Health::Degraded, "surveyed position in use; no live GNSS".to_string()),
            (None, _) => (Health::Failed, "no GNSS data".into()),
            (Some((qual, sats, hdop)), _) if qual == 0 => (Health::Failed, format!("no fix ({sats} satellites)")),
            (Some((_, sats, hdop)), Some(PositionSource::GnssProvisional)) => (Health::Degraded, format!("averaging position, {sats} sats, HDOP {hdop:.1}")),
            (Some((_, sats, hdop)), _) if hdop > 2.5 || sats < 6 => (Health::Degraded, format!("weak geometry: {sats} sats, HDOP {hdop:.1}")),
            (Some((_, sats, hdop)), _) => (Health::Ok, format!("{sats} sats, HDOP {hdop:.1}")),
        };
        let compass = match (self.heading(now).map(|h| h.source), self.imu_field.fresh(now, IMU_STALE_MS)) {
            (Some(HeadingSource::DualAntenna), _) => (Health::Ok, "dual-antenna GNSS heading".to_string()),
            (Some(HeadingSource::Magnetometer), _) => (Health::Ok, "magnetometer heading".into()),
            (Some(HeadingSource::Manual), _) => (Health::Degraded, "manual installation heading only".into()),
            (_, Some(FieldQuality::Disturbed)) => (Health::Degraded, "magnetic interference".into()),
            _ => (Health::Failed, "no heading source".into()),
        };
        let node = match self.node_hb.fresh(now, NODE_STALE_MS) {
            Some((g, i, _)) if g && i => (Health::Ok, "sensor node OK".to_string()),
            Some((g, i, _)) => (Health::Degraded, format!("sensor node: gnss={g} imu={i}")),
            None => (Health::Failed, "sensor node silent".into()),
        };
        vec![("gnss", gnss.0, gnss.1), ("compass", compass.0, compass.1), ("node", node.0, node.1)]
    }
}

impl Default for PositioningHub {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::compass::testutil::world_to_body;
    use super::*;

    fn gga(lat_m: f64, lon_m: f64, hdop: f64) -> String {
        // 9°00.39' N, 7°15.792' E plus small offsets
        nmea::frame(&format!("GNGGA,120000.00,{:09.4},N,{:010.4},E,1,12,{hdop},340.5,M,-32.1,M,,", 900.39 + lat_m, 715.792 + lon_m))
    }

    fn feed_gnss(h: &mut PositioningHub, n: u32, t0: u64) {
        for i in 0..n {
            let a = ((i * 7919) % 1000) as f64 / 1000.0 - 0.5;
            let b = ((i * 104729) % 1000) as f64 / 1000.0 - 0.5;
            h.ingest_nmea(&gga(a * 0.0003, b * 0.0003, 0.8), t0 + i as u64 * 1000);
        }
    }

    /// Magnetometer + accelerometer words for a given true heading and declination.
    fn imu_words(true_heading: f64, decl: f64) -> ([i16; 3], [i16; 3]) {
        let mag_heading = (true_heading - decl).rem_euclid(360.0);
        let dip = 10.0f64.to_radians();
        let field = [40.0 * dip.cos(), 0.0, 40.0 * dip.sin()];
        let m = world_to_body(field, mag_heading, 0.0, 0.0);
        let g = world_to_body([0.0, 0.0, 9.81], mag_heading, 0.0, 0.0);
        let acc = [(-g[0] / 9.81 * 1000.0) as i16, (-g[1] / 9.81 * 1000.0) as i16, (-g[2] / 9.81 * 1000.0) as i16];
        (acc, m.map(|v| (v * 100.0) as i16))
    }

    #[test]
    fn end_to_end_node_stream_gives_trusted_position_heading_and_aircraft_view() {
        let mut h = PositioningHub::new();
        h.set_declination(Some(-1.5));
        h.set_mag_calibration(MagCalibration { offset: [0.0; 3], scale: [1.0; 3], field_magnitude: 40.0 });
        feed_gnss(&mut h, 300, 0);
        let now = 300_000;
        let (acc, mag) = imu_words(30.0, -1.5);
        h.ingest_node(&NodeMsg::Imu { accel_mg: acc, mag_cut: mag, temp_cc: 3000 }, now);
        h.ingest_node(&NodeMsg::Heartbeat { node_id: 1, fw_version: 1, uptime_ms: 1, gnss_ok: true, imu_ok: true, pps_seen: true }, now);
        let st = h.snapshot(now);
        assert_eq!(st.position.unwrap().source, PositionSource::GnssAveraged);
        let hd = st.heading.unwrap();
        assert_eq!(hd.source, HeadingSource::Magnetometer);
        assert!((hd.true_deg - 30.0).abs() < 0.2, "{}", hd.true_deg);
        assert!(st.warnings.is_empty(), "{:?}", st.warnings);
        // aircraft due east of the station at the same latitude, 0.2 degrees away
        let p = st.position.unwrap();
        let v = h.aircraft_view(p.lat_deg, p.lon_deg + 0.2, 30_000.0, now).unwrap();
        assert!((v.bearing_true_deg - 90.0).abs() < 0.05);
        assert_eq!(v.cardinal8, "E");
        assert!((v.relative_bearing_deg.unwrap() - 60.0).abs() < 0.3, "station faces 30°, aircraft at 90°: 60° to the right");
        assert!((v.ground_range_km - 22.0).abs() < 0.3);
        assert!((v.bearing_magnetic_deg.unwrap() - 91.5).abs() < 0.05);
        assert!(v.position_trusted);
        assert!(h.health(now).iter().all(|(_, hl, _)| *hl == Health::Ok), "{:?}", h.health(now));
    }

    #[test]
    fn dual_antenna_heading_beats_the_magnetometer_and_disagreement_is_flagged() {
        let mut h = PositioningHub::new();
        h.set_declination(Some(0.0));
        h.set_mag_calibration(MagCalibration { offset: [0.0; 3], scale: [1.0; 3], field_magnitude: 40.0 });
        feed_gnss(&mut h, 5, 0);
        let (acc, mag) = imu_words(100.0, 0.0);
        h.ingest_imu(acc, mag, 10_000);
        h.ingest_nmea(&nmea::frame("GPHDT,130.0,T"), 10_000);
        let st = h.snapshot(10_500);
        assert_eq!(st.heading.unwrap().source, HeadingSource::DualAntenna);
        assert!((st.heading.unwrap().true_deg - 130.0).abs() < 1e-9);
        assert!(st.warnings.iter().any(|w| w.contains("disagree")));
    }

    #[test]
    fn magnetic_interference_falls_back_to_manual_heading_and_says_so() {
        let mut h = PositioningHub::new();
        h.set_declination(Some(0.0));
        h.set_manual_heading(Some(45.0));
        h.set_mag_calibration(MagCalibration { offset: [0.0; 3], scale: [1.0; 3], field_magnitude: 40.0 });
        let (acc, mag) = imu_words(100.0, 0.0);
        let strong = mag.map(|v| v.saturating_mul(3)); // a vehicle parked next to the mast
        h.ingest_imu(acc, strong, 1_000);
        let st = h.snapshot(1_200);
        assert_eq!(st.heading.unwrap().source, HeadingSource::Manual);
        assert!(st.warnings.iter().any(|w| w.contains("interference")));
        assert_eq!(h.health(1_200).iter().find(|x| x.0 == "compass").unwrap().1, Health::Degraded);
    }

    #[test]
    fn magnetometer_is_unusable_without_declination() {
        let mut h = PositioningHub::new();
        h.set_mag_calibration(MagCalibration { offset: [0.0; 3], scale: [1.0; 3], field_magnitude: 40.0 });
        let (acc, mag) = imu_words(100.0, 0.0);
        h.ingest_imu(acc, mag, 0);
        let st = h.snapshot(10);
        assert!(st.heading.is_none());
        assert!(st.warnings.iter().any(|w| w.contains("declination")));
    }

    #[test]
    fn surveyed_position_works_with_no_hardware_and_stale_gnss_degrades_health() {
        let mut h = PositioningHub::new();
        assert!(h.aircraft_view(9.0, 7.0, 1000.0, 0).is_none(), "no position, no geometry");
        h.set_surveyed(9.0065, 7.2632, 340.0, 0.5);
        let v = h.aircraft_view(9.1065, 7.2632, 5000.0, 0).unwrap();
        assert_eq!(v.cardinal8, "N");
        assert!(v.relative_bearing_deg.is_none(), "heading unknown");
        let g = h.health(0).into_iter().find(|x| x.0 == "gnss").unwrap();
        assert_eq!(g.1, Health::Degraded);
        assert_eq!(h.health(0).iter().find(|x| x.0 == "node").unwrap().1, Health::Failed);
    }

    #[test]
    fn utc_time_is_taken_from_valid_rmc_only() {
        let mut h = PositioningHub::new();
        h.ingest_nmea(&nmea::frame("GNRMC,120000.00,V,,,,,,,161226,,,N"), 0);
        assert!(!h.snapshot(10).time_valid);
        h.ingest_nmea(&nmea::frame("GNRMC,120000.00,A,0900.3900,N,00715.7920,E,0.0,0.0,161226,,,A"), 100);
        let st = h.snapshot(1_100);
        assert!(st.time_valid);
        assert_eq!(st.utc_unix_ms, Some(1_797_422_400_000 + 1_000));
        assert!(h.bad_sentences == 0);
        h.ingest_nmea("$GNGGA,garbage*00", 0);
        assert_eq!(h.bad_sentences, 1);
    }
}
