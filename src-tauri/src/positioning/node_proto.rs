//! Wire protocol between the Pi and the ESP32 sensor node (GNSS + compass/IMU).
//!
//! Serial link (USB-CDC or UART, 115200+ baud). Frame:
//!
//! ```text
//! 0x7E | escaped( type u8 | seq u8 | len u8 | payload[len] | crc16 hi | crc16 lo )
//! ```
//! CRC-16/CCITT-FALSE over `type..payload`. Bytes 0x7E and 0x7D inside the
//! escaped region are sent as `0x7D, byte ^ 0x20` (HDLC-style), so a frame
//! boundary is unambiguous and the decoder resynchronises after any garbage
//! or dropped byte. The same definitions are used by the node firmware
//! (see `firmware/esp32-sensor-node`), so both ends are tested against each other.

pub const SOF: u8 = 0x7E;
const ESC: u8 = 0x7D;
pub const MAX_PAYLOAD: usize = 120;

pub const T_HEARTBEAT: u8 = 0x01;
pub const T_IMU: u8 = 0x02;
pub const T_NMEA: u8 = 0x03;
pub const T_PPS: u8 = 0x04;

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub ty: u8,
    pub seq: u8,
    pub payload: Vec<u8>,
}

pub fn encode(f: &Frame) -> Vec<u8> {
    assert!(f.payload.len() <= MAX_PAYLOAD, "payload too large");
    let mut body = vec![f.ty, f.seq, f.payload.len() as u8];
    body.extend_from_slice(&f.payload);
    let c = crc16(&body);
    body.push((c >> 8) as u8);
    body.push(c as u8);
    let mut out = vec![SOF];
    for b in body {
        if b == SOF || b == ESC {
            out.push(ESC);
            out.push(b ^ 0x20);
        } else {
            out.push(b);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameError {
    BadCrc,
    BadLength,
}

/// Streaming decoder: push bytes as they arrive from the serial port.
#[derive(Default)]
pub struct Decoder {
    buf: Vec<u8>,
    in_frame: bool,
    escaped: bool,
    pub crc_errors: u64,
    pub frames_ok: u64,
    pub resyncs: u64,
}

impl Decoder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, b: u8) -> Option<Result<Frame, FrameError>> {
        if b == SOF {
            let was_partial = self.in_frame && !self.buf.is_empty();
            let result = if was_partial { Some(self.finish()) } else { None };
            if was_partial && matches!(result, Some(Err(_))) {
                self.resyncs += 1;
            }
            self.buf.clear();
            self.in_frame = true;
            self.escaped = false;
            return result;
        }
        if !self.in_frame {
            return None;
        }
        if self.buf.len() > MAX_PAYLOAD + 8 {
            self.in_frame = false;
            self.buf.clear();
            self.resyncs += 1;
            return None;
        }
        if self.escaped {
            self.escaped = false;
            self.buf.push(b ^ 0x20);
        } else if b == ESC {
            self.escaped = true;
        } else {
            self.buf.push(b);
        }
        None
    }

    /// A frame ends where the next one starts; to also accept the last frame before a pause, call `flush`.
    pub fn flush(&mut self) -> Option<Result<Frame, FrameError>> {
        if self.in_frame && !self.buf.is_empty() {
            let r = self.finish();
            self.buf.clear();
            self.in_frame = false;
            Some(r)
        } else {
            None
        }
    }

    fn finish(&mut self) -> Result<Frame, FrameError> {
        let b = &self.buf;
        if b.len() < 5 || b.len() != 3 + b[2] as usize + 2 {
            self.crc_errors += 1;
            return Err(FrameError::BadLength);
        }
        let n = b.len();
        let want = ((b[n - 2] as u16) << 8) | b[n - 1] as u16;
        if crc16(&b[..n - 2]) != want {
            self.crc_errors += 1;
            return Err(FrameError::BadCrc);
        }
        self.frames_ok += 1;
        Ok(Frame { ty: b[0], seq: b[1], payload: b[3..n - 2].to_vec() })
    }
}

// ---- typed messages ---------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum NodeMsg {
    Heartbeat { node_id: u8, fw_version: u16, uptime_ms: u32, gnss_ok: bool, imu_ok: bool, pps_seen: bool },
    /// Accelerometer in milli-g (specific force), magnetometer in 0.01 µT, temperature in 0.01 °C.
    Imu { accel_mg: [i16; 3], mag_cut: [i16; 3], temp_cc: i16 },
    Nmea(String),
    Pps { node_us: u32 },
}

fn i16_at(p: &[u8], i: usize) -> i16 {
    i16::from_be_bytes([p[i], p[i + 1]])
}

