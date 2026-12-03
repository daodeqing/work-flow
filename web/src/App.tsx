import {
  Suspense,
  lazy,
  useCallback,
  useEffect,
  useRef,
  useState,
  type ComponentType,
} from 'react';
import { WorkFlowNavigationIcon, type NavigationIcon } from './assets/work-flow-navigation';
import { MotionConfig } from 'motion/react';
import { toast } from 'sonner';
import { hubApi, isNativeTauriRuntime, resolveHubBaseUrl } from './api/client';
import type { DesktopTab } from './components/CommandPalette';
import { LottieSyncBeacon } from './components/ui/LottieMicro';
import { ViewSkeleton } from './components/ui/Skeleton';
import { hasOpenModalLayer } from './components/ui/modalStack';
import { WorkFlowWordmark } from './components/WorkFlowWordmark';
import type {
  EcpaDeepLinkPage,
  EcpaNavigationIntent,
  EcpaWorkspaceProps,
} from './ecpa/EcpaWorkspace';
import { useI18n } from './i18n';
import {
  formatSyncAgo,
  isSoundNotifyEnabled,
  loadSavedTab,
  saveTab,
} from './lib/uiPrefs';
import type {
  GlobalAnalyticsDto,
  GlobalShippedPulseDto,
  IdeaDto,
  InstructionsOverviewResponse,
  PrimaryClient,
  ProjectDto,
  SessionReplyDetectedPayload,
  SkillWorkbenchResponse,
  WatcherStatusDto,
} from './types/api';
import { OverviewView } from './views/OverviewView';
import { AdvisorView, type AdvisorSubTab } from './views/AdvisorView';
import type { SyncNavigationIntent } from './views/SyncView';

const IS_RELAY_TARGET =
  import.meta.env.VITE_TARGET === 'relay' || import.meta.env.MODE === 'relay';

const preloadBoardView = () => import('./views/BoardView');
const preloadIdeasView = () => import('./views/IdeasView');
const preloadAdvisorDrawer = () => import('./components/AdvisorDrawer');
const preloadMobileView = () => import('./views/MobileView');
const preloadSettingsView = () => import('./views/SettingsView');
const preloadSyncView = () => import('./views/SyncView');
const preloadCommandPalette = () => import('./components/CommandPalette');
const preloadProjectDiscoveryModal = () => import('./components/ProjectDiscoveryModal');
const preloadQuickIdeaModal = () => import('./components/QuickIdeaModal');
const preloadEcpaWorkspace = (): Promise<{ default: ComponentType<EcpaWorkspaceProps> }> =>
  IS_RELAY_TARGET
    ? Promise.resolve({ default: () => null })
    : import('./ecpa/EcpaWorkspace').then((m) => ({ default: m.EcpaWorkspace }));

const BoardView = lazy(() =>
  preloadBoardView().then((m) => ({ default: m.BoardView })),
);
const IdeasView = lazy(() =>
  preloadIdeasView().then((m) => ({ default: m.IdeasView })),
);
const AdvisorDrawer = lazy(() =>
  preloadAdvisorDrawer().then((m) => ({ default: m.AdvisorDrawer })),
);
const MobileView = lazy(() =>
  preloadMobileView().then((m) => ({ default: m.MobileView })),
);
const SettingsView = lazy(() =>
  preloadSettingsView().then((m) => ({ default: m.SettingsView })),
);
const SyncView = lazy(() =>
  preloadSyncView().then((m) => ({ default: m.SyncView })),
);
const EcpaWorkspace = lazy<ComponentType<EcpaWorkspaceProps>>(preloadEcpaWorkspace);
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
  titleZh?: string;
  titleEn?: string;
  icon: NavigationIcon;
}[] = [
  { id: 'analytics', testId: 'nav-analytics', zh: '总览', en: 'Overview', icon: 'overview' },
  { id: 'board', testId: 'nav-board', zh: '项目', en: 'Projects', icon: 'projects' },
  { id: 'ideas', testId: 'nav-ideas', zh: '灵感', en: 'Ideas', icon: 'ideas' },
  { id: 'advisor', testId: 'nav-advisor', zh: 'AI 参谋', en: 'Advisor', icon: 'advisor' },
  {
    id: 'ecpa',
    testId: 'nav-ecpa',
    zh: 'AI 模型代理',
    en: 'AI Proxy',
    titleZh: '管理大模型接口、用量统计与统一调度',
    titleEn: 'Manage model APIs, usage stats & routing',
    icon: 'proxy',
  },
  { id: 'settings', testId: 'nav-settings', zh: '设置', en: 'Settings', icon: 'settings' },
];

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

