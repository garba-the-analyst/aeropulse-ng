/**
 * Connected-device model, hot-plug notifications and connection topology.
 *
 * Sources of truth (nothing here is guessed):
 *  - "usb"       the Rust host enumerates the USB bus once a second and emits
 *                `device-event` (SDR receivers, GPS, serial adapters, USB audio).
 *  - "browser"   the media API lists microphones and headphones/speakers that
 *                are not necessarily USB (3.5 mm jack, Bluetooth, built-in).
 *  - "declared"  antennas are passive and cannot be detected electronically, so
 *                the operator declares them and which receiver they feed.
 *  - "simulated" a clearly labelled demo inventory for bench use and
 *                presentations when no hardware is attached.
 *
 * Every connect / disconnect goes through one pipeline that raises a toast
 * (and therefore an alert-log entry) saying "<device> was connected" or
 * "<device> was disconnected".
 */
import { useSyncExternalStore } from "react";
import { invokeSafe } from "./ipc";
import { listenSafe, isTauri } from "../hooks/useTauriEvent";
import { notify } from "./notify";

// ---------------------------------------------------------------- types ---

export type DeviceType = "sdr" | "gps" | "serial" | "usb_audio" | "microphone" | "headphones" | "antenna";
export type DeviceSource = "usb" | "browser" | "declared" | "simulated";
export type LinkKind = "usb" | "rf" | "audio";
export type LinkState = "ok" | "warn" | "down" | "unknown";

/** Shape of the Rust `DeviceInfo` (serde snake_case). */
export interface BackendDevice {
  id: string;
  kind: "sdr" | "gps" | "audio" | "serial";
  name: string;
  vendor_id: number;
  product_id: number;
  serial: string | null;
  manufacturer: string | null;
  product: string | null;
  location: string;
  speed: string | null;
  role: string | null;
}

export interface BackendDeviceEvent {
  event: "connected" | "disconnected";
  device: BackendDevice;
  at_ms: number;
}

export interface AppDevice {
  id: string;
  type: DeviceType;
  name: string;
  source: DeviceSource;
  state: "connected" | "disconnected";
  /** epoch ms of the (last) connection */
  since: number;
  /** epoch ms of disconnection, when disconnected */
  lastSeen?: number;
  /** channel role for SDRs ("SDR-1" ...) */
  role?: string | null;
  serial?: string | null;
  vidpid?: string;
  location?: string;
  speed?: string | null;
}

export interface AntennaDecl {
  id: string;
  name: string;
  /** receiver this antenna feeds: a role ("SDR-1") or a device id */
  sdrRef: string;
}

export interface DeviceLogEntry {
  ts: number;
  event: "connected" | "disconnected";
  text: string;
  simulated: boolean;
}

export interface DevicesSnapshot {
  devices: AppDevice[];
  antennas: AntennaDecl[];
  log: DeviceLogEntry[];
  simulated: boolean;
  /** true once the host (or the demo) has provided a first inventory */
  ready: boolean;
}

export interface HardwareChannel {
  channel_id: string;
  online: boolean;
  messages_per_second: number;
}

export interface Link {
  id: string;
  from: string;
  to: string;
  kind: LinkKind;
  state: LinkState;
  label: string;
  detail?: string;
}

// ------------------------------------------------------- role knowledge ---

/** What each AeroPulse receiver channel is for (mirrors `SdrRole` in Rust). */
export const ROLE_INFO: Record<string, { purpose: string; band: string }> = {
  "SDR-1": { purpose: "ADS-B / Mode S", band: "1090 MHz" },
  "SDR-2": { purpose: "ACARS", band: "131.550 MHz" },
  "SDR-3": { purpose: "VHF guard", band: "121.5 MHz" },
};

export function roleLabel(role?: string | null): string {
  if (!role) return "unassigned";
  const r = ROLE_INFO[role];
  return r ? `${role} · ${r.purpose}` : role;
}

// ---------------------------------------------------------- pure helpers ---

export function describeDevice(d: Pick<AppDevice, "name" | "type" | "role">): string {
  if (d.type === "sdr" && d.role) return `${d.name} (${roleLabel(d.role)})`;
  return d.name;
}

