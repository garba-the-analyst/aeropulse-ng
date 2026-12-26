"""Knowledge-base authoring CLI:  python -m ai.kb seal|verify|selftest <dir>"""
import json
import os
import sys

from . import kb_loader, selftest


def main(argv: list[str]) -> int:
    if len(argv) != 2 or argv[0] not in ("seal", "verify", "selftest"):
        print(__doc__)
        return 2
    cmd, d = argv
    if cmd == "seal":
        key = os.environ.get("AEROPULSE_KB_KEY")
        kb_loader.seal_manifest(d, key.encode() if key else None)
        print("sealed" + (" and signed" if key else " (unsigned: set AEROPULSE_KB_KEY to sign)"))
        return 0
    try:
        l = kb_loader.load(d)
    except kb_loader.KbError as e:
        print(f"REFUSED: {e}")
        return 1
    if cmd == "verify":
        print(f"OK: {l.kb.count()} passages, synthetic={l.synthetic}, signed={l.signed}, unlisted files={l.unlisted_files}")
        return 0
    r = selftest.run(l.kb, l.golden)
    print(json.dumps(r, indent=2))
    return 0 if r["pass"] else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
