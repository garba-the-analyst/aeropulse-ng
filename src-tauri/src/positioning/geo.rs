//! WGS-84 geodesy for station-relative aircraft geometry.
//!
//! Everything the operator sees as "where is that aircraft relative to us"
//! comes from here: range, true bearing, elevation angle and cardinal
//! direction, computed in the station's local East-North-Up (ENU) frame so
//! Earth curvature is handled exactly rather than approximated.

pub const WGS84_A: f64 = 6_378_137.0;
pub const WGS84_F: f64 = 1.0 / 298.257_223_563;
pub const WGS84_E2: f64 = WGS84_F * (2.0 - WGS84_F);
pub const FT_TO_M: f64 = 0.3048;
pub const M_TO_NM: f64 = 1.0 / 1852.0;

/// Geodetic position: latitude/longitude in degrees, height above the ellipsoid in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geodetic {
    pub lat_deg: f64,
    pub lon_deg: f64,
    pub h_m: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ecef {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

pub fn geodetic_to_ecef(g: Geodetic) -> Ecef {
    let (lat, lon) = (g.lat_deg.to_radians(), g.lon_deg.to_radians());
    let n = WGS84_A / (1.0 - WGS84_E2 * lat.sin().powi(2)).sqrt();
    Ecef {
        x: (n + g.h_m) * lat.cos() * lon.cos(),
        y: (n + g.h_m) * lat.cos() * lon.sin(),
        z: (n * (1.0 - WGS84_E2) + g.h_m) * lat.sin(),
    }
}

/// Iterative ECEF → geodetic (converges to < 1e-9 m in a few iterations).
pub fn ecef_to_geodetic(e: Ecef) -> Geodetic {
    let p = (e.x * e.x + e.y * e.y).sqrt();
    let lon = e.y.atan2(e.x);
    let mut lat = e.z.atan2(p * (1.0 - WGS84_E2));
    let mut h = 0.0;
    for _ in 0..8 {
        let n = WGS84_A / (1.0 - WGS84_E2 * lat.sin().powi(2)).sqrt();
        h = p / lat.cos() - n;
        lat = e.z.atan2(p * (1.0 - WGS84_E2 * n / (n + h)));
    }
    Geodetic { lat_deg: lat.to_degrees(), lon_deg: lon.to_degrees(), h_m: h }
}

/// East, North, Up offsets (metres) of `target` from `origin`.
pub fn enu(origin: Geodetic, target: Geodetic) -> (f64, f64, f64) {
    let (o, t) = (geodetic_to_ecef(origin), geodetic_to_ecef(target));
    let (dx, dy, dz) = (t.x - o.x, t.y - o.y, t.z - o.z);
    let (lat, lon) = (origin.lat_deg.to_radians(), origin.lon_deg.to_radians());
    let (sl, cl, so, co) = (lat.sin(), lat.cos(), lon.sin(), lon.cos());
    let e = -so * dx + co * dy;
    let n = -sl * co * dx - sl * so * dy + cl * dz;
    let u = cl * co * dx + cl * so * dy + sl * dz;
    (e, n, u)
}

/// Inverse of [`enu`].
pub fn enu_to_geodetic(origin: Geodetic, e: f64, n: f64, u: f64) -> Geodetic {
    let (lat, lon) = (origin.lat_deg.to_radians(), origin.lon_deg.to_radians());
    let (sl, cl, so, co) = (lat.sin(), lat.cos(), lon.sin(), lon.cos());
    let dx = -so * e - sl * co * n + cl * co * u;
    let dy = co * e - sl * so * n + cl * so * u;
    let dz = cl * n + sl * u;
    let o = geodetic_to_ecef(origin);
    ecef_to_geodetic(Ecef { x: o.x + dx, y: o.y + dy, z: o.z + dz })
}

/// How an aircraft looks from the station.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LookAngles {
    /// Straight-line distance, metres.
    pub slant_range_m: f64,
    /// Distance along the ground (horizontal in the local frame), metres.
    pub ground_range_m: f64,
    /// Bearing from TRUE north, degrees 0..360, clockwise.
    pub bearing_true_deg: f64,
    /// Angle above the local horizon, degrees (negative = below the station's horizon).
    pub elevation_deg: f64,
}

pub fn look_angles(station: Geodetic, aircraft: Geodetic) -> LookAngles {
    let (e, n, u) = enu(station, aircraft);
    let ground = (e * e + n * n).sqrt();
    LookAngles {
        slant_range_m: (ground * ground + u * u).sqrt(),
        ground_range_m: ground,
        bearing_true_deg: e.atan2(n).to_degrees().rem_euclid(360.0),
        elevation_deg: u.atan2(ground).to_degrees(),
    }
}

/// Signed difference `a - b` in degrees wrapped to (-180, 180].
pub fn angle_diff_deg(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(360.0);
    if d > 180.0 { d - 360.0 } else { d }
}

/// Bearing relative to the station's own heading: 0 = straight ahead, +90 = right.
pub fn relative_bearing_deg(bearing_true: f64, heading_true: f64) -> f64 {
    angle_diff_deg(bearing_true, heading_true)
}

const CARD16: [&str; 16] = ["N", "NNE", "NE", "ENE", "E", "ESE", "SE", "SSE", "S", "SSW", "SW", "WSW", "W", "WNW", "NW", "NNW"];
const CARD8: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];

