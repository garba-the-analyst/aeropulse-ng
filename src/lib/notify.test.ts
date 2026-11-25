import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  DEDUPE_MS,
  MAX_HISTORY,
  __resetNotices,
  dismissToast,
  getNotices,
  holdToast,
  markAllRead,
  notify,
  releaseToast,
} from "./notify";

const snapshot = getNotices;

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date("2026-11-25T10:00:00Z"));
  __resetNotices();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("notify store", () => {
  it("raises a notice with level defaults", () => {
    const id = notify({ title: "Hello" });
    const n = snapshot().find((x) => x.id === id)!;
    expect(n.level).toBe("info");
    expect(n.toast).toBe(true);
    expect(n.read).toBe(false);
    expect(n.ttl).toBeGreaterThan(0);
  });

  it("makes critical notices sticky", () => {
    const id = notify({ level: "critical", title: "STCA" });
    vi.advanceTimersByTime(60_000);
    expect(snapshot().find((x) => x.id === id)!.toast).toBe(true);
  });

  it("auto-dismisses the toast but keeps the notice in history", () => {
    const id = notify({ level: "info", title: "Temp", ttl: 1000 });
    vi.advanceTimersByTime(1001);
    const n = snapshot().find((x) => x.id === id)!;
    expect(n.toast).toBe(false);
    expect(n.read).toBe(true);
  });

  it("coalesces identical keyed notices inside the dedupe window", () => {
    expect(notify({ key: "k", title: "Same" })).toBeGreaterThan(0);
    expect(notify({ key: "k", title: "Same" })).toBe(-1);
    vi.advanceTimersByTime(DEDUPE_MS + 1);
    expect(notify({ key: "k", title: "Same" })).toBeGreaterThan(0);
  });

  it("does not coalesce a keyed notice whose title changed", () => {
    notify({ key: "stca", title: "Conflict detected" });
    expect(notify({ key: "stca", title: "Airspace clear" })).toBeGreaterThan(0);
  });

  it("caps history", () => {
    for (let i = 0; i < MAX_HISTORY + 15; i++) notify({ title: `n${i}`, ttl: 1 });
    expect(snapshot().length).toBe(MAX_HISTORY);
    expect(snapshot()[0].title).toBe(`n${MAX_HISTORY + 14}`);
  });

  it("holdToast pauses and releaseToast resumes auto-dismiss", () => {
    const id = notify({ title: "Hover me", ttl: 1000 });
    holdToast(id);
    vi.advanceTimersByTime(10_000);
    expect(snapshot().find((x) => x.id === id)!.toast).toBe(true);
    releaseToast(id);
    vi.advanceTimersByTime(2001);
    expect(snapshot().find((x) => x.id === id)!.toast).toBe(false);
  });

  it("dismissToast and markAllRead update read state", () => {
    const a = notify({ level: "critical", title: "A" });
    const b = notify({ level: "critical", title: "B" });
    dismissToast(a);
    expect(snapshot().find((x) => x.id === a)!.read).toBe(true);
    expect(snapshot().find((x) => x.id === b)!.read).toBe(false);
    markAllRead();
    expect(snapshot().every((x) => x.read)).toBe(true);
  });
});
