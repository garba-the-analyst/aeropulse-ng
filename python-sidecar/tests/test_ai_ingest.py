import json
from pathlib import Path

import pytest

from ai import assistant, ingest, kb_loader

PARA = ("Separation between two aircraft is checked continuously by the surveillance system. " * 6).strip()


def meta(**kw):
    m = {"id": "T-1", "title": "T", "authority": 3, "version": "1", "licence": "test", "source_url": "x"}
    m.update(kw)
    return m


def test_import_requires_provenance_and_seals(tmp_path):
    src, out = tmp_path / "src", tmp_path / "out"
    src.mkdir()
    (src / "a.md").write_text(PARA)
    assert ingest.main(["import", str(src), str(out)]) == 1, "no meta -> refused"
    (src / "a.md.meta.json").write_text(json.dumps(meta()))
    assert ingest.main(["import", str(src), str(out)]) == 0
    loaded = kb_loader.load(out)
    assert not loaded.synthetic and loaded.kb.count() >= 1
    r = assistant.ask(loaded.kb, "how is separation checked by the surveillance system")
    assert r["answered"] and r["evidence"][0]["doc_id"] == "T-1"
    (out / "T-1.md").write_text("tampered " + PARA)
    with pytest.raises(kb_loader.KbError):
        kb_loader.load(out)


@pytest.mark.parametrize("bad", [{"id": "a#b"}, {"authority": 9}, {"licence": ""}])
def test_bad_metadata_refused(bad):
    with pytest.raises(ingest.IngestError):
        ingest.check_meta(meta(**bad), "f")


def test_normalise_rejoins_wrapped_text():
    assert "separation" in ingest.normalise("sepa-\nration is\nchecked.\n\nNext.")


def test_product_kb(tmp_path):
    d = tmp_path / "docs"
    d.mkdir()
    (d / "HELP.md").write_text("# Help\n\n" + PARA)
    out = tmp_path / "kb"
    assert ingest.main(["product", str(d), str(out), "--version", "2.6.0"]) == 0
    assert kb_loader.load(out).kb.count() >= 1


def test_evaluation_harness_gates_pass_on_extractive_fallback():
    from ai import evaluate
    assert evaluate.main(["--kb", str(Path(__file__).resolve().parents[1] / "ai" / "kb_sample")]) == 0


def test_kb_hash_is_line_ending_safe_but_detects_real_changes(tmp_path):
    f = tmp_path / "a.md"
    f.write_bytes(b"line one\nline two\n")
    h = kb_loader.sha256_file(f)
    f.write_bytes(b"line one\r\nline two\r\n")  # what a Windows checkout does
    assert kb_loader.sha256_file(f) == h
    f.write_bytes(b"line one\nline TWO\n")
    assert kb_loader.sha256_file(f) != h


def test_governor_sample_works_without_getloadavg(monkeypatch):
    import os
    from ai import governor
    monkeypatch.delattr(os, "getloadavg", raising=False)
    assert governor.read_sample().load_1m_per_core == 0.0


def test_unrelated_questions_are_refused_on_a_realistic_kb(tmp_path):
    """Regression: 'who won the football match yesterday' was answered from an unrelated passage because
    stop words matched as substrings ('the' in 'other')."""
    docs = tmp_path / "d"
    docs.mkdir()
    (docs / "A.md").write_text("# A\n\n" + "The other operator must not know whether the journal was verified. " * 8)
    (docs / "B.md").write_text("# B\n\n" + "A match between the manifest hash and the file means the document is unchanged. " * 8)
    out = tmp_path / "kb"
    assert ingest.main(["product", str(docs), str(out), "--version", "1"]) == 0
    kb = kb_loader.load(out).kb
    for q in ("who won the football match yesterday", "what is the capital of france", "best pizza recipe in lagos"):
        assert not assistant.ask(kb, q)["answered"], q
    assert assistant.ask(kb, "was the journal verified by the operator")["answered"]
