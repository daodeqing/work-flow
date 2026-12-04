export type DesktopTab =
  | 'overview'
  | 'ideas'
  | 'workflows'
  | 'skills'
  | 'connections';

const ACTIVE_TAB_KEY = 'wp_active_tab';

const VALID_TABS = new Set<DesktopTab>([
  'overview',
  'ideas',
  'workflows',
  'skills',
  'connections',
]);

const LEGACY_TAB_MAP: Record<string, DesktopTab> = {
  analytics: 'overview',
  board: 'overview',
  sync: 'overview',
  advisor: 'overview',
  ecpa: 'overview',
  settings: 'connections',
};

function readStorage(key: string): string | null {
  try {
    if (typeof window === 'undefined') return null;
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

function writeStorage(key: string, value: string): void {
  try {
    if (typeof window === 'undefined') return;
    window.localStorage.setItem(key, value);
  } catch {
    // ignore storage quota / privacy restrictions
  }
}

export function normalizeDesktopTab(raw: string | null | undefined): DesktopTab {
  if (!raw) return 'overview';
  if (VALID_TABS.has(raw as DesktopTab)) {
    return raw as DesktopTab;
  }
  return LEGACY_TAB_MAP[raw] ?? 'overview';
}

export function loadSavedTab(): DesktopTab {
  const raw = readStorage(ACTIVE_TAB_KEY);
  const normalized = normalizeDesktopTab(raw);
  if (raw && raw !== normalized) {
    writeStorage(ACTIVE_TAB_KEY, normalized);
  }
  return normalized;
}

export function saveTab(tab: DesktopTab): void {
  if (!VALID_TABS.has(tab)) return;
  writeStorage(ACTIVE_TAB_KEY, tab);
}

export function formatSyncAgo(
  iso: string | number | null | undefined,
  lang: 'zh' | 'en',
  opts?: { compact?: boolean },
): string {
  const compact = Boolean(opts?.compact);
  if (iso === null || iso === undefined || iso === '') {
    if (compact) return lang === 'zh' ? '尚未同步' : 'Not yet';
    return lang === 'zh' ? '尚未同步' : 'Not synced yet';
  }
  const ts = typeof iso === 'number' ? iso : Date.parse(iso);
  if (Number.isNaN(ts)) return String(iso).slice(0, 19);
  const diffSec = Math.max(0, Math.floor((Date.now() - ts) / 1000));
  if (diffSec < 60) {
    if (compact) return lang === 'zh' ? '刚刚' : 'Just now';
    return lang === 'zh' ? '刚刚同步' : 'Synced just now';
  }
  const mins = Math.floor(diffSec / 60);
  if (mins < 60) {
    if (compact) return lang === 'zh' ? `${mins} 分钟前` : `${mins}m ago`;
    return lang === 'zh' ? `${mins} 分钟前同步` : `Synced ${mins}m ago`;
  }
  const hrs = Math.floor(mins / 60);
  if (compact) return lang === 'zh' ? `${hrs} 小时前` : `${hrs}h ago`;
  return lang === 'zh' ? `${hrs} 小时前同步` : `Synced ${hrs}h ago`;
}
