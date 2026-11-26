//! Live receiver feed: connects to a `dump1090`/`readsb` TCP port and turns
//! its stream into [`RawFrame`]s for the engine.
//!
//! Operational guarantees (the reason this is not "just a socket"):
//!  * **reconnects** with exponential backoff (default 1 s → 30 s) — the SDR
//!    box rebooting or the cable being pulled never needs an app restart;
//!  * **stale-link detection** — a half-open socket that stops delivering for
//!    `stale_after` is torn down and redialled;
//!  * **bounded** — frames cross a fixed-size channel; when the engine falls
//!    behind, frames are dropped *and counted* instead of buffering without limit;
//!  * **observable** — `LiveStats` exposes link state and counters for the UI.
//!
//! The hardware-facing side only ever yields bytes-as-received; the same
//! `decode_frame_with_cache` path used for simulator frames does the decoding.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};

use crate::hardware::frame_stream::{FrameFormat, FrameParser, RawFrame};
use crate::hardware::simulator::IngestEvent;

#[derive(Debug, Clone)]
pub struct LiveConfig {
    /// `host:port`, e.g. `127.0.0.1:30002` (AVR) or `127.0.0.1:30005` (BEAST).
    pub addr: String,
    pub format: FrameFormat,
    /// Frames buffered between the socket task and the engine tick.
    pub channel_capacity: usize,
    pub connect_timeout: Duration,
    /// Tear the link down if no bytes arrive for this long.
    pub stale_after: Duration,
    pub backoff_min: Duration,
    pub backoff_max: Duration,
}

impl LiveConfig {
    pub fn new(addr: impl Into<String>, format: FrameFormat) -> Self {
        Self {
            addr: addr.into(),
            format,
            channel_capacity: 8192,
            connect_timeout: Duration::from_secs(5),
            stale_after: Duration::from_secs(15),
            backoff_min: Duration::from_secs(1),
            backoff_max: Duration::from_secs(30),
        }
    }

    /// Parses `tcp://host:port` or bare `host:port`.
    pub fn parse_addr(s: &str) -> Result<String, String> {
        let a = s.strip_prefix("tcp://").unwrap_or(s).trim();
        let (host, port) = a.rsplit_once(':').ok_or_else(|| format!("expected host:port, got '{s}'"))?;
        if host.is_empty() {
            return Err("empty host".into());
        }
        port.parse::<u16>().map_err(|_| format!("invalid port '{port}'"))?;
        Ok(a.to_string())
    }
}

#[derive(Debug, Default)]
struct Shared {
    connected: AtomicBool,
    connects: AtomicU64,
    disconnects: AtomicU64,
    frames: AtomicU64,
    malformed: AtomicU64,
    dropped_backpressure: AtomicU64,
    bytes: AtomicU64,
}

/// Point-in-time view for status displays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveStats {
    pub connected: bool,
    pub connects: u64,
    pub disconnects: u64,
    pub frames: u64,
    pub malformed: u64,
    pub dropped_backpressure: u64,
    pub bytes: u64,
}

