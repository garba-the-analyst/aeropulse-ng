//! Intelligence layer: durable record of everything the system sees and does.
//!
//! Technology choice (and why):
//!
//! * **System of record = append-only, hash-chained NDJSON journal** (this module,
//!   Rust). Plain text lines, one event each, segmented by size, sealed with gzip.
//!   Chosen for: crash safety (a torn last line is detected and cut off),
//!   tamper evidence (each record commits to the previous record's SHA-256),
//!   zero native dependencies (air-gap/Pi friendly), low SD-card wear (batched,
//!   sequential writes), and trivial long-term readability by any tool in 20 years.
//! * **Analytics + training export = DuckDB / Parquet** (Python sidecar,
//!   `python-sidecar/intelligence`). The journal is the source of truth; DuckDB
//!   tables are rebuildable from it at any time, so a corrupt analytics file never
//!   loses data.
//!
//! Every record carries its **provenance** (hardware / simulated / OSINT /
//! recorded / operator / system) so simulated or online test data can never be
//! mistaken for real observations when building datasets.

pub mod analytics;
pub mod journal;
