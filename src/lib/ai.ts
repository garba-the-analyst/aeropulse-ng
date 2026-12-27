/**
 * AI layer client store. Polls the Rust host (`get_ai_overview`) and exposes advisories to the UI.
 * Display rules (mirrored in the panel): advisories are labelled as AI-generated advice, never as
 * instructions; evidence quotes are shown with their document and version; a synthetic knowledge
 * base or a degraded mode is shown prominently.
 */
import { useSyncExternalStore } from "react";
import { invokeSafe } from "./ipc";
import { isTauri } from "../hooks/useTauriEvent";

export type Severity = "info" | "caution" | "warning";
export type AiMode = "full" | "reduced" | "extractive" | "off";

export interface Evidence { doc_id: string; passage_id: string; quote: string; version: string; authority: number }
export interface Advisory {
  id: string; request_id: string; severity: Severity; headline: string; rationale: string;
  suggested_actions: string[]; citations: { doc_id: string; passage_id: string }[];
  confidence: number; mode: AiMode; model: string; generated_ms: number; facts_only: boolean; evidence: Evidence[];
  /** Fast-path stage from newer services: "initial" | "upgraded" | "final"; absent from older ones. */
  stage?: string;
  /** True on a fast-path initial whose model-written upgrade is expected to replace it. */
  upgrade_pending?: boolean;
}

/** Plain-language fast-path label for an advisory, or "" when it needs none. */
export function advisoryStageLabel(a: Pick<Advisory, "stage" | "upgrade_pending">): string {
  if (a.upgrade_pending) return "model upgrade pending";
  if (a.stage === "upgraded") return "upgraded model version";
  if (a.stage === "initial") return "initial fast version";
  return "";
}
export interface AiStatus {
  online: boolean; mode: AiMode | null; model_name: string; model_params_b: number; model_loaded: boolean;
  kb_passages: number; kb_verified: boolean; kb_synthetic: boolean; kb_error: string | null;
  retrieval_selftest_pass: boolean | null;
}
export interface AiOverview {
  enabled: boolean; status: AiStatus | null; advisories: Advisory[];
  rejected_by_host: number; dropped: number; failures: number; last_error: string | null;
}
export interface HelpAnswer { answered: boolean; answer: string; evidence: Evidence[] }

const RANK: Record<Severity, number> = { info: 0, caution: 1, warning: 2 };

/** Most severe first, newest first within a severity. Does not mutate the input. */
export function sortAdvisories(list: Advisory[]): Advisory[] {
  return [...list].sort((a, b) => RANK[b.severity] - RANK[a.severity] || b.generated_ms - a.generated_ms);
}

/** Banner texts that must always be visible above advisories. */
export function aiBanners(o: AiOverview | null): string[] {
  if (!o) return [];
  if (!o.enabled) return ["AI layer disabled."];
  const out: string[] = [];
  const s = o.status;
  if (!s || !s.online) out.push("AI service not responding. The radar picture is unaffected.");
  else {
    if (s.kb_synthetic) out.push("SYNTHETIC test knowledge base loaded. Advisories are NOT for operational use.");
    if (s.kb_error) out.push(`Knowledge base problem: ${s.kb_error}`);
    if (s.mode === "extractive") out.push("Retrieval-only mode: quotes from the knowledge base, no model-written text.");
    if (s.mode === "reduced") out.push("Reduced mode: the system is busy or hot.");
    if (s.mode === "off") out.push("AI paused to protect the radar picture.");
    if (s.retrieval_selftest_pass === false) out.push("Retrieval self-test FAILED. Treat citations with caution.");
  }
  if (o.rejected_by_host > 0) out.push(`${o.rejected_by_host} advisories were rejected by host guardrails.`);
  return out;
}

let overview: AiOverview | null = null;
const listeners = new Set<() => void>();
let timer: ReturnType<typeof setInterval> | null = null;

async function poll(): Promise<void> {
  const o = await invokeSafe<AiOverview>("get_ai_overview");
  if (o) { overview = o; listeners.forEach((l) => l()); }
}

function subscribe(cb: () => void): () => void {
  listeners.add(cb);
  if (!timer && isTauri()) { void poll(); timer = setInterval(() => void poll(), 2000); }
  return () => {
    listeners.delete(cb);
    if (listeners.size === 0 && timer) { clearInterval(timer); timer = null; }
  };
}

export function useAiOverview(): AiOverview | null {
  return useSyncExternalStore(subscribe, () => overview);
}

export async function askHelp(question: string): Promise<HelpAnswer | null> {
  return invokeSafe<HelpAnswer>("ai_ask", { question });
}

export async function acknowledgeAlert(key: string, operator: string): Promise<boolean> {
  return (await invokeSafe<boolean>("ai_acknowledge", { key, operator })) === true;
}
