//! Hardware-independent core of the AeroPulse-NG ESP32 sensor node.
//!
//! `no_std`, no allocation, no dependencies. Everything that can be wrong about the node's
//! *behaviour* lives here so it is unit-tested on a normal computer and cross-checked against the
//! Pi's decoder (`src-tauri/src/positioning/node_proto.rs`). The chip-specific crate (`../node-esp32`)
//! only moves bytes between the peripherals and this core.
#![no_std]

pub mod app;

pub const SOF: u8 = 0x7E;
const ESC: u8 = 0x7D;
pub const MAX_PAYLOAD: usize = 120;
/// Worst case: SOF + every byte escaped.
pub const MAX_FRAME: usize = 1 + 2 * (3 + MAX_PAYLOAD + 2);

pub const T_HEARTBEAT: u8 = 0x01;
pub const T_IMU: u8 = 0x02;
pub const T_NMEA: u8 = 0x03;
pub const T_PPS: u8 = 0x04;

pub const FW_VERSION: u16 = 0x0001;

/// CRC-16/CCITT-FALSE (poly 0x1021, init 0xFFFF).
pub fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 };
        }
    }
    crc
}

/// Encodes one frame into `out`; returns the length, or `None` if the payload or buffer is too small.
pub fn encode_frame(ty: u8, seq: u8, payload: &[u8], out: &mut [u8]) -> Option<usize> {
    if payload.len() > MAX_PAYLOAD {
        return None;
    }
    let mut body = [0u8; 3 + MAX_PAYLOAD + 2];
    body[0] = ty;
    body[1] = seq;
    body[2] = payload.len() as u8;
    body[3..3 + payload.len()].copy_from_slice(payload);
    let n = 3 + payload.len();
    let c = crc16(&body[..n]);
    body[n] = (c >> 8) as u8;
    body[n + 1] = c as u8;
    let total = n + 2;
    let mut w = 0;
    let mut put = |b: u8, out: &mut [u8]| -> bool {
        if w >= out.len() {
            return false;
        }
        out[w] = b;
        w += 1;
        true
    };
    if !put(SOF, out) {
        return None;
    }
    for &b in &body[..total] {
        if b == SOF || b == ESC {
            if !put(ESC, out) || !put(b ^ 0x20, out) {
                return None;
            }
        } else if !put(b, out) {
            return None;
        }
    }
    Some(w)
}

/// 9-byte heartbeat payload (the last byte is reserved, zero).
pub fn heartbeat_payload(node_id: u8, uptime_ms: u32, gnss_ok: bool, imu_ok: bool, pps_seen: bool) -> [u8; 9] {
    let v = FW_VERSION.to_be_bytes();
    let u = uptime_ms.to_be_bytes();
    [node_id, v[0], v[1], u[0], u[1], u[2], u[3], gnss_ok as u8 | (imu_ok as u8) << 1 | (pps_seen as u8) << 2, 0]
}

/// 14-byte IMU payload, big-endian: accel mg x3, mag 0.01 uT x3, temperature 0.01 C.
pub fn imu_payload(accel_mg: [i16; 3], mag_cut: [i16; 3], temp_cc: i16) -> [u8; 14] {
    let mut p = [0u8; 14];
    for (i, v) in accel_mg.iter().chain(mag_cut.iter()).chain(core::iter::once(&temp_cc)).enumerate() {
        p[i * 2..i * 2 + 2].copy_from_slice(&v.to_be_bytes());
    }
    p
}

pub fn pps_payload(node_us: u32) -> [u8; 4] {
    node_us.to_be_bytes()
}

/// Saturating conversion of a physical value to a fixed-point i16 (never wraps).
pub fn to_i16_scaled(value: f32, scale: f32) -> i16 {
    let v = value * scale;
    if v >= i16::MAX as f32 {
        i16::MAX
    } else if v <= i16::MIN as f32 {
        i16::MIN
    } else {
        (if v >= 0.0 { v + 0.5 } else { v - 0.5 }) as i16
    }
}

/// Assembles NMEA sentences from raw GNSS UART bytes. Only checksum-valid sentences are emitted,
/// so the Pi never receives line noise from this node.
pub struct NmeaAssembler {
    buf: [u8; 100],
    len: usize,
    active: bool,
    pub dropped: u32,
}

impl NmeaAssembler {
    pub const fn new() -> Self {
        Self { buf: [0; 100], len: 0, active: false, dropped: 0 }
    }

    /// Feeds one byte; returns a complete valid sentence (without CR/LF) when one ends.
    pub fn push(&mut self, b: u8) -> Option<&[u8]> {
        match b {
            b'$' => {
                self.active = true;
                self.len = 0;
                self.buf[0] = b;
                self.len = 1;
                None
            }
            b'\r' | b'\n' if self.active => {
                self.active = false;
                let ok = Self::checksum_ok(&self.buf[..self.len]);
                if ok {
                    Some(&self.buf[..self.len])
                } else {
                    self.dropped += 1;
                    None
                }
            }
            _ if self.active => {
                if self.len < self.buf.len() {
                    self.buf[self.len] = b;
                    self.len += 1;
                } else {
                    self.active = false;
                    self.dropped += 1;
                }
                None
            }
            _ => None,
        }
    }

