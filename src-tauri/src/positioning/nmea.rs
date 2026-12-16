//! NMEA 0183 parsing for the GNSS receiver (and dual-antenna heading sentences).
//!
//! Handles GGA (position/quality/altitude), RMC (time/date/speed/course/validity),
//! GSA (fix type + DOP), and HDT (true heading from a dual-antenna receiver).
//! Every sentence is checksum-verified; talker IDs (GP, GN, GL, GA, GB) are accepted.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Nmea {
    Gga { utc_s: Option<f64>, lat: Option<f64>, lon: Option<f64>, quality: u8, sats: u8, hdop: Option<f64>, alt_msl_m: Option<f64>, geoid_sep_m: Option<f64> },
    Rmc { utc_s: Option<f64>, valid: bool, lat: Option<f64>, lon: Option<f64>, speed_kt: Option<f64>, course_true: Option<f64>, unix_ms: Option<u64>, mag_var_deg: Option<f64> },
    Gsa { fix_type: u8, pdop: Option<f64>, hdop: Option<f64>, vdop: Option<f64> },
    Hdt { heading_true: f64 },
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NmeaError {
    NoStart,
    NoChecksum,
    BadChecksum,
    Malformed(&'static str),
}

pub fn checksum(body: &str) -> u8 {
    body.bytes().fold(0u8, |a, b| a ^ b)
}

/// Wraps a body such as `GPGGA,...` into a full sentence (used by tests and the node simulator).
pub fn frame(body: &str) -> String {
    format!("${body}*{:02X}\r\n", checksum(body))
}

fn f(s: &str) -> Option<f64> {
    if s.is_empty() { None } else { s.parse().ok() }
}

/// `ddmm.mmmm` + hemisphere → signed degrees.
fn coord(v: &str, hemi: &str, deg_digits: usize) -> Option<f64> {
    if v.len() < deg_digits + 2 || !v.is_char_boundary(deg_digits) {
        return None;
    }
    let deg: f64 = v[..deg_digits].parse().ok()?;
    let min: f64 = v[deg_digits..].parse().ok()?;
    if min >= 60.0 {
        return None;
    }
    let d = deg + min / 60.0;
    match hemi {
        "N" | "E" => Some(d),
        "S" | "W" => Some(-d),
        _ => None,
    }
}

fn hhmmss(s: &str) -> Option<f64> {
    if s.len() < 6 { return None; }
    let (h, m, sec): (f64, f64, f64) = (s[0..2].parse().ok()?, s[2..4].parse().ok()?, s[4..].parse().ok()?);
    if h > 23.0 || m > 59.0 || sec >= 61.0 { return None; }
    Some(h * 3600.0 + m * 60.0 + sec)
}

/// Days since 1970-01-01 for a civil date (Howard Hinnant).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) as i64 + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn unix_ms(utc_s: f64, ddmmyy: &str) -> Option<u64> {
    if ddmmyy.len() != 6 { return None; }
    let d: u32 = ddmmyy[0..2].parse().ok()?;
    let m: u32 = ddmmyy[2..4].parse().ok()?;
    let y: i64 = 2000 + ddmmyy[4..6].parse::<i64>().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) { return None; }
    Some((days_from_civil(y, m, d) as f64 * 86_400_000.0 + utc_s * 1000.0) as u64)
}

