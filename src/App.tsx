import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Cable, Crosshair, ExternalLink, Maximize2, Ruler } from "lucide-react";
import MasterCommandBar from "./components/shared/MasterCommandBar";
import RadarCanvas, { SITE } from "./components/radar/RadarCanvas";
import InterceptPanel from "./components/defense/InterceptPanel";
import BootScreen from "./components/shared/BootScreen";
import Toaster from "./components/shared/Toaster";
import StatusBar from "./components/shared/StatusBar";
import CommandPalette, { type Command } from "./components/shared/CommandPalette";
import DevicesPanel from "./components/shared/DevicesPanel";
import { useDevices } from "./lib/devices";
import { PanelSkeleton, useSkeletonGate } from "./components/shared/Skeleton";
import { useTelemetry, useTelemetrySource, setSource } from "./hooks/useFlightTracks";
import { RANGE_OPTIONS_KM } from "./lib/units";
import { openOpsHud } from "./lib/ipc";
import { notify } from "./lib/notify";
import { startTour, tourSeen } from "./lib/tour";

type Tool = "none" | "ruler";
type Src = "sim" | "recorded" | "osint";

const SRC_NAME: Record<Src, string> = { sim: "Simulator", recorded: "Pre-recorded replay", osint: "Live OSINT" };

function groundKm(lat1: number, lon1: number, lat2: number, lon2: number): number {
  const dLat = ((lat2 - lat1) * Math.PI) / 180;
  const dLon = ((lon2 - lon1) * Math.PI) / 180;
  const mLat = ((lat1 + lat2) / 2) * (Math.PI / 180);
  const dx = dLon * Math.cos(mLat) * 111_320;
  const dy = dLat * 110_540;
  return Math.hypot(dx, dy) / 1000;
}

function isTypingTarget(t: EventTarget | null): boolean {
  const el = t as HTMLElement | null;
  if (!el?.tagName) return false;
  return el.tagName === "INPUT" || el.tagName === "TEXTAREA" || el.tagName === "SELECT" || el.isContentEditable;
}