const SPEED_TEXT: Record<string, string> = {
  Low: "USB Low-Speed (1.5 Mbit/s)",
  Full: "USB Full-Speed (12 Mbit/s)",
  High: "USB 2.0 High-Speed (480 Mbit/s)",
  Super: "USB 3.x SuperSpeed (5 Gbit/s)",
  SuperPlus: "USB 3.x SuperSpeed+ (10 Gbit/s)",
};

export function speedLabel(speed?: string | null): string {
  if (!speed) return "USB";
  return SPEED_TEXT[speed] ?? `USB ${speed}`;
}

const hex4 = (n: number) => n.toString(16).padStart(4, "0");

export function mapBackendDevice(b: BackendDevice, since: number): AppDevice {
  const type: DeviceType = b.kind === "audio" ? "usb_audio" : b.kind;
  return {
    id: b.id,
    type,
    name: b.name,
    source: "usb",
    state: "connected",
    since,
    role: b.role,
    serial: b.serial,
    vidpid: `${hex4(b.vendor_id)}:${hex4(b.product_id)}`,
    location: b.location,
    speed: b.speed,
  };
}

/** Devices present in `next` but not `prev` (connected) and vice versa. */
export function diffById<T extends { id: string }>(prev: T[], next: T[]): { added: T[]; removed: T[] } {
  const p = new Set(prev.map((d) => d.id));
  const n = new Set(next.map((d) => d.id));
  return { added: next.filter((d) => !p.has(d.id)), removed: prev.filter((d) => !n.has(d.id)) };
}

export function connectionText(d: Pick<AppDevice, "name" | "type" | "role">, event: "connected" | "disconnected"): string {
  return `${describeDevice(d)} was ${event}`;
}

/** Resolves an antenna's receiver (by role or id), preferring a connected one. */
export function resolveSdr(devices: AppDevice[], ref: string): AppDevice | undefined {
  const matches = devices.filter((d) => d.type === "sdr" && (d.role === ref || d.id === ref));
  return matches.find((d) => d.state === "connected") ?? matches[0];
}

/**
 * Builds every connection shown in the schematic.
 * - workstation → each USB device (state from the device)
 * - receiver → antenna (RF): down when the receiver is gone; "warn" when the
 *   receiver is up but its channel reports no messages; ok when receiving.
 * - workstation → each audio device
 */
export function buildLinks(
  devices: AppDevice[],
  antennas: AntennaDecl[],
  hardware: HardwareChannel[] = [],
): Link[] {
  const links: Link[] = [];
  for (const d of devices) {
    if (d.type === "antenna") continue;
    const up = d.state === "connected";
    if (d.type === "microphone" || d.type === "headphones") {
      links.push({
        id: `host-${d.id}`,
        from: "host",
        to: d.id,
        kind: "audio",
        state: up ? "ok" : "down",
        label: "System audio",
        detail: "3.5 mm / USB / Bluetooth",
      });
    } else {
      links.push({
        id: `host-${d.id}`,
        from: "host",
        to: d.id,
        kind: d.type === "usb_audio" ? "audio" : "usb",
        state: up ? "ok" : "down",
        label: speedLabel(d.speed),
        detail: d.location,
      });
    }
  }
  for (const a of antennas) {
    const sdr = resolveSdr(devices, a.sdrRef);
    let state: LinkState = "unknown";
    let detail = "Declared by operator";
    if (!sdr) {
      state = "unknown";
      detail = `Receiver ${a.sdrRef} not present`;
    } else if (sdr.state === "disconnected") {
      state = "down";
      detail = "Receiver disconnected";
    } else {
      const ch = sdr.role ? hardware.find((h) => h.channel_id === sdr.role) : undefined;
      if (ch && ch.online) {
        if (ch.messages_per_second > 0) {
          state = "ok";
          detail = `Receiving ${Math.round(ch.messages_per_second)} msg/s`;
        } else {
          state = "warn";
          detail = "Receiver up, no messages: check antenna and coax";
        }
      } else {
        state = "unknown";
        detail = "Receiver up, signal not measured";
      }
    }
    links.push({
      id: `rf-${a.id}`,
      from: sdr ? sdr.id : a.sdrRef,
      to: a.id,
      kind: "rf",
      state,
      label: "RF coax (SMA)",
      detail,
    });
  }
  return links;
}

