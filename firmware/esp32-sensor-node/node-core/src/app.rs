//! The node's application loop, generic over a `Board` so it runs identically on the ESP32 and in
//! host tests with a mock. The chip crate only implements [`Board`].

use crate::*;

/// Everything chip-specific. All methods must be non-blocking.
pub trait Board {
    /// Wrapping millisecond counter.
    fn millis(&mut self) -> u32;
    /// Wrapping microsecond counter (for PPS timestamps).
    fn micros(&mut self) -> u32;
    /// Next byte received from the GNSS UART, if any.
    fn gnss_read(&mut self) -> Option<u8>;
    /// Returns true once per PPS rising edge since the last call.
    fn pps_edge(&mut self) -> bool;
    /// Raw IMU sample: accel in g, magnetic field in microtesla, temperature in C. `None` = sensor error.
    fn imu_read(&mut self) -> Option<([f32; 3], [f32; 3], f32)>;
    /// Writes a whole frame to the host link; `false` if it could not be accepted (frame dropped).
    fn host_write(&mut self, frame: &[u8]) -> bool;
    /// Feeds the hardware watchdog. Called only when the loop is making progress.
    fn feed_watchdog(&mut self);
}

const GNSS_FRESH_MS: u32 = 3_000;
const PPS_FRESH_MS: u32 = 3_000;
const IMU_FRESH_MS: u32 = 1_000;

pub struct Node<B: Board> {
    pub board: B,
    pub node_id: u8,
    seq: u8,
    sched: Schedule,
    nmea: NmeaAssembler,
    last_gnss: Option<u32>,
    last_pps: Option<u32>,
    last_imu_ok: Option<u32>,
    pub frames_dropped: u32,
}

impl<B: Board> Node<B> {
    pub fn new(board: B, node_id: u8) -> Self {
        Self { board, node_id, seq: 0, sched: Schedule::new(1_000, 20), nmea: NmeaAssembler::new(), last_gnss: None, last_pps: None, last_imu_ok: None, frames_dropped: 0 }
    }

    fn send(&mut self, ty: u8, payload: &[u8]) {
        let mut buf = [0u8; MAX_FRAME];
        if let Some(n) = encode_frame(ty, self.seq, payload, &mut buf) {
            self.seq = self.seq.wrapping_add(1);
            if !self.board.host_write(&buf[..n]) {
                self.frames_dropped += 1;
            }
        }
    }

    fn fresh(last: Option<u32>, now: u32, limit: u32) -> bool {
        matches!(last, Some(t) if now.wrapping_sub(t) <= limit)
    }

