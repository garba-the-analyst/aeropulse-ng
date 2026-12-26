//! Host runtime: owns the 60 Hz fusion loop, sidecar pump and window event
//! emission. Compiled only under the `tauri-host` feature.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::{AppHandle, Emitter};
use tokio::sync::mpsc;

use crate::engine::SurveillanceEngine;
use crate::commands::osint_cmd::SharedOsintCache;
use crate::hardware::source_manager::{self, FeedSource, SharedSourceManager};
use crate::hardware::replay::SharedReplay;
use crate::hardware::simulator::{IngestEvent, Simulator, SimulatorConfig};
use crate::sidecar::{encode_log_tracks, spawn as spawn_sidecar, SidecarConfig, SidecarEvent, SidecarHandle};

/// Telemetry bus event names shared with the TypeScript layer.
pub const EVT_SNAPSHOT: &str = "telemetry://snapshot";

/// Launches the surveillance loop against the provided windows.
/// `sim_enabled` gates the internal traffic simulator so recorded/OSINT
/// modes show only their own injectors (strict source separation).
pub fn start(
    app: AppHandle,
    engine: Arc<Mutex<SurveillanceEngine>>,
    replay: SharedReplay,
    osint_cache: SharedOsintCache,
    sources: SharedSourceManager,
    health: crate::layers::bridge::SharedHealth,
    recorder: crate::layers::bridge::SharedRecorder,
    ai: Option<Arc<crate::layers::ai_client::AiClient>>,
) {
    tauri::async_runtime::spawn(async move {
        let mut sim = Simulator::new(SimulatorConfig::default());
        let (sidecar, mut sidecar_rx): (
            Option<SidecarHandle>,
            Option<mpsc::Receiver<SidecarEvent>>,
        ) = match spawn_sidecar(&SidecarConfig::default()).await {
            Some((handle, rx)) => (Some(handle), Some(rx)),
            None => (None, None),
        };

        if let Some(s) = sidecar.as_ref() {
            use crate::sidecar::encode_init;
            s.send_raw(encode_init("aeropulse.duckdb")).await;
        }

        // Wall-clock anchor for the simulated RF timeline.
        let t0_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        // Engine time follows the monotonic wall clock. Previously it advanced a
        // fixed 16 ms per tick (60 Hz is 16.67 ms), running ~4 % slow and
        // drifting further from real UTC — fatal for real-time receiver frames
        // and replay pacing.
        let t_start = std::time::Instant::now();
        let mut sim_ms = t0_ms;
        let mut last_db_push_ms = t0_ms;
        let mut last_health_ms = 0u64;
        let mut last_ai_ms = 0u64;

        let mut ticker = tokio::time::interval(Duration::from_secs_f64(1.0 / 60.0));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                maybe_ev = async {
                    match sidecar_rx.as_mut() {
                        Some(rx) => rx.recv().await,
                        None => std::future::pending::<Option<SidecarEvent>>().await,
                    }
                } => {
                    match maybe_ev {
                        Some(SidecarEvent::Ready) => {
                            if let Ok(mut e)=engine.lock(){ e.set_sidecar_online(true); }
                        }
                        Some(SidecarEvent::Awos(obs)) => {
                            if let Ok(mut e)=engine.lock(){ e.ingest_awos(&obs); }
                        }
                        Some(SidecarEvent::DbAck{rows}) => {
                            if let Ok(mut e)=engine.lock(){ e.report_duckdb_rate(rows as f64); }
                        }
                        Some(SidecarEvent::Failed(msg)) => {
                            eprintln!("[sidecar] {msg}");
                        }
                        Some(SidecarEvent::Error { cmd, message }) => {
                            eprintln!("[sidecar] error cmd={cmd}: {message}");
                        }
                        None => {/* channel closed; keep looping */}
                    }
                }
                _ = ticker.tick() => {
                    // Strict feeds: internal sim runs only when enabled.
                    // Recorded/OSINT modes disable it via `sim_set_enabled`
                    // so the snapshot carries only replay/OSINT tracks.
                    let (active, epoch) = { let m = source_manager::lock(&sources); (m.active(), m.epoch()) };
                    let sim_on = active == FeedSource::Simulated;
                    let events: Vec<IngestEvent> = if sim_on {
                        sim.tick(1.0/60.0, sim_ms)
                    } else {
                        Vec::new()
                    };
                    // Drain replay/OSINT wired to engine now_ms (deterministic, not Instant::now())
                    // Only the active source's data is read at all; the rest is left untouched.
                    let replay_samples = if active == FeedSource::Recorded {
                        let v = crate::commands::replay_cmd::drain_replay_at(&replay, sim_ms);
                        if !v.is_empty() && !source_manager::lock(&sources).admit(FeedSource::Recorded, epoch, v.len()) { Vec::new() } else { v }
                    } else { Vec::new() };
                    let osint_samples = if active == FeedSource::Osint {
                        crate::commands::osint_cmd::drain_osint(&osint_cache)
                    } else { Vec::new() };
                    sim_ms = t0_ms.saturating_add(t_start.elapsed().as_millis() as u64);

                    let snapshot = {
                        let mut e = match engine.lock() { Ok(g)=>g, Err(p)=>p.into_inner() };
                        if !replay_samples.is_empty() {
                            e.ingest_replay(replay_samples, sim_ms);
                        }
                        if !osint_samples.is_empty() {
                            e.ingest_replay(osint_samples, sim_ms);
                        }
                        e.set_feed_label(active.code(), active.banner());
                        e.ingest(&events, sim_ms);
                        e.tick(sim_ms)
                    };

                    if let Err(e) = app.emit(EVT_SNAPSHOT, &*snapshot) {
                        eprintln!("[runtime] emit failed: {e}");
                    }

                    // Journal + health: never allowed to stall or panic the radar loop.
                    {
                        let mut rec = match recorder.lock() { Ok(g) => g, Err(p) => p.into_inner() };
                        rec.record(&snapshot, active, sim_ms);
                        if sim_ms.saturating_sub(last_health_ms) >= 1_000 {
                            last_health_ms = sim_ms;
                            rec.flush();
                            if let Ok(mut h) = health.lock() {
                                crate::layers::bridge::report_engine_health(&mut h, &snapshot, active, &rec, sim_ms);
                            }
                        }
                    }

                    // AI advisories: cheap trigger check twice a second; all I/O is on the AI worker thread.
                    if let Some(c) = ai.as_ref() {
                        if sim_ms.saturating_sub(last_ai_ms) >= 500 {
                            last_ai_ms = sim_ms;
                            c.observe(&snapshot, active, sim_ms);
                        }
                    }

                    if sim_ms.saturating_sub(last_db_push_ms) >= 2_000 {
                        last_db_push_ms = sim_ms;
                        if let Some(s)=sidecar.as_ref(){
                            s.send_raw(encode_log_tracks(&snapshot.tracks)).await;
                        }
                    }
                }
            }
        }
    });
}
