//! Raw Mode S frame stream parsers for receiver software output.
//!
//! `dump1090` / `readsb` / `dump1090-fa` expose demodulated frames on TCP:
//!   * **AVR**   (readsb `--net-ro-port`, dump1090 port 30002): ASCII lines
//!     `*8D4840D6202CC371C32CE0576098;` — or `@<12-hex MLAT clock><frame>;`.
//!   * **BEAST** (port 30005 / 30105): binary, `0x1A` + type + 6-byte 12 MHz
//!     MLAT clock + 1-byte signal level + payload, with `0x1A` doubled inside data.
//!
//! Both parsers are *incremental* (TCP delivers arbitrary chunks), bounded
//! (a peer that never sends a terminator cannot grow memory), and resync on
//! garbage instead of failing — a flaky USB dongle or half-open socket must
//! degrade the picture, never crash the engine.

/// One received Mode S frame, bytes exactly as on the air (7 or 14 bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawFrame {
    pub bytes: Vec<u8>,
    /// Receiver MLAT counter (12 MHz ticks, 48-bit) when the format carries one.
    /// This is the *receiver's* clock — not UTC; do not use it as wall time.
    pub mlat_ticks: Option<u64>,
    /// Receiver signal level byte (BEAST only; scale is receiver-specific).
    pub signal: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameFormat {
    Avr,
    Beast,
}

impl FrameFormat {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "avr" | "raw" => Some(Self::Avr),
            "beast" => Some(Self::Beast),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StreamStats {
    /// Frames accepted (length consistent with DF).
    pub frames: u64,
    /// Frames rejected: bad hex, wrong length for the DF, framing errors.
    pub malformed: u64,
    /// Well-formed but not Mode S (e.g. Mode A/C) — ignored on purpose.
    pub unsupported: u64,
    /// Bytes thrown away while hunting for the next frame boundary.
    pub bytes_discarded: u64,
}

/// A Mode S frame is long (112 bit) when DF bit 4 is set (DF16..24), else short.
fn expected_len(first_byte: u8) -> usize {
    if (first_byte >> 3) & 0x10 != 0 {
        14
    } else {
        7
    }
}

/// True when `bytes` is a plausible Mode S frame (right length for its DF).
pub fn is_plausible_frame(bytes: &[u8]) -> bool {
    matches!(bytes.len(), 7 | 14) && expected_len(bytes[0]) == bytes.len()
}

// ============================ AVR ====================================

/// Longest AVR line we will buffer without seeing a newline.
const AVR_MAX_PENDING: usize = 4096;

#[derive(Debug, Default)]
pub struct AvrParser {
    pending: Vec<u8>,
    stats: StreamStats,
}

impl AvrParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn stats(&self) -> StreamStats {
        self.stats
    }

    /// Feeds a chunk; returns every complete, valid frame it finished.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<RawFrame> {
        let mut out = Vec::new();
        self.pending.extend_from_slice(chunk);
        while let Some(nl) = self.pending.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=nl).collect();
            self.parse_line(&line, &mut out);
        }
        if self.pending.len() > AVR_MAX_PENDING {
            self.stats.bytes_discarded += self.pending.len() as u64;
            self.stats.malformed += 1;
            self.pending.clear();
        }
        out
    }

    fn parse_line(&mut self, line: &[u8], out: &mut Vec<RawFrame>) {
        let text = match std::str::from_utf8(line) {
            Ok(t) => t.trim(),
            Err(_) => {
                self.stats.malformed += 1;
                return;
            }
        };
        if text.is_empty() {
            return;
        }
        let (mlat, body) = if let Some(rest) = text.strip_prefix('@') {
            // @ + 12 hex clock + frame hex + ;
            let rest = rest.trim_end_matches(';');
            if rest.len() < 12 {
                self.stats.malformed += 1;
                return;
            }
            let (ts, frame) = rest.split_at(12);
            match u64::from_str_radix(ts, 16) {
                Ok(v) => (Some(v), frame),
                Err(_) => {
                    self.stats.malformed += 1;
                    return;
                }
            }
        } else if let Some(rest) = text.strip_prefix('*') {
            (None, rest.trim_end_matches(';'))
        } else {
            self.stats.malformed += 1;
            return;
        };
        match body.len() {
            4 => {
                self.stats.unsupported += 1; // Mode A/C
                return;
            }
            14 | 28 => {}
            _ => {
                self.stats.malformed += 1;
                return;
            }
        }
        match decode_hex(body) {
            Some(bytes) if is_plausible_frame(&bytes) => {
                self.stats.frames += 1;
                out.push(RawFrame { bytes, mlat_ticks: mlat, signal: None });
            }
            _ => self.stats.malformed += 1,
        }
    }
}

