//! Append-only, hash-chained, segmented event journal.
//!
//! Line format (JSON, keys sorted):
//! `{"d":{..},"h":"<hex>","k":"track","p":"<prev hex>","q":42,"s":"hw","t":1765000000000}`
//! where `h = SHA-256(prev || "|" || q || "|" || t || "|" || k || "|" || s || "|" || compact(d))`.

use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::hardware::source_manager::FeedSource;
use crate::layers::sha256::sha256_hex;

pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    /// One aircraft position/state sample.
    Track,
    /// A received transmission (ADS-B frame, ACARS message, ...), incl. raw bytes.
    Transmission,
    /// Controller/pilot communication (text or reference to an audio clip).
    Communication,
    Alert,
    Advisory,
    OperatorAction,
    LayerHealth,
    Weather,
    RunwayCheck,
    AircraftInspection,
    System,
}

impl EventKind {
    pub fn code(self) -> &'static str {
        match self {
            EventKind::Track => "track",
            EventKind::Transmission => "tx",
            EventKind::Communication => "comm",
            EventKind::Alert => "alert",
            EventKind::Advisory => "advisory",
            EventKind::OperatorAction => "op",
            EventKind::LayerHealth => "health",
            EventKind::Weather => "wx",
            EventKind::RunwayCheck => "runway",
            EventKind::AircraftInspection => "inspect",
            EventKind::System => "sys",
        }
    }
}

/// An event before it is chained.
#[derive(Debug, Clone)]
pub struct Event {
    pub ts_ms: u64,
    pub kind: EventKind,
    pub source: FeedSource,
    pub data: Value,
}

impl Event {
    pub fn track(ts_ms: u64, source: FeedSource, icao24: &str, callsign: &str, lat: f64, lon: f64, alt_ft: f64, gs_kt: f64, trk_deg: f64, squawk: &str) -> Self {
        Self { ts_ms, kind: EventKind::Track, source, data: json!({"icao":icao24,"cs":callsign,"lat":lat,"lon":lon,"alt":alt_ft,"gs":gs_kt,"trk":trk_deg,"sq":squawk}) }
    }
    pub fn transmission(ts_ms: u64, source: FeedSource, proto: &str, icao24: &str, raw_hex: &str, rssi_dbfs: Option<f64>) -> Self {
        Self { ts_ms, kind: EventKind::Transmission, source, data: json!({"proto":proto,"icao":icao24,"raw":raw_hex,"rssi":rssi_dbfs}) }
    }
    pub fn communication(ts_ms: u64, source: FeedSource, channel: &str, direction: &str, text: &str, audio_ref: Option<&str>) -> Self {
        Self { ts_ms, kind: EventKind::Communication, source, data: json!({"ch":channel,"dir":direction,"text":text,"audio":audio_ref}) }
    }
    pub fn simple(ts_ms: u64, kind: EventKind, source: FeedSource, data: Value) -> Self {
        Self { ts_ms, kind, source, data }
    }
}

/// A chained record as stored on disk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub q: u64,
    pub t: u64,
    pub k: String,
    pub s: String,
    pub d: Value,
    pub p: String,
    pub h: String,
}

fn compute_hash(prev: &str, q: u64, t: u64, k: &str, s: &str, d: &Value) -> String {
    let body = serde_json::to_string(d).unwrap_or_default();
    sha256_hex(format!("{prev}|{q}|{t}|{k}|{s}|{body}").as_bytes()).to_string()
}

#[derive(Debug, Clone)]
pub struct JournalConfig {
    pub dir: PathBuf,
    /// Active segment is sealed (gzip) when it passes this size.
    pub max_segment_bytes: u64,
    /// Flush to the OS every N records (power-loss window); `sync()` forces fsync.
    pub flush_every: u32,
}

impl JournalConfig {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into(), max_segment_bytes: 32 * 1024 * 1024, flush_every: 64 }
    }
}

pub struct Journal {
    cfg: JournalConfig,
    file: File,
    seg_index: u32,
    seg_bytes: u64,
    next_seq: u64,
    prev_hash: String,
    since_flush: u32,
    /// Number of bytes cut from a torn tail when this journal was opened.
    pub recovered_bytes: u64,
}

