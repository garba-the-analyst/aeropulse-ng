# Layer health and integrity

`src-tauri/src/layers/health.rs`, `integrity.rs`, `sha256.rs`; IPC command `get_layer_health`.

* Every layer (Sky, Runway drone, Aircraft drone, AI, Intelligence, Platform) registers its **components**, each marked critical or non-critical with a heartbeat deadline.
* Status = Ok / Degraded / Failed / Unknown / NotImplemented. A silent component goes Failed after its deadline. **Scaffolds report NotImplemented and never look healthy.**
* Layer roll-up: any critical Failed → layer Failed; non-critical Failed → Degraded.
* Integrity: SHA-256 manifests of installed files (own dependency-free SHA-256/HMAC, tested against NIST/RFC 4231 vectors) with verify reports; journal chain verification; integrity state per layer.
* State changes emit events (drainable, intended for the journal).

**Currently wired (refreshed every second by the runtime):** Sky receiver feed, decoder, tracker, conflict alerting, sidecar and display; Intelligence journal; Platform feed manager, clock, and (via the positioning hub) `gnss`, `compass`, `node`. A non-hardware feed shows the receiver as Degraded, never OK; no receiver online while on the hardware feed fails the Sky layer. **Not wired:** weather, AI service components, journal chain verification, storage-space check (these show Unknown, not OK); the drones are scaffolds (no real drone link exists).
