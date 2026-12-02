//! Connected-device inventory IPC shim.
//!
//! Logic and tests live in `hardware::devices`; this file only
//!  * exposes the current inventory (`devices_snapshot`), and
//!  * runs the 1 Hz poller that emits a `device-event` to every window
//!    whenever a project device is connected or disconnected.

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Emitter, State};

use crate::hardware::devices::{scan_usb, DeviceInfo, DeviceTracker};

pub type SharedDevices = Arc<Mutex<DeviceTracker>>;

/// Name of the Tauri event carrying a [`crate::hardware::devices::DeviceEvent`].
pub const DEVICE_EVENT: &str = "device-event";

#[tauri::command]
pub fn devices_snapshot(devices: State<'_, SharedDevices>) -> Result<Vec<DeviceInfo>, String> {
    let guard = devices.lock().map_err(|_| "device tracker lock poisoned".to_string())?;
    Ok(guard.snapshot())
}

/// Polls the USB bus once a second and announces hot-plug changes.
pub async fn device_poller(app: AppHandle, devices: SharedDevices) {
    loop {
        // USB enumeration can block (it talks to the OS), so keep it off the async threads.
        let scan = tokio::task::spawn_blocking(scan_usb).await.unwrap_or_default();
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let events = match devices.lock() {
            Ok(mut t) => t.update(scan, now_ms),
            Err(_) => Vec::new(),
        };
        for ev in events {
            if let Err(e) = app.emit(DEVICE_EVENT, &ev) {
                eprintln!("[devices] emit failed: {e}");
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}