fn seg_name(i: u32) -> String {
    format!("seg-{i:06}.ndjson")
}

fn list_segments(dir: &Path) -> std::io::Result<Vec<(u32, PathBuf, bool)>> {
    let mut v = Vec::new();
    for e in fs::read_dir(dir)? {
        let p = e?.path();
        let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
        if let Some(rest) = n.strip_prefix("seg-") {
            let (num, gz) = if let Some(x) = rest.strip_suffix(".ndjson.gz") { (x, true) } else if let Some(x) = rest.strip_suffix(".ndjson") { (x, false) } else { continue };
            if let Ok(i) = num.parse::<u32>() {
                v.push((i, p, gz));
            }
        }
    }
    v.sort_by_key(|x| x.0);
    Ok(v)
}

fn open_lines(path: &Path, gz: bool) -> std::io::Result<Box<dyn BufRead>> {
    let f = File::open(path)?;
    Ok(if gz { Box::new(BufReader::new(GzDecoder::new(f))) } else { Box::new(BufReader::new(f)) })
}

impl Journal {
    /// Opens (or creates) a journal, recovers from a torn last line, and
    /// resumes the chain. Fails if the existing chain is already broken: we
    /// refuse to append to evidence that has been tampered with.
    pub fn open(cfg: JournalConfig) -> std::io::Result<Self> {
        fs::create_dir_all(&cfg.dir)?;
        let segs = list_segments(&cfg.dir)?;
        let mut next_seq = 0u64;
        let mut prev = GENESIS.to_string();
        let mut seg_index = 0u32;
        let mut seg_bytes = 0u64;
        let mut recovered = 0u64;
        if let Some((idx, path, gz)) = segs.last().cloned() {
            // Verify the whole chain first (cheap relative to refusing bad data).
            let rep = verify_dir(&cfg.dir)?;
            if !rep.ok && rep.torn_tail_bytes == 0 {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("journal chain broken: {}", rep.reason)));
            }
            next_seq = rep.last_seq.map(|s| s + 1).unwrap_or(0);
            prev = rep.last_hash.clone().unwrap_or_else(|| GENESIS.to_string());
            if gz {
                seg_index = idx + 1;
            } else {
                seg_index = idx;
                if rep.torn_tail_bytes > 0 {
                    let len = fs::metadata(&path)?.len();
                    let keep = len - rep.torn_tail_bytes;
                    OpenOptions::new().write(true).open(&path)?.set_len(keep)?;
                    recovered = rep.torn_tail_bytes;
                }
                seg_bytes = fs::metadata(&path)?.len();
            }
        }
        let path = cfg.dir.join(seg_name(seg_index));
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        Ok(Self { cfg, file, seg_index, seg_bytes, next_seq, prev_hash: prev, since_flush: 0, recovered_bytes: recovered })
    }

    pub fn next_seq(&self) -> u64 {
        self.next_seq
    }
    pub fn head_hash(&self) -> &str {
        &self.prev_hash
    }

    pub fn append(&mut self, ev: &Event) -> std::io::Result<u64> {
        let q = self.next_seq;
        let k = ev.kind.code();
        let s = ev.source.code();
        let h = compute_hash(&self.prev_hash, q, ev.ts_ms, k, s, &ev.data);
        let rec = Record { q, t: ev.ts_ms, k: k.into(), s: s.into(), d: ev.data.clone(), p: self.prev_hash.clone(), h: h.clone() };
        let mut line = serde_json::to_string(&rec).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        line.push('\n');
        self.file.write_all(line.as_bytes())?;
        self.seg_bytes += line.len() as u64;
        self.next_seq += 1;
        self.prev_hash = h;
        self.since_flush += 1;
        if self.since_flush >= self.cfg.flush_every {
            self.file.flush()?;
            self.since_flush = 0;
        }
        if self.seg_bytes >= self.cfg.max_segment_bytes {
            self.rotate()?;
        }
        Ok(q)
    }

    /// Flush and fsync (call before shutdown and at safety-relevant moments).
    pub fn sync(&mut self) -> std::io::Result<()> {
        self.file.flush()?;
        self.file.sync_all()?;
        self.since_flush = 0;
        Ok(())
    }

    /// Seals the active segment (gzip) and starts a new one.
    pub fn rotate(&mut self) -> std::io::Result<()> {
        self.sync()?;
        let plain = self.cfg.dir.join(seg_name(self.seg_index));
        let gz_path = self.cfg.dir.join(format!("{}.gz", seg_name(self.seg_index)));
        let tmp = self.cfg.dir.join(format!("{}.gz.tmp", seg_name(self.seg_index)));
        {
            let mut enc = GzEncoder::new(File::create(&tmp)?, Compression::new(6));
            let mut src = File::open(&plain)?;
            std::io::copy(&mut src, &mut enc)?;
            enc.finish()?.sync_all()?;
        }
        fs::rename(&tmp, &gz_path)?; // atomic: a crash leaves either the plain or the gz segment (verify tolerates both)
        fs::remove_file(&plain)?;
        self.seg_index += 1;
        self.seg_bytes = 0;
        self.file = OpenOptions::new().create(true).append(true).open(self.cfg.dir.join(seg_name(self.seg_index)))?;
        Ok(())
    }
}

