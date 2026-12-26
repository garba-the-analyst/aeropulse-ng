"""Retrieval self-test: golden queries shipped with the knowledge base must return the expected document
(or nothing, for out-of-scope queries). Run at start-up and periodically; a failure means retrieval has
degraded (corrupted index, wrong KB, tokenizer change) and the AI layer reports it."""
from __future__ import annotations

from .rag import KnowledgeBase, split_doc


def run(kb: KnowledgeBase, golden: list[dict]) -> dict:
    fails = []
    for g in golden:
        hits = kb.search(g["query"], k=1)
        got = split_doc(hits[0].pid) if hits else None
        if got != g.get("expect_doc"):
            fails.append({"query": g["query"], "expected": g.get("expect_doc"), "got": got})
    n = len(golden)
    return {"total": n, "failed": len(fails), "pass": n > 0 and not fails, "failures": fails}
