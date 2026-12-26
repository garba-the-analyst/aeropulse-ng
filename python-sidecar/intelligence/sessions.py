"""Daily seals and session ledger: a tamper-evident summary per UTC day, chained day to day.

A seal fixes, for one day, the first/last sequence number, record count, per-kind/source counts and the
journal's head hash at the last record of that day, plus the previous seal's hash. Editing history means
breaking either the journal chain or the seal chain. If a key is supplied the seal also carries an
HMAC-SHA256, so a person without the key cannot forge a consistent replacement set of seals.

What this does NOT do: it cannot prevent deletion of the whole directory, nor prove time (timestamps are
the machine's clock). For stronger guarantees, copy the latest seal off the machine regularly (paper,
a second device, or the mesh) — anchoring is outside this module.
"""
from __future__ import annotations

import hashlib
import hmac
import json
from collections import Counter
from datetime import datetime, timezone
from pathlib import Path

from .journal_reader import iter_records, verify

SEAL_DIR = "seals"
GENESIS_SEAL = "0" * 64


def day_of(ts_ms: int) -> str:
    return datetime.fromtimestamp(ts_ms / 1000, tz=timezone.utc).strftime("%Y-%m-%d")


def _seal_hash(body: dict) -> str:
    return hashlib.sha256(json.dumps(body, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def _by_day(directory) -> dict[str, list[dict]]:
    days: dict[str, list[dict]] = {}
    for r in iter_records(directory):
        days.setdefault(day_of(r["t"]), []).append(r)
    return days


def seal_days(directory: str | Path, key: bytes | None = None, include_today: str | None = None) -> list[str]:
    """Seals every complete UTC day not yet sealed (``include_today`` = a date string to seal anyway). Refuses a broken journal."""
    directory = Path(directory)
    rep = verify(directory)
    if not rep.ok:
        raise RuntimeError("journal chain is broken; refusing to seal: " + "; ".join(rep.errors))
    sdir = directory / SEAL_DIR
    sdir.mkdir(exist_ok=True)
    existing = sorted(p.stem.removesuffix(".seal") for p in sdir.glob("*.seal.json"))
    prev = GENESIS_SEAL
    if existing:
        prev = json.loads((sdir / f"{existing[-1]}.seal.json").read_text())["seal_hash"]
    today = datetime.now(tz=timezone.utc).strftime("%Y-%m-%d")
    done = []
    for day, recs in sorted(_by_day(directory).items()):
        if day in existing or (day >= today and day != include_today) or (existing and day < existing[-1]):
            continue
        body = {"day": day, "first_seq": recs[0]["q"], "last_seq": recs[-1]["q"], "records": len(recs),
                "by_kind": dict(sorted(Counter(r["k"] for r in recs).items())), "by_source": dict(sorted(Counter(r["s"] for r in recs).items())),
                "head_hash": recs[-1]["h"], "prev_seal_hash": prev}
        seal = {**body, "seal_hash": _seal_hash(body)}
        if key:
            seal["hmac"] = hmac.new(key, seal["seal_hash"].encode(), hashlib.sha256).hexdigest()
        (sdir / f"{day}.seal.json").write_text(json.dumps(seal, indent=2))
        prev = seal["seal_hash"]
        done.append(day)
    return done


def verify_seals(directory: str | Path, key: bytes | None = None) -> dict:
    """Checks the seal chain, each seal against the journal (where records still exist) and the HMAC if a key is given."""
    directory = Path(directory)
    sdir = directory / SEAL_DIR
    out = {"ok": True, "days": [], "problems": []}
    journal = _by_day(directory)
    prev = GENESIS_SEAL
    for p in sorted(sdir.glob("*.seal.json")) if sdir.is_dir() else []:
        s = json.loads(p.read_text())
        day = s["day"]
        body = {k: v for k, v in s.items() if k not in ("seal_hash", "hmac")}
        status = "ok"
        if _seal_hash(body) != s["seal_hash"] or s["prev_seal_hash"] != prev:
            status = "seal_chain_broken"
        elif key and not hmac.compare_digest(s.get("hmac", ""), hmac.new(key, s["seal_hash"].encode(), hashlib.sha256).hexdigest()):
            status = "hmac_invalid"
        elif day in journal:
            recs = journal[day]
            tail = next((r for r in recs if r["q"] == s["last_seq"]), None)
            if tail is None:
                status = "journal_pruned"  # the end of the day is gone: cannot be re-checked
            elif tail["h"] != s["head_hash"]:
                status = "journal_mismatch"
            elif recs[0]["q"] > s["first_seq"]:
                status = "journal_pruned"  # start of the day removed by the disk-budget pruner; the end still matches
            elif len(recs) != s["records"] or recs[0]["q"] != s["first_seq"]:
                status = "journal_mismatch"
        else:
            status = "journal_pruned"  # allowed (disk budget), but the day can no longer be re-checked
        if status not in ("ok", "journal_pruned"):
            out["ok"] = False
            out["problems"].append(f"{day}: {status}")
        out["days"].append({"day": day, "status": status, "records": s["records"]})
        prev = s["seal_hash"]
    return out