impl Drop for Journal {
    fn drop(&mut self) {
        let _ = self.file.flush();
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VerifyReport {
    pub ok: bool,
    pub segments: usize,
    pub records: u64,
    pub first_seq: Option<u64>,
    pub last_seq: Option<u64>,
    pub last_hash: Option<String>,
    pub reason: String,
    /// Bytes of an incomplete final line (a crash mid-write). Not tampering.
    pub torn_tail_bytes: u64,
}

/// Walks every segment in order and checks sequence continuity and the hash chain.
/// A single incomplete line at the very end of the newest segment is reported as
/// `torn_tail_bytes` (crash artefact) and does not fail the chain.
pub fn verify_dir(dir: &Path) -> std::io::Result<VerifyReport> {
    let segs = list_segments(dir)?;
    let mut rep = VerifyReport { ok: true, segments: segs.len(), ..Default::default() };
    let mut prev: Option<String> = None;
    let mut expect: Option<u64> = None;
    for (n, (_, path, gz)) in segs.iter().enumerate() {
        let is_last = n + 1 == segs.len();
        let mut rdr = open_lines(path, *gz)?;
        let mut line = String::new();
        loop {
            line.clear();
            let read = match rdr.read_line(&mut line) {
                Ok(0) => break,
                Ok(r) => r,
                Err(e) => {
                    rep.ok = false;
                    rep.reason = format!("read error in {}: {e}", path.display());
                    return Ok(rep);
                }
            };
            let complete = line.ends_with('\n');
            let parsed: Result<Record, _> = serde_json::from_str(line.trim_end());
            let rec = match parsed {
                Ok(r) if complete => r,
                _ => {
                    // Only the final line of the newest, unsealed segment may be torn.
                    let at_eof = { let mut probe = [0u8; 1]; rdr.read(&mut probe).map(|x| x == 0).unwrap_or(true) };
                    if is_last && !*gz && at_eof {
                        rep.torn_tail_bytes = read as u64;
                        rep.ok = false; // callers treat torn_tail_bytes>0 as recoverable
                        rep.reason = "torn final line".into();
                        return Ok(rep);
                    }
                    rep.ok = false;
                    rep.reason = format!("unparseable record in {}", path.display());
                    return Ok(rep);
                }
            };
            if let Some(e) = expect {
                if rec.q != e {
                    rep.ok = false;
                    rep.reason = format!("sequence gap: expected {e}, found {}", rec.q);
                    return Ok(rep);
                }
            }
            if let Some(p) = &prev {
                if &rec.p != p {
                    rep.ok = false;
                    rep.reason = format!("chain break at seq {}", rec.q);
                    return Ok(rep);
                }
            }
            if compute_hash(&rec.p, rec.q, rec.t, &rec.k, &rec.s, &rec.d) != rec.h {
                rep.ok = false;
                rep.reason = format!("record {} content does not match its hash", rec.q);
                return Ok(rep);
            }
            if rep.first_seq.is_none() {
                rep.first_seq = Some(rec.q);
            }
            rep.last_seq = Some(rec.q);
            rep.last_hash = Some(rec.h.clone());
            rep.records += 1;
            expect = Some(rec.q + 1);
            prev = Some(rec.h);
        }
    }
    Ok(rep)
}

/// Reads every record in order (callers should `verify_dir` first for evidence use).
pub fn read_all(dir: &Path) -> std::io::Result<Vec<Record>> {
    let mut out = Vec::new();
    for (_, path, gz) in list_segments(dir)? {
        for line in open_lines(&path, gz)?.lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            if let Ok(r) = serde_json::from_str::<Record>(&line) {
                out.push(r);
            }
        }
    }
    Ok(out)
}

/// Deletes the oldest *sealed* segments until the journal fits `max_total_bytes`.
/// Writes `PRUNED.json` with the last pruned sequence and hash so the audit
/// trail records exactly what was removed. The active segment is never touched.
pub fn prune_to_budget(dir: &Path, max_total_bytes: u64) -> std::io::Result<u32> {
    let segs = list_segments(dir)?;
    let mut total: u64 = segs.iter().map(|(_, p, _)| fs::metadata(p).map(|m| m.len()).unwrap_or(0)).sum();
    let mut removed = 0;
    for (n, (_, p, gz)) in segs.iter().enumerate() {
        if total <= max_total_bytes || n + 1 == segs.len() || !gz {
            break;
        }
        let size = fs::metadata(p)?.len();
        let last = open_lines(p, true)?.lines().filter_map(|l| l.ok()).filter_map(|l| serde_json::from_str::<Record>(&l).ok()).last();
        if let Some(r) = last {
            fs::write(dir.join("PRUNED.json"), serde_json::to_string_pretty(&json!({"last_pruned_seq": r.q, "last_pruned_hash": r.h}))?)?;
        }
        fs::remove_file(p)?;
        total = total.saturating_sub(size);
        removed += 1;
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ap-journal-{}-{}", std::process::id(), n));
        let _ = fs::remove_dir_all(&d);
        d
    }
    fn ev(i: u64) -> Event {
        Event::track(1_000 + i, FeedSource::Hardware, "abc123", "NGA101", 9.0 + i as f64 * 1e-3, 7.0, 3000.0, 150.0, 90.0, "1200")
    }

    #[test]
    fn chain_verifies_and_survives_reopen() {
        let d = tmp("a");
        let mut j = Journal::open(JournalConfig::new(&d)).unwrap();
        for i in 0..50 { j.append(&ev(i)).unwrap(); }
        j.sync().unwrap();
        drop(j);
        let mut j = Journal::open(JournalConfig::new(&d)).unwrap();
        assert_eq!(j.next_seq(), 50);
        j.append(&ev(50)).unwrap();
        j.sync().unwrap();
        let r = verify_dir(&d).unwrap();
        assert!(r.ok, "{}", r.reason);
        assert_eq!(r.records, 51);
        assert_eq!(read_all(&d).unwrap().len(), 51);
    }

    #[test]
    fn rotation_seals_segments_and_chain_spans_them() {
        let d = tmp("b");
        let mut cfg = JournalConfig::new(&d);
        cfg.max_segment_bytes = 2_000;
        let mut j = Journal::open(cfg.clone()).unwrap();
        for i in 0..100 { j.append(&ev(i)).unwrap(); }
        j.sync().unwrap();
        drop(j);
        let gz = list_segments(&d).unwrap().iter().filter(|s| s.2).count();
        assert!(gz >= 3, "expected several sealed segments, got {gz}");
        let r = verify_dir(&d).unwrap();
        assert!(r.ok && r.records == 100, "{r:?}");
        // reopen continues in a fresh segment
        let mut j = Journal::open(cfg).unwrap();
        j.append(&ev(100)).unwrap();
        j.sync().unwrap();
        assert!(verify_dir(&d).unwrap().ok);
    }

    #[test]
    fn torn_tail_is_recovered_not_treated_as_tampering() {
        let d = tmp("c");
        let mut j = Journal::open(JournalConfig::new(&d)).unwrap();
        for i in 0..10 { j.append(&ev(i)).unwrap(); }
        j.sync().unwrap();
        drop(j);
        let seg = d.join(seg_name(0));
        OpenOptions::new().append(true).open(&seg).unwrap().write_all(br#"{"q":10,"t":1,"k":"tra"#).unwrap();
        let rep = verify_dir(&d).unwrap();
        assert!(rep.torn_tail_bytes > 0);
        let mut j = Journal::open(JournalConfig::new(&d)).unwrap();
        assert!(j.recovered_bytes > 0);
        assert_eq!(j.next_seq(), 10);
        j.append(&ev(10)).unwrap();
        j.sync().unwrap();
        assert!(verify_dir(&d).unwrap().ok);
    }

    #[test]
    fn tampering_is_detected_and_append_refused() {
        let d = tmp("d");
        let mut j = Journal::open(JournalConfig::new(&d)).unwrap();
        for i in 0..10 { j.append(&ev(i)).unwrap(); }
        j.sync().unwrap();
        drop(j);
        let seg = d.join(seg_name(0));
        let text = fs::read_to_string(&seg).unwrap().replace("NGA101", "NGA999");
        fs::write(&seg, text).unwrap();
        let r = verify_dir(&d).unwrap();
        assert!(!r.ok && r.torn_tail_bytes == 0);
        assert!(r.reason.contains("hash") || r.reason.contains("chain"));
        assert!(Journal::open(JournalConfig::new(&d)).is_err());
    }

    #[test]
    fn deleted_record_is_a_sequence_gap() {
        let d = tmp("e");
        let mut j = Journal::open(JournalConfig::new(&d)).unwrap();
        for i in 0..6 { j.append(&ev(i)).unwrap(); }
        j.sync().unwrap();
        drop(j);
        let seg = d.join(seg_name(0));
        let lines: Vec<String> = fs::read_to_string(&seg).unwrap().lines().map(|s| s.to_string()).collect();
        let kept: Vec<&String> = lines.iter().enumerate().filter(|(i, _)| *i != 3).map(|(_, l)| l).collect();
        fs::write(&seg, kept.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
        let r = verify_dir(&d).unwrap();
        assert!(!r.ok && r.reason.contains("gap"), "{}", r.reason);
    }

    /// Writes a small mixed-provenance journal for the Python verifier's tests when
    /// `AEROPULSE_SAMPLE_DIR` is set (no-op otherwise). Keeps the Rust and Python hash
    /// definitions provably identical: `python-sidecar/tests/test_intelligence.py` verifies it.
    #[test]
    fn emit_sample_for_python_verifier() {
        let Ok(dir) = std::env::var("AEROPULSE_SAMPLE_DIR") else { return };
        let dir = PathBuf::from(dir);
        let _ = fs::remove_dir_all(&dir);
        let mut j = Journal::open(JournalConfig::new(&dir)).unwrap();
        for i in 0..5 { j.append(&ev(i)).unwrap(); }
        j.append(&Event::track(2_000, FeedSource::Simulated, "sim001", "SIM1", 9.1, 7.1, 2000.0, 120.0, 45.0, "1200")).unwrap();
        j.append(&Event::transmission(2_001, FeedSource::Hardware, "adsb", "abc123", "8d4840d6202cc371c32ce0576098", Some(-21.5))).unwrap();
        j.append(&Event::communication(2_002, FeedSource::Hardware, "121.9", "in", "Ünïcode ✓ test", None)).unwrap();
        j.sync().unwrap();
    }

    #[test]
    fn prune_keeps_active_segment_and_records_what_was_removed() {
        let d = tmp("f");
        let mut cfg = JournalConfig::new(&d);
        cfg.max_segment_bytes = 1_500;
        let mut j = Journal::open(cfg).unwrap();
        for i in 0..120 { j.append(&ev(i)).unwrap(); }
        j.sync().unwrap();
        drop(j);
        let removed = prune_to_budget(&d, 3_000).unwrap();
        assert!(removed > 0);
        assert!(d.join("PRUNED.json").exists());
        let r = verify_dir(&d).unwrap();
        assert!(r.ok, "chain from the first kept record must still verify: {}", r.reason);
        assert!(r.first_seq.unwrap() > 0);
    }
}