    /// One pass of the main loop. Call as fast as possible.
    pub fn step(&mut self) {
        let now = self.board.millis();
        // GNSS bytes: drain a bounded number per pass so a noisy UART cannot starve the rest.
        for _ in 0..256 {
            let Some(b) = self.board.gnss_read() else { break };
            let mut line = [0u8; 100];
            let mut len = 0;
            if let Some(s) = self.nmea.push(b) {
                len = s.len();
                line[..len].copy_from_slice(s);
            }
            if len > 0 {
                self.last_gnss = Some(now);
                self.send(T_NMEA, &line[..len]);
            }
        }
        if self.board.pps_edge() {
            self.last_pps = Some(now);
            let us = self.board.micros();
            self.send(T_PPS, &pps_payload(us));
        }
        let due = self.sched.due(now);
        if due.imu {
            if let Some((a, m, t)) = self.board.imu_read() {
                self.last_imu_ok = Some(now);
                self.send(T_IMU, &imu_payload(
                    [to_i16_scaled(a[0], 1000.0), to_i16_scaled(a[1], 1000.0), to_i16_scaled(a[2], 1000.0)],
                    [to_i16_scaled(m[0], 100.0), to_i16_scaled(m[1], 100.0), to_i16_scaled(m[2], 100.0)],
                    to_i16_scaled(t, 100.0),
                ));
            }
        }
        if due.heartbeat {
            let p = heartbeat_payload(
                self.node_id,
                now,
                Self::fresh(self.last_gnss, now, GNSS_FRESH_MS),
                Self::fresh(self.last_imu_ok, now, IMU_FRESH_MS),
                Self::fresh(self.last_pps, now, PPS_FRESH_MS),
            );
            self.send(T_HEARTBEAT, &p);
        }
        self.board.feed_watchdog();
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::collections::VecDeque;
    use std::vec::Vec;

    struct Mock {
        t_ms: u32,
        gnss: VecDeque<u8>,
        pps: bool,
        imu: Option<([f32; 3], [f32; 3], f32)>,
        out: Vec<Vec<u8>>,
        wd: u32,
        accept: bool,
    }
    impl Board for Mock {
        fn millis(&mut self) -> u32 { self.t_ms }
        fn micros(&mut self) -> u32 { self.t_ms.wrapping_mul(1000) }
        fn gnss_read(&mut self) -> Option<u8> { self.gnss.pop_front() }
        fn pps_edge(&mut self) -> bool { core::mem::replace(&mut self.pps, false) }
        fn imu_read(&mut self) -> Option<([f32; 3], [f32; 3], f32)> { self.imu }
        fn host_write(&mut self, f: &[u8]) -> bool { if self.accept { self.out.push(f.to_vec()); true } else { false } }
        fn feed_watchdog(&mut self) { self.wd += 1; }
    }
    fn mock() -> Mock {
        Mock { t_ms: 0, gnss: VecDeque::new(), pps: false, imu: Some(([0.0, 0.0, -1.0], [20.0, 0.0, 40.0], 25.0)), out: Vec::new(), wd: 0, accept: true }
    }
    fn types(m: &Mock) -> Vec<u8> {
        // frame layout after SOF: type is the first byte (unescaped for these small types)
        m.out.iter().map(|f| f[1]).collect()
    }

    #[test]
    fn forwards_valid_nmea_pps_imu_and_heartbeat_and_feeds_watchdog() {
        let mut n = Node::new(mock(), 1);
        let s = "$GNGGA,1,2*7C\r\n"; // checksum below is recomputed to be valid
        let body = "GNGGA,1,2";
        let mut x = 0u8;
        for b in body.bytes() { x ^= b; }
        let line = std::format!("${body}*{x:02X}\r\n");
        let _ = s;
        n.board.gnss.extend(line.bytes());
        n.board.pps = true;
        n.board.t_ms = 1000;
        n.step();
        let t = types(&n.board);
        assert!(t.contains(&T_NMEA) && t.contains(&T_PPS) && t.contains(&T_IMU) && t.contains(&T_HEARTBEAT));
        assert_eq!(n.board.wd, 1);
    }

    #[test]
    fn heartbeat_flags_go_false_when_sources_go_silent() {
        let mut n = Node::new(mock(), 1);
        n.board.t_ms = 1000;
        n.step(); // no GNSS, no PPS ever seen
        let hb = n.board.out.iter().find(|f| f[1] == T_HEARTBEAT).unwrap();
        // payload starts at index 4 (SOF, type, seq, len); flags byte is payload[7]
        assert_eq!(hb[4 + 7] & 0b101, 0, "gnss and pps not claimed healthy");
        assert_eq!(hb[4 + 7] & 0b010, 0b010, "imu fine");
        n.board.imu = None;
        n.board.t_ms = 3000;
        n.step();
        let hb = n.board.out.iter().rev().find(|f| f[1] == T_HEARTBEAT).unwrap();
        assert_eq!(hb[4 + 7] & 0b010, 0, "imu error reported");
    }

    #[test]
    fn full_host_link_counts_drops_without_blocking() {
        let mut m = mock();
        m.accept = false;
        let mut n = Node::new(m, 1);
        n.board.t_ms = 1000;
        n.step();
        assert!(n.frames_dropped >= 2);
        assert_eq!(n.board.wd, 1, "watchdog still fed: a stalled host must not reset the node");
    }

    #[test]
    fn garbage_gnss_is_not_forwarded() {
        let mut n = Node::new(mock(), 1);
        n.board.gnss.extend(b"$GNGGA,1,2*00\r\nnoise\r\n".iter().copied());
        n.board.t_ms = 5;
        n.step();
        assert!(!types(&n.board).contains(&T_NMEA));
    }
}
