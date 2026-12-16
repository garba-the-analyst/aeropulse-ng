# AeroPulse-NG — Hardware Integration Guide (RTL-SDR → engine)

Status: the **receiver-facing software path is built and tested**; the Tauri desktop
window is **not yet wired** to it (see §6). Nothing here has been run against real RF yet.

## Scope and status (15 December 2026, v2.5.0)

**The problem.** Nigerian air traffic control depends on one national radar network, TRACON. It is ageing: NAMA's own management has said the equipment is past its typical ten-year life, components are obsolete, spare parts are hard to obtain and much of it runs without back-up. An overhaul has been approved, but a single imported system remains a single point of failure, and the many airfields outside its main coverage have far fewer eyes: small, inland, military, forward and maritime airfields.

**Positioning.** AeroPulse-NG supplements TRACON and local radar today, and is designed to grow into a state-of-the-art, Nigerian-built surveillance backbone: first for Nigeria, then for Africa. The team is also researching how to reduce Nigerian air traffic control's dependence on imported technology. It is a supplement, not a replacement, and it does not claim certification or approval.

| Layer | Status |
|---|---|
| 1. Sky | Built as a software prototype; awaiting hardware to test on real aircraft |
| 2. Runway drone | Researched in depth; awaiting implementation |
| 3. Aircraft drone | Researched in depth; awaiting implementation |
| 4. AI | Being implemented now |
| 5. Intelligence | Being implemented now |

**Technology.** Rust and Python core, JavaScript user interface; runs offline on a laptop or a single-board computer; receives aircraft broadcasts through low-cost radio receivers.
**Operator workspace (target).** Operator workspace of four screens: (1) controls and information, (2) radar, (3) runway clearance and drones, (4) an adaptive screen that shows whatever the situation needs.
**Intended airfields.** International, inland, military (including forward operating bases), maritime and small airfields.
**Status.** Software version of the sky layer built and verified on simulated signals; hardware is being sourced for field testing, approval and feedback. The drone layers are researched and await implementation; the AI and intelligence layers are being implemented. All AI cards, analytics and traffic shown in demonstrations are illustrative.

*Sources: ThisDay (17 Oct 2022) on the NAMA TRACON rehabilitation; Arise News (10 Apr 2026) quoting NAMA's Managing Director on ageing equipment and spare parts.*

## 1. Data path

```
 1090 MHz antenna ─► RTL-SDR dongle ─► readsb / dump1090-fa (demod + framing)
                                         │  TCP  :30002 (AVR text)   :30005 (BEAST binary)
                                         ▼
        hardware::frame_stream   (AvrParser | BeastParser: incremental, bounded, resyncing)
                                         ▼
        hardware::live_feed      (LiveFeed: reconnect, stale-link detect, bounded channel)
                                         ▼  IngestEvent::Raw1090Frame(bytes)
        engine.ingest → decode_frame_with_cache (CRC-24, ICAO cache) → EKF → STCA → snapshot
```

AeroPulse does **not** demodulate IQ itself; it consumes the frames a receiver program
produces. The decoder, track filter and STCA are the same code the simulator exercises.

## 2. Hardware

| Item | Notes |
|---|---|
| RTL-SDR v3 / v4 (RTL2832U + R820T2) | ~US$25–35. A 1090 MHz-tuned dongle or an external 1090 MHz filter + LNA improves range. |
| 1090 MHz antenna | A 1/4-wave ground-plane (≈ 6.9 cm element) outdoors, as high as possible, short low-loss coax. |
| Host | Raspberry Pi or the same PC. The receiver can run on another machine; AeroPulse connects over TCP. |

## 3. Run the receiver

**Linux (readsb):**
```bash
sudo apt install rtl-sdr            # drivers; blacklist dvb_usb_rtl28xxu if the dongle is claimed by DVB
readsb --device-type rtlsdr --gain auto --net --net-ro-port 30002 --net-bo-port 30005 --quiet
# dump1090-fa equivalent: dump1090-fa --net --net-ro-port 30002 --net-bo-port 30005
```
Flag names vary slightly between versions — confirm with `readsb --help`.

**Windows:** install the WinUSB driver for the dongle with Zadig (Bulk-In Interface 0), then run a
Windows build of `readsb` or `dump1090` with the same network options.

Quick sanity check that frames flow: `nc 127.0.0.1 30002` should print lines like
`*8D4840D6202CC371C32CE0576098;`.

## 4. Run AeroPulse against it (works today, headless)

```bash
cd src-tauri
cargo run --no-default-features --bin aeropulse-headless -- \
    --source tcp://127.0.0.1:30002 --format avr          # or :30005 --format beast
```
The header line shows link state and counters: `frames`, `malformed`, `dropped` (back-pressure),
`reconnects`. Add `--duration 60` to stop after 60 s and print a summary.

## 5. Behaviour you can rely on (all covered by tests)

* **Parsers** accept chunks split at any byte, drop garbage and resync, reject frames whose length
  does not match their Downlink Format, ignore Mode A/C, and cap their buffers (AVR 4 KiB, BEAST 64 KiB).
* **LiveFeed** reconnects with exponential backoff (1 s → 30 s), tears down a link silent for 15 s,
  stops promptly even mid-connect, and never buffers without limit: when the engine lags, frames are
  dropped **and counted** (`dropped_backpressure`).
* **Engine** caps simultaneous tracks (`max_tracks`, default 2000) and queued events
  (`max_pending_events`, default 200 000) and exposes `rejected_tracks()` / `dropped_events()`.
  ADS-B is unauthenticated, so a flood of CRC-valid frames with random ICAOs must not exhaust memory.
* **Time:** frames are stamped with host wall-clock time on arrival. The receiver's MLAT counter
  (BEAST/AVR `@`) is kept in `RawFrame.mlat_ticks` but is *not* UTC.

## 6. Remaining work before the desktop app uses live RF

1. **Wire the Tauri runtime** (≈30 lines in `src/runtime.rs` + one command): add a `live_connect(addr, format)`
   / `live_disconnect` command that creates a `LiveFeed` stored in app state; in the 60 Hz tick call
   `frames_to_events(feed.drain(20_000))` and `engine.ingest(&events, sim_ms)`; disable the simulator
   (`set_sim_enabled(false)`) while live. Surface `feed.stats()` in the status bar. *Not applied yet because the
   Tauri host cannot be compiled in the build container (no GTK/WebKit); it should be added and checked on a
   machine that can build the desktop app.*
2. **Receiver position:** CPR local decoding and range rings use the configured site origin
   (`kinematics::SITE_*`). Set it to the real antenna location before trusting positions.
3. **Validation against ground truth:** capture 10–15 min of raw frames, decode the same file with `pyModeS`
   and diff results. Disagreements are more informative than any synthetic test.
4. **Noise realism:** the simulator emits perfect frames. Real traffic has collisions, partial frames,
   multipath and CRC-repairable single-bit errors; expect `malformed` to be non-zero and tune from data.
5. **Security:** only connect to receivers you control; treat all decoded positions as unauthenticated.

## 7. Troubleshooting

| Symptom | Likely cause |
|---|---|
| `link DOWN (retrying)` | Receiver not running / wrong port / firewall. Test with `nc host port`. |
| `link UP`, `frames 0` | Wrong `--format` (AVR text vs BEAST binary) — `malformed` will climb. |
| Few aircraft | Antenna placement, gain, no LNA/filter. Compare with the receiver's own web map. |
| `dropped` rising | Engine overloaded or UI stalled; reduce load or raise `channel_capacity`. |
| `rejected_tracks` rising | `max_tracks` reached — possible spoofing flood or a very busy airspace. |
