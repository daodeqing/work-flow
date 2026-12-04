import type { WorkflowDraft } from '../views/advisor/workflows/workflowHelpers';

export const WORKFLOW_SWR_KEYS = {
  workflows: 'wf:swr:workflows:v1',
  customModels: 'wf:swr:custom_models:v1',
  customClients: 'wf:swr:custom_clients:v1',
  discoveredClients: 'wf:swr:discovered_clients:v1',
  skillAudit: 'wf:swr:skill_audit:v1',
} as const;

const DRAFT_KEY_PREFIX = 'wf:draft:workflow:';

interface SwrEntry<T> {
  data: T;
  updatedAt: number;
}

const memorySwr = new Map<string, SwrEntry<unknown>>();

export function getWorkflowSwr<T>(key: string, maxAgeMs?: number): T | null {
  const mem = memorySwr.get(key) as SwrEntry<T> | undefined;
  if (mem) {
    if (maxAgeMs === undefined || Date.now() - mem.updatedAt <= maxAgeMs) {
      return mem.data;
    }
  }
  if (typeof window === 'undefined' || !window.sessionStorage) {
    return null;
  }
  try {
    const raw = window.sessionStorage.getItem(key);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as SwrEntry<T>;
    if (!parsed || typeof parsed !== 'object' || !('data' in parsed)) return null;
    if (
      maxAgeMs !== undefined &&
      typeof parsed.updatedAt === 'number' &&
      Date.now() - parsed.updatedAt > maxAgeMs
    ) {
      return null;
    }
    memorySwr.set(key, parsed as SwrEntry<unknown>);
    return parsed.data;
  } catch {
    return null;
  }
}

export function setWorkflowSwr<T>(key: string, data: T): void {
  const entry: SwrEntry<T> = { data, updatedAt: Date.now() };
  memorySwr.set(key, entry as SwrEntry<unknown>);
  if (typeof window === 'undefined' || !window.sessionStorage) return;
  try {
    window.sessionStorage.setItem(key, JSON.stringify(entry));
  } catch {
    // Ignore storage quota or private-mode errors
  }
}

export function invalidateWorkflowSwr(key: string): void {
  memorySwr.delete(key);
  if (typeof window === 'undefined' || !window.sessionStorage) return;
  try {
    window.sessionStorage.removeItem(key);
  } catch {
    // Ignore storage errors
  }
}

export interface StoredWorkflowDraft {
  draft: WorkflowDraft;
  savedAt: number;
  baseUpdatedAt?: string | null;
}

export function workflowDraftStorageKey(workflowId: string | null | undefined): string {
  const clean = (workflowId ?? '').trim();
  return `${DRAFT_KEY_PREFIX}${clean || '__new__'}`;
}

export function loadWorkflowDraft(
  workflowId: string | null | undefined,
): StoredWorkflowDraft | null {
  if (typeof window === 'undefined' || !window.localStorage) return null;
  try {
    const raw = window.localStorage.getItem(workflowDraftStorageKey(workflowId));
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<StoredWorkflowDraft>;
    if (!parsed || typeof parsed !== 'object' || !parsed.draft) return null;
    const d = parsed.draft;
    if (
      typeof d.name !== 'string' ||
      !d.planner ||
      !Array.isArray(d.subagents) ||
      !Array.isArray(d.bound_project_ids) ||
      !Array.isArray(d.synced_clients)
    ) {
      return null;
    }
    return {
      draft: d,
      savedAt: typeof parsed.savedAt === 'number' ? parsed.savedAt : Date.now(),
      baseUpdatedAt: parsed.baseUpdatedAt ?? null,
    };
  } catch {
    return null;
  }
}

export function saveWorkflowDraft(
  workflowId: string | null | undefined,
  draft: WorkflowDraft,
  baseUpdatedAt?: string | null,
): void {
  if (typeof window === 'undefined' || !window.localStorage) return;
  try {
    const payload: StoredWorkflowDraft = {
      draft,
      savedAt: Date.now(),
      baseUpdatedAt: baseUpdatedAt ?? null,
    };
    window.localStorage.setItem(workflowDraftStorageKey(workflowId), JSON.stringify(payload));
  } catch {
    // Ignore quota / private-mode errors
  }
}

export function clearWorkflowDraft(workflowId: string | null | undefined): void {
  if (typeof window === 'undefined' || !window.localStorage) return;
  try {
    window.localStorage.removeItem(workflowDraftStorageKey(workflowId));
  } catch {
    // Ignore storage errors
  }
}

export function listDirtyWorkflowIds(): Set<string> {
  const dirty = new Set<string>();
  if (typeof window === 'undefined' || !window.localStorage) return dirty;
  try {
    for (let i = 0; i < window.localStorage.length; i += 1) {
      const k = window.localStorage.key(i);
      if (k && k.startsWith(DRAFT_KEY_PREFIX)) {
        const id = k.slice(DRAFT_KEY_PREFIX.length);
        if (id) dirty.add(id);
      }
    }
  } catch {
    // Ignore storage errors
  }
  return dirty;
}

export interface SeqGuard {
  next: () => number;
  isLatest: (seq: number) => boolean;
  current: () => number;
  invalidate: () => void;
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
    invalidate: () => {
      seq += 1;
    },
  };
}

export interface ConcurrencyProgress<T> {
  done: number;
  total: number;
  completed: number;
  failed: number;
  item: T;
  index: number;
  ok: boolean;
}

export interface ConcurrencyRunResult {
  completed: number;
  failed: number;
  aborted: boolean;
}

/**
 * Backpressure-paced concurrency runner with AbortSignal support.
 * Caps in-flight tasks to `maxConcurrency` (default 2).
 */
export async function runWithConcurrency<T>(
  items: readonly T[],
  maxConcurrency: number,
  worker: (item: T, index: number, signal: AbortSignal) => Promise<void>,
  options?: {
    signal?: AbortSignal;
    onProgress?: (progress: ConcurrencyProgress<T>) => void;
  },
): Promise<ConcurrencyRunResult> {
  const total = items.length;
  if (total === 0) {
    return { completed: 0, failed: 0, aborted: Boolean(options?.signal?.aborted) };
  }

  const controller = new AbortController();
  const externalSignal = options?.signal;
  const onExternalAbort = () => controller.abort();

  if (externalSignal) {
    if (externalSignal.aborted) {
      controller.abort();
      return { completed: 0, failed: 0, aborted: true };
    }
    externalSignal.addEventListener('abort', onExternalAbort, { once: true });
  }

  let nextIdx = 0;
  let done = 0;
  let completed = 0;
  let failed = 0;

  const limit = Math.max(1, Math.min(Math.floor(maxConcurrency) || 2, total));

  const runWorker = async () => {
    while (!controller.signal.aborted) {
      const currentIdx = nextIdx;
      if (currentIdx >= total) return;
      nextIdx += 1;

      const item = items[currentIdx];
      let ok = false;
      try {
        await worker(item, currentIdx, controller.signal);
        if (!controller.signal.aborted) {
          completed += 1;
          ok = true;
        }
      } catch {
        if (!controller.signal.aborted) {
          failed += 1;
        }
      }

      if (controller.signal.aborted) {
        return;
      }

      done += 1;
      options?.onProgress?.({
        done,
        total,
        completed,
        failed,
        item,
        index: currentIdx,
        ok,
      });
    }
  };

  try {
    await Promise.all(Array.from({ length: limit }, () => runWorker()));
  } finally {
    if (externalSignal) {
      externalSignal.removeEventListener('abort', onExternalAbort);
    }
  }

  return {
    completed,
    failed,
    aborted: controller.signal.aborted,
  };
}