// ---------------------------------------------------------------- store ---

const ANT_KEY = "ap-antennas-v1";
const MAX_LOG = 80;

let state: DevicesSnapshot = { devices: [], antennas: loadAntennas(), log: [], simulated: false, ready: false };
const listeners = new Set<() => void>();

function loadAntennas(): AntennaDecl[] {
  try {
    const raw = localStorage.getItem(ANT_KEY);
    if (!raw) return [];
    const v = JSON.parse(raw);
    return Array.isArray(v) ? v.filter((a) => a && typeof a.id === "string" && typeof a.name === "string" && typeof a.sdrRef === "string") : [];
  } catch {
    return [];
  }
}

function saveAntennas(a: AntennaDecl[]) {
  try {
    localStorage.setItem(ANT_KEY, JSON.stringify(a));
  } catch {
    /* ignore */
  }
}

function commit(next: Partial<DevicesSnapshot>) {
  state = { ...state, ...next };
  listeners.forEach((l) => l());
}

export function getDevices(): DevicesSnapshot {
  return state;
}

export function subscribeDevices(l: () => void): () => void {
  listeners.add(l);
  return () => listeners.delete(l);
}

export function useDevices(): DevicesSnapshot {
  return useSyncExternalStore(subscribeDevices, getDevices, getDevices);
}

/** Test helper. */
export function __resetDevices() {
  state = { devices: [], antennas: [], log: [], simulated: false, ready: false };
  stopSim();
}

function logAndNotify(d: AppDevice, event: "connected" | "disconnected", at: number) {
  const simulated = d.source === "simulated";
  const text = connectionText(d, event) + (simulated ? " (simulated)" : "");
  const entry: DeviceLogEntry = { ts: at, event, text, simulated };
  state = { ...state, log: [entry, ...state.log].slice(0, MAX_LOG) };
  // Which declared antennas lose their feed when a receiver goes away?
  let extra = "";
  if (d.type === "sdr") {
    const fed = state.antennas.filter((a) => resolveSdr([d], a.sdrRef));
    if (fed.length) {
      extra = event === "disconnected"
        ? `Antenna link lost: ${fed.map((a) => a.name).join(", ")}`
        : `Antenna link restored: ${fed.map((a) => a.name).join(", ")}`;
    }
  }
  notify({
    level: event === "connected" ? "success" : "warning",
    title: event === "connected" ? "Device connected" : "Device disconnected",
    message: extra ? `${text}. ${extra}` : text,
    key: `dev-${event}-${d.id}`,
    ttl: event === "disconnected" ? 9000 : 6000,
  });
}

/** Insert or update a device as connected. Raises a notice unless `silent`. */
export function upsertConnected(dev: AppDevice, silent = false, at = Date.now()) {
  const existing = state.devices.find((d) => d.id === dev.id);
  const wasConnected = existing?.state === "connected";
  const merged: AppDevice = { ...dev, state: "connected", lastSeen: undefined, since: wasConnected ? existing!.since : at };
  const devices = existing ? state.devices.map((d) => (d.id === dev.id ? merged : d)) : [...state.devices, merged];
  commit({ devices });
  if (!wasConnected && !silent) {
    logAndNotify(merged, "connected", at);
    listeners.forEach((l) => l());
  }
}

/** Mark a device disconnected (kept in the list so the operator can see what was lost). */
export function markDisconnected(id: string, silent = false, at = Date.now()) {
  const existing = state.devices.find((d) => d.id === id);
  if (!existing || existing.state === "disconnected") return;
  const gone: AppDevice = { ...existing, state: "disconnected", lastSeen: at };
  commit({ devices: state.devices.map((d) => (d.id === id ? gone : d)) });
  if (!silent) {
    logAndNotify(gone, "disconnected", at);
    listeners.forEach((l) => l());
  }
}