/// Compass point for a bearing: 8-point or 16-point.
pub fn cardinal(bearing_deg: f64, sixteen: bool) -> &'static str {
    let b = bearing_deg.rem_euclid(360.0);
    if sixteen { CARD16[((b + 11.25) / 22.5) as usize % 16] } else { CARD8[((b + 22.5) / 45.0) as usize % 8] }
}

/// True ↔ magnetic. `declination_deg` is positive when magnetic north lies EAST of true north.
/// true = magnetic + declination.
pub fn magnetic_to_true(mag_deg: f64, declination_deg: f64) -> f64 {
    (mag_deg + declination_deg).rem_euclid(360.0)
}
pub fn true_to_magnetic(true_deg: f64, declination_deg: f64) -> f64 {
    (true_deg - declination_deg).rem_euclid(360.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABUJA: Geodetic = Geodetic { lat_deg: 9.0065, lon_deg: 7.2632, h_m: 340.0 };

    #[test]
    fn ecef_round_trip_is_sub_millimetre() {
        for g in [ABUJA, Geodetic { lat_deg: -33.9, lon_deg: 151.2, h_m: 11_000.0 }, Geodetic { lat_deg: 89.0, lon_deg: -170.0, h_m: 0.0 }] {
            let r = ecef_to_geodetic(geodetic_to_ecef(g));
            assert!((r.lat_deg - g.lat_deg).abs() < 1e-9 && (r.lon_deg - g.lon_deg).abs() < 1e-9 && (r.h_m - g.h_m).abs() < 1e-3, "{g:?} -> {r:?}");
        }
    }

    #[test]
    fn known_degree_lengths_at_9_degrees_north() {
        let east = look_angles(ABUJA, Geodetic { lon_deg: ABUJA.lon_deg + 0.1, ..ABUJA });
        let north = look_angles(ABUJA, Geodetic { lat_deg: ABUJA.lat_deg + 0.1, ..ABUJA });
        assert!((east.bearing_true_deg - 90.0).abs() < 0.01);
        assert!((north.bearing_true_deg).min(360.0 - north.bearing_true_deg) < 0.01);
        // 0.1 deg of longitude at 9 deg N ≈ 10.99 km; 0.1 deg of latitude ≈ 11.06 km
        assert!((east.ground_range_m - 10_990.0).abs() < 60.0, "{}", east.ground_range_m);
        assert!((north.ground_range_m - 11_060.0).abs() < 30.0, "{}", north.ground_range_m);
    }

    #[test]
    fn cardinal_directions_in_all_four_quadrants() {
        let at = |dlat: f64, dlon: f64| look_angles(ABUJA, Geodetic { lat_deg: ABUJA.lat_deg + dlat, lon_deg: ABUJA.lon_deg + dlon, h_m: ABUJA.h_m });
        assert_eq!(cardinal(at(0.2, 0.0).bearing_true_deg, false), "N");
        assert_eq!(cardinal(at(0.0, 0.2).bearing_true_deg, false), "E");
        assert_eq!(cardinal(at(-0.2, 0.0).bearing_true_deg, false), "S");
        assert_eq!(cardinal(at(0.0, -0.2).bearing_true_deg, false), "W");
        assert_eq!(cardinal(at(0.2, 0.2).bearing_true_deg, false), "NE");
        assert_eq!(cardinal(at(-0.2, -0.2).bearing_true_deg, false), "SW");
        assert_eq!(cardinal(22.0, true), "NNE");
        assert_eq!(cardinal(359.9, false), "N");
    }

    #[test]
    fn elevation_includes_earth_curvature() {
        // aircraft at 10 km height, about 100 km due north (0.9042 deg of latitude), station height 340 m
        let ac = Geodetic { lat_deg: ABUJA.lat_deg + 0.9042, lon_deg: ABUJA.lon_deg, h_m: 10_000.0 };
        let la = look_angles(ABUJA, ac);
        // flat-earth would give atan((10000-340)/100000) = 5.52 deg; curvature drops the aircraft ~0.78 km
        // relative to the local horizontal plane, giving about 5.07 deg
        assert!(la.elevation_deg > 4.95 && la.elevation_deg < 5.2, "{}", la.elevation_deg);
        assert!((la.ground_range_m - 100_000.0).abs() < 400.0);
        // beyond the radio horizon a low aircraft is below the station's horizon
        let low = Geodetic { lat_deg: ABUJA.lat_deg + 3.6, lon_deg: ABUJA.lon_deg, h_m: 500.0 };
        assert!(look_angles(ABUJA, low).elevation_deg < 0.0, "a 500 m aircraft 400 km away is below the horizon");
    }

    #[test]
    fn enu_round_trip() {
        let g = enu_to_geodetic(ABUJA, 1234.0, -5678.0, 900.0);
        let (e, n, u) = enu(ABUJA, g);
        assert!((e - 1234.0).abs() < 1e-3 && (n + 5678.0).abs() < 1e-3 && (u - 900.0).abs() < 1e-3);
    }

    #[test]
    fn angle_helpers_wrap_correctly() {
        assert_eq!(angle_diff_deg(10.0, 350.0), 20.0);
        assert_eq!(angle_diff_deg(350.0, 10.0), -20.0);
        assert_eq!(relative_bearing_deg(90.0, 45.0), 45.0);
        assert_eq!(relative_bearing_deg(0.0, 90.0), -90.0);
        // declination: magnetic north east of true (+) → true = magnetic + decl
        assert_eq!(magnetic_to_true(350.0, 15.0), 5.0);
        assert!((true_to_magnetic(5.0, 15.0) - 350.0).abs() < 1e-9);
    }
}
