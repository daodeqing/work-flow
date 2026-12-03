import type {
  AdvisorBackendDto,
  AdvisorBudgetMode,
  AdvisorIncludeSection,
  AdvisorMessageMetadata,
} from '../types/api';

export type AdvisorMode = 'cli' | 'api';

export interface AdvisorPreferences {
  mode: AdvisorMode;
  modeExplicit: boolean;
  backendId: string;
  modelId: string;
  reasoningEffort: string;
  budgetMode: AdvisorBudgetMode;
  pinnedModels: string[];
  includeSections: AdvisorIncludeSection[];
}

export const ADVISOR_PREFS_STORAGE_KEY = 'wp_advisor_prefs_v2';
const PREFS_CHANGE_EVENT = 'wp-advisor-prefs-changed';

export const ALL_INCLUDE_SECTIONS: readonly AdvisorIncludeSection[] = [
  'projects',
  'sessions',
  'habits',
  'skills',
  'instructions',
  'experiences',
] as const;

export const BUDGET_TOKEN_CAPS: Record<AdvisorBudgetMode, number> = {
  compact: 2000,
  standard: 6000,
  deep: 16000,
};

export const DEFAULT_REASONING_LEVELS = [
  'auto',
  'none',
  'low',
  'medium',
  'high',
  'xhigh',
] as const;

const VALID_BUDGET_MODES = new Set<string>(['compact', 'standard', 'deep']);
const VALID_SECTIONS = new Set<string>(ALL_INCLUDE_SECTIONS);

function sanitizeReasoningEffort(raw: unknown): string {
  if (typeof raw !== 'string') return 'auto';
  const trimmed = raw.trim();
  if (!trimmed || trimmed.length > 64) return 'auto';
  for (let i = 0; i < trimmed.length; i += 1) {
    const code = trimmed.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) return 'auto';
  }
  return trimmed;
}

export function defaultAdvisorPrefs(): AdvisorPreferences {
  return {
    mode: 'cli',
    modeExplicit: false,
    backendId: '',
    modelId: '',
    reasoningEffort: 'auto',
    budgetMode: 'standard',
    pinnedModels: [],
    includeSections: [...ALL_INCLUDE_SECTIONS],
  };
}

function sanitizePrefs(raw: unknown): AdvisorPreferences {
  const base = defaultAdvisorPrefs();
  if (!raw || typeof raw !== 'object') return base;
  const obj = raw as Record<string, unknown>;

  const mode: AdvisorMode = obj.mode === 'api' ? 'api' : 'cli';
  const modeExplicit = typeof obj.modeExplicit === 'boolean' ? obj.modeExplicit : false;
  const backendId = typeof obj.backendId === 'string' ? obj.backendId.trim() : '';
  const modelId = typeof obj.modelId === 'string' ? obj.modelId.trim() : '';
  const rawEffort = typeof obj.reasoningEffort === 'string' ? obj.reasoningEffort.trim() : '';
  const reasoningEffort = sanitizeReasoningEffort(rawEffort);
  const rawBudget = typeof obj.budgetMode === 'string' ? obj.budgetMode.trim() : '';
  const budgetMode: AdvisorBudgetMode = VALID_BUDGET_MODES.has(rawBudget)
    ? (rawBudget as AdvisorBudgetMode)
    : 'standard';

  const pinnedModels = Array.isArray(obj.pinnedModels)
    ? Array.from(
        new Set(
          obj.pinnedModels
            .filter((item): item is string => typeof item === 'string')
            .map((s) => s.trim())
            .filter(Boolean)
            .slice(0, 40),
        ),
      )
    : [];

  const includeSections = Array.isArray(obj.includeSections)
    ? Array.from(
        new Set(
          obj.includeSections.filter(
            (s): s is AdvisorIncludeSection => typeof s === 'string' && VALID_SECTIONS.has(s),
          ),
        ),
      )
    : [...ALL_INCLUDE_SECTIONS];

  return {
    mode,
    modeExplicit,
    backendId,
    modelId,
    reasoningEffort,
    budgetMode,
    pinnedModels,
    includeSections: includeSections.length > 0 ? includeSections : [...ALL_INCLUDE_SECTIONS],
  };
}

export function loadAdvisorPrefs(): AdvisorPreferences {
  if (typeof window === 'undefined' || !window.localStorage) {
    return defaultAdvisorPrefs();
  }
  try {
    const raw = window.localStorage.getItem(ADVISOR_PREFS_STORAGE_KEY);
    if (!raw) return defaultAdvisorPrefs();
    return sanitizePrefs(JSON.parse(raw));
  } catch {
    return defaultAdvisorPrefs();
  }
}

export function saveAdvisorPrefs(patch: Partial<AdvisorPreferences>): AdvisorPreferences {
  const current = loadAdvisorPrefs();
  const merged = sanitizePrefs({
    ...current,
    ...patch,
    modeExplicit:
      patch.modeExplicit !== undefined
        ? patch.modeExplicit
        : patch.mode !== undefined
          ? true
          : current.modeExplicit,
  });
  if (typeof window !== 'undefined' && window.localStorage) {
    try {
      window.localStorage.setItem(ADVISOR_PREFS_STORAGE_KEY, JSON.stringify(merged));
    } catch {
      // ignore quota / private-mode storage errors
    }
    try {
      window.dispatchEvent(new CustomEvent<AdvisorPreferences>(PREFS_CHANGE_EVENT, { detail: merged }));
    } catch {
      // ignore event dispatch errors
    }
  }
  return merged;
}

