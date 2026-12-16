import json
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from intelligence import journal_reader as jr  # noqa: E402
from intelligence import store  # noqa: E402

SAMPLE = Path(__file__).parent / "fixtures" / "journal_sample"


@pytest.fixture()
def jdir(tmp_path):
    d = tmp_path / "j"
    shutil.copytree(SAMPLE, d)
    return d


def test_python_verifies_rust_written_chain(jdir):
    rep = jr.verify(jdir)
    assert rep.ok, rep.errors
    assert rep.records == 8


def test_tampering_is_detected(jdir):
    seg = next(jdir.glob("*.ndjson"))
    lines = seg.read_text(encoding="utf-8").splitlines()
    r = json.loads(lines[2])
    r["d"]["lat"] = 1.23
    lines[2] = json.dumps(r, separators=(",", ":"))
    seg.write_text("\n".join(lines) + "\n", encoding="utf-8")
    rep = jr.verify(jdir)
    assert not rep.ok and "hash chain broken" in rep.errors[0]
    with pytest.raises(store.JournalIntegrityError):
        store.build(jdir)


def test_deleted_record_is_a_sequence_gap(jdir):
    seg = next(jdir.glob("*.ndjson"))
    lines = seg.read_text(encoding="utf-8").splitlines()
    del lines[3]
    seg.write_text("\n".join(lines) + "\n", encoding="utf-8")
    assert not jr.verify(jdir).ok


def test_torn_tail_is_recoverable_not_tampering(jdir):
    seg = next(jdir.glob("*.ndjson"))
    with open(seg, "a", encoding="utf-8") as f:
        f.write('{"q":8,"t":3')
    assert jr.verify(jdir).ok


def test_export_defaults_to_hardware_only_and_keeps_provenance(jdir, tmp_path):
    con = store.build(jdir)
    assert con.execute("SELECT count(*) FROM tracks").fetchone()[0] == 6
    n = store.export_parquet(con, tmp_path / "t.parquet")
    assert n == 5  # the simulated track is excluded unless asked for
    n_all = store.export_parquet(con, tmp_path / "all.parquet", sources=("hardware", "simulated"))
    assert n_all == 6


def test_simulation_export_is_marked_so_recorded_feed_refuses_it(jdir, tmp_path):
    con = store.build(jdir)
    out = tmp_path / "sim.json"
    store.export_simulation_json(con, out)
    assert store.EXPORT_MARKER in out.read_text()[:200]


def test_busiest_hours(jdir):
    con = store.build(jdir)
    assert con.execute("SELECT count(DISTINCT icao) FROM tracks WHERE source='hardware'").fetchone()[0] == 1
    assert store.busiest_hours(con)[0][1] == 1
