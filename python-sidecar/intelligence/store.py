"""DuckDB analytics store + training/simulation export built from a *verified* journal.

Provenance is never dropped: every row keeps ``source`` (hardware/simulated/osint/recorded/
internal). ``export_*`` functions default to hardware-only; mixing sources must be explicit.
Exports carry an ``aeropulse_export`` marker so AeroPulse's own Recorded-feed loader refuses to
replay its own output as if it were external recorded traffic.
"""
from __future__ import annotations

import json
from pathlib import Path

import duckdb

from .journal_reader import SOURCE_NAMES, iter_records, verify

EXPORT_MARKER = "aeropulse_export"


class JournalIntegrityError(RuntimeError):
    pass


def build(directory: str | Path, db_path: str = ":memory:", require_valid: bool = True) -> duckdb.DuckDBPyConnection:
    rep = verify(directory)
    if require_valid and not rep.ok:
        raise JournalIntegrityError("; ".join(rep.errors))
    con = duckdb.connect(db_path)
    con.execute("DROP TABLE IF EXISTS tracks")
    con.execute("DROP TABLE IF EXISTS events")
    con.execute(
        """CREATE TABLE events (seq BIGINT, ts_ms BIGINT, kind VARCHAR, source VARCHAR, data VARCHAR)"""
    )
    con.execute(
        """CREATE TABLE tracks (seq BIGINT, ts_ms BIGINT, source VARCHAR, icao VARCHAR, callsign VARCHAR,
           lat DOUBLE, lon DOUBLE, alt_ft DOUBLE, gs_kt DOUBLE, trk_deg DOUBLE, squawk VARCHAR)"""
    )
    ev, tr = [], []
    for r in iter_records(directory):
        src = SOURCE_NAMES.get(r["s"], r["s"])
        ev.append((r["q"], r["t"], r["k"], src, json.dumps(r["d"], sort_keys=True)))
        if r["k"] == "track":
            d = r["d"]
            tr.append((r["q"], r["t"], src, d.get("icao"), d.get("cs"), d.get("lat"), d.get("lon"),
                       d.get("alt"), d.get("gs"), d.get("trk"), d.get("sq")))
    if ev:
        con.executemany("INSERT INTO events VALUES (?,?,?,?,?)", ev)
    if tr:
        con.executemany("INSERT INTO tracks VALUES (?,?,?,?,?,?,?,?,?,?,?)", tr)
    return con


def _src_clause(sources: tuple[str, ...]) -> str:
    return "(" + ",".join("'" + s.replace("'", "") + "'" for s in sources) + ")"


def export_parquet(con, out_path: str | Path, sources: tuple[str, ...] = ("hardware",)) -> int:
    """Flight-track dataset for AI training / analytics. Hardware-only unless told otherwise."""
    out = str(out_path)
    con.execute(f"COPY (SELECT * FROM tracks WHERE source IN {_src_clause(sources)} ORDER BY ts_ms, seq) TO '{out}' (FORMAT PARQUET)")
    return con.execute(f"SELECT count(*) FROM tracks WHERE source IN {_src_clause(sources)}").fetchone()[0]


def export_simulation_json(con, out_path: str | Path, sources: tuple[str, ...] = ("hardware",)) -> int:
    """readsb-style snapshots for *internal* simulation/training use only.

    Marked as an AeroPulse export; the Recorded feed refuses it by design.
    """
    rows = con.execute(
        f"SELECT ts_ms, icao, callsign, lat, lon, alt_ft, gs_kt, trk_deg, squawk FROM tracks "
        f"WHERE source IN {_src_clause(sources)} ORDER BY ts_ms"
    ).fetchall()
    doc = {
        EXPORT_MARKER: {"provenance": list(sources), "purpose": "internal simulation/training"},
        "snapshots": [
            {"ts_ms": r[0], "hex": r[1], "flight": r[2], "lat": r[3], "lon": r[4], "alt_baro": r[5], "gs": r[6], "track": r[7], "squawk": r[8]}
            for r in rows
        ],
    }
    Path(out_path).write_text(json.dumps(doc))
    return len(rows)


def busiest_hours(con, sources: tuple[str, ...] = ("hardware",)) -> list[tuple[int, int]]:
    """(hour_of_day UTC, distinct aircraft) ordered busiest first."""
    return con.execute(
        f"SELECT CAST(date_part('hour', to_timestamp(ts_ms/1000.0)) AS INTEGER) h, count(DISTINCT icao) n "
        f"FROM tracks WHERE source IN {_src_clause(sources)} GROUP BY h ORDER BY n DESC, h"
    ).fetchall()
