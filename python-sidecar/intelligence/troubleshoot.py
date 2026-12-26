"""Incident bundles for troubleshooting (and for the AI layer).

Builds, from the verified journal, the time-ordered evidence around a fault: health transitions, alerts,
operator actions, feed switches and system events within a window, plus a small ``facts`` dict that the AI
service can turn into a grounded explanation. This module draws NO conclusions about root cause: it only
gathers what happened and in what order. The AI layer explains it using the knowledge base, with citations.
"""
from __future__ import annotations

from pathlib import Path

from .journal_reader import SOURCE_NAMES, iter_records, verify

RELEVANT = {"health", "alert", "op", "sys", "advisory", "runway", "inspect"}


def incident_bundle(directory: str | Path, component: str | None = None, around_ms: int | None = None, window_s: int = 600) -> dict:
    rep = verify(directory)
    recs = [r for r in iter_records(directory) if r["k"] in RELEVANT]
    if around_ms is None:
        fails = [r for r in recs if r["k"] == "health" and r["d"].get("to") in ("failed", "degraded") and (component is None or r["d"].get("component") == component)]
        if not fails:
            return {"journal_ok": rep.ok, "found": False, "reason": "no matching fault in the journal", "timeline": [], "facts": {}}
        around_ms = fails[-1]["t"]
    lo, hi = around_ms - window_s * 1000, around_ms + window_s * 1000
    tl = []
    for r in recs:
        if lo <= r["t"] <= hi:
            tl.append({"seq": r["q"], "ts_ms": r["t"], "offset_s": round((r["t"] - around_ms) / 1000, 1), "kind": r["k"], "source": SOURCE_NAMES.get(r["s"], r["s"]), "data": r["d"]})
    health = [e for e in tl if e["kind"] == "health"]
    first_bad = next((e for e in health if e["data"].get("to") in ("failed", "degraded") and (component is None or e["data"].get("component") == component)), None)
    before = [e for e in tl if first_bad and e["ts_ms"] < first_bad["ts_ms"] and e["kind"] in ("op", "sys")]
    facts = {"journal_verified": str(rep.ok).lower()}
    if first_bad:
        facts.update({"component": str(first_bad["data"].get("component")), "layer": str(first_bad["data"].get("layer")), "state": str(first_bad["data"].get("to")),
                      "detail": str(first_bad["data"].get("detail", ""))[:80], "events_in_window": str(len(tl)), "changes_before_fault": str(len(before))})
        if before:
            last = before[-1]
            facts["last_change_before_fault"] = f"{last['data'].get('event') or last['data'].get('action')} {abs(last['offset_s'])} s earlier"
    return {"journal_ok": rep.ok, "found": first_bad is not None, "around_ms": around_ms, "window_s": window_s, "timeline": tl, "facts": facts}
