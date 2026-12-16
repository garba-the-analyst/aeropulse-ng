/**
 * Module-level telemetry store.
 *
 * The 60 Hz snapshot stream lands here once; canvas renderers read the ref
 * directly inside requestAnimationFrame (zero React churn), while panel
 * components subscribe through useTelemetry() at human-readable rates.
 */
import { useEffect, useState } from "react";
import type { EngineSnapshot } from "../types/telemetry";
import { invokeSafe } from "../lib/ipc";
import { isTauri, listenSafe } from "./useTauriEvent";

export const EVT_SNAPSHOT = "telemetry://snapshot";

let latest: EngineSnapshot | null = null;
const listeners = new Set<() => void>();
let started = false;

// ---------------------------------------------------------------------------
// Data source selection.
//   sim      — in-code simulator (default, always available, offline).
//   recorded — pre-recorded engine output: Rust engine snapshot, i.e. its own
//              sim + any replay file armed via Load & Play. Needs the Tauri
//              host; falls back to sim until first engine snapshot arrives.
//   osint    — live internet OSINT (e.g. Osiris/OpenSky via the engine's
//              OSINT injector). Same engine channel, but selecting it also
//              arms the injector; requires internet + Tauri host.
// Broadcast on telemetry://source so Radar + HUD windows stay in sync.
// ---------------------------------------------------------------------------

export type TelemetrySource = "sim" | "recorded" | "osint" | "live";

export const SOURCE_EVT = "telemetry://source";

const SOURCE_KEY = "ap-telemetry-source";

function normaliseSource(v: string | null): TelemetrySource {
  if (v === "recorded" || v === "osint" || v === "sim") return v;
  if (v === "live") return "recorded"; // legacy label
  return "sim";
}

function loadSource(): TelemetrySource {
  try {
    return normaliseSource(localStorage.getItem(SOURCE_KEY));
  } catch { return "sim"; }
}

let source: TelemetrySource = typeof window !== "undefined" ? loadSource() : "sim";
let simLatest: EngineSnapshot | null = null;
let liveLatest: EngineSnapshot | null = null;
const sourceListeners = new Set<() => void>();

function displayLatest(): EngineSnapshot | null {
  // STRICT feeds — no cross-bleed:
  //   sim      → in-code simulator only
  //   recorded → engine snapshot only (replay files; engine sim disabled)
  //   osint    → engine snapshot only (OSINT injector; engine sim disabled)
  // Engine modes show nothing until the first engine snapshot arrives —
  // never the simulator as a stand-in.
  if (source === "sim") return simLatest;
  return liveLatest;
}

function notifySource(): void {
  latest = displayLatest();
  for (const cb of listeners) cb();
  for (const cb of sourceListeners) cb();
}

function broadcastSource(next: TelemetrySource): void {
  // Cross-window: Tauri event (separate webviews) + storage event (browser tabs).
  void (async () => {
    try {
      if (typeof window !== "undefined" && "__TAURI_INTERNALS__" in window) {
        const { emit } = await import("@tauri-apps/api/event");
        await emit(SOURCE_EVT, next);
      }
    } catch { /* ignore — local switch already applied */ }
  })();
}

export function getSource(): TelemetrySource {
  return source;
}

export function hasLiveData(): boolean {
  return liveLatest !== null;
}

/** True when the active selection is waiting for its feed (engine not yet emitting). */
export function isWaitingForFeed(): boolean {
  return source !== "sim" && liveLatest === null;
}

const OSINT_DEFAULT_CFG = {
  enabled: true,
  source: "adsbfi",
  bbox: [4, 2.5, 14, 15],
  poll_interval_s: 10,
  // Operator explicitly chose the OSINT test feed (lab use only, never operational).
  lab_ack: true,
} as const;

/**
 * Arms the backend injectors for a strict feed. Fire-and-forget: every
 * command is idempotent and failures (browser dev, no replay loaded,
 * air-gap OSINT build) resolve to null and are ignored — the display
 * feed switch itself always applies.
 */
