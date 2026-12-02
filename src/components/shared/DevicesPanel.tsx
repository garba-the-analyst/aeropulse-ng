/**
 * Devices & connections: a technical schematic of the operator workstation and
 * everything attached to it — which USB bus each receiver is on, which antenna
 * feeds which receiver, and where audio goes — with live state, plus the device
 * list, antenna declaration and the connect / disconnect log.
 *
 * Honesty notes shown to the operator in the panel itself:
 *  - USB devices, link speed and serial numbers are read from the host.
 *  - Antennas are passive: they are declared here, and their link is judged
 *    from the receiver's message rate when that is measured.
 */
import { useEffect, useMemo, useState } from "react";
import { useTelemetry } from "../../hooks/useFlightTracks";
import {
  ROLE_INFO,
  addAntenna,
  buildLinks,
  forgetDisconnected,
  identifyAudioDevices,
  removeAntenna,
  resolveSdr,
  roleLabel,
  setSimulation,
  simSetConnected,
  SIM_DEVICES,
  useDevices,
  type AntennaDecl,
  type AppDevice,
  type Link,
  type LinkState,
} from "../../lib/devices";

interface Props {
  open: boolean;
  onClose: () => void;
}

const clip = (s: string, n: number) => (s.length > n ? s.slice(0, n - 1) + "…" : s);

const STATE_COLOR: Record<LinkState, string> = {
  ok: "var(--ap-success)",
  warn: "var(--ap-warning)",
  down: "var(--ap-critical)",
  unknown: "var(--ap-text-dim)",
};
const STATE_TEXT: Record<LinkState, string> = {
  ok: "Connected",
  warn: "No signal",
  down: "Disconnected",
  unknown: "Unverified",
};

