//! The firmware core and the Pi's decoder must agree byte for byte.
use aeropulse_node_core as fw;
use aeropulse_ng::positioning::node_proto::{decode_msg, encode_msg, Decoder, NodeMsg};

fn decode(bytes: &[u8]) -> Vec<NodeMsg> {
    let mut d = Decoder::new();
    let mut out = Vec::new();
    for b in bytes {
        if let Some(Ok(f)) = d.push(*b) {
            out.push(decode_msg(&f).expect("known message"));
        }
    }
    if let Some(Ok(f)) = d.flush() {
        out.push(decode_msg(&f).expect("known message"));
    }
    out
}

fn fw_frame(ty: u8, seq: u8, payload: &[u8]) -> Vec<u8> {
    let mut buf = [0u8; fw::MAX_FRAME];
    let n = fw::encode_frame(ty, seq, payload, &mut buf).unwrap();
    buf[..n].to_vec()
}

#[test]
fn firmware_frames_are_byte_identical_to_pi_encoder() {
    let hb = NodeMsg::Heartbeat { node_id: 3, fw_version: fw::FW_VERSION, uptime_ms: 0x7E7D_0001, gnss_ok: true, imu_ok: true, pps_seen: false };
    assert_eq!(fw_frame(fw::T_HEARTBEAT, 9, &fw::heartbeat_payload(3, 0x7E7D_0001, true, true, false)), encode_msg(&hb, 9));
    let imu = NodeMsg::Imu { accel_mg: [10, -20, -1000], mag_cut: [2500, -300, 3000], temp_cc: 3150 };
    assert_eq!(fw_frame(fw::T_IMU, 1, &fw::imu_payload([10, -20, -1000], [2500, -300, 3000], 3150)), encode_msg(&imu, 1));
    let pps = NodeMsg::Pps { node_us: 4_000_000_000 };
    assert_eq!(fw_frame(fw::T_PPS, 2, &fw::pps_payload(4_000_000_000)), encode_msg(&pps, 2));
    let s = "$GNGGA,120000.00,0900.3900,N,00715.7920,E,1,12,0.8,340.5,M,-32.1,M,,*7E";
    assert_eq!(fw_frame(fw::T_NMEA, 3, s.as_bytes()), encode_msg(&NodeMsg::Nmea(s.into()), 3));
}

#[test]
fn pi_decodes_a_full_firmware_stream() {
    let mut stream = Vec::new();
    stream.extend(fw_frame(fw::T_HEARTBEAT, 0, &fw::heartbeat_payload(1, 1000, true, true, true)));
    stream.extend(fw_frame(fw::T_IMU, 1, &fw::imu_payload([0, 0, -1000], [2000, 0, 4000], 2500)));
    stream.extend(fw_frame(fw::T_PPS, 2, &fw::pps_payload(1_000_000)));
    let msgs = decode(&stream);
    assert_eq!(msgs.len(), 3);
    assert!(matches!(msgs[0], NodeMsg::Heartbeat { node_id: 1, gnss_ok: true, imu_ok: true, pps_seen: true, .. }));
}
