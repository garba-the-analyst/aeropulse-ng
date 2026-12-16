//! Magnetometer calibration and tilt-compensated heading.
//!
//! Body frame: x forward, y right, z down (aerospace FRD). The accelerometer is
//! read as *specific force* (a level, stationary sensor reads about (0, 0, -1 g)).
//! A magnetometer inside a metal enclosure is distorted, so raw readings are
//! corrected with hard-iron offsets (a constant bias from magnetised parts) and
//! soft-iron per-axis scales (distortion from nearby iron) found by rotating
//! the sensor through all orientations.

use serde::{Deserialize, Serialize};

pub type V3 = [f64; 3];

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MagCalibration {
    pub offset: V3,
    pub scale: V3,
    /// Expected field magnitude after calibration (same unit as the readings); used for interference detection.
    pub field_magnitude: f64,
}

impl Default for MagCalibration {
    fn default() -> Self {
        Self { offset: [0.0; 3], scale: [1.0; 3], field_magnitude: 0.0 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalError {
    TooFewSamples,
    InsufficientRotation,
}

/// Min/max calibration. Needs samples spread over the whole sphere; refuses if any axis range is too small.
pub fn calibrate_min_max(samples: &[V3]) -> Result<MagCalibration, CalError> {
    if samples.len() < 100 {
        return Err(CalError::TooFewSamples);
    }
    let mut lo = [f64::MAX; 3];
    let mut hi = [f64::MIN; 3];
    for s in samples {
        for i in 0..3 {
            lo[i] = lo[i].min(s[i]);
            hi[i] = hi[i].max(s[i]);
        }
    }
    let radius: V3 = [(hi[0] - lo[0]) / 2.0, (hi[1] - lo[1]) / 2.0, (hi[2] - lo[2]) / 2.0];
    let avg = (radius[0] + radius[1] + radius[2]) / 3.0;
    if avg <= 0.0 || radius.iter().any(|r| *r < 0.5 * avg) {
        return Err(CalError::InsufficientRotation);
    }
    Ok(MagCalibration {
        offset: [(hi[0] + lo[0]) / 2.0, (hi[1] + lo[1]) / 2.0, (hi[2] + lo[2]) / 2.0],
        scale: [avg / radius[0], avg / radius[1], avg / radius[2]],
        field_magnitude: avg,
    })
}

pub fn apply(c: &MagCalibration, raw: V3) -> V3 {
    [(raw[0] - c.offset[0]) * c.scale[0], (raw[1] - c.offset[1]) * c.scale[1], (raw[2] - c.offset[2]) * c.scale[2]]
}

pub fn norm(v: V3) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Attitude {
    pub roll_deg: f64,
    pub pitch_deg: f64,
}

/// Roll and pitch from the accelerometer (valid while the sensor is not accelerating).
pub fn attitude_from_accel(accel: V3) -> Option<Attitude> {
    // gravity direction in the body frame points DOWN: g = -specific_force
    let g = [-accel[0], -accel[1], -accel[2]];
    if norm(g) < 1e-6 {
        return None;
    }
    let roll = g[1].atan2(g[2]);
    let pitch = (-g[0]).atan2((g[1] * g[1] + g[2] * g[2]).sqrt());
    Some(Attitude { roll_deg: roll.to_degrees(), pitch_deg: pitch.to_degrees() })
}

/// Magnetic heading (0..360, clockwise from MAGNETIC north) from a calibrated magnetometer reading and accelerometer.
pub fn heading_magnetic(mag_cal: V3, accel: V3) -> Option<f64> {
    let a = attitude_from_accel(accel)?;
    let (r, p) = (a.roll_deg.to_radians(), a.pitch_deg.to_radians());
    let (sr, cr, sp, cp) = (r.sin(), r.cos(), p.sin(), p.cos());
    let xh = mag_cal[0] * cp + mag_cal[1] * sr * sp + mag_cal[2] * cr * sp;
    let yh = mag_cal[1] * cr - mag_cal[2] * sr;
    if xh == 0.0 && yh == 0.0 {
        return None;
    }
    Some((-yh).atan2(xh).to_degrees().rem_euclid(360.0))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldQuality {
    Good,
    /// Magnitude differs from the calibrated expectation: nearby iron, a vehicle, power cables.
    Disturbed,
    Uncalibrated,
}

pub fn field_quality(cal: &MagCalibration, mag_cal: V3) -> FieldQuality {
    if cal.field_magnitude <= 0.0 {
        return FieldQuality::Uncalibrated;
    }
    let ratio = norm(mag_cal) / cal.field_magnitude;
    if (0.8..=1.2).contains(&ratio) { FieldQuality::Good } else { FieldQuality::Disturbed }
}

#[cfg(test)]
pub(crate) mod testutil {
    use super::V3;
    pub fn mat_vec(m: [[f64; 3]; 3], v: V3) -> V3 {
        [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
    }
    /// World (NED) → body for yaw/pitch/roll in degrees: body = Rx(-r) Ry(-p) Rz(-y) world.
    pub fn world_to_body(v: V3, yaw: f64, pitch: f64, roll: f64) -> V3 {
        let (y, p, r) = (yaw.to_radians(), pitch.to_radians(), roll.to_radians());
        let rz = [[y.cos(), y.sin(), 0.0], [-y.sin(), y.cos(), 0.0], [0.0, 0.0, 1.0]];
        let ry = [[p.cos(), 0.0, -p.sin()], [0.0, 1.0, 0.0], [p.sin(), 0.0, p.cos()]];
        let rx = [[1.0, 0.0, 0.0], [0.0, r.cos(), r.sin()], [0.0, -r.sin(), r.cos()]];
        mat_vec(rx, mat_vec(ry, mat_vec(rz, v)))
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::*;
    use super::*;

    // Nigeria-like field: ~33 µT total, inclination ≈ -4° (almost horizontal); use a generic 50 µT / 40° dip for a harder test.
    fn world_field() -> V3 {
        let (b, dip) = (50.0f64, 40.0f64.to_radians());
        [b * dip.cos(), 0.0, b * dip.sin()] // north, east, down
    }
    fn sensors(yaw: f64, pitch: f64, roll: f64) -> (V3, V3) {
        let mag = world_to_body(world_field(), yaw, pitch, roll);
        let g_body = world_to_body([0.0, 0.0, 9.81], yaw, pitch, roll);
        (mag, [-g_body[0], -g_body[1], -g_body[2]]) // specific force
    }

    #[test]
    fn level_headings_in_every_direction() {
        for h in [0.0, 45.0, 90.0, 135.0, 180.0, 225.0, 270.0, 315.0, 359.0] {
            let (m, a) = sensors(h, 0.0, 0.0);
            let got = heading_magnetic(m, a).unwrap();
            assert!(angle(got, h) < 1e-6, "h={h} got={got}");
        }
    }

    fn angle(a: f64, b: f64) -> f64 {
        let d = (a - b).rem_euclid(360.0);
        d.min(360.0 - d)
    }

    #[test]
    fn tilt_compensation_removes_pitch_and_roll_error() {
        for (h, p, r) in [(30.0, 15.0, -10.0), (200.0, -20.0, 25.0), (310.0, 35.0, 30.0), (90.0, 0.0, 40.0)] {
            let (m, a) = sensors(h, p, r);
            let got = heading_magnetic(m, a).unwrap();
            assert!(angle(got, h) < 1e-6, "h={h} p={p} r={r} got={got}");
            let att = attitude_from_accel(a).unwrap();
            assert!((att.pitch_deg - p).abs() < 1e-6 && (att.roll_deg - r).abs() < 1e-6);
        }
    }

    #[test]
    fn min_max_calibration_recovers_bias_and_scale_and_refuses_poor_data() {
        // distorted sphere: radius 50, offset (12,-7,20), axis scales 1.1 / 0.9 / 1.0
        let mut pts = Vec::new();
        for i in 0..24 {
            for j in 0..12 {
                let th = i as f64 / 24.0 * std::f64::consts::TAU;
                let ph = (j as f64 + 0.5) / 12.0 * std::f64::consts::PI;
                pts.push([12.0 + 55.0 * ph.sin() * th.cos(), -7.0 + 45.0 * ph.sin() * th.sin(), 20.0 + 50.0 * ph.cos()]);
            }
        }
        let c = calibrate_min_max(&pts).unwrap();
        assert!((c.offset[0] - 12.0).abs() < 1.0 && (c.offset[1] + 7.0).abs() < 1.0 && (c.offset[2] - 20.0).abs() < 1.0, "{c:?}");
        let fixed = apply(&c, pts[100]);
        assert!((norm(fixed) - c.field_magnitude).abs() < 2.5, "calibrated points sit on a sphere");
        assert_eq!(calibrate_min_max(&pts[..10]).unwrap_err(), CalError::TooFewSamples);
        let flat: Vec<V3> = (0..200).map(|i| { let t = i as f64 * 0.1; [50.0 * t.cos(), 50.0 * t.sin(), 0.3] }).collect();
        assert_eq!(calibrate_min_max(&flat).unwrap_err(), CalError::InsufficientRotation, "rotating only about one axis is not enough");
    }

    #[test]
    fn interference_is_detected_by_field_magnitude() {
        let cal = MagCalibration { offset: [0.0; 3], scale: [1.0; 3], field_magnitude: 50.0 };
        assert_eq!(field_quality(&cal, [50.0, 0.0, 0.0]), FieldQuality::Good);
        assert_eq!(field_quality(&cal, [90.0, 0.0, 0.0]), FieldQuality::Disturbed);
        assert_eq!(field_quality(&MagCalibration::default(), [1.0, 0.0, 0.0]), FieldQuality::Uncalibrated);
    }

    #[test]
    fn free_fall_has_no_attitude() {
        assert!(attitude_from_accel([0.0, 0.0, 0.0]).is_none());
    }
}