function fmtTime(ts?: number): string {
  if (!ts) return "—";
  return new Date(ts).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

// ---- schematic geometry ---------------------------------------------------
const W = 1260;
const HOST_X = 20;
const HOST_W = 230;
const BUS_X = 320;
const DEV_X = 470;
const DEV_W = 290;
const ANT_X = 960;
const ANT_W = 270;
const BOX_H = 76;
const ANT_H = 64;
const GAP = 22;
const TOP = 56;

interface Row {
  device: AppDevice | { id: string; ghost: true; name: string };
  antennas: AntennaDecl[];
  y: number;
  h: number;
  group: string;
}

function buildRows(devices: AppDevice[], antennas: AntennaDecl[]): Row[] {
  const order = (d: AppDevice) => {
    if (d.type === "sdr") return d.role ? Number(d.role.replace(/\D/g, "")) || 9 : 9;
    if (d.type === "gps") return 20;
    if (d.type === "serial") return 21;
    if (d.type === "usb_audio") return 30;
    if (d.type === "microphone") return 31;
    return 32;
  };
  const items = devices.filter((d) => d.type !== "antenna").slice().sort((a, b) => order(a) - order(b) || a.name.localeCompare(b.name));
  const rows: Row[] = [];
  const used = new Set<string>();
  for (const d of items) {
    const ants = d.type === "sdr" ? antennas.filter((a) => resolveSdr(devices, a.sdrRef)?.id === d.id) : [];
    ants.forEach((a) => used.add(a.id));
    const group = d.type === "sdr" ? "Receivers" : d.type === "gps" || d.type === "serial" ? "Other USB" : "Audio";
    rows.push({ device: d, antennas: ants, y: 0, h: 0, group });
  }
  // Antennas whose receiver is absent get a ghost receiver so the diagram stays truthful.
  const orphanRefs = Array.from(new Set(antennas.filter((a) => !used.has(a.id)).map((a) => a.sdrRef)));
  for (const ref of orphanRefs) {
    rows.push({
      device: { id: `ghost-${ref}`, ghost: true, name: `${ref} (not present)` },
      antennas: antennas.filter((a) => !used.has(a.id) && a.sdrRef === ref),
      y: 0,
      h: 0,
      group: "Receivers",
    });
  }
  let y = TOP;
  let lastGroup = "";
  for (const r of rows) {
    if (r.group !== lastGroup) {
      if (lastGroup) y += 18;
      lastGroup = r.group;
      y += 22; // group caption
    }
    const needsAntSlot = r.group === "Receivers";
    const antCount = needsAntSlot ? Math.max(1, r.antennas.length) : 0;
    r.h = Math.max(BOX_H, antCount * (ANT_H + 10) - 10);
    r.y = y;
    y += r.h + GAP;
  }
  return rows;
}

function Schematic({ devices, antennas, links }: { devices: AppDevice[]; antennas: AntennaDecl[]; links: Link[] }) {
  const rows = useMemo(() => buildRows(devices, antennas), [devices, antennas]);
  const H = Math.max(260, (rows.length ? rows[rows.length - 1].y + rows[rows.length - 1].h : TOP) + 40);
  const hostH = Math.min(H - 80, 220);
  const hostY = (H - hostH) / 2;
  const hostMidY = hostY + hostH / 2;
  const linkFor = (toId: string) => links.find((l) => l.to === toId && l.from !== "ghost");
  const ys = rows.map((r) => r.y + r.h / 2);
  const busTop = ys.length ? Math.min(...ys, hostMidY) : hostMidY;
  const busBot = ys.length ? Math.max(...ys, hostMidY) : hostMidY;

  const groupCaptions: { y: number; text: string }[] = [];
  rows.forEach((r, i) => {
    if (i === 0 || rows[i - 1].group !== r.group) groupCaptions.push({ y: r.y - 10, text: r.group.toUpperCase() });
  });

  return (
    <svg className="dev-svg" viewBox={`0 0 ${W} ${H}`} role="img" aria-label="Connection schematic of the workstation and attached devices">
      {/* captions */}
      {groupCaptions.map((g) => (
        <text key={g.text} x={DEV_X} y={g.y} className="dev-cap">{g.text}</text>
      ))}
      <text x={ANT_X} y={TOP - 12} className="dev-cap">ANTENNAS (DECLARED)</text>
      <text x={HOST_X} y={TOP - 12} className="dev-cap">WORKSTATION</text>

      {/* host laptop */}
      <g>
        <rect x={HOST_X} y={hostY} width={HOST_W} height={hostH - 18} rx={8} className="dev-host" />
        <rect x={HOST_X + 14} y={hostY + 14} width={HOST_W - 28} height={hostH - 18 - 28} rx={4} className="dev-screen" />
        <path d={`M${HOST_X - 14} ${hostY + hostH - 18} h${HOST_W + 28} l-10 14 h${-(HOST_W + 8)} z`} className="dev-host" />
        <text x={HOST_X + HOST_W / 2} y={hostY + hostH / 2 - 22} textAnchor="middle" className="dev-host-t1">AeroPulse-NG</text>
        <text x={HOST_X + HOST_W / 2} y={hostY + hostH / 2 - 4} textAnchor="middle" className="dev-host-t2">Operator workstation</text>
        <text x={HOST_X + HOST_W / 2} y={hostY + hostH / 2 + 14} textAnchor="middle" className="dev-host-t2">USB hub · audio system</text>
        <circle cx={HOST_X + HOST_W} cy={hostMidY} r={5} className="dev-port" />
      </g>

      {/* bus */}
      <line x1={HOST_X + HOST_W} y1={hostMidY} x2={BUS_X} y2={hostMidY} className="dev-wire ok" />
      {busBot > busTop && <line x1={BUS_X} y1={busTop} x2={BUS_X} y2={busBot} className="dev-wire ok" />}

      {rows.map((r) => {
        const isGhost = "ghost" in r.device;
        const d = r.device as AppDevice;
        const cy = r.y + r.h / 2;
        const link = isGhost ? undefined : linkFor(d.id);
        const st: LinkState = isGhost ? "unknown" : link?.state ?? "unknown";
        const color = isGhost ? STATE_COLOR.unknown : STATE_COLOR[st];
        const down = !isGhost && d.state === "disconnected";
        const sdrInfo = !isGhost && d.type === "sdr" && d.role ? ROLE_INFO[d.role] : undefined;
        const line2 = isGhost
          ? "Antenna declared but receiver absent"
          : d.type === "sdr"
            ? (sdrInfo ? `${d.role} · ${sdrInfo.purpose} · ${sdrInfo.band}` : "Receiver · channel unassigned")
            : d.type === "gps" ? "GPS / GNSS time source"
              : d.type === "serial" ? "USB serial adapter"
                : d.type === "usb_audio" ? "USB audio device"
                  : d.type === "microphone" ? "Microphone input" : "Headphones / speakers";
        const line3 = isGhost ? "" : [d.vidpid, d.serial ? `S/N ${d.serial}` : ""].filter(Boolean).join(" · ") || (d.source === "browser" ? "System audio device" : "");
        const isAudioSys = !isGhost && (d.type === "microphone" || d.type === "headphones");
        return (
          <g key={d.id}>
            {/* wire host → device */}
            {!isGhost && (
              <>
                <line x1={BUS_X} y1={cy} x2={DEV_X} y2={cy} className={`dev-wire ${st}`} style={{ stroke: color }} />
                {st === "ok" && <line x1={BUS_X} y1={cy} x2={DEV_X} y2={cy} className="dev-flow" style={{ stroke: color }} />}
                {(() => {
                  // Long labels such as "USB 2.0 High-Speed (480 Mbit/s)" wrap onto two lines so they never run under the device box.
                  const full = isAudioSys ? "System audio" : link?.label ?? "USB";
                  const k = full.indexOf(" (");
                  const lines = k > 0 ? [full.slice(0, k), full.slice(k + 1)] : [full];
                  const mx = (BUS_X + DEV_X) / 2;
                  return lines.map((t, n) => (
                    <text key={n} x={mx} y={cy - 8 - (lines.length - 1 - n) * 13} textAnchor="middle" className="dev-link-t">{clip(t, 24)}</text>
                  ));
                })()}
                <text x={(BUS_X + DEV_X) / 2} y={cy + 17} textAnchor="middle" className="dev-link-t2">{clip(link?.detail ?? "", 28)}</text>
              </>
            )}
            {/* device box */}
            <rect x={DEV_X} y={cy - BOX_H / 2} width={DEV_W} height={BOX_H} rx={7} className={`dev-box ${down ? "down" : ""} ${isGhost ? "ghost" : ""}`} style={{ stroke: down ? STATE_COLOR.down : undefined }} />
            <rect x={DEV_X} y={cy - BOX_H / 2} width={5} height={BOX_H} rx={2} style={{ fill: isGhost ? STATE_COLOR.unknown : down ? STATE_COLOR.down : STATE_COLOR.ok }} />
            <text x={DEV_X + 16} y={cy - 16} className="dev-name">{clip(d.name, d.source === "simulated" || down ? 22 : 30)}</text>
            <text x={DEV_X + 16} y={cy + 2} className="dev-sub">{clip(line2, 40)}</text>
            <text x={DEV_X + 16} y={cy + 20} className="dev-mono">{clip(line3, 42)}</text>
            {!isGhost && (
              <text x={DEV_X + DEV_W - 10} y={cy - 16} textAnchor="end" className="dev-badge" style={{ fill: down ? STATE_COLOR.down : STATE_COLOR.ok }}>
                {down ? "DISCONNECTED" : d.source === "simulated" ? "SIMULATED" : "CONNECTED"}
              </text>
            )}

            {/* antennas on this receiver */}
            {r.group === "Receivers" && (
              r.antennas.length === 0 ? (
                <g>
                  <line x1={DEV_X + DEV_W} y1={cy} x2={ANT_X} y2={cy} className="dev-wire unknown" />
                  <text x={(DEV_X + DEV_W + ANT_X) / 2} y={cy - 8} textAnchor="middle" className="dev-link-t">RF link not declared</text>
                  <rect x={ANT_X} y={cy - ANT_H / 2} width={ANT_W} height={ANT_H} rx={7} className="dev-box ghost" />
                  <text x={ANT_X + 14} y={cy - 4} className="dev-sub">No antenna declared</text>
                  <text x={ANT_X + 14} y={cy + 16} className="dev-mono">Use “Declare antenna” above</text>
                </g>
              ) : (
                r.antennas.map((a, i) => {
                  const ay = r.y + i * (ANT_H + 10) + ANT_H / 2 + (r.h - (r.antennas.length * (ANT_H + 10) - 10)) / 2;
                  const l = links.find((x) => x.to === a.id);
                  const s: LinkState = l?.state ?? "unknown";
                  const c = STATE_COLOR[s];
                  return (
                    <g key={a.id}>
                      <path d={`M${DEV_X + DEV_W} ${cy} H${(DEV_X + DEV_W + ANT_X) / 2 - 20} V${ay} H${ANT_X}`} className={`dev-wire ${s}`} style={{ stroke: c, fill: "none" }} />
                      {s === "ok" && <path d={`M${DEV_X + DEV_W} ${cy} H${(DEV_X + DEV_W + ANT_X) / 2 - 20} V${ay} H${ANT_X}`} className="dev-flow" style={{ stroke: c, fill: "none" }} />}
                      <text x={DEV_X + DEV_W + 12} y={cy - 8} className="dev-link-t">{clip(l?.label ?? "RF coax (SMA)", 20)}</text>
                      <text x={DEV_X + DEV_W + 12} y={cy + 17} className="dev-link-t2" style={{ fill: c }}>{clip(l?.detail ?? "", 30)}</text>
                      <rect x={ANT_X} y={ay - ANT_H / 2} width={ANT_W} height={ANT_H} rx={7} className="dev-box" style={{ stroke: s === "down" ? STATE_COLOR.down : undefined }} />
                      <rect x={ANT_X} y={ay - ANT_H / 2} width={5} height={ANT_H} rx={2} style={{ fill: c }} />
                      <g transform={`translate(${ANT_X + 20} ${ay})`} className="dev-ant-ico">
                        <path d="M0 14 V-8 M-9 -16 L0 -8 L9 -16 M-5 -4 L0 -8 L5 -4" />
                      </g>
                      <text x={ANT_X + 44} y={ay - 6} className="dev-name">{clip(a.name, 24)}</text>
                      <text x={ANT_X + 44} y={ay + 14} className="dev-badge" style={{ fill: c }}>{STATE_TEXT[s].toUpperCase()}</text>
                    </g>
                  );
                })
              )
            )}
          </g>
        );
      })}

      {rows.length === 0 && (
        <text x={DEV_X} y={hostMidY} className="dev-sub">No project devices detected. Plug in a receiver, or enable demo devices below.</text>
      )}
    </svg>
  );
}

export default function DevicesPanel({ open, onClose }: Props) {
  const { devices, antennas, log, simulated } = useDevices();
  const snap = useTelemetry(2);
  const hw = snap?.status.hardware ?? [];
  const links = useMemo(() => buildLinks(devices, antennas, hw), [devices, antennas, hw]);
  const [name, setName] = useState("");
  const [ref, setRef] = useState("SDR-1");

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [open, onClose]);

  if (!open) return null;

  const refs = Array.from(new Set([...Object.keys(ROLE_INFO), ...devices.filter((d) => d.type === "sdr").map((d) => d.role ?? d.id)]));
  const connected = devices.filter((d) => d.state === "connected").length;
  const lost = devices.filter((d) => d.state === "disconnected").length;

  return (
    <div className="dev-overlay" role="dialog" aria-modal="true" aria-label="Devices and connections" onMouseDown={(e) => { if (e.target === e.currentTarget) onClose(); }}>
      <div className="dev-modal">
        <header className="dev-head">
          <div>
            <h2>Devices &amp; connections</h2>
            <p>{connected} connected{lost ? ` · ${lost} disconnected` : ""}{simulated ? " · demo devices ON" : ""}</p>
          </div>
          <div className="dev-legend" aria-hidden>
            {(["ok", "warn", "down", "unknown"] as LinkState[]).map((s) => (
              <span key={s}><i style={{ background: STATE_COLOR[s] }} />{STATE_TEXT[s]}</span>
            ))}
          </div>
          <button onClick={onClose} aria-label="Close devices panel">Close ✕</button>
        </header>

        <div className="dev-toolbar">
          <form
            onSubmit={(e) => {
              e.preventDefault();
              if (addAntenna(name, ref)) setName("");
            }}
          >
            <span className="dev-tl">Declare antenna</span>
            <input value={name} onChange={(e) => setName(e.target.value)} placeholder="e.g. 1090 MHz collinear" aria-label="Antenna name" maxLength={40} />
            <select value={ref} onChange={(e) => setRef(e.target.value)} aria-label="Receiver the antenna feeds">
              {refs.map((r) => <option key={r} value={r}>{r.startsWith("SDR-") ? `Feeds ${roleLabel(r)}` : `Feeds ${r}`}</option>)}
            </select>
            <button type="submit" disabled={!name.trim()}>Add</button>
          </form>
          <div className="dev-tools-right">
            <button onClick={() => void identifyAudioDevices()} title="Allow microphone access once so audio devices show their real names">Identify audio devices</button>
            <button onClick={() => forgetDisconnected()} disabled={lost === 0}>Clear disconnected</button>
            <button className={simulated ? "active" : ""} onClick={() => setSimulation(!simulated)} title="Show a labelled demo inventory (no hardware needed)">Demo devices {simulated ? "ON" : "OFF"}</button>
          </div>
        </div>

        {simulated && (
          <div className="dev-sim">
            <span className="dev-tl">Demo: plug / unplug</span>
            {SIM_DEVICES.map((s) => {
              const cur = devices.find((d) => d.id === s.id);
              const on = cur?.state === "connected";
              return (
                <button key={s.id} onClick={() => simSetConnected(s.id, !on)} className={on ? "" : "off"} title={on ? "Unplug" : "Plug in"}>
                  {on ? "⏏" : "⏻"} {s.role ?? s.name.split(" ")[0] + " " + (s.type === "microphone" ? "mic" : s.type === "headphones" ? "phones" : "")}
                </button>
              );
            })}
          </div>
        )}

        <div className="dev-scroll">
          <div className="dev-diagram">
            <Schematic devices={devices} antennas={antennas} links={links} />
          </div>

          <div className="dev-cols">
            <section>
              <h3>Devices</h3>
              <table className="dev-table">
                <thead><tr><th>Device</th><th>Link</th><th>State</th><th>Since</th></tr></thead>
                <tbody>
                  {devices.length === 0 && <tr><td colSpan={4} className="dev-empty">Nothing detected yet.</td></tr>}
                  {devices.map((d) => {
                    const l = links.find((x) => x.to === d.id);
                    return (
                      <tr key={d.id} className={d.state === "disconnected" ? "lost" : ""}>
                        <td><b>{d.name}</b><small>{[d.role ? roleLabel(d.role) : "", d.vidpid, d.serial ? `S/N ${d.serial}` : ""].filter(Boolean).join(" · ")}{d.source === "simulated" ? " · SIMULATED" : ""}</small></td>
                        <td>{l?.label}<small>{l?.detail}</small></td>
                        <td style={{ color: d.state === "connected" ? "var(--ap-success)" : "var(--ap-critical)" }}>{d.state === "connected" ? "Connected" : "Disconnected"}</td>
                        <td>{d.state === "connected" ? fmtTime(d.since) : `lost ${fmtTime(d.lastSeen)}`}</td>
                      </tr>
                    );
                  })}
                  {antennas.map((a) => {
                    const l = links.find((x) => x.to === a.id);
                    return (
                      <tr key={a.id}>
                        <td><b>{a.name}</b><small>Antenna → {a.sdrRef} · declared by operator</small></td>
                        <td>{l?.label}<small>{l?.detail}</small></td>
                        <td style={{ color: STATE_COLOR[l?.state ?? "unknown"] }}>{STATE_TEXT[l?.state ?? "unknown"]}</td>
                        <td>{a.id.startsWith("sim-ant") ? "" : <button className="dev-x" onClick={() => removeAntenna(a.id)} aria-label={`Remove antenna ${a.name}`}>Remove</button>}</td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </section>
            <section>
              <h3>Connection log</h3>
              <ul className="dev-log">
                {log.length === 0 && <li className="dev-empty">No connect or disconnect events yet.</li>}
                {log.map((e, i) => (
                  <li key={`${e.ts}-${i}`} className={e.event}>
                    <time>{fmtTime(e.ts)}</time><span>{e.text}</span>
                  </li>
                ))}
              </ul>
              <p className="dev-note">
                USB devices and link speeds come from the host and update within about two seconds. Antennas are passive and cannot be detected
                electronically, so they are declared here; their link is shown as “Connected” only while the receiver is measurably receiving messages.
              </p>
            </section>
          </div>
        </div>
      </div>
    </div>
  );
}
