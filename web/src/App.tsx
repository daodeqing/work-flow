import {
  Suspense,
  lazy,
  useCallback,
  useEffect,
  useRef,
  useState,
} from 'react';
import { MotionConfig, motion } from 'motion/react';
import { toast } from 'sonner';
import { WorkFlowNavigationIcon, type NavigationIcon } from './assets/work-flow-navigation';
import { hubApi, isNativeTauriRuntime, resolveHubBaseUrl } from './api/client';
import { intelligenceApi } from './api/intelligence';
import { remoteServersApi } from './api/remoteServers';
import { workflowsApi } from './api/workflows';
import type { PaletteSkillSummary } from './components/CommandPalette';
import { LottieSyncBeacon } from './components/ui/LottieMicro';
import { SPRING_PILL_TRANSITION } from './components/ui/motion';
import { ViewSkeleton } from './components/ui/Skeleton';
import { hasOpenModalLayer } from './components/ui/modalStack';
import { WorkFlowWordmark } from './components/WorkFlowWordmark';
import { useI18n } from './i18n';
import { isOmarchySurface, syncOmarchyThemeFromHub } from './lib/omarchyTheme';
import {
  formatSyncAgo,
  loadSavedTab,
  saveTab,
  type DesktopTab,
} from './lib/uiPrefs';
import {
  createSeqGuard,
  getSwr,
  prefetchViewChunk,
  prefetchViewData,
  setSwr,
  shouldAnimateTransition,
} from './lib/uxRuntime';
import type {
  ProjectDto,
  SkillAuditOverviewDto,
  WatcherStatusDto,
  WorkflowConfig,
} from './types/api';
import { OverviewView } from './views/OverviewView';

const IS_RELAY_TARGET =
  import.meta.env.VITE_TARGET === 'relay' || import.meta.env.MODE === 'relay';

const preloadIdeasView = () => import('./views/IdeasView');
const preloadWorkflowsView = () => import('./views/WorkflowsView');
const preloadSkillAuditView = () => import('./views/SkillAuditView');
const preloadSettingsView = () => import('./views/SettingsView');
const preloadMobileView = () => import('./views/MobileView');
const preloadCommandPalette = () => import('./components/CommandPalette');
const preloadProjectDiscoveryModal = () => import('./components/ProjectDiscoveryModal');
const preloadQuickIdeaModal = () => import('./components/QuickIdeaModal');

const IdeasView = lazy(() =>
  preloadIdeasView().then((m) => ({ default: m.IdeasView })),
);
const WorkflowsView = lazy(() =>
  preloadWorkflowsView().then((m) => ({ default: m.WorkflowsView })),
);
const SkillAuditView = lazy(() =>
  preloadSkillAuditView().then((m) => ({ default: m.SkillAuditView })),
);
const SettingsView = lazy(() =>
  preloadSettingsView().then((m) => ({ default: m.SettingsView })),
);
const MobileView = lazy(() =>
  preloadMobileView().then((m) => ({ default: m.MobileView })),
);
const CommandPalette = lazy(() =>
  preloadCommandPalette().then((m) => ({ default: m.CommandPalette })),
);
const ProjectDiscoveryModal = lazy(() =>
  preloadProjectDiscoveryModal().then((m) => ({
    default: m.ProjectDiscoveryModal,
  })),
);
const QuickIdeaModal = lazy(() =>
  preloadQuickIdeaModal().then((m) => ({ default: m.QuickIdeaModal })),
);

const NAV_ITEMS: {
  id: DesktopTab;
  testId: string;
  zh: string;
  en: string;
  compactZh?: string;
  compactEn?: string;
  shortcut: string;
  icon: NavigationIcon;
}[] = [
  { id: 'overview', testId: 'nav-analytics', zh: '总览', en: 'Overview', shortcut: 'Alt+1', icon: 'overview' },
  { id: 'ideas', testId: 'nav-ideas', zh: '灵感', en: 'Ideas', shortcut: 'Alt+2', icon: 'ideas' },
  { id: 'workflows', testId: 'nav-workflows', zh: '工作流', en: 'Workflows', shortcut: 'Alt+3', icon: 'workflows' },
  {
    id: 'skills',
    testId: 'nav-skills',
    zh: '技能与指令',
    en: 'Skills & Instructions',
    compactZh: '技能',
    compactEn: 'Skills',
    shortcut: 'Alt+4',
    icon: 'skills',
  },
  { id: 'connections', testId: 'nav-settings', zh: '连接', en: 'Connections', shortcut: 'Alt+5', icon: 'connections' },
];