pub fn parse(line: &str) -> Result<Nmea, NmeaError> {
    let line = line.trim();
    let start = line.find('$').ok_or(NmeaError::NoStart)?;
    let rest = &line[start + 1..];
    let star = rest.rfind('*').ok_or(NmeaError::NoChecksum)?;
    let (body, cs) = (&rest[..star], &rest[star + 1..]);
    let want = u8::from_str_radix(cs.get(..2).ok_or(NmeaError::NoChecksum)?, 16).map_err(|_| NmeaError::NoChecksum)?;
    if checksum(body) != want {
        return Err(NmeaError::BadChecksum);
    }
    let fields: Vec<&str> = body.split(',').collect();
    let id = fields[0];
    if id.len() < 5 { return Err(NmeaError::Malformed("sentence id")); }
    let kind = &id[id.len() - 3..];
    let g = |i: usize| fields.get(i).copied().unwrap_or("");
    Ok(match kind {
        "GGA" => Nmea::Gga {
            utc_s: hhmmss(g(1)),
            lat: coord(g(2), g(3), 2),
            lon: coord(g(4), g(5), 3),
            quality: g(6).parse().unwrap_or(0),
            sats: g(7).parse().unwrap_or(0),
            hdop: f(g(8)),
            alt_msl_m: f(g(9)),
            geoid_sep_m: f(g(11)),
        },
        "RMC" => {
            let utc = hhmmss(g(1));
            Nmea::Rmc {
                utc_s: utc,
                valid: g(2) == "A",
                lat: coord(g(3), g(4), 2),
                lon: coord(g(5), g(6), 3),
                speed_kt: f(g(7)),
                course_true: f(g(8)),
                unix_ms: utc.and_then(|u| unix_ms(u, g(9))),
                mag_var_deg: f(g(10)).map(|v| if g(11) == "W" { -v } else { v }),
            }
        }
        "GSA" => Nmea::Gsa { fix_type: g(2).parse().unwrap_or(1), pdop: f(g(15)), hdop: f(g(16)), vdop: f(g(17)) },
        "HDT" => Nmea::Hdt { heading_true: f(g(1)).ok_or(NmeaError::Malformed("heading"))? },
        _ => Nmea::Other(kind.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gga_parses_position_quality_and_altitude() {
        let s = frame("GNGGA,123519.00,0900.3900,N,00715.7920,E,1,12,0.8,340.5,M,-32.1,M,,");
        match parse(&s).unwrap() {
            Nmea::Gga { utc_s, lat, lon, quality, sats, hdop, alt_msl_m, geoid_sep_m } => {
                assert_eq!(utc_s, Some(12.0 * 3600.0 + 35.0 * 60.0 + 19.0));
                assert!((lat.unwrap() - 9.0065).abs() < 1e-6 && (lon.unwrap() - 7.2632).abs() < 1e-6);
                assert_eq!((quality, sats, hdop, alt_msl_m, geoid_sep_m), (1, 12, Some(0.8), Some(340.5), Some(-32.1)));
            }
            x => panic!("{x:?}"),
        }
    }

    #[test]
    fn southern_and_western_hemispheres_are_negative() {
        let s = frame("GPGGA,000000,3354.0000,S,15112.0000,W,1,8,1.0,10.0,M,0,M,,");
        if let Nmea::Gga { lat, lon, .. } = parse(&s).unwrap() {
            assert!(lat.unwrap() < 0.0 && lon.unwrap() < 0.0);
        } else { panic!() }
    }

    #[test]
    fn rmc_gives_unix_time_validity_and_course() {
        // 2026-12-16 12:00:00 UTC = 1_797_422_400 s
        let s = frame("GNRMC,120000.00,A,0900.3900,N,00715.7920,E,0.0,87.5,161226,1.2,W,A");
        if let Nmea::Rmc { valid, unix_ms, course_true, mag_var_deg, .. } = parse(&s).unwrap() {
            assert!(valid);
            assert_eq!(unix_ms, Some(1_797_422_400_000));
            assert_eq!(course_true, Some(87.5));
            assert_eq!(mag_var_deg, Some(-1.2), "W variation is negative");
        } else { panic!() }
        let void = frame("GNRMC,120000.00,V,,,,,,,161226,,,N");
        assert!(matches!(parse(&void).unwrap(), Nmea::Rmc { valid: false, lat: None, .. }));
    }

    #[test]
    fn gsa_hdt_and_unknown_sentences() {
        let g = frame("GNGSA,A,3,01,02,03,04,05,06,07,08,,,,,1.5,0.9,1.2");
        assert!(matches!(parse(&g).unwrap(), Nmea::Gsa { fix_type: 3, hdop: Some(h), .. } if (h - 0.9).abs() < 1e-9));
        assert_eq!(parse(&frame("GPHDT,274.07,T")).unwrap(), Nmea::Hdt { heading_true: 274.07 });
        assert!(matches!(parse(&frame("GPGSV,3,1,12")).unwrap(), Nmea::Other(_)));
    }

    #[test]
    fn corrupt_or_incomplete_sentences_are_rejected() {
        let good = frame("GNGGA,123519.00,0900.3900,N,00715.7920,E,1,12,0.8,340.5,M,-32.1,M,,");
        let bad = good.replace("340.5", "340.6");
        assert_eq!(parse(&bad).unwrap_err(), NmeaError::BadChecksum);
        assert_eq!(parse("GNGGA,1,2").unwrap_err(), NmeaError::NoStart);
        assert_eq!(parse("$GNGGA,1,2").unwrap_err(), NmeaError::NoChecksum);
        assert!(parse(&frame("GNGGA,123519,9999.0000,N,00715.7920,E,1,12,0.8,1,M,0,M,,")).map(|m| matches!(m, Nmea::Gga { lat: None, .. })).unwrap(), "minutes >= 60 rejected");
    }
}
