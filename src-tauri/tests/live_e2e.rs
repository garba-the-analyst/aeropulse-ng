//! End-to-end: simulator RF frames → AVR over a real TCP socket → LiveFeed →
//! engine → tracks. Exercises the exact path a dump1090/readsb receiver uses,
//! with no mocks between the socket and the decoder.

use std::time::Duration;

use aeropulse_ng::engine::{EngineConfig, SurveillanceEngine};
use aeropulse_ng::hardware::frame_stream::{encode_avr, encode_beast, FrameFormat, RawFrame};
use aeropulse_ng::hardware::live_feed::{frames_to_events, LiveConfig, LiveFeed};
use aeropulse_ng::hardware::simulator::{IngestEvent, Simulator, SimulatorConfig};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

/// Collects ~60 s of simulated 1090 MHz frames (only the Mode S ones).
fn simulated_frames() -> Vec<RawFrame> {
    let mut sim = Simulator::new(SimulatorConfig::default());
    let mut out = Vec::new();
    let mut t = 1_700_000_000_000u64;
    for _ in 0..240 {
        for ev in sim.tick(0.25, t) {
            if let IngestEvent::Raw1090Frame(b) = ev {
                out.push(RawFrame { bytes: b, mlat_ticks: None, signal: None });
            }
        }
        t += 250;
    }
    out
}

async fn run_through_socket(format: FrameFormat) -> (usize, u64) {
    let frames = simulated_frames();
    assert!(frames.len() > 100, "simulator produced {} frames", frames.len());
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap().to_string();
    let wire: Vec<u8> = frames
        .iter()
        .flat_map(|f| match format {
            FrameFormat::Avr => encode_avr(f).into_bytes(),
            FrameFormat::Beast => encode_beast(f),
        })
        .collect();
    tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        s.write_all(&wire).await.unwrap();
        tokio::time::sleep(Duration::from_secs(3)).await;
    });

    let mut cfg = LiveConfig::new(addr, format);
    cfg.channel_capacity = 100_000;
    let mut feed = LiveFeed::start(cfg);
    let mut got = Vec::new();
    for _ in 0..300 {
        got.extend(feed.drain(100_000));
        if got.len() >= frames.len() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(got.len(), frames.len(), "every frame must survive the wire");
    assert_eq!(feed.stats().malformed, 0);
    feed.stop().await;

    let mut engine = SurveillanceEngine::new(EngineConfig::default());
    let t = 1_700_000_000_000u64;
    engine.ingest(&frames_to_events(got), t);
    let snap = engine.tick(t + 16);
    (snap.tracks.len(), engine.dropped_events())
}

#[tokio::test]
async fn avr_socket_to_engine_builds_tracks() {
    let (tracks, dropped) = run_through_socket(FrameFormat::Avr).await;
    assert!(tracks > 0, "no tracks from live AVR stream");
    assert_eq!(dropped, 0);
}

#[tokio::test]
async fn beast_socket_to_engine_builds_tracks() {
    let (tracks, _) = run_through_socket(FrameFormat::Beast).await;
    assert!(tracks > 0, "no tracks from live BEAST stream");
}
