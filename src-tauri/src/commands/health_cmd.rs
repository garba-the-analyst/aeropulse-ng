//! Layer health + integrity IPC. Pull-based: each call refreshes what the host can see
//! directly (positioning, feed source, engine liveness), then evaluates the whole registry.
//! Components nobody reports on stay Unknown/NotImplemented and therefore never look healthy.

use tauri::State;

use crate::layers::health::{HealthEvent, LayerHealth, LayerId};
use crate::positioning::link::SharedPositioning;

pub use crate::layers::bridge::{new_shared_health as new_shared, SharedHealth};

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

#[derive(serde::Serialize)]
pub struct HealthReport {
    pub layers: Vec<LayerHealth>,
    pub events: Vec<HealthEvent>,
}

#[tauri::command]
pub fn get_layer_health(health: State<'_, SharedHealth>, pos: State<'_, SharedPositioning>, ai: State<'_, crate::commands::ai_cmd::AiHandle>, sources: State<'_, crate::hardware::source_manager::SharedSourceManager>) -> Result<HealthReport, String> {
    let now = now_ms();
    let comps = pos.lock().map_err(|e| e.to_string())?.health(now);
    let mut r = health.lock().map_err(|e| e.to_string())?;
    for (id, h, detail) in comps {
        r.report(LayerId::Platform, id, h, detail, now);
    }
    let layers = r.evaluate(now);
    let events = r.drain_events();
    drop(r);
    if let Some(c) = ai.0.as_ref() {
        c.observe_health(&events, crate::hardware::source_manager::lock(&sources).active(), now);
    }
    Ok(HealthReport { layers, events })
}
