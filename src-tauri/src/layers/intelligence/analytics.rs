//! Traffic analytics computed straight from journal records.
//!
//! These are the numbers shown by the intelligence dashboard: busiest hour /
//! day / week, where aircraft first appear (entry sector) and which operators
//! (callsign prefix) fly most. Pure functions over records, so they are
//! testable and reproducible; the Python/DuckDB store computes the same
//! figures for long histories.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::journal::Record;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TrafficSummary {
    pub distinct_aircraft: usize,
    pub position_records: usize,
    /// Distinct aircraft per local hour-of-day (0..23).
    pub by_hour: BTreeMap<u32, usize>,
    /// Distinct aircraft per local calendar day `YYYY-MM-DD`.
    pub by_day: BTreeMap<String, usize>,
    /// Distinct aircraft per ISO-like week key `YYYY-Www` (Monday start).
    pub by_week: BTreeMap<String, usize>,
    /// First-seen compass sector (N, NE, ...) relative to the site.
    pub entry_sectors: BTreeMap<String, usize>,
    /// Operator prefix (first 3 letters of an alphabetic callsign).
    pub operators: BTreeMap<String, usize>,
    pub busiest_hour: Option<(u32, usize)>,
    pub busiest_day: Option<(String, usize)>,
    pub busiest_week: Option<(String, usize)>,
}

/// Days since 1970-01-01 -> (year, month, day), proleptic Gregorian (Howard Hinnant's algorithm).
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn local_days_hour(ts_ms: u64, tz_offset_min: i32) -> (i64, u32) {
    let secs = ts_ms as i64 / 1000 + tz_offset_min as i64 * 60;
    (secs.div_euclid(86_400), (secs.rem_euclid(86_400) / 3600) as u32)
}

fn week_key(days: i64) -> String {
    // 1970-01-01 was a Thursday. Monday-start weeks keyed by the Monday's date.
    let dow = (days + 3).rem_euclid(7); // 0 = Monday
    let monday = days - dow;
    let (y, m, d) = civil_from_days(monday);
    format!("wk-{y:04}-{m:02}-{d:02}")
}

pub fn sector(site_lat: f64, site_lon: f64, lat: f64, lon: f64) -> &'static str {
    let dy = lat - site_lat;
    let dx = (lon - site_lon) * site_lat.to_radians().cos();
    let brg = dx.atan2(dy).to_degrees().rem_euclid(360.0);
    const N: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
    N[(((brg + 22.5) / 45.0) as usize) % 8]
}

fn operator_prefix(cs: &str) -> Option<String> {
    let cs = cs.trim();
    let p: String = cs.chars().take(3).collect();
    if p.len() == 3 && p.chars().all(|c| c.is_ascii_alphabetic()) && cs.chars().nth(3).map(|c| c.is_ascii_digit()).unwrap_or(false) {
        Some(p.to_uppercase())
    } else {
        None
    }
}

