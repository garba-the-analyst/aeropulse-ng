import DevicesPanel from "./components/shared/DevicesPanel";
import { useDevices } from "./lib/devices";
import { useState, useCallback, useEffect, useRef } from "react";
import MasterCommandBar from "./components/shared/MasterCommandBar";
import FlightStripTable from "./components/hud/FlightStripTable";
import WeatherGridHUD from "./components/hud/WeatherGridHUD";
import SystemMetrics from "./components/hud/SystemMetrics";
import AdvisoryPanel from "./components/hud/AdvisoryPanel";
import ThreatMatrix from "./components/defense/ThreatMatrix";
import AudioRoutingPanel from "./components/comms/AudioRoutingPanel";
import AircraftDetailPanel from "./components/hud/AircraftDetailPanel";

function frequencyForIcao(icao24: string): string {
  let h = 0; for (let i = 0; i < icao24.length; i++) h = (h * 31 + icao24.charCodeAt(i)) >>> 0;
  const step = h % 760; const khz = 118000 + step * 25;
  return `${(khz/1000).toFixed(3)}`;
}

// Top-level so React state survives parent re-renders (previously defined
// inside HudApp and remounted on every render). Uses invokeSafe with an
// air-gap offline label — OSINT defaults OFF per NDAiE contract.
function ReplayOsintBar() {
  const [replayPath, setReplayPath] = useState("datasources/acas.csv.gz");
  const [replaySpeed, setReplaySpeed] = useState(1);
  const [replayStatus, setReplayStatus] = useState("idle");
  const [osintEnabled, setOsintEnabled] = useState(false);
  const [osintStatus, setOsintStatus] = useState("offline (air-gap default)");
  const [src, setSrc] = useState<"sim" | "recorded" | "osint">(() => {
    try {
      const v = localStorage.getItem("ap-telemetry-source");
      if (v === "recorded" || v === "osint") return v;
      return "sim";
    } catch { return "sim"; }
  });
  const [staleEngine, setStaleEngine] = useState(false);
  const [liveAvail, setLiveAvail] = useState(false);
  const invoke = async (cmd: string, args?: Record<string, unknown>): Promise<unknown> => {
    const { invokeSafe } = await import("./lib/ipc");
    const res = await invokeSafe<string>(cmd, args);
    if (res !== null) return res;
    if (cmd === "replay_load") return `browser: set ${(args as Record<string, unknown>)?.path}`;
    if (cmd === "replay_control") return `browser: speed ${(args as Record<string, unknown>)?.speed}`;
    if (cmd === "osint_set_config") return `browser: osint ${JSON.stringify(args)} (air-gap: live fetch disabled)`;
    return "";
  };
  const browse = async () => {
    try {
      const mod = await import("@tauri-apps/plugin-dialog");
      const sel = await (mod as unknown as { open: (opts: unknown) => Promise<string | null> }).open({
        filters: [{ name: "Replay", extensions: ["csv", "gz", "json", "tar"] }],
        multiple: false,
        directory: false,
      });
      if (typeof sel === "string" && sel) setReplayPath(sel);
    } catch {
      // browser fallback: keep select
    }
  };
  const loadReplay = async () => {
    try {
      const res = await invoke("replay_load", { path: replayPath, speed: replaySpeed });
      setReplayStatus(String(res));
    } catch (e) { setReplayStatus(String(e)); }
  };
  const setPaused = async (p: boolean) => {
    try { const r = await invoke("replay_control", { paused: p }); setReplayStatus(String(r)); } catch (e) { setReplayStatus(String(e)); }
  };
  const setSpeed = async (s: number) => {
    setReplaySpeed(s);
    try { const r = await invoke("replay_control", { speed: s }); setReplayStatus(String(r)); } catch (e) { setReplayStatus(String(e)); }
  };
  const enableOsint = async (on: boolean) => {
    setOsintEnabled(on);
    try {
      const r = await invoke("osint_set_config", { cfg: { enabled: on, source: "adsbfi", bbox: [4, 2.5, 14, 15], poll_interval_s: 10, lab_ack: on } });
      setOsintStatus(String(r));
    } catch (e) { setOsintStatus(String(e)); }
  };
  const toggleOsint = async () => {
    const next = !osintEnabled;
    await enableOsint(next);
    // Keep SOURCE consistent with the injector state.
    if (next) {
      const mod = await import("./hooks/useFlightTracks");
      mod.setSource("osint");
      setSrc("osint");
    }
  };
  // Keep SOURCE selector in sync (HUD + Radar share localStorage key)
  // and mirror the backend OSINT truth (mode switches arm/disarm it).
  useEffect(() => {
    let alive = true;
    const poll = async () => {
      try {
        const mod = await import("./hooks/useFlightTracks");
        if (!alive) return;
        setLiveAvail(mod.hasLiveData());
        const s = mod.getSource();
        setSrc(s === "live" ? "recorded" : s);
        await mod.probeEngineBuild();
        setStaleEngine(mod.getEngineBuild() === "legacy");
        const { invokeSafe } = await import("./lib/ipc");
        const cfg = await invokeSafe<{ enabled: boolean }>("osint_status");
        if (cfg && typeof cfg.enabled === "boolean") setOsintEnabled(cfg.enabled);
      } catch { /* ignore */ }
    };
    void poll();
    const t = setInterval(poll, 1000);
    return () => { alive = false; clearInterval(t); };
  }, []);
  const switchSource = async (next: "sim" | "recorded" | "osint") => {
    const mod = await import("./hooks/useFlightTracks");
    mod.setSource(next);
    setSrc(next);
    if (next === "osint" && !osintEnabled) {
      await enableOsint(true);
    }
  };
  return (
    <div style={{ display: "flex", gap: "8px", alignItems: "center", padding: "6px 12px", background: "var(--ap-panel)", borderBottom: "1px solid var(--ap-border)", flexWrap: "wrap" }}>
      <span style={{ fontFamily: "var(--ap-font-mono)", fontSize: "10px", color: "var(--ap-text-dim)", letterSpacing: "0.06em" }}>SOURCE</span>
      <select value={src} onChange={e => void switchSource(e.target.value as "sim" | "recorded" | "osint")} title="Simulator (coded) by default · Pre-recorded = engine replay files · Live OSINT needs internet" style={{ fontSize: "11px", padding: "4px 6px", borderColor: src === "sim" ? "var(--ap-success)" : undefined }}>
        <option value="sim">Simulator (coded) — default {liveAvail ? "(engine ready)" : "(engine warming…)"}</option>
        <option value="recorded">Pre-recorded {liveAvail ? "(engine connected)" : "(engine waiting… load a file)"}</option>
        <option value="osint">Live OSINT — internet {osintEnabled ? "(online)" : "(click to go online)"}</option>
      </select>
      <span style={{ width: "1px", height: "16px", background: "var(--ap-border)", margin: "0 4px" }} />
      <span style={{ fontFamily: "var(--ap-font-mono)", fontSize: "10px", color: "var(--ap-text-dim)", letterSpacing: "0.06em" }}>REPLAY</span>
      <select value={replayPath} onChange={e => setReplayPath(e.target.value)} style={{ fontSize: "11px", padding: "4px 6px" }}>
        <option value="datasources/acas.csv.gz">acas.csv.gz (DF17 raw + pos — real-time)</option>
        <option value="datasources/operations.csv.gz">operations.csv.gz (events)</option>
        <option value="datasources/acas (1).csv.gz">acas (1).csv.gz</option>
        <option value="datasources/ax_arrivals_20260101.csv">ax_arrivals_20260101.csv</option>
      </select>
      <button onClick={browse} style={{ fontSize: "11px", padding: "4px 8px" }}>Browse…</button>
      <button onClick={loadReplay} style={{ fontSize: "11px", padding: "4px 8px" }}>Load & Play</button>
      <button onClick={() => setPaused(true)} style={{ fontSize: "11px", padding: "4px 8px" }}>Pause</button>
      <button onClick={() => setPaused(false)} style={{ fontSize: "11px", padding: "4px 8px" }}>Resume</button>
      <select value={replaySpeed} onChange={e => setSpeed(Number(e.target.value))} style={{ fontSize: "11px", padding: "4px 6px" }}>
        <option value={0.5}>0.5×</option><option value={1}>1×</option><option value={2}>2×</option><option value={4}>4×</option>
      </select>
      <span style={{ fontSize: "10px", color: "var(--ap-text-dim)" }}>{replayStatus}</span>
      <span style={{ width: "1px", height: "16px", background: "var(--ap-border)", margin: "0 4px" }} />
      <span style={{ fontFamily: "var(--ap-font-mono)", fontSize: "10px", color: "var(--ap-text-dim)", letterSpacing: "0.06em" }}>OSINT (air-gap: off)</span>
      <button onClick={toggleOsint} style={{ fontSize: "11px", padding: "4px 8px", background: osintEnabled ? "var(--ap-accent-soft)" : undefined }}>{osintEnabled ? "Online" : "Offline"}</button>
      <span style={{ fontSize: "10px", color: "var(--ap-text-dim)", maxWidth: "220px", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{osintStatus}</span>
      {staleEngine && (
        <span title="Engine predates source separation — restart scripts/desktop.sh to rebuild" style={{ fontSize: "10px", fontWeight: 700, color: "#fff", background: "rgba(229,72,77,0.35)", border: "1px solid var(--ap-critical)", borderRadius: "4px", padding: "4px 8px" }}>
          OLD ENGINE — RESTART desktop.sh
        </span>
      )}
      <span style={{ fontSize: "9px", color: "var(--ap-text-faint)", marginLeft: "auto" }}>Simulator default • Pre-recorded via Load & Play • Live OSINT needs internet</span>
    </div>
  );
}

type Pane = { x: number; y: number; w: number; h: number; z: number };
const LAYOUT_KEY = "ap-hud-layout-v2";

/**
 * Importance-weighted default layout. Columns and row weights reflect how much
 * space each panel's information deserves: the traffic list and alerts are the
 * primary working surfaces, aircraft detail and weather are secondary, system
 * health and audio are supporting.
 */
function layoutFor(bw: number, bh: number): Record<string, Pane> {
  const GAP = 12;
  const MIN_H = 280;
  type Col = { weight: number; rows: [string, number][] };
  let cols: Col[];
  if (bw >= 1400) {
    cols = [
      { weight: 0.40, rows: [["strips", 0.5], ["alerts", 0.22], ["advisor", 0.28]] },
      { weight: 0.30, rows: [["detail", 0.46], ["system", 0.54]] },
      { weight: 0.30, rows: [["weather", 0.50], ["comms", 0.50]] },
    ];
  } else if (bw >= 900) {
    cols = [
      { weight: 0.56, rows: [["strips", 0.5], ["alerts", 0.2], ["advisor", 0.3]] },
      { weight: 0.44, rows: [["detail", 0.3], ["weather", 0.28], ["system", 0.24], ["comms", 0.18]] },
    ];
  } else {
    cols = [{ weight: 1, rows: [["strips", 0.24], ["alerts", 0.12], ["advisor", 0.14], ["detail", 0.14], ["weather", 0.16], ["system", 0.16], ["comms", 0.12]] }];
  }
  const usableW = bw - GAP * (cols.length + 1);
  const out: Record<string, Pane> = {};
  let x = GAP;
  let z = 1;
  const totalH = Math.max(bh, cols.length === 1 ? 1900 : 760);
  for (const c of cols) {
    const w = Math.max(320, Math.floor(usableW * c.weight));
    let y = GAP;
    const usableH = totalH - GAP * (c.rows.length + 1);
    for (const [id, rw] of c.rows) {
      const h = Math.max(MIN_H, Math.floor(usableH * rw));
      out[id] = { x, y, w, h, z: z++ };
      y += h + GAP;
    }
    x += w + GAP;
  }
  return out;
}

function loadSavedLayout(ids: string[]): Record<string, Pane> | null {
  try {
    const raw = localStorage.getItem(LAYOUT_KEY);
    if (!raw) return null;
    const v = JSON.parse(raw) as Record<string, Pane>;
    for (const id of ids) {
      const p = v[id];
      if (!p || ![p.x, p.y, p.w, p.h].every(n => Number.isFinite(n)) || p.w < 200 || p.h < 150) return null;
    }
    return v;
  } catch { return null; }
}

export default function HudApp() {
  const validSections = ["strips","detail","weather","alerts","advisor","comms","system"];
  const getHashPanel = () => {
    if (typeof window === "undefined") return "";
    if (window.location.hash && window.location.hash.length > 1) return window.location.hash.slice(1).split("?")[0].split("&")[0];
    const href = window.location.href;
    const idx = href.indexOf("#");
    if (idx !== -1 && idx < href.length - 1) return href.slice(idx + 1).split("?")[0].split("&")[0];
    try {
      const sp = new URLSearchParams(window.location.search);
      const q = sp.get("panel") || sp.get("id");
      if (q && (validSections as string[]).includes(q)) return q;
    } catch { /* ignore */ }
    return "";
  };
  const isPopOut = typeof window !== "undefined" && !!getHashPanel();
  const initialSection = typeof window !== "undefined" ? getHashPanel() || "strips" : "strips";
  const [selected, setSelected] = useState<string | null>(null);
  const [activeSection, setActiveSection] = useState(() => validSections.includes(initialSection) ? initialSection : "strips");
  const [compactLayout, setCompactLayout] = useState(() =>
    isPopOut || (typeof window !== "undefined" &&
    (window.matchMedia("(max-width: 1400px)").matches ||
      window.matchMedia("(max-height: 850px)").matches)),
  );
  const [sectionOrder, setSectionOrder] = useState<string[]>(() => [...validSections]);
  const hudBodyRef = useRef<HTMLDivElement>(null);
  const [freeEnabled] = useState(true);
  const [panes, setPanes] = useState<Record<string, { x: number; y: number; w: number; h: number; z: number }>>({});
  const [zTick, setZTick] = useState(10);
  const isFree = freeEnabled && !isPopOut && Object.keys(panes).length > 0;
  const bringToFront = useCallback((id: string) => {
    setPanes(p => (p[id] ? { ...p, [id]: { ...p[id], z: zTick } } : p));
    setZTick(v => v + 1);
  }, [zTick]);

  const handleSelect = useCallback((icao24: string) => {
    setSelected(prev => prev === icao24 ? null : icao24);
  }, []);

  const handleTransmit = useCallback((icao24: string) => {
    const freq = frequencyForIcao(icao24);
    window.dispatchEvent(new CustomEvent("ap-tune-frequency", { detail: { freq } }));
    setActiveSection("comms");
    document.getElementById("sec-comms")?.scrollIntoView({ behavior: "smooth" });
  }, []);

  const popOut = (id: string, title: string) => {
    const hashUrl = `hud.html#${id}`;
    const hashUrlQ = `hud.html?panel=${id}#${id}`;
    try { localStorage.setItem("ap-popout-panel", id); } catch { /* ignore */ }
    try { sessionStorage.setItem("ap-popout-panel", id); } catch { /* ignore */ }
    let absUrl: string;
    try { absUrl = new URL(hashUrlQ, window.location.href).href; } catch { absUrl = `${window.location.origin}/hud.html?panel=${id}#${id}`; }
    if (absUrl.startsWith("tauri://") || absUrl.startsWith("https://tauri.localhost")) {
      absUrl = `http://localhost:1420/hud.html?panel=${id}#${id}`;
    }
    const hashUrlForTauri = hashUrlQ;
    const isTauri = typeof window !== "undefined" && ("__TAURI_INTERNALS__" in window || "__TAURI__" in (window as unknown as Record<string, unknown>));
    if (isTauri) {
      import("@tauri-apps/api/webviewWindow").then(({ WebviewWindow }) => {
        const label = `hud-${id}-${Date.now()}`;
        try {
          new WebviewWindow(label, { url: hashUrlForTauri, title: `AeroPulse-NG — ${title}`, width: 900, height: 700, resizable: true, center: true, visible: true });
        } catch {
          window.open(absUrl, "_blank", "width=900,height=700,scrollbars=yes,resizable=yes");
        }
      }).catch(() => window.open(absUrl, "_blank", "width=900,height=700,scrollbars=yes,resizable=yes"));
      return;
    }
    const win = window.open(absUrl, "_blank", "width=900,height=700,scrollbars=yes,resizable=yes");
    if (!win) alert("Pop-out blocked — please allow pop-ups for this site.");
    else win.focus?.();
  };

  const handleDragStart = (id: string) => (e: React.DragEvent) => {
    e.dataTransfer.setData("text/plain", id);
    e.dataTransfer.effectAllowed = "move";
  };
  const handleDragOver = (e: React.DragEvent) => { e.preventDefault(); e.dataTransfer.dropEffect = "move"; };
  const handleDrop = (targetId: string) => (e: React.DragEvent) => {
    e.preventDefault();
    const src = e.dataTransfer.getData("text/plain");
    if (!src || src === targetId) return;
    setSectionOrder(prev => {
      const arr = [...prev];
      const sIdx = arr.indexOf(src);
      const tIdx = arr.indexOf(targetId);
      if (sIdx === -1 || tIdx === -1) return prev;
      arr.splice(sIdx, 1);
      arr.splice(tIdx, 0, src);
      return arr;
    });
  };

  const onHeaderPointerDown = (id: string) => (e: React.PointerEvent) => {
    if (!isFree) return;
    if ((e.target as HTMLElement).closest(".popout-btn")) return;
    const cur = panes[id];
    if (!cur) return;
    bringToFront(id);
    customRef.current = true;
    const sx = cur.x, sy = cur.y, startX = e.clientX, startY = e.clientY;
    (e.currentTarget as HTMLElement).setPointerCapture?.(e.pointerId);
    const onMove = (ev: PointerEvent) => {
      setPanes(prev => {
        const c = prev[id]; if (!c) return prev;
        const body = hudBodyRef.current;
        const bw = body ? body.clientWidth : window.innerWidth;
        const bh = body ? body.clientHeight : 900;
        let nx = sx + ev.clientX - startX;
        let ny = sy + ev.clientY - startY;
        nx = Math.max(0, Math.min(nx, Math.max(0, bw - c.w - 2)));
        ny = Math.max(0, Math.min(ny, Math.max(0, bh - 60)));
        return { ...prev, [id]: { ...c, x: nx, y: ny } };
      });
    };
    const onUp = () => { window.removeEventListener("pointermove", onMove); window.removeEventListener("pointerup", onUp); };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };
  const onResizePointerDown = (id: string) => (e: React.PointerEvent) => {
    if (!isFree) return;
    e.stopPropagation();
    const cur = panes[id];
    if (!cur) return;
    bringToFront(id);
    customRef.current = true;
    const sw = cur.w, sh = cur.h, sx = e.clientX, sy = e.clientY;
    (e.target as HTMLElement).setPointerCapture?.(e.pointerId);
    const onMove = (ev: PointerEvent) => {
      setPanes(prev => {
        const c = prev[id]; if (!c) return prev;
        let nw = sw + ev.clientX - sx;
        let nh = sh + ev.clientY - sy;
        nw = Math.max(300, Math.min(nw, 1600));
        nh = Math.max(220, Math.min(nh, 1400));
        return { ...prev, [id]: { ...c, w: nw, h: nh } };
      });
    };
    const onUp = () => { window.removeEventListener("pointermove", onMove); window.removeEventListener("pointerup", onUp); };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  useEffect(() => {
    const handler = (e: Event) => {
      const icao = (e as CustomEvent<string>).detail;
      if (icao) setSelected(icao);
    };
    window.addEventListener("ap-select-aircraft", handler as EventListener);
    return () => window.removeEventListener("ap-select-aircraft", handler as EventListener);
  }, []);

  useEffect(() => {
    const widthQuery = window.matchMedia("(max-width: 1400px)");
    const heightQuery = window.matchMedia("(max-height: 850px)");
    const updateLayout = () => setCompactLayout(isPopOut || widthQuery.matches || heightQuery.matches);
    widthQuery.addEventListener("change", updateLayout);
    heightQuery.addEventListener("change", updateLayout);
    return () => {
      widthQuery.removeEventListener("change", updateLayout);
      heightQuery.removeEventListener("change", updateLayout);
    };
  }, [isPopOut]);

  useEffect(() => {
    if (!isPopOut) {
      try { localStorage.removeItem("ap-popout-panel"); } catch { /* ignore */ }
      try { sessionStorage.removeItem("ap-popout-panel"); } catch { /* ignore */ }
    }
  }, [isPopOut]);

  // Initialise panes: saved user layout if present, else the importance-weighted default.
  const [devicesOpen, setDevicesOpen] = useState(false);
  const devs = useDevices();
  const devicesLost = devs.devices.filter((d) => d.state === "disconnected").length;
  const customRef = useRef(false);
  const retile = useCallback((forceDefault: boolean) => {
    const body = hudBodyRef.current;
    const bwRaw = body ? body.clientWidth : 0;
    const bw = bwRaw > 200 ? bwRaw : Math.max(900, window.innerWidth - 24);
    // Height actually visible below the header bars (the body itself may be taller).
    const top = body ? body.getBoundingClientRect().top : 180;
    const bh = Math.max(700, window.innerHeight - Math.max(top, 0) - 4);
    if (bw < 100) return;
    const saved = forceDefault ? null : loadSavedLayout(validSections);
    if (saved) customRef.current = true;
    setPanes(saved ?? layoutFor(bw, bh));
    setZTick(validSections.length + 10);
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  useEffect(() => {
    if (isPopOut) return;
    retile(false);
    // Re-run once after layout stabilises (body width is final after the grid→free switch).
    const t = setTimeout(() => { if (!customRef.current) retile(false); }, 120);
    return () => clearTimeout(t);
  }, [isPopOut, retile]);
  useEffect(() => {
    if (isPopOut || !customRef.current || Object.keys(panes).length === 0) return;
    try { localStorage.setItem(LAYOUT_KEY, JSON.stringify(panes)); } catch { /* ignore */ }
  }, [panes, isPopOut]);
  const resetLayout = useCallback(() => {
    customRef.current = false;
    try { localStorage.removeItem(LAYOUT_KEY); } catch { /* ignore */ }
    retile(true);
  }, [retile]);

  const sectionsMap: Record<string, [string, React.ReactNode]> = {
    strips: ["Flight Strips", <FlightStripTable selectedIcao={selected} onSelect={handleSelect} />],
    detail: ["Aircraft", <AircraftDetailPanel icao24={selected} onClear={() => setSelected(null)} onTransmit={handleTransmit} />],
    weather: ["Weather", <WeatherGridHUD />],
    alerts: ["Alerts", <ThreatMatrix />],
    advisor: ["AI Advisor", <AdvisoryPanel />],
    comms: ["Audio And Communications", <AudioRoutingPanel selectedIcao={selected} />],
    system: ["System", <SystemMetrics />],
  };

  const isSinglePanel = isPopOut && validSections.includes(initialSection);
  const orderedSections = isSinglePanel ? [[initialSection, ...sectionsMap[initialSection]] as [string, string, React.ReactNode]] : sectionOrder.map(id => [id, ...sectionsMap[id]] as [string, string, React.ReactNode]);

  return (
    <div className={`hud-root ${isSinglePanel ? "single" : ""}`}>
      {!isSinglePanel && <MasterCommandBar rangeKm={150} onRangeChange={() => undefined} showEmergency={false} />}
      {isSinglePanel ? (
        <div style={{ padding: "8px 12px", background: "var(--ap-panel)", borderBottom: "1px solid var(--ap-border)", display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <span style={{ fontSize: "11px", fontWeight: 600, letterSpacing: "0.06em", textTransform: "uppercase", color: "var(--ap-text-dim)" }}>{String(sectionsMap[initialSection]?.[0] ?? initialSection)}</span>
          <button onClick={() => window.close()} style={{ padding: "4px 10px", fontSize: "11px" }}>Close</button>
        </div>
      ) : (
        <nav className="hud-nav">
          {[
            ["strips", "Flight Strips"],
            ["detail", "Aircraft"],
            ["weather", "Weather"],
            ["alerts", "Alerts"],
            ["advisor", "AI Advisor"],
            ["comms", "Audio"],
            ["system", "System"],
          ].map(([id, label]) => (
            <button
              key={id}
              className={activeSection === id ? "active" : ""}
              onClick={() => {
                setActiveSection(id);
                document.getElementById(`sec-${id}`)?.scrollIntoView({ behavior: "smooth", block: "start" });
              }}
            >
              {label}
            </button>
          ))}
          <button onClick={() => setDevicesOpen(true)} style={{ marginLeft: "auto" }} title="Connected devices and how they are wired (receivers, antennas, audio)">Devices{devicesLost > 0 ? ` (${devicesLost} lost)` : ""}</button>
          <button onClick={resetLayout} title="Restore the default importance-based panel layout" >Reset layout</button>
        </nav>
      )}
      {!isSinglePanel && (
        <ReplayOsintBar />
      )}
      <div
        ref={hudBodyRef}
        className={`hud-body ${isSinglePanel ? "single" : isFree ? "free" : compactLayout ? "compact" : "full"}`}
        id="hud-scroll"
      >
        {orderedSections.map(([id, label, content]) => {
          const freeStyle: React.CSSProperties | undefined = isFree && panes[id]
            ? { left: panes[id].x, top: panes[id].y, width: panes[id].w, height: panes[id].h, position: "absolute" as const, zIndex: panes[id].z }
            : undefined;
          return (
            <div
              className={`hud-section hud-${id} ${isFree ? "free-pane" : ""}`}
              id={`sec-${id}`}
              key={id}
              draggable={!isFree && !isSinglePanel}
              onDragStart={!isFree ? handleDragStart(id) : undefined}
              onDragOver={!isFree ? handleDragOver : undefined}
              onDrop={!isFree ? handleDrop(id) : undefined}
              onMouseDown={isFree ? () => bringToFront(String(id)) : undefined}
              style={freeStyle}
            >
              <div
                className="panel-header-actions"
                draggable={!isFree && !isSinglePanel}
                onDragStart={!isFree ? handleDragStart(id) : undefined}
                onPointerDown={isFree ? onHeaderPointerDown(String(id)) : undefined}
                style={{ cursor: isSinglePanel ? "default" : "grab" }}
              >
                <span style={{ fontSize: "10px", color: "var(--ap-text-dim)", letterSpacing: "0.04em", textTransform: "uppercase", display: "flex", alignItems: "center", gap: "6px" }}>
                  {!isSinglePanel && <span style={{ opacity: 0.5, cursor: "grab" }}>⋮⋮</span>} {String(label)}
                </span>
                {!isSinglePanel && <button className="popout-btn" onClick={() => popOut(String(id), String(label))} title="Open in separate window">Pop Out ↗</button>}
              </div>
              {content}
              {isFree && <div className="free-resizer" onPointerDown={onResizePointerDown(String(id))} title="Drag to resize" />}
            </div>
          );
        })}
      </div>
      <DevicesPanel open={devicesOpen} onClose={() => setDevicesOpen(false)} />
    </div>
  );
}
