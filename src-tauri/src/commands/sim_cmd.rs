//! Engine simulator switch — strict source separation.
//!
//! The frontend offers three mutually exclusive feeds:
//!   sim      — in-code simulator (frontend demo feed; engine untouched)
//!   recorded — pre-recorded files via `replay_load` (engine sim must be OFF)
//!   osint    — live internet OSINT injector (engine sim must be OFF)
//!
//! Without this switch the engine's internal simulator would bleed synthetic
//! tracks into the recorded/OSINT snapshots, making every mode look like the
//! simulator. Default ON preserves bench/boot behaviour; the UI turns it OFF
//! when leaving sim mode and back ON when returning.

use std::sync::{Arc, Mutex};

use tauri::State;

/// Shared on/off flag for the engine's internal traffic simulator.
pub type SharedSimEnabled = Arc<Mutex<bool>>;

pub fn default_sim_enabled() -> SharedSimEnabled {
    Arc::new(Mutex::new(true))
}

fn read_flag(sim: &State<'_, SharedSimEnabled>) -> bool {
    match sim.lock() {
        Ok(g) => *g,
        Err(p) => *p.into_inner(),
    }
}

/// Returns the current simulator state without changing it.
#[tauri::command]
pub fn sim_status(sim: State<'_, SharedSimEnabled>) -> Result<bool, String> {
    Ok(read_flag(&sim))
}

/// Enables or disables the engine's internal traffic simulator.
/// Replay and OSINT injectors are unaffected — arm them separately.
#[tauri::command]
pub fn sim_set_enabled(enabled: bool, sim: State<'_, SharedSimEnabled>) -> Result<String, String> {
    match sim.lock() {
        Ok(mut g) => *g = enabled,
        Err(p) => *p.into_inner() = enabled,
    }
    Ok(format!("simulator {}", if enabled { "enabled" } else { "disabled" }))
}
