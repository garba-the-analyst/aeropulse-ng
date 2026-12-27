"""Retrieval over a verified, curated knowledge base (SQLite FTS5, BM25, offline).

Design goals: precision over recall, and *refusal over guessing*.
* Passages carry authority (1 = regulation/official procedure, 2 = AeroPulse SOP, 3 = notes)
  and a document version/date; ranking = BM25 adjusted by authority.
* If the best hit does not clear ``min_score`` the store returns NO evidence, and the advisor
  must answer "not found in the knowledge base" instead of improvising.
* Every passage has a stable id used for citations; the guardrail rejects unknown ids.
"""
from __future__ import annotations

import re
import sqlite3
import threading
from dataclasses import dataclass
from pathlib import Path

_STOP = frozenset("""the and for are but not you your yours our ours his her its they them their what whats which who whom whose
when where why how this that these those with without from into onto over under about above below after before
again then than there here have has had having does did doing done can could should would will shall may might must
was were been being is am any all some each every both few more most other such only own same too very just also
get got give gave goes going let tell please want need like make made one two yesterday today tomorrow""".split())


def _locked(fn):
    def w(self, *a, **k):
        with self.lock:
            return fn(self, *a, **k)
    w.__name__ = fn.__name__
    w.__doc__ = fn.__doc__
    return w


_AUTH_BOOST = {1: 1.0, 2: 0.85, 3: 0.6}
_WORD = re.compile(r"[A-Za-z0-9]+")


@dataclass(frozen=True)
class Passage:
    pid: str
    doc: str
    section: str
    text: str
    authority: int
    version: str
    score: float = 0.0


def split_doc(pid: str) -> str:
    return pid.rpartition("#")[0]


def chunk(text: str, max_chars: int = 700) -> list[str]:
    """Splits on blank lines, then packs paragraphs up to max_chars (never mid-sentence if avoidable)."""
    out, cur = [], ""
    for para in re.split(r"\n\s*\n", text.strip()):
        para = " ".join(para.split())
        if not para:
            continue
        if cur and len(cur) + len(para) + 1 > max_chars:
            out.append(cur)
            cur = para
        else:
            cur = f"{cur} {para}".strip()
        while len(cur) > max_chars * 1.5:
            cut = cur.rfind(". ", 0, max_chars) + 1 or max_chars
            out.append(cur[:cut].strip())
            cur = cur[cut:].strip()
    if cur:
        out.append(cur)
    return out


class KnowledgeBase:
    # All access is serialised with an RLock: the HTTP service reads status while advising.
    def __init__(self, path: str | Path = ":memory:"):
        self.db = sqlite3.connect(str(path), check_same_thread=False)
        self.lock = threading.RLock()
        self.db.execute(
            "CREATE VIRTUAL TABLE IF NOT EXISTS fts USING fts5(text, section, doc UNINDEXED, pid UNINDEXED, authority UNINDEXED, version UNINDEXED, tokenize='porter unicode61')"
        )

    @_locked
    def add_document(self, doc: str, text: str, *, authority: int, version: str, section: str = "") -> list[str]:
        """Adds (or replaces) a document. Returns the passage ids created."""
        if authority not in _AUTH_BOOST:
            raise ValueError("authority must be 1, 2 or 3")
        if "#" in doc or not doc.strip():
            raise ValueError("document id must be non-empty and contain no '#'")
        self.remove_document(doc)
        ids = []
        for i, c in enumerate(chunk(text)):
            pid = f"{doc}#{i + 1}"
            self.db.execute("INSERT INTO fts(text,section,doc,pid,authority,version) VALUES (?,?,?,?,?,?)", (c, section, doc, pid, authority, version))
            ids.append(pid)
        self.db.commit()
        return ids

    @_locked
    def remove_document(self, doc: str) -> None:
        self.db.execute("DELETE FROM fts WHERE doc = ?", (doc,))
        self.db.commit()

    @_locked
    def count(self) -> int:
        return self.db.execute("SELECT count(*) FROM fts").fetchone()[0]

    @_locked
    def get(self, pid: str) -> Passage | None:
        r = self.db.execute("SELECT pid,doc,section,text,authority,version FROM fts WHERE pid = ?", (pid,)).fetchone()
        return Passage(r[0], r[1], r[2], r[3], int(r[4]), r[5]) if r else None

    @_locked
    def search(self, query: str, k: int = 4, min_score: float = 0.0, min_terms: int = 2) -> list[Passage]:
        words = [w for w in _WORD.findall(query.lower()) if len(w) > 2 and w not in _STOP]
        if not words:
            return []
        match = " OR ".join(f'"{w}"' for w in dict.fromkeys(words))
        rows = self.db.execute(
            "SELECT pid,doc,section,text,authority,version, -bm25(fts) FROM fts WHERE fts MATCH ? ORDER BY bm25(fts) LIMIT ?",
            (match, k * 3),
        ).fetchall()
        hits = [Passage(r[0], r[1], r[2], r[3], int(r[4]), r[5], r[6] * _AUTH_BOOST.get(int(r[4]), 0.5)) for r in rows]
        # Evidence gate: a passage must contain at least ``min_terms`` distinct query terms
        # (stemmed loosely by prefix), otherwise it is a coincidental match and is dropped.
        need = min(min_terms, len(set(words)))
        def covered(p: Passage) -> int:
            # Whole-word / word-prefix matching on tokens. (Plain substring matching let "the" and "won"
            # match inside "other"/"known", so unrelated questions were answered from an unrelated passage.)
            tokens = set(_WORD.findall(p.text.lower()))
            n = 0
            for w in set(words):
                stem = w[: max(4, len(w) - 2)] if len(w) > 4 else w
                n += any(t.startswith(stem) for t in tokens) if len(w) > 4 else (w in tokens)
            return n
        hits = [h for h in hits if covered(h) >= need and h.score > min_score]
        hits.sort(key=lambda p: -p.score)
        return hits[:k]
