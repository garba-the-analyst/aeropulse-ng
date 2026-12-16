# Positioning: GNSS + compass (software and hardware)

Gives every aircraft a bearing, cardinal point, range and elevation **relative to the AeroPulse-NG station**, and the station its own trustworthy position and heading.

## Software (`src-tauri/src/positioning/`, tested)
* WGS-84 geodesy (ECEF/ENU): true bearing, 8/16-point cardinal, ground/slant range (km, nm), elevation incl. earth curvature, bearing relative to station heading.
* NMEA parsing with checksums (GGA, RMC, GSA, HDT).
* Tilt-compensated magnetometer heading, hard/soft-iron calibration, field-magnitude interference detection, true↔magnetic via declination (east positive; **manual entry — no WMM model yet**).
* Station position: averaged GNSS fix (HDOP ≤ 2.5, ≥ 6 sats, ≥ 120 fixes, ≤ 1.5 m standard error) or operator-surveyed position (overrides). Relocation > 500 m resets.
* Heading priority: dual-antenna GNSS (HDT) > magnetometer > manual. A position that is not yet trusted is flagged on every aircraft view.
* ADS-B altitude is barometric, so elevation angles are approximate.
* IPC: `station_state`, `station_set_surveyed`, `station_set_orientation`, `aircraft_views`; health for `gnss`, `compass`, `node`.
* Enable the node reader by setting `AEROPULSE_NODE_PORT=/dev/ttyACM0` (configure UART ports with `stty` first).

**Not yet wired:** the engine's site origin still comes from config, not the locked station position; the UI does not yet display bearing/cardinal data.

## Hardware architecture (proposed — unbuilt, untested)
Raspberry Pi 5 = brain (engine, UI, AI, journal, RTL-SDR). One or more ESP32 nodes = small real-time edge nodes over USB-CDC or UART using the framed protocol in `positioning/node_proto.rs` (CRC-16, HDLC-style escaping, resynchronises after garbage). Start with **one** node: GNSS + magnetometer/IMU on a mast away from metal, with PPS to the Pi. Later: mesh-radio bridge node, drone-link bridge node, hardware watchdog/annunciator. Prefer a dual-antenna GNSS receiver (F9P-class) for heading; the magnetometer is the fallback. Disable Wi-Fi/Bluetooth on nodes and use signed firmware. Firmware status: the hardware-independent core is built and tested (including byte-for-byte cross-checks with the Pi's decoder); the ESP32-S3 binding is written but never compiled; the IMU driver is not written. Details: `firmware/esp32-sensor-node/README.md`.