pub fn decode_msg(f: &Frame) -> Option<NodeMsg> {
    let p = &f.payload;
    match f.ty {
        T_HEARTBEAT if p.len() == 9 => Some(NodeMsg::Heartbeat {
            node_id: p[0],
            fw_version: u16::from_be_bytes([p[1], p[2]]),
            uptime_ms: u32::from_be_bytes([p[3], p[4], p[5], p[6]]),
            gnss_ok: p[7] & 1 != 0,
            imu_ok: p[7] & 2 != 0,
            pps_seen: p[7] & 4 != 0,
        }),
        T_IMU if p.len() == 14 => Some(NodeMsg::Imu {
            accel_mg: [i16_at(p, 0), i16_at(p, 2), i16_at(p, 4)],
            mag_cut: [i16_at(p, 6), i16_at(p, 8), i16_at(p, 10)],
            temp_cc: i16_at(p, 12),
        }),
        T_NMEA => std::str::from_utf8(p).ok().map(|s| NodeMsg::Nmea(s.to_string())),
        T_PPS if p.len() == 4 => Some(NodeMsg::Pps { node_us: u32::from_be_bytes([p[0], p[1], p[2], p[3]]) }),
        _ => None,
    }
}

pub fn encode_msg(m: &NodeMsg, seq: u8) -> Vec<u8> {
    let (ty, payload) = match m {
        NodeMsg::Heartbeat { node_id, fw_version, uptime_ms, gnss_ok, imu_ok, pps_seen } => {
            let mut p = vec![*node_id];
            p.extend_from_slice(&fw_version.to_be_bytes());
            p.extend_from_slice(&uptime_ms.to_be_bytes());
            p.push(*gnss_ok as u8 | (*imu_ok as u8) << 1 | (*pps_seen as u8) << 2);
            p.push(0);
            (T_HEARTBEAT, p)
        }
        NodeMsg::Imu { accel_mg, mag_cut, temp_cc } => {
            let mut p = Vec::new();
            for v in accel_mg.iter().chain(mag_cut.iter()).chain(std::iter::once(temp_cc)) {
                p.extend_from_slice(&v.to_be_bytes());
            }
            (T_IMU, p)
        }
        NodeMsg::Nmea(s) => (T_NMEA, s.as_bytes().to_vec()),
        NodeMsg::Pps { node_us } => (T_PPS, node_us.to_be_bytes().to_vec()),
    };
    encode(&Frame { ty, seq, payload })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_all(bytes: &[u8]) -> (Vec<Result<Frame, FrameError>>, Decoder) {
        let mut d = Decoder::new();
        let mut out: Vec<_> = bytes.iter().filter_map(|b| d.push(*b)).collect();
        out.extend(d.flush());
        (out, d)
    }

    #[test]
    fn crc_check_value() {
        assert_eq!(crc16(b"123456789"), 0x29B1, "CRC-16/CCITT-FALSE standard check value");
    }

    #[test]
    fn every_message_type_round_trips() {
        let msgs = vec![
            NodeMsg::Heartbeat { node_id: 1, fw_version: 0x0102, uptime_ms: 123_456, gnss_ok: true, imu_ok: false, pps_seen: true },
            NodeMsg::Imu { accel_mg: [10, -20, -1000], mag_cut: [2500, -300, 3000], temp_cc: 3150 },
            NodeMsg::Nmea("$GNGGA,1,2*00".into()),
            NodeMsg::Pps { node_us: 4_000_000_000 },
        ];
        let mut stream = Vec::new();
        for (i, m) in msgs.iter().enumerate() { stream.extend(encode_msg(m, i as u8)); }
        let (frames, d) = decode_all(&stream);
        let got: Vec<NodeMsg> = frames.into_iter().map(|f| decode_msg(&f.unwrap()).unwrap()).collect();
        assert_eq!(got, msgs);
        assert_eq!((d.frames_ok, d.crc_errors), (4, 0));
    }

    #[test]
    fn special_bytes_in_payload_are_escaped() {
        let f = Frame { ty: T_NMEA, seq: 9, payload: vec![0x7E, 0x7D, 0x00, 0x7E, 0x7E, 0x7D] };
        let wire = encode(&f);
        assert_eq!(wire.iter().filter(|b| **b == SOF).count(), 1, "only the start marker is a raw 0x7E");
        assert_eq!(decode_all(&wire).0[0], Ok(f));
    }

    #[test]
    fn corruption_is_detected_and_decoder_resynchronises() {
        let a = encode_msg(&NodeMsg::Pps { node_us: 1 }, 1);
        let mut bad = encode_msg(&NodeMsg::Pps { node_us: 2 }, 2);
        bad[6] ^= 0x55; // flip bits in the payload
        let c = encode_msg(&NodeMsg::Pps { node_us: 3 }, 3);
        let mut stream = vec![0x11, 0x22, 0x33]; // leading garbage
        stream.extend(&a);
        stream.extend(&bad);
        stream.extend([0xAA, 0xBB]); // noise between frames
        stream.extend(&c);
        let (frames, d) = decode_all(&stream);
        let ok: Vec<_> = frames.iter().filter_map(|f| f.as_ref().ok()).map(|f| f.seq).collect();
        assert_eq!(ok, vec![1, 3], "good frames survive around a corrupted one");
        assert!(d.crc_errors >= 1);
    }

    #[test]
    fn truncated_frame_never_decodes_and_wrong_sizes_are_ignored() {
        let w = encode_msg(&NodeMsg::Pps { node_us: 7 }, 1);
        let (frames, _) = decode_all(&w[..w.len() - 2]);
        assert!(frames.iter().all(|f| f.is_err()));
        let f = Frame { ty: T_IMU, seq: 0, payload: vec![1, 2, 3] };
        assert!(decode_msg(&f).is_none(), "IMU payload must be exactly 14 bytes");
    }
}
