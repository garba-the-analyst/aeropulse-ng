//! Layer framework for AeroPulse-NG.
//!
//! Five layers share one operator workspace:
//!
//! | Layer | Module | Status (v2.5.0 + scaffolding) |
//! |---|---|---|
//! | Sky | `engine`, `hardware`, `kinematics` | built (software prototype) |
//! | Runway drone | [`drones::runway`] | scaffold: state machine + health, no flight code |
//! | Aircraft drone | [`drones::aircraft`] | scaffold: state machine + health, no flight code |
//! | AI | [`ai`] (+ `python-sidecar/ai`) | architecture + guardrails; model service in Python |
//! | Intelligence | [`intelligence`] | journal + analytics working; DuckDB export in Python |
//!
//! Cross-cutting: [`health`] (component/layer health), [`integrity`]
//! (file manifests), [`mesh`] (airfield-to-airfield link protocol, design stage),
//! and [`sha256`] (dependency-free hashing/HMAC).

pub mod ai;
pub mod ai_client;
pub mod bridge;
pub mod drones;
pub mod health;
pub mod integrity;
pub mod intelligence;
pub mod mesh;
pub mod sha256;
