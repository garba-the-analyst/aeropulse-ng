"""Self-contained HTML analytics report (inline SVG, no scripts, no external requests — works air-gapped).

Every value that originates from received radio data (callsigns, squawks) is HTML-escaped: a spoofed
callsign must not be able to inject markup. The report states its data scope and the journal's integrity
status at the top, so a chart cannot be mistaken for real hardware traffic when it is not.
"""
from __future__ import annotations

import math
from datetime import datetime, timezone
from html import escape as e

from .journal_reader import SOURCE_NAMES
from pathlib import Path

W = 640


def _bar_chart(values: list[float], labels: list[str], title: str, unit: str, h: int = 170) -> str:
    n, mx = len(values), max(max(values, default=0), 1)
    bw = (W - 50) / n
    bars = []
    for i, v in enumerate(values):
        bh = (h - 40) * v / mx
        bars.append(f'<rect x="{40 + i * bw + 1:.1f}" y="{h - 20 - bh:.1f}" width="{max(bw - 2, 1):.1f}" height="{bh:.1f}" fill="var(--c1)"><title>{e(labels[i])}: {v:g} {e(unit)}</title></rect>')
        if n <= 12 or i % 3 == 0:
            bars.append(f'<text x="{40 + i * bw + bw / 2:.1f}" y="{h - 6}" text-anchor="middle" class="ax">{e(labels[i])}</text>')
    return (f'<figure><figcaption>{e(title)}</figcaption><svg viewBox="0 0 {W} {h}" role="img" aria-label="{e(title)}">'
            f'<line x1="38" y1="{h - 20}" x2="{W - 4}" y2="{h - 20}" class="axl"/><text x="36" y="22" text-anchor="end" class="ax">{mx:g}</text>{"".join(bars)}</svg></figure>')


def _project(lat0, lon0, lat, lon, scale_km, size):
    dx = (lon - lon0) * 111.32 * math.cos(math.radians(lat0))
    dy = (lat - lat0) * 111.32
    return size / 2 + dx / scale_km * (size / 2), size / 2 - dy / scale_km * (size / 2)


def _map(a: dict, kind: str) -> str:
    size, lat0, lon0 = 420, a["site"]["lat"], a["site"]["lon"]
    pts = a["tracks"] if kind == "tracks" else a["density"]
    ext = 20.0
    for t in a["tracks"]:
        for la, lo in t["points"]:
            ext = max(ext, abs((lo - lon0) * 111.32 * math.cos(math.radians(lat0))), abs((la - lat0) * 111.32))
    for c in a["density"]:
        ext = max(ext, abs((c["lon"] - lon0) * 111.32 * math.cos(math.radians(lat0))), abs((c["lat"] - lat0) * 111.32))
    scale = ext * 1.1
    body = []
    for rr in (0.33, 0.66, 1.0):
        body.append(f'<circle cx="{size / 2}" cy="{size / 2}" r="{size / 2 * rr / 1.1:.1f}" class="ring"/><text x="{size / 2 + 3}" y="{size / 2 - size / 2 * rr / 1.1 + 11:.1f}" class="ax">{scale / 1.1 * rr:.0f} km</text>')
    if kind == "tracks":
        for t in pts:
            p = " ".join(f"{x:.1f},{y:.1f}" for x, y in (_project(lat0, lon0, la, lo, scale, size) for la, lo in t["points"]))
            body.append(f'<polyline points="{p}" fill="none" stroke="var(--c1)" stroke-width="1.2" opacity=".7"><title>{e(t["callsign"] or t["icao"])}</title></polyline>')
        cap = "Aircraft tracks (north up, rings in km from the station)"
    else:
        mx = max((c["n"] for c in pts), default=1)
        cell = 0.1 * 111.32 / scale * (size / 2)
        for c in pts:
            x, y = _project(lat0, lon0, c["lat"], c["lon"], scale, size)
            body.append(f'<rect x="{x - cell / 2:.1f}" y="{y - cell / 2:.1f}" width="{cell:.1f}" height="{cell:.1f}" fill="var(--c2)" opacity="{0.15 + 0.85 * c["n"] / mx:.2f}"><title>{c["n"]} samples</title></rect>')
        cap = "Traffic density (samples per 0.1° cell)"
    body.append(f'<circle cx="{size / 2}" cy="{size / 2}" r="4" fill="var(--c3)"/><text x="{size / 2 + 7}" y="{size / 2 + 4}" class="ax">station</text>')
    return f'<figure><figcaption>{e(cap)}</figcaption><svg viewBox="0 0 {size} {size}" role="img" aria-label="{e(cap)}">{"".join(body)}</svg></figure>'