/** Remove disconnected devices from the list. */
export function forgetDisconnected() {
  commit({ devices: state.devices.filter((d) => d.state === "connected") });
}

// ------------------------------------------------------------ antennas ----

export function addAntenna(name: string, sdrRef: string): AntennaDecl | null {
  const n = name.trim();
  if (!n || !sdrRef) return null;
  const a: AntennaDecl = { id: `ant-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`, name: n, sdrRef };
  const antennas = [...state.antennas, a];
  saveAntennas(antennas);
  commit({ antennas });
  notify({ level: "success", title: "Antenna connected", message: `${n} was connected to ${sdrRef} (declared by operator)`, key: `ant-add-${a.id}` });
  return a;
}

export function removeAntenna(id: string) {
  const a = state.antennas.find((x) => x.id === id);
  if (!a) return;
  const antennas = state.antennas.filter((x) => x.id !== id);
  saveAntennas(antennas);
  commit({ antennas });
  notify({ level: "warning", title: "Antenna disconnected", message: `${a.name} was disconnected from ${a.sdrRef} (declared by operator)`, key: `ant-rm-${id}` });
}

// ------------------------------------------------------------- sources ----

/** Apply a hot-plug event from the Rust host. */
export function handleBackendEvent(ev: BackendDeviceEvent) {
  if (ev.event === "connected") upsertConnected(mapBackendDevice(ev.device, ev.at_ms), false, ev.at_ms);
  else markDisconnected(ev.device.id, false, ev.at_ms);
}

function mediaToDevices(list: MediaDeviceInfo[]): AppDevice[] {
  let mic = 0;
  let out = 0;
  const res: AppDevice[] = [];
  for (const m of list) {
    // Skip virtual aliases and entries the browser hides until permission is granted.
    if (!m.deviceId || m.deviceId === "default" || m.deviceId === "communications") continue;
    if (m.kind === "audioinput") {
      mic++;
      res.push({ id: `media:${m.deviceId}`, type: "microphone", name: m.label || `Microphone ${mic}`, source: "browser", state: "connected", since: Date.now() });
    } else if (m.kind === "audiooutput") {
      out++;
      res.push({ id: `media:${m.deviceId}`, type: "headphones", name: m.label || `Audio output ${out}`, source: "browser", state: "connected", since: Date.now() });
    }
  }
  return res;
}

let mediaPrev: AppDevice[] | null = null;

async function refreshMedia() {
  if (typeof navigator === "undefined" || !navigator.mediaDevices?.enumerateDevices) return;
  let list: MediaDeviceInfo[];
  try {
    list = await navigator.mediaDevices.enumerateDevices();
  } catch {
    return;
  }
  const next = mediaToDevices(list);
  if (mediaPrev === null) {
    next.forEach((d) => upsertConnected(d, true));
    mediaPrev = next;
    return;
  }
  const { added, removed } = diffById(mediaPrev, next);
  added.forEach((d) => upsertConnected(d));
  removed.forEach((d) => markDisconnected(d.id));
  // Refresh names (labels appear once permission is granted).
  next.forEach((d) => {
    const cur = state.devices.find((x) => x.id === d.id);
    if (cur && cur.name !== d.name) commit({ devices: state.devices.map((x) => (x.id === d.id ? { ...x, name: d.name } : x)) });
  });
  mediaPrev = next;
}

/** Ask the browser for microphone permission once so device names become readable. */
export async function identifyAudioDevices(): Promise<boolean> {
  try {
    const s = await navigator.mediaDevices.getUserMedia({ audio: true });
    s.getTracks().forEach((t) => t.stop());
    await refreshMedia();
    return true;
  } catch {
    notify({ level: "warning", title: "Audio access not granted", message: "Device names stay generic until microphone access is allowed.", key: "audio-perm" });
    return false;
  }
}

// ----------------------------------------------------------- simulation ---

const T0 = () => Date.now();