fn decode_hex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    let b = s.as_bytes();
    let nib = |c: u8| -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    };
    b.chunks(2).map(|p| Some(nib(p[0])? << 4 | nib(p[1])?)).collect()
}

// ============================ BEAST ==================================

const ESC: u8 = 0x1A;
/// Largest un-parsed backlog we keep (one maximal escaped frame is < 50 bytes).
const BEAST_MAX_PENDING: usize = 64 * 1024;

#[derive(Debug, Default)]
pub struct BeastParser {
    pending: Vec<u8>,
    stats: StreamStats,
}

enum Step {
    /// Parsed a record, consumed `n` bytes.
    Done(usize, Option<RawFrame>),
    /// Need more bytes.
    Wait,
    /// Framing error: discard `n` bytes and resync.
    Resync(usize),
}

impl BeastParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn stats(&self) -> StreamStats {
        self.stats
    }

    pub fn feed(&mut self, chunk: &[u8]) -> Vec<RawFrame> {
        let mut out = Vec::new();
        self.pending.extend_from_slice(chunk);
        let mut pos = 0usize;
        loop {
            // find next ESC
            match self.pending[pos..].iter().position(|&b| b == ESC) {
                None => {
                    self.stats.bytes_discarded += (self.pending.len() - pos) as u64;
                    pos = self.pending.len();
                    break;
                }
                Some(skip) => {
                    self.stats.bytes_discarded += skip as u64;
                    pos += skip;
                }
            }
            match Self::parse_at(&self.pending[pos..]) {
                Step::Wait => break,
                Step::Resync(n) => {
                    self.stats.malformed += 1;
                    self.stats.bytes_discarded += n as u64;
                    pos += n.max(1);
                }
                Step::Done(n, frame) => {
                    pos += n;
                    match frame {
                        Some(f) => {
                            self.stats.frames += 1;
                            out.push(f);
                        }
                        None => self.stats.unsupported += 1,
                    }
                }
            }
        }
        self.pending.drain(..pos);
        if self.pending.len() > BEAST_MAX_PENDING {
            self.stats.bytes_discarded += self.pending.len() as u64;
            self.pending.clear();
        }
        out
    }

    /// `buf[0]` is an ESC. Returns what to do with the bytes starting there.
    fn parse_at(buf: &[u8]) -> Step {
        if buf.len() < 2 {
            return Step::Wait;
        }
        let payload = match buf[1] {
            b'1' => 2,  // Mode A/C
            b'2' => 7,  // Mode S short
            b'3' => 14, // Mode S long
            ESC => return Step::Resync(1), // stray doubled ESC outside a record
            _ => return Step::Resync(1),
        };
        let need = 6 + 1 + payload; // timestamp + signal + message
        let mut data = Vec::with_capacity(need);
        let mut i = 2usize;
        while data.len() < need {
            if i >= buf.len() {
                return Step::Wait;
            }
            if buf[i] == ESC {
                if i + 1 >= buf.len() {
                    return Step::Wait; // could be the first half of an escaped ESC
                }
                if buf[i + 1] != ESC {
                    return Step::Resync(i); // new record started mid-frame
                }
                data.push(ESC);
                i += 2;
            } else {
                data.push(buf[i]);
                i += 1;
            }
        }
        if payload == 2 {
            return Step::Done(i, None);
        }
        let ticks = data[..6].iter().fold(0u64, |a, &b| (a << 8) | b as u64);
        let signal = data[6];
        let bytes = data[7..].to_vec();
        if !is_plausible_frame(&bytes) {
            // length/DF mismatch: record boundary was fine, content is corrupt
            return Step::Resync(i);
        }
        Step::Done(i, Some(RawFrame { bytes, mlat_ticks: Some(ticks), signal: Some(signal) }))
    }
}

/// Format-agnostic wrapper so callers hold one parser type.
#[derive(Debug)]
pub enum FrameParser {
    Avr(AvrParser),
    Beast(BeastParser),
}

impl FrameParser {
    pub fn new(format: FrameFormat) -> Self {
        match format {
            FrameFormat::Avr => Self::Avr(AvrParser::new()),
            FrameFormat::Beast => Self::Beast(BeastParser::new()),
        }
    }
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<RawFrame> {
        match self {
            Self::Avr(p) => p.feed(chunk),
            Self::Beast(p) => p.feed(chunk),
        }
    }
    pub fn stats(&self) -> StreamStats {
        match self {
            Self::Avr(p) => p.stats(),
            Self::Beast(p) => p.stats(),
        }
    }
}