function applyEngineMode(next: TelemetrySource): void {
  if (!isTauri()) return;
  if (next === "sim") {
    void invokeSafe("sim_set_enabled", { enabled: true });
    return;
  }
  void invokeSafe("sim_set_enabled", { enabled: false });
  if (next === "recorded") {
    // Files only: silence OSINT, resume any paused replay (no-op when none).
    void invokeSafe("osint_set_config", {
      cfg: { ...OSINT_DEFAULT_CFG, enabled: false },
    });
    void invokeSafe("replay_control", { paused: false }).catch(() => null);
    return;
  }
  // osint: internet injector only — pause replay so file tracks can't bleed in.
  void invokeSafe("replay_control", { paused: true }).catch(() => null);
  void invokeSafe("osint_set_config", { cfg: { ...OSINT_DEFAULT_CFG } });
}

export function setSource(next: TelemetrySource): void {
  source = normaliseSource(next);
  try { localStorage.setItem(SOURCE_KEY, source); } catch { /* ignore */ }
  notifySource();
  broadcastSource(source);
  applyEngineMode(source);
}

function applyRemoteSource(next: unknown): void {
  if (typeof next !== "string") return;
  const norm = normaliseSource(next);
  if (norm === source) return;
  source = norm;
  try { localStorage.setItem(SOURCE_KEY, source); } catch { /* ignore */ }
  notifySource();
}

export function useTelemetrySource(): { source: TelemetrySource; hasLive: boolean; engineBuild: EngineBuild } {
  const [s, setS] = useState<TelemetrySource>(getSource());
  const [hasLive, setHasLive] = useState(hasLiveData());
  const [build, setBuild] = useState<EngineBuild>(getEngineBuild());
  useEffect(() => {
    const cb = () => { setS(getSource()); setHasLive(hasLiveData()); setBuild(getEngineBuild()); };
    sourceListeners.add(cb);
    listeners.add(cb);
    return () => { sourceListeners.delete(cb); listeners.delete(cb); };
  }, []);
  return { source: s, hasLive, engineBuild: build };
}

/** Engine build probe — detects a stale (pre-separation) backend binary. */
export type EngineBuild = "unknown" | "current" | "legacy";

let engineBuild: EngineBuild = "unknown";

export function getEngineBuild(): EngineBuild {
  return engineBuild;
}

function setEngineBuild(next: EngineBuild): void {
  if (engineBuild === next) return;
  engineBuild = next;
  for (const cb of sourceListeners) cb();
}

export async function probeEngineBuild(): Promise<void> {
  if (!isTauri()) return; // browser dev: no backend to probe
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    const v: unknown = await invoke("sim_status");
    setEngineBuild(typeof v === "boolean" ? "current" : "legacy");
  } catch {
    // `sim_set_enabled`/`sim_status` don't exist on pre-separation builds.
    setEngineBuild("legacy");
  }
}

export function getSnapshot(): EngineSnapshot | null {
  return latest;
}

function publishSim(next: EngineSnapshot): void {
  simLatest = next;
  if (source === "sim") {
    latest = next;
    for (const cb of listeners) cb();
  }
  for (const cb of sourceListeners) cb();
}

function publishLive(next: EngineSnapshot): void {
  liveLatest = next;
  if (source !== "sim") {
    latest = next;
    for (const cb of listeners) cb();
  }
  for (const cb of sourceListeners) cb();
}

function publish(next: EngineSnapshot): void {
  publishLive(next);
}

// ---------------------------------------------------------------------------
// Browser demo feed: mirrors the Rust simulator roster closely enough for
// offline UI development and NDAIE screen captures.
// ---------------------------------------------------------------------------

interface DemoAircraft {
  icao24: string;
  callsign: string;
  class: "civil" | "military" | "anomaly";
  lat: number;
  lon: number;
  vN: number;
  vE: number;
  alt_ft: number;
  spd_kt: number;
  crs_deg: number;
  squawk: string;
}

