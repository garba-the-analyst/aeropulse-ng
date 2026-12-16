# Feed sources: hardware, simulated, OSINT test, recorded

Exactly **one** source is active at a time (`hardware/source_manager.rs`). Switching clears engine tracks, and data from an inactive source is dropped (epoch-gated). Every non-hardware source shows a mandatory banner.

| Source | What | Banner | Notes |
|---|---|---|---|
| Hardware | Real receiver (RTL-SDR etc.) | none | The only operational source |
| Simulated | Built-in generator | "SIMULATION – NOT REAL TRAFFIC" | Separate code path from OSINT |
| OSINT | Live open ADS-B aggregators, **testing only** | "OSINT TEST FEED – ONLINE, NOT FOR OPERATIONAL USE" | Needs the `osint-live` build and an explicit `lab_ack`; needs internet, so never on an air-gapped unit |
| Recorded | External pre-recorded files only | "RECORDED DATA – NOT LIVE" | Refuses AeroPulse's own exports |

OSINT providers: adsb.fi open data (default; ~1 req/s, personal non-commercial), airplanes.live (non-commercial), adsb.lol (endpoint path assumed — verify on first run), OpenSky (OAuth2 now required; anonymous quota is small). Rate limits are enforced in config validation. **Check each provider's terms before any use beyond personal testing.** The live fetch path has not been built or run in this environment (needs network and crates); parsers are unit-tested on sample payloads.
