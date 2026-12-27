/**
 * AI advisory panel: advice with visible evidence, plus a grounded help box.
 * Rules: always labelled "AI-generated advice"; never styled like a clearance; evidence quotes are shown
 * with document and version; degraded states and synthetic knowledge bases are shown as banners.
 */
import { useState } from "react";
import { advisoryStageLabel, aiBanners, askHelp, sortAdvisories, useAiOverview, type HelpAnswer } from "../../lib/ai";

const COLOUR = { info: "#6b7a8c", caution: "#c9a227", warning: "#d9534f" } as const;

export default function AdvisoryPanel() {
  const o = useAiOverview();
  const [q, setQ] = useState("");
  const [busy, setBusy] = useState(false);
  const [ans, setAns] = useState<HelpAnswer | null>(null);
  const list = o ? sortAdvisories(o.advisories) : [];

  const submit = async () => {
    if (q.trim().length < 3 || busy) return;
    setBusy(true);
    setAns(await askHelp(q.trim()));
    setBusy(false);
  };

  return (
    <div style={{ padding: 8, fontSize: 12, display: "flex", flexDirection: "column", gap: 8 }}>
      <div style={{ opacity: 0.75 }}>AI-generated advice. Advisory only. It never issues clearances.</div>
      {aiBanners(o).map((b) => (
        <div key={b} role="status" style={{ border: "1px solid #c9a227", padding: "4px 6px", borderRadius: 4 }}>{b}</div>
      ))}
      {list.length === 0 && o?.status?.online && <div style={{ opacity: 0.7 }}>No advisories.</div>}
      {list.map((a) => (
        <article key={a.id} style={{ borderLeft: `4px solid ${COLOUR[a.severity]}`, paddingLeft: 8 }}>
          <strong>{a.headline}</strong>
          <span style={{ opacity: 0.6 }}> {a.severity} · {a.mode}{advisoryStageLabel(a) ? ` · ${advisoryStageLabel(a)}` : ""} · confidence {(a.confidence * 100).toFixed(0)}%</span>
          <div>{a.rationale}</div>
          {a.suggested_actions.length > 0 && <ul style={{ margin: "2px 0 2px 16px", padding: 0 }}>{a.suggested_actions.map((s) => <li key={s}>{s}</li>)}</ul>}
          {a.evidence.map((e) => (
            <blockquote key={`${e.doc_id}#${e.passage_id}`} style={{ margin: "2px 0", opacity: 0.85, fontStyle: "italic" }}>
              “{e.quote}” <small>({e.doc_id} v{e.version})</small>
            </blockquote>
          ))}
          {a.facts_only && <small style={{ opacity: 0.6 }}>Based on engine facts only; no reference passage.</small>}
        </article>
      ))}
      <form onSubmit={(e) => { e.preventDefault(); void submit(); }} style={{ display: "flex", gap: 4 }}>
        <input value={q} maxLength={300} onChange={(e) => setQ(e.target.value)} placeholder="Ask for help or troubleshooting…" aria-label="Ask the assistant" style={{ flex: 1 }} />
        <button type="submit" disabled={busy}>{busy ? "…" : "Ask"}</button>
      </form>
      {ans && (
        <div>
          <div>{ans.answer}</div>
          {ans.evidence.map((e) => <blockquote key={`${e.doc_id}#${e.passage_id}`} style={{ margin: "2px 0", fontStyle: "italic" }}>“{e.quote}” <small>({e.doc_id} v{e.version})</small></blockquote>)}
        </div>
      )}
    </div>
  );
}
