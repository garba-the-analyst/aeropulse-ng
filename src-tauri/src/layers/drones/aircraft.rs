//! Aircraft inspection state machine (scaffold).
//!
//! The drone inspects the aircraft body and *flags* visible anomalies for a
//! certified engineer. The system never states that an aircraft is
//! serviceable or airworthy: the strongest outcome is "no flags raised in the
//! scanned zones" with the coverage shown.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Zone {
    Nose,
    FuselageLeft,
    FuselageRight,
    WingLeft,
    WingRight,
    Empennage,
    EngineLeft,
    EngineRight,
    Underside,
}

pub const ALL_ZONES: [Zone; 9] = [Zone::Nose, Zone::FuselageLeft, Zone::FuselageRight, Zone::WingLeft, Zone::WingRight, Zone::Empennage, Zone::EngineLeft, Zone::EngineRight, Zone::Underside];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnomalyKind {
    Dent,
    Crack,
    MissingFastener,
    Leak,
    PaintLoss,
    BirdStrikeMark,
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AircraftFlag {
    pub id: u32,
    pub zone: Zone,
    pub kind: AnomalyKind,
    pub confidence: f32,
    pub image_ref: Option<String>,
    pub reviewed_by: Option<String>,
    pub engineer_note: Option<String>,
}

/// Conditions the operator attests before the drone may approach.
#[derive(Debug, Clone, Copy, Default)]
pub struct Preconditions {
    pub engines_off: bool,
    pub chocked: bool,
    pub area_clear_of_people: bool,
    pub authorised_by_airport: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum InspectionState {
    Idle,
    Assigned { registration: String, stand: String },
    Scanning { started_ms: u64 },
    Complete { completed_ms: u64 },
    Reviewed { by: String, at_ms: u64 },
    Aborted { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InspectionError {
    Precondition(&'static str),
    WrongState(&'static str),
    UnknownFlag(u32),
}

pub struct AircraftInspection {
    pub state: InspectionState,
    pub scanned: BTreeSet<Zone>,
    pub flags: Vec<AircraftFlag>,
}

impl Default for AircraftInspection {
    fn default() -> Self {
        Self { state: InspectionState::Idle, scanned: BTreeSet::new(), flags: vec![] }
    }
}

impl AircraftInspection {
    pub fn assign(&mut self, registration: &str, stand: &str) -> Result<(), InspectionError> {
        if matches!(self.state, InspectionState::Scanning { .. }) {
            return Err(InspectionError::WrongState("inspection in progress"));
        }
        self.scanned.clear();
        self.flags.clear();
        self.state = InspectionState::Assigned { registration: registration.into(), stand: stand.into() };
        Ok(())
    }

    pub fn start(&mut self, pre: Preconditions, now_ms: u64) -> Result<(), InspectionError> {
        if !matches!(self.state, InspectionState::Assigned { .. }) {
            return Err(InspectionError::WrongState("no aircraft assigned"));
        }
        if !pre.engines_off { return Err(InspectionError::Precondition("engines must be off")); }
        if !pre.chocked { return Err(InspectionError::Precondition("aircraft must be chocked")); }
        if !pre.area_clear_of_people { return Err(InspectionError::Precondition("area must be clear of people")); }
        if !pre.authorised_by_airport { return Err(InspectionError::Precondition("airport authorisation required")); }
        self.state = InspectionState::Scanning { started_ms: now_ms };
        Ok(())
    }

    pub fn zone_scanned(&mut self, z: Zone) {
        if matches!(self.state, InspectionState::Scanning { .. }) {
            self.scanned.insert(z);
        }
    }

    pub fn add_flag(&mut self, f: AircraftFlag) {
        if matches!(self.state, InspectionState::Scanning { .. }) {
            self.flags.push(f);
        }
    }

    pub fn coverage_pct(&self) -> f32 {
        self.scanned.len() as f32 * 100.0 / ALL_ZONES.len() as f32
    }

    pub fn missing_zones(&self) -> Vec<Zone> {
        ALL_ZONES.iter().copied().filter(|z| !self.scanned.contains(z)).collect()
    }

    pub fn complete(&mut self, now_ms: u64) -> Result<(), InspectionError> {
        if !matches!(self.state, InspectionState::Scanning { .. }) {
            return Err(InspectionError::WrongState("not scanning"));
        }
        self.state = InspectionState::Complete { completed_ms: now_ms };
        Ok(())
    }

    /// Abort on any drone fault; partial results are kept but flagged incomplete.
    pub fn abort(&mut self, reason: &str) {
        self.state = InspectionState::Aborted { reason: reason.into() };
    }

    pub fn engineer_review(&mut self, flag_id: u32, engineer: &str, note: &str) -> Result<(), InspectionError> {
        let f = self.flags.iter_mut().find(|f| f.id == flag_id).ok_or(InspectionError::UnknownFlag(flag_id))?;
        f.reviewed_by = Some(engineer.into());
        f.engineer_note = Some(note.into());
        Ok(())
    }

    pub fn sign_off(&mut self, engineer: &str, now_ms: u64) -> Result<(), InspectionError> {
        if !matches!(self.state, InspectionState::Complete { .. }) {
            return Err(InspectionError::WrongState("inspection not complete"));
        }
        if self.flags.iter().any(|f| f.reviewed_by.is_none()) {
            return Err(InspectionError::WrongState("unreviewed flags remain"));
        }
        self.state = InspectionState::Reviewed { by: engineer.into(), at_ms: now_ms };
        Ok(())
    }

    /// Wording shown to the controller/engineer. Deliberately never says "serviceable".
    pub fn summary(&self) -> String {
        let cov = self.coverage_pct();
        match (&self.state, self.flags.len()) {
            (InspectionState::Aborted { reason }, n) => format!("Inspection ABORTED ({reason}); {cov:.0}% of zones scanned; {n} flag(s). Not a complete inspection."),
            (_, 0) => format!("No flags raised in the {cov:.0}% of zones scanned. This is not an airworthiness statement."),
            (_, n) => format!("{n} flag(s) raised for engineer review; {cov:.0}% of zones scanned."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok_pre() -> Preconditions { Preconditions { engines_off: true, chocked: true, area_clear_of_people: true, authorised_by_airport: true } }
    fn flag(id: u32) -> AircraftFlag { AircraftFlag { id, zone: Zone::WingLeft, kind: AnomalyKind::Dent, confidence: 0.6, image_ref: None, reviewed_by: None, engineer_note: None } }

    #[test]
    fn preconditions_gate_the_approach() {
        let mut i = AircraftInspection::default();
        assert!(i.start(ok_pre(), 0).is_err());
        i.assign("5N-ABC", "Stand 4").unwrap();
        let mut p = ok_pre(); p.engines_off = false;
        assert_eq!(i.start(p, 0).unwrap_err(), InspectionError::Precondition("engines must be off"));
        p = ok_pre(); p.authorised_by_airport = false;
        assert!(i.start(p, 0).is_err());
        assert!(i.start(ok_pre(), 0).is_ok());
    }

    #[test]
    fn engineer_must_review_every_flag_before_sign_off() {
        let mut i = AircraftInspection::default();
        i.assign("5N-ABC", "4").unwrap();
        i.start(ok_pre(), 0).unwrap();
        for z in ALL_ZONES { i.zone_scanned(z); }
        i.add_flag(flag(1));
        i.complete(10).unwrap();
        assert!(i.sign_off("Eng. Bello", 11).is_err());
        i.engineer_review(1, "Eng. Bello", "within limits per AMM").unwrap();
        assert!(i.sign_off("Eng. Bello", 12).is_ok());
        assert_eq!(i.coverage_pct(), 100.0);
    }

    #[test]
    fn wording_never_claims_serviceability_and_abort_is_explicit() {
        let mut i = AircraftInspection::default();
        i.assign("5N-ABC", "4").unwrap();
        i.start(ok_pre(), 0).unwrap();
        i.zone_scanned(Zone::Nose);
        i.complete(5).unwrap();
        let s = i.summary();
        assert!(s.contains("not an airworthiness statement") && !s.to_lowercase().contains("serviceable"));
        assert_eq!(i.missing_zones().len(), 8);
        let mut j = AircraftInspection::default();
        j.assign("x", "y").unwrap();
        j.start(ok_pre(), 0).unwrap();
        j.abort("battery low");
        assert!(j.summary().contains("ABORTED") && j.summary().contains("Not a complete inspection"));
    }
}
