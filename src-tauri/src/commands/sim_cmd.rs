//! Engine simulator switch — strict source separation.
//!
//! The frontend offers three mutually exclusive feeds:
//!   sim      — in-code simulator (frontend demo feed; engine untouched)
//!   recorded — pre-recorded files via `replay_load` (engine sim must be OFF)
//!   osint    — live internet OSINT injector (engine sim must be OFF)
//!
//! Logic and tests live in `hardware::feeds`; this file is only the IPC shim.

use tauri::State;

pub use crate::hardware::feeds::{default_sim_enabled, SharedSimEnabled};

/// Returns the current simulator state without changing it.
#[tauri::command]
pub fn sim_status(sim: State<'_, SharedSimEnabled>) -> Result<bool, String> {
    Ok(crate::hardware::feeds::sim_enabled(&sim))
}

/// Enables or disables the engine's internal traffic simulator.
#[tauri::command]
pub fn sim_set_enabled(enabled: bool, sim: State<'_, SharedSimEnabled>) -> Result<String, String> {
    Ok(crate::hardware::feeds::set_sim_enabled(&sim, enabled))
}