const DEMO_FLEET: DemoAircraft[] = [
  { icao24: "342157", callsign: "VL604", class: "civil", lat: 12.42, lon: 8.16, vN: -207, vE: -97, alt_ft: 32000, spd_kt: 445, crs_deg: 205, squawk: "3421" },
  { icao24: "348AC2", callsign: "VL702", class: "civil", lat: 11.62, lon: 9.05, vN: 178, vE: -125, alt_ft: 28500, spd_kt: 430, crs_deg: 335, squawk: "4203" },
  { icao24: "3C641D", callsign: "DLH501", class: "civil", lat: 13.35, lon: 7.62, vN: -236, vE: 297, alt_ft: 38000, spd_kt: 490, crs_deg: 148, squawk: "5172" },
  { icao24: "061104", callsign: "NAF911", class: "military", lat: 12.1395, lon: 8.0196, vN: 229, vE: 117, alt_ft: 32000, spd_kt: 520, crs_deg: 27, squawk: "6101" },
  { icao24: "061105", callsign: "NAF912", class: "military", lat: 12.095, lon: 8.005, vN: 221, vE: 112, alt_ft: 31000, spd_kt: 500, crs_deg: 27, squawk: "6102" },
  { icao24: "0BADC0", callsign: "", class: "anomaly", lat: 12.75, lon: 8.95, vN: -129, vE: -166, alt_ft: 6500, spd_kt: 210, crs_deg: 232, squawk: "0000" },
];

const SITE = { lat: 12.0476, lon: 8.5241 };

// Demo scenario clock: seconds since THIS page/boot loaded — NOT wall-clock
// epoch. Using Date.now() directly puts tS ≈ 1.7e9 s, which flings every
// target tens of thousands of degrees away (wrapped pseudo-randomly over
// the globe), so the radar scope stays empty even at 450 km while the
// strips look fine. Wall-clock stamps (last_update_ms etc.) still use tMs.
const T0_MS = Date.now();

function demoSnapshot(tMs: number): EngineSnapshot {
  const tS = Math.max(0, (tMs - T0_MS) / 1000);
  const tracks = DEMO_FLEET.map((a) => {
    const lat = a.lat + (a.vN * tS) / 111_132;
    const lon = a.lon + (a.vE * tS) / (111_320 * Math.cos((SITE.lat * Math.PI) / 180));
    const leader: [number, number][] = Array.from({ length: 13 }, (_, i) => [
      lat + (a.vN * i * 10) / 111_132,
      lon + (a.vE * i * 10) / (111_320 * Math.cos((SITE.lat * Math.PI) / 180)),
    ]);
    return {
      icao24: a.icao24,
      callsign: a.callsign || `UNK-${a.icao24}`,
      class: a.class,
      alert: a.squawk === "7700" && tS > 45 ? ("emergency" as const) : ("none" as const),
      latitude: ((lat + 90) % 180) - 90,
      longitude: ((lon + 180) % 360) - 180,
      altitude_ft: a.alt_ft,
      ground_speed_kt: a.spd_kt,
      course_deg: a.crs_deg,
      vertical_rate_fpm: 0,
      vertical_trend: "level" as const,
      squawk: a.squawk === "7700" && tS > 45 ? "7700" : a.squawk,
      on_ground: false,
      last_update_ms: tMs,
      age_s: 0.2,
      coasting: false,
      position_sigma_m: 41,
      leader_line: leader,
      mode_s_capable: true,
      last_baro_altitude_ft: a.alt_ft,
    };
  });

  // STCA demo pair: NAF911 vs VL604 inside the engineered geometry window.
  const stca =
    tS > 20 && tS < 140
      ? [
          {
            id: "342157-061104",
            icao_a: "342157",
            callsign_a: "VL604",
            icao_b: "061104",
            callsign_b: "NAF911",
            min_horizontal_nm: 2.8,
            min_vertical_ft: 120,
            time_to_closest_s: Math.max(5, 70 - tS),
            triggered_ms: tMs,
          },
        ]
      : [];

  return {
    tracks,
    flight_data_blocks: tracks.map((t) => {
      let line3: string;
      if (t.alert !== "none") {
        line3 = t.alert === "emergency" ? "EMRG" : (t.alert as string).toUpperCase().slice(0, 4);
      } else if (t.coasting) {
        line3 = "DR";
      } else {
        const q = t.position_sigma_m < 30 ? "Q1" : t.position_sigma_m < 80 ? "Q2" : "Q3";
        line3 = t.mode_s_capable ? `${q} MS` : q;
      }
      return {
        icao24: t.icao24,
        line1: `${t.callsign.padEnd(8)} ${String(Math.round(t.altitude_ft / 100)).padStart(3, "0")}`,
        line2: `1090 ${Math.round(t.ground_speed_kt)}K ${t.squawk}`,
        line3,
        color:
          t.class === "civil" ? "#C7CDD3" : t.class === "military" ? "#9FA9B3" : "#D2A85A",
      };
    }),
    stca_alerts: stca,
    geofence_breaches: [],
    anomalies:
      tS > 40
        ? [{ icao24: "0BADC0", reason: "NO IDENTITY BROADCAST (40s OBSERVED)" }]
        : [],
    weather: {
      nodes: DEMO_FLEET.map((a) => ({
        latitude: a.lat,
        longitude: a.lon,
        altitude_ft: a.alt_ft,
        wind_dir_deg: 225,
        wind_speed_kt: 15 + (a.alt_ft / 10_000) * 14,
        temperature_c: 33 - (a.alt_ft / 10_000) * 6.4,
        pressure_hpa: 1013.25 - (a.alt_ft * 0.0295),
        fusion_sources: 0b100,
        observed_ms: tMs,
      })),
      surface_qnh_hpa: 1013.2,
      surface_wind_dir_deg: 182,
      surface_wind_speed_kt: 11.4,
      surface_temperature_c: 33.5,
      surface_dewpoint_c: 24.2,
      visibility_m: 8000,
      dust_layer_top_ft: 4200,
      datis_text: "DNKN INFO C 261305Z APCH ILS RWY 06 WIND 190/14 QNH 1014 TEMPO 4000 HZ=",
      metar_text: "METAR DNKN 261200Z 18012KT 6000 HZ FEW030 33/24 Q1013 NOSIG=",
      updated_ms: tMs,
    },
    status: {
      hardware: [
        { channel_id: "SDR-1", role: "1090MHz ADS-B", serial_lock: "00000001", frequency_hz: 1090000000, sample_rate_sps: 2400000, gain_db: 42, messages_per_second: 380 + 40 * Math.sin(tS / 7), ppm_error: 0.4, online: true, usb_port: "bus1-port1" },
        { channel_id: "SDR-2", role: "ACARS", serial_lock: "00000002", frequency_hz: 131550000, sample_rate_sps: 2400000, gain_db: 38, messages_per_second: 2.1, ppm_error: 1.1, online: true, usb_port: "bus1-port3" },
        { channel_id: "SDR-3", role: "VHF GUARD", serial_lock: "00000003", frequency_hz: 121500000, sample_rate_sps: 2400000, gain_db: 36, messages_per_second: 0.2, ppm_error: 0.8, online: false, usb_port: null },
      ],
      ekf_active: true,
      ekf_latency_us: 340 + 60 * Math.sin(tS / 3),
      stca_pairs_active: stca.length,
      tracks_total: tracks.length,
      duckdb_writes_per_sec: 118,
      sidecar_online: true,
      updated_ms: tMs,
    },
  };
}

