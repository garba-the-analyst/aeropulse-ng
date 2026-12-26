# SYNTHETIC sample knowledge base — for tests and demos only

Every document here is invented test material. **None of it is a real regulation, procedure or
manual.** It exists to exercise the loader, retrieval, citations and guardrails.

For production, create a separate directory with the real documents your authority or airport
approves (ICAO/NCAA material, your own SOPs), list them in `manifest.json` with `"synthetic": false`,
run `python -m ai.kb seal <dir>` to record the hashes, and keep that directory under change control.
