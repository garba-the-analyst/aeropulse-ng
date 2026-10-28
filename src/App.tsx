import { useEffect, useRef, useState } from "react";
import MasterCommandBar from "./components/shared/MasterCommandBar";
import RadarCanvas, { SITE } from "./components/radar/RadarCanvas";
import InterceptPanel from "./components/defense/InterceptPanel";
import { useTelemetry, useTelemetrySource, setSource } from "./hooks/useFlightTracks";
import { RANGE_OPTIONS_KM } from "./lib/units";
import { openOpsHud } from "./lib/ipc";

type Tool = "none" | "ruler";

function groundKm(lat1: number, lon1: number, lat2: number, lon2: number): number {
  const dLat = ((lat2 - lat1) * Math.PI) / 180;
  const dLon = ((lon2 - lon1) * Math.PI) / 180;
  const mLat = ((lat1 + lat2) / 2) * (Math.PI / 180);
  const dx = dLon * Math.cos(mLat) * 111_320;
  const dy = dLat * 110_540;
  return Math.hypot(dx, dy) / 1000;
}

export default function App() {
  const [rangeKm, setRangeKm] = useState(280);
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

  const fitAllTracks = () => {
    if (tracks.length === 0) return;
    const maxD = Math.max(...tracks.map((t) => groundKm(SITE.lat, SITE.lon, t.latitude, t.longitude)));
    setRangeKm(RANGE_OPTIONS_KM.find((r) => r >= Math.ceil(maxD * 1.15)) ?? 450);
  };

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

  return (
    <div className="radar-root">
      <MasterCommandBar rangeKm={rangeKm} onRangeChange={setRangeKm} />
      <div className="radar-body">
        <div className="toolbar">
          <select
            aria-label="Radar data source"
            value={source}
            onChange={(e) => setSource(e.target.value as "sim" | "recorded" | "osint")}
            title="Simulator (coded) default · Pre-recorded = engine replay · Live OSINT = internet"
            style={{ fontSize: "11px", padding: "6px 8px" }}
          >
            <option value="sim">SRC: Simulator</option>
            <option value="recorded">SRC: Pre-recorded</option>
            <option value="osint">SRC: Live OSINT</option>
          </select>
          <button
            className={tool === "ruler" ? "active" : ""}
            onClick={() => setTool(tool === "ruler" ? "none" : "ruler")}
            title="Measure distance and bearing between points — click to set start, move to measure, double-click to clear"
          >
            {tool === "ruler" ? "Measuring — Click Again" : "Measure Distance"}
          </button>
          <button onClick={() => void openOpsHud()} title="Open operations display in new window">
            Operations Display
          </button>
          <button
            onClick={fitAllTracks}
            disabled={tracks.length === 0}
            title={tracks.length === 0 ? "No tracks to frame" : "Widen range to include every track of the active feed"}
          >
            Fit
          </button>
          <span
            style={{
              color: stcaCount > 0 ? "var(--ap-critical)" : "var(--ap-text-dim)",
              fontWeight: stcaCount > 0 ? "600" : "400",
              fontFamily: "var(--ap-font-mono)",
              fontSize: "12px",
              padding: "6px 8px",
              border: "1px solid var(--ap-border)",
              borderRadius: "4px",
              background: stcaCount > 0 ? "rgba(229,72,77,0.1)" : "transparent",
            }}
          >
            {stcaCount === 0 ? "No Conflicts" : `${stcaCount} Conflict${stcaCount > 1 ? "s" : ""}`}
          </span>
          <span
            title={waiting ? "Engine not emitting yet — Load & Play a file or wait for warm-up" : `${feedLabel} · ${inScope.length} in scope · ${offScope} beyond ${rangeKm} km`}
            style={{
              color: waiting || offScope > 0 ? "var(--ap-warning)" : "var(--ap-text-dim)",
              fontFamily: "var(--ap-font-mono)",
              fontSize: "12px",
              padding: "6px 8px",
              border: "1px solid var(--ap-border)",
              borderRadius: "4px",
              background: "transparent",
            }}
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
              title="This window is talking to an engine built before source separation — sim_set_enabled is unknown, so recorded/OSINT still carry simulator tracks. Kill and restart scripts/desktop.sh to rebuild."
              style={{
                color: "#fff",
                fontFamily: "var(--ap-font-mono)",
                fontSize: "12px",
                fontWeight: 600,
                padding: "6px 8px",
                border: "1px solid var(--ap-critical)",
                borderRadius: "4px",
                background: "rgba(229,72,77,0.25)",
              }}
            >
              Old engine — restart desktop.sh
            </span>
          )}
        </div>
        {tool === "ruler" && (
          <div style={{ position: "absolute", bottom: 16, left: "50%", transform: "translateX(-50%)", background: "var(--ap-panel)", border: "1px solid var(--ap-border)", borderRadius: "4px", padding: "6px 12px", fontSize: "11px", color: "var(--ap-text-secondary)", zIndex: 5 }}>
            Click on the radar to set start point — move cursor to measure — double-click to clear
          </div>
        )}

        <RadarCanvas rangeKm={rangeKm} rulerMode={tool === "ruler"} />

        <div
          style={{
            position: "absolute",
            right: 12,
            top: 12,
            width: 300,
            zIndex: 5,
          }}
        >
          <InterceptPanel />
        </div>

        {/* STCA full-frame alert border */}
        <div
          style={{
            position: "absolute",
            inset: 0,
            pointerEvents: "none",
            border:
              stcaCount > 0 && Date.now() % 1000 < 500
                ? "2px solid var(--ap-alert)"
                : "2px solid transparent",
          }}
        />
      </div>
    </div>
  );
}
