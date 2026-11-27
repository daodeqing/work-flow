import type {
  ClientSource,
  PrimaryClient,
  ProjectDto,
  ProjectStatus,
} from '../types/api';

export const PRIMARY_CLIENT_IDS: PrimaryClient[] = [
  'antigravity',
  'codex',
  'claude',
  't3',
];

const PRIMARY_CLIENT_SET = new Set<string>(PRIMARY_CLIENT_IDS);

export type ProjectSortMode = 'smart' | 'recent' | 'chats';

const STATUS_PRIORITY: Record<ProjectStatus, number> = {
  in_progress: 0,
  incubating: 1,
  completed: 2,
  paused: 3,
  archived: 4,
};

export function isPrimaryClient(client: ClientSource | string): client is PrimaryClient {
  return PRIMARY_CLIENT_SET.has(client);
}

/**
 * Filter project client sources strictly to the 4 primary clients
 * (Antigravity, ChatGPT/Codex, Claude, T3), falling back to 'manual' only when empty.
 */
export function filterPrimaryProjectSources(
  sources?: ClientSource[] | null,
  fallbackLatest?: ClientSource | null,
): ClientSource[] {
  const raw =
    sources && sources.length > 0
      ? sources
      : fallbackLatest
        ? [fallbackLatest]
        : [];
  const filtered: ClientSource[] = [];
  for (const s of raw) {
    if (isPrimaryClient(s) && !filtered.includes(s)) {
      filtered.push(s);
    }
  }
  if (filtered.length > 0) {
    return filtered;
  }
  if (raw.includes('manual')) {
    return ['manual'];
  }
  return ['manual'];
}

export function sumRecent7dChats(project: ProjectDto): number {
  const arr = project.recent_activity_7d;
  if (!Array.isArray(arr)) return 0;
  let total = 0;
  for (const v of arr) {
    if (typeof v === 'number' && Number.isFinite(v) && v > 0) {
      total += v;
    }
  }
  return total;
}

function parseActivityTimestamp(project: ProjectDto): number {
  const candidates = [project.last_activity_at, project.updated_at, project.created_at];
  for (const raw of candidates) {
    if (!raw) continue;
    const ts = Date.parse(raw);
    if (Number.isFinite(ts)) return ts;
  }
  return 0;
}

/**
 * Smart multi-criteria project sorting:
 * - 'smart': in_progress -> incubating -> completed -> paused -> archived,
 *   then 7-day chat total DESC, session_count DESC, updated/activity timestamp DESC.
 * - 'recent': most recent activity timestamp DESC, then 7-day chats DESC.
 * - 'chats': 7-day chat total DESC, then total session_count DESC, then status priority.
 */
export function sortProjects(
  projects: ProjectDto[],
  mode: ProjectSortMode = 'smart',
): ProjectDto[] {
  return [...projects].sort((a, b) => {
    const rankA = STATUS_PRIORITY[a.status] ?? 9;
    const rankB = STATUS_PRIORITY[b.status] ?? 9;
    const chats7A = sumRecent7dChats(a);
    const chats7B = sumRecent7dChats(b);
    const sessA = typeof a.session_count === 'number' ? a.session_count : 0;
    const sessB = typeof b.session_count === 'number' ? b.session_count : 0;
    const tsA = parseActivityTimestamp(a);
    const tsB = parseActivityTimestamp(b);

    if (mode === 'chats') {
      if (chats7B !== chats7A) return chats7B - chats7A;
      if (sessB !== sessA) return sessB - sessA;
      if (rankA !== rankB) return rankA - rankB;
      if (tsB !== tsA) return tsB - tsA;
      return a.name.localeCompare(b.name, 'zh-CN');
    }

    if (mode === 'recent') {
      if (tsB !== tsA) return tsB - tsA;
      if (chats7B !== chats7A) return chats7B - chats7A;
      if (rankA !== rankB) return rankA - rankB;
      return a.name.localeCompare(b.name, 'zh-CN');
    }

    // Default: 'smart'
    if (rankA !== rankB) return rankA - rankB;
    if (chats7B !== chats7A) return chats7B - chats7A;
    if (sessB !== sessA) return sessB - sessA;
    if (tsB !== tsA) return tsB - tsA;
    return a.name.localeCompare(b.name, 'zh-CN');
  });
}

function extractParentContext(localPath: string | null, slug: string): string {
  if (!localPath) return slug;
  const cleaned = localPath.replace(/\\/g, '/').replace(/\/+$/, '');
  const parts = cleaned.split('/').filter(Boolean);
  if (parts.length >= 2) {
    const parent = parts[parts.length - 2];
    const leaf = parts[parts.length - 1];
    return `${parent}/${leaf}`;
  }
  return parts[0] || slug;
}

/**
 * Returns a map of `project.id -> disambiguating parent/folder label` ONLY for projects
 * whose display name collides case-insensitively with another tracked project.
 */
export function buildProjectDisambiguationMap(
  projects: ProjectDto[],
): Map<string, string> {
  const counts = new Map<string, number>();
  for (const p of projects) {
    const key = (p.name || '').trim().toLowerCase();
    counts.set(key, (counts.get(key) ?? 0) + 1);
  }

  const out = new Map<string, string>();
  for (const p of projects) {
    const key = (p.name || '').trim().toLowerCase();
    if ((counts.get(key) ?? 0) > 1) {
      out.set(p.id, extractParentContext(p.local_path, p.slug));
    }
  }
  return out;
}

export function normalizeFsPath(raw: string | null | undefined): string {
  if (!raw) return '';
  return raw.replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase();
}

export function matchProjectByPath(
  projects: ProjectDto[],
  candidatePath: string | null | undefined,
): ProjectDto | null {
  const norm = normalizeFsPath(candidatePath);
  if (!norm) return null;
  for (const p of projects) {
    const pNorm = normalizeFsPath(p.local_path);
    if (!pNorm) continue;
    if (norm === pNorm || norm.startsWith(`${pNorm}/`)) {
      return p;
    }
  }
  return null;
}