/// Test/diagnostic helper: encode a frame as a BEAST record (escaping 0x1A).
pub fn encode_beast(frame: &RawFrame) -> Vec<u8> {
    let mut out = vec![ESC, if frame.bytes.len() == 7 { b'2' } else { b'3' }];
    let ticks = frame.mlat_ticks.unwrap_or(0);
    let mut body: Vec<u8> = (0..6).rev().map(|i| (ticks >> (8 * i)) as u8).collect();
    body.push(frame.signal.unwrap_or(0));
    body.extend_from_slice(&frame.bytes);
    for b in body {
        out.push(b);
        if b == ESC {
            out.push(ESC);
        }
    }
    out
}

/// Test/diagnostic helper: encode a frame as an AVR line.
pub fn encode_avr(frame: &RawFrame) -> String {
    let hex: String = frame.bytes.iter().map(|b| format!("{b:02X}")).collect();
    match frame.mlat_ticks {
        Some(t) => format!("@{:012X}{};\n", t & 0xFFFF_FFFF_FFFF, hex),
        None => format!("*{hex};\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::mode_s_decoder::{decode_frame, DecodedMessage};

    // pyModeS reference frame: DF17 identification, ICAO 4840D6, callsign KLM1023
    const KLM: &str = "8D4840D6202CC371C32CE0576098";

    fn klm() -> RawFrame {
        RawFrame { bytes: decode_hex(KLM).unwrap(), mlat_ticks: None, signal: None }
    }

    #[test]
    fn avr_parses_plain_and_mlat_lines_and_decodes_for_real() {
        let mut p = AvrParser::new();
        let input = format!("*{KLM};\r\n@0000000F4240{KLM};\n*5DA4840D600000;\n");
        let f = p.feed(input.as_bytes());
        assert_eq!(f.len(), 3);
        assert_eq!(f[0].mlat_ticks, None);
        assert_eq!(f[1].mlat_ticks, Some(1_000_000));
        assert_eq!(f[2].bytes.len(), 7);
        match decode_frame(&f[0].bytes).expect("decodes").message {
            DecodedMessage::Identity { callsign, icao24, .. } => {
                assert_eq!(icao24, 0x4840D6);
                assert_eq!(callsign.trim(), "KLM1023");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn avr_handles_chunks_split_anywhere() {
        let whole = format!("*{KLM};\n*{KLM};\n");
        for cut in 1..whole.len() {
            let mut p = AvrParser::new();
            let mut n = p.feed(&whole.as_bytes()[..cut]).len();
            n += p.feed(&whole.as_bytes()[cut..]).len();
            assert_eq!(n, 2, "cut at {cut}");
        }
    }

    #[test]
    fn avr_rejects_bad_hex_length_df_mismatch_and_noise() {
        let mut p = AvrParser::new();
        let input = "*8D4840D6202CC371C32CE057609;\n\
                     *ZZ4840D6202CC371C32CE0576098;\n\
                     *8D4840D6202C;\n\
                     *0A4840D6202CC3;\n\
                     hello world\n\
                     *\n";
        // 4th line: DF1 (short) but only... 14 hex = 7 bytes -> valid short; count it
        let f = p.feed(input.as_bytes());
        let s = p.stats();
        assert_eq!(f.len(), 1, "{s:?}");
        assert_eq!(s.malformed, 5, "{s:?}");
    }

    #[test]
    fn avr_df_length_consistency_is_enforced() {
        let mut p = AvrParser::new();
        // DF17 header (long) but only 7 bytes of data
        assert!(p.feed(b"*8D4840D6202CC3;\n").is_empty());
        // DF11 header (short) padded to 14 bytes
        assert!(p.feed(b"*5D4840D6202CC371C32CE0576098;\n").is_empty());
        assert_eq!(p.stats().malformed, 2);
    }

    #[test]
    fn avr_mode_ac_is_counted_unsupported_not_malformed() {
        let mut p = AvrParser::new();
        assert!(p.feed(b"*1234;\n").is_empty());
        assert_eq!(p.stats().unsupported, 1);
        assert_eq!(p.stats().malformed, 0);
    }

    #[test]
    fn avr_bounds_memory_when_no_newline_ever_arrives() {
        let mut p = AvrParser::new();
        for _ in 0..100 {
            p.feed(&[b'A'; 512]);
        }
        assert!(p.pending.len() <= AVR_MAX_PENDING + 512);
        assert!(p.stats().bytes_discarded > 0);
        // and it still works afterwards
        assert_eq!(p.feed(format!("\n*{KLM};\n").as_bytes()).len(), 1);
    }

    #[test]
    fn beast_roundtrip_including_escaped_bytes() {
        let mut frames = vec![klm()];
        // timestamp and signal containing 0x1A force escaping
        frames.push(RawFrame { bytes: decode_hex(KLM).unwrap(), mlat_ticks: Some(0x1A1A_1A1A_1A1A), signal: Some(0x1A) });
        // payload containing 0x1A
        let mut b = decode_hex(KLM).unwrap();
        b[3] = 0x1A;
        frames.push(RawFrame { bytes: b, mlat_ticks: Some(7), signal: Some(200) });
        let mut wire = Vec::new();
        for f in &frames {
            wire.extend(encode_beast(f));
        }
        let mut p = BeastParser::new();
        let got = p.feed(&wire);
        assert_eq!(got.len(), 3);
        assert_eq!(got[1].mlat_ticks, Some(0x1A1A_1A1A_1A1A));
        assert_eq!(got[1].signal, Some(0x1A));
        assert_eq!(got[2].bytes, frames[2].bytes);
        assert_eq!(p.stats().malformed, 0);
    }

    #[test]
    fn beast_handles_chunks_split_at_every_byte() {
        let mut wire = Vec::new();
        for i in 0..3u64 {
            let mut f = klm();
            f.mlat_ticks = Some(0x1A00 + i);
            f.signal = Some(0x1A);
            wire.extend(encode_beast(&f));
        }
        for cut in 1..wire.len() {
            let mut p = BeastParser::new();
            let mut n = p.feed(&wire[..cut]).len();
            n += p.feed(&wire[cut..]).len();
            assert_eq!(n, 3, "cut at {cut}");
        }
    }

    #[test]
    fn beast_resyncs_after_garbage_and_truncated_records() {
        let mut wire = vec![0x00, 0x01, 0x02, 0xFF];
        wire.extend(encode_beast(&klm()));
        wire.extend_from_slice(&[ESC, b'3', 1, 2, 3]); // truncated record...
        wire.extend(encode_beast(&klm())); // ...interrupted by a fresh one
        wire.extend_from_slice(&[ESC, 0x77]); // unknown record type
        wire.extend(encode_beast(&klm()));
        let mut p = BeastParser::new();
        let got = p.feed(&wire);
        assert_eq!(got.len(), 3, "{:?}", p.stats());
        assert!(p.stats().malformed >= 1);
        assert!(p.stats().bytes_discarded > 0);
    }

    #[test]
    fn beast_mode_ac_is_skipped_cleanly() {
        let mut wire = vec![ESC, b'1', 0, 0, 0, 0, 0, 1, 50, 0x12, 0x34];
        wire.extend(encode_beast(&klm()));
        let mut p = BeastParser::new();
        assert_eq!(p.feed(&wire).len(), 1);
        assert_eq!(p.stats().unsupported, 1);
    }

    #[test]
    fn beast_rejects_df_length_mismatch() {
        // short record type '2' carrying a DF17 first byte
        let mut wire = vec![ESC, b'2', 0, 0, 0, 0, 0, 1, 50];
        wire.extend_from_slice(&[0x8D, 1, 2, 3, 4, 5, 6]);
        let mut p = BeastParser::new();
        assert!(p.feed(&wire).is_empty());
        assert_eq!(p.stats().malformed, 1);
    }

    #[test]
    fn beast_pending_is_bounded_on_endless_garbage() {
        let mut p = BeastParser::new();
        for _ in 0..1000 {
            p.feed(&[0x55; 1024]);
        }
        assert!(p.pending.len() < 1024);
    }

    #[test]
    fn frame_parser_dispatches_and_format_parses() {
        assert_eq!(FrameFormat::parse("AVR"), Some(FrameFormat::Avr));
        assert_eq!(FrameFormat::parse("beast"), Some(FrameFormat::Beast));
        assert_eq!(FrameFormat::parse("sbs"), None);
        let mut a = FrameParser::new(FrameFormat::Avr);
        assert_eq!(a.feed(encode_avr(&klm()).as_bytes()).len(), 1);
        let mut b = FrameParser::new(FrameFormat::Beast);
        assert_eq!(b.feed(&encode_beast(&klm())).len(), 1);
        assert_eq!(b.stats().frames, 1);
    }
}
