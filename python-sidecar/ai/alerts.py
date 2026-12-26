"""Alert manager: turns validated advisories into an ordered, de-duplicated, rate-limited alert queue.

Design rules (alert fatigue is a safety problem, not a UX problem):
  * Severity comes from the advisory (decided by code, never by the model).
  * The same (kind, subject) is not re-announced inside DEDUPE_S unless severity escalates.
  * Spoken announcements are limited to caution/warning; info is visual only.
  * A global spoken-announcement budget per minute stops a failing sensor from talking all shift.
  * Everything spoken is built from a fixed template + validated advisory headline; free model text is never voiced.
  * Acknowledge silences repeats for that alert; it never deletes it from the log.
"""
from __future__ import annotations

import heapq
import threading
import time
from dataclasses import dataclass, field
from typing import Callable

RANK = {"info": 0, "caution": 1, "warning": 2}
DEDUPE_S = 120.0
SPEECH_PER_MIN = 6
REPEAT_UNACKED_WARNING_S = 30.0
MAX_ACTIVE = 100


@dataclass
class Alert:
    key: str
    advisory: dict
    severity: str
    created_s: float
    last_spoken_s: float | None = None
    acknowledged_by: str | None = None
    count: int = 1
    spoken_text: str = ""

    def public(self) -> dict:
        return {"key": self.key, "severity": self.severity, "headline": self.advisory.get("headline", ""),
                "advisory_id": self.advisory.get("id"), "count": self.count, "created_s": self.created_s,
                "acknowledged_by": self.acknowledged_by, "spoken": bool(self.last_spoken_s)}


def speech_text(adv: dict) -> str:
    """Fixed-template announcement. Only the validated headline is interpolated; no free-form model text."""
    sev = adv.get("severity", "info")
    lead = {"warning": "Warning.", "caution": "Caution."}.get(sev, "")
    head = "".join(c for c in str(adv.get("headline", "")) if c.isalnum() or c in " .,-/")[:100]
    return f"{lead} {head}. Advisory only. See the screen for details.".strip()


class AlertManager:
    def __init__(self, speak: Callable[[str], None] | None = None, clock: Callable[[], float] = time.monotonic):
        self._speak, self._clock = speak, clock
        self._lock = threading.RLock()
        self._active: dict[str, Alert] = {}
        self._spoken_times: list[float] = []
        self.suppressed_speech = 0

    def _budget_ok(self, now: float) -> bool:
        self._spoken_times = [t for t in self._spoken_times if now - t < 60]
        return len(self._spoken_times) < SPEECH_PER_MIN

    def _announce(self, a: Alert, now: float) -> None:
        if self._speak is None or RANK[a.severity] < RANK["caution"]:
            return
        if not self._budget_ok(now):
            self.suppressed_speech += 1
            return
        a.spoken_text = speech_text({**a.advisory, "severity": a.severity})
        a.last_spoken_s = now
        self._spoken_times.append(now)
        try:
            self._speak(a.spoken_text)
        except Exception:  # speech must never break alerting
            pass

    def submit(self, advisory: dict, subject: str = "") -> Alert:
        """Register an advisory. Returns the (possibly existing) alert for its key."""
        sev = advisory.get("severity", "info")
        if sev not in RANK:
            sev = "info"
        key = f"{advisory.get('request_id', advisory.get('id', ''))}" if not subject else subject
        now = self._clock()
        with self._lock:
            cur = self._active.get(key)
            if cur and now - cur.created_s < DEDUPE_S and RANK[sev] <= RANK[cur.severity]:
                cur.count += 1
                if (cur.severity == "warning" and not cur.acknowledged_by and cur.last_spoken_s is not None
                        and now - cur.last_spoken_s >= REPEAT_UNACKED_WARNING_S):
                    self._announce(cur, now)  # unacknowledged warnings repeat, still budget-limited
                return cur
            a = Alert(key=key, advisory=advisory, severity=sev, created_s=now)
            self._active[key] = a
            if len(self._active) > MAX_ACTIVE:
                oldest = min(self._active.values(), key=lambda x: (RANK[x.severity], x.created_s))
                self._active.pop(oldest.key, None)
            self._announce(a, now)
            return a

    def acknowledge(self, key: str, operator: str) -> bool:
        with self._lock:
            a = self._active.get(key)
            if not a or not operator:
                return False
            a.acknowledged_by = operator
            return True

    def active(self) -> list[dict]:
        with self._lock:
            items = [(-RANK[a.severity], a.created_s, a.key) for a in self._active.values()]
            heapq.heapify(items)
            return [self._active[heapq.heappop(items)[2]].public() for _ in range(len(items))]