    pub fn checksum_ok(s: &[u8]) -> bool {
        if s.len() < 5 || s[0] != b'$' || s[s.len() - 3] != b'*' {
            return false;
        }
        let mut x = 0u8;
        for &b in &s[1..s.len() - 3] {
            x ^= b;
        }
        let hi = (s[s.len() - 2] as char).to_digit(16);
        let lo = (s[s.len() - 1] as char).to_digit(16);
        match (hi, lo) {
            (Some(h), Some(l)) => x == (h * 16 + l) as u8,
            _ => false,
        }
    }
}

/// Which messages are due, given elapsed time. Pure; the chip crate calls it from its main loop.
pub struct Schedule {
    last_hb: u32,
    last_imu: u32,
    pub hb_period_ms: u32,
    pub imu_period_ms: u32,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Due {
    pub heartbeat: bool,
    pub imu: bool,
}

impl Schedule {
    pub const fn new(hb_period_ms: u32, imu_period_ms: u32) -> Self {
        Self { last_hb: 0, last_imu: 0, hb_period_ms, imu_period_ms }
    }
    /// `now_ms` is a wrapping millisecond counter (u32 wraps after ~49 days, handled).
    pub fn due(&mut self, now_ms: u32) -> Due {
        let hb = now_ms.wrapping_sub(self.last_hb) >= self.hb_period_ms;
        let imu = now_ms.wrapping_sub(self.last_imu) >= self.imu_period_ms;
        if hb {
            self.last_hb = now_ms;
        }
        if imu {
            self.last_imu = now_ms;
        }
        Due { heartbeat: hb, imu }
    }
}

#[cfg(test)]
extern crate std;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_standard_check_value() {
        assert_eq!(crc16(b"123456789"), 0x29B1);
    }

    #[test]
    fn frame_with_reserved_bytes_is_escaped_and_bounded() {
        let mut out = [0u8; MAX_FRAME];
        let n = encode_frame(T_NMEA, 7, &[SOF, ESC, 0x01], &mut out).unwrap();
        assert_eq!(out[0], SOF);
        assert!(!out[1..n].contains(&SOF), "no raw SOF inside a frame");
        assert!(encode_frame(T_NMEA, 0, &[0u8; MAX_PAYLOAD + 1], &mut out).is_none());
        let mut tiny = [0u8; 4];
        assert!(encode_frame(T_PPS, 0, &pps_payload(1), &mut tiny).is_none());
    }

    #[test]
    fn worst_case_frame_fits_max_frame() {
        let mut out = [0u8; MAX_FRAME];
        assert!(encode_frame(SOF, 0x7D, &[SOF; MAX_PAYLOAD], &mut out).is_some());
    }

    fn sentence(body: &str) -> std::string::String {
        let mut x = 0u8;
        for b in body.bytes() {
            x ^= b;
        }
        std::format!("${body}*{x:02X}\r\n")
    }

    #[test]
    fn nmea_assembler_emits_only_valid_sentences() {
        let mut a = NmeaAssembler::new();
        let good = sentence("GNGGA,120000.00,0900.3900,N,00715.7920,E,1,12,0.8,340.5,M,-32.1,M,,");
        let mut bad = sentence("GNRMC,1,2,3").into_bytes();
        let l = bad.len();
        bad[l - 4] = b'0'; // corrupt checksum
        let mut got = 0;
        for b in b"garbage".iter().chain(bad.iter()).chain(good.as_bytes().iter()) {
            if let Some(s) = a.push(*b) {
                assert!(s.starts_with(b"$GNGGA"));
                got += 1;
            }
        }
        assert_eq!(got, 1);
        assert_eq!(a.dropped, 1);
    }

    #[test]
    fn nmea_overlong_line_is_dropped_not_overflowed() {
        let mut a = NmeaAssembler::new();
        a.push(b'$');
        for _ in 0..300 {
            a.push(b'A');
        }
        assert!(a.dropped >= 1);
    }

    #[test]
    fn fixed_point_saturates() {
        assert_eq!(to_i16_scaled(1e9, 100.0), i16::MAX);
        assert_eq!(to_i16_scaled(-1e9, 100.0), i16::MIN);
        assert_eq!(to_i16_scaled(25.504, 100.0), 2550);
        assert_eq!(to_i16_scaled(-25.506, 100.0), -2551);
    }

    #[test]
    fn schedule_handles_counter_wrap() {
        let mut s = Schedule::new(1000, 20);
        assert_eq!(s.due(10), Due { heartbeat: false, imu: false });
        assert_eq!(s.due(1000), Due { heartbeat: true, imu: true });
        let mut s = Schedule::new(1000, 20);
        s.last_hb = u32::MAX - 100;
        s.last_imu = u32::MAX - 100;
        assert_eq!(s.due(1000), Due { heartbeat: true, imu: true }, "wrapped counter still advances");
    }
}
