//! Station (AeroPulse-NG setup) position: surveyed, GNSS-averaged or manual.
//!
//! Aircraft geometry is only as good as the station position, so a single
//! noisy fix is never used. The station averages many good fixes until the
//! standard error of the mean is small, then *locks*. A surveyed position
//! (entered by the operator, e.g. from the aerodrome's ARP) always wins.

use serde::{Deserialize, Serialize};

use super::geo::{enu, enu_to_geodetic, Geodetic};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PositionSource {
    /// Entered by the operator from a survey / published reference point.
    Surveyed,
    /// Averaged from GNSS fixes and locked.
    GnssAveraged,
    /// Averaging in progress: best current estimate, not yet trusted.
    GnssProvisional,
    /// Nothing usable yet.
    None,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct StationPosition {
    pub lat_deg: f64,
    pub lon_deg: f64,
    /// Height above the WGS-84 ellipsoid, metres.
    pub height_m: f64,
    pub source: PositionSource,
    /// 1-sigma horizontal accuracy of the estimate (standard error for GNSS), metres.
    pub horizontal_accuracy_m: f64,
    pub fixes_used: u32,
}

impl StationPosition {
    pub fn geodetic(&self) -> Geodetic {
        Geodetic { lat_deg: self.lat_deg, lon_deg: self.lon_deg, h_m: self.height_m }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AveragingConfig {
    pub max_hdop: f64,
    pub min_sats: u8,
    pub min_fixes: u32,
    /// Lock when the standard error of the mean falls below this (metres).
    pub lock_accuracy_m: f64,
    /// Reject fixes further than this from the running mean once enough have been seen (metres).
    pub outlier_m: f64,
    /// Forget everything if the receiver moves more than this from the mean (the unit was carried elsewhere).
    pub moved_m: f64,
}

impl Default for AveragingConfig {
    fn default() -> Self {
        Self { max_hdop: 2.5, min_sats: 6, min_fixes: 120, lock_accuracy_m: 1.5, outlier_m: 15.0, moved_m: 500.0 }
    }
}

pub struct StationAverager {
    cfg: AveragingConfig,
    origin: Option<Geodetic>,
    n: u32,
    mean_e: f64,
    mean_n: f64,
    mean_u: f64,
    m2_e: f64,
    m2_n: f64,
    pub rejected: u32,
    locked: Option<StationPosition>,
    surveyed: Option<StationPosition>,
}

impl StationAverager {
    pub fn new(cfg: AveragingConfig) -> Self {
        Self { cfg, origin: None, n: 0, mean_e: 0.0, mean_n: 0.0, mean_u: 0.0, m2_e: 0.0, m2_n: 0.0, rejected: 0, locked: None, surveyed: None }
    }

    /// Operator-entered reference position. Overrides GNSS until cleared.
    pub fn set_surveyed(&mut self, lat_deg: f64, lon_deg: f64, height_m: f64, accuracy_m: f64) {
        self.surveyed = Some(StationPosition { lat_deg, lon_deg, height_m, source: PositionSource::Surveyed, horizontal_accuracy_m: accuracy_m, fixes_used: 0 });
    }
    pub fn clear_surveyed(&mut self) {
        self.surveyed = None;
    }

    pub fn reset(&mut self) {
        let (cfg, sv) = (self.cfg, self.surveyed);
        *self = Self::new(cfg);
        self.surveyed = sv;
    }

    /// Feed one fix. Returns true if it was used.
    pub fn add_fix(&mut self, lat: f64, lon: f64, height_m: f64, hdop: f64, sats: u8, quality: u8) -> bool {
        if quality == 0 || hdop > self.cfg.max_hdop || sats < self.cfg.min_sats || !lat.is_finite() || !lon.is_finite() {
            self.rejected += 1;
            return false;
        }
        let g = Geodetic { lat_deg: lat, lon_deg: lon, h_m: height_m };
        let origin = *self.origin.get_or_insert(g);
        let (e, n, u) = enu(origin, g);
        if self.n >= 20 {
            let (de, dn) = (e - self.mean_e, n - self.mean_n);
            let d = (de * de + dn * dn).sqrt();
            if d > self.cfg.moved_m {
                self.reset();
                return self.add_fix(lat, lon, height_m, hdop, sats, quality);
            }
            if d > self.cfg.outlier_m {
                self.rejected += 1;
                return false;
            }
        }
        self.n += 1;
        let k = self.n as f64;
        let (d_e, d_n) = (e - self.mean_e, n - self.mean_n);
        self.mean_e += d_e / k;
        self.mean_n += d_n / k;
        self.mean_u += (u - self.mean_u) / k;
        self.m2_e += d_e * (e - self.mean_e);
        self.m2_n += d_n * (n - self.mean_n);
        if self.locked.is_none() && self.n >= self.cfg.min_fixes && self.std_error_m() <= self.cfg.lock_accuracy_m {
            self.locked = Some(self.estimate(PositionSource::GnssAveraged));
        }
        true
    }

    /// Standard error of the mean (horizontal, metres). Infinite until two fixes exist.
    pub fn std_error_m(&self) -> f64 {
        if self.n < 2 {
            return f64::INFINITY;
        }
        let var = (self.m2_e + self.m2_n) / (self.n as f64 - 1.0);
        (var / self.n as f64).sqrt()
    }

    fn estimate(&self, source: PositionSource) -> StationPosition {
        let o = self.origin.unwrap_or(Geodetic { lat_deg: 0.0, lon_deg: 0.0, h_m: 0.0 });
        let g = enu_to_geodetic(o, self.mean_e, self.mean_n, self.mean_u);
        StationPosition { lat_deg: g.lat_deg, lon_deg: g.lon_deg, height_m: g.h_m, source, horizontal_accuracy_m: self.std_error_m(), fixes_used: self.n }
    }

    pub fn is_locked(&self) -> bool {
        self.locked.is_some() || self.surveyed.is_some()
    }

    /// Best available position: surveyed > locked GNSS > provisional GNSS.
    pub fn position(&self) -> Option<StationPosition> {
        if let Some(s) = self.surveyed {
            return Some(s);
        }
        if let Some(l) = self.locked {
            return Some(l);
        }
        if self.n > 0 { Some(self.estimate(PositionSource::GnssProvisional)) } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic pseudo-noise, ±~3 m horizontally.
    fn noisy(i: u32) -> (f64, f64) {
        let a = ((i * 7919) % 1000) as f64 / 1000.0 - 0.5;
        let b = ((i * 104729) % 1000) as f64 / 1000.0 - 0.5;
        (a * 6.0 / 111_000.0, b * 6.0 / 110_000.0)
    }

    #[test]
    fn averages_noisy_fixes_then_locks_near_the_truth() {
        let (tlat, tlon) = (9.0065, 7.2632);
        let mut s = StationAverager::new(AveragingConfig::default());
        for i in 0..400 {
            let (dl, dn) = noisy(i);
            s.add_fix(tlat + dl, tlon + dn, 340.0, 1.0, 10, 1);
            if i == 10 {
                assert_eq!(s.position().unwrap().source, PositionSource::GnssProvisional, "not trusted yet");
            }
        }
        let p = s.position().unwrap();
        assert_eq!(p.source, PositionSource::GnssAveraged);
        let err = super::super::geo::look_angles(Geodetic { lat_deg: tlat, lon_deg: tlon, h_m: 340.0 }, p.geodetic()).ground_range_m;
        assert!(err < 1.0, "averaged position within 1 m of truth, got {err}");
        assert!(p.horizontal_accuracy_m < 1.5);
    }

    #[test]
    fn bad_fixes_are_rejected() {
        let mut s = StationAverager::new(AveragingConfig::default());
        assert!(!s.add_fix(9.0, 7.0, 0.0, 1.0, 10, 0), "no fix");
        assert!(!s.add_fix(9.0, 7.0, 0.0, 5.0, 10, 1), "poor HDOP");
        assert!(!s.add_fix(9.0, 7.0, 0.0, 1.0, 3, 1), "too few satellites");
        assert!(!s.add_fix(f64::NAN, 7.0, 0.0, 1.0, 10, 1));
        assert!(s.position().is_none());
        assert_eq!(s.rejected, 4);
    }

    #[test]
    fn outlier_is_ignored_but_carrying_the_unit_elsewhere_restarts_averaging() {
        let mut s = StationAverager::new(AveragingConfig::default());
        for i in 0..50 { let (a, b) = noisy(i); s.add_fix(9.0 + a, 7.0 + b, 0.0, 1.0, 10, 1); }
        assert!(!s.add_fix(9.001, 7.0, 0.0, 1.0, 10, 1), "110 m jump rejected as outlier");
        assert!(s.add_fix(9.1, 7.0, 0.0, 1.0, 10, 1), "11 km move: treated as relocation and restarts");
        assert_eq!(s.position().unwrap().fixes_used, 1);
        assert_eq!(s.position().unwrap().source, PositionSource::GnssProvisional);
    }

    #[test]
    fn surveyed_position_overrides_gnss_and_survives_reset() {
        let mut s = StationAverager::new(AveragingConfig::default());
        s.add_fix(9.0, 7.0, 0.0, 1.0, 10, 1);
        s.set_surveyed(9.0065, 7.2632, 340.0, 0.5);
        assert_eq!(s.position().unwrap().source, PositionSource::Surveyed);
        s.reset();
        assert_eq!(s.position().unwrap().source, PositionSource::Surveyed);
        s.clear_surveyed();
        assert!(s.position().is_none());
    }
}
