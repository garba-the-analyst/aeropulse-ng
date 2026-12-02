/**
 * AeroPulse launch animation.
 *
 * The wordmark appears as a dim ghost. An aircraft flies in from the left and
 * passes straight through the letters (each letter lights up as the aircraft
 * crosses it), exits right, turns back over the top, then swings around the
 * "A" — drawing the arc of the logo behind it as it goes — and settles at its
 * place at the top of the arc. The final frame is the AeroPulse logo.
 *
 * The animation is a pure function of elapsed time (`frame(t)`), so it is
 * deterministic and can be frozen at any moment with `?splashT=<ms>`.
 *
 * Layers (all in the 1200×214 coordinate space of the original logo):
 *   letters l0..l7  — E R O P U L S E, one image each (so each can light up)
 *   mark            — the "A" together with the arc (revealed by a mask)
 *   plane           — the aircraft sprite that flies the path
 */
import { useEffect, useLayoutEffect, useMemo, useRef } from "react";
import mark from "../../assets/splash/mark.png";
import plane from "../../assets/splash/plane.png";
import l0 from "../../assets/splash/l0.png";
import l1 from "../../assets/splash/l1.png";
import l2 from "../../assets/splash/l2.png";
import l3 from "../../assets/splash/l3.png";
import l4 from "../../assets/splash/l4.png";
import l5 from "../../assets/splash/l5.png";
import l6 from "../../assets/splash/l6.png";
import l7 from "../../assets/splash/l7.png";

/** Total animation time in ms (the final frame is held afterwards). */
export const SPLASH_MS = 4300;
const START_DELAY = 350;

// Image placement in logo coordinates (x, y, width, height), measured from the logo.
const LETTERS = [
  { src: l0, x: 161, y: 131, w: 95, h: 74 },
  { src: l1, x: 286, y: 129, w: 100, h: 76 },
  { src: l2, x: 424, y: 130, w: 106, h: 76 },
  { src: l3, x: 566, y: 128, w: 98, h: 77 },
  { src: l4, x: 700, y: 128, w: 106, h: 78 },
  { src: l5, x: 840, y: 128, w: 80, h: 80 },
  { src: l6, x: 960, y: 128, w: 100, h: 78 },
  { src: l7, x: 1098, y: 131, w: 92, h: 74 },
];
const MARK = { x: 10, y: 30, w: 147, h: 178 };
const PLANE = { x: 106, y: 11, w: 75, h: 56 };
const PLANE_HOME = { x: PLANE.x + PLANE.w / 2, y: PLANE.y + PLANE.h / 2 };

const PASS_Y = 168; // flight line through the letters
const PASS_START = -170;
const PASS_END = 1300;

/** Centre-line of the logo's arc, from its tail round the A to the aircraft. */
const ARC: [number, number][] = [
  [176, 142], [160, 156], [146, 172], [128, 184], [104, 191], [80, 191], [58, 184], [40, 166],
  [27, 145], [21, 122], [20, 100], [25, 80], [37, 62], [56, 48], [80, 40], [100, 37],
  [122, 38], [PLANE_HOME.x, PLANE_HOME.y],
];
/** Approach to the arc's tail: back along the top, then down to the tail. */
const APPROACH: [number, number][] = [[1300, 20], [880, 20], [520, 22], [320, 34], [235, 70], [198, 110]];

/** Catmull-Rom spline through `pts`, as cubic Bézier segments (no leading M). */
function spline(pts: [number, number][]): string {
  let d = "";
  for (let i = 0; i < pts.length - 1; i++) {
    const p0 = pts[Math.max(0, i - 1)];
    const p1 = pts[i];
    const p2 = pts[i + 1];
    const p3 = pts[Math.min(pts.length - 1, i + 2)];
    const c1 = [p1[0] + (p2[0] - p0[0]) / 6, p1[1] + (p2[1] - p0[1]) / 6];
    const c2 = [p2[0] - (p3[0] - p1[0]) / 6, p2[1] - (p3[1] - p1[1]) / 6];
    d += ` C${c1[0].toFixed(1)} ${c1[1].toFixed(1)} ${c2[0].toFixed(1)} ${c2[1].toFixed(1)} ${p2[0]} ${p2[1]}`;
  }
  return d;
}

