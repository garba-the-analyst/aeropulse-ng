/**
 * Content-loading placeholders. Shimmer is pure CSS (see ui.css) and is
 * disabled under prefers-reduced-motion.
 */
import { useEffect, useState } from "react";

export function SkeletonLine({ w = "100%", h = 10 }: { w?: string | number; h?: number }) {
  return <span className="sk sk-line" style={{ width: w, height: h }} />;
}

export function PanelSkeleton({ title, rows = 4 }: { title: string; rows?: number }) {
  return (
    <div className="panel-skeleton" role="status" aria-label={`${title} loading`}>
      <div className="panel-skeleton-head">
        <span className="sk sk-dot" />
        <span className="panel-skeleton-title">{title}</span>
        <span className="sk-status">ACQUIRING</span>
      </div>
      {Array.from({ length: rows }, (_, i) => (
        <div className="panel-skeleton-row" key={i}>
          <SkeletonLine w={`${34 + ((i * 17) % 30)}%`} />
          <SkeletonLine w={`${20 + ((i * 11) % 24)}%`} />
        </div>
      ))}
    </div>
  );
}

/**
 * True once `ready` has been true, or after `maxMs` regardless — so a
 * placeholder can never mask a feed that legitimately stays empty.
 */
export function useSkeletonGate(ready: boolean, maxMs = 5000): boolean {
  const [timedOut, setTimedOut] = useState(false);
  const [seen, setSeen] = useState(false);
  useEffect(() => {
    const t = setTimeout(() => setTimedOut(true), maxMs);
    return () => clearTimeout(t);
  }, [maxMs]);
  useEffect(() => {
    if (ready) setSeen(true);
  }, [ready]);
  return seen || timedOut;
}
