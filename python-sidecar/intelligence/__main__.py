"""python -m intelligence <command> <journal-dir> [options]

  verify    <dir>                      verify the hash chain
  seal      <dir> [--key-env VAR]      seal complete UTC days (HMAC if the env var holds a key)
  seals     <dir> [--key-env VAR]      verify the seals
  usage     <dir> [--day D] [--out F] [--key-env VAR]   export the tamper-evident usage log
  report    <dir> --lat L --lon L [--day D] [--sources hw,sim] --out report.html
  incident  <dir> [--component C]      print the incident bundle as JSON
  parquet   <dir> --out F [--sources hw]   training/analytics export (hardware only by default)
"""
import argparse
import json
import os
import sys
from pathlib import Path

from . import patterns, report, sessions, troubleshoot, usage_log
from .journal_reader import verify


def _key(a):
    v = os.environ.get(a.key_env) if getattr(a, "key_env", None) else None
    return v.encode() if v else None


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(prog="intelligence")
    ap.add_argument("cmd", choices=["verify", "seal", "seals", "usage", "report", "incident", "parquet"])
    ap.add_argument("dir")
    ap.add_argument("--key-env", default=None)
    ap.add_argument("--day", default=None)
    ap.add_argument("--out", default=None)
    ap.add_argument("--lat", type=float)
    ap.add_argument("--lon", type=float)
    ap.add_argument("--sources", default="hw")
    ap.add_argument("--component", default=None)
    a = ap.parse_args(argv)
    sources = tuple(s for s in a.sources.split(",") if s)
    if a.cmd == "verify":
        r = verify(a.dir)
        print(json.dumps({"ok": r.ok, "records": r.records, "segments": r.segments, "head": r.last_hash, "errors": r.errors}, indent=2))
        return 0 if r.ok else 1
    if a.cmd == "seal":
        print("sealed:", sessions.seal_days(a.dir, _key(a)))
        return 0
    if a.cmd == "seals":
        r = sessions.verify_seals(a.dir, _key(a))
        print(json.dumps(r, indent=2))
        return 0 if r["ok"] else 1
    if a.cmd == "usage":
        d = usage_log.export_report(a.dir, a.out or "usage_log.json", _key(a), a.day)
        print(f"{len(d['entries'])} entries, journal_ok={d['journal_ok']}, seals_ok={d['seals_ok']} -> {a.out or 'usage_log.json'}")
        return 0 if d["journal_ok"] else 1
    if a.cmd == "report":
        if a.lat is None or a.lon is None:
            ap.error("--lat and --lon (station position) are required")
        an = patterns.analyse(a.dir, (a.lat, a.lon), sources, a.day)
        p = report.write(an, a.out or "report.html", sessions.verify_seals(a.dir, _key(a)))
        print("wrote", p)
        return 0
    if a.cmd == "incident":
        print(json.dumps(troubleshoot.incident_bundle(a.dir, a.component), indent=2))
        return 0
    from . import store
    names = {"hw": "hardware", "sim": "simulated", "osint": "osint", "rec": "recorded"}
    con = store.build(a.dir)
    n = store.export_parquet(con, a.out or "tracks.parquet", tuple(names.get(s, s) for s in sources))
    print(f"exported {n} rows")
    return 0


if __name__ == "__main__":
    sys.exit(main())
