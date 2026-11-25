/**
 * Boot / loading screen.
 *
 * - Canvas radar scope (rings, bearing ticks, rotating sweep with phosphor
 *   trail, blips that light up when the sweep passes) that reacts to the
 *   pointer: a crosshair reports live bearing/range of the cursor.
 * - The AeroPulse wordmark is revealed with a left-to-right scan wipe and an
 *   orbiting marker, matching the arc-and-aircraft in the logo.
 * - The status lines are real where the UI can know the truth (engine link,
 *   weather sidecar) and honest module-load steps otherwise. The screen waits
 *   for the first engine snapshot but never longer than MAX_WAIT_MS, so a
 *   stand-alone UI cannot hang on boot.
 * - Click / Enter / Space / Esc skips. prefers-reduced-motion shortens it.
 */
import { useEffect, useMemo, useRef, useState } from "react";
import logo from "../../assets/aeropulse-logo-white.png";
import pkg from "../../../package.json";
import { useTelemetry } from "../../hooks/useFlightTracks";

const MIN_MS = 3600;
const MAX_WAIT_MS = 7000;

type StepState = "pending" | "run" | "ok" | "warn";

interface Step {
  id: string;
  label: string;
  /** earliest time (ms) this step may complete */
  at: number;
}

const STEPS: Step[] = [
  { id: "ui", label: "Display subsystem", at: 500 },
  { id: "dec", label: "Mode S decoder link", at: 1000 },
  { id: "trk", label: "Track filter (Kalman)", at: 1500 },
  { id: "stca", label: "Conflict probe (STCA)", at: 2000 },
  { id: "wx", label: "Weather fusion sidecar", at: 2500 },
  { id: "eng", label: "Engine telemetry link", at: 3000 },
];

interface Props {
  onDone: () => void;
}

function prefersReducedMotion(): boolean {
  return typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
}

