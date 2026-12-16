//! Layer health + integrity IPC. Pull-based: each call refreshes what the host can see
//! directly (positioning, feed source, engine liveness), then evaluates the whole registry.
//! Components nobody reports on stay Unknown/NotImplemented and therefore never look healthy.

use std::sync::{Arc, Mutex};

use tauri::State;

use crate::layers::health::{register_default_inventory, Health, HealthEvent, HealthRegistry, LayerHealth, LayerId};
use crate::positioning::link::SharedPositioning;

pub type SharedHealth = Arc<Mutex<HealthRegistry>>;

pub fn new_shared() -> SharedHealth {
    let mut r = HealthRegistry::new();
    register_default_inventory(&mut r);
    Arc::new(Mutex::new(r))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

#[derive(serde::Serialize)]
pub struct HealthReport {
    pub layers: Vec<LayerHealth>,
    pub events: Vec<HealthEvent>,
}

#[tauri::command]
pub fn get_layer_health(health: State<'_, SharedHealth>, pos: State<'_, SharedPositioning>) -> Result<HealthReport, String> {
    let now = now_ms();
    let comps = pos.lock().map_err(|e| e.to_string())?.health(now);
    let mut r = health.lock().map_err(|e| e.to_string())?;
    for (id, h, detail) in comps {
        r.report(LayerId::Platform, id, h, detail, now);
    }
    let layers = r.evaluate(now);
    let events = r.drain_events();
    Ok(HealthReport { layers, events })
}

#[allow(dead_code)]
fn _assert_health_used(_: Health) {}