const SSE_CORE_DEBOUNCE_MS = 1200;
const SSE_INDEX_DEBOUNCE_MS = 1500;
const BEACON_PULSE_MIN_INTERVAL_MS = 4000;

export default function App() {
  const { lang, setLang, tx } = useI18n();
  const [mobileMode, setMobileMode] = useState(() => IS_RELAY_TARGET || isMobilePath());
  const [tab, setTab] = useState<DesktopTab>(() => loadSavedTab(IS_RELAY_TARGET));
  const [initialLoading, setInitialLoading] = useState(
    () => !IS_RELAY_TARGET && !isMobilePath(),
  );
  const [headerScrolled, setHeaderScrolled] = useState(false);
  const [ecpaEverOpened, setEcpaEverOpened] = useState(
    () => !IS_RELAY_TARGET && loadSavedTab(IS_RELAY_TARGET) === 'ecpa',
  );
  const [ecpaIntent, setEcpaIntent] = useState<EcpaNavigationIntent | null>(null);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [paletteMounted, setPaletteMounted] = useState(false);
  const [quickIdeaOpen, setQuickIdeaOpen] = useState(false);
  const [quickIdeaMounted, setQuickIdeaMounted] = useState(false);
  const [discoveryOpen, setDiscoveryOpen] = useState(false);
  const [discoveryMounted, setDiscoveryMounted] = useState(false);
  const [advisorDrawerOpen, setAdvisorDrawerOpen] = useState(false);
  const [advisorDrawerMounted, setAdvisorDrawerMounted] = useState(false);
  const [advisorDrawerProject, setAdvisorDrawerProject] = useState<ProjectDto | null>(null);
  const [beaconPulseSeq, setBeaconPulseSeq] = useState(0);

  // App-level lazy caches
  const [projects, setProjects] = useState<ProjectDto[]>([]);
  const [ideas, setIdeas] = useState<IdeaDto[]>([]);
  const [analytics, setAnalytics] = useState<GlobalAnalyticsDto | null>(null);
  const [shippedPulse, setShippedPulse] = useState<GlobalShippedPulseDto | null>(null);
  const [watcherStatus, setWatcherStatus] = useState<WatcherStatusDto | null>(null);
  const [skillsWorkbench, setSkillsWorkbench] = useState<SkillWorkbenchResponse | null>(
    null,
  );
  const [instructionsOverview, setInstructionsOverview] =
    useState<InstructionsOverviewResponse | null>(null);

  const [selectedProject, setSelectedProject] = useState<ProjectDto | null>(null);
  const [syncIntent, setSyncIntent] = useState<SyncNavigationIntent | null>(null);
  const [advisorSubTabIntent, setAdvisorSubTabIntent] = useState<AdvisorSubTab | null>(null);
  const ideasLoadedRef = useRef(false);
  const skillsLoadedRef = useRef(false);
  const initialLoadDoneRef = useRef(false);
  const sseRefreshTimerRef = useRef<number | null>(null);
  const sseSkillsRefreshRef = useRef(false);
  const pendingRefreshRef = useRef(false);
  const refreshInFlightRef = useRef(false);
  const queuedRefreshAfterFlightRef = useRef(false);
  const lastBeaconPulseAtRef = useRef(0);

  const openPalette = useCallback(() => {
    setPaletteMounted(true);
    setPaletteOpen(true);
  }, []);

  const openQuickIdea = useCallback(() => {
    setQuickIdeaMounted(true);
    setQuickIdeaOpen(true);
  }, []);

  const openDiscovery = useCallback(() => {
    setDiscoveryMounted(true);
    setDiscoveryOpen(true);
  }, []);

  const openAdvisorDrawer = useCallback((project?: ProjectDto | null) => {
    setAdvisorDrawerProject(project ?? null);
    void preloadAdvisorDrawer().then(() => {
      setAdvisorDrawerMounted(true);
      setAdvisorDrawerOpen(true);
    });
  }, []);

  const activateTab = useCallback((nextTab: DesktopTab) => {
    if (nextTab === 'ecpa' && !IS_RELAY_TARGET) {
      setEcpaEverOpened(true);
    }
    saveTab(nextTab);
    setTab(nextTab);
  }, []);

  const preloadTabChunk = useCallback((targetTab: DesktopTab) => {
    if (targetTab === 'board') {
      void preloadBoardView();
    } else if (targetTab === 'ideas') {
      void preloadIdeasView();
    } else if (targetTab === 'settings') {
      void preloadSettingsView();
    } else if (targetTab === 'ecpa' && !IS_RELAY_TARGET) {
      void preloadEcpaWorkspace();
      void preloadSyncView();
    }
  }, []);

  const showNotice = useCallback((msg: string) => {
    if (/\b(fail|failed|error|invalid|cannot)\b|失败|错误|无效|无法/i.test(msg)) {
      toast.error(msg);
    } else {
      toast.success(msg);
    }
  }, []);

  const refreshSkillsAndInstructions = useCallback(async () => {
    if (IS_RELAY_TARGET || mobileMode) return;
    skillsLoadedRef.current = true;
    const [wb, ins] = await Promise.all([
      hubApi.getSkillsWorkbench().catch(() => null),
      hubApi.getInstructions().catch(() => null),
    ]);
    if (wb) setSkillsWorkbench(wb);
    if (ins) setInstructionsOverview(ins);
  }, [mobileMode]);

  const handleSyncDataUpdated = useCallback(
    (wb: SkillWorkbenchResponse, ins: InstructionsOverviewResponse) => {
      skillsLoadedRef.current = true;
      setSkillsWorkbench(wb);
      setInstructionsOverview(ins);
    },
    [],
  );

  const refreshIdeas = useCallback(async () => {
    if (IS_RELAY_TARGET || mobileMode) return;
    ideasLoadedRef.current = true;
    try {
      const iList = await hubApi.listIdeas();
      setIdeas(iList);
    } catch {
      // keep UI clean without console errors
    }
  }, [mobileMode]);

  const refreshAll = useCallback(
    async (opts?: { force?: boolean }) => {
      if (IS_RELAY_TARGET || mobileMode) return;
      if (refreshInFlightRef.current && !opts?.force) {
        queuedRefreshAfterFlightRef.current = true;
        return;
      }
      refreshInFlightRef.current = true;
      try {
        const [pList, gAnalytics, pulse, watcher, iList] = await Promise.all([
          hubApi.listProjects(),
          hubApi.getGlobalAnalytics(),
          hubApi
            .getRecentAchievements({
              days: 14,
              limit: 18,
              refresh: Boolean(opts?.force),
            })
            .catch(() => null),
          hubApi.getWatcherStatus().catch(() => null),
          ideasLoadedRef.current ? hubApi.listIdeas() : Promise.resolve(null),
        ]);
        setProjects(pList);
        setAnalytics(gAnalytics);
        if (pulse) setShippedPulse(pulse);
        if (watcher) setWatcherStatus(watcher);
        if (iList) setIdeas(iList);
        setSelectedProject((prev) => {
          if (!prev) return null;
          return pList.find((p) => p.id === prev.id) ?? null;
        });
      } catch {
        // keep UI clean without console errors
      } finally {
        refreshInFlightRef.current = false;
        if (!initialLoadDoneRef.current) {
          initialLoadDoneRef.current = true;
          setInitialLoading(false);
        }
        if (queuedRefreshAfterFlightRef.current) {
          queuedRefreshAfterFlightRef.current = false;
          if (document.hidden) {
            pendingRefreshRef.current = true;
          } else {
            void refreshAll();
          }
        }
      }
    },
    [mobileMode],
  );

  const flushCoalescedRefresh = useCallback(() => {
    const doSkills = sseSkillsRefreshRef.current;
    sseSkillsRefreshRef.current = false;
    pendingRefreshRef.current = false;
    if (doSkills && skillsLoadedRef.current) {
      void refreshSkillsAndInstructions();
    }
    void refreshAll();
  }, [refreshAll, refreshSkillsAndInstructions]);

  const scheduleSseRefresh = useCallback(
    (includeSkills = false, debounceMs = SSE_CORE_DEBOUNCE_MS) => {
      if (includeSkills) {
        sseSkillsRefreshRef.current = true;
      }
      if (document.hidden) {
        pendingRefreshRef.current = true;
        if (sseRefreshTimerRef.current !== null) {
          window.clearTimeout(sseRefreshTimerRef.current);
          sseRefreshTimerRef.current = null;
        }
        return;
      }
      if (sseRefreshTimerRef.current !== null) {
        window.clearTimeout(sseRefreshTimerRef.current);
      }
      const delay = Math.max(SSE_CORE_DEBOUNCE_MS, debounceMs);
      sseRefreshTimerRef.current = window.setTimeout(() => {
        sseRefreshTimerRef.current = null;
        if (document.hidden) {
          pendingRefreshRef.current = true;
          return;
        }
        flushCoalescedRefresh();
      }, delay);
    },
    [flushCoalescedRefresh],
  );

  // Fetch only what initial OverviewView requires on startup; defer inactive views/tabs
  useEffect(() => {
    if (IS_RELAY_TARGET || mobileMode) return;
    if (!initialLoadDoneRef.current) {
      setInitialLoading(true);
    }
    void refreshAll();
  }, [mobileMode, refreshAll]);

  // Passive scroll listener for crisp sticky header bottom elevation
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

  // Preload Work Flow lazy tabs & modal JS chunks on idle (do NOT eagerly mount closed modals)
  useEffect(() => {
    if (IS_RELAY_TARGET || mobileMode) return;
    const timer = window.setTimeout(() => {
      if (document.hidden) return;
      void preloadBoardView();
      void preloadIdeasView();
      void preloadSettingsView();
      void preloadSyncView();
      void preloadCommandPalette();
      void preloadProjectDiscoveryModal();
      void preloadQuickIdeaModal();
    }, 900);
    return () => {
      window.clearTimeout(timer);
    };
  }, [mobileMode]);

  // Pause SSE-driven UI refreshes while hidden/minimized and coalesce into ONE refresh on resume
  useEffect(() => {
    if (IS_RELAY_TARGET || mobileMode) return;
    const onVisibilityChange = () => {
      if (document.hidden) {
        if (sseRefreshTimerRef.current !== null) {
          window.clearTimeout(sseRefreshTimerRef.current);
          sseRefreshTimerRef.current = null;
          pendingRefreshRef.current = true;
        }
        return;
      }
      if (pendingRefreshRef.current) {
        flushCoalescedRefresh();
      }
    };
    document.addEventListener('visibilitychange', onVisibilityChange);
    return () => {
      document.removeEventListener('visibilitychange', onVisibilityChange);
    };
  }, [flushCoalescedRefresh, mobileMode]);

  // Lazy-load view-specific datasets when user actually opens those tabs/modals
  useEffect(() => {
    if (IS_RELAY_TARGET || mobileMode) return;
    if ((tab === 'ideas' || tab === 'board') && !ideasLoadedRef.current) {
      void refreshIdeas();
    }
    if ((tab === 'ecpa' || paletteOpen) && !skillsLoadedRef.current) {
      void refreshSkillsAndInstructions();
    }
  }, [mobileMode, paletteOpen, refreshIdeas, refreshSkillsAndInstructions, tab]);

  useEffect(() => {
    if (IS_RELAY_TARGET) return;
    const onPopState = () => setMobileMode(isMobilePath());
    window.addEventListener('popstate', onPopState);
    return () => window.removeEventListener('popstate', onPopState);
  }, []);

  useEffect(() => {
    if (IS_RELAY_TARGET || mobileMode) return;
    let closed = false;
    let es: EventSource | null = null;

    void resolveHubBaseUrl().then((baseUrl) => {
      if (closed) return;
      const eventsUrl = baseUrl ? `${baseUrl}/api/v1/events` : '/api/v1/events';
      es = new EventSource(eventsUrl);
      const onCoreChange = () => scheduleSseRefresh(false, SSE_CORE_DEBOUNCE_MS);
      const onSyncChange = () => scheduleSseRefresh(true, SSE_CORE_DEBOUNCE_MS);
      for (const evt of ['idea_created', 'project_updated', 'project_deleted', 'handoff_created']) {
        es.addEventListener(evt, onCoreChange);
      }
      es.addEventListener('sync_completed', onSyncChange);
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
          if (d) {
            const hasUpdates = (d.updated_projects ?? 0) > 0 || (d.indexed_files ?? 0) > 0;
            if (document.hidden) {
              if (hasUpdates || d.synced_at) {
                pendingRefreshRef.current = true;
              }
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
            if (hasUpdates) {
              scheduleSseRefresh(false, SSE_INDEX_DEBOUNCE_MS);
            }
          }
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
          // ignore malformed SSE payload
        }

        if (indexedFiles === null || indexedFiles > 0) {
          scheduleSseRefresh(false, SSE_INDEX_DEBOUNCE_MS);
        }
      });
      es.addEventListener('session_reply_detected', (ev: MessageEvent) => {
        try {
          const parsed = JSON.parse(ev.data) as { data?: SessionReplyDetectedPayload };
          const d = parsed?.data;
          if (!d) return;
          const label = d.project_name
            ? `${d.client.toUpperCase()} · ${d.project_name}`
            : `${d.client.toUpperCase()} · ${d.session_title}`;
          toast.info(tx(`新会话有回复：${label}`, `New session reply: ${label}`));
          if (isSoundNotifyEnabled() && typeof AudioContext !== 'undefined') {
            try {
              const ctx = new AudioContext();
              let closedAudio = false;
              const closeAudio = () => {
                if (closedAudio) return;
                closedAudio = true;
                window.clearTimeout(fallbackTimer);
                void ctx.close().catch(() => undefined);
              };
              const fallbackTimer = window.setTimeout(closeAudio, 500);
              const osc = ctx.createOscillator();
              const gain = ctx.createGain();
              osc.type = 'sine';
              osc.frequency.value = 660;
              gain.gain.value = 0.03;
              osc.connect(gain);
              gain.connect(ctx.destination);
              osc.onended = closeAudio;
              osc.start();
              osc.stop(ctx.currentTime + 0.08);
            } catch {
              // audio autoplay may be restricted
            }
          }
        } catch {
          // ignore malformed SSE payload
        }
      });
    });

    return () => {
      closed = true;
      es?.close();
      if (sseRefreshTimerRef.current !== null) {
        window.clearTimeout(sseRefreshTimerRef.current);
        sseRefreshTimerRef.current = null;
      }
    };
  }, [mobileMode, scheduleSseRefresh, tx]);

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
          } else if (action === 'ai_advisor') {
            openAdvisorDrawer(null);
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
  }, [mobileMode, openAdvisorDrawer, openPalette, openQuickIdea]);

  useEffect(() => {
    if (IS_RELAY_TARGET || mobileMode) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        if (paletteOpen) {
          setPaletteOpen(false);
          return;
        }
        if (quickIdeaOpen || discoveryOpen || hasOpenModalLayer()) {
          return;
        }
        openPalette();
        return;
      }
      if (
        (e.ctrlKey || e.metaKey) &&
        !e.shiftKey &&
        !e.altKey &&
        !e.isComposing &&
        e.key.toLowerCase() === 'j'
      ) {
        e.preventDefault();
        if (advisorDrawerOpen) {
          setAdvisorDrawerOpen(false);
          return;
        }
        if (isEditableTarget(e.target) || paletteOpen || quickIdeaOpen || discoveryOpen || hasOpenModalLayer()) {
          return;
        }
        void preloadAdvisorDrawer().then(() => {
          setAdvisorDrawerMounted(true);
          setAdvisorDrawerOpen(true);
        });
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
        if (isEditableTarget(e.target)) {
          return;
        }
        e.preventDefault();
        if (discoveryOpen || hasOpenModalLayer()) {
          return;
        }
        openQuickIdea();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [advisorDrawerOpen, mobileMode, discoveryOpen, openPalette, openQuickIdea, paletteOpen, quickIdeaOpen]);

  const navigateToEcpa = useCallback(
    (intent: Omit<EcpaNavigationIntent, 'id'>) => {
      if (IS_RELAY_TARGET) return;
      setEcpaEverOpened(true);
      setEcpaIntent({ id: Date.now(), ...intent });
      saveTab('ecpa');
      setTab('ecpa');
    },
    [],
  );

  const openEcpaPage = useCallback(
    (page: EcpaDeepLinkPage, mcpSkillsSubTab?: 'ecpa' | 'workflow') => {
      navigateToEcpa(mcpSkillsSubTab ? { page, mcpSkillsSubTab } : { page });
    },
    [navigateToEcpa],
  );

  const navigateToSyncIntent = useCallback(
    (next: Omit<SyncNavigationIntent, 'id'>) => {
      setSyncIntent({ id: Date.now(), ...next });
      openEcpaPage('mcp-skills', 'workflow');
    },
    [openEcpaPage],
  );

  const handleConsumeEcpaIntent = useCallback(() => {
    setEcpaIntent(null);
  }, []);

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
      void refreshAll();
    } catch (err) {
      showNotice(err instanceof Error ? err.message : tx('同步失败', 'Sync failed'));
    }
  }, [refreshAll, showNotice, tx]);

  const renderEmbeddedSkillsWorkbenchView = useCallback(
    ({ isDark }: { isDark: boolean }) => (
      <Suspense fallback={<ViewSkeleton variant="list" label={tx('正在加载技能与指令…', 'Loading Skills...')} />}>
        <SyncView
          embeddedInEcpa
          embeddedDark={isDark}
          workbench={skillsWorkbench}
          instructions={instructionsOverview}
          intent={syncIntent}
          onConsumeIntent={() => setSyncIntent(null)}
          onRefreshWorkbench={refreshSkillsAndInstructions}
          onDataUpdated={handleSyncDataUpdated}
          onNotice={showNotice}
        />
      </Suspense>
    ),
    [
      handleSyncDataUpdated,
      instructionsOverview,
      refreshSkillsAndInstructions,
      showNotice,
      skillsWorkbench,
      syncIntent,
      tx,
    ],
  );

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
    tx('仅在本机扫描 AI 会话以发现项目，不上传数据 · 点击查看/导入', 'Scans local AI sessions only; nothing uploaded · Click to discover projects'),
  ]
    .filter(Boolean)
    .join(' · ');

  const isEcpaTab = tab === 'ecpa';

  return (
    <MotionConfig reducedMotion="user">
      <div
        className={
          isEcpaTab
            ? 'workbench-canvas h-screen flex flex-col overflow-hidden text-[#0F172A]'
            : 'workbench-canvas min-h-screen text-[#0F172A]'
        }
      >
        <header className="wf-masthead" data-scrolled={!isEcpaTab && headerScrolled}>
          <div className="wf-masthead-inner">
            <WorkFlowWordmark />

            <nav aria-label={tx('主导航', 'Navigation')} className="wf-primary-nav">
              {NAV_ITEMS.map(({ id, testId, zh, en, titleZh, titleEn, icon }) => (
                <button
                  key={id}
                  type="button"
                  data-testid={testId}
                  aria-current={tab === id ? 'page' : undefined}
                  title={titleZh && titleEn ? tx(titleZh, titleEn) : tx(zh, en)}
                  aria-label={tx(zh, en)}
                  onMouseEnter={() => preloadTabChunk(id)}
                  onFocus={() => preloadTabChunk(id)}
                  onClick={() => activateTab(id)}
                  className="wf-nav-tab"
                >
                  <WorkFlowNavigationIcon name={icon} />
                  <span className="wf-nav-label" aria-hidden="true">{tx(zh, en)}</span>
                  <span className="wf-nav-compact-label" aria-hidden="true">
                    {id === 'ecpa' ? tx('模型', 'Proxy') : tx(zh, en)}
                  </span>
                </button>
              ))}
            </nav>

            <div className="wf-masthead-actions">
              <button
                type="button"
                data-testid="header-discover-projects"
                onMouseEnter={() => {
                  void preloadProjectDiscoveryModal();
                  setBeaconPulseSeq((prev) => prev + 1);
                }}
                onFocus={() => void preloadProjectDiscoveryModal()}
                onClick={openDiscovery}
                aria-label={tx('发现本地项目', 'Discover local projects')}
                title={ambientTitle}
                data-attention={unimportedCount > 0}
                className="wf-masthead-action wf-masthead-action--discover"
              >
                <LottieSyncBeacon status={beaconStatus} pulseTrigger={beaconPulseSeq} size={16} />
                <span className="wf-masthead-action-label">{ambientLabel}</span>
              </button>
              <button
                type="button"
                data-testid="topbar-quick-idea"
                onMouseEnter={() => void preloadQuickIdeaModal()}
                onFocus={() => void preloadQuickIdeaModal()}
                onClick={() => {
                  setPaletteOpen(false);
                  openQuickIdea();
                }}
                aria-label={tx('记灵感', 'Quick Idea')}
                title={tx('记灵感 (Ctrl+I)', 'Quick Idea (Ctrl+I)')}
                className="wf-masthead-action wf-masthead-action--capture"
              >
                <WorkFlowNavigationIcon name="capture" />
                <span className="wf-masthead-action-label">{tx('记灵感', 'Quick Idea')}</span>
              </button>
              <button
                type="button"
                onMouseEnter={() => void preloadCommandPalette()}
                onFocus={() => void preloadCommandPalette()}
                onClick={openPalette}
                aria-label={tx('打开命令面板', 'Open command palette')}
                title={tx('打开命令面板 (Ctrl+K)', 'Open command palette (Ctrl+K)')}
                className="wf-masthead-action"
              >
                <WorkFlowNavigationIcon name="search" />
                <kbd aria-hidden="true" className="wf-masthead-shortcut">Ctrl+K</kbd>
              </button>
            </div>
          </div>
        </header>

        {/* Keep-Alive Full-Bleed AI Proxy Workspace (0ms switching, fills 100% remaining flex height) */}
        {!IS_RELAY_TARGET && ecpaEverOpened && (
          <div
            data-testid="ecpa-workspace-host"
            aria-hidden={!isEcpaTab}
            className={isEcpaTab ? 'flex-1 min-h-0 w-full overflow-hidden' : 'hidden'}
          >
            <Suspense
              fallback={
                <div className="mx-auto max-w-[1680px] px-4 py-6 sm:px-8 sm:py-7">
                  <ViewSkeleton
                    variant="advisor"
                    label={tx('正在加载 AI 模型代理…', 'Loading AI Proxy...')}
                  />
                </div>
              }
            >
              <EcpaWorkspace
                active={isEcpaTab}
                lang={lang}
                onLangChange={setLang}
                intent={ecpaIntent}
                onConsumeIntent={handleConsumeEcpaIntent}
                renderSkillsWorkbenchView={renderEmbeddedSkillsWorkbenchView}
              />
            </Suspense>
          </div>
        )}

        {/* Standard Work Flow Views */}
        {!isEcpaTab && (
          <main
            className={
              tab === 'advisor'
                ? 'mx-auto max-w-[1680px] px-4 py-3 sm:px-6'
                : 'mx-auto max-w-[1680px] px-4 py-6 sm:px-8 sm:py-7'
            }
          >
            <div key={tab} className="tab-fade">
              {tab === 'analytics' &&
                (initialLoading ? (
                  <ViewSkeleton
                    variant="overview"
                    label={tx('正在加载工作台总览…', 'Loading Overview...')}
                  />
                ) : (
                  <OverviewView
                    analytics={analytics}
                    projects={projects}
                    shippedPulse={shippedPulse}
                    lastSyncAt={watcherStatus?.last_sync_at}
                    onOpenProject={(p) => {
                      setSelectedProject(p);
                      activateTab('board');
                    }}
                    onGoBoard={() => activateTab('board')}
                    onGoIdeas={() => activateTab('ideas')}
                    onOpenDiscovery={openDiscovery}
                    onRefresh={(opts) => refreshAll(opts)}
                    onNotice={showNotice}
                  />
                ))}

              {tab === 'board' && (
                <Suspense
                  fallback={<ViewSkeleton variant="board" label={tx('正在加载项目…', 'Loading Projects...')} />}
                >
                  <BoardView
                    projects={projects}
                    ideas={ideas}
                    progressSummaries={shippedPulse?.project_summaries}
                    selectedProject={selectedProject}
                    onSelectProject={setSelectedProject}
                    onRefresh={() => void refreshAll()}
                    onOpenDiscovery={openDiscovery}
                    onDiagnoseProject={(p) => openAdvisorDrawer(p)}
                    onOpenPipeline={(p) => {
                      setSelectedProject(p);
                      setAdvisorSubTabIntent('pipeline');
                      activateTab('advisor');
                    }}
                    onNotice={showNotice}
                  />
                </Suspense>
              )}

              {tab === 'advisor' && (
                <AdvisorView
                  projects={projects}
                  selectedProject={selectedProject}
                  initialSubTab={advisorSubTabIntent}
                  onConsumeInitialSubTab={() => setAdvisorSubTabIntent(null)}
                  onNotice={showNotice}
                />
              )}

              {tab === 'ideas' && (
                <Suspense
                  fallback={<ViewSkeleton variant="ideas" label={tx('正在加载灵感…', 'Loading Ideas...')} />}
                >
                  <IdeasView
                    ideas={ideas}
                    projects={projects}
                    onRefresh={() => void refreshAll()}
                    onIncubated={(p) => {
                      setSelectedProject(p);
                      activateTab('board');
                    }}
                    onOpenProject={(p) => {
                      setSelectedProject(p);
                      activateTab('board');
                    }}
                    onNotice={showNotice}
                  />
                </Suspense>
              )}

              {tab === 'settings' && (
                <Suspense
                  fallback={<ViewSkeleton variant="settings" label={tx('正在加载设置…', 'Loading Settings...')} />}
                >
                  <SettingsView
                    initialWatcherStatus={watcherStatus}
                    onWatcherStatusChange={setWatcherStatus}
                    onNotice={showNotice}
                    onRefresh={() => void refreshAll()}
                    onOpenMobileView={() => {
                      window.history.pushState({}, '', '/m');
                      setMobileMode(true);
                    }}
                  />
                </Suspense>
              )}
            </div>
          </main>
        )}

        {paletteMounted && (
          <Suspense fallback={null}>
            <CommandPalette
              open={paletteOpen}
              onClose={() => setPaletteOpen(false)}
              projects={projects}
              skills={skillsWorkbench?.skills ?? []}
              activeProject={selectedProject ?? projects[0] ?? null}
              onNavigate={activateTab}
              onNavigateEcpa={navigateToEcpa}
              onOpenSkillCreator={() =>
                navigateToSyncIntent({ scope: 'unified', openCreator: true })
              }
              onOpenClientInstructions={(client: PrimaryClient) =>
                navigateToSyncIntent({ scope: client })
              }
              onInspectSkill={(slug: string) =>
                navigateToSyncIntent({ scope: 'unified', inspectSlug: slug })
              }
              onSelectProject={(p) => setSelectedProject(p)}
              onOpenDiscovery={openDiscovery}
              onOpenAdvisorDrawer={() => openAdvisorDrawer(selectedProject)}
              onOpenQuickIdea={() => {
                setPaletteOpen(false);
                void preloadQuickIdeaModal().then(() => {
                  setQuickIdeaMounted(true);
                  setQuickIdeaOpen(true);
                });
              }}
              onNotice={showNotice}
            />
          </Suspense>
        )}

        {advisorDrawerMounted && (
          <Suspense fallback={null}>
            <AdvisorDrawer
              open={advisorDrawerOpen}
              onClose={() => setAdvisorDrawerOpen(false)}
              targetProject={advisorDrawerProject}
              onOpenFullAdvisor={() => activateTab('advisor')}
              onNotice={showNotice}
            />
          </Suspense>
        )}

        {quickIdeaMounted && (
          <Suspense fallback={null}>
            <QuickIdeaModal
              open={quickIdeaOpen}
              onClose={() => setQuickIdeaOpen(false)}
              projects={projects}
              onCreated={() => void refreshAll()}
              onNotice={showNotice}
            />
          </Suspense>
        )}

        {discoveryMounted && (
          <Suspense fallback={null}>
            <ProjectDiscoveryModal
              open={discoveryOpen}
              watcherStatus={watcherStatus}
              onSyncNow={triggerManualSync}
              onClose={() => setDiscoveryOpen(false)}
              onImported={() => void refreshAll()}
              onNotice={showNotice}
            />
          </Suspense>
        )}
      </div>
    </MotionConfig>
  );
}
