//! Feed source manager — the single authority on where traffic data comes from.
//!
//! Exactly **one** source is active at any time:
//!
//! | Source | Meaning | Label shown to operator |
//! |---|---|---|
//! | `Hardware` | real receivers (SDR) | none |
//! | `Simulated` | the built-in hard-coded traffic simulator | "SIMULATION" |
//! | `Osint` | online open-source ADS-B aggregators (test only) | "OSINT TEST FEED" |
//! | `Recorded` | external pre-recorded flight data files | "RECORDED DATA" |
//!
//! Separation guarantees (all unit-tested):
//! * switching source flushes every track and conflict from the engine, so data
//!   from one source can never linger under another source's label;
//! * data batches are admitted only if their provenance equals the active
//!   source *and* the switch epoch they were fetched under is still current, so a
//!   slow OSINT response arriving after the operator switched away is discarded;
//! * OSINT needs an explicit lab acknowledgement and an online-capable build;
//! * the Recorded source accepts only external files: anything exported by
//!   AeroPulse itself is refused, so own/simulated data cannot masquerade as
//!   third-party recordings (own archives are for simulation/training instead).

use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeedSource {
    Hardware,
    Simulated,
    Osint,
    Recorded,
    /// Not traffic: system, operator and layer events (used by the journal).
    Internal,
}

impl FeedSource {
    pub fn code(self) -> &'static str {
        match self {
            FeedSource::Hardware => "hw",
            FeedSource::Simulated => "sim",
            FeedSource::Osint => "osint",
            FeedSource::Recorded => "rec",
            FeedSource::Internal => "int",
        }
    }
    pub fn from_code(c: &str) -> Option<Self> {
        Some(match c {
            "hw" => FeedSource::Hardware,
            "sim" => FeedSource::Simulated,
            "osint" => FeedSource::Osint,
            "rec" => FeedSource::Recorded,
            "int" => FeedSource::Internal,
            _ => return None,
        })
    }
    /// Text the UI must show permanently while this source is active.
    pub fn banner(self) -> Option<&'static str> {
        match self {
            FeedSource::Hardware | FeedSource::Internal => None,
            FeedSource::Simulated => Some("SIMULATION \u{2013} NOT REAL TRAFFIC"),
            FeedSource::Osint => Some("OSINT TEST FEED \u{2013} ONLINE, NOT FOR OPERATIONAL USE"),
            FeedSource::Recorded => Some("RECORDED DATA \u{2013} NOT LIVE"),
        }
    }
    /// True if data from this source may be used as evidence of real traffic.
    pub fn is_live_observation(self) -> bool {
        matches!(self, FeedSource::Hardware)
    }
}

/// What the host knows when a switch is requested.
#[derive(Debug, Clone, Copy, Default)]
pub struct SwitchContext {
    /// A receiver is present and healthy.
    pub hardware_available: bool,
    /// Build has the `osint-live` feature compiled in.
    pub osint_compiled: bool,
    /// Operator acknowledged that OSINT is online, test-only and not air-gapped.
    pub osint_lab_ack: bool,
    /// An external recording is loaded and valid.
    pub recorded_loaded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchError {
    NoReceiver,
    OsintNotCompiled,
    OsintNeedsAck,
    NoRecordingLoaded,
}

impl std::fmt::Display for SwitchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            SwitchError::NoReceiver => "no healthy receiver detected; connect an SDR or choose another source",
            SwitchError::OsintNotCompiled => "this build is air-gapped (no OSINT support). Use a build with the `osint-live` feature for testing",
            SwitchError::OsintNeedsAck => "OSINT is online and for testing only; acknowledge the lab-use notice to enable it",
            SwitchError::NoRecordingLoaded => "load an external recording first",
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SourceStats {
    pub admitted_batches: u64,
    pub admitted_samples: u64,
    /// Batches refused because their provenance or epoch did not match. Should stay near zero;
    /// non-zero is normal only right after a switch (late data).
    pub rejected_batches: u64,
    pub rejected_samples: u64,
}

#[derive(Debug)]
pub struct SourceManager {
    active: FeedSource,
    epoch: u64,
    stats: SourceStats,
}

impl Default for SourceManager {
    fn default() -> Self {
        // Prototype default is the labelled simulator until hardware is present.
        Self { active: FeedSource::Simulated, epoch: 1, stats: SourceStats::default() }
    }
}

/// Result of a successful switch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switched {
    pub from: FeedSource,
    pub to: FeedSource,
    pub epoch: u64,
    /// Host must clear all tracks/alerts from the engine.
    pub flush_engine: bool,
}

impl SourceManager {
    pub fn active(&self) -> FeedSource {
        self.active
    }
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn stats(&self) -> &SourceStats {
        &self.stats
    }

    pub fn switch(&mut self, to: FeedSource, ctx: SwitchContext) -> Result<Switched, SwitchError> {
        match to {
            FeedSource::Hardware if !ctx.hardware_available => return Err(SwitchError::NoReceiver),
            FeedSource::Osint if !ctx.osint_compiled => return Err(SwitchError::OsintNotCompiled),
            FeedSource::Osint if !ctx.osint_lab_ack => return Err(SwitchError::OsintNeedsAck),
            FeedSource::Recorded if !ctx.recorded_loaded => return Err(SwitchError::NoRecordingLoaded),
            _ => {}
        }
        let from = self.active;
        if from == to {
            return Ok(Switched { from, to, epoch: self.epoch, flush_engine: false });
        }
        self.active = to;
        self.epoch += 1;
        Ok(Switched { from, to, epoch: self.epoch, flush_engine: true })
    }