/// `exclude_sources`: provenance codes to leave out (e.g. `["sim"]` so simulated
/// traffic never counts as real traffic).
pub fn summarize(records: &[Record], site: (f64, f64), tz_offset_min: i32, exclude_sources: &[&str]) -> TrafficSummary {
    let mut s = TrafficSummary::default();
    let mut all: BTreeSet<String> = BTreeSet::new();
    let mut hour: BTreeMap<u32, BTreeSet<String>> = BTreeMap::new();
    let mut day: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut week: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut first_seen: BTreeMap<String, (u64, f64, f64)> = BTreeMap::new();
    let mut op_of: BTreeMap<String, String> = BTreeMap::new();
    for r in records {
        if r.k != "track" || exclude_sources.contains(&r.s.as_str()) {
            continue;
        }
        let (Some(icao), Some(lat), Some(lon)) = (r.d["icao"].as_str(), r.d["lat"].as_f64(), r.d["lon"].as_f64()) else { continue };
        s.position_records += 1;
        all.insert(icao.to_string());
        let (days, h) = local_days_hour(r.t, tz_offset_min);
        hour.entry(h).or_default().insert(icao.to_string());
        let (y, m, d) = civil_from_days(days);
        day.entry(format!("{y:04}-{m:02}-{d:02}")).or_default().insert(icao.to_string());
        week.entry(week_key(days)).or_default().insert(icao.to_string());
        let e = first_seen.entry(icao.to_string()).or_insert((r.t, lat, lon));
        if r.t < e.0 {
            *e = (r.t, lat, lon);
        }
        if let Some(op) = r.d["cs"].as_str().and_then(operator_prefix) {
            op_of.insert(icao.to_string(), op);
        }
    }
    s.distinct_aircraft = all.len();
    s.by_hour = hour.into_iter().map(|(k, v)| (k, v.len())).collect();
    s.by_day = day.into_iter().map(|(k, v)| (k, v.len())).collect();
    s.by_week = week.into_iter().map(|(k, v)| (k, v.len())).collect();
    for (_, (_, lat, lon)) in first_seen {
        *s.entry_sectors.entry(sector(site.0, site.1, lat, lon).to_string()).or_default() += 1;
    }
    for (_, op) in op_of {
        *s.operators.entry(op).or_default() += 1;
    }
    s.busiest_hour = s.by_hour.iter().max_by_key(|(h, n)| (**n, std::cmp::Reverse(**h))).map(|(h, n)| (*h, *n));
    s.busiest_day = s.by_day.iter().max_by_key(|(d, n)| (**n, std::cmp::Reverse((*d).clone()))).map(|(d, n)| (d.clone(), *n));
    s.busiest_week = s.by_week.iter().max_by_key(|(d, n)| (**n, std::cmp::Reverse((*d).clone()))).map(|(d, n)| (d.clone(), *n));
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::source_manager::FeedSource;
    use crate::layers::intelligence::journal::{read_all, Event, Journal, JournalConfig};

    // 2026-12-14 (Monday) 00:00 UTC
    const MON: u64 = 1_797_206_400_000;

    #[test]
    fn civil_dates_and_week_keys() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(MON as i64 / 86_400_000), (2026, 12, 14));
        assert_eq!(week_key(MON as i64 / 86_400_000), "wk-2026-12-14");
        assert_eq!(week_key(MON as i64 / 86_400_000 + 6), "wk-2026-12-14");
        assert_eq!(week_key(MON as i64 / 86_400_000 + 7), "wk-2026-12-21");
    }

    #[test]
    fn compass_sectors() {
        assert_eq!(sector(9.0, 7.0, 10.0, 7.0), "N");
        assert_eq!(sector(9.0, 7.0, 9.0, 8.0), "E");
        assert_eq!(sector(9.0, 7.0, 8.0, 6.0), "SW");
    }

    #[test]
    fn busiest_periods_and_source_exclusion() {
        let d = std::env::temp_dir().join(format!("ap-an-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut j = Journal::open(JournalConfig::new(&d)).unwrap();
        // Lagos time (UTC+1): 08:00 local = 07:00 UTC. Three aircraft at 08h, one at 15h, on Monday; one on Tuesday.
        let hr = 3_600_000u64;
        for (i, icao) in ["a1", "a2", "a3"].iter().enumerate() {
            j.append(&Event::track(MON + 7 * hr + i as u64, FeedSource::Hardware, icao, &format!("NGA{}", 100 + i), 10.0, 7.0, 5000.0, 200.0, 180.0, "1200")).unwrap();
        }
        j.append(&Event::track(MON + 14 * hr, FeedSource::Hardware, "b1", "ABC12", 9.0, 8.0, 5000.0, 200.0, 180.0, "1200")).unwrap();
        j.append(&Event::track(MON + 24 * hr + 7 * hr, FeedSource::Hardware, "c1", "NGA777", 8.0, 7.0, 5000.0, 200.0, 180.0, "1200")).unwrap();
        // simulated traffic must be excludable
        for i in 0..20 {
            j.append(&Event::track(MON + 2 * hr + i, FeedSource::Simulated, &format!("sim{i}"), "SIM1", 9.0, 7.0, 0.0, 0.0, 0.0, "1200")).unwrap();
        }
        j.sync().unwrap();
        let recs = read_all(&d).unwrap();
        let real = summarize(&recs, (9.0, 7.0), 60, &["sim"]);
        assert_eq!(real.distinct_aircraft, 5);
        assert_eq!(real.busiest_hour, Some((8, 4)), "hour-of-day counts distinct aircraft across all days (3 Monday + 1 Tuesday)");
        assert_eq!(real.busiest_day, Some(("2026-12-14".into(), 4)));
        assert_eq!(real.busiest_week.as_ref().map(|x| x.1), Some(5));
        assert_eq!(real.entry_sectors.get("N"), Some(&3));
        assert_eq!(real.operators.get("NGA"), Some(&4));
        let with_sim = summarize(&recs, (9.0, 7.0), 60, &[]);
        assert_eq!(with_sim.distinct_aircraft, 25);
    }
}
