//! Reader for the ESP32 sensor node's serial device (std only, no extra crates).
//!
//! * USB-CDC nodes appear as `/dev/ttyACM*` and need no baud setting.
//! * UART/USB-UART nodes (`/dev/ttyUSB*`, `/dev/serial0`) must be configured once, e.g.
//!   `stty -F /dev/ttyUSB0 115200 raw -echo` (done by the installer/systemd unit).
//!
//! The reader never panics on bad data: corrupt frames are counted and skipped,
//! and if the device disappears it retries every 2 s (the node's heartbeat going
//! silent is what turns the `node` health component red).

use std::io::Read;
use std::sync::{Arc, Mutex};

use super::node_proto::{decode_msg, Decoder};
use super::PositioningHub;

pub type SharedPositioning = Arc<Mutex<PositioningHub>>;

pub fn new_shared() -> SharedPositioning {
    Arc::new(Mutex::new(PositioningHub::new()))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Feeds raw serial bytes into the hub; returns the number of valid frames. Pure, so it is unit-tested.
pub fn pump_bytes(dec: &mut Decoder, hub: &SharedPositioning, bytes: &[u8], now: u64) -> usize {
    let mut n = 0;
    for b in bytes {
        if let Some(Ok(frame)) = dec.push(*b) {
            if let Some(msg) = decode_msg(&frame) {
                hub.lock().unwrap_or_else(|p| p.into_inner()).ingest_node(&msg, now);
                n += 1;
            }
        }
    }
    n
}

/// Blocking loop; run on a dedicated thread. `path` is e.g. `/dev/ttyACM0`.
pub fn run_reader(path: String, hub: SharedPositioning) {
    loop {
        match std::fs::File::open(&path) {
            Ok(mut f) => {
                let mut dec = Decoder::new();
                let mut buf = [0u8; 512];
                loop {
                    match f.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            pump_bytes(&mut dec, &hub, &buf[..n], now_ms());
                        }
                        Err(_) => break,
                    }
                }
            }
            Err(_) => {}
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::positioning::node_proto::{encode_msg, NodeMsg};
    use crate::positioning::nmea;

    #[test]
    fn serial_bytes_in_arbitrary_chunks_reach_the_hub() {
        let hub = new_shared();
        let mut stream = Vec::new();
        stream.extend(encode_msg(&NodeMsg::Nmea(nmea::frame("GNGGA,120000.00,0900.3900,N,00715.7920,E,1,12,0.8,340.5,M,-32.1,M,,")), 1));
        stream.extend(encode_msg(&NodeMsg::Heartbeat { node_id: 1, fw_version: 1, uptime_ms: 5, gnss_ok: true, imu_ok: true, pps_seen: true }, 2));
        stream.extend(encode_msg(&NodeMsg::Pps { node_us: 1 }, 3)); // terminates the previous frame
        let mut dec = Decoder::new();
        let mut total = 0;
        for chunk in stream.chunks(7) {
            total += pump_bytes(&mut dec, &hub, chunk, 1_000);
        }
        assert_eq!(total, 2, "last frame is only released by the next start marker or a flush");
        let h = hub.lock().unwrap();
        assert!(h.snapshot(1_100).position.is_some());
        assert_eq!(h.health(1_100).iter().find(|x| x.0 == "node").unwrap().1, crate::layers::health::Health::Ok);
    }
}