// Full flight path: straight pass → U-turn → approach → arc.
const PATH_PASS = `M${PASS_START} ${PASS_Y} L${PASS_END} ${PASS_Y}`;
const PATH_TURN = ` C1430 ${PASS_Y} 1430 20 1300 20`;
const PATH_APPROACH_ARC = spline([...APPROACH, ...ARC]);
const FLIGHT_D = PATH_PASS + PATH_TURN + PATH_APPROACH_ARC;
/** Arc only (for the reveal mask). */
const ARC_D = `M${ARC[0][0]} ${ARC[0][1]}` + spline(ARC);
/** Path up to the start of the arc. */
const TO_ARC_D = PATH_PASS + PATH_TURN + spline(APPROACH.concat([ARC[0]]));

const clamp01 = (v: number) => Math.min(1, Math.max(0, v));
const easeInOut = (x: number) => 0.5 - 0.5 * Math.cos(Math.PI * clamp01(x));
const lerp = (a: number, b: number, k: number) => a + (b - a) * k;

function prefersReducedMotion(): boolean {
  return typeof window !== "undefined" && !!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
}

function frozenTime(): number | null {
  try {
    const v = new URLSearchParams(window.location.search).get("splashT");
    return v === null ? null : Number(v);
  } catch {
    return null;
  }
}

interface Props {
  className?: string;
}