def _ts(ms) -> str:
    return datetime.fromtimestamp(ms / 1000, tz=timezone.utc).strftime("%Y-%m-%d %H:%M:%SZ") if ms else "—"


def _table(head: list[str], rows: list[list], empty: str) -> str:
    if not rows:
        return f"<p class='muted'>{e(empty)}</p>"
    th = "".join(f"<th>{e(h)}</th>" for h in head)
    tr = "".join("<tr>" + "".join(f"<td>{e(str(c))}</td>" for c in r) + "</tr>" for r in rows)
    return f"<table><thead><tr>{th}</tr></thead><tbody>{tr}</tbody></table>"


def render(a: dict, seals: dict | None = None, title: str = "AeroPulse-NG analytics report") -> str:
    inc_src = ", ".join(SOURCE_NAMES.get(x, x) for x in a["sources_included"])
    excluded = a["excluded_samples_by_source"]
    scope = f"Data scope: <b>{e(inc_src)}</b> only."
    if excluded:
        scope += " Excluded (not mixed in): " + e(", ".join(f"{k} {v}" for k, v in excluded.items())) + " samples."
    if set(a["sources_included"]) - {"hw"}:
        scope += " <b>This report includes non-hardware data — not real traffic.</b>"
    j = a["journal"]
    seal_txt = "no seals" if not seals or not seals["days"] else ("all daily seals verified" if seals["ok"] else "SEAL PROBLEMS: " + e("; ".join(seals["problems"])))
    badge_cls = "ok" if j["ok"] and (not seals or seals["ok"]) else "bad"
    badge = f'<p class="badge {badge_cls}">Journal chain {"verified" if j["ok"] else "BROKEN"} · {j["records"]} records · head {e((j["head_hash"] or "")[:12])}… · {seal_txt}</p>'
    kp = [("Aircraft", a["aircraft"]), ("Track samples", a["track_samples"]), ("Busiest hour (UTC)", "—" if a["busiest_hour_utc"] is None else f'{a["busiest_hour_utc"]:02d}:00'),
          ("Conflict alerts", len(a["alerts"])), ("Coverage gaps >%ds" % a["coverage_gaps"]["threshold_s"], a["coverage_gaps"]["count"])]
    kpis = "".join(f'<div class="kpi"><span>{e(str(v))}</span>{e(k)}</div>' for k, v in kp)
    secs = list(a["entry_sectors"].items())
    html = f"""<!DOCTYPE html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>{e(title)}</title><style>
:root{{--bg:#fff;--fg:#14202b;--mut:#5b6b7a;--card:#f3f6f9;--c1:#1d6fb8;--c2:#c2410c;--c3:#15803d;--ok:#15803d;--bad:#b91c1c;--line:#cfd8e0}}
@media(prefers-color-scheme:dark){{:root{{--bg:#0b141d;--fg:#e6edf3;--mut:#9fb0c0;--card:#13212e;--c1:#5aa9ee;--c2:#fb923c;--c3:#4ade80;--ok:#4ade80;--bad:#f87171;--line:#2a3b4b}}}}
body{{margin:0;padding:16px;background:var(--bg);color:var(--fg);font:15px/1.5 system-ui,sans-serif;max-width:980px;margin-inline:auto}}
h1{{font-size:1.4rem;margin:.2rem 0}}h2{{font-size:1.05rem;margin:1.6rem 0 .4rem}}.muted{{color:var(--mut)}}
.badge{{padding:6px 10px;border-radius:6px;border:1px solid var(--line);font-size:.85rem}}.badge.ok{{border-color:var(--ok)}}.badge.bad{{border-color:var(--bad);color:var(--bad);font-weight:700}}
.kpis{{display:flex;flex-wrap:wrap;gap:10px}}.kpi{{background:var(--card);border-radius:8px;padding:10px 14px;min-width:120px;font-size:.8rem;color:var(--mut)}}.kpi span{{display:block;font-size:1.5rem;color:var(--fg);font-weight:600}}
figure{{margin:8px 0}}figcaption{{font-size:.85rem;color:var(--mut)}}svg{{width:100%;height:auto;background:var(--card);border-radius:8px}}
.ax{{fill:var(--mut);font-size:10px}}.axl{{stroke:var(--line)}}.ring{{fill:none;stroke:var(--line)}}
.grid{{display:grid;grid-template-columns:repeat(auto-fit,minmax(300px,1fr));gap:12px}}
table{{border-collapse:collapse;width:100%;font-size:.85rem}}th,td{{text-align:left;padding:4px 8px;border-bottom:1px solid var(--line)}}
</style></head><body>
<h1>{e(title)}</h1><p class="muted">Days: {e(", ".join(a["days"]) or "none")} · generated {e(_ts(int(datetime.now(tz=timezone.utc).timestamp() * 1000)))}</p>
{badge}<p>{scope}</p><div class="kpis">{kpis}</div>
<h2>Traffic by hour</h2>{_bar_chart(a["hourly_aircraft"], [f"{h:02d}" for h in range(24)], "Distinct aircraft per hour of day (UTC)", "aircraft")}
<h2>Where traffic comes from</h2><div class="grid">{_bar_chart([v for _, v in secs], [k for k, _ in secs], "Entry sector (first position seen, bearing from station)", "aircraft", 150)}
{_bar_chart(a["weekday_aircraft"], ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"], "Distinct aircraft by weekday", "aircraft", 150)}</div>
<h2>Maps</h2><div class="grid">{_map(a, "tracks")}{_map(a, "density")}</div>
<h2>Conflict alerts</h2>{_table(["Time (UTC)", "Aircraft A", "Aircraft B", "Min horiz (NM)", "Min vert (ft)", "TCPA (s)"], [[_ts(x["ts_ms"]), x.get("a"), x.get("b"), x.get("min_h_nm"), x.get("min_v_ft"), x.get("tcpa_s")] for x in a["alerts"]], "No conflict alerts in this period.")}
<h2>Emergency squawks</h2>{_table(["Time (UTC)", "Callsign", "Aircraft", "Squawk", "Meaning"], [[_ts(x["ts_ms"]), x["callsign"], x["icao"], x["squawk"], x["meaning"]] for x in a["emergency_squawks"]], "None seen.")}
<h2>System incidents</h2>{_table(["Layer", "Component", "State", "Start (UTC)", "Duration (s)", "Detail"], [[x["layer"], x["component"], x["state"], _ts(x["start_ms"]), "ongoing" if x["duration_s"] is None else f'{x["duration_s"]:.0f}', x["detail"]] for x in a["health_incidents"]], "No component faults recorded.")}
<h2>Operators (callsign prefix)</h2>{_table(["Prefix", "Aircraft"], [[p, n] for p, n in a["operator_prefixes"]], "No callsigns.")}
<p class="muted">Coverage gaps: {a["coverage_gaps"]["count"]} interruptions longer than {a["coverage_gaps"]["threshold_s"]} s, {a["coverage_gaps"]["total_s"]} s in total.</p>
</body></html>"""
    return html


def write(a: dict, out: str | Path, seals: dict | None = None) -> Path:
    p = Path(out)
    p.write_text(render(a, seals), encoding="utf-8")
    return p
