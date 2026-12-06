import { getHubBaseUrlSync } from '../api/client';
import type { IdeaDto, ProjectStatus } from '../types/api';

/**
 * Minimal structural project shape shared across Ideas, QuickIdeaModal, and Settings.
 * Compatible with both full `ProjectDto` and `ProjectSummaryRef`.
 */
export interface ProjectSummary {
  id: string;
  name: string;
  slug?: string;
  status?: ProjectStatus;
  local_path?: string | null;
  next_action?: string | null;
  github_repo?: string | null;
}

export const IDEA_MAIN_DRAFT_KEY = 'wf:draft:idea:main';
export const IDEA_MODAL_DRAFT_KEY = 'wf:draft:idea:modal';
export const IDEA_PROJECT_AUTO = '__decisions__';

const IDEAS_SWR_STORAGE_KEY = 'wf:swr:ideas:v1';
const IDEAS_SWR_TTL_MS = 5 * 60 * 1000;

export interface IdeaDraft {
  content: string;
  projectId: string;
  updatedAt: number;
}

export function loadIdeaDraft(key: string): IdeaDraft | null {
  if (typeof window === 'undefined') return null;
  try {
    const raw = window.localStorage.getItem(key);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<IdeaDraft> | null;
    if (!parsed || typeof parsed !== 'object') return null;
    const content = typeof parsed.content === 'string' ? parsed.content : '';
    const projectId =
      typeof parsed.projectId === 'string' ? parsed.projectId : IDEA_PROJECT_AUTO;
    if (!content && (!projectId || projectId === IDEA_PROJECT_AUTO)) return null;
    return {
      content,
      projectId,
      updatedAt: typeof parsed.updatedAt === 'number' ? parsed.updatedAt : Date.now(),
    };
  } catch {
    return null;
  }
}

export function saveIdeaDraft(
  key: string,
  draft: { content: string; projectId: string },
): boolean {
  if (typeof window === 'undefined') return false;
  try {
    const hasContent = draft.content.length > 0;
    const hasCustomProject = draft.projectId !== IDEA_PROJECT_AUTO;
    if (!hasContent && !hasCustomProject) {
      window.localStorage.removeItem(key);
      return false;
    }
    const payload: IdeaDraft = {
      content: draft.content,
      projectId: draft.projectId,
      updatedAt: Date.now(),
    };
    window.localStorage.setItem(key, JSON.stringify(payload));
    return true;
  } catch {
    return false;
  }
}

export function clearIdeaDraft(key: string): void {
  if (typeof window === 'undefined') return;
  try {
    window.localStorage.removeItem(key);
  } catch {
    // ignore storage quota / privacy mode errors
  }
}

// ---------------------------------------------------------------------------
// SWR Cache for Ideas (in-memory + sessionStorage)
// ---------------------------------------------------------------------------

interface IdeasSwrEnvelope {
  items: IdeaDto[];
  savedAt: number;
}

let memoryIdeasCache: IdeasSwrEnvelope | null = null;

export function getCachedIdeas(): IdeaDto[] | null {
  if (memoryIdeasCache && Date.now() - memoryIdeasCache.savedAt <= IDEAS_SWR_TTL_MS) {
    return memoryIdeasCache.items;
  }
  if (typeof window === 'undefined') return null;
  try {
    const raw = window.sessionStorage.getItem(IDEAS_SWR_STORAGE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<IdeasSwrEnvelope> | null;
    if (
      !parsed ||
      !Array.isArray(parsed.items) ||
      typeof parsed.savedAt !== 'number' ||
      Date.now() - parsed.savedAt > IDEAS_SWR_TTL_MS
    ) {
      return null;
    }
    memoryIdeasCache = { items: parsed.items, savedAt: parsed.savedAt };
    return parsed.items;
  } catch {
    return null;
  }
}

export function setCachedIdeas(items: IdeaDto[]): void {
  const envelope: IdeasSwrEnvelope = { items, savedAt: Date.now() };
  memoryIdeasCache = envelope;
  if (typeof window === 'undefined') return;
  try {
    window.sessionStorage.setItem(IDEAS_SWR_STORAGE_KEY, JSON.stringify(envelope));
  } catch {
    // ignore sessionStorage quota errors
  }
}

export function invalidateCachedIdeas(): void {
  memoryIdeasCache = null;
  if (typeof window === 'undefined') return;
  try {
    window.sessionStorage.removeItem(IDEAS_SWR_STORAGE_KEY);
  } catch {
    // ignore
  }
}

// ---------------------------------------------------------------------------
// Delayed-Delete Undo Queue with beforeunload / keepalive flush
// ---------------------------------------------------------------------------

interface PendingIdeaDelete {
  idea: IdeaDto;
  timerId: number;
  commit: (ideaId: string) => void;
}

const pendingIdeaDeletes = new Map<string, PendingIdeaDelete>();
let unloadListenerBound = false;

function buildIdeaDeleteUrl(ideaId: string): string {
  const baseUrl = getHubBaseUrlSync();
  const path = `/api/v1/ideas/${encodeURIComponent(ideaId)}`;
  return baseUrl ? `${baseUrl}${path}` : path;
}

function sendKeepaliveIdeaDelete(ideaId: string): void {
  if (typeof fetch !== 'function') return;
  try {
    void fetch(buildIdeaDeleteUrl(ideaId), {
      method: 'DELETE',
      keepalive: true,
    }).catch(() => undefined);
  } catch {
    // ignore unload network errors
  }
}

export function flushAllPendingIdeaDeletes(): void {
  if (pendingIdeaDeletes.size === 0) return;
  const entries = Array.from(pendingIdeaDeletes.entries());
  pendingIdeaDeletes.clear();
  for (const [ideaId, entry] of entries) {
    if (typeof window !== 'undefined') {
      window.clearTimeout(entry.timerId);
    }
    sendKeepaliveIdeaDelete(ideaId);
  }
}

function ensureUnloadFlushListener(): void {
  if (unloadListenerBound || typeof window === 'undefined') return;
  unloadListenerBound = true;
  window.addEventListener('beforeunload', flushAllPendingIdeaDeletes);
}

export function hasPendingIdeaDelete(ideaId: string): boolean {
  return pendingIdeaDeletes.has(ideaId);
}

export function getPendingIdeaDeleteIds(): Set<string> {
  return new Set(pendingIdeaDeletes.keys());
}

export function scheduleDelayedIdeaDelete(
  idea: IdeaDto,
  onCommit: (ideaId: string) => Promise<void> | void,
  delayMs = 5000,
): { cancel: () => boolean } {
  ensureUnloadFlushListener();

  const existing = pendingIdeaDeletes.get(idea.id);
  if (existing && typeof window !== 'undefined') {
    window.clearTimeout(existing.timerId);
    pendingIdeaDeletes.delete(idea.id);
  }

  const commit = (id: string) => {
    pendingIdeaDeletes.delete(id);
    void onCommit(id);
  };

  const timerId =
    typeof window !== 'undefined'
      ? window.setTimeout(() => commit(idea.id), delayMs)
      : 0;

  pendingIdeaDeletes.set(idea.id, { idea, timerId, commit });

  return {
    cancel: () => cancelPendingIdeaDelete(idea.id) !== null,
  };
}

export function cancelPendingIdeaDelete(ideaId: string): IdeaDto | null {
  const entry = pendingIdeaDeletes.get(ideaId);
  if (!entry) return null;
  if (typeof window !== 'undefined') {
    window.clearTimeout(entry.timerId);
  }
  pendingIdeaDeletes.delete(ideaId);
  return entry.idea;
}
