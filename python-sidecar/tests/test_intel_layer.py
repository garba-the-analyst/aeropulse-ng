import json
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from intelligence import patterns, report, sessions, troubleshoot, usage_log  # noqa: E402
from intelligence.journal_reader import verify  # noqa: E402
from intelligence.testing import synthetic_day, write_journal  # noqa: E402

SITE = (9.0065, 7.2632)
D1 = 1_766_620_800_000  # 2025-12-25 00:00:00 UTC
D2 = D1 + 86_400_000


@pytest.fixture()
def jdir(tmp_path):
    ev = synthetic_day(D1, SITE, seed=1) + synthetic_day(D2, SITE, seed=2, aircraft=8)
    ev.append((D2 + 5 * 3_600_000, "track", "sim", {"icao": "ffffff", "cs": "SIM1", "lat": 9.1, "lon": 7.3, "alt": 3000.0, "gs": 100.0, "trk": 0.0, "sq": "1200"}))
    ev.sort(key=lambda e: e[0])
    return write_journal(tmp_path / "j", ev, segment_records=300)


def test_python_writer_matches_chain_definition(jdir):
    assert verify(jdir).ok


def test_seals_chain_verify_and_detect_tampering(jdir):
    done = sessions.seal_days(jdir, key=b"k", include_today=None)
    assert len(done) == 2
    assert sessions.verify_seals(jdir, b"k")["ok"]
    seal = jdir / "seals" / f"{done[0]}.seal.json"
    s = json.loads(seal.read_text())
    s["records"] += 1
    seal.write_text(json.dumps(s))
    r = sessions.verify_seals(jdir, b"k")
    assert not r["ok"] and "seal_chain_broken" in r["problems"][0]


def test_forged_seals_without_key_fail_hmac(jdir):
    sessions.seal_days(jdir, key=b"real")
    assert not sessions.verify_seals(jdir, b"other")["ok"]


def test_journal_edit_after_sealing_is_caught_by_chain_and_by_seal(jdir):
    sessions.seal_days(jdir)
    seg = sorted(jdir.glob("*.ndjson"))[0]
    lines = seg.read_text().splitlines()
    r = json.loads(lines[5])
    r["d"]["lat"] = 0.0
    lines[5] = json.dumps(r, separators=(",", ":"))
    seg.write_text("\n".join(lines) + "\n")
    assert not verify(jdir).ok
    with pytest.raises(RuntimeError):
        sessions.seal_days(jdir)


def test_pruned_days_are_reported_not_failed(jdir):
    sessions.seal_days(jdir)
    # simulate pruning of the first segments (as the Rust disk-budget pruner does) and record the continuation hash
    segs = sorted(jdir.glob("*.ndjson"))
    keep_from = segs[len(segs) // 2]
    last_removed = None
    for p in segs:
        if p == keep_from:
            break
        last_removed = json.loads(p.read_text().splitlines()[-1])["h"]
        p.unlink()
    (jdir / "PRUNED.json").write_text(json.dumps({"continues_from_hash": last_removed}))
    assert verify(jdir).ok
    r = sessions.verify_seals(jdir)
    assert r["ok"] and any(d["status"] == "journal_pruned" for d in r["days"])


def test_usage_log_lists_operator_actions_and_report_is_verifiable(jdir, tmp_path):
    entries = usage_log.usage_entries(jdir)
    assert any(e["actor"] == "controller1" and e["action"] == "set_surveyed_position" for e in entries)
    assert any(e["action"] == "session_start" for e in entries)
    out = tmp_path / "u.json"
    usage_log.export_report(jdir, out, b"k")
    assert usage_log.verify_report(out, b"k")
    doc = json.loads(out.read_text())
    doc["entries"][0]["actor"] = "someone-else"
    out.write_text(json.dumps(doc))
    assert not usage_log.verify_report(out, b"k")


def test_patterns_hardware_only_and_exclusions(jdir):
    a = patterns.analyse(jdir, SITE)
    assert a["aircraft"] == 12 and a["excluded_samples_by_source"] == {"simulated": 1}
    assert sum(a["hourly_aircraft"]) >= 12 and a["busiest_hour_utc"] in (6, 7, 8, 9, 12, 13, 17, 18)
    assert sum(a["entry_sectors"].values()) == 12
    assert len(a["alerts"]) == 2 and a["health_incidents"][0]["duration_s"] == 60
    both = patterns.analyse(jdir, SITE, ("hw", "sim"))
    assert both["aircraft"] == 13
    day2 = patterns.analyse(jdir, SITE, day=sessions.day_of(D2 + 1000))
    assert day2["aircraft"] == 8 and len(day2["alerts"]) == 1


def test_patterns_refuse_a_broken_journal(jdir):
    seg = sorted(jdir.glob("*.ndjson"))[0]
    seg.write_text(seg.read_text().replace('"alt":10000.0', '"alt":99999.0', 1))
    with pytest.raises(RuntimeError):
        patterns.analyse(jdir, SITE)


def test_emergency_squawk_detected(tmp_path):
    ev = synthetic_day(D1, SITE, aircraft=2)
    ev.append((D1 + 3_600_000, "track", "hw", {"icao": "abc123", "cs": "EMG1", "lat": 9.1, "lon": 7.3, "alt": 5000.0, "gs": 200.0, "trk": 90.0, "sq": "7700"}))
    ev.sort(key=lambda e: e[0])
    a = patterns.analyse(write_journal(tmp_path / "j", ev), SITE)
    assert a["emergency_squawks"][0]["meaning"] == "general emergency"


def test_report_is_self_contained_escapes_hostile_callsigns_and_shows_scope(jdir, tmp_path):
    ev = synthetic_day(D1, SITE, aircraft=2)
    ev.append((D1 + 3_600_000, "track", "hw", {"icao": "bad000", "cs": "<script>alert(1)</script>", "lat": 9.1, "lon": 7.3, "alt": 5000.0, "gs": 200.0, "trk": 90.0, "sq": "7700"}))
    ev.sort(key=lambda e: e[0])
    d = write_journal(tmp_path / "x", ev)
    html = report.render(patterns.analyse(d, SITE), sessions.verify_seals(d))
    assert "<script" not in html.lower() and "&lt;script&gt;" in html
    assert "http://" not in html and "https://" not in html
    assert "Journal chain verified" in html and "hardware" in html.lower()
    html2 = report.render(patterns.analyse(jdir, SITE, ("hw", "sim")))
    assert "not real traffic" in html2


def test_incident_bundle_gathers_evidence_without_concluding(jdir):
    b = troubleshoot.incident_bundle(jdir, "receiver_feed")
    assert b["found"] and b["facts"]["component"] == "receiver_feed" and b["facts"]["state"] == "failed"
    assert any(e["kind"] == "health" for e in b["timeline"])
    assert troubleshoot.incident_bundle(jdir, "nonexistent")["found"] is False


def test_overnight_reappearance_is_not_a_coverage_gap(tmp_path):
    """Same airframes on two consecutive days must not produce a day-long 'gap'."""
    from intelligence.patterns import analyse
    d = tmp_path / "j"
    # same seed => same ICAOs both days, the worst case for the old logic
    write_journal(d, synthetic_day(D1, SITE, seed=1) + synthetic_day(D2, SITE, seed=1))
    res = analyse(d, SITE)
    assert res["coverage_gaps"]["total_s"] < 86400