export default function App() {
  const [booted, setBooted] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [devicesOpen, setDevicesOpen] = useState(false);
  const devs = useDevices();
  const devicesLost = devs.devices.filter((d) => d.state === "disconnected").length;
  const [rangeKm, setRangeKm] = useState(300);
  const [tool, setTool] = useState<Tool>("none");
  const snap = useTelemetry(2);
  const { source, hasLive, engineBuild } = useTelemetrySource();

  useEffect(() => {
    // Auto-open the operations HUD alongside the radar workspace.
    void openOpsHud();
  }, []);

  const stcaCount = snap?.stca_alerts.length ?? 0;
  const tracks = snap?.tracks ?? [];
  const inScope = tracks.filter((t) => groundKm(SITE.lat, SITE.lon, t.latitude, t.longitude) <= rangeKm);
  const offScope = tracks.length - inScope.length;
  const waiting = source !== "sim" && !hasLive;
  const feedLabel = source === "sim" ? "SIM" : source === "recorded" ? "REC" : "OSINT";
  const staleEngine = engineBuild === "legacy";
  const panelReady = useSkeletonGate(snap !== null, 4000);

  const fitAllTracks = useCallback(() => {
    if (tracks.length === 0) {
      notify({ level: "warning", title: "Nothing to frame", message: "The active feed has no tracks yet.", key: "fit-empty" });
      return;
    }
    const maxD = Math.max(...tracks.map((t) => groundKm(SITE.lat, SITE.lon, t.latitude, t.longitude)));
    const next = RANGE_OPTIONS_KM.find((r) => r >= Math.ceil(maxD * 1.15)) ?? 450;
    setRangeKm(next);
    notify({ level: "info", title: `Scope fitted to ${next} km`, message: `${tracks.length} track${tracks.length === 1 ? "" : "s"} framed.`, key: "fit" });
  }, [tracks]);

  // A source switch must visibly move the radar: auto-widen the range once
  // per feed so the new mode's tracks land on scope. Never shrinks the
  // operator's zoom — only widens when tracks fall outside it.
  const fitKeyRef = useRef("");
  const feedKey = source === "sim" ? "sim" : hasLive ? `${source}:live` : `${source}:wait`;
  useEffect(() => {
    if (feedKey.endsWith(":wait") || tracks.length === 0) return;
    if (fitKeyRef.current === feedKey) return;
    fitKeyRef.current = feedKey;
    const maxD = Math.max(...tracks.map((t) => groundKm(SITE.lat, SITE.lon, t.latitude, t.longitude)));
    setRangeKm((prev) => {
      if (prev >= maxD) return prev;
      const need = RANGE_OPTIONS_KM.find((r) => r >= Math.ceil(maxD * 1.15)) ?? 450;
      return need;
    });
  }, [feedKey, tracks]);

  // ---- Notifications (only once the boot screen has handed over) ----
  const prevStca = useRef(0);
  useEffect(() => {
    if (!booted) return;
    const prev = prevStca.current;
    prevStca.current = stcaCount;
    if (stcaCount > prev) {
      notify({
        level: "critical",
        title: "STCA — conflict detected",
        message: `${stcaCount} active conflict${stcaCount > 1 ? "s" : ""}. Review the flagged pair on the scope.`,
        key: "stca",
      });
    } else if (stcaCount === 0 && prev > 0) {
      notify({ level: "success", title: "Airspace clear", message: "All STCA conflicts resolved.", key: "stca" });
    }
  }, [stcaCount, booted]);

  const prevFeed = useRef<string | null>(null);
  useEffect(() => {
    if (!booted) return;
    if (prevFeed.current === null) {
      prevFeed.current = feedKey;
      return;
    }
    if (prevFeed.current === feedKey) return;
    const was = prevFeed.current;
    prevFeed.current = feedKey;
    if (feedKey.endsWith(":wait")) {
      notify({ level: "warning", title: `${SRC_NAME[source as Src] ?? source} selected`, message: "Waiting for the engine to emit tracks…", key: "feed" });
    } else if (was.endsWith(":wait")) {
      notify({ level: "success", title: `${SRC_NAME[source as Src] ?? source} feed live`, message: "Tracks are now on scope.", key: "feed" });
    } else {
      notify({ level: "info", title: `Source: ${SRC_NAME[source as Src] ?? source}`, key: "feed" });
    }
  }, [feedKey, source, booted]);

  useEffect(() => {
    if (booted && staleEngine) {
      notify({ level: "warning", title: "Old engine build", message: "Recorded/OSINT still carry simulator tracks. Restart scripts/desktop.sh to rebuild.", ttl: 12000, key: "stale" });
    }
  }, [staleEngine, booted]);

  // ---- Actions shared by toolbar, palette and keyboard ----
  const toggleRuler = useCallback(() => {
    setTool((t) => {
      const next = t === "ruler" ? "none" : "ruler";
      notify({ level: "info", title: next === "ruler" ? "Measure tool armed" : "Measure tool off", key: "ruler" });
      return next;
    });
  }, []);

  const runTour = useCallback(() => startTour(), []);

  const commands = useMemo<Command[]>(() => {
    const list: Command[] = [];
    for (const r of RANGE_OPTIONS_KM) {
      list.push({ id: `range-${r}`, group: "Display range", label: `Set range ${r} km`, run: () => setRangeKm(r) });
    }
    (Object.keys(SRC_NAME) as Src[]).forEach((s) =>
      list.push({ id: `src-${s}`, group: "Data source", label: `Source: ${SRC_NAME[s]}`, run: () => setSource(s) }),
    );
    list.push(
      { id: "fit", group: "Tools", label: "Fit scope to all tracks", shortcut: "F", run: fitAllTracks },
      { id: "measure", group: "Tools", label: "Toggle measure distance", shortcut: "M", run: toggleRuler },
      { id: "hud", group: "Windows", label: "Open Operations Display", run: () => void openOpsHud() },
      { id: "devices", group: "Windows", label: "Devices & connections (schematic)", shortcut: "D", run: () => setDevicesOpen(true) },
      { id: "tour", group: "Help", label: "Start guided walkthrough", shortcut: "?", run: runTour },
    );
    return list;
  }, [fitAllTracks, toggleRuler, runTour]);

  // ---- Keyboard ----
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setPaletteOpen((v) => !v);
        return;
      }
      if (isTypingTarget(e.target) || paletteOpen || e.ctrlKey || e.metaKey || e.altKey) return;
      if (document.querySelector(".driver-popover")) return; // tour owns the keyboard
      const k = e.key.toLowerCase();
      if (k === "m") toggleRuler();
      else if (k === "f") fitAllTracks();
      else if (k === "d") setDevicesOpen((v) => !v);
      else if (e.key === "?") runTour();
      else if (e.key === "Escape" && tool === "ruler") setTool("none");
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [paletteOpen, toggleRuler, fitAllTracks, runTour, tool]);

  // First launch: greet and run the walkthrough once.
  const handleBootDone = () => {
    setBooted(true);
    notify({ level: "success", title: "AeroPulse-NG online", message: "Press Ctrl/⌘ + K for commands, ? for the walkthrough.", key: "online" });
    if (!tourSeen()) setTimeout(runTour, 900);
  };

  return (
    <div className="radar-root">
      <MasterCommandBar rangeKm={rangeKm} onRangeChange={setRangeKm} />
      <div className="radar-body">
        <div className="radar-stage" data-tour="radar">
          <RadarCanvas rangeKm={rangeKm} rulerMode={tool === "ruler"} />
        </div>

        {(waiting || (panelReady && tracks.length === 0)) && (
          <div className="acquire" aria-live="polite">
            <span className="acquire-rings" aria-hidden />
            <div className="acquire-text">{waiting ? "AWAITING ENGINE FEED" : "NO TRACKS IN FEED"}</div>
            <div className="acquire-sub">{waiting ? `${feedLabel} source selected — Load & Play a file or wait for warm-up` : "Scope is live; nothing to display yet"}</div>
          </div>
        )}

        <div className="toolbar panel-bracket" data-tour="toolbar">
          <div className="panel-title">
            <Crosshair size={12} aria-hidden /> TACTICAL CONTROLS
          </div>
          <select
            aria-label="Radar data source"
            data-tour="source"
            value={source}
            onChange={(e) => setSource(e.target.value as Src)}
            title="Simulator (coded) default · Pre-recorded = engine replay · Live OSINT = internet"
          >
            <option value="sim">SRC: Simulator</option>
            <option value="recorded">SRC: Pre-recorded</option>
            <option value="osint">SRC: Live OSINT</option>
          </select>
          <button
            className={tool === "ruler" ? "active" : ""}
            onClick={toggleRuler}
            title="Measure distance and bearing between points — click to set start, move to measure, double-click to clear (M)"
          >
            <Ruler size={13} aria-hidden /> {tool === "ruler" ? "Measuring — Click Again" : "Measure Distance"}
          </button>
          <button onClick={() => setDevicesOpen(true)} data-tour="devices" title="Connected devices and how they are wired: receivers, antennas, audio (D)" className={devicesLost > 0 ? "pill-warn" : ""}>
            <Cable size={13} aria-hidden /> Devices{devicesLost > 0 ? ` (${devicesLost} lost)` : ""}
          </button>
          <button onClick={() => void openOpsHud()} title="Open operations display in new window">
            <ExternalLink size={13} aria-hidden /> Operations Display
          </button>
          <button
            onClick={fitAllTracks}
            disabled={tracks.length === 0}
            title={tracks.length === 0 ? "No tracks to frame" : "Widen range to include every track of the active feed (F)"}
          >
            <Maximize2 size={13} aria-hidden /> Fit
          </button>
          <span className={`pill ${stcaCount > 0 ? "pill-crit" : ""}`}>
            {stcaCount === 0 ? "No Conflicts" : `${stcaCount} Conflict${stcaCount > 1 ? "s" : ""}`}
          </span>
          <span
            className={`pill ${waiting || offScope > 0 ? "pill-warn" : ""}`}
            title={waiting ? "Engine not emitting yet — Load & Play a file or wait for warm-up" : `${feedLabel} · ${inScope.length} in scope · ${offScope} beyond ${rangeKm} km`}
          >
            {waiting
              ? `${feedLabel} · waiting for engine…`
              : tracks.length === 0
                ? `${feedLabel} · no tracks`
                : offScope > 0
                  ? `${feedLabel} · ${offScope} off-scope — widen range`
                  : `${feedLabel} · ${tracks.length} on scope`}
          </span>
          {staleEngine && (
            <span
              className="pill pill-crit"
              title="This window is talking to an engine built before source separation — sim_set_enabled is unknown, so recorded/OSINT still carry simulator tracks. Kill and restart scripts/desktop.sh to rebuild."
            >
              Old engine — restart desktop.sh
            </span>
          )}
        </div>

        {tool === "ruler" && (
          <div className="hint-bar">Click on the radar to set start point — move cursor to measure — double-click to clear</div>
        )}

        <div className="threat-dock" data-tour="threats">
          {panelReady ? <InterceptPanel /> : <PanelSkeleton title="Threat assessment" rows={4} />}
        </div>

        {/* STCA full-frame alert border — CSS-driven pulse (no render-time clock reads) */}
        <div className={`stca-frame ${stcaCount > 0 ? "on" : ""}`} aria-hidden />
      </div>
      <StatusBar
        engineUp={snap !== null}
        feedLabel={feedLabel}
        onScope={inScope.length}
        offScope={offScope}
        conflicts={stcaCount}
        onOpenPalette={() => setPaletteOpen(true)}
        onStartTour={runTour}
      />

      <Toaster />
      <DevicesPanel open={devicesOpen} onClose={() => setDevicesOpen(false)} />
      <CommandPalette open={paletteOpen} commands={commands} onClose={() => setPaletteOpen(false)} />
      {!booted && <BootScreen onDone={handleBootDone} />}
    </div>
  );
}
