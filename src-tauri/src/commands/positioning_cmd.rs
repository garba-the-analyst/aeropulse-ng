//! Positioning IPC: station state, operator configuration and per-aircraft geometry.

use std::collections::HashMap;

use tauri::State;

use super::AppShared;
use crate::positioning::link::SharedPositioning;
use crate::positioning::{AircraftView, StationState};

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

#[tauri::command]
pub fn station_state(pos: State<'_, SharedPositioning>) -> Result<StationState, String> {
    Ok(pos.lock().map_err(|e| e.to_string())?.snapshot(now_ms()))
}

/// Operator-entered reference position (e.g. aerodrome reference point). Overrides GNSS.
#[tauri::command]
pub fn station_set_surveyed(lat_deg: f64, lon_deg: f64, height_m: f64, accuracy_m: f64, pos: State<'_, SharedPositioning>) -> Result<String, String> {
    if !(-90.0..=90.0).contains(&lat_deg) || !(-180.0..=180.0).contains(&lon_deg) || !lat_deg.is_finite() || !lon_deg.is_finite() {
        return Err("latitude must be within [-90, 90] and longitude within [-180, 180]".into());
    }
    pos.lock().map_err(|e| e.to_string())?.set_surveyed(lat_deg, lon_deg, height_m, accuracy_m.max(0.1));
    Ok(format!("surveyed position set: {lat_deg:.6}, {lon_deg:.6}"))
}

/// Installation heading (true degrees the antenna/screen faces) and/or magnetic declination (east positive).
#[tauri::command]
pub fn station_set_orientation(heading_true_deg: Option<f64>, declination_deg: Option<f64>, pos: State<'_, SharedPositioning>) -> Result<String, String> {
    let mut h = pos.lock().map_err(|e| e.to_string())?;
    if let Some(d) = declination_deg {
        if !(-60.0..=60.0).contains(&d) {
            return Err("declination must be within [-60, 60] degrees".into());
        }
        h.set_declination(Some(d));
    }
    if heading_true_deg.is_some() {
        h.set_manual_heading(heading_true_deg);
    }
    Ok("orientation updated".into())
}

/// Bearing / cardinal / range / elevation of every current track from the station.
#[tauri::command]
pub fn aircraft_views(pos: State<'_, SharedPositioning>, app: State<'_, AppShared>) -> Result<HashMap<String, AircraftView>, String> {
    let snap = app.engine.lock().map_err(|e| e.to_string())?.latest();
    let h = pos.lock().map_err(|e| e.to_string())?;
    let now = now_ms();
    Ok(snap.tracks.iter().filter_map(|t| h.aircraft_view(t.latitude, t.longitude, t.altitude_ft, now).map(|v| (t.icao24.clone(), v))).collect())
}
