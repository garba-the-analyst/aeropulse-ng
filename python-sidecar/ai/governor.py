"""Resource governor: decides how much AI the Pi can afford *right now*.

Modes (worst wins): FULL -> REDUCED -> EXTRACTIVE (retrieval only, no generation) -> OFF.
Inputs are read from /proc and /sys (Linux); everything is injectable for tests. The radar
picture has priority: under pressure the AI degrades first, and with hysteresis so the mode
does not flap.
"""
from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path

FULL, REDUCED, EXTRACTIVE, OFF = "full", "reduced", "extractive", "off"
_ORDER = [FULL, REDUCED, EXTRACTIVE, OFF]


@dataclass
class Sample:
    mem_available_mb: float
    temp_c: float | None
    load_1m_per_core: float


def read_sample() -> Sample:
    mem = 1e9
    try:
        for line in Path("/proc/meminfo").read_text().splitlines():
            if line.startswith("MemAvailable:"):
                mem = int(line.split()[1]) / 1024
    except OSError:
        pass
    temp = None
    try:
        temp = int(Path("/sys/class/thermal/thermal_zone0/temp").read_text()) / 1000
    except (OSError, ValueError):
        pass
    try:
        import os
        load = os.getloadavg()[0] / (os.cpu_count() or 1)
    except (OSError, AttributeError):  # AttributeError: Windows has no os.getloadavg (load/memory are then "unknown")
        load = 0.0
    return Sample(mem, temp, load)


class Governor:
    def __init__(self, model_mb: float = 1800, reduced_model_mb: float = 700, hysteresis_ticks: int = 5):
        self.model_mb, self.reduced_model_mb, self.hys = model_mb, reduced_model_mb, hysteresis_ticks
        self.mode, self._calm = FULL, 0

    def _target(self, s: Sample) -> str:
        if s.mem_available_mb < 350 or (s.temp_c is not None and s.temp_c >= 85):
            return OFF
        if s.mem_available_mb < self.reduced_model_mb + 250 or (s.temp_c is not None and s.temp_c >= 80) or s.load_1m_per_core > 1.3:
            return EXTRACTIVE
        if s.mem_available_mb < self.model_mb + 400 or (s.temp_c is not None and s.temp_c >= 72) or s.load_1m_per_core > 0.9:
            return REDUCED
        return FULL

    def update(self, s: Sample) -> str:
        t = self._target(s)
        if _ORDER.index(t) > _ORDER.index(self.mode):  # degrade immediately
            self.mode, self._calm = t, 0
        elif t != self.mode:  # recover only after sustained calm, one step at a time
            self._calm += 1
            if self._calm >= self.hys:
                self.mode = _ORDER[_ORDER.index(self.mode) - 1]
                self._calm = 0
        else:
            self._calm = 0
        return self.mode
