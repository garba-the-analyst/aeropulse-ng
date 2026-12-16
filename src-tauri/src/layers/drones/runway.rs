//! Runway clearance state machine (scaffold).
//!
//! ```text
//! Unknown ──request_sweep──▶ SweepRequested ──start──▶ Sweeping
//!    ▲                                                    │ complete(findings)
//!    │ expire / invalidate                                ▼
//! Cleared ◀──operator_confirm_clear── AwaitingReview ──operator_block──▶ Blocked
//!    ▲                                      │ (any pending finding keeps this state)
//!    └──────────────── new sweep ───────────┴──▶ (Blocked → request_sweep)
//! ```
//!
//! The software never declares a runway clear on its own. A sweep with no
//! findings still ends in `AwaitingReview`; only `operator_confirm_clear`
//! (tower) produces `Cleared`, and that clearance **expires** and is
//! **invalidated** by any new finding, incursion or drone fault.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingKind {
    Debris,
    Animal,
    Person,
    Vehicle,
    Surface,
    Marking,
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum FindingStatus {
    Pending,
    Dismissed { by: String, reason: String },
    Confirmed { by: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub id: u32,
    pub kind: FindingKind,
    /// Distance from the threshold, metres, and lateral offset from the centreline, metres.
    pub along_m: f32,
    pub lateral_m: f32,
    pub confidence: f32,
    pub image_ref: Option<String>,
    pub status: FindingStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum RunwayState {
    Unknown,
    SweepRequested { by: String },
    Sweeping { started_ms: u64, coverage_pct: f32 },
    AwaitingReview { completed_ms: u64 },
    Blocked { by: String, since_ms: u64 },
    Cleared { by: String, at_ms: u64, valid_until_ms: u64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunwayEvent {
    pub at_ms: u64,
    pub runway: String,
    pub what: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunwayError {
    WrongState(&'static str),
    PendingFindings(usize),
    IncompleteCoverage(u32),
    UnknownFinding(u32),
}

pub struct RunwayClearance {
    pub runway: String,
    pub state: RunwayState,
    pub findings: Vec<Finding>,
    /// Minimum sweep coverage (percent) required before a sweep may complete.
    pub min_coverage_pct: f32,
    /// How long a confirmed clearance stays valid.
    pub validity_ms: u64,
    events: Vec<RunwayEvent>,
}

impl RunwayClearance {
    pub fn new(runway: &str) -> Self {
        Self { runway: runway.into(), state: RunwayState::Unknown, findings: vec![], min_coverage_pct: 98.0, validity_ms: 10 * 60_000, events: vec![] }
    }

    fn log(&mut self, at_ms: u64, what: impl Into<String>) {
        self.events.push(RunwayEvent { at_ms, runway: self.runway.clone(), what: what.into() });
    }
    pub fn drain_events(&mut self) -> Vec<RunwayEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn request_sweep(&mut self, operator: &str, now_ms: u64) -> Result<(), RunwayError> {
        match self.state {
            RunwayState::Sweeping { .. } | RunwayState::SweepRequested { .. } => return Err(RunwayError::WrongState("a sweep is already in progress")),
            _ => {}
        }
        self.findings.clear();
        self.state = RunwayState::SweepRequested { by: operator.into() };
        self.log(now_ms, format!("sweep requested by {operator}; any previous clearance withdrawn"));
        Ok(())
    }

    pub fn start_sweep(&mut self, now_ms: u64) -> Result<(), RunwayError> {
        if !matches!(self.state, RunwayState::SweepRequested { .. }) {
            return Err(RunwayError::WrongState("no sweep requested"));
        }
        self.state = RunwayState::Sweeping { started_ms: now_ms, coverage_pct: 0.0 };
        self.log(now_ms, "sweep started");
        Ok(())
    }

    pub fn report_coverage(&mut self, pct: f32) {
        if let RunwayState::Sweeping { coverage_pct, .. } = &mut self.state {
            *coverage_pct = pct.clamp(0.0, 100.0);
        }
    }

    /// Drone reports a possible hazard (always starts as Pending).
    pub fn add_finding(&mut self, mut f: Finding, now_ms: u64) {
        f.status = FindingStatus::Pending;
        let id = f.id;
        self.findings.push(f);
        self.log(now_ms, format!("finding {id} flagged"));
        // A new finding during review or after clearance withdraws the clearance.
        if matches!(self.state, RunwayState::Cleared { .. }) {
            self.state = RunwayState::AwaitingReview { completed_ms: now_ms };
            self.log(now_ms, "clearance withdrawn: new finding");
        }
    }

    pub fn complete_sweep(&mut self, now_ms: u64) -> Result<(), RunwayError> {
        match self.state {
            RunwayState::Sweeping { coverage_pct, .. } => {
                if coverage_pct < self.min_coverage_pct {
                    return Err(RunwayError::IncompleteCoverage(coverage_pct as u32));
                }
                self.state = RunwayState::AwaitingReview { completed_ms: now_ms };
                self.log(now_ms, format!("sweep complete, {} finding(s), awaiting tower review", self.findings.len()));
                Ok(())
            }
            _ => Err(RunwayError::WrongState("not sweeping")),
        }
    }

    pub fn review_finding(&mut self, id: u32, operator: &str, confirm_hazard: bool, reason: &str, now_ms: u64) -> Result<(), RunwayError> {
        let f = self.findings.iter_mut().find(|f| f.id == id).ok_or(RunwayError::UnknownFinding(id))?;
        f.status = if confirm_hazard { FindingStatus::Confirmed { by: operator.into() } } else { FindingStatus::Dismissed { by: operator.into(), reason: reason.into() } };
        self.log(now_ms, format!("finding {id} {} by {operator}", if confirm_hazard { "confirmed as hazard" } else { "dismissed" }));
        Ok(())
    }

    /// Tower confirms the runway is clear. Refused while any finding is pending
    /// or confirmed as a hazard.
    pub fn operator_confirm_clear(&mut self, operator: &str, now_ms: u64) -> Result<u64, RunwayError> {
        if !matches!(self.state, RunwayState::AwaitingReview { .. }) {
            return Err(RunwayError::WrongState("sweep not awaiting review"));
        }
        let open = self.findings.iter().filter(|f| !matches!(f.status, FindingStatus::Dismissed { .. })).count();
        if open > 0 {
            return Err(RunwayError::PendingFindings(open));
        }
        let valid_until = now_ms + self.validity_ms;
        self.state = RunwayState::Cleared { by: operator.into(), at_ms: now_ms, valid_until_ms: valid_until };
        self.log(now_ms, format!("runway confirmed clear by {operator} until {valid_until}"));
        Ok(valid_until)
    }

    pub fn operator_block(&mut self, operator: &str, now_ms: u64) {
        self.state = RunwayState::Blocked { by: operator.into(), since_ms: now_ms };
        self.log(now_ms, format!("runway blocked by {operator}"));
    }

    /// Withdraws a clearance because something changed (drone fault, incursion, aircraft on runway).
    pub fn invalidate(&mut self, reason: &str, now_ms: u64) {
        if matches!(self.state, RunwayState::Cleared { .. } | RunwayState::Sweeping { .. } | RunwayState::AwaitingReview { .. }) {
            self.state = RunwayState::Unknown;
            self.log(now_ms, format!("clearance withdrawn: {reason}"));
        }
    }

    /// Call periodically; expires a stale clearance.
    pub fn tick(&mut self, now_ms: u64) {
        if let RunwayState::Cleared { valid_until_ms, .. } = self.state {
            if now_ms >= valid_until_ms {
                self.state = RunwayState::Unknown;
                self.log(now_ms, "clearance expired");
            }
        }
    }

    pub fn is_cleared(&self, now_ms: u64) -> bool {
        matches!(self.state, RunwayState::Cleared { valid_until_ms, .. } if now_ms < valid_until_ms)
    }

    /// Draft text for the tower to read or edit. Never transmitted automatically.
    pub fn draft_announcement(&self, now_ms: u64, hhmm: impl Fn(u64) -> String, eta_min: Option<u32>) -> Option<String> {
        match &self.state {
            RunwayState::Cleared { by, at_ms, valid_until_ms } if now_ms < *valid_until_ms => Some(format!(
                "DRAFT \u{2013} Runway {} inspected by drone at {}; no hazards flagged; confirmed clear by {} (valid until {}).{}",
                self.runway,
                hhmm(*at_ms),
                by,
                hhmm(*valid_until_ms),
                eta_min.map(|m| format!(" Next arrival in about {m} minutes.")).unwrap_or_default()
            )),
            RunwayState::Blocked { by, .. } => Some(format!("DRAFT \u{2013} Runway {} is NOT cleared: hazard confirmed by {by}. Inspection or removal required.", self.runway)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(id: u32) -> Finding {
        Finding { id, kind: FindingKind::Debris, along_m: 800.0, lateral_m: 3.0, confidence: 0.7, image_ref: None, status: FindingStatus::Pending }
    }
    fn hhmm(ms: u64) -> String { format!("t{}", ms / 60_000) }

    fn swept(rw: &mut RunwayClearance) {
        rw.request_sweep("tower", 0).unwrap();
        rw.start_sweep(1_000).unwrap();
        rw.report_coverage(100.0);
        rw.complete_sweep(60_000).unwrap();
    }

    #[test]
    fn clean_sweep_still_needs_the_operator() {
        let mut rw = RunwayClearance::new("18L");
        swept(&mut rw);
        assert!(matches!(rw.state, RunwayState::AwaitingReview { .. }));
        assert!(!rw.is_cleared(60_000), "software alone must never clear a runway");
        rw.operator_confirm_clear("ATCO Musa", 61_000).unwrap();
        assert!(rw.is_cleared(62_000));
        let txt = rw.draft_announcement(62_000, hhmm, Some(12)).unwrap();
        assert!(txt.starts_with("DRAFT") && txt.contains("18L") && txt.contains("ATCO Musa") && txt.contains("12 minutes"));
    }

    #[test]
    fn findings_block_clearance_until_reviewed() {
        let mut rw = RunwayClearance::new("18L");
        rw.request_sweep("tower", 0).unwrap();
        rw.start_sweep(1).unwrap();
        rw.add_finding(finding(1), 2);
        rw.report_coverage(99.0);
        rw.complete_sweep(3).unwrap();
        assert_eq!(rw.operator_confirm_clear("o", 4).unwrap_err(), RunwayError::PendingFindings(1));
        rw.review_finding(1, "o", true, "", 5).unwrap();
        assert_eq!(rw.operator_confirm_clear("o", 6).unwrap_err(), RunwayError::PendingFindings(1), "a confirmed hazard still blocks");
        rw.review_finding(1, "o", false, "bird feather, harmless", 7).unwrap();
        assert!(rw.operator_confirm_clear("o", 8).is_ok());
    }

    #[test]
    fn insufficient_coverage_cannot_complete() {
        let mut rw = RunwayClearance::new("18L");
        rw.request_sweep("t", 0).unwrap();
        rw.start_sweep(1).unwrap();
        rw.report_coverage(80.0);
        assert_eq!(rw.complete_sweep(2).unwrap_err(), RunwayError::IncompleteCoverage(80));
    }

    #[test]
    fn clearance_expires_and_new_finding_or_fault_withdraws_it() {
        let mut rw = RunwayClearance::new("18L");
        swept(&mut rw);
        rw.operator_confirm_clear("o", 100_000).unwrap();
        rw.tick(100_000 + 10 * 60_000 - 1);
        assert!(rw.is_cleared(100_000 + 599_999));
        rw.tick(100_000 + 10 * 60_000);
        assert!(!rw.is_cleared(100_000 + 600_000));
        assert_eq!(rw.state, RunwayState::Unknown);

        let mut rw2 = RunwayClearance::new("18L");
        swept(&mut rw2);
        rw2.operator_confirm_clear("o", 100).unwrap();
        rw2.add_finding(finding(9), 200);
        assert!(!rw2.is_cleared(201));
        let mut rw3 = RunwayClearance::new("18L");
        swept(&mut rw3);
        rw3.operator_confirm_clear("o", 100).unwrap();
        rw3.invalidate("drone link lost", 150);
        assert_eq!(rw3.state, RunwayState::Unknown);
    }

    #[test]
    fn invalid_transitions_are_refused_and_audited() {
        let mut rw = RunwayClearance::new("18L");
        assert!(rw.start_sweep(0).is_err());
        assert!(rw.operator_confirm_clear("o", 0).is_err());
        swept(&mut rw);
        assert!(rw.request_sweep("t", 70_000).is_ok(), "a new sweep may replace a review");
        let ev = rw.drain_events();
        assert!(ev.iter().any(|e| e.what.contains("sweep complete")));
        assert!(rw.draft_announcement(0, hhmm, None).is_none());
    }
}
