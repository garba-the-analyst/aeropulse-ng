import json
import threading
import urllib.request

from ai import assistant
from ai.alerts import AlertManager, speech_text
from ai.service import AiService, serve
from ai.speech import NullSpeech, clean

from pathlib import Path

KB = str(Path(__file__).resolve().parents[1] / "ai" / "kb_sample")


class Clock:
    def __init__(self):
        self.t = 1000.0

    def __call__(self):
        return self.t


def adv(sev="warning", rid="r1", head="Predicted loss of separation"):
    return {"id": "adv-" + rid, "request_id": rid, "severity": sev, "headline": head}


def test_speech_template_and_no_info_speech():
    sp = NullSpeech()
    m = AlertManager(sp, Clock())
    m.submit(adv("info", "a"), "x")
    assert sp.said == []
    m.submit(adv("warning", "b"), "y")
    assert sp.said and "Advisory only" in sp.said[0] and sp.said[0].startswith("Warning.")


def test_speech_text_strips_markup():
    t = speech_text({"severity": "caution", "headline": "<b>Bad</b>; rm -rf /"})
    assert "<" not in t and ";" not in t


def test_dedupe_escalation_and_ack():
    clk, sp = Clock(), NullSpeech()
    m = AlertManager(sp, clk)
    m.submit(adv("caution"), "k")
    m.submit(adv("caution"), "k")
    assert len(sp.said) == 1 and m.active()[0]["count"] == 2
    m.submit(adv("warning"), "k")  # escalation is announced again
    assert len(sp.said) == 2
    assert m.acknowledge("k", "op1") and not m.acknowledge("k", "")
    assert m.active()[0]["acknowledged_by"] == "op1"


def test_unacked_warning_repeats_but_budget_limits_speech():
    clk, sp = Clock(), NullSpeech()
    m = AlertManager(sp, clk)
    m.submit(adv("warning"), "w")
    clk.t += 31
    m.submit(adv("warning"), "w")
    assert len(sp.said) == 2
    for i in range(20):
        m.submit(adv("warning", f"s{i}"), f"s{i}")
    assert len(sp.said) <= 6 and m.suppressed_speech > 0


def test_speech_failure_does_not_break_alerting():
    def boom(_):
        raise RuntimeError("audio device gone")
    m = AlertManager(boom, Clock())
    assert m.submit(adv(), "z").severity == "warning"


def test_clean_control_chars():
    assert clean("hi\x00\x1b[31m there") == "hi[31m there"


def test_assistant_grounded_and_refuses_off_kb():
    svc = AiService(KB)
    r = assistant.ask(svc.kb, "what to do about a runway inspection finding")
    assert r["answered"] and r["evidence"] and r["citations"]
    r2 = assistant.ask(svc.kb, "best pizza recipe in lagos")
    assert not r2["answered"] and r2["evidence"] == []


def test_http_ask_ack_alerts_and_new_kinds():
    sp = NullSpeech()
    svc = AiService(KB, speech=sp)
    srv = serve(svc, 0)
    port = srv.server_address[1]
    threading.Thread(target=srv.serve_forever, daemon=True).start()

    def post(path, obj):
        rq = urllib.request.Request(f"http://127.0.0.1:{port}{path}", json.dumps(obj).encode(), {"Content-Type": "application/json"})
        with urllib.request.urlopen(rq) as r:
            return json.loads(r.read())
    try:
        a = post("/advise", {"id": "d1", "kind": "drone_fault", "subject": "drone:rwy1", "facts": {"drone": "RD-1", "fault": "battery"}})
        assert a["severity"] == "caution" and sp.said
        post("/advise", {"id": "i1", "kind": "integrity_failure", "subject": "chain", "facts": {"component": "journal"}})
        with urllib.request.urlopen(f"http://127.0.0.1:{port}/alerts") as r:
            al = json.loads(r.read())["alerts"]
        assert al[0]["severity"] == "warning"
        assert post("/ack", {"key": "chain", "operator": "ATCO-1"})["acknowledged"]
        q = post("/ask", {"question": "system fault failure surveillance component"})
        assert "answered" in q
    finally:
        srv.shutdown()
