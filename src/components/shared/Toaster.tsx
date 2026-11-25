/**
 * Transient notification stack (bottom-right, above the status bar).
 * Critical notices are sticky and carry an ACK button; others auto-expire
 * with a visible countdown and pause while hovered.
 */
import { AlertOctagon, AlertTriangle, CheckCircle2, Info, X } from "lucide-react";
import { dismissToast, holdToast, releaseToast, useNotices, type Notice, type NoticeLevel } from "../../lib/notify";

const ICON: Record<NoticeLevel, typeof Info> = {
  info: Info,
  success: CheckCircle2,
  warning: AlertTriangle,
  critical: AlertOctagon,
};

const MAX_VISIBLE = 4;

function Toast({ n }: { n: Notice }) {
  const Icon = ICON[n.level];
  return (
    <div
      className={`toast toast-${n.level}`}
      role={n.level === "critical" ? "alert" : "status"}
      onMouseEnter={() => holdToast(n.id)}
      onMouseLeave={() => releaseToast(n.id)}
    >
      <Icon className="toast-icon" size={18} aria-hidden />
      <div className="toast-body">
        <div className="toast-title">{n.title}</div>
        {n.message && <div className="toast-msg">{n.message}</div>}
      </div>
      {n.level === "critical" ? (
        <button className="toast-ack" onClick={() => dismissToast(n.id)}>
          ACK
        </button>
      ) : (
        <button className="toast-x" aria-label="Dismiss notification" onClick={() => dismissToast(n.id)}>
          <X size={14} />
        </button>
      )}
      {n.ttl > 0 && <span className="toast-timer" style={{ animationDuration: `${n.ttl}ms` }} />}
    </div>
  );
}

export default function Toaster() {
  const visible = useNotices()
    .filter((n) => n.toast)
    .slice(0, MAX_VISIBLE);
  return (
    <div className="toaster" aria-live="polite" aria-label="Notifications">
      {visible.map((n) => (
        <Toast key={n.id} n={n} />
      ))}
    </div>
  );
}