const SWR_PROJECTS_KEY = 'app:projects';
const SSE_DEBOUNCE_MS = 250;
const DOHERTY_SYNC_BADGE_MS = 250;
const BEACON_PULSE_MIN_INTERVAL_MS = 4000;

function isMobilePath(): boolean {
  const p = window.location.pathname;
  return p === '/m' || p.startsWith('/m/');
}

function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  const tag = target.tagName;
  if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return true;
  return target.isContentEditable;
}

export default function App() {
  const { lang, tx } = useI18n();
  const [mobileMode, setMobileMode] = useState(() => IS_RELAY_TARGET || isMobilePath());
  const [tab, setTab] = useState<DesktopTab>(() => loadSavedTab());
  const [animateTabFade, setAnimateTabFade] = useState(true);
  const [headerScrolled, setHeaderScrolled] = useState(false);

  const cachedProjects = getSwr<ProjectDto[]>(SWR_PROJECTS_KEY);
  const [projects, setProjects] = useState<ProjectDto[]>(() => cachedProjects?.data ?? []);
  const [lastUpdatedAt, setLastUpdatedAt] = useState<number | null>(
    () => cachedProjects?.updatedAt ?? null,
  );
  const [initialLoading, setInitialLoading] = useState(
    () => !IS_RELAY_TARGET && !isMobilePath() && !cachedProjects,
  );
  const [syncBadgeVisible, setSyncBadgeVisible] = useState(false);
  const [refreshTick, setRefreshTick] = useState(0);

  const [watcherStatus, setWatcherStatus] = useState<WatcherStatusDto | null>(null);
  const [beaconPulseSeq, setBeaconPulseSeq] = useState(0);

  // Palette data hydrated lazily when palette opens or tabs are prefetched
  const [paletteWorkflows, setPaletteWorkflows] = useState<WorkflowConfig[]>(
    () => getSwr<WorkflowConfig[]>('view:workflows')?.data ?? [],
  );
  const [paletteSkills, setPaletteSkills] = useState<PaletteSkillSummary[]>(() => {
    const cached = getSwr<SkillAuditOverviewDto>('view:skills')?.data;
    return cached?.skills
      ? cached.skills.map((s) => ({ slug: s.slug, name: s.name, description: s.description }))
      : [];
  });

  // Cross-view deep-link intents
  const [selectedProjectId, setSelectedProjectId] = useState<string | null>(null);
  const [initialIdeaProjectId, setInitialIdeaProjectId] = useState<string | null>(null);
  const [initialWorkflowId, setInitialWorkflowId] = useState<string | null>(null);
  const [initialSkillQuery, setInitialSkillQuery] = useState<string | null>(null);

  // Lazy-mounted overlays
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [paletteMounted, setPaletteMounted] = useState(false);
  const [quickIdeaOpen, setQuickIdeaOpen] = useState(false);
  const [quickIdeaMounted, setQuickIdeaMounted] = useState(false);
  const [discoveryOpen, setDiscoveryOpen] = useState(false);
  const [discoveryMounted, setDiscoveryMounted] = useState(false);
  const [discoverySource, setDiscoverySource] = useState<'local' | 'github'>('local');

  const seqGuardRef = useRef(createSeqGuard());
  const sseTimerRef = useRef<number | null>(null);
  const pendingSseRefreshRef = useRef(false);
  const lastBeaconPulseAtRef = useRef(0);

  const showNotice = useCallback((msg: string) => {
    if (/\b(fail|failed|error|invalid|cannot)\b|失败|错误|无效|无法/i.test(msg)) {
      toast.error(msg);
    } else {
      toast.success(msg);
    }
  }, []);

  const activateTab = useCallback((nextTab: DesktopTab) => {
    setAnimateTabFade(shouldAnimateTransition('nav'));
    saveTab(nextTab);
    setTab(nextTab);
  }, []);

  const openPalette = useCallback(() => {
    setPaletteMounted(true);
    setPaletteOpen(true);
    void prefetchViewData('view:workflows', () => workflowsApi.list()).then((wfs) => {
      if (wfs) setPaletteWorkflows(wfs);
    });
    void prefetchViewData('view:skills', () => intelligenceApi.getSkillsAudit()).then((audit) => {
      if (audit?.skills) {
        setPaletteSkills(
          audit.skills.map((s) => ({ slug: s.slug, name: s.name, description: s.description })),
        );
      }
    });
  }, []);

  const openQuickIdea = useCallback(() => {
    setQuickIdeaMounted(true);
    setQuickIdeaOpen(true);
  }, []);

  const openDiscovery = useCallback((source: 'local' | 'github' = 'local') => {
    setDiscoverySource(source);
    setDiscoveryMounted(true);
    setDiscoveryOpen(true);
  }, []);

  const prefetchTab = useCallback((targetTab: DesktopTab) => {
    if (targetTab === 'ideas') {
      void prefetchViewChunk('ideas', preloadIdeasView);
      void prefetchViewData('view:ideas', () => hubApi.listIdeas());
    } else if (targetTab === 'workflows') {
      void prefetchViewChunk('workflows', preloadWorkflowsView);
      void prefetchViewData('view:workflows', () => workflowsApi.list()).then((wfs) => {
        if (wfs) setPaletteWorkflows(wfs);
      });
    } else if (targetTab === 'skills') {
      void prefetchViewChunk('skills', preloadSkillAuditView);
      void prefetchViewData('view:skills', () => intelligenceApi.getSkillsAudit()).then((audit) => {
        if (audit?.skills) {
          setPaletteSkills(
            audit.skills.map((s) => ({ slug: s.slug, name: s.name, description: s.description })),
          );
        }
      });
    } else if (targetTab === 'connections') {
      void prefetchViewChunk('connections', preloadSettingsView);
      void prefetchViewData('view:github-status', () => hubApi.getGitHubStatus());
      void prefetchViewData('view:remote-servers', () => remoteServersApi.listServers());
    }
  }, []);

  const refreshProjects = useCallback(
    async (_opts?: { force?: boolean }) => {
      if (IS_RELAY_TARGET || mobileMode) return;
      const seq = seqGuardRef.current.next();
      let badgeTimer: number | null = window.setTimeout(() => {
        if (seqGuardRef.current.isLatest(seq)) {
          setSyncBadgeVisible(true);
        }
      }, DOHERTY_SYNC_BADGE_MS);

      try {
        const [pList, watcher] = await Promise.all([
          hubApi.listProjects(),
          hubApi.getWatcherStatus().catch(() => null),
        ]);
        if (!seqGuardRef.current.isLatest(seq)) return;
        const ts = setSwr(SWR_PROJECTS_KEY, pList);
        setProjects(pList);
        setLastUpdatedAt(ts);
        if (watcher) setWatcherStatus(watcher);
      } catch {
        // Keep cached view clean without console noise
      } finally {
        if (badgeTimer !== null) {
          window.clearTimeout(badgeTimer);
          badgeTimer = null;
        }
        if (seqGuardRef.current.isLatest(seq)) {
          setSyncBadgeVisible(false);
          setInitialLoading(false);
        }
      }
    },
    [mobileMode],
  );

  const handleProjectsMutated = useCallback((nextProjects: ProjectDto[]) => {
    const ts = setSwr(SWR_PROJECTS_KEY, nextProjects);
    setProjects(nextProjects);
    setLastUpdatedAt(ts);
  }, []);

  const scheduleSseRefresh = useCallback(() => {
    if (document.hidden) {
      pendingSseRefreshRef.current = true;
      if (sseTimerRef.current !== null) {
        window.clearTimeout(sseTimerRef.current);
        sseTimerRef.current = null;
      }
      return;
    }
    if (sseTimerRef.current !== null) {
      window.clearTimeout(sseTimerRef.current);
    }
    sseTimerRef.current = window.setTimeout(() => {
      sseTimerRef.current = null;
      if (document.hidden) {
        pendingSseRefreshRef.current = true;
        return;
      }
      setRefreshTick((prev) => prev + 1);
      void refreshProjects();
    }, SSE_DEBOUNCE_MS);
  }, [refreshProjects]);

  // Initial load on mount
  useEffect(() => {
    if (IS_RELAY_TARGET || mobileMode) return;
    void refreshProjects();
  }, [mobileMode, refreshProjects]);

  // Passive scroll listener for crisp sticky header elevation
  useEffect(() => {
    if (IS_RELAY_TARGET || mobileMode) {
      setHeaderScrolled(false);
      return;
    }
    const onScroll = () => {
      const next = window.scrollY > 8;
      setHeaderScrolled((prev) => (prev === next ? prev : next));
    };
    onScroll();
    window.addEventListener('scroll', onScroll, { passive: true });
    return () => window.removeEventListener('scroll', onScroll);
  }, [mobileMode]);

  // Pause SSE refreshes while hidden; coalesce into one refresh on resume
  useEffect(() => {
    if (IS_RELAY_TARGET || mobileMode) return;
    const onVisibilityChange = () => {
      if (document.hidden) {
        if (sseTimerRef.current !== null) {
          window.clearTimeout(sseTimerRef.current);
          sseTimerRef.current = null;
          pendingSseRefreshRef.current = true;
        }
        return;
      }
      if (pendingSseRefreshRef.current) {
        pendingSseRefreshRef.current = false;
        setRefreshTick((prev) => prev + 1);
        void refreshProjects();
      }
    };
    document.addEventListener('visibilitychange', onVisibilityChange);
    return () => document.removeEventListener('visibilitychange', onVisibilityChange);
  }, [mobileMode, refreshProjects]);

  // Mobile route popstate listener
  useEffect(() => {
    if (IS_RELAY_TARGET) return;
    const onPopState = () => setMobileMode(isMobilePath());
    window.addEventListener('popstate', onPopState);
    return () => window.removeEventListener('popstate', onPopState);
  }, []);

  // Debounced (250ms) SSE listener incrementing refreshTick (never clobbering child drafts)
  useEffect(() => {
    if (IS_RELAY_TARGET || mobileMode || typeof EventSource === 'undefined') return;
    let closed = false;
    let es: EventSource | null = null;

    void resolveHubBaseUrl().then((baseUrl) => {
      if (closed) return;
      if (isOmarchySurface()) {
        void syncOmarchyThemeFromHub(baseUrl);
      }
      const eventsUrl = baseUrl ? `${baseUrl}/api/v1/events` : '/api/v1/events';
      es = new EventSource(eventsUrl);
      es.addEventListener('theme_changed', () => {
        if (isOmarchySurface()) {
          void syncOmarchyThemeFromHub(baseUrl);
        }
      });
      const onStateEvent = () => scheduleSseRefresh();
      for (const evt of [
        'state_changed',
        'idea_created',
        'project_updated',
        'project_deleted',
        'handoff_created',
        'workflow_updated',
        'sync_completed',
      ]) {
        es.addEventListener(evt, onStateEvent);
      }
      es.addEventListener('watcher_synced', (ev: MessageEvent) => {
        try {
          const parsed = JSON.parse(ev.data) as {
            data?: {
              indexed_files?: number;
              updated_projects?: number;
              unimported_projects_count?: number;
              synced_at?: string;
            };
          };
          const d = parsed?.data;
          if (!d) return;
          const hasUpdates = (d.updated_projects ?? 0) > 0 || (d.indexed_files ?? 0) > 0;
          if (document.hidden) {
            if (hasUpdates || d.synced_at) pendingSseRefreshRef.current = true;
            return;
          }
          const now = Date.now();
          if (hasUpdates && now - lastBeaconPulseAtRef.current >= BEACON_PULSE_MIN_INTERVAL_MS) {
            lastBeaconPulseAtRef.current = now;
            setBeaconPulseSeq((prev) => prev + 1);
          }
          setWatcherStatus((prev) =>
            prev
              ? {
                  ...prev,
                  last_sync_at: d.synced_at ?? prev.last_sync_at,
                  last_indexed_files: d.indexed_files ?? prev.last_indexed_files,
                  unimported_projects_count:
                    d.unimported_projects_count ?? prev.unimported_projects_count,
                }
              : prev,
          );
          if (hasUpdates) scheduleSseRefresh();
        } catch {
          // ignore malformed SSE payload
        }
      });
      es.addEventListener('session_indexed', (ev: MessageEvent) => {
        let indexedFiles: number | null = null;
        try {
          const parsed = JSON.parse(ev.data) as { data?: { indexed_files?: number } };
          if (typeof parsed?.data?.indexed_files === 'number') {
            indexedFiles = parsed.data.indexed_files;
          }
        } catch {
          // ignore
        }
        if (indexedFiles === null || indexedFiles > 0) {
          scheduleSseRefresh();
        }
      });
    });

    return () => {
      closed = true;
      es?.close();
      if (sseTimerRef.current !== null) {
        window.clearTimeout(sseTimerRef.current);
        sseTimerRef.current = null;
      }
    };
  }, [mobileMode, scheduleSseRefresh]);

  // Tauri tray actions
  useEffect(() => {
    if (IS_RELAY_TARGET || mobileMode || !isNativeTauriRuntime()) return;
    let dispose: (() => void) | null = null;
    let cancelled = false;
    void import('@tauri-apps/api/event')
      .then(({ listen }) =>
        listen<string>('wp-tray-action', (event) => {
          const action = event.payload;
          if (action === 'mini_hud') {
            openPalette();
          } else if (action === 'quick_idea') {
            openQuickIdea();
          }
        }),
      )
      .then((unlisten) => {
        if (cancelled) {
          unlisten();
        } else {
          dispose = unlisten;
        }
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
      dispose?.();
    };
  }, [mobileMode, openPalette, openQuickIdea]);

  // Global keyboard shortcuts: Ctrl+K, Ctrl+I, Alt+1..5
  useEffect(() => {
    if (IS_RELAY_TARGET || mobileMode) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        if (paletteOpen) {
          setPaletteOpen(false);
          return;
        }
        if (quickIdeaOpen || discoveryOpen || hasOpenModalLayer()) return;
        openPalette();
        return;
      }

      if (
        (e.ctrlKey || e.metaKey) &&
        !e.shiftKey &&
        !e.altKey &&
        !e.isComposing &&
        e.key.toLowerCase() === 'i'
      ) {
        if (paletteOpen) {
          e.preventDefault();
          setPaletteOpen(false);
          openQuickIdea();
          return;
        }
        if (quickIdeaOpen) {
          e.preventDefault();
          setQuickIdeaOpen(false);
          return;
        }
        if (isEditableTarget(e.target)) return;
        e.preventDefault();
        if (discoveryOpen || hasOpenModalLayer()) return;
        openQuickIdea();
        return;
      }

      if (e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey && !e.isComposing) {
        if (isEditableTarget(e.target) || hasOpenModalLayer()) return;
        const idx = Number(e.key) - 1;
        if (idx >= 0 && idx < NAV_ITEMS.length) {
          e.preventDefault();
          activateTab(NAV_ITEMS[idx].id);
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [
    activateTab,
    discoveryOpen,
    mobileMode,
    openPalette,
    openQuickIdea,
    paletteOpen,
    quickIdeaOpen,
  ]);

  const triggerManualSync = useCallback(async () => {
    try {
      const next = await hubApi.triggerAutoSync();
      setWatcherStatus(next);
      setBeaconPulseSeq((prev) => prev + 1);
      showNotice(
        tx(
          `同步完成（${next.last_indexed_files} 条更新）`,
          `Synced (${next.last_indexed_files} updated)`,
        ),
      );
      void refreshProjects({ force: true });
    } catch (err) {
      showNotice(err instanceof Error ? err.message : tx('同步失败', 'Sync failed'));
    }
  }, [refreshProjects, showNotice, tx]);

  if (mobileMode) {
    return (
      <MotionConfig reducedMotion="user">
        <Suspense
          fallback={
            <div className="min-h-screen bg-[#F7F8FA] p-4">
              <ViewSkeleton
                variant="mobile"
                label={tx('正在加载移动端视图…', 'Loading Mobile View...')}
              />
            </div>
          }
        >
          <MobileView
            onGoDesktop={
              IS_RELAY_TARGET
                ? undefined
                : () => {
                    window.history.pushState({}, '', '/');
                    setMobileMode(false);
                  }
            }
          />
        </Suspense>
      </MotionConfig>
    );
  }

  const unimportedCount = watcherStatus?.unimported_projects_count ?? 0;
  const watcherPaused = Boolean(watcherStatus?.paused || watcherStatus?.enabled === false);
  const beaconStatus: 'live' | 'new' | 'paused' =
    unimportedCount > 0 ? 'new' : watcherPaused ? 'paused' : 'live';
  const ambientLabel =
    unimportedCount > 0
      ? tx(`发现 ${unimportedCount} 个新项目`, `${unimportedCount} new`)
      : watcherPaused
        ? tx('监听暂停', 'Paused')
        : tx('实时监听', 'Live');
  const ambientTitle = [
    formatSyncAgo(watcherStatus?.last_sync_at, lang),
    watcherStatus?.watched_dirs?.length
      ? tx(
          `监听 ${watcherStatus.watched_dirs.length} 个本地目录`,
          `Watching ${watcherStatus.watched_dirs.length} local dirs`,
        )
      : '',
    tx(
      '仅在本机扫描 AI 会话以发现项目，不上传数据 · 点击查看/导入',
      'Scans local AI sessions only; nothing uploaded · Click to discover projects',
    ),
  ]
    .filter(Boolean)
    .join(' · ');

  return (
    <MotionConfig reducedMotion="user">
      <div className="workbench-canvas min-h-screen text-[#0F172A]">
        <header className="wf-masthead" data-scrolled={headerScrolled}>
          <div className="wf-masthead-inner">
            <WorkFlowWordmark />

            <nav aria-label={tx('主导航', 'Navigation')} className="wf-primary-nav">
              {NAV_ITEMS.map(({ id, testId, zh, en, compactZh, compactEn, shortcut, icon }) => (
                <button
                  key={id}
                  type="button"
                  data-testid={testId}
                  aria-current={tab === id ? 'page' : undefined}
                  title={`${tx(zh, en)} (${shortcut})`}
                  aria-label={tx(zh, en)}
                  onMouseEnter={() => prefetchTab(id)}
                  onFocus={() => prefetchTab(id)}
                  onClick={() => activateTab(id)}
                  className="wf-nav-tab"
                >
                  <WorkFlowNavigationIcon name={icon} />
                  <span className="wf-nav-label" aria-hidden="true">
                    {tx(zh, en)}
                  </span>
                  <span className="wf-nav-compact-label" aria-hidden="true">
                    {compactZh && compactEn ? tx(compactZh, compactEn) : tx(zh, en)}
                  </span>
                  {tab === id && (
                    <motion.span
                      layoutId="wf-active-nav-pill"
                      transition={SPRING_PILL_TRANSITION}
                      className="wf-nav-tab-indicator"
                      aria-hidden="true"
                    />
                  )}
                </button>
              ))}
            </nav>

            <div className="wf-masthead-actions">
              <button
                type="button"
                data-testid="header-discover-projects"
                onMouseEnter={() => {
                  void prefetchViewChunk('discovery', preloadProjectDiscoveryModal);
                  setBeaconPulseSeq((prev) => prev + 1);
                }}
                onFocus={() => void prefetchViewChunk('discovery', preloadProjectDiscoveryModal)}
                onClick={() => openDiscovery('local')}
                aria-label={tx('发现本地项目', 'Discover local projects')}
                title={ambientTitle}
                data-attention={unimportedCount > 0}
                className="wf-masthead-action wf-masthead-action--discover"
              >
                <LottieSyncBeacon status={beaconStatus} pulseTrigger={beaconPulseSeq} size={16} />
                <span className="wf-masthead-action-label tabular-nums">{ambientLabel}</span>
              </button>

              <button
                type="button"
                data-testid="topbar-quick-idea"
                onMouseEnter={() => void prefetchViewChunk('quick-idea', preloadQuickIdeaModal)}
                onFocus={() => void prefetchViewChunk('quick-idea', preloadQuickIdeaModal)}
                onClick={() => {
                  setPaletteOpen(false);
                  openQuickIdea();
                }}
                aria-label={tx('记灵感', 'Capture Idea')}
                title={tx('记灵感 (Ctrl+I)', 'Capture Idea (Ctrl+I)')}
                className="wf-masthead-action wf-masthead-action--capture"
              >
                <WorkFlowNavigationIcon name="capture" />
                <span className="wf-masthead-action-label">{tx('记灵感', 'Capture Idea')}</span>
              </button>

              <button
                type="button"
                onMouseEnter={() => void prefetchViewChunk('palette', preloadCommandPalette)}
                onFocus={() => void prefetchViewChunk('palette', preloadCommandPalette)}
                onClick={openPalette}
                aria-label={tx('打开命令面板', 'Open command palette')}
                title={tx('打开命令面板 (Ctrl+K)', 'Open command palette (Ctrl+K)')}
                className="wf-masthead-action"
              >
                <WorkFlowNavigationIcon name="search" />
                <kbd aria-hidden="true" className="wf-masthead-shortcut">
                  Ctrl+K
                </kbd>
              </button>
            </div>
          </div>
        </header>

        <main className="mx-auto max-w-[1680px] px-4 py-6 sm:px-8 sm:py-7">
          <div key={tab} className={animateTabFade ? 'tab-fade' : undefined}>
            {tab === 'overview' && (
              <OverviewView
                projects={projects}
                loading={initialLoading}
                refreshing={syncBadgeVisible}
                lastUpdatedAt={lastUpdatedAt}
                onRefresh={refreshProjects}
                onProjectsMutated={handleProjectsMutated}
                onOpenIdeas={(projectId) => {
                  setInitialIdeaProjectId(projectId ?? null);
                  activateTab('ideas');
                }}
                onOpenDiscovery={() => openDiscovery('local')}
                onOpenConnections={() => activateTab('connections')}
                selectedProjectId={selectedProjectId}
                onClearSelectedProject={() => setSelectedProjectId(null)}
              />
            )}

            {tab === 'ideas' && (
              <Suspense
                fallback={
                  <ViewSkeleton variant="ideas" label={tx('正在加载灵感…', 'Loading Ideas...')} />
                }
              >
                <IdeasView
                  projects={projects}
                  onRefreshProjects={() => void refreshProjects({ force: true })}
                  initialProjectId={initialIdeaProjectId}
                  onClearInitialProject={() => setInitialIdeaProjectId(null)}
                />
              </Suspense>
            )}

            {tab === 'workflows' && (
              <Suspense
                fallback={
                  <ViewSkeleton
                    variant="workflows"
                    label={tx('正在加载工作流…', 'Loading Workflows...')}
                  />
                }
              >
                <WorkflowsView
                  projects={projects}
                  initialWorkflowId={initialWorkflowId}
                  onClearInitialWorkflow={() => setInitialWorkflowId(null)}
                  refreshTick={refreshTick}
                />
              </Suspense>
            )}

            {tab === 'skills' && (
              <Suspense
                fallback={
                  <ViewSkeleton
                    variant="skills"
                    label={tx('正在加载技能与指令…', 'Loading Skills & Instructions...')}
                  />
                }
              >
                <SkillAuditView
                  initialQuery={initialSkillQuery}
                  onClearInitialQuery={() => setInitialSkillQuery(null)}
                  refreshTick={refreshTick}
                />
              </Suspense>
            )}

            {tab === 'connections' && (
              <Suspense
                fallback={
                  <ViewSkeleton
                    variant="connections"
                    label={tx('正在加载连接…', 'Loading Connections...')}
                  />
                }
              >
                <SettingsView
                  projects={projects}
                  onRefreshProjects={() => void refreshProjects({ force: true })}
                  onOpenGitHubImport={() => openDiscovery('github')}
                />
              </Suspense>
            )}
          </div>
        </main>

        {paletteMounted && (
          <Suspense fallback={null}>
            <CommandPalette
              open={paletteOpen}
              onClose={() => setPaletteOpen(false)}
              projects={projects}
              workflows={paletteWorkflows}
              skills={paletteSkills}
              onNavigate={activateTab}
              onSelectProject={(p) => {
                setSelectedProjectId(p.id);
                activateTab('overview');
              }}
              onSelectWorkflow={(wfId) => {
                setInitialWorkflowId(wfId);
                activateTab('workflows');
              }}
              onSelectSkill={(q) => {
                setInitialSkillQuery(q);
                activateTab('skills');
              }}
              onOpenDiscovery={openDiscovery}
              onOpenQuickIdea={() => {
                setPaletteOpen(false);
                openQuickIdea();
              }}
            />
          </Suspense>
        )}

        {quickIdeaMounted && (
          <Suspense fallback={null}>
            <QuickIdeaModal
              open={quickIdeaOpen}
              projects={projects}
              defaultProjectId={selectedProjectId ?? undefined}
              onClose={() => setQuickIdeaOpen(false)}
              onCreated={() => {
                setRefreshTick((prev) => prev + 1);
                void refreshProjects();
              }}
            />
          </Suspense>
        )}

        {discoveryMounted && (
          <Suspense fallback={null}>
            <ProjectDiscoveryModal
              open={discoveryOpen}
              initialSource={discoverySource}
              trackedProjects={projects}
              watcherStatus={watcherStatus}
              onSyncNow={triggerManualSync}
              onOpenConnections={() => activateTab('connections')}
              onClose={() => setDiscoveryOpen(false)}
              onImported={() => void refreshProjects({ force: true })}
              onNotice={showNotice}
            />
          </Suspense>
        )}
      </div>
    </MotionConfig>
  );
}
