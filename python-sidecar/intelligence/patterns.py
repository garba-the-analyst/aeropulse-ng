"""Pattern analysis over a (verified) journal, in one streaming pass.

Only the requested sources are analysed (default: hardware). Everything else is *counted and reported as
excluded*, so a chart can never silently mix simulated, online and real traffic.
"""
from __future__ import annotations

import math
from collections import Counter, defaultdict
from datetime import datetime, timezone
from pathlib import Path

from .journal_reader import SOURCE_NAMES, iter_records, verify
from .sessions import day_of

CARDINALS = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"]
EMERGENCY_SQUAWKS = {"7500": "unlawful interference", "7600": "radio failure", "7700": "general emergency"}
GAP_S = 60
# Silence longer than this is a new flight/pass, not a coverage gap in the same one.
FLIGHT_BREAK_S = 1800
GRID_DEG = 0.1


def bearing_deg(lat0: float, lon0: float, lat: float, lon: float) -> float:
    p1, p2, dl = math.radians(lat0), math.radians(lat), math.radians(lon - lon0)
    y = math.sin(dl) * math.cos(p2)
    x = math.cos(p1) * math.sin(p2) - math.sin(p1) * math.cos(p2) * math.cos(dl)
    return math.degrees(math.atan2(y, x)) % 360


def sector(lat0: float, lon0: float, lat: float, lon: float) -> str:
    return CARDINALS[int(((bearing_deg(lat0, lon0, lat, lon) + 22.5) % 360) // 45)]


def analyse(directory: str | Path, site: tuple[float, float], sources: tuple[str, ...] = ("hw",), day: str | None = None, require_valid: bool = True) -> dict:
    rep = verify(directory)
    if require_valid and not rep.ok:
        raise RuntimeError("journal chain is broken; refusing to analyse: " + "; ".join(rep.errors))
    hour_ac: dict[int, set] = defaultdict(set)
    dow_ac: dict[int, set] = defaultdict(set)
    seen_first: dict[str, tuple[float, float]] = {}
    callsign: dict[str, str] = {}
    last_t: dict[str, int] = {}
    pass_no: dict[str, int] = defaultdict(int)
    last_pos: dict[str, tuple[float, float]] = {}
    path: dict[str, list] = defaultdict(list)
    grid = Counter()
    gaps, gap_s_total = 0, 0.0
    excluded, included_samples = Counter(), 0
    alerts_hour = Counter()
    alerts = []
    emerg: dict[str, dict] = {}
    open_incident: dict[tuple, dict] = {}
    incidents = []
    days = set()
    for r in iter_records(directory):
        d = day_of(r["t"])
        if day and d != day:
            continue
        days.add(d)
        src = SOURCE_NAMES.get(r["s"], r["s"])
        k, data = r["k"], r["d"]
        if k == "health":
            key = (data.get("layer"), data.get("component"))
            to = data.get("to")
            if to in ("failed", "degraded") and key not in open_incident:
                open_incident[key] = {"layer": key[0], "component": key[1], "state": to, "start_ms": r["t"], "detail": data.get("detail", "")}
            elif to == "ok" and key in open_incident:
                inc = open_incident.pop(key)
                inc.update(end_ms=r["t"], duration_s=(r["t"] - inc["start_ms"]) / 1000)
                incidents.append(inc)
            continue
        if src not in [SOURCE_NAMES.get(s, s) for s in sources] and k in ("track", "alert", "tx"):
            excluded[src] += 1
            continue
        if k == "alert":
            hr = datetime.fromtimestamp(r["t"] / 1000, tz=timezone.utc).hour
            alerts_hour[hr] += 1
            alerts.append({"ts_ms": r["t"], **{kk: vv for kk, vv in data.items() if kk in ("type", "id", "a", "b", "min_h_nm", "min_v_ft", "tcpa_s")}})
            continue
        if k != "track":
            continue
        included_samples += 1
        icao, lat, lon = data.get("icao"), data.get("lat"), data.get("lon")
        if not icao or lat is None or lon is None:
            continue
        dt = datetime.fromtimestamp(r["t"] / 1000, tz=timezone.utc)
        hour_ac[dt.hour].add(icao)
        dow_ac[dt.weekday()].add(icao)
        callsign.setdefault(icao, (data.get("cs") or "").strip())
        if icao not in seen_first:
            seen_first[icao] = (lat, lon)
        if icao in last_t:
            silence_ms = r["t"] - last_t[icao]
            if silence_ms > FLIGHT_BREAK_S * 1000:
                pass_no[icao] += 1  # a later flight by the same airframe
            elif silence_ms > GAP_S * 1000:
                gaps += 1
                gap_s_total += silence_ms / 1000
        last_t[icao] = r["t"]
        grid[(round(lat / GRID_DEG) * GRID_DEG, round(lon / GRID_DEG) * GRID_DEG)] += 1
        pkey = f"{icao}#{pass_no[icao]}"
        if len(path[pkey]) < 400:
            path[pkey].append((round(lat, 4), round(lon, 4)))
        sq = str(data.get("sq", ""))
        if sq in EMERGENCY_SQUAWKS and icao not in emerg:
            emerg[icao] = {"icao": icao, "callsign": callsign.get(icao, ""), "squawk": sq, "meaning": EMERGENCY_SQUAWKS[sq], "ts_ms": r["t"]}
    for inc in open_incident.values():
        inc.update(end_ms=None, duration_s=None)
        incidents.append(inc)
    prefixes = Counter(c[:3].upper() for c in callsign.values() if len(c) >= 3)
    entry = Counter(sector(site[0], site[1], *p) for p in seen_first.values())
    pts = []
    for pkey, p in list(path.items())[:200]:
        icao = pkey.split("#", 1)[0]
        step = max(1, len(p) // 60)
        pts.append({"icao": icao, "callsign": callsign.get(icao, ""), "points": p[::step] + ([p[-1]] if len(p) > 1 and (len(p) - 1) % step else [])})
    return {
        "journal": {"ok": rep.ok, "records": rep.records, "head_hash": rep.last_hash},
        "days": sorted(days), "site": {"lat": site[0], "lon": site[1]},
        "sources_included": list(sources), "excluded_samples_by_source": dict(excluded),
        "track_samples": included_samples, "aircraft": len(seen_first),
        "hourly_aircraft": [len(hour_ac[h]) for h in range(24)],
        "weekday_aircraft": [len(dow_ac[i]) for i in range(7)],
        "busiest_hour_utc": max(range(24), key=lambda h: len(hour_ac[h])) if hour_ac else None,
        "entry_sectors": {c: entry.get(c, 0) for c in CARDINALS},
        "operator_prefixes": prefixes.most_common(10),
        "coverage_gaps": {"count": gaps, "total_s": round(gap_s_total, 1), "threshold_s": GAP_S},
        "density": [{"lat": round(a, 3), "lon": round(b, 3), "n": n} for (a, b), n in grid.most_common(2000)],
        "tracks": pts, "alerts": alerts, "alerts_by_hour": [alerts_hour.get(h, 0) for h in range(24)],
        "emergency_squawks": list(emerg.values()), "health_incidents": sorted(incidents, key=lambda i: i["start_ms"]),
    }
