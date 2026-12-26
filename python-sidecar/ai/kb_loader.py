"""Verified knowledge-base loading.

A knowledge base is a directory with ``manifest.json``::

  {"format": 1, "name": "...", "documents": [
      {"id": "DOC-1", "title": "...", "file": "doc1.md", "authority": 1, "version": "2026-01", "sha256": "<hex>", "synthetic": false}],
   "golden": [{"query": "...", "expect_doc": "DOC-1"}]}

* Every listed file must exist and match its SHA-256, otherwise the whole base is refused.
* Files in the directory that are not listed are ignored (and reported), so nothing sneaks in.
* Optional authenticity: if ``manifest.sig`` exists and the environment variable ``AEROPULSE_KB_KEY``
  is set, the file must equal HMAC-SHA256(key, manifest.json bytes), otherwise the base is refused.
* ``synthetic: true`` marks test material. A base containing any synthetic document is reported as
  synthetic so it can never look like a production knowledge base.

Who decides that a document is *correct* (the real regulation text) is a human process: this module
only guarantees that what is loaded is exactly what was approved.
"""
from __future__ import annotations

import hashlib
import hmac
import json
import os
from dataclasses import dataclass, field
from pathlib import Path

from .rag import KnowledgeBase


class KbError(Exception):
    pass


@dataclass
class LoadedKb:
    kb: KnowledgeBase
    name: str
    documents: list[dict]
    golden: list[dict]
    synthetic: bool
    signed: bool
    unlisted_files: list[str] = field(default_factory=list)


TEXT_SUFFIXES = {".md", ".txt"}


def sha256_file(path: Path) -> str:
    """SHA-256 of a KB document. Text documents are hashed with CRLF folded to LF, so a Windows checkout
    (git autocrlf) of the same document verifies. Any other change to the bytes still changes the hash."""
    data = Path(path).read_bytes()
    if Path(path).suffix.lower() in TEXT_SUFFIXES:
        data = data.replace(b"\r\n", b"\n")
    return hashlib.sha256(data).hexdigest()


def seal_manifest(directory: str | Path, key: bytes | None = None) -> None:
    """Fills in sha256 for every listed document (and writes manifest.sig when a key is given). Authoring tool."""
    d = Path(directory)
    m = json.loads((d / "manifest.json").read_text(encoding="utf-8"))
    for doc in m["documents"]:
        doc["sha256"] = sha256_file(d / doc["file"])
    raw = json.dumps(m, indent=2, ensure_ascii=False).encode("utf-8")
    (d / "manifest.json").write_bytes(raw)
    if key:
        (d / "manifest.sig").write_text(hmac.new(key, raw, hashlib.sha256).hexdigest())


def load(directory: str | Path, db_path: str = ":memory:") -> LoadedKb:
    d = Path(directory)
    mpath = d / "manifest.json"
    if not mpath.is_file():
        raise KbError(f"no manifest.json in {d}")
    raw = mpath.read_bytes()
    try:
        m = json.loads(raw)
        docs = m["documents"]
    except (ValueError, KeyError) as e:
        raise KbError(f"manifest unreadable: {e}")
    signed = False
    sig = d / "manifest.sig"
    key = os.environ.get("AEROPULSE_KB_KEY")
    if sig.is_file() and key:
        want = hmac.new(key.encode(), raw, hashlib.sha256).hexdigest()
        if not hmac.compare_digest(want, sig.read_text().strip()):
            raise KbError("manifest signature invalid")
        signed = True
    kb = KnowledgeBase(db_path)
    listed = {"manifest.json", "manifest.sig"}
    for doc in docs:
        f = d / doc["file"]
        listed.add(doc["file"])
        if not f.is_file():
            raise KbError(f"missing document file {doc['file']}")
        if not doc.get("sha256") or sha256_file(f) != doc["sha256"]:
            raise KbError(f"{doc['file']} does not match its manifest hash")
        kb.add_document(doc["id"], f.read_text(encoding="utf-8"), authority=int(doc["authority"]), version=str(doc["version"]), section=doc.get("title", ""))
    unlisted = sorted(p.name for p in d.iterdir() if p.is_file() and p.name not in listed)
    return LoadedKb(kb, m.get("name", d.name), docs, m.get("golden", []), any(x.get("synthetic") for x in docs), signed, unlisted)
