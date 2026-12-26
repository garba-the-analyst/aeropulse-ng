import json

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
    assert evaluate.main(["--kb", "ai/kb_sample"]) == 0
