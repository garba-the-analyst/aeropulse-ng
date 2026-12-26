"""Journal WRITER for tests and demos only (the production writer is the Rust journal). It follows the
same chain definition (journal_reader.record_hash), which tests cross-check against a Rust-written file."""
from __future__ import annotations

import json
import math
import random
from pathlib import Path

from .journal_reader import GENESIS, record_hash


def write_journal(directory: str | Path, events: list[tuple[int, str, str, dict]], segment_records: int = 0) -> Path:
    """events = [(ts_ms, kind_code, source_code, data)]. Returns the directory."""
    d = Path(directory)
    d.mkdir(parents=True, exist_ok=True)
    prev, seg, n = GENESIS, 0, 0
    f = open(d / "seg-000000.ndjson", "w", encoding="utf-8")
    for q, (t, k, s, data) in enumerate(events):
        if segment_records and n and n % segment_records == 0:
            f.close()
            seg += 1
            f = open(d / f"seg-{seg:06d}.ndjson", "w", encoding="utf-8")
        h = record_hash(prev, q, t, k, s, data)
        f.write(json.dumps({"q": q, "t": t, "k": k, "s": s, "d": data, "p": prev, "h": h}, separators=(",", ":"), ensure_ascii=False) + "\n")
        prev, n = h, n + 1
    f.close()
    return d


def synthetic_day(day_start_ms: int, site=(9.0065, 7.2632), seed: int = 1, aircraft: int = 12) -> list[tuple[int, str, str, dict]]:
    """A day of plausible hardware-labelled traffic for tests/demos. DEMO DATA — callers must label it so."""
    rnd = random.Random(seed)
    ev: list[tuple[int, str, str, dict]] = [(day_start_ms, "sys", "int", {"event": "session_start", "version": "test"})]
    for i in range(aircraft):
        hour = rnd.choice([6, 7, 8, 8, 9, 12, 13, 17, 18, 18])
        t0 = day_start_ms + hour * 3_600_000 + rnd.randrange(0, 3_000_000)
        bearing = rnd.choice([0, 45, 90, 135, 180, 225, 270, 315]) + rnd.uniform(-10, 10)
        r0 = 150.0  # km out
        icao = f"{0xA00000 + i:06x}"
        for step in range(40):
            r = r0 * (1 - step / 45)
            lat = site[0] + (r / 111.32) * math.cos(math.radians(bearing))
            lon = site[1] + (r / (111.32 * math.cos(math.radians(site[0])))) * math.sin(math.radians(bearing))
            ev.append((t0 + step * 10_000, "track", "hw", {"icao": icao, "cs": f"NGA{100 + i}", "lat": lat, "lon": lon, "alt": 10000.0 - step * 200, "gs": 250.0, "trk": (bearing + 180) % 360, "sq": "1200"}))
    ev.append((day_start_ms + 8 * 3_600_000 + 100, "alert", "hw", {"type": "stca", "id": "A1", "a": "a00000", "b": "a00001", "min_h_nm": 2.1, "min_v_ft": 300.0, "tcpa_s": 95.0}))
    ev.append((day_start_ms + 9 * 3_600_000, "health", "int", {"layer": "sky", "component": "receiver_feed", "from": "ok", "to": "failed", "detail": "no receiver online"}))
    ev.append((day_start_ms + 9 * 3_600_000 + 60_000, "health", "int", {"layer": "sky", "component": "receiver_feed", "from": "failed", "to": "ok", "detail": "receiver online"}))
    ev.append((day_start_ms + 10 * 3_600_000, "op", "int", {"actor": "controller1", "action": "set_surveyed_position", "detail": "lat 9.0065 lon 7.2632"}))
    ev.append((day_start_ms + 11 * 3_600_000, "tx", "hw", {"proto": "adsb", "icao": "a00002", "raw": "8d", "rssi": -20.0}))
    ev.append((day_start_ms + 20 * 3_600_000, "sys", "int", {"event": "session_stop"}))
    ev.sort(key=lambda e: e[0])
    return ev
