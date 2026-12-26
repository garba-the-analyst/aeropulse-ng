"""Speech output backends. The AI layer only ever hands these pre-validated, templated strings.

  NullSpeech    - records what would be said (tests, silent mode)
  CommandSpeech - pipes text to a local TTS command on stdin (espeak-ng, or piper | aplay); no shell, no network
Text is length-limited and stripped of control characters before it reaches any process.
"""
from __future__ import annotations

import shutil
import subprocess
import threading

MAX_CHARS = 240


def clean(text: str) -> str:
    return "".join(c for c in text if c.isprintable())[:MAX_CHARS].strip()


class NullSpeech:
    def __init__(self):
        self.said: list[str] = []

    def __call__(self, text: str) -> None:
        t = clean(text)
        if t:
            self.said.append(t)


class CommandSpeech:
    """argv is a fixed list (never built from alert text). Runs in a daemon thread; one utterance at a time."""

    def __init__(self, argv: list[str]):
        if not argv or shutil.which(argv[0]) is None:
            raise FileNotFoundError(f"speech command not found: {argv[:1]}")
        self.argv = list(argv)
        self._busy = threading.Lock()

    def __call__(self, text: str) -> None:
        t = clean(text)
        if not t or not self._busy.acquire(blocking=False):
            return  # drop rather than queue stale announcements behind a long one

        def run():
            try:
                subprocess.run(self.argv, input=t.encode(), timeout=20, check=False,
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            except (OSError, subprocess.SubprocessError):
                pass
            finally:
                self._busy.release()
        threading.Thread(target=run, daemon=True).start()


def default_speech() -> "NullSpeech | CommandSpeech":
    for argv in (["espeak-ng", "--stdin", "-s", "150"], ["espeak", "--stdin", "-s", "150"]):
        if shutil.which(argv[0]):
            return CommandSpeech(argv)
    return NullSpeech()
