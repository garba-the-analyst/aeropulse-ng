import { describe, expect, it } from "vitest";
import { advisoryStageLabel, aiBanners, sortAdvisories, type Advisory, type AiOverview } from "./ai";

const adv = (id: string, severity: Advisory["severity"], t: number): Advisory => ({
  id, request_id: id, severity, headline: id, rationale: "", suggested_actions: [], citations: [], confidence: 0.5,
  mode: "extractive", model: "none", generated_ms: t, facts_only: true, evidence: [],
});
const ov = (p: Partial<AiOverview>): AiOverview => ({ enabled: true, status: null, advisories: [], rejected_by_host: 0, dropped: 0, failures: 0, last_error: null, ...p });

describe("advisories", () => {
  it("sorts by severity then recency without mutating", () => {
    const l = [adv("a", "info", 3), adv("b", "warning", 1), adv("c", "warning", 2), adv("d", "caution", 9)];
    expect(sortAdvisories(l).map((x) => x.id)).toEqual(["c", "b", "d", "a"]);
    expect(l[0].id).toBe("a");
  });
  it("labels fast-path stages", () => {
    expect(advisoryStageLabel({ upgrade_pending: true, stage: "initial" })).toMatch(/pending/);
    expect(advisoryStageLabel({ stage: "upgraded" })).toMatch(/upgraded/);
    expect(advisoryStageLabel({ stage: "initial" })).toMatch(/initial/);
    expect(advisoryStageLabel({ stage: "final" })).toBe("");
    expect(advisoryStageLabel({})).toBe("");
  });
  it("banners: offline, synthetic KB, degraded modes, rejections", () => {
    expect(aiBanners(null)).toEqual([]);
    expect(aiBanners(ov({ enabled: false }))[0]).toMatch(/disabled/);
    expect(aiBanners(ov({}))[0]).toMatch(/not responding/);
    const st = { online: true, mode: "extractive" as const, model_name: "", model_params_b: 0, model_loaded: false, kb_passages: 6, kb_verified: true, kb_synthetic: true, kb_error: null, retrieval_selftest_pass: false };
    const b = aiBanners(ov({ status: st, rejected_by_host: 2 })).join("|");
    expect(b).toMatch(/SYNTHETIC/); expect(b).toMatch(/Retrieval-only/); expect(b).toMatch(/FAILED/); expect(b).toMatch(/2 advisories/);
  });
});
