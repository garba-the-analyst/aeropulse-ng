# Layer health and integrity

`src-tauri/src/layers/health.rs`, `integrity.rs`, `sha256.rs`; IPC command `get_layer_health`.

* Every layer (Sky, Runway drone, Aircraft drone, AI, Intelligence, Platform) registers its **components**, each marked critical or non-critical with a heartbeat deadline.
* Status = Ok / Degraded / Failed / Unknown / NotImplemented. A silent component goes Failed after its deadline. **Scaffolds report NotImplemented and never look healthy.**
* Layer roll-up: any critical Failed → layer Failed; non-critical Failed → Degraded.
* Integrity: SHA-256 manifests of installed files (own dependency-free SHA-256/HMAC, tested against NIST/RFC 4231 vectors) with verify reports; journal chain verification; integrity state per layer.
* State changes emit events (drainable, intended for the journal).

**Currently wired:** Platform components `gnss`, `compass`, `node` are fed live from the positioning hub. **Not yet wired:** the engine, decoder, tracker, sidecar, AI service and journal do not yet report into the registry; the drones are scaffolds (no real drone link exists).
