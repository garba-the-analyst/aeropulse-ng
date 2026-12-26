"""Tamper-proof usage log: who did what, when — extracted from the hash-chained journal.

Operator actions, session start/stop, feed switches and configuration changes are all journal records, so the
same chain (and the daily seals) protect them. ``export_report`` writes a self-describing, verifiable file.
"""
from __future__ import annotations

import hashlib
import hmac
import json
from pathlib import Path

from .journal_reader import iter_records, verify
from .sessions import day_of, verify_seals

USAGE_KINDS = {"op"}
USAGE_SYS_EVENTS = {"session_start", "session_stop", "feed_switch", "config_change"}


def usage_entries(directory: str | Path, day: str | None = None) -> list[dict]:
    out = []
    for r in iter_records(directory):
        is_op = r["k"] in USAGE_KINDS
        is_sys = r["k"] == "sys" and r["d"].get("event") in USAGE_SYS_EVENTS
        if not (is_op or is_sys) or (day and day_of(r["t"]) != day):
            continue
        out.append({"seq": r["q"], "ts_ms": r["t"], "day": day_of(r["t"]), "actor": r["d"].get("actor", "system" if is_sys else "unknown"),
                    "action": r["d"].get("action") or r["d"].get("event"), "detail": r["d"].get("detail") or {k: v for k, v in r["d"].items() if k not in ("event", "actor", "action")},
                    "hash": r["h"]})
    return out


def export_report(directory: str | Path, out_path: str | Path, key: bytes | None = None, day: str | None = None) -> dict:
    rep = verify(directory)
    seals = verify_seals(directory, key)
    entries = usage_entries(directory, day)
    doc = {"report": "AeroPulse-NG usage log", "day": day or "all", "journal_ok": rep.ok, "journal_records": rep.records,
           "journal_head_hash": rep.last_hash, "seals_ok": seals["ok"], "seal_days": [d["day"] for d in seals["days"]], "entries": entries}
    body = json.dumps(doc, sort_keys=True, separators=(",", ":"))
    doc["report_sha256"] = hashlib.sha256(body.encode()).hexdigest()
    if key:
        doc["hmac"] = hmac.new(key, doc["report_sha256"].encode(), hashlib.sha256).hexdigest()
    Path(out_path).write_text(json.dumps(doc, indent=2))
    return doc


def verify_report(path: str | Path, key: bytes | None = None) -> bool:
    doc = json.loads(Path(path).read_text())
    sha, mac = doc.pop("report_sha256", ""), doc.pop("hmac", None)
    if hashlib.sha256(json.dumps(doc, sort_keys=True, separators=(",", ":")).encode()).hexdigest() != sha:
        return False
    if key:
        return mac is not None and hmac.compare_digest(mac, hmac.new(key, sha.encode(), hashlib.sha256).hexdigest())
    return True
