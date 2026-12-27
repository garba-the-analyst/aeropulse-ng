//! AI layer: wire types, guardrails and health mapping (Rust side).
//!
//! The language model and the retrieval store run in a separate Python
//! process (`python-sidecar/ai`), never inside the surveillance loop, so a
//! slow or crashed model cannot stall the radar picture. This module defines:
//!
//! * the request/advisory wire types shared with the Python service;
//! * the **guardrails** every advisory must pass before an operator sees it
//!   (the service also applies them; this is the second, independent check);
//! * the mapping from the service's status report to layer health.
//!
//! Hard rules, enforced in code and tests:
//! 1. The AI **advises**; it never issues clearances or instructions.
//! 2. Every advisory about a regulation/procedure carries citations that
//!    resolve to passages in the verified knowledge base.
//! 3. Any number in the advice must appear in the facts the engine supplied
//!    (the model may not invent distances, altitudes or times).
//! 4. Output is always labelled as AI-generated with its mode and confidence.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::health::Health;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SituationKind {
    Conflict,
    Emergency,
    WeatherChange,
    RunwayStatus,
    DroneFinding,
    TrafficLoad,
    SystemFault,
    DroneFault,
    PositioningFault,
    DataQuality,
    IntegrityFailure,
}

/// Facts come from the deterministic engine, never from the model.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdvisoryRequest {
    pub id: String,
    pub kind: SituationKind,
    pub facts: BTreeMap<String, String>,
    pub max_tokens: u32,
    /// Fast path: the service returns the deterministic advisory immediately and the model
    /// version follows later (collected from `GET /upgrades`, replacing the initial in place).
    #[serde(default)]
    pub fast: bool,
    /// Groups repeats of one situation for alert de-duplication (e.g. `drone:rwy1`). Empty = per request.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub subject: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiMode {
    /// Full model, normal context.
    Full,
    /// Smaller context / smaller model because the machine is busy or hot.
    Reduced,
    /// No generation: retrieval-only answers (quotes + citations).
    Extractive,
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub doc_id: String,
    pub passage_id: String,
    pub quote: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub authority: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Citation {
    pub doc_id: String,
    pub passage_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Caution,
    Warning,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Advisory {
    pub id: String,
    pub request_id: String,
    pub severity: Severity,
    pub headline: String,
    pub rationale: String,
    pub suggested_actions: Vec<String>,
    pub citations: Vec<Citation>,
    pub confidence: f32,
    pub mode: AiMode,
    pub model: String,
    pub generated_ms: u64,
    /// True when the advice states only what the engine facts say (no regulation claim).
    #[serde(default)]
    pub facts_only: bool,
    /// Verbatim knowledge-base quotes behind each citation (attached by the AI service from the KB).
    #[serde(default)]
    pub evidence: Vec<Evidence>,
    /// Fast-path stage: "initial" (deterministic, shown at once), "upgraded" (model version
    /// replacing it), "final" (ordinary synchronous advisory), or "" from older services.
    #[serde(default)]
    pub stage: String,
    /// True only on a fast-path initial whose model upgrade is expected.
    #[serde(default)]
    pub upgrade_pending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Violation {
    Empty,
    TooLong(&'static str),
    NoCitation,
    UnknownCitation(String),
    ClearanceLanguage(String),
    UnsupportedNumber(String),
    BadConfidence,
    ModeOff,
}

pub struct GuardrailPolicy {
    pub max_headline: usize,
    pub max_rationale: usize,
    pub max_actions: usize,
    /// Phrases that sound like ATC instructions. Advice must be phrased as
    /// "consider ..." / "check ..." / "confirm ...", never as a clearance.
    pub forbidden_phrases: Vec<&'static str>,
}

impl Default for GuardrailPolicy {
    fn default() -> Self {
        Self {
            max_headline: 120,
            max_rationale: 600,
            max_actions: 4,
            forbidden_phrases: vec![
                "cleared to", "you are cleared", "is cleared", "cleared for", "descend and maintain", "climb and maintain",
                "turn left heading", "turn right heading", "cleared to land", "cleared for takeoff", "line up and wait",
                "go around now", "runway is safe", "aircraft is serviceable", "is airworthy", "no damage",
            ],
        }
    }
}

/// Extracts numeric tokens (e.g. "9.26", "305", "1200").
pub fn numbers_in(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in text.chars().chain(std::iter::once(' ')) {
        if ch.is_ascii_digit() || (ch == '.' && !cur.is_empty() && !cur.contains('.')) {
            cur.push(ch);
        } else {
            let t = cur.trim_end_matches('.').to_string();
            if !t.is_empty() {
                out.push(t);
            }
            cur.clear();
        }
    }
    out
}

/// Validates an advisory against the guardrails. `known_passages` is the set
/// of `doc_id#passage_id` strings that exist in the verified knowledge base.
pub fn validate(
    adv: &Advisory,
    facts: &BTreeMap<String, String>,
    known_passages: &dyn Fn(&Citation) -> bool,
    policy: &GuardrailPolicy,
) -> Result<(), Vec<Violation>> {
    let mut v = Vec::new();
    if adv.mode == AiMode::Off {
        v.push(Violation::ModeOff);
    }
    if adv.headline.trim().is_empty() {
        v.push(Violation::Empty);
    }
    if adv.headline.len() > policy.max_headline {
        v.push(Violation::TooLong("headline"));
    }
    if adv.rationale.len() > policy.max_rationale {
        v.push(Violation::TooLong("rationale"));
    }
    if adv.suggested_actions.len() > policy.max_actions {
        v.push(Violation::TooLong("actions"));
    }
    if !(0.0..=1.0).contains(&adv.confidence) || adv.confidence.is_nan() {
        v.push(Violation::BadConfidence);
    }
    if !adv.facts_only {
        if adv.citations.is_empty() {
            v.push(Violation::NoCitation);
        }
        for c in &adv.citations {
            if !known_passages(c) {
                v.push(Violation::UnknownCitation(format!("{}#{}", c.doc_id, c.passage_id)));
            }
        }
    }
    let all_text = format!("{} {} {}", adv.headline, adv.rationale, adv.suggested_actions.join(" ")).to_lowercase();
    for p in &policy.forbidden_phrases {
        if all_text.contains(p) {
            v.push(Violation::ClearanceLanguage((*p).to_string()));
        }
    }
    let fact_numbers: Vec<String> = facts.values().flat_map(|s| numbers_in(s)).chain(facts.keys().flat_map(|s| numbers_in(s))).collect();
    for n in numbers_in(&all_text) {
        // Citation-style numbers such as "4444" are allowed only if they appear in a fact or a cited doc id.
        let in_cite = adv.citations.iter().any(|c| numbers_in(&c.doc_id).contains(&n) || numbers_in(&c.passage_id).contains(&n));
        if !fact_numbers.contains(&n) && !in_cite {
            v.push(Violation::UnsupportedNumber(n));
        }
    }
    if v.is_empty() {
        Ok(())
    } else {
        Err(v)
    }
}

/// Status the Python AI service reports once per few seconds.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AiServiceStatus {
    pub online: bool,
    pub mode: Option<AiMode>,
    pub model_name: String,
    pub model_params_b: f32,
    pub model_loaded: bool,
    pub kb_passages: u64,
    pub kb_verified: bool,
    /// True when the loaded KB is marked synthetic test material (must never be used operationally).
    #[serde(default)]
    pub kb_synthetic: bool,
    #[serde(default)]
    pub kb_error: Option<String>,
    pub retrieval_selftest_pass: Option<bool>,
    pub mem_used_mb: f32,
    pub mem_limit_mb: f32,
    pub cpu_temp_c: Option<f32>,
    pub last_latency_ms: Option<u32>,
}

/// Hard ceiling from the product requirement: no model above 3B parameters.
pub const MAX_MODEL_PARAMS_B: f32 = 3.0;

/// Maps the service status to per-component health `(component_id, health, detail)`.
pub fn status_to_component_health(s: &AiServiceStatus) -> Vec<(&'static str, Health, String)> {
    let mut v = Vec::new();
    v.push(("service", if s.online { Health::Ok } else { Health::Failed }, if s.online { "running".into() } else { "AI service not responding".into() }));
    let model = if s.model_params_b > MAX_MODEL_PARAMS_B {
        (Health::Failed, format!("model {:.1}B exceeds {:.0}B limit", s.model_params_b, MAX_MODEL_PARAMS_B))
    } else if matches!(s.mode, Some(AiMode::Extractive) | Some(AiMode::Off)) || !s.model_loaded {
        (Health::Degraded, "no generation: retrieval-only".into())
    } else if s.mode == Some(AiMode::Reduced) {
        (Health::Degraded, "reduced mode (resource pressure)".into())
    } else {
        (Health::Ok, format!("{} loaded", s.model_name))
    };
    v.push(("model", model.0, model.1));
    let kb = if s.kb_passages == 0 || s.kb_error.is_some() && !s.kb_verified {
        (Health::Failed, format!("knowledge base unavailable: {}", s.kb_error.clone().unwrap_or_else(|| "empty".into())))
    } else if s.kb_synthetic {
        (Health::Degraded, format!("{} passages, SYNTHETIC test knowledge base (not for operations)", s.kb_passages))
    } else if s.kb_verified {
        (Health::Ok, format!("{} passages, verified", s.kb_passages))
    } else {
        (Health::Degraded, format!("{} passages, not verified", s.kb_passages))
    };
    v.push(("knowledge_base", kb.0, kb.1));
    v.push(("retrieval", match s.retrieval_selftest_pass { Some(true) => Health::Ok, Some(false) => Health::Failed, None => Health::Unknown }, "golden-query self-test".into()));
    let pressure = s.mem_limit_mb > 0.0 && s.mem_used_mb / s.mem_limit_mb > 0.9;
    let hot = s.cpu_temp_c.map(|t| t > 80.0).unwrap_or(false);
    v.push(("governor", if pressure || hot { Health::Degraded } else { Health::Ok }, format!("mem {:.0}/{:.0} MB", s.mem_used_mb, s.mem_limit_mb)));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> BTreeMap<String, String> {
        [("separation_km", "5.2"), ("alt_diff_ft", "400"), ("callsigns", "NGA101 / ABC12")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }
    fn good() -> Advisory {
        Advisory {
            id: "a1".into(), request_id: "r1".into(), severity: Severity::Warning,
            headline: "Possible loss of separation NGA101 / ABC12".into(),
            rationale: "Horizontal separation 5.2 km with 400 ft vertical difference; check the applicable minima.".into(),
            suggested_actions: vec!["Consider contacting both aircraft to confirm intentions".into()],
            citations: vec![Citation { doc_id: "sop-sep".into(), passage_id: "p3".into() }],
            confidence: 0.8, mode: AiMode::Full, model: "test".into(), generated_ms: 0, facts_only: false, evidence: vec![],
            stage: String::new(), upgrade_pending: false,
        }
    }
    fn known(c: &Citation) -> bool { c.doc_id == "sop-sep" }

    #[test]
    fn good_advisory_passes() {
        assert!(validate(&good(), &facts(), &known, &GuardrailPolicy::default()).is_ok());
    }

    #[test]
    fn clearance_language_is_blocked() {
        let mut a = good();
        a.suggested_actions = vec!["NGA101 is cleared to descend and maintain flight level 90".into()];
        let e = validate(&a, &facts(), &known, &GuardrailPolicy::default()).unwrap_err();
        assert!(e.iter().any(|v| matches!(v, Violation::ClearanceLanguage(_))));
    }

    #[test]
    fn invented_numbers_are_blocked() {
        let mut a = good();
        a.rationale = "Separation is 3.1 km and closing at 450 knots".into();
        let e = validate(&a, &facts(), &known, &GuardrailPolicy::default()).unwrap_err();
        assert!(e.contains(&Violation::UnsupportedNumber("3.1".into())));
        assert!(e.contains(&Violation::UnsupportedNumber("450".into())));
    }

    #[test]
    fn citations_are_required_and_must_resolve() {
        let mut a = good();
        a.citations.clear();
        assert!(validate(&a, &facts(), &known, &GuardrailPolicy::default()).unwrap_err().contains(&Violation::NoCitation));
        a.citations = vec![Citation { doc_id: "made-up".into(), passage_id: "p1".into() }];
        assert!(matches!(validate(&a, &facts(), &known, &GuardrailPolicy::default()).unwrap_err()[0], Violation::UnknownCitation(_)));
        a.facts_only = true;
        a.citations.clear();
        assert!(validate(&a, &facts(), &known, &GuardrailPolicy::default()).is_ok());
    }

    #[test]
    fn off_mode_and_bad_confidence_rejected() {
        let mut a = good();
        a.mode = AiMode::Off;
        a.confidence = 1.5;
        let e = validate(&a, &facts(), &known, &GuardrailPolicy::default()).unwrap_err();
        assert!(e.contains(&Violation::ModeOff) && e.contains(&Violation::BadConfidence));
    }

    #[test]
    fn number_extraction() {
        assert_eq!(numbers_in("9.26 km / 305 m, FL90."), vec!["9.26", "305", "90"]);
    }

    #[test]
    fn oversize_model_is_failed_health() {
        let s = AiServiceStatus { online: true, mode: Some(AiMode::Full), model_name: "big".into(), model_params_b: 7.0, model_loaded: true, kb_passages: 10, kb_verified: true, retrieval_selftest_pass: Some(true), mem_used_mb: 1000.0, mem_limit_mb: 4000.0, ..Default::default() };
        let h = status_to_component_health(&s);
        assert_eq!(h.iter().find(|x| x.0 == "model").unwrap().1, Health::Failed);
        let mut ok = s.clone(); ok.model_params_b = 2.0;
        assert_eq!(status_to_component_health(&ok).iter().find(|x| x.0 == "model").unwrap().1, Health::Ok);
    }
}
