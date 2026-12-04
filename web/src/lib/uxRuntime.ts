/**
 * Lightweight UX runtime for Work Flow:
 * - SWR in-memory + sessionStorage cache (`getSwr`, `setSwr`, `invalidateSwr`)
 * - Monotonic request sequence guard (`createSeqGuard`)
 * - Frequency-gated motion tracker (`shouldAnimateTransition`)
 * - Intent-triggered view chunk & data prefetch registry (`prefetchViewChunk`, `prefetchViewData`)
 */

const SWR_PREFIX = 'wf:swr:';
const DEFAULT_MAX_AGE_MS = 60_000;
const DEFAULT_PREFETCH_MIN_INTERVAL_MS = 15_000;
const MOTION_WINDOW_MS = 1200;
const MOTION_MAX_SWITCHES = 2;

export interface SwrEntry<T> {
  data: T;
  updatedAt: number;
}

export interface SwrReadResult<T> {
  data: T;
  updatedAt: number;
  stale: boolean;
}

const memoryCache = new Map<string, SwrEntry<unknown>>();
const loadedChunks = new Set<string>();
const inflightChunks = new Map<string, Promise<void>>();
const inflightData = new Map<string, Promise<unknown>>();
const switchHistory = new Map<string, number[]>();

function readSessionEntry<T>(key: string): SwrEntry<T> | null {
  try {
    if (typeof window === 'undefined' || !window.sessionStorage) return null;
    const raw = window.sessionStorage.getItem(`${SWR_PREFIX}${key}`);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<SwrEntry<T>>;
    if (typeof parsed.updatedAt !== 'number' || !('data' in parsed)) return null;
    return { data: parsed.data as T, updatedAt: parsed.updatedAt };
  } catch {
    return null;
  }
}

function writeSessionEntry<T>(key: string, entry: SwrEntry<T>): void {
  try {
    if (typeof window === 'undefined' || !window.sessionStorage) return;
    window.sessionStorage.setItem(`${SWR_PREFIX}${key}`, JSON.stringify(entry));
  } catch {
    // Ignore storage quota or private-mode restrictions
  }
}

export function getSwr<T>(
  key: string,
  maxAgeMs = DEFAULT_MAX_AGE_MS,
): SwrReadResult<T> | null {
  let entry = memoryCache.get(key) as SwrEntry<T> | undefined;
  if (!entry) {
    const persisted = readSessionEntry<T>(key);
    if (persisted) {
      memoryCache.set(key, persisted);
      entry = persisted;
    }
  }
  if (!entry) return null;
  const age = Date.now() - entry.updatedAt;
  return {
    data: entry.data,
    updatedAt: entry.updatedAt,
    stale: age > maxAgeMs,
  };
}

export function setSwr<T>(key: string, data: T): number {
  const updatedAt = Date.now();
  const entry: SwrEntry<T> = { data, updatedAt };
  memoryCache.set(key, entry);
  writeSessionEntry(key, entry);
  return updatedAt;
}

export function invalidateSwr(prefixOrKey?: string): void {
  if (!prefixOrKey) {
    memoryCache.clear();
    try {
      if (typeof window !== 'undefined' && window.sessionStorage) {
        const toRemove: string[] = [];
        for (let i = 0; i < window.sessionStorage.length; i += 1) {
          const k = window.sessionStorage.key(i);
          if (k && k.startsWith(SWR_PREFIX)) toRemove.push(k);
        }
        for (const k of toRemove) window.sessionStorage.removeItem(k);
      }
    } catch {
      // ignore
    }
    return;
  }

  for (const k of Array.from(memoryCache.keys())) {
    if (k === prefixOrKey || k.startsWith(prefixOrKey)) {
      memoryCache.delete(k);
    }
  }
  try {
    if (typeof window !== 'undefined' && window.sessionStorage) {
      const targetPrefix = `${SWR_PREFIX}${prefixOrKey}`;
      const toRemove: string[] = [];
      for (let i = 0; i < window.sessionStorage.length; i += 1) {
        const k = window.sessionStorage.key(i);
        if (k && (k === targetPrefix || k.startsWith(targetPrefix))) {
          toRemove.push(k);
        }
      }
      for (const k of toRemove) window.sessionStorage.removeItem(k);
    }
  } catch {
    // ignore
  }
}

export interface SeqGuard {
  next: () => number;
  isLatest: (seq: number) => boolean;
  current: () => number;
  reset: () => void;
}

export function createSeqGuard(): SeqGuard {
  let seq = 0;
  return {
    next: () => {
      seq += 1;
      return seq;
    },
    isLatest: (candidate: number) => candidate === seq,
    current: () => seq,
    reset: () => {
      seq = 0;
    },
  };
}

/**
 * Frequency-gated motion tracker:
 * Returns false when reduced-motion is active OR when >2 transitions occur
 * within 1200ms in the same scope, preventing visual jitter during rapid tab hopping.
 */
export function shouldAnimateTransition(scope = 'global'): boolean {
  if (
    typeof window !== 'undefined' &&
    typeof window.matchMedia === 'function' &&
    window.matchMedia('(prefers-reduced-motion: reduce)').matches
  ) {
    return false;
  }
  const now = Date.now();
  const prev = switchHistory.get(scope) ?? [];
  const recent = prev.filter((ts) => now - ts <= MOTION_WINDOW_MS);
  recent.push(now);
  switchHistory.set(scope, recent);
  return recent.length <= MOTION_MAX_SWITCHES;
}

/**
 * Deduplicated dynamic import prefetcher triggered by hover/focus intent.
 */
export function prefetchViewChunk(
  viewKey: string,
  loader: () => Promise<unknown>,
): Promise<void> {
  if (loadedChunks.has(viewKey)) {
    return Promise.resolve();
  }
  const existing = inflightChunks.get(viewKey);
  if (existing) {
    return existing;
  }
  const promise = Promise.resolve()
    .then(() => loader())
    .then(() => {
      loadedChunks.add(viewKey);
    })
    .catch(() => undefined)
    .finally(() => {
      inflightChunks.delete(viewKey);
    });
  inflightChunks.set(viewKey, promise);
  return promise;
}

/**
 * Deduplicated SWR data prefetcher triggered by hover/focus intent.
 * Skips network calls when a fresh cached value already exists within `minIntervalMs`.
 */
export function prefetchViewData<T>(
  key: string,
  fetcher: () => Promise<T>,
  minIntervalMs = DEFAULT_PREFETCH_MIN_INTERVAL_MS,
): Promise<T | null> {
  const cached = getSwr<T>(key, minIntervalMs);
  if (cached && !cached.stale) {
    return Promise.resolve(cached.data);
  }
  const existing = inflightData.get(key) as Promise<T | null> | undefined;
  if (existing) {
    return existing;
  }
  const promise = Promise.resolve()
    .then(() => fetcher())
    .then((data) => {
      setSwr(key, data);
      return data;
    })
    .catch(() => null)
    .finally(() => {
      inflightData.delete(key);
    });
  inflightData.set(key, promise);
  return promise;
}
