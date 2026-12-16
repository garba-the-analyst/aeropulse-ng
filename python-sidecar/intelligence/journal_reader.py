"""Reads and independently verifies the Rust hash-chained NDJSON journal.

Record: {"q":seq,"t":ts_ms,"k":kind,"s":source,"d":data,"p":prev_hash,"h":hash}
hash = SHA-256 of  f"{prev}|{q}|{t}|{k}|{s}|{body}"  where body is the compact JSON of d
with keys sorted (serde_json's default map ordering). Segments are
``seg-NNNNNN.ndjson`` (active) or ``seg-NNNNNN.ndjson.gz`` (sealed). If pruning removed old
segments, ``PRUNED.json`` records the hash the first remaining segment must continue from.
"""
from __future__ import annotations

import gzip
import hashlib
import json
import re
from dataclasses import dataclass, field
from pathlib import Path
from typing import Iterator

GENESIS = "0" * 64
_SEG = re.compile(r"^seg-(\d{6})\.ndjson(\.gz)?$")

# Source codes as written by the Rust journal; only "hw" is real traffic from the receiver.
SOURCE_NAMES = {"hw": "hardware", "sim": "simulated", "osint": "osint", "rec": "recorded", "int": "internal"}


def record_hash(prev: str, q: int, t: int, k: str, s: str, d) -> str:
    body = json.dumps(d, separators=(",", ":"), sort_keys=True, ensure_ascii=False)
    return hashlib.sha256(f"{prev}|{q}|{t}|{k}|{s}|{body}".encode("utf-8")).hexdigest()


@dataclass
class VerifyReport:
    ok: bool = True
    records: int = 0
    segments: int = 0
    last_hash: str | None = None
    errors: list[str] = field(default_factory=list)


def _segments(directory: Path) -> list[Path]:
    segs = []
    for p in directory.iterdir():
        m = _SEG.match(p.name)
        if m:
            segs.append((int(m.group(1)), p))
    return [p for _, p in sorted(segs)]


def _lines(path: Path) -> Iterator[str]:
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt", encoding="utf-8") as f:
        yield from f


def iter_records(directory: str | Path) -> Iterator[dict]:
    """Yields raw records in order (does not verify; use verify() first for trusted use)."""
    for seg in _segments(Path(directory)):
        for line in _lines(seg):
            line = line.strip()
            if line:
                try:
                    yield json.loads(line)
                except json.JSONDecodeError:
                    return  # torn tail of the active segment; Rust truncates it on next open


def verify(directory: str | Path) -> VerifyReport:
    directory = Path(directory)
    rep = VerifyReport()
    prev = GENESIS
    pruned = directory / "PRUNED.json"
    if pruned.exists():
        try:
            prev = json.loads(pruned.read_text())["continues_from_hash"]
        except (KeyError, ValueError):
            rep.ok = False
            rep.errors.append("PRUNED.json unreadable")
            return rep
    expect_q = None
    segs = _segments(directory)
    rep.segments = len(segs)
    for seg in segs:
        for n, line in enumerate(_lines(seg), 1):
            line = line.strip()
            if not line:
                continue
            try:
                r = json.loads(line)
            except json.JSONDecodeError:
                if seg is segs[-1]:
                    continue  # torn tail in the active segment is recoverable, not tampering
                rep.ok = False
                rep.errors.append(f"{seg.name}:{n}: unreadable record")
                return rep
            if expect_q is not None and r["q"] != expect_q:
                rep.ok = False
                rep.errors.append(f"{seg.name}:{n}: sequence gap (expected {expect_q}, got {r['q']})")
                return rep
            if r["p"] != prev or record_hash(prev, r["q"], r["t"], r["k"], r["s"], r["d"]) != r["h"]:
                rep.ok = False
                rep.errors.append(f"{seg.name}:{n}: hash chain broken at seq {r['q']}")
                return rep
            prev, expect_q = r["h"], r["q"] + 1
            rep.records += 1
    rep.last_hash = prev if rep.records else None
    return rep
