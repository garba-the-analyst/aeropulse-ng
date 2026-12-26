import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from ai import governor as gov  # noqa: E402
from ai.advisor import Advisor, GuardrailViolation, validate  # noqa: E402
from ai.rag import KnowledgeBase, chunk  # noqa: E402

# SYNTHETIC TEST DOCUMENT. Not a real regulation or procedure.
SYN = ("Synthetic rule alpha: when two aircraft are predicted to lose separation, the controller reviews the conflict alert.\n\n"
       "Synthetic rule beta: runway inspection findings are reported to the airport duty manager within 15 minutes.")
FACTS = {"pair": "NGA101/NGA202", "min_separation_nm": "2.1", "time_to_cpa_s": "95"}
REQ = {"id": "r1", "kind": "conflict", "facts": FACTS, "max_tokens": 128}
CALM = gov.Sample(3000, 50, 0.2)


@pytest.fixture()
def kb():
    k = KnowledgeBase()
    k.add_document("SYN-1", SYN, authority=1, version="test")
    return k


def test_search_finds_relevant_and_refuses_irrelevant(kb):
    assert kb.search("conflict separation alert")[0].doc == "SYN-1"
    assert kb.search("volcano recipe banana") == []


def test_chunking_bounds():
    assert all(len(c) <= 1100 for c in chunk("word. " * 600))


def test_guardrails(kb):
    base = {"headline": "h", "rationale": "r", "suggested_actions": [], "citations": [], "facts_only": True}
    validate({**base, "rationale": "Separation 2.1 nm"}, FACTS, kb)
    with pytest.raises(GuardrailViolation):
        validate({**base, "rationale": "Separation 3.7 nm"}, FACTS, kb)  # invented number
    with pytest.raises(GuardrailViolation):
        validate({**base, "headline": "Aircraft cleared to land"}, FACTS, kb)
    with pytest.raises(GuardrailViolation):
        validate({**base, "citations": [{"doc_id": "NOPE", "passage_id": "1"}]}, FACTS, kb)


def test_model_over_3b_rejected(kb):
    with pytest.raises(ValueError):
        Advisor(kb, model_name="big", model_params_b=7.0)


def test_extractive_without_model_cites_real_passage(kb):
    a = Advisor(kb).advise(REQ, CALM)
    assert a["mode"] == "extractive"
    assert all(kb.get(c["doc_id"] + "#" + c["passage_id"]) for c in a["citations"])


def test_bad_model_output_falls_back(kb):
    liar = lambda p, n: '{"headline":"x","rationale":"Separation will be 9.9 nm","suggested_actions":[],"citations":[]}'
    a = Advisor(kb, generate=liar, model_name="t", model_params_b=2).advise(REQ, CALM)
    assert a["mode"] == "extractive" and "9.9" not in a["rationale"]


def test_garbage_model_output_falls_back(kb):
    a = Advisor(kb, generate=lambda p, n: "not json", model_name="t", model_params_b=2).advise(REQ, CALM)
    assert a["mode"] == "extractive"


def test_good_model_output_accepted(kb):
    ok = lambda p, n: '{"headline":"Conflict pair","rationale":"Predicted minimum separation 2.1 nm in 95 s.","suggested_actions":["Review the alert"],"citations":["SYN-1#1"],"confidence":0.8}'
    a = Advisor(kb, generate=ok, model_name="t", model_params_b=2).advise(REQ, CALM)
    assert a["mode"] == "full" and a["citations"][0] == {"doc_id": "SYN-1", "passage_id": "1"} and a["evidence"][0]["quote"].startswith("Synthetic rule alpha")


def test_no_evidence_says_so():
    k = KnowledgeBase()
    a = Advisor(k).advise({**REQ, "kind": "weather_change"}, CALM)
    assert a["facts_only"] and "No matching passage" in a["rationale"]


def test_off_mode_under_memory_pressure(kb):
    a = Advisor(kb).advise(REQ, gov.Sample(200, 50, 0.1))
    assert a["mode"] == "off" and a["citations"] == []


def test_governor_degrades_fast_recovers_slow():
    g = gov.Governor(hysteresis_ticks=3)
    assert g.update(CALM) == gov.FULL
    assert g.update(gov.Sample(3000, 83, 0.2)) == gov.EXTRACTIVE
    for _ in range(2):
        assert g.update(CALM) == gov.EXTRACTIVE
    assert g.update(CALM) == gov.REDUCED


def test_extractive_citation_tags_never_trip_the_number_guardrail():
    k = KnowledgeBase()
    k.add_document("DOC-9", "Synthetic rule gamma: the controller reviews every conflict alert and separation prediction promptly.", authority=1, version="t")
    for i in range(5):
        a = Advisor(k).advise({"id": f"z{i}", "kind": "conflict", "facts": {"pair": "A/B"}}, CALM)
        assert a["mode"] == "extractive"
