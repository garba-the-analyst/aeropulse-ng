//! Airfield mesh (design-stage protocol layer; no radio code yet).
//!
//! Goal: let airfields and aerodromes exchange situational awareness, advisories
//! and messages **without the internet**, while every node stays individually
//! air-gapped and fully functional when the mesh is down.
//!
//! This module defines the parts that are independent of the radio technology
//! and can be fully tested now:
//!
//! * a compact, authenticated message envelope (HMAC-SHA256 with per-mesh keys);
//! * replay protection (per-sender sequence window) and duplicate suppression;
//! * hop limit (TTL) for relaying;
//! * an **egress policy** deciding what a node may share, by topic and
//!   classification, so military or sensitive data never leaves by accident;
//! * transport abstraction (`Transport`) behind which LoRa, point-to-point
//!   microwave, HF/VHF data or wired links can be plugged in later.
//!
//! Non-goals (by design): no IP routing, no bridging to the internet, no
//! remote control of another node's engine. Shared data is *advisory input*
//! shown with its origin and age, never merged silently into the local picture.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::layers::sha256::{ct_eq, hex, hmac_sha256};

pub const PROTOCOL_VERSION: u8 = 1;
/// Conservative payload ceiling so frames fit low-rate long-range radios.
pub const MAX_PAYLOAD_BYTES: usize = 180;
pub const DEFAULT_TTL: u8 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    /// Compact track summaries (position, altitude, speed) for aircraft heading to a neighbour.
    TrackHandoff,
    /// Airfield status: runway state, weather summary, NOTAM-like notices.
    AirfieldStatus,
    /// Operator-to-operator text messages.
    Message,
    /// Intelligence summaries (traffic counts, anomalies) — no raw data.
    IntelSummary,
    /// Node presence and health beacon.
    Beacon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Classification {
    Public,
    /// Civil operational data shared between trusted airfields.
    Operational,
    /// Military / sensitive: shared only with peers explicitly cleared for it.
    Restricted,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Envelope {
    pub v: u8,
    /// Originating node id (e.g. ICAO location indicator + unit).
    pub src: String,
    /// Per-sender monotonically increasing sequence number.
    pub seq: u64,
    pub ts_ms: u64,
    pub ttl: u8,
    pub topic: Topic,
    pub class: Classification,
    pub payload: Vec<u8>,
    /// HMAC-SHA256 over every field above except `ttl` (relays decrement TTL).
    pub mac: Vec<u8>,
}

fn mac_input(e: &Envelope) -> Vec<u8> {
    let mut v = Vec::new();
    v.push(e.v);
    v.extend_from_slice(e.src.as_bytes());
    v.push(0);
    v.extend_from_slice(&e.seq.to_be_bytes());
    v.extend_from_slice(&e.ts_ms.to_be_bytes());
    v.push(e.topic as u8);
    v.push(e.class as u8);
    v.extend_from_slice(&e.payload);
    v
}

impl Envelope {
    pub fn new(key: &[u8], src: &str, seq: u64, ts_ms: u64, topic: Topic, class: Classification, payload: Vec<u8>) -> Result<Self, MeshError> {
        if payload.len() > MAX_PAYLOAD_BYTES {
            return Err(MeshError::PayloadTooLarge(payload.len()));
        }
        let mut e = Envelope { v: PROTOCOL_VERSION, src: src.into(), seq, ts_ms, ttl: DEFAULT_TTL, topic, class, payload, mac: vec![] };
        e.mac = hmac_sha256(key, &mac_input(&e)).to_vec();
        Ok(e)
    }
    pub fn verify(&self, key: &[u8]) -> bool {
        self.v == PROTOCOL_VERSION && ct_eq(&hmac_sha256(key, &mac_input(self)), &self.mac)
    }
    pub fn id(&self) -> String {
        format!("{}#{}", self.src, self.seq)
    }
    pub fn mac_hex(&self) -> String {
        hex(&self.mac)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MeshError {
    PayloadTooLarge(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rx {
    /// Accept for local display; `relay` tells whether to forward with TTL-1.
    Accept { relay: bool },
    BadMac,
    Replay,
    Duplicate,
    Stale,
    PolicyDenied,
}

/// What this node is willing to send and receive.
#[derive(Debug, Clone)]
pub struct Policy {
    /// Topics this node may transmit.
    pub egress_topics: BTreeSet<Topic>,
    /// Highest classification this node may transmit to the mesh.
    pub max_egress_class: Classification,
    /// Highest classification this node accepts and relays.
    pub max_ingress_class: Classification,
    /// Messages older than this are ignored (clock skew + staleness guard).
    pub max_age_ms: u64,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            egress_topics: [Topic::TrackHandoff, Topic::AirfieldStatus, Topic::Message, Topic::Beacon].into_iter().collect(),
            // intelligence summaries and restricted data are opt-in per deployment
            max_egress_class: Classification::Operational,
            max_ingress_class: Classification::Operational,
            max_age_ms: 120_000,
        }
    }
}

impl Policy {
    pub fn may_send(&self, topic: Topic, class: Classification) -> bool {
        self.egress_topics.contains(&topic) && class <= self.max_egress_class
    }
}

/// Receive-side state: replay windows and duplicate cache.
pub struct Receiver {
    key: Vec<u8>,
    pub policy: Policy,
    last_seq: BTreeMap<String, u64>,
    seen: VecDeque<String>,
    seen_set: BTreeSet<String>,
    seen_cap: usize,
}

impl Receiver {
    pub fn new(key: &[u8], policy: Policy) -> Self {
        Self { key: key.to_vec(), policy, last_seq: BTreeMap::new(), seen: VecDeque::new(), seen_set: BTreeSet::new(), seen_cap: 512 }
    }

    pub fn receive(&mut self, e: &Envelope, now_ms: u64) -> Rx {
        if !e.verify(&self.key) {
            return Rx::BadMac;
        }
        if e.class > self.policy.max_ingress_class {
            return Rx::PolicyDenied;
        }
        if now_ms.abs_diff(e.ts_ms) > self.policy.max_age_ms {
            return Rx::Stale;
        }
        let id = e.id();
        if self.seen_set.contains(&id) {
            return Rx::Duplicate;
        }
        // Strictly increasing sequence per sender defeats recorded-message replay.
        if let Some(last) = self.last_seq.get(&e.src) {
            if e.seq <= *last {
                return Rx::Replay;
            }
        }
        self.last_seq.insert(e.src.clone(), e.seq);
        self.seen.push_back(id.clone());
        self.seen_set.insert(id);
        if self.seen.len() > self.seen_cap {
            if let Some(old) = self.seen.pop_front() {
                self.seen_set.remove(&old);
            }
        }
        Rx::Accept { relay: e.ttl > 1 }
    }
}

/// Returns the copy to retransmit (TTL decremented), if any.
pub fn relay_copy(e: &Envelope) -> Option<Envelope> {
    if e.ttl <= 1 {
        return None;
    }
    let mut c = e.clone();
    c.ttl -= 1;
    Some(c)
}

/// Radio abstraction. Implementations (LoRa, microwave, VHF data, wired) come later.
pub trait Transport {
    fn name(&self) -> &str;
    fn send(&mut self, frame: &[u8]) -> Result<(), String>;
    fn poll(&mut self) -> Option<Vec<u8>>;
    /// Link quality 0..=100 for health display.
    fn quality(&self) -> u8;
}

pub fn encode(e: &Envelope) -> Vec<u8> {
    serde_json::to_vec(e).unwrap_or_default()
}
pub fn decode(b: &[u8]) -> Option<Envelope> {
    serde_json::from_slice(b).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &[u8] = b"mesh-key-for-tests-only";

    fn env(seq: u64, ts: u64) -> Envelope {
        Envelope::new(KEY, "DNKN-1", seq, ts, Topic::AirfieldStatus, Classification::Operational, b"RWY 18L CLEAR".to_vec()).unwrap()
    }

    #[test]
    fn signed_message_verifies_and_tampering_or_wrong_key_fails() {
        let e = env(1, 1000);
        assert!(e.verify(KEY));
        assert!(!e.verify(b"other-key"));
        let mut t = e.clone();
        t.payload = b"RWY 18L CLOSED".to_vec();
        assert!(!t.verify(KEY));
        let mut c = e.clone();
        c.class = Classification::Public; // downgrade attempt
        assert!(!c.verify(KEY));
    }

    #[test]
    fn ttl_is_not_covered_by_mac_so_relays_work() {
        let e = env(1, 1000);
        let r = relay_copy(&e).unwrap();
        assert_eq!(r.ttl, DEFAULT_TTL - 1);
        assert!(r.verify(KEY));
        let mut last = e;
        for _ in 0..DEFAULT_TTL { match relay_copy(&last) { Some(n) => last = n, None => break } }
        assert!(relay_copy(&last).is_none(), "TTL exhausted");
    }

    #[test]
    fn replay_duplicate_stale_and_badmac_are_rejected() {
        let mut rx = Receiver::new(KEY, Policy::default());
        assert_eq!(rx.receive(&env(5, 1000), 1500), Rx::Accept { relay: true });
        assert_eq!(rx.receive(&env(5, 1000), 1600), Rx::Duplicate);
        assert_eq!(rx.receive(&env(4, 1000), 1600), Rx::Replay, "older sequence from same sender");
        assert_eq!(rx.receive(&env(6, 1000), 1_000_000), Rx::Stale);
        let mut bad = env(7, 1000);
        bad.payload[0] ^= 1;
        assert_eq!(rx.receive(&bad, 1500), Rx::BadMac);
        assert_eq!(rx.receive(&env(8, 1000), 1500), Rx::Accept { relay: true });
    }

    #[test]
    fn restricted_data_is_not_accepted_or_sent_by_a_default_node() {
        let p = Policy::default();
        assert!(p.may_send(Topic::AirfieldStatus, Classification::Operational));
        assert!(!p.may_send(Topic::AirfieldStatus, Classification::Restricted));
        assert!(!p.may_send(Topic::IntelSummary, Classification::Public), "intel summaries are opt-in");
        let mut rx = Receiver::new(KEY, p);
        let r = Envelope::new(KEY, "DNAA-1", 1, 1000, Topic::Message, Classification::Restricted, b"x".to_vec()).unwrap();
        assert_eq!(rx.receive(&r, 1000), Rx::PolicyDenied);
    }

    #[test]
    fn oversize_payload_refused_and_wire_round_trip() {
        assert!(Envelope::new(KEY, "A", 1, 0, Topic::Beacon, Classification::Public, vec![0; MAX_PAYLOAD_BYTES + 1]).is_err());
        let e = env(2, 10);
        assert_eq!(decode(&encode(&e)).unwrap(), e);
        assert!(decode(b"garbage").is_none());
    }

    #[test]
    fn independent_senders_have_independent_sequence_windows() {
        let mut rx = Receiver::new(KEY, Policy::default());
        let a = Envelope::new(KEY, "A", 10, 1000, Topic::Beacon, Classification::Public, vec![]).unwrap();
        let b = Envelope::new(KEY, "B", 1, 1000, Topic::Beacon, Classification::Public, vec![]).unwrap();
        assert!(matches!(rx.receive(&a, 1000), Rx::Accept { .. }));
        assert!(matches!(rx.receive(&b, 1000), Rx::Accept { .. }));
    }
}