function startDemoFeed(): void {
  // Simulator is the default source — always running, even under Tauri.
  // Live engine / replay / OSINT are manual opt-ins via setSource() or
  // the ReplayOsintBar; the Rust engine keeps running in parallel.
  if (simLatest === null) {
    publishSim(demoSnapshot(Date.now()));
  } else if (source === "sim") {
    latest = simLatest;
  }
  const timer = setInterval(() => {
    publishSim(demoSnapshot(Date.now()));
  }, 50); // 20 Hz — plenty for UI panels
  // Never stop; dev-page lifecycle only.
  void timer;
}

/** Idempotent boot of the telemetry stream (sim by default + live if Tauri). */
export async function startTelemetry(): Promise<void> {
  if (started) return;
  started = true;
  startDemoFeed();
  if (isTauri()) {
    await listenSafe<EngineSnapshot>(EVT_SNAPSHOT, publishLive);
    await listenSafe<TelemetrySource>(SOURCE_EVT, applyRemoteSource);
    void probeEngineBuild();
  } else if (typeof window !== "undefined") {
    window.addEventListener("storage", (e) => {
      if (e.key === SOURCE_KEY) applyRemoteSource(e.newValue);
    });
  }
}

/** React binding throttled to `hz` updates per second. */
export function useTelemetry(hz = 8): EngineSnapshot | null {
  const [snap, setSnap] = useState<EngineSnapshot | null>(getSnapshot());
  useEffect(() => {
    void startTelemetry();
    const interval = setInterval(() => setSnap(getSnapshot()), Math.max(31, 1000 / hz));
    return () => clearInterval(interval);
  }, [hz]);
  return snap;
}
