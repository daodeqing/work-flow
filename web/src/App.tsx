import {
  Suspense,
  lazy,
  useCallback,
  useEffect,
  useRef,
  useState,
  type ComponentType,
} from 'react';
import {
  BarChart3,
  Bot,
  Command,
  FolderKanban,
  Lightbulb,
  Settings,
} from 'lucide-react';
import { OssAccountTreeIcon } from './assets/oss-icons';
import { MotionConfig, motion } from 'motion/react';
import { toast } from 'sonner';
import { hubApi, isNativeTauriRuntime, resolveHubBaseUrl } from './api/client';
import type { DesktopTab } from './components/CommandPalette';
import { LottieSyncBeacon } from './components/ui/LottieMicro';
import { ViewSkeleton } from './components/ui/Skeleton';
import { hasOpenModalLayer } from './components/ui/modalStack';
import { SPRING_PILL_TRANSITION } from './components/ui/motion';
import type {
  EcpaDeepLinkPage,
  EcpaNavigationIntent,
  EcpaWorkspaceProps,
} from './ecpa/EcpaWorkspace';
import { useI18n } from './i18n';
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
import type { AdvisorSubTab } from './views/AdvisorView';
import type { SyncNavigationIntent } from './views/SyncView';

const IS_RELAY_TARGET =
  import.meta.env.VITE_TARGET === 'relay' || import.meta.env.MODE === 'relay';

