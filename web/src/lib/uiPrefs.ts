import type { DesktopTab } from '../components/CommandPalette';
import type { ProjectStatus } from '../types/api';
import type { ProjectSortMode } from '../utils/projects';
import type { AdvisorSubTab } from '../views/AdvisorView';

const ACTIVE_TAB_KEY = 'wp_active_tab';
const ADVISOR_SUBTAB_KEY = 'wp_advisor_subtab';
const BOARD_FILTERS_KEY = 'wp_board_filters';
export const SOUND_NOTIFY_KEY = 'wp_sound_notify';

const VALID_TABS = new Set<DesktopTab>([
  'analytics',
  'board',
  'ideas',
  'advisor',
  'ecpa',
  'settings',
]);

const VALID_ADVISOR_SUBTABS = new Set<AdvisorSubTab>([
  'chat',
  'pipeline',
  'habits',
  'skills',
  'instructions',
]);

const VALID_BOARD_STATUS = new Set<'all' | ProjectStatus>([
  'all',
  'in_progress',
  'incubating',
  'completed',
  'paused',
  'archived',
]);

const VALID_SORT_MODES = new Set<ProjectSortMode>(['smart', 'recent', 'chats']);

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

export function loadSavedTab(isRelayTarget = false): DesktopTab {
  const raw = readStorage(ACTIVE_TAB_KEY);
  if (!raw || !VALID_TABS.has(raw as DesktopTab)) {
    return 'analytics';
  }
  const parsed = raw as DesktopTab;
  if (isRelayTarget && parsed === 'ecpa') {
    return 'analytics';
  }
  return parsed;
}

export function saveTab(tab: DesktopTab): void {
  if (!VALID_TABS.has(tab)) return;
  writeStorage(ACTIVE_TAB_KEY, tab);
}

export function loadSavedAdvisorSubTab(): AdvisorSubTab {
  const raw = readStorage(ADVISOR_SUBTAB_KEY);
  if (!raw || !VALID_ADVISOR_SUBTABS.has(raw as AdvisorSubTab)) {
    return 'chat';
  }
  return raw as AdvisorSubTab;
}

export function saveAdvisorSubTab(subTab: AdvisorSubTab): void {
  if (!VALID_ADVISOR_SUBTABS.has(subTab)) return;
  writeStorage(ADVISOR_SUBTAB_KEY, subTab);
}

export interface PersistedBoardFilters {
  statusFilter: 'all' | ProjectStatus;
  sortMode: ProjectSortMode;
  stalledOnly: boolean;
}

export function loadSavedBoardFilters(): PersistedBoardFilters {
  const defaults: PersistedBoardFilters = {
    statusFilter: 'all',
    sortMode: 'smart',
    stalledOnly: false,
  };
  const raw = readStorage(BOARD_FILTERS_KEY);
  if (!raw) return defaults;
  try {
    const parsed = JSON.parse(raw) as Partial<PersistedBoardFilters>;
    return {
      statusFilter:
        typeof parsed.statusFilter === 'string' &&
        VALID_BOARD_STATUS.has(parsed.statusFilter as 'all' | ProjectStatus)
          ? (parsed.statusFilter as 'all' | ProjectStatus)
          : defaults.statusFilter,
      sortMode:
        typeof parsed.sortMode === 'string' &&
        VALID_SORT_MODES.has(parsed.sortMode as ProjectSortMode)
          ? (parsed.sortMode as ProjectSortMode)
          : defaults.sortMode,
      stalledOnly: typeof parsed.stalledOnly === 'boolean' ? parsed.stalledOnly : defaults.stalledOnly,
    };
  } catch {
    return defaults;
  }
}

export function saveBoardFilters(filters: PersistedBoardFilters): void {
  writeStorage(BOARD_FILTERS_KEY, JSON.stringify(filters));
}

export function isSoundNotifyEnabled(): boolean {
  const raw = readStorage(SOUND_NOTIFY_KEY);
  return raw !== 'false' && raw !== '0';
}

export function setSoundNotifyEnabled(enabled: boolean): void {
  writeStorage(SOUND_NOTIFY_KEY, String(enabled));
}

export function formatSyncAgo(
  iso: string | null | undefined,
  lang: 'zh' | 'en',
  opts?: { compact?: boolean },
): string {
  const compact = Boolean(opts?.compact);
  if (!iso) {
    if (compact) return lang === 'zh' ? '尚未同步' : 'Not yet';
    return lang === 'zh' ? '尚未同步' : 'Not synced yet';
  }
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return iso.slice(0, 19);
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
