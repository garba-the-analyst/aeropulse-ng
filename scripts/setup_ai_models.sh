#!/usr/bin/env bash
# Downloads the pinned models (run on a machine with internet, e.g. the Pi during setup), verifies/pins SHA-256.
#   bash scripts/setup_ai_models.sh [models_dir]       default: /opt/aeropulse/models
set -euo pipefail
cd "$(dirname "$0")/.."
DIR="${1:-/opt/aeropulse/models}"
mkdir -p "$DIR"
python3 - "$DIR" <<'PY'
import hashlib, json, subprocess, sys
from pathlib import Path
d = Path(sys.argv[1]); man = Path("models/MODELS.json"); m = json.loads(man.read_text())
for role in ("primary", "fallback"):
    e = m[role]; f = d / e["file"]
    if not f.exists():
        print(f"downloading {e['file']} ...", flush=True)
        subprocess.run(["curl", "--fail", "--location", "--retry", "3", "-C", "-", "-o", str(f) + ".part", e["url"]], check=True)
        Path(str(f) + ".part").rename(f)
    h = hashlib.sha256()
    with open(f, "rb") as fh:
        for c in iter(lambda: fh.read(1 << 20), b""):
            h.update(c)
    got = h.hexdigest()
    if e["sha256"] and e["sha256"] != got:
        f.rename(str(f) + ".BAD"); sys.exit(f"REFUSED: {e['file']} hash {got} != pinned {e['sha256']}")
    if not e["sha256"]:
        e["sha256"] = got; print(f"pinned {e['file']} sha256={got}\n  -> compare with the SHA256 on the Hugging Face file page")
    if f.stat().st_size < 100_000_000:
        sys.exit(f"REFUSED: {e['file']} is suspiciously small")
    print(f"ok {e['file']} ({f.stat().st_size/1e9:.2f} GB)")
man.write_text(json.dumps(m, indent=2))
PY
