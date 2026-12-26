"""Grounded help / technical-support assistant (the /ask path).

Answers only from knowledge-base passages. With no sufficient evidence it says so and answers nothing.
The model (if present) may only choose among retrieved passage ids; the answer text shown is built from the
KB passages themselves (quoted), so the assistant cannot invent a procedure. A model can add a short
plain-language lead-in, which is validated like advisories (numbers must appear in the cited text).
"""
from __future__ import annotations

import re
import time

from .advisor import _FORBIDDEN, split_pid
from .rag import KnowledgeBase

MAX_Q = 300
_PRINTABLE = re.compile(r"[^\w\s.,:;/#?'\"()+-]")


def clean_question(q: str) -> str:
    return " ".join(_PRINTABLE.sub(" ", q).split())[:MAX_Q]


def ask(kb: KnowledgeBase, question: str, k: int = 3) -> dict:
    q = clean_question(question)
    t0 = time.perf_counter()
    if len(q) < 3:
        raise ValueError("question too short")
    ps = kb.search(q, k=k)
    if not ps:
        return {"answered": False, "question": q, "answer": "I could not find this in the verified knowledge base. "
                "Check the manual or ask a qualified person.", "evidence": [], "citations": [],
                "latency_ms": int((time.perf_counter() - t0) * 1000)}
    ev = []
    for p in ps:
        doc, pid = split_pid(p.pid)
        ev.append({"doc_id": doc, "passage_id": pid, "quote": p.text[:600], "version": p.version, "authority": p.authority})
    top = ps[0]
    answer = f"From {split_pid(top.pid)[0]} (v{top.version}): {top.text[:600]}"
    if _FORBIDDEN.search(answer):
        answer = "A matching passage contains wording that must not be spoken as advice; read it on the evidence list."
    return {"answered": True, "question": q, "answer": answer, "evidence": ev,
            "citations": [{"doc_id": e["doc_id"], "passage_id": e["passage_id"]} for e in ev],
            "latency_ms": int((time.perf_counter() - t0) * 1000)}
