# Mesh network — design and protocol scaffold (status: protocol built and tested; no radio hardware chosen or tested)

**Goal.** Let airports/aerodromes share pictures, information and messages **without the internet**, while each site stays fully usable stand-alone and air-gapped.

## Built (`src-tauri/src/layers/mesh/mod.rs`)
* Authenticated envelope (HMAC-SHA256) with sender id, topic, classification, payload (≤180 bytes — sized for LoRa-class links).
* Replay protection: per-sender strictly increasing sequence; duplicate cache.
* TTL excluded from the MAC so relays can decrement it.
* Egress/ingress policy by topic and classification (Public / Operational / Restricted): a site decides what it shares and accepts. Default is share nothing.
* `Transport` trait so any radio can be plugged in. **No IP routing, no internet bridging, no remote control.**

## Not decided / not done
Radio technology (LoRa for low-rate text/tracks, microwave or VHF data for pictures), key distribution and rotation, antenna/range budgets, and **regulatory approval (NCC / NCAA) for any transmitter**. An ESP32-based mesh bridge node is the proposed hardware path; it is unbuilt. Treat range and throughput claims as unproven until field-tested.
