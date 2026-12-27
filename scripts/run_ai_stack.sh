#!/usr/bin/env bash
# Starts llama-server + the AI service, then runs the benchmark and the evaluation gates. Run ON THE PI 5.
#   bash scripts/run_ai_stack.sh [primary|fallback] [kb_dir]
# Needs llama.cpp's llama-server on PATH (or LLAMA_SERVER=/path) and the models from scripts/setup_ai_models.sh.
set -euo pipefail
cd "$(dirname "$0")/.."
ROLE="${1:-primary}"; KB="${2:-python-sidecar/ai/kb_sample}"; MODELS="${AEROPULSE_MODELS:-/opt/aeropulse/models}"
LLAMA="${LLAMA_SERVER:-llama-server}"
# Dev PCs: AEROPULSE_THREADS=<physical cores> overrides the Pi-oriented default; AEROPULSE_NO_GOV=1 benchmarks even when the PC is busy.
NOGOV=""; [ "${AEROPULSE_NO_GOV:-0}" = "1" ] && NOGOV="--no-governor"
read -r FILE NAME PARAMS CTX THREADS PORT < <(python3 - "$ROLE" <<'PY'
import json, sys
m = json.load(open("models/MODELS.json")); e = m[sys.argv[1]]; s = m["serve"]
print(e["file"], e["name"], e["params_b"], s["ctx"], s["threads"], s["port"])
PY
)
[ -f "$MODELS/$FILE" ] || { echo "missing $MODELS/$FILE (run scripts/setup_ai_models.sh)"; exit 1; }
THREADS="${AEROPULSE_THREADS:-$THREADS}"
"$LLAMA" -m "$MODELS/$FILE" -c "$CTX" -t "$THREADS" --host 127.0.0.1 --port "$PORT" -np 1 >/tmp/llama.log 2>&1 &
LP=$!; trap 'kill $LP 2>/dev/null || true' EXIT
for i in $(seq 1 120); do curl -sf "http://127.0.0.1:$PORT/health" >/dev/null && break; sleep 1; done
curl -sf "http://127.0.0.1:$PORT/health" >/dev/null || { echo "llama-server did not become healthy; see /tmp/llama.log"; exit 1; }
cd python-sidecar
echo "== benchmark ($NAME) =="; python3 -m ai.bench --url "http://127.0.0.1:$PORT" --model-name "$NAME" --params-b "$PARAMS" --runs 10 $NOGOV --out "bench-$ROLE.json"
echo "== evaluation gates =="; python3 -m ai.evaluate --kb "$KB" --llama "http://127.0.0.1:$PORT" --model-name "$NAME" --params-b "$PARAMS" $NOGOV | tee "eval-$ROLE.json"
