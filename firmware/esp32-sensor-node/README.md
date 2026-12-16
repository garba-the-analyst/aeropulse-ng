# ESP32 sensor node (specification — firmware NOT yet written or built)

Status: **spec only.** The Pi-side protocol, decoder and tests exist (`src-tauri/src/positioning/node_proto.rs`, `link.rs`); no firmware has been compiled or flashed, and no wiring here has been tested on real hardware. Verify part numbers, voltages and pinouts against datasheets before ordering or wiring.

## Job
Read a GNSS receiver and a magnetometer/IMU, and stream framed messages to the Pi. No networking, no Wi-Fi/BT (disabled), no logic beyond sampling and framing — the Pi decides everything.

## Messages (Pi decoder is authoritative)
Frame: `0x7E | escaped(type, seq, len, payload, crc16)`; CRC-16/CCITT-FALSE; bytes 0x7E/0x7D escaped as `0x7D, b^0x20`. Max payload 120.
| Type | Rate | Payload |
|---|---|---|
| 0x01 HEARTBEAT | 1 Hz | node id u8, firmware u16, uptime ms u32, flags (gnss ok, imu ok, pps seen) |
| 0x02 IMU | 20–50 Hz | accel 3×i16 (mg), mag 3×i16 (0.01 µT), temp i16 (0.01 °C), big-endian |
| 0x03 NMEA | as received | raw sentence (GGA/RMC/GSA/HDT) |
| 0x04 PPS | 1 Hz | node microsecond timestamp u32 |
If the heartbeat stops for the stale window the Pi marks the `node` component Failed.

## Suggested hardware (verify)
* ESP32-class MCU (ESP32-S3 DevKit) — USB-CDC to the Pi.
* GNSS: u-blox M10/F9-class module (UART to ESP32); dual-antenna F9P-class board for true heading. Active antenna with clear sky view.
* Magnetometer/IMU on I²C (e.g. a 9-axis IMU/magnetometer breakout), mounted ≥ 1 m from metal/cables on a non-magnetic mast; align axes with the station's forward direction (FRD body frame).
* PPS from GNSS to an ESP32 input (and optionally to a Pi GPIO for chrony).
* Power and cabling: shielded cable, ferrite, surge protection; 3.3 V logic only.

## Build plan
Rust `esp-hal` (no_std) or ESP-IDF; reuse the framing code (port `node_proto` encode/CRC); signed firmware, secure boot where supported; hardware watchdog; unit-test framing on host against the Pi decoder (golden frames) before any flashing; calibrate the magnetometer in place with the Pi's calibration routine, and enter local declination manually.