const preloadBoardView = () => import('./views/BoardView');
const preloadIdeasView = () => import('./views/IdeasView');
const preloadAdvisorView = () => import('./views/AdvisorView');
const preloadAdvisorDrawer = () => import('./components/AdvisorDrawer');
const preloadMiniHudOverlay = () => import('./components/MiniHudOverlay');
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
const AdvisorView = lazy(() =>
  preloadAdvisorView().then((m) => ({ default: m.AdvisorView })),
);
const AdvisorDrawer = lazy(() =>
  preloadAdvisorDrawer().then((m) => ({ default: m.AdvisorDrawer })),
);
const MiniHudOverlay = lazy(() =>
  preloadMiniHudOverlay().then((m) => ({ default: m.MiniHudOverlay })),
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
  Icon: ComponentType<{ className?: string }>;
}[] = [
  { id: 'analytics', testId: 'nav-analytics', zh: '总览', en: 'Overview', Icon: BarChart3 },
  { id: 'board', testId: 'nav-board', zh: '项目', en: 'Projects', Icon: FolderKanban },
  { id: 'ideas', testId: 'nav-ideas', zh: '灵感', en: 'Ideas', Icon: Lightbulb },
  { id: 'advisor', testId: 'nav-advisor', zh: 'AI 参谋', en: 'Advisor', Icon: Bot },
  {
    id: 'ecpa',
    testId: 'nav-ecpa',
    zh: 'EasyCLIProxyAPI',
    en: 'EasyCLIProxyAPI',
    Icon: OssAccountTreeIcon,
  },
  { id: 'settings', testId: 'nav-settings', zh: '设置', en: 'Settings', Icon: Settings },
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

function formatSyncAgo(iso: string | null | undefined, lang: 'zh' | 'en'): string {
  if (!iso) return lang === 'zh' ? '尚未同步' : 'Not synced yet';
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return iso.slice(0, 19);
  const diffSec = Math.max(0, Math.floor((Date.now() - ts) / 1000));
  if (diffSec < 60) return lang === 'zh' ? '刚刚同步' : 'Synced just now';
  const mins = Math.floor(diffSec / 60);
  if (mins < 60) return lang === 'zh' ? `${mins} 分钟前同步` : `Synced ${mins}m ago`;
  const hrs = Math.floor(mins / 60);
  return lang === 'zh' ? `${hrs} 小时前同步` : `Synced ${hrs}h ago`;
}

const SSE_CORE_DEBOUNCE_MS = 1200;
const SSE_INDEX_DEBOUNCE_MS = 1500;
const BEACON_PULSE_MIN_INTERVAL_MS = 4000;

export default function App() {
  const { lang, setLang, tx } = useI18n();
  const [mobileMode, setMobileMode] = useState(() => IS_RELAY_TARGET || isMobilePath());
  const [tab, setTab] = useState<DesktopTab>('analytics');
  const [initialLoading, setInitialLoading] = useState(
    () => !IS_RELAY_TARGET && !isMobilePath(),
  );
  const [headerScrolled, setHeaderScrolled] = useState(false);
  const [ecpaEverOpened, setEcpaEverOpened] = useState(false);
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
  const [miniHudOpen, setMiniHudOpen] = useState(false);
  const [miniHudMounted, setMiniHudMounted] = useState(false);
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

  const openMiniHud = useCallback(() => {
    void preloadMiniHudOverlay().then(() => {
      setMiniHudMounted(true);
      setMiniHudOpen(true);
    });
  }, []);

  const activateTab = useCallback((nextTab: DesktopTab) => {
    if (nextTab === 'ecpa' && !IS_RELAY_TARGET) {
      setEcpaEverOpened(true);
    }
    setTab(nextTab);
  }, []);

  const preloadTabChunk = useCallback((targetTab: DesktopTab) => {
    if (targetTab === 'board') {
      void preloadBoardView();
    } else if (targetTab === 'ideas') {
      void preloadIdeasView();
    } else if (targetTab === 'advisor') {
      void preloadAdvisorView();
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

  // Preload Work Flow lazy tabs & modals on idle (only when visible) so switches feel instant
  useEffect(() => {
    if (IS_RELAY_TARGET || mobileMode) return;
    let cancelled = false;
    const timer = window.setTimeout(() => {
      if (document.hidden) return;
      void preloadBoardView();
      void preloadIdeasView();
      void preloadSettingsView();
      void preloadSyncView();
      void preloadCommandPalette().then(() => {
        if (!cancelled) setPaletteMounted(true);
      });
      void preloadProjectDiscoveryModal().then(() => {
        if (!cancelled) setDiscoveryMounted(true);
      });
      void preloadQuickIdeaModal().then(() => {
        if (!cancelled) setQuickIdeaMounted(true);
      });
    }, 900);
    return () => {
      cancelled = true;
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
          toast.info(tx(`新会话回复已落盘：${label}`, `New session reply: ${label}`));
          if (window.localStorage.getItem('wp_sound_notify') === '1') {
            try {
              const ctx = new AudioContext();
              const osc = ctx.createOscillator();
              const gain = ctx.createGain();
              osc.type = 'sine';
              osc.frequency.value = 660;
              gain.gain.value = 0.03;
              osc.connect(gain);
              gain.connect(ctx.destination);
              osc.onended = () => {
                void ctx.close().catch(() => undefined);
              };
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
    void import('@tauri-apps/api/event')
      .then(({ listen }) =>
        listen<string>('wp-tray-action', (event) => {
          const action = event.payload;
          if (action === 'mini_hud') {
            void preloadMiniHudOverlay().then(() => {
              setMiniHudMounted(true);
              setMiniHudOpen(true);
            });
          } else if (action === 'quick_idea') {
            void preloadQuickIdeaModal().then(() => {
              setQuickIdeaMounted(true);
              setQuickIdeaOpen(true);
            });
          } else if (action === 'ai_advisor') {
            void preloadAdvisorDrawer().then(() => {
              setAdvisorDrawerMounted(true);
              setAdvisorDrawerOpen(true);
            });
          }
        }),
      )
      .then((unlisten) => {
        dispose = unlisten;
      })
      .catch(() => undefined);
    return () => {
      dispose?.();
    };
  }, [mobileMode]);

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
        e.shiftKey &&
        !e.altKey &&
        e.code === 'Space'
      ) {
        e.preventDefault();
        void preloadMiniHudOverlay().then(() => {
          setMiniHudMounted(true);
          setMiniHudOpen((prev) => !prev);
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
          `监听 ${watcherStatus.watched_dirs.length} 目录`,
          `Watching ${watcherStatus.watched_dirs.length} dirs`,
        )
      : '',
    tx('点击发现/导入项目', 'Click to discover projects'),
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
        <header
          className={`sticky top-0 z-40 shrink-0 border-b bg-white transition-shadow duration-200 ${
            !isEcpaTab && headerScrolled
              ? 'border-[#CBD5E1]/80 wp-sticky-header-scrolled'
              : 'border-[#E2E8F0]'
          }`}
        >
          <div className="mx-auto flex max-w-[1680px] flex-wrap items-center justify-between gap-3 px-4 py-2.5 sm:px-8">
            {/* Sculpted Brand Masthead */}
            <div className="flex items-center gap-2.5 shrink-0">
              <div className="relative flex h-8 w-8 items-center justify-center rounded-[10px] bg-gradient-to-br from-[#0F172A] via-[#1E293B] to-[#1E3A8A] p-1.5 shadow-[0_2px_6px_rgb(15_23_42/0.22),inset_0_1px_0_rgb(255_255_255/0.16)]">
                <img src="/icon.svg" alt="" className="h-4 w-4 rounded-sm brightness-115" />
              </div>
              <div className="flex flex-col leading-none">
                <span className="text-[15px] font-semibold tracking-[-0.025em] text-[#0F172A]">
                  Work Flow
                </span>
              </div>
            </div>

            {/* Streamlined 5-Tab Spring Pill Navigation (clean single surface, zero double border) */}
            <nav
              aria-label={tx('主导航', 'Navigation')}
              className="relative flex flex-wrap items-center gap-0.5 rounded-xl bg-[#F1F5F9]/90 p-1 ring-1 ring-inset ring-[#E2E8F0]/85"
            >
              {NAV_ITEMS.map(({ id, testId, zh, en, Icon }) => {
                const active = tab === id;
                const isEcpaBtn = id === 'ecpa';
                return (
                  <button
                    key={id}
                    type="button"
                    data-testid={testId}
                    aria-current={active ? 'page' : undefined}
                    onMouseEnter={() => preloadTabChunk(id)}
                    onFocus={() => preloadTabChunk(id)}
                    onClick={() => activateTab(id)}
                    className={`tactile-press relative inline-flex items-center gap-1.5 rounded-[9px] px-3 py-1.5 text-[13px] font-medium ${
                      active
                        ? isEcpaBtn
                          ? 'font-semibold text-white'
                          : 'font-semibold text-[#0F172A]'
                        : isEcpaBtn
                          ? 'text-[#334155] hover:text-[#0F172A]'
                          : 'text-[#475569] hover:text-[#0F172A]'
                    }`}
                  >
                    {active && (
                      <motion.span
                        layoutId="topbar-nav-pill"
                        aria-hidden="true"
                        transition={SPRING_PILL_TRANSITION}
                        className={
                          isEcpaBtn
                            ? 'pointer-events-none absolute inset-0 rounded-[9px] bg-gradient-to-r from-[#0F172A] to-[#1E293B] shadow-[0_2px_8px_-2px_rgb(15_23_42/0.32)]'
                            : 'pointer-events-none absolute inset-0 rounded-[9px] bg-white shadow-[0_1px_3px_rgb(15_23_42/0.09),0_1px_1px_rgb(15_23_42/0.04)]'
                        }
                      />
                    )}
                    <span className="relative z-10 inline-flex items-center gap-1.5">
                      <Icon
                        className={`h-3.5 w-3.5 shrink-0 ${
                          active
                            ? isEcpaBtn
                              ? 'text-[#38BDF8]'
                              : 'text-[#2563EB]'
                            : isEcpaBtn
                              ? 'text-[#0891B2]'
                              : 'text-[#64748B]'
                        }`}
                      />
                      <span>{lang === 'zh' ? zh : en}</span>
                      {isEcpaBtn && (
                        <span
                          aria-hidden="true"
                          className={`h-1.5 w-1.5 rounded-full shrink-0 ${
                            active ? 'bg-[#34D399]' : 'bg-[#10B981]/80'
                          }`}
                        />
                      )}
                    </span>
                  </button>
                );
              })}
            </nav>

            {/* Right Compact Controls: Lottie Live Sync Signal · + Idea · Ctrl+K */}
            <div className="flex items-center gap-2 shrink-0">
              <button
                type="button"
                data-testid="header-discover-projects"
                onMouseEnter={() => {
                  void preloadProjectDiscoveryModal().then(() => setDiscoveryMounted(true));
                  setBeaconPulseSeq((prev) => prev + 1);
                }}
                onFocus={() =>
                  void preloadProjectDiscoveryModal().then(() => setDiscoveryMounted(true))
                }
                onClick={openDiscovery}
                title={ambientTitle}
                className={`tactile-press inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-[12.5px] font-medium ${
                  unimportedCount > 0
                    ? 'border-[#BFDBFE] bg-[#EFF6FF] text-[#1D4ED8] hover:border-[#93C5FD]'
                    : 'border-[#E2E8F0] bg-[#F8FAFC]/90 text-[#475569] hover:border-[#CBD5E1] hover:text-[#0F172A]'
                }`}
              >
                <LottieSyncBeacon
                  status={beaconStatus}
                  pulseTrigger={beaconPulseSeq}
                  size={15}
                />
                <span>{ambientLabel}</span>
              </button>

              <button
                type="button"
                data-testid="topbar-quick-idea"
                onMouseEnter={() =>
                  void preloadQuickIdeaModal().then(() => setQuickIdeaMounted(true))
                }
                onFocus={() =>
                  void preloadQuickIdeaModal().then(() => setQuickIdeaMounted(true))
                }
                onClick={() => {
                  setPaletteOpen(false);
                  openQuickIdea();
                }}
                title={tx('记灵感 (Ctrl+I)', 'Quick Idea (Ctrl+I)')}
                className="tactile-press inline-flex items-center gap-1.5 rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 text-[12.5px] font-medium text-[#334155] shadow-[var(--shadow-btn-secondary)] hover:border-[#94A3B8] hover:text-[#0F172A]"
              >
                <Lightbulb className="h-3.5 w-3.5 shrink-0 text-[#6D28D9]" />
                <span>{tx('+ 灵感', '+ Idea')}</span>
              </button>

              <button
                type="button"
                onMouseEnter={() =>
                  void preloadCommandPalette().then(() => setPaletteMounted(true))
                }
                onFocus={() =>
                  void preloadCommandPalette().then(() => setPaletteMounted(true))
                }
                onClick={openPalette}
                className="tactile-press inline-flex items-center gap-1 rounded-lg border border-[#E2E8F0] bg-[#F8FAFC]/90 px-2.5 py-1.5 text-[12px] font-medium text-[#475569] hover:border-[#CBD5E1] hover:text-[#0F172A]"
              >
                <Command className="h-3.5 w-3.5 text-[#64748B]" />
                <span>Ctrl+K</span>
              </button>
            </div>
          </div>
        </header>

        {/* Keep-Alive Full-Bleed EasyCLIProxyAPI Workspace (0ms switching, fills 100% remaining flex height) */}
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
                    label={tx('正在加载 EasyCLIProxyAPI…', 'Loading EasyCLIProxyAPI...')}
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
                <Suspense
                  fallback={<ViewSkeleton variant="advisor" label={tx('正在加载 AI 参谋…', 'Loading AI Advisor...')} />}
                >
                  <AdvisorView
                    projects={projects}
                    selectedProject={selectedProject}
                    initialSubTab={advisorSubTabIntent}
                    onConsumeInitialSubTab={() => setAdvisorSubTabIntent(null)}
                    onOpenProject={(projectId) => {
                      const target = projects.find((p) => p.id === projectId);
                      if (target) {
                        setSelectedProject(target);
                        activateTab('board');
                      }
                    }}
                    onDiagnoseProject={(projectId) => {
                      const target = projects.find((p) => p.id === projectId) ?? null;
                      openAdvisorDrawer(target);
                    }}
                    onRefreshApp={() => void refreshAll()}
                    onNotice={showNotice}
                  />
                </Suspense>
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
              onOpenMiniHud={openMiniHud}
              onIdeasChanged={() => void refreshAll()}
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

        {miniHudMounted && (
          <Suspense fallback={null}>
            <MiniHudOverlay
              open={miniHudOpen}
              onClose={() => setMiniHudOpen(false)}
              projects={projects}
              onSelectProject={(p) => {
                setSelectedProject(p);
                activateTab('board');
              }}
              onIdeasChanged={() => void refreshAll()}
              onOpenAdvisor={() => openAdvisorDrawer(selectedProject)}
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
