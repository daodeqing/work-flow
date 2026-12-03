import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from 'react';
import type { ClientSource, DriftStatus, IdeaStatus, ProjectStatus } from './types/api';

export type Lang = 'zh' | 'en';

const STORAGE_KEY = 'wp_lang';

function readInitialLang(): Lang {
  if (typeof window === 'undefined') return 'zh';
  try {
    const saved = window.localStorage.getItem(STORAGE_KEY);
    if (saved === 'en' || saved === 'zh') return saved;
  } catch {
    // ignore storage errors
  }
  return 'zh';
}

const STATUS_LABELS: Record<Lang, Record<ProjectStatus, string>> = {
  zh: {
    incubating: '未开始',
    in_progress: '进行中',
    completed: '已完成',
    paused: '已暂停',
    archived: '已归档',
  },
  en: {
    incubating: 'Not Started',
    in_progress: 'In Progress',
    completed: 'Completed',
    paused: 'Paused',
    archived: 'Archived',
  },
};

const CLIENT_LABELS: Record<Lang, Record<ClientSource, string>> = {
  zh: {
    antigravity: 'Antigravity',
    codex: 'Codex',
    cindy: '内部工具',
    claude: 'Claude',
    t3: 'T3',
    manual: '手动',
  },
  en: {
    antigravity: 'Antigravity',
    codex: 'Codex',
    cindy: 'External',
    claude: 'Claude',
    t3: 'T3',
    manual: 'Manual',
  },
};

const DRIFT_LABELS: Record<Lang, Record<DriftStatus, string>> = {
  zh: {
    in_sync: '已同步',
    drifted: '文件已变动',
    missing_target: '目标缺失',
    corrupted_marker: '同步标记异常',
    size_exceeded: '超出上限',
  },
  en: {
    in_sync: 'In Sync',
    drifted: 'Out of Sync',
    missing_target: 'Missing Target',
    corrupted_marker: 'Marker Broken',
    size_exceeded: 'Over Limit',
  },
};

const IDEA_STATUS_LABELS: Record<Lang, Record<IdeaStatus, string>> = {
  zh: {
    inbox: '待处理',
    incubated: '已转入项目',
    archived: '已归档',
  },
  en: {
    inbox: 'Inbox',
    incubated: 'Converted',
    archived: 'Archived',
  },
};

export interface I18nContextValue {
  lang: Lang;
  setLang: (lang: Lang) => void;
  toggleLang: () => void;
  tx: (zh: string, en: string) => string;
  statusLabel: (status: ProjectStatus) => string;
  clientLabel: (client: ClientSource | string, customLabel?: string | null) => string;
  driftLabel: (status: DriftStatus) => string;
  ideaStatusLabel: (status: IdeaStatus) => string;
}

const I18nContext = createContext<I18nContextValue | null>(null);

export function I18nProvider({ children }: { children: ReactNode }) {
  const [lang, setLangState] = useState<Lang>(readInitialLang);

  const setLang = useCallback((next: Lang) => {
    setLangState(next);
    try {
      window.localStorage.setItem(STORAGE_KEY, next);
    } catch {
      // ignore storage errors
    }
  }, []);

  const toggleLang = useCallback(() => {
    setLang(lang === 'zh' ? 'en' : 'zh');
  }, [lang, setLang]);

  useEffect(() => {
    document.documentElement.lang = lang === 'zh' ? 'zh-CN' : 'en';
    document.title = 'Work Flow';
  }, [lang]);

  const value = useMemo<I18nContextValue>(
    () => ({
      lang,
      setLang,
      toggleLang,
      tx: (zh: string, en: string) => (lang === 'zh' ? zh : en),
      statusLabel: (status: ProjectStatus) =>
        STATUS_LABELS[lang][status] ?? STATUS_LABELS[lang].incubating,
      clientLabel: (client: ClientSource | string, customLabel?: string | null) => {
        const custom = customLabel?.trim();
        if (custom) return custom;
        return CLIENT_LABELS[lang][client as ClientSource] ?? client;
      },
      driftLabel: (status: DriftStatus) =>
        DRIFT_LABELS[lang][status] ?? DRIFT_LABELS[lang].drifted,
      ideaStatusLabel: (status: IdeaStatus) =>
        IDEA_STATUS_LABELS[lang][status] ?? IDEA_STATUS_LABELS[lang].inbox,
    }),
    [lang, setLang, toggleLang],
  );

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18nContextValue {
  const ctx = useContext(I18nContext);
  if (!ctx) {
    return {
      lang: 'zh',
      setLang: () => undefined,
      toggleLang: () => undefined,
      tx: (zh: string) => zh,
      statusLabel: (status: ProjectStatus) =>
        STATUS_LABELS.zh[status] ?? STATUS_LABELS.zh.incubating,
      clientLabel: (client: ClientSource | string, customLabel?: string | null) => {
        const custom = customLabel?.trim();
        if (custom) return custom;
        return CLIENT_LABELS.zh[client as ClientSource] ?? client;
      },
      driftLabel: (status: DriftStatus) =>
        DRIFT_LABELS.zh[status] ?? DRIFT_LABELS.zh.drifted,
      ideaStatusLabel: (status: IdeaStatus) =>
        IDEA_STATUS_LABELS.zh[status] ?? IDEA_STATUS_LABELS.zh.inbox,
    };
  }
  return ctx;
}