pub struct LiveFeed {
    rx: mpsc::Receiver<RawFrame>,
    shared: Arc<Shared>,
    stop: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl LiveFeed {
    /// Spawns the socket task. Must be called from inside a Tokio runtime.
    pub fn start(cfg: LiveConfig) -> LiveFeed {
        let (tx, rx) = mpsc::channel(cfg.channel_capacity.max(1));
        let (stop, stop_rx) = watch::channel(false);
        let shared = Arc::new(Shared::default());
        let task = tokio::spawn(run(cfg, tx, shared.clone(), stop_rx));
        LiveFeed { rx, shared, stop, task }
    }

    /// Non-blocking: up to `max` frames that arrived since the last call.
    pub fn drain(&mut self, max: usize) -> Vec<RawFrame> {
        let mut out = Vec::new();
        while out.len() < max {
            match self.rx.try_recv() {
                Ok(f) => out.push(f),
                Err(_) => break,
            }
        }
        out
    }

    pub fn stats(&self) -> LiveStats {
        let s = &self.shared;
        LiveStats {
            connected: s.connected.load(Ordering::Relaxed),
            connects: s.connects.load(Ordering::Relaxed),
            disconnects: s.disconnects.load(Ordering::Relaxed),
            frames: s.frames.load(Ordering::Relaxed),
            malformed: s.malformed.load(Ordering::Relaxed),
            dropped_backpressure: s.dropped_backpressure.load(Ordering::Relaxed),
            bytes: s.bytes.load(Ordering::Relaxed),
        }
    }

    /// Stops the socket task and waits for it.
    pub async fn stop(self) {
        let _ = self.stop.send(true);
        let _ = self.task.await;
    }
}

/// Wraps received frames as engine ingest events (decoding happens engine-side).
pub fn frames_to_events(frames: Vec<RawFrame>) -> Vec<IngestEvent> {
    frames.into_iter().map(|f| IngestEvent::Raw1090Frame(f.bytes)).collect()
}

async fn run(cfg: LiveConfig, tx: mpsc::Sender<RawFrame>, shared: Arc<Shared>, mut stop: watch::Receiver<bool>) {
    let mut backoff = cfg.backoff_min;
    loop {
        if *stop.borrow() {
            return;
        }
        let dial = tokio::time::timeout(cfg.connect_timeout, TcpStream::connect(&cfg.addr));
        let stream = tokio::select! {
            _ = stop.changed() => return,
            r = dial => match r { Ok(Ok(s)) => Some(s), _ => None },
        };
        if let Some(mut stream) = stream {
            shared.connected.store(true, Ordering::Relaxed);
            shared.connects.fetch_add(1, Ordering::Relaxed);
            backoff = cfg.backoff_min; // a successful dial resets the penalty
            let mut parser = FrameParser::new(cfg.format);
            let mut buf = vec![0u8; 16 * 1024];
            let mut last_malformed = 0u64;
            let closed = loop {
                let read = tokio::select! {
                    _ = stop.changed() => break true,
                    r = tokio::time::timeout(cfg.stale_after, stream.read(&mut buf)) => r,
                };
                match read {
                    Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break false, // EOF, error, or stale
                    Ok(Ok(n)) => {
                        shared.bytes.fetch_add(n as u64, Ordering::Relaxed);
                        for f in parser.feed(&buf[..n]) {
                            match tx.try_send(f) {
                                Ok(()) => {
                                    shared.frames.fetch_add(1, Ordering::Relaxed);
                                }
                                Err(mpsc::error::TrySendError::Full(_)) => {
                                    shared.dropped_backpressure.fetch_add(1, Ordering::Relaxed);
                                }
                                Err(mpsc::error::TrySendError::Closed(_)) => {
                                    shared.connected.store(false, Ordering::Relaxed);
                                    return; // consumer gone
                                }
                            }
                        }
                        let m = parser.stats().malformed;
                        shared.malformed.fetch_add(m - last_malformed, Ordering::Relaxed);
                        last_malformed = m;
                    }
                }
            };
            shared.connected.store(false, Ordering::Relaxed);
            shared.disconnects.fetch_add(1, Ordering::Relaxed);
            if closed {
                return;
            }
        }
        tokio::select! {
            _ = stop.changed() => return,
            _ = tokio::time::sleep(backoff) => {}
        }
        backoff = (backoff * 2).min(cfg.backoff_max);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::frame_stream::{encode_avr, encode_beast};
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    fn frame() -> RawFrame {
        RawFrame {
            bytes: vec![0x8D, 0x48, 0x40, 0xD6, 0x20, 0x2C, 0xC3, 0x71, 0xC3, 0x2C, 0xE0, 0x57, 0x60, 0x98],
            mlat_ticks: None,
            signal: None,
        }
    }

    fn fast(addr: String, fmt: FrameFormat) -> LiveConfig {
        let mut c = LiveConfig::new(addr, fmt);
        c.backoff_min = Duration::from_millis(20);
        c.backoff_max = Duration::from_millis(80);
        c.stale_after = Duration::from_millis(400);
        c
    }

    async fn wait_for<F: FnMut() -> bool>(mut f: F) -> bool {
        for _ in 0..200 {
            if f() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        false
    }

    #[test]
    fn address_parsing() {
        assert_eq!(LiveConfig::parse_addr("tcp://127.0.0.1:30002").unwrap(), "127.0.0.1:30002");
        assert_eq!(LiveConfig::parse_addr("pi.local:30005").unwrap(), "pi.local:30005");
        assert!(LiveConfig::parse_addr("nohost").is_err());
        assert!(LiveConfig::parse_addr(":30002").is_err());
        assert!(LiveConfig::parse_addr("h:99999").is_err());
        assert!(LiveConfig::parse_addr("h:abc").is_err());
    }

    #[tokio::test]
    async fn receives_avr_frames_from_a_fake_receiver() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            for _ in 0..5 {
                s.write_all(encode_avr(&frame()).as_bytes()).await.unwrap();
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        });
        let mut feed = LiveFeed::start(fast(addr, FrameFormat::Avr));
        let mut got = Vec::new();
        assert!(wait_for(|| { got.extend(feed.drain(100)); got.len() >= 5 }).await);
        assert!(feed.stats().connected);
        assert_eq!(feed.stats().frames, 5);
        assert_eq!(frames_to_events(got).len(), 5);
        feed.stop().await;
    }

    #[tokio::test]
    async fn receives_beast_frames() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut f = frame();
            f.mlat_ticks = Some(0x1A1A);
            f.signal = Some(0x1A);
            s.write_all(&encode_beast(&f)).await.unwrap();
            tokio::time::sleep(Duration::from_secs(2)).await;
        });
        let mut feed = LiveFeed::start(fast(addr, FrameFormat::Beast));
        let mut got = Vec::new();
        assert!(wait_for(|| { got.extend(feed.drain(10)); !got.is_empty() }).await);
        assert_eq!(got[0].mlat_ticks, Some(0x1A1A));
        feed.stop().await;
    }

    #[tokio::test]
    async fn reconnects_after_the_receiver_drops_the_link() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            // first connection: one frame then hang up
            let (mut s, _) = l.accept().await.unwrap();
            s.write_all(encode_avr(&frame()).as_bytes()).await.unwrap();
            drop(s);
            // second connection: another frame
            let (mut s, _) = l.accept().await.unwrap();
            s.write_all(encode_avr(&frame()).as_bytes()).await.unwrap();
            tokio::time::sleep(Duration::from_secs(2)).await;
        });
        let mut feed = LiveFeed::start(fast(addr, FrameFormat::Avr));
        let mut n = 0;
        assert!(wait_for(|| { n += feed.drain(10).len(); n >= 2 }).await, "got {n}");
        let st = feed.stats();
        assert!(st.connects >= 2 && st.disconnects >= 1, "{st:?}");
        feed.stop().await;
    }

    #[tokio::test]
    async fn keeps_retrying_while_nothing_listens_then_connects() {
        // reserve a port, close it, start the feed, and only then bring the server up
        let probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = probe.local_addr().unwrap().to_string();
        drop(probe);
        let mut feed = LiveFeed::start(fast(addr.clone(), FrameFormat::Avr));
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(!feed.stats().connected);
        let l = TcpListener::bind(&addr).await.unwrap();
        tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            s.write_all(encode_avr(&frame()).as_bytes()).await.unwrap();
            tokio::time::sleep(Duration::from_secs(2)).await;
        });
        let mut n = 0;
        assert!(wait_for(|| { n += feed.drain(10).len(); n >= 1 }).await);
        feed.stop().await;
    }

    #[tokio::test]
    async fn stale_link_is_torn_down_and_redialled() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            // accept and stay silent twice: the feed must hang up (stale) and come back
            let (_a, _) = l.accept().await.unwrap();
            let (_b, _) = l.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(3)).await;
        });
        let feed = LiveFeed::start(fast(addr, FrameFormat::Avr));
        assert!(wait_for(|| feed.stats().connects >= 2).await, "{:?}", feed.stats());
        feed.stop().await;
    }

    #[tokio::test]
    async fn backpressure_drops_are_counted_not_buffered() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let burst: String = (0..200).map(|_| encode_avr(&frame())).collect();
            s.write_all(burst.as_bytes()).await.unwrap();
            tokio::time::sleep(Duration::from_secs(2)).await;
        });
        let mut cfg = fast(addr, FrameFormat::Avr);
        cfg.channel_capacity = 10;
        let mut feed = LiveFeed::start(cfg);
        // do not drain: the channel must cap at 10 and count the rest
        assert!(wait_for(|| feed.stats().dropped_backpressure > 0).await);
        let st = feed.stats();
        assert_eq!(st.frames + st.dropped_backpressure, 200, "{st:?}");
        assert_eq!(feed.drain(1000).len(), 10);
        feed.stop().await;
    }

    #[tokio::test]
    async fn malformed_lines_are_counted_and_do_not_break_the_link() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            s.write_all(b"garbage\n*ZZ;\n").await.unwrap();
            s.write_all(encode_avr(&frame()).as_bytes()).await.unwrap();
            tokio::time::sleep(Duration::from_secs(2)).await;
        });
        let mut feed = LiveFeed::start(fast(addr, FrameFormat::Avr));
        let mut n = 0;
        assert!(wait_for(|| { n += feed.drain(10).len(); n >= 1 }).await);
        assert_eq!(feed.stats().malformed, 2);
        feed.stop().await;
    }

    #[tokio::test]
    async fn stop_is_prompt_even_while_connecting() {
        // unroutable address: connect would hang until the timeout
        let mut cfg = fast("10.255.255.1:30002".into(), FrameFormat::Avr);
        cfg.connect_timeout = Duration::from_secs(30);
        let feed = LiveFeed::start(cfg);
        tokio::time::sleep(Duration::from_millis(50)).await;
        let t = std::time::Instant::now();
        feed.stop().await;
        assert!(t.elapsed() < Duration::from_secs(2));
    }
}