export function subscribeAdvisorPrefs(onChange: (prefs: AdvisorPreferences) => void): () => void {
  if (typeof window === 'undefined') return () => {};
  const handleCustom = (ev: Event) => {
    const detail = (ev as CustomEvent<AdvisorPreferences>).detail;
    onChange(detail ? sanitizePrefs(detail) : loadAdvisorPrefs());
  };
  const handleStorage = (ev: StorageEvent) => {
    if (ev.key === ADVISOR_PREFS_STORAGE_KEY) {
      onChange(loadAdvisorPrefs());
    }
  };
  window.addEventListener(PREFS_CHANGE_EVENT, handleCustom);
  window.addEventListener('storage', handleStorage);
  return () => {
    window.removeEventListener(PREFS_CHANGE_EVENT, handleCustom);
    window.removeEventListener('storage', handleStorage);
  };
}

export function isCliBackend(backend: AdvisorBackendDto): boolean {
  if (backend.mode === 'cli') return true;
  if (backend.mode === 'api') return false;
  return backend.id.startsWith('cli:') || Boolean(backend.cliKind);
}

export function getBackendReasoningLevels(backend: AdvisorBackendDto | null | undefined): string[] {
  if (!backend) return [...DEFAULT_REASONING_LEVELS];
  if (backend.supportsReasoning === false) return [];
  if (Array.isArray(backend.reasoningLevels) && backend.reasoningLevels.length > 0) {
    return backend.reasoningLevels;
  }
  return [...DEFAULT_REASONING_LEVELS];
}

export function resolveBackendSelection(
  backends: AdvisorBackendDto[],
  prefs: AdvisorPreferences,
): {
  mode: AdvisorMode;
  backend: AdvisorBackendDto | null;
  backendId: string;
  modelId: string;
  reasoningEffort: string;
} {
  if (backends.length === 0) {
    return {
      mode: prefs.mode,
      backend: null,
      backendId: prefs.backendId,
      modelId: prefs.modelId,
      reasoningEffort: prefs.reasoningEffort || 'auto',
    };
  }

  const cliList = backends.filter(isCliBackend);
  const apiList = backends.filter((b) => !isCliBackend(b));
  const hasAvailableCli = cliList.some((b) => b.available);
  const hasAvailableApi = apiList.some((b) => b.available);

  let mode: AdvisorMode = prefs.mode;
  if (!prefs.modeExplicit) {
    mode = hasAvailableCli ? 'cli' : hasAvailableApi ? 'api' : cliList.length > 0 ? 'cli' : 'api';
  } else if (mode === 'cli' && cliList.length === 0 && apiList.length > 0) {
    mode = 'api';
  } else if (mode === 'api' && apiList.length === 0 && cliList.length > 0) {
    mode = 'cli';
  }

  const pool = mode === 'cli' ? cliList : apiList;
  const fallbackPool = pool.length > 0 ? pool : backends;

  const byId = fallbackPool.find((b) => b.id === prefs.backendId);
  const picked =
    (byId && (byId.available || !fallbackPool.some((b) => b.available)) ? byId : null) ??
    fallbackPool.find((b) => b.available) ??
    byId ??
    fallbackPool[0] ??
    null;

  if (!picked) {
    return {
      mode,
      backend: null,
      backendId: '',
      modelId: '',
      reasoningEffort: 'auto',
    };
  }

  const modelId =
    prefs.modelId && picked.models.includes(prefs.modelId)
      ? prefs.modelId
      : picked.models[0] || prefs.modelId || '';

  const levels = getBackendReasoningLevels(picked);
  const reasoningEffort =
    picked.supportsReasoning === false
      ? 'auto'
      : prefs.reasoningEffort &&
          (prefs.reasoningEffort !== 'auto' || levels.length === 0 || levels.includes('auto'))
        ? prefs.reasoningEffort
        : levels[0] ?? 'auto';

  return {
    mode,
    backend: picked,
    backendId: picked.id,
    modelId,
    reasoningEffort,
  };
}

export function parseAdvisorMessageMetadata(raw: string | null | undefined): AdvisorMessageMetadata {
  if (!raw || !raw.trim()) return {};
  try {
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    if (!parsed || typeof parsed !== 'object') return {};
    return {
      reasoning: typeof parsed.reasoning === 'string' ? parsed.reasoning : undefined,
      tools: Array.isArray(parsed.tools)
        ? parsed.tools.filter((t): t is string => typeof t === 'string' && t.trim().length > 0)
        : undefined,
      mode: typeof parsed.mode === 'string' ? parsed.mode : undefined,
      backendId: typeof parsed.backendId === 'string' ? parsed.backendId : undefined,
      backendLabel: typeof parsed.backendLabel === 'string' ? parsed.backendLabel : undefined,
      modelId: typeof parsed.modelId === 'string' ? parsed.modelId : undefined,
      reasoningEffort:
        typeof parsed.reasoningEffort === 'string' ? parsed.reasoningEffort : undefined,
      elapsedSec:
        typeof parsed.elapsedSec === 'number' && Number.isFinite(parsed.elapsedSec)
          ? parsed.elapsedSec
          : undefined,
      isLocal: typeof parsed.isLocal === 'boolean' ? parsed.isLocal : undefined,
    };
  } catch {
    return {};
  }
}

export function formatTokensCompact(tokens: number): string {
  const safe = typeof tokens === 'number' && Number.isFinite(tokens) ? Math.max(0, Math.round(tokens)) : 0;
  if (safe >= 1000) {
    const k = safe / 1000;
    return k >= 10 ? `${Math.round(k)}K` : `${k.toFixed(1).replace(/\.0$/, '')}K`;
  }
  return String(safe);
}

export function truncateLabel(text: string, maxChars: number): string {
  const clean = (text || '').replace(/\s+/g, ' ').trim();
  if (clean.length <= maxChars) return clean;
  return `${clean.slice(0, Math.max(1, maxChars - 1))}…`;
}