export default function LogoSplash({ className }: Props) {
  const reduced = useMemo(prefersReducedMotion, []);
  const frozen = useMemo(frozenTime, []);

  const svgRef = useRef<SVGSVGElement>(null);
  const flightRef = useRef<SVGPathElement>(null);
  const toArcRef = useRef<SVGPathElement>(null);
  const arcMaskRef = useRef<SVGPathElement>(null);
  const aMaskRef = useRef<SVGPolygonElement>(null);
  const planeRef = useRef<SVGGElement>(null);
  const trailRef = useRef<SVGPathElement>(null);
  const ringRef = useRef<SVGCircleElement>(null);
  const letterRefs = useRef<(SVGImageElement | null)[]>([]);

  const geo = useRef<{ total: number; toArc: number; arcLen: number; hit: number[] } | null>(null);

  // Measure the path once, and work out when the aircraft crosses each letter.
  useLayoutEffect(() => {
    const flight = flightRef.current;
    const toArc = toArcRef.current;
    const arcMask = arcMaskRef.current;
    if (!flight || !toArc || !arcMask) return;
    const total = flight.getTotalLength();
    const toArcLen = toArc.getTotalLength();
    const arcLen = arcMask.getTotalLength();
    arcMask.style.strokeDasharray = `${arcLen}`;
    // Progress s (path length) as a function of time, then invert for each letter's centre.
    const hit = LETTERS.map((l) => {
      const target = l.x + l.w / 2 - PASS_START; // length along the straight pass
      let lo = 0;
      let hi = 1;
      for (let i = 0; i < 30; i++) {
        const mid = (lo + hi) / 2;
        if (easeInOut(mid) * total < target) lo = mid;
        else hi = mid;
      }
      return START_DELAY + hi * (SPLASH_MS - START_DELAY);
    });
    geo.current = { total, toArc: toArcLen, arcLen, hit };
  }, []);

  const draw = (t: number) => {
    const g = geo.current;
    const flight = flightRef.current;
    if (!g || !flight) return;
    const u = clamp01((t - START_DELAY) / (SPLASH_MS - START_DELAY));
    const s = easeInOut(u) * g.total;
    const done = u >= 1;

    // Aircraft
    const pt = flight.getPointAtLength(s);
    const ahead = flight.getPointAtLength(Math.min(g.total, s + 2));
    const behind = flight.getPointAtLength(Math.max(0, s - 2));
    let ang = (Math.atan2(ahead.y - behind.y, ahead.x - behind.x) * 180) / Math.PI;
    let px = pt.x;
    let py = pt.y;
    if (done) {
      ang = 0;
      px = PLANE_HOME.x;
      py = PLANE_HOME.y;
    }
    // Before take-off the aircraft waits off-screen at the start of the pass.
    planeRef.current?.setAttribute(
      "transform",
      `translate(${px.toFixed(2)} ${py.toFixed(2)}) rotate(${ang.toFixed(2)}) translate(${-PLANE.w / 2} ${-PLANE.h / 2})`,
    );

    // Contrail behind the aircraft while it is crossing the letters / turning.
    if (trailRef.current) {
      const from = Math.max(0, s - 230);
      let d = "";
      for (let l = from; l <= s; l += 10) {
        const p = flight.getPointAtLength(l);
        d += (d ? "L" : "M") + p.x.toFixed(1) + " " + p.y.toFixed(1);
      }
      trailRef.current.setAttribute("d", d);
      trailRef.current.style.opacity = String(0.6 * (1 - clamp01((s - (g.toArc - 40)) / 120)));
    }

    // Letters: ghost → lit with a glow pulse the moment the aircraft passes.
    LETTERS.forEach((_, i) => {
      const el = letterRefs.current[i];
      if (!el) return;
      const appear = clamp01((t - 60 * i) / 500) * 0.12;
      const since = t - g.hit[i];
      const lit = since >= 0 ? 1 : 0;
      const glow = since >= 0 ? 16 * (1 - clamp01(since / 650)) : 0;
      el.style.opacity = String(lit ? lerp(0.12, 1, clamp01(since / 120)) : appear);
      el.style.filter = glow > 0.5 ? `drop-shadow(0 0 ${glow.toFixed(1)}px rgba(111,211,255,.95))` : "none";
    });

    // The "A" lights as the aircraft arrives at the arc's tail; the arc is drawn behind the aircraft.
    const aK = clamp01((s - (g.toArc - 160)) / 200);
    aMaskRef.current?.setAttribute("opacity", String(lerp(0.12, 1, aK)));
    const drawn = clamp01((s - g.toArc) / (g.total - g.toArc));
    if (arcMaskRef.current) arcMaskRef.current.style.strokeDashoffset = String(g.arcLen * (1 - drawn));

    // Settle ring when the aircraft reaches its place.
    if (ringRef.current) {
      const k = clamp01((t - SPLASH_MS) / 700);
      ringRef.current.setAttribute("r", String(lerp(18, 70, k)));
      ringRef.current.style.opacity = String(done ? 0.55 * (1 - k) : 0);
    }
  };

  useEffect(() => {
    if (frozen !== null) {
      draw(frozen);
      return;
    }
    if (reduced) {
      draw(SPLASH_MS + 5000);
      return;
    }
    let raf = 0;
    const t0 = performance.now();
    const tick = () => {
      draw(performance.now() - t0);
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [frozen, reduced]);

  return (
    <svg ref={svgRef} className={className} viewBox="0 0 1200 214" role="img" aria-label="AeroPulse" style={{ overflow: "visible" }}>
      <defs>
        <mask id="splash-mark-mask" maskUnits="userSpaceOnUse" x="0" y="0" width="1200" height="214">
          {/* the "A" (slightly larger than the glyph so anti-aliased edges survive) */}
          <polygon ref={aMaskRef} points="6,208 68,124 96,124 126,208" fill="#fff" opacity="0.12" />
          {/* the arc, revealed along the aircraft's path */}
          <path ref={arcMaskRef} d={ARC_D} fill="none" stroke="#fff" strokeWidth="26" strokeLinecap="round" strokeDashoffset="100000" />
        </mask>
      </defs>

      {/* hidden measuring paths */}
      <path ref={flightRef} d={FLIGHT_D} fill="none" stroke="none" />
      <path ref={toArcRef} d={TO_ARC_D} fill="none" stroke="none" />

      {LETTERS.map((l, i) => (
        <image key={i} ref={(el) => { letterRefs.current[i] = el; }} href={l.src} x={l.x} y={l.y} width={l.w} height={l.h} style={{ opacity: 0 }} />
      ))}

      <image href={mark} x={MARK.x} y={MARK.y} width={MARK.w} height={MARK.h} mask="url(#splash-mark-mask)" />

      <path ref={trailRef} fill="none" stroke="#6FD3FF" strokeWidth="3" strokeLinecap="round" strokeLinejoin="round" style={{ opacity: 0 }} />
      <circle ref={ringRef} cx={PLANE_HOME.x} cy={PLANE_HOME.y} r="18" fill="none" stroke="#6FD3FF" strokeWidth="1.5" style={{ opacity: 0 }} />

      <g ref={planeRef} transform={`translate(${PASS_START} ${PASS_Y}) translate(${-PLANE.w / 2} ${-PLANE.h / 2})`}>
        <image href={plane} x="0" y="0" width={PLANE.w} height={PLANE.h} style={{ filter: "drop-shadow(0 0 6px rgba(111,211,255,.55))" }} />
      </g>
    </svg>
  );
}
