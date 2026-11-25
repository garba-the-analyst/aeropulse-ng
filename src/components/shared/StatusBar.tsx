/**
 * Bottom status rail: engine link, feed, scope counts, conflicts, session
 * uptime, plus the alert log (bell), command palette and tour launchers.
 */
import { useEffect, useRef, useState } from "react";
import { Bell, Command as CommandIcon, Compass, Trash2 } from "lucide-react";
import { clearNotices, markAllRead, useNotices, type NoticeLevel } from "../../lib/notify";

interface Props {
  engineUp: boolean;
  feedLabel: string;
  onScope: number;
  offScope: number;
  conflicts: number;
  onOpenPalette: () => void;
  onStartTour: () => void;
}

function hms(totalS: number): string {
  const h = Math.floor(totalS / 3600);
  const m = Math.floor((totalS % 3600) / 60);
  const s = totalS % 60;
  return [h, m, s].map((v) => String(v).padStart(2, "0")).join(":");
}

export function relTime(ts: number, now: number): string {
  const s = Math.max(0, Math.round((now - ts) / 1000));
  if (s < 5) return "now";
  if (s < 60) return `${s}s ago`;
  if (s < 3600) return `${Math.floor(s / 60)}m ago`;
  return `${Math.floor(s / 3600)}h ago`;
}

const LEVEL_LABEL: Record<NoticeLevel, string> = { info: "INFO", success: "OK", warning: "WARN", critical: "CRIT" };

export default function StatusBar({ engineUp, feedLabel, onScope, offScope, conflicts, onOpenPalette, onStartTour }: Props) {
  const [uptime, setUptime] = useState(0);
  const [logOpen, setLogOpen] = useState(false);
  const [now, setNow] = useState(() => Date.now());
  const notices = useNotices();
  const wrapRef = useRef<HTMLDivElement>(null);
  const unread = notices.filter((n) => !n.read).length;

  useEffect(() => {
    const t0 = Date.now();
    const t = setInterval(() => {
      setUptime(Math.floor((Date.now() - t0) / 1000));
      setNow(Date.now());
    }, 1000);
    return () => clearInterval(t);
  }, []);

  useEffect(() => {
    if (!logOpen) return;
    markAllRead();
    const onDown = (e: MouseEvent) => {
      if (!wrapRef.current?.contains(e.target as Node)) setLogOpen(false);
    };
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && setLogOpen(false);
    window.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("keydown", onKey);
    };
  }, [logOpen]);

  return (
    <footer className="statusbar" data-tour="statusbar">
      <span className="sb-item">
        <span className={`dot ${engineUp ? "ok" : "down"}`} />
        ENGINE {engineUp ? "LINKED" : "STANDBY"}
      </span>
      <span className="sb-item">FEED {feedLabel}</span>
      <span className="sb-item">
        TRACKS {onScope}
        {offScope > 0 && <em className="sb-warn"> +{offScope} off-scope</em>}
      </span>
      <span className={`sb-item ${conflicts > 0 ? "sb-crit" : ""}`}>STCA {conflicts === 0 ? "CLEAR" : `${conflicts} ACTIVE`}</span>

      <span className="sb-spacer" />

      <span className="sb-item sb-dim">SESSION {hms(uptime)}</span>
      <button className="sb-btn" onClick={onStartTour} title="Guided walkthrough (?)" data-tour="tour-btn">
        <Compass size={13} aria-hidden /> Tour
      </button>
      <button className="sb-btn" onClick={onOpenPalette} title="Command palette (Ctrl/⌘ + K)" data-tour="palette-btn">
        <CommandIcon size={13} aria-hidden /> Commands <kbd>⌘K</kbd>
      </button>
      <div className="sb-log-wrap" ref={wrapRef}>
        <button
          className={`sb-btn ${logOpen ? "active" : ""}`}
          onClick={() => setLogOpen((v) => !v)}
          aria-expanded={logOpen}
          aria-label={`Alert log, ${unread} unread`}
          data-tour="alert-log"
        >
          <Bell size={13} aria-hidden /> Alerts
          {unread > 0 && <span className="sb-badge">{unread > 99 ? "99+" : unread}</span>}
        </button>
        {logOpen && (
          <div className="alert-log" role="dialog" aria-label="Alert log">
            <div className="alert-log-head">
              <span>ALERT LOG</span>
              <button className="sb-btn" onClick={() => clearNotices()} disabled={notices.length === 0}>
                <Trash2 size={12} aria-hidden /> Clear
              </button>
            </div>
            <ul>
              {notices.length === 0 && <li className="alert-empty">No events this session</li>}
              {notices.map((n) => (
                <li key={n.id} className={`al al-${n.level}`}>
                  <span className="al-lvl">{LEVEL_LABEL[n.level]}</span>
                  <span className="al-text">
                    <strong>{n.title}</strong>
                    {n.message && <span> — {n.message}</span>}
                  </span>
                  <span className="al-time">{relTime(n.ts, now)}</span>
                </li>
              ))}
            </ul>
          </div>
        )}
      </div>
    </footer>
  );
}
