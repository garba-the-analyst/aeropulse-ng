"""Knowledge-base ingestion: turns source documents WITH PROVENANCE into a sealed KB directory.

    python -m ai.ingest import <source_dir> <out_kb_dir>      # md/txt/pdf each with <file>.meta.json
    python -m ai.ingest product <docs_dir> <out_kb_dir> --version 2.6.0   # AeroPulse's own docs as a KB

Rules (the point is that nothing enters the KB without a traceable origin):
  * every source needs a sidecar  <file>.meta.json  with: id, title, authority (1|2|3), version, licence, source_url
  * authority 1 = official regulation/procedure, 2 = organisational SOP / product documentation, 3 = notes/handbooks
  * the tool never downloads anything and never invents text; licences are recorded, not judged: the operator is
    responsible for having the right to use a source (ICAO documents, for example, are copyrighted)
  * PDFs are converted with `pdftotext` when present; otherwise the file is refused
  * output is sealed (SHA-256 per document); sign it by setting AEROPULSE_KB_KEY before `python -m ai.kb seal`
An optional  golden.json  in the source dir ([{"query": "...", "expect_doc": "ID"}]) becomes the retrieval self-test.
"""
from __future__ import annotations

import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

from . import kb_loader

REQUIRED = ("id", "title", "authority", "version", "licence", "source_url")
ID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$")


class IngestError(ValueError):
    pass


def normalise(text: str) -> str:
    text = text.replace("\r\n", "\n").replace("\r", "\n").replace("\x0c", "\n\n")
    text = "".join(c for c in text if c == "\n" or c == "\t" or c.isprintable())
    text = re.sub(r"(\w)-\n(\w)", r"\1\2", text)          # re-join words hyphenated at line ends
    text = re.sub(r"(?<![\n.:;])\n(?!\n|[-*#0-9])", " ", text)  # soft-wrapped lines -> one paragraph
    text = re.sub(r"[ \t]+", " ", text)
    return re.sub(r"\n{3,}", "\n\n", text).strip() + "\n"


def read_source(path: Path) -> str:
    ext = path.suffix.lower()
    if ext in (".md", ".txt"):
        return path.read_text(encoding="utf-8", errors="replace")
    if ext == ".pdf":
        if shutil.which("pdftotext") is None:
            raise IngestError(f"{path.name}: pdftotext not installed; cannot read PDF")
        r = subprocess.run(["pdftotext", "-layout", "-enc", "UTF-8", str(path), "-"], capture_output=True, timeout=300, check=False)
        if r.returncode != 0 or not r.stdout.strip():
            raise IngestError(f"{path.name}: no text could be extracted (scanned PDF? OCR is not done automatically)")
        return r.stdout.decode("utf-8", errors="replace")
    raise IngestError(f"{path.name}: unsupported type {ext}")


def check_meta(meta: dict, name: str) -> dict:
    missing = [k for k in REQUIRED if meta.get(k) in (None, "")]
    if missing:
        raise IngestError(f"{name}: metadata missing {missing}")
    if not ID_RE.match(str(meta["id"])):
        raise IngestError(f"{name}: id must be letters, digits, . _ - (no '#')")
    if meta["authority"] not in (1, 2, 3):
        raise IngestError(f"{name}: authority must be 1, 2 or 3")
    return meta


def build(entries: list[tuple[dict, str]], out: Path, kb_name: str, golden: list[dict] | None = None) -> dict:
    """entries = [(meta, text)]. Writes the KB directory and seals it. Returns a summary."""
    out.mkdir(parents=True, exist_ok=True)
    seen: set[str] = set()
    docs = []
    for meta, text in entries:
        if meta["id"] in seen:
            raise IngestError(f"duplicate document id {meta['id']}")
        seen.add(meta["id"])
        body = normalise(text)
        if len(body) < 200:
            raise IngestError(f"{meta['id']}: almost no text after conversion")
        (out / f"{meta['id']}.md").write_text(body, encoding="utf-8")
        docs.append({"id": meta["id"], "title": meta["title"], "file": f"{meta['id']}.md", "authority": meta["authority"],
                     "version": str(meta["version"]), "sha256": "", "synthetic": False,
                     "licence": meta["licence"], "source_url": meta["source_url"]})
    manifest = {"format": 1, "name": kb_name, "documents": docs}
    if golden:
        manifest["golden"] = golden
    (out / "manifest.json").write_text(json.dumps(manifest, indent=2, ensure_ascii=False), encoding="utf-8")
    kb_loader.seal_manifest(out)
    loaded = kb_loader.load(out)
    return {"documents": len(docs), "passages": loaded.kb.count(), "synthetic": loaded.synthetic}


def import_dir(src: Path, out: Path) -> dict:
    entries = []
    for f in sorted(src.iterdir()):
        if f.suffix.lower() not in (".md", ".txt", ".pdf") or f.name.endswith(".meta.json"):
            continue
        mp = f.with_name(f.name + ".meta.json")
        if not mp.is_file():
            raise IngestError(f"{f.name}: no {mp.name} (provenance is required)")
        entries.append((check_meta(json.loads(mp.read_text(encoding="utf-8")), f.name), read_source(f)))
    if not entries:
        raise IngestError("no source documents found")
    gp = src / "golden.json"
    return build(entries, out, src.name, json.loads(gp.read_text(encoding="utf-8")) if gp.is_file() else None)


def product_kb(docs: Path, out: Path, version: str) -> dict:
    entries = []
    for f in sorted(docs.glob("*.md")):
        did = "DOC-" + re.sub(r"[^A-Za-z0-9]+", "-", f.stem).strip("-").upper()
        entries.append(({"id": did, "title": f.stem.replace("_", " "), "authority": 2, "version": version,
                         "licence": "AeroPulse-NG project documentation", "source_url": f"repo:docs/{f.name}"}, f.read_text(encoding="utf-8")))
    if not entries:
        raise IngestError("no .md documents found")
    return build(entries, out, "aeropulse-product-docs")


def main(argv: list[str]) -> int:
    try:
        if len(argv) >= 3 and argv[0] == "import":
            print(json.dumps(import_dir(Path(argv[1]), Path(argv[2]))))
            return 0
        if len(argv) == 5 and argv[0] == "product" and argv[3] == "--version":
            print(json.dumps(product_kb(Path(argv[1]), Path(argv[2]), argv[4])))
            return 0
    except (IngestError, kb_loader.KbError, OSError, json.JSONDecodeError) as e:
        print(f"REFUSED: {e}")
        return 1
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