export default function BootScreen({ onDone }: Props) {
  const snap = useTelemetry(4);
  const reduced = useMemo(prefersReducedMotion, []);
  const scale = reduced ? 0.35 : 1;
  const [elapsed, setElapsed] = useState(0);
  const [leaving, setLeaving] = useState(false);
  const startRef = useRef(performance.now());
  const doneRef = useRef(false);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const pointerRef = useRef<{ x: number; y: number } | null>(null);
  const readoutRef = useRef<HTMLDivElement>(null);

  const engineUp = snap !== null;
  const sidecarUp = snap?.status.sidecar_online ?? false;

  const finish = () => {
    if (doneRef.current) return;
    doneRef.current = true;
    setLeaving(true);
    setTimeout(onDone, reduced ? 80 : 520);
  };

  // Clock
  useEffect(() => {
    let raf = 0;
    const tick = () => {
      setElapsed(performance.now() - startRef.current);
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, []);

  const stepState = (s: Step): { state: StepState; note: string } => {
    const t = s.at * scale;
    if (elapsed < t - 350 * scale) return { state: "pending", note: "" };
    if (elapsed < t) return { state: "run", note: "…" };
    if (s.id === "eng") return engineUp ? { state: "ok", note: "LINKED" } : elapsed > MAX_WAIT_MS * scale ? { state: "warn", note: "STANDBY" } : { state: "run", note: "WAITING" };
    if (s.id === "wx") return engineUp && !sidecarUp ? { state: "warn", note: "STANDBY" } : { state: "ok", note: sidecarUp ? "ONLINE" : "READY" };
    return { state: "ok", note: "READY" };
  };

  const states = STEPS.map(stepState);
  const settled = states.every((s) => s.state === "ok" || s.state === "warn");
  const progress = Math.min(
    100,
    Math.round(
      ((states.filter((s) => s.state === "ok" || s.state === "warn").length + states.filter((s) => s.state === "run").length * 0.5) /
        STEPS.length) *
        100,
    ),
  );

  // Finish when everything settled and the minimum dwell has passed.
  useEffect(() => {
    if (settled && elapsed >= MIN_MS * scale) finish();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [settled, elapsed]);

  // Skip controls
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Enter" || e.key === " " || e.key === "Escape") {
        e.preventDefault();
        finish();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Radar scope
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const blips = Array.from({ length: 14 }, (_, i) => {
      // deterministic scatter (no Math.random → stable screenshots/tests)
      const a = ((i * 137.508) % 360) * (Math.PI / 180);
      const r = 0.18 + ((i * 0.173) % 0.74);
      return { a, r, lit: -10 };
    });
    let raf = 0;
    const t0 = performance.now();
    const draw = (now: number) => {
      const w = canvas.clientWidth;
      const h = canvas.clientHeight;
      if (canvas.width !== Math.floor(w * dpr)) {
        canvas.width = Math.floor(w * dpr);
        canvas.height = Math.floor(h * dpr);
      }
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, w, h);
      const cx = w / 2;
      const cy = h / 2;
      const R = Math.min(w, h) * 0.46;
      const t = (now - t0) / 1000;
      const sweep = reduced ? 1.2 : (t * 1.15) % (Math.PI * 2);

      // rings
      ctx.lineWidth = 1;
      for (let i = 1; i <= 4; i++) {
        ctx.strokeStyle = `rgba(150,170,185,${0.08 + i * 0.025})`;
        ctx.beginPath();
        ctx.arc(cx, cy, (R * i) / 4, 0, Math.PI * 2);
        ctx.stroke();
      }
      // bearing ticks
      for (let d = 0; d < 360; d += 5) {
        const a = (d * Math.PI) / 180 - Math.PI / 2;
        const major = d % 30 === 0;
        const r1 = R + 4;
        const r2 = R + (major ? 14 : 8);
        ctx.strokeStyle = major ? "rgba(190,205,215,0.55)" : "rgba(150,170,185,0.25)";
        ctx.beginPath();
        ctx.moveTo(cx + Math.cos(a) * r1, cy + Math.sin(a) * r1);
        ctx.lineTo(cx + Math.cos(a) * r2, cy + Math.sin(a) * r2);
        ctx.stroke();
      }
      // cross lines
      ctx.strokeStyle = "rgba(150,170,185,0.12)";
      ctx.beginPath();
      ctx.moveTo(cx - R, cy);
      ctx.lineTo(cx + R, cy);
      ctx.moveTo(cx, cy - R);
      ctx.lineTo(cx, cy + R);
      ctx.stroke();

      // sweep trail
      const base = sweep - Math.PI / 2;
      for (let i = 0; i < 48; i++) {
        const a0 = base - (i * 0.9) / 48;
        const a1 = base - ((i + 1) * 0.9) / 48;
        ctx.fillStyle = `rgba(111,211,255,${0.16 * (1 - i / 48)})`;
        ctx.beginPath();
        ctx.moveTo(cx, cy);
        ctx.arc(cx, cy, R, a1, a0);
        ctx.closePath();
        ctx.fill();
      }
      ctx.strokeStyle = "rgba(160,225,255,0.9)";
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.moveTo(cx, cy);
      ctx.lineTo(cx + Math.cos(base) * R, cy + Math.sin(base) * R);
      ctx.stroke();

      // blips
      for (const b of blips) {
        const ba = b.a - Math.PI / 2;
        let diff = (((base - ba) % (Math.PI * 2)) + Math.PI * 2) % (Math.PI * 2);
        if (diff < 0.06 || reduced) b.lit = t;
        const age = t - b.lit;
        const alpha = Math.max(0, 1 - age / 2.4);
        if (alpha <= 0.02) continue;
        const bx = cx + Math.cos(ba) * R * b.r;
        const by = cy + Math.sin(ba) * R * b.r;
        ctx.fillStyle = `rgba(200,240,255,${alpha})`;
        ctx.fillRect(bx - 2, by - 2, 4, 4);
        ctx.strokeStyle = `rgba(111,211,255,${alpha * 0.6})`;
        ctx.lineWidth = 1;
        ctx.strokeRect(bx - 5, by - 5, 10, 10);
        diff = 0;
      }

      // pointer crosshair + readout
      const p = pointerRef.current;
      if (p) {
        const dx = p.x - cx;
        const dy = p.y - cy;
        const dist = Math.hypot(dx, dy);
        ctx.strokeStyle = "rgba(210,225,235,0.5)";
        ctx.setLineDash([4, 4]);
        ctx.beginPath();
        ctx.moveTo(p.x, 0);
        ctx.lineTo(p.x, h);
        ctx.moveTo(0, p.y);
        ctx.lineTo(w, p.y);
        ctx.stroke();
        ctx.setLineDash([]);
        const brg = (((Math.atan2(dx, -dy) * 180) / Math.PI) + 360) % 360;
        const rng = Math.min(dist / R, 1.2) * 280;
        if (readoutRef.current) {
          readoutRef.current.textContent = `BRG ${brg.toFixed(0).padStart(3, "0")}°  RNG ${rng.toFixed(0).padStart(3, " ")} km`;
        }
      } else if (readoutRef.current) {
        readoutRef.current.textContent = "BRG ---°  RNG --- km";
      }
      raf = requestAnimationFrame(draw);
    };
    raf = requestAnimationFrame(draw);
    return () => cancelAnimationFrame(raf);
  }, [reduced]);

  const onMove = (e: React.PointerEvent) => {
    const r = canvasRef.current?.getBoundingClientRect();
    if (!r) return;
    pointerRef.current = { x: e.clientX - r.left, y: e.clientY - r.top };
  };

  return (
    <div
      className={`boot ${leaving ? "boot-out" : ""}`}
      role="dialog"
      aria-label="AeroPulse-NG starting"
      onPointerMove={onMove}
      onPointerLeave={() => (pointerRef.current = null)}
      onClick={finish}
    >
      <canvas ref={canvasRef} className="boot-scope" />
      <div className="boot-vignette" />
      <div className="boot-scan" />

      <div className="boot-corner tl">AEROSPACE SURVEILLANCE</div>
      <div className="boot-corner tr">NIGERIAN AIRSPACE · FNKN / FNAB</div>
      <div className="boot-corner bl" ref={readoutRef}>BRG ---°  RNG --- km</div>
      <div className="boot-corner br">v{pkg.version} · TEAM BOLTE</div>

      <div className="boot-center">
        <div className="boot-logo-wrap">
          <svg className="boot-orbit" viewBox="0 0 520 120" aria-hidden>
            <ellipse cx="260" cy="60" rx="250" ry="50" />
            <circle r="3.5">
              <animateMotion dur={`${4.2 * (reduced ? 4 : 1)}s`} repeatCount="indefinite" path="M10,60 a250,50 0 1,0 500,0 a250,50 0 1,0 -500,0" />
            </circle>
          </svg>
          <img className="boot-logo" src={logo} alt="AeroPulse" draggable={false} />
        </div>
        <div className="boot-tag">Air Surveillance &amp; Tactical Awareness</div>

        <ul className="boot-steps">
          {STEPS.map((s, i) => {
            const st = states[i];
            return (
              <li key={s.id} className={`bs bs-${st.state}`}>
                <span className="bs-mark" aria-hidden>
                  {st.state === "ok" ? "■" : st.state === "warn" ? "▲" : st.state === "run" ? "▶" : "□"}
                </span>
                <span className="bs-label">{s.label}</span>
                <span className="bs-dots" aria-hidden />
                <span className="bs-note">{st.note}</span>
              </li>
            );
          })}
        </ul>

        <div className="boot-bar" role="progressbar" aria-valuenow={progress} aria-valuemin={0} aria-valuemax={100}>
          <span style={{ width: `${progress}%` }} />
        </div>
        <div className="boot-foot">
          <span>SYSTEM INITIALISATION {progress}%</span>
          <span className="boot-skip">Click or press Enter to skip</span>
        </div>
      </div>
    </div>
  );
}
