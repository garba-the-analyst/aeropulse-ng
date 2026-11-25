/**
 * Operator notification store.
 *
 * A tiny framework-free pub/sub so ANY module (engine hooks, command bar,
 * tour, palette) can raise a notice without prop-drilling. React reads it
 * through `useNotices()` (useSyncExternalStore) — toasts are the transient
 * view, the alert log is the persistent history of the same items.
 *
 * Design rules:
 *  - critical notices are sticky by default (operator must acknowledge);
 *  - repeated notices sharing a `key` inside DEDUPE_MS are coalesced so a
 *    flapping condition (e.g. STCA strobing) cannot flood the screen;
 *  - the history is capped so a long watch never grows memory unbounded.
 */
import { useSyncExternalStore } from "react";

export type NoticeLevel = "info" | "success" | "warning" | "critical";

export interface Notice {
  id: number;
  level: NoticeLevel;
  title: string;
  message?: string;
  /** epoch ms */
  ts: number;
  /** auto-dismiss time in ms; 0 = sticky until acknowledged */
  ttl: number;
  /** still visible as a toast */
  toast: boolean;
  /** seen by the operator (toast dismissed or log opened) */
  read: boolean;
  key?: string;
}

export interface NoticeInput {
  level?: NoticeLevel;
  title: string;
  message?: string;
  ttl?: number;
  key?: string;
}

export const MAX_HISTORY = 60;
export const DEDUPE_MS = 4000;
const DEFAULT_TTL: Record<NoticeLevel, number> = {
  info: 4500,
  success: 4000,
  warning: 7000,
  critical: 0,
};

let items: Notice[] = [];
let nextId = 1;
const listeners = new Set<() => void>();
const timers = new Map<number, ReturnType<typeof setTimeout>>();

function emit(): void {
  items = items.slice(); // new reference for useSyncExternalStore
  listeners.forEach((l) => l());
}

function arm(id: number, ms: number): void {
  clearTimer(id);
  if (ms <= 0) return;
  timers.set(
    id,
    setTimeout(() => {
      timers.delete(id);
      dismissToast(id);
    }, ms),
  );
}

function clearTimer(id: number): void {
  const t = timers.get(id);
  if (t !== undefined) {
    clearTimeout(t);
    timers.delete(id);
  }
}

/** Raise a notice. Returns its id, or -1 when coalesced into a recent twin. */
export function notify(input: NoticeInput): number {
  const level = input.level ?? "info";
  const now = Date.now();
  if (input.key) {
    const twin = items.find((n) => n.key === input.key && now - n.ts < DEDUPE_MS && n.title === input.title);
    if (twin) return -1;
  }
  const n: Notice = {
    id: nextId++,
    level,
    title: input.title,
    message: input.message,
    ts: now,
    ttl: input.ttl ?? DEFAULT_TTL[level],
    toast: true,
    read: false,
    key: input.key,
  };
  items = [n, ...items].slice(0, MAX_HISTORY);
  arm(n.id, n.ttl);
  emit();
  return n.id;
}

/** Hide the toast but keep the notice in the log. */
export function dismissToast(id: number): void {
  clearTimer(id);
  const n = items.find((x) => x.id === id);
  if (!n || !n.toast) return;
  n.toast = false;
  n.read = true;
  emit();
}

/** Pause auto-dismiss while the pointer is over a toast. */
export function holdToast(id: number): void {
  clearTimer(id);
}

/** Resume auto-dismiss (short grace period) when the pointer leaves. */
export function releaseToast(id: number): void {
  const n = items.find((x) => x.id === id);
  if (n && n.toast && n.ttl > 0) arm(id, 2000);
}

export function markAllRead(): void {
  let changed = false;
  for (const n of items) {
    if (!n.read) {
      n.read = true;
      changed = true;
    }
  }
  if (changed) emit();
}

export function clearNotices(): void {
  timers.forEach((t) => clearTimeout(t));
  timers.clear();
  items = [];
  emit();
}

/** Test hook: full reset including the id counter. */
export function __resetNotices(): void {
  clearNotices();
  nextId = 1;
}

function subscribe(cb: () => void): () => void {
  listeners.add(cb);
  return () => listeners.delete(cb);
}

/** Current history, newest first (also the useSyncExternalStore snapshot). */
export function getNotices(): Notice[] {
  return items;
}
const getSnapshot = getNotices;

/** Newest-first notice history (includes ones whose toast has expired). */
export function useNotices(): Notice[] {
  return useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
}