export const SIM_DEVICES: AppDevice[] = [
  { id: "sim:sdr1", type: "sdr", name: "RTL-SDR Blog V4", source: "simulated", state: "connected", since: 0, role: "SDR-1", serial: "00000001", vidpid: "0bda:2838", location: "USB bus 1 · device 2", speed: "High" },
  { id: "sim:sdr2", type: "sdr", name: "RTL-SDR Blog V4", source: "simulated", state: "connected", since: 0, role: "SDR-2", serial: "00000002", vidpid: "0bda:2838", location: "USB bus 1 · device 3", speed: "High" },
  { id: "sim:sdr3", type: "sdr", name: "RTL-SDR Blog V4", source: "simulated", state: "connected", since: 0, role: "SDR-3", serial: "00000003", vidpid: "0bda:2838", location: "USB bus 1 · device 4", speed: "High" },
  { id: "sim:gps", type: "gps", name: "u-blox GPS receiver", source: "simulated", state: "connected", since: 0, vidpid: "1546:01a7", location: "USB bus 1 · device 5", speed: "Full" },
  { id: "sim:mic", type: "microphone", name: "Controller headset microphone", source: "simulated", state: "connected", since: 0 },
  { id: "sim:phones", type: "headphones", name: "Controller headphones", source: "simulated", state: "connected", since: 0 },
];

export const SIM_ANTENNAS: AntennaDecl[] = [
  { id: "sim-ant-1", name: "1090 MHz collinear antenna", sdrRef: "SDR-1" },
  { id: "sim-ant-2", name: "VHF airband antenna (ACARS)", sdrRef: "SDR-2" },
  { id: "sim-ant-3", name: "VHF airband antenna (guard)", sdrRef: "SDR-3" },
];

let simAntennasBackup: AntennaDecl[] | null = null;

/** Switch the labelled demo inventory on or off (for bench use and presentations). */
export function setSimulation(on: boolean) {
  if (on === state.simulated) return;
  if (on) {
    simAntennasBackup = state.antennas;
    const real = state.devices.filter((d) => d.source !== "simulated");
    const sim = SIM_DEVICES.map((d) => ({ ...d, since: T0() }));
    commit({ simulated: true, devices: [...real, ...sim], antennas: [...state.antennas, ...SIM_ANTENNAS] });
    notify({ level: "info", title: "Demo devices enabled", message: "Simulated receivers, antennas and audio devices are shown. Nothing is physically connected.", key: "sim-on" });
  } else {
    commit({ simulated: false, devices: state.devices.filter((d) => d.source !== "simulated"), antennas: simAntennasBackup ?? state.antennas.filter((a) => !a.id.startsWith("sim-ant")) });
    simAntennasBackup = null;
  }
}

function stopSim() {
  simAntennasBackup = null;
}

/** Plug or unplug one simulated device (demonstrates the notifications). */
export function simSetConnected(id: string, connected: boolean) {
  if (!state.simulated) return;
  if (connected) {
    const tpl = SIM_DEVICES.find((d) => d.id === id);
    if (tpl) upsertConnected({ ...tpl, since: T0() });
  } else {
    markDisconnected(id);
  }
}

// ---------------------------------------------------------------- start ---

let started = false;

/** Start listening for devices. Call once per window. */
export function startDeviceWatch(): void {
  if (started) return;
  started = true;

  void (async () => {
    if (isTauri()) {
      const snap = await invokeSafe<BackendDevice[]>("devices_snapshot");
      const now = Date.now();
      (snap ?? []).forEach((b) => upsertConnected(mapBackendDevice(b, now), true));
      await listenSafe<BackendDeviceEvent>("device-event", handleBackendEvent);
    }
    await refreshMedia();
    if (typeof navigator !== "undefined" && navigator.mediaDevices?.addEventListener) {
      navigator.mediaDevices.addEventListener("devicechange", () => void refreshMedia());
    }
    commit({ ready: true });
    const n = state.devices.filter((d) => d.state === "connected").length;
    if (n > 0) {
      notify({ level: "info", title: "Devices detected", message: `${n} connected device${n === 1 ? "" : "s"} found at start-up. Open Devices (D) for the connection diagram.`, key: "dev-startup" });
    }
  })();
}