    /// Gate for a batch of `n` samples produced by `source` under `epoch`
    /// (`epoch` = the value of `self.epoch()` when the producer started its work).
    pub fn admit(&mut self, source: FeedSource, epoch: u64, n: usize) -> bool {
        if source == self.active && epoch == self.epoch {
            self.stats.admitted_batches += 1;
            self.stats.admitted_samples += n as u64;
            true
        } else {
            self.stats.rejected_batches += 1;
            self.stats.rejected_samples += n as u64;
            false
        }
    }

    /// Hardware source stopped delivering (e.g. unplugged) — falls back to nothing, never to another source silently.
    pub fn banner(&self) -> Option<&'static str> {
        self.active.banner()
    }
}

pub type SharedSourceManager = Arc<Mutex<SourceManager>>;

pub fn new_shared() -> SharedSourceManager {
    Arc::new(Mutex::new(SourceManager::default()))
}

pub fn lock(m: &SharedSourceManager) -> MutexGuard<'_, SourceManager> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Marker key embedded in files AeroPulse exports. Recorded-feed loading refuses them.
pub const EXPORT_MARKER_KEY: &str = "aeropulse_export";

/// Returns `Err` if the text of a candidate recording declares AeroPulse origin.
/// Checked on the first few KB (header) of JSON/NDJSON/CSV files.
pub fn refuse_own_export(head: &str) -> Result<(), String> {
    if head.contains(EXPORT_MARKER_KEY) || head.contains("AeroPulse-NG simulator") {
        return Err("this file was produced by AeroPulse-NG itself; the Recorded source accepts only external recordings (use the simulation/training replay for own archives)".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> SwitchContext {
        SwitchContext { hardware_available: true, osint_compiled: true, osint_lab_ack: true, recorded_loaded: true }
    }

    #[test]
    fn default_is_labelled_simulation_and_switch_bumps_epoch_and_flushes() {
        let mut m = SourceManager::default();
        assert_eq!(m.active(), FeedSource::Simulated);
        assert!(m.banner().unwrap().contains("SIMULATION"));
        let e0 = m.epoch();
        let s = m.switch(FeedSource::Recorded, ctx()).unwrap();
        assert!(s.flush_engine && s.epoch == e0 + 1 && s.from == FeedSource::Simulated);
        let same = m.switch(FeedSource::Recorded, ctx()).unwrap();
        assert!(!same.flush_engine && same.epoch == s.epoch, "no-op switch must not flush");
    }

    #[test]
    fn each_source_has_its_precondition() {
        let mut m = SourceManager::default();
        let mut c = SwitchContext::default();
        assert_eq!(m.switch(FeedSource::Hardware, c).unwrap_err(), SwitchError::NoReceiver);
        assert_eq!(m.switch(FeedSource::Recorded, c).unwrap_err(), SwitchError::NoRecordingLoaded);
        assert_eq!(m.switch(FeedSource::Osint, c).unwrap_err(), SwitchError::OsintNotCompiled);
        c.osint_compiled = true;
        assert_eq!(m.switch(FeedSource::Osint, c).unwrap_err(), SwitchError::OsintNeedsAck);
        c.osint_lab_ack = true;
        assert!(m.switch(FeedSource::Osint, c).is_ok());
        assert_eq!(m.active(), FeedSource::Osint, "failed switches must not change the source");
    }

    #[test]
    fn failed_switch_leaves_state_untouched() {
        let mut m = SourceManager::default();
        let e = m.epoch();
        let _ = m.switch(FeedSource::Osint, SwitchContext::default());
        assert_eq!((m.active(), m.epoch()), (FeedSource::Simulated, e));
    }

    #[test]
    fn late_osint_batch_after_switch_is_discarded() {
        let mut m = SourceManager::default();
        m.switch(FeedSource::Osint, ctx()).unwrap();
        let fetch_epoch = m.epoch(); // poller starts a request now
        assert!(m.admit(FeedSource::Osint, fetch_epoch, 40));
        m.switch(FeedSource::Recorded, ctx()).unwrap(); // operator moves on
        assert!(!m.admit(FeedSource::Osint, fetch_epoch, 40), "late OSINT data must never reach the picture");
        assert!(m.admit(FeedSource::Recorded, m.epoch(), 5));
        assert!(!m.admit(FeedSource::Simulated, m.epoch(), 5), "wrong provenance refused");
        let s = m.stats();
        assert_eq!((s.admitted_batches, s.rejected_batches, s.rejected_samples), (2, 2, 45));
    }

    #[test]
    fn switching_back_to_same_source_later_still_rejects_stale_epoch() {
        let mut m = SourceManager::default();
        m.switch(FeedSource::Osint, ctx()).unwrap();
        let old = m.epoch();
        m.switch(FeedSource::Simulated, ctx()).unwrap();
        m.switch(FeedSource::Osint, ctx()).unwrap();
        assert!(!m.admit(FeedSource::Osint, old, 1), "same source, older epoch: stale");
    }

    #[test]
    fn own_exports_cannot_be_loaded_as_recordings() {
        assert!(refuse_own_export(r#"{"aeropulse_export":{"provenance":"simulated"}}"#).is_err());
        assert!(refuse_own_export(r#"{"now":1,"aircraft":[]}"#).is_ok());
    }

    #[test]
    fn codes_round_trip_and_only_hardware_is_live() {
        for s in [FeedSource::Hardware, FeedSource::Simulated, FeedSource::Osint, FeedSource::Recorded, FeedSource::Internal] {
            assert_eq!(FeedSource::from_code(s.code()), Some(s));
        }
        assert!(FeedSource::Hardware.is_live_observation());
        assert!(!FeedSource::Osint.is_live_observation() && !FeedSource::Simulated.is_live_observation());
    }
}
