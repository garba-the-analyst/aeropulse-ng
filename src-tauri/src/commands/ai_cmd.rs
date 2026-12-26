//! AI layer IPC: advisories, status, grounded help (`ai_ask`), alert acknowledgement and operator-action logging.
//! Everything here is advice/records only; no command can change surveillance behaviour.

use std::sync::Arc;

use tauri::State;

use crate::hardware::source_manager::{self, SharedSourceManager};
use crate::layers::ai::{Advisory, AiServiceStatus};
use crate::layers::ai_client::AiClient;
use crate::layers::bridge::SharedRecorder;

/// `None` when the AI client is disabled (`AEROPULSE_AI_PORT=off`).
pub struct AiHandle(pub Option<Arc<AiClient>>);

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

#[derive(serde::Serialize)]
pub struct AiOverview {
    pub enabled: bool,
    pub status: Option<AiServiceStatus>,
    pub advisories: Vec<Advisory>,
    pub rejected_by_host: u64,
    pub dropped: u64,
    pub failures: u64,
    pub last_error: Option<String>,
}

#[tauri::command]
pub fn get_ai_overview(ai: State<'_, AiHandle>) -> AiOverview {
    let Some(c) = ai.0.as_ref() else {
        return AiOverview { enabled: false, status: None, advisories: vec![], rejected_by_host: 0, dropped: 0, failures: 0, last_error: None };
    };
    let st = c.state();
    let s = st.lock().unwrap_or_else(|p| p.into_inner());
    AiOverview { enabled: true, status: s.status.clone(), advisories: s.advisories.iter().cloned().collect(), rejected_by_host: s.rejected, dropped: s.dropped, failures: s.failures, last_error: s.last_error.clone() }
}

/// Grounded help / troubleshooting question. Runs the (short) HTTP call off the async runtime.
#[tauri::command]
pub async fn ai_ask(ai: State<'_, AiHandle>, question: String) -> Result<serde_json::Value, String> {
    let c = ai.0.clone().ok_or("AI layer is disabled")?;
    tauri::async_runtime::spawn_blocking(move || c.ask(&question)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn ai_alerts(ai: State<'_, AiHandle>) -> Result<serde_json::Value, String> {
    let c = ai.0.clone().ok_or("AI layer is disabled")?;
    tauri::async_runtime::spawn_blocking(move || c.alerts()).await.map_err(|e| e.to_string())?
}

/// Acknowledges an alert. The acknowledgement is journalled FIRST; if it cannot be logged it is not applied.
#[tauri::command]
pub async fn ai_acknowledge(ai: State<'_, AiHandle>, rec: State<'_, SharedRecorder>, sources: State<'_, SharedSourceManager>, key: String, operator: String) -> Result<bool, String> {
    let c = ai.0.clone().ok_or("AI layer is disabled")?;
    let src = source_manager::lock(&sources).active();
    rec.lock().unwrap_or_else(|p| p.into_inner()).record_operator_action(now_ms(), src, &operator, "alert_acknowledge", &key)?;
    tauri::async_runtime::spawn_blocking(move || c.acknowledge(&key, &operator)).await.map_err(|e| e.to_string())?
}

/// Generic operator action log (overrides, mode changes, manual notes). Actor is mandatory.
#[tauri::command]
pub fn log_operator_action(rec: State<'_, SharedRecorder>, sources: State<'_, SharedSourceManager>, actor: String, action: String, detail: String) -> Result<(), String> {
    let src = source_manager::lock(&sources).active();
    rec.lock().unwrap_or_else(|p| p.into_inner()).record_operator_action(now_ms(), src, &actor, &action, &detail)
}
