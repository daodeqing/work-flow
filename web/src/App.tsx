import { Suspense, lazy, useCallback, useEffect, useRef, useState } from 'react';
import {
  Activity,
  BarChart3,
  Command,
  FolderKanban,
  Lightbulb,
  Search,
  Settings,
  Sparkles,
} from 'lucide-react';
import { toast } from 'sonner';
import { hubApi } from './api/client';
import type { DesktopTab } from './components/CommandPalette';
import { hasOpenModalLayer } from './components/ui/modalStack';
import { useSlidingPill } from './components/ui/SlidingPill';
import { useI18n } from './i18n';
import type {
  GlobalAnalyticsDto,
  GlobalShippedPulseDto,
  IdeaDto,
  IndexSessionsResponse,
  InstructionsOverviewResponse,
  PrimaryClient,
  ProjectDto,
  SessionSearchResponse,
  SkillWorkbenchResponse,
  WatcherStatusDto,
} from './types/api';
import { OverviewView } from './views/OverviewView';
import type { SyncNavigationIntent } from './views/SyncView';

const BoardView = lazy(() =>
  import('./views/BoardView').then((m) => ({ default: m.BoardView })),
);
const IdeasView = lazy(() =>
  import('./views/IdeasView').then((m) => ({ default: m.IdeasView })),
);
const MobileView = lazy(() =>
  import('./views/MobileView').then((m) => ({ default: m.MobileView })),
);
const SessionsView = lazy(() =>
  import('./views/SessionsView').then((m) => ({ default: m.SessionsView })),
);
const SettingsView = lazy(() =>
  import('./views/SettingsView').then((m) => ({ default: m.SettingsView })),
);
const SyncView = lazy(() =>
  import('./views/SyncView').then((m) => ({ default: m.SyncView })),
);
const UsageView = lazy(() =>
  import('./views/UsageView').then((m) => ({ default: m.UsageView })),
);
const preloadCommandPalette = () => import('./components/CommandPalette');
const preloadProjectDiscoveryModal = () => import('./components/ProjectDiscoveryModal');
const preloadQuickIdeaModal = () => import('./components/QuickIdeaModal');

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

const IS_RELAY_TARGET =
  import.meta.env.VITE_TARGET === 'relay' || import.meta.env.MODE === 'relay';

const NAV_ITEMS: {
  id: DesktopTab;
  testId: string;
  zh: string;
  en: string;
  Icon: typeof BarChart3;
}[] = [
  { id: 'analytics', testId: 'nav-analytics', zh: '总览', en: 'Overview', Icon: BarChart3 },
  { id: 'board', testId: 'nav-board', zh: '项目', en: 'Projects', Icon: FolderKanban },
  { id: 'ideas', testId: 'nav-ideas', zh: '灵感', en: 'Ideas', Icon: Lightbulb },
  { id: 'usage', testId: 'nav-usage', zh: '用量统计', en: 'Usage', Icon: Activity },
  { id: 'sync', testId: 'nav-sync', zh: '技能与指令', en: 'Skills', Icon: Sparkles },
  { id: 'sessions', testId: 'nav-sessions', zh: '会话', en: 'Sessions', Icon: Search },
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

export default function App() {
  const { lang, tx } = useI18n();
  const [mobileMode, setMobileMode] = useState(() => IS_RELAY_TARGET || isMobilePath());
  const [tab, setTab] = useState<DesktopTab>('analytics');
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [quickIdeaOpen, setQuickIdeaOpen] = useState(false);
  const [discoveryOpen, setDiscoveryOpen] = useState(false);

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
  const [sessionsCache, setSessionsCache] = useState<SessionSearchResponse | null>(null);

  const [selectedProject, setSelectedProject] = useState<ProjectDto | null>(null);
  const [syncIntent, setSyncIntent] = useState<SyncNavigationIntent | null>(null);
  const ideasLoadedRef = useRef(false);
  const skillsLoadedRef = useRef(false);
  const sessionsLoadedRef = useRef(false);
  const sessionsAutoIndexedRef = useRef(false);
  const localSessionIndexTokensRef = useRef<Set<number>>(new Set());
  const localSessionIndexSeqRef = useRef(0);
  const sseRefreshTimerRef = useRef<number | null>(null);
  const sseSkillsRefreshRef = useRef(false);

  const navRef = useRef<HTMLElement>(null);
  const navPill = useSlidingPill(navRef, `${tab}-${lang}`);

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

  const refreshAll = useCallback(async () => {
    if (IS_RELAY_TARGET || mobileMode) return;
    try {
      const [pList, gAnalytics, pulse, watcher, iList] = await Promise.all([
        hubApi.listProjects(),
        hubApi.getGlobalAnalytics(),
        hubApi.getRecentAchievements({ days: 14, limit: 18 }).catch(() => null),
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
    }
  }, [mobileMode]);

  const scheduleSseRefresh = useCallback(
    (includeSkills = false) => {
      if (includeSkills) {
        sseSkillsRefreshRef.current = true;
      }
      if (sseRefreshTimerRef.current !== null) {
        window.clearTimeout(sseRefreshTimerRef.current);
      }
      sseRefreshTimerRef.current = window.setTimeout(() => {
        sseRefreshTimerRef.current = null;
        const doSkills = sseSkillsRefreshRef.current;
        sseSkillsRefreshRef.current = false;
        if (doSkills && skillsLoadedRef.current) {
          void refreshSkillsAndInstructions();
        }
        void refreshAll();
      }, 400);
    },
    [refreshAll, refreshSkillsAndInstructions],
  );

  // Fetch only what initial OverviewView requires on startup; defer inactive views/tabs
  useEffect(() => {
    if (IS_RELAY_TARGET || mobileMode) return;
    void refreshAll();
  }, [mobileMode, refreshAll]);

  // Lazy-load view-specific datasets when user actually opens those tabs/modals
  useEffect(() => {
    if (IS_RELAY_TARGET || mobileMode) return;
    if ((tab === 'ideas' || tab === 'board') && !ideasLoadedRef.current) {
      void refreshIdeas();
    }
    if ((tab === 'sync' || paletteOpen) && !skillsLoadedRef.current) {
      void refreshSkillsAndInstructions();
    }
    if (tab === 'sessions') {
      sessionsLoadedRef.current = true;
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
    const es = new EventSource('/api/v1/events');
    const onCoreChange = () => scheduleSseRefresh(false);
    const onSyncChange = () => scheduleSseRefresh(true);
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
          if ((d.updated_projects ?? 0) > 0 || (d.indexed_files ?? 0) > 0) {
            scheduleSseRefresh(false);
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

      const firstToken = localSessionIndexTokensRef.current.values().next();
      const isLocalIndex = !firstToken.done;
      if (isLocalIndex) {
        localSessionIndexTokensRef.current.delete(firstToken.value);
      }

      // Local SessionsView index callers already refresh their own list immediately.
      if (!isLocalIndex && sessionsLoadedRef.current) {
        void hubApi
          .searchSessions('', '')
          .then((s) => setSessionsCache(s))
          .catch(() => undefined);
      }

      if (indexedFiles === null || indexedFiles > 0) {
        scheduleSseRefresh(false);
      }
    });
    return () => {
      es.close();
      if (sseRefreshTimerRef.current !== null) {
        window.clearTimeout(sseRefreshTimerRef.current);
        sseRefreshTimerRef.current = null;
      }
    };
  }, [mobileMode, scheduleSseRefresh]);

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
        setPaletteOpen(true);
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
          setQuickIdeaOpen(true);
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
        setQuickIdeaOpen(true);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [mobileMode, discoveryOpen, paletteOpen, quickIdeaOpen]);

  const navigateToSyncIntent = useCallback(
    (next: Omit<SyncNavigationIntent, 'id'>) => {
      setSyncIntent({ id: Date.now(), ...next });
      setTab('sync');
    },
    [],
  );

  const handleSessionsUpdated = useCallback((res: SessionSearchResponse) => {
    sessionsLoadedRef.current = true;
    setSessionsCache(res);
  }, []);

  const handleSessionsAutoIndexed = useCallback(() => {
    sessionsAutoIndexedRef.current = true;
  }, []);

  const runSessionIndex = useCallback(async (): Promise<IndexSessionsResponse> => {
    const token = ++localSessionIndexSeqRef.current;
    localSessionIndexTokensRef.current.add(token);
    try {
      const res = await hubApi.indexSessions();
      window.setTimeout(() => {
        localSessionIndexTokensRef.current.delete(token);
      }, 2000);
      return res;
    } catch (err) {
      localSessionIndexTokensRef.current.delete(token);
      throw err;
    }
  }, []);

  const triggerManualSync = useCallback(async () => {
    try {
      const next = await hubApi.triggerAutoSync();
      setWatcherStatus(next);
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

  if (mobileMode) {
    return (
      <Suspense fallback={null}>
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
    );
  }

  const unimportedCount = watcherStatus?.unimported_projects_count ?? 0;
  const watcherPaused = Boolean(watcherStatus?.paused || watcherStatus?.enabled === false);
  const ambientDotCls =
    unimportedCount > 0
      ? 'bg-[#2563EB]'
      : watcherPaused
        ? 'bg-[#D97706]'
        : 'bg-[#10B981]';
  const ambientLabel =
    unimportedCount > 0
      ? tx(`发现 ${unimportedCount} 个新项目`, `${unimportedCount} new`)
      : watcherPaused
        ? tx('监听暂停', 'Paused')
        : tx('实时监听', 'Live');
  const ambientTitle = [
    formatSyncAgo(watcherStatus?.last_sync_at, lang),
    watcherStatus?.watched_dirs.length
      ? tx(
          `监听 ${watcherStatus.watched_dirs.length} 目录`,
          `Watching ${watcherStatus.watched_dirs.length} dirs`,
        )
      : '',
    tx('点击发现/导入项目', 'Click to discover projects'),
  ]
    .filter(Boolean)
    .join(' · ');

  return (
    <div className="workbench-canvas min-h-screen text-[#0F172A]">
      <header className="sticky top-0 z-30 border-b border-[#E5E9F0] bg-white">
        <div className="mx-auto flex max-w-[1440px] flex-wrap items-center justify-between gap-3 px-4 py-2.5 sm:px-8">
          {/* Brand masthead */}
          <div className="flex items-center gap-2.5 shrink-0">
            <div className="flex h-7.5 w-7.5 items-center justify-center rounded-lg bg-[#0F172A] p-1.5 shadow-[0_1px_2px_rgb(15_23_42/0.16)]">
              <img src="/icon.svg" alt="" className="h-4 w-4 rounded-sm brightness-110" />
            </div>
            <span className="text-[15px] font-semibold tracking-[-0.025em] text-[#0F172A]">
              Work Flow
            </span>
          </div>

          {/* Streamlined 7-tab sliding-pill navigation */}
          <nav
            ref={navRef}
            aria-label={tx('主导航', 'Navigation')}
            className="relative flex flex-wrap items-center gap-0.5 rounded-xl border border-[#E5E9F0] bg-[#F4F6FA] p-1"
          >
            <span
              aria-hidden="true"
              className="pointer-events-none absolute left-0 top-0 rounded-lg border border-[#E2E8F0] bg-white shadow-[0_1px_2px_rgb(15_23_42/0.06)] transition-[transform,width,height,opacity] duration-200 ease-[var(--ease-out)]"
              style={{
                opacity: navPill.ready ? 1 : 0,
                width: navPill.width,
                height: navPill.height,
                transform: `translate3d(${navPill.left}px, ${navPill.top}px, 0)`,
              }}
            />
            {NAV_ITEMS.map(({ id, testId, zh, en, Icon }) => {
              const active = tab === id;
              return (
                <button
                  key={id}
                  type="button"
                  data-testid={testId}
                  data-pill-key={`${id}-${lang}`}
                  onClick={() => setTab(id)}
                  className={`tactile-press relative z-10 inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-[13px] font-medium ${
                    active
                      ? `${navPill.ready ? 'bg-transparent' : 'bg-white'} font-semibold text-[#0F172A]`
                      : 'text-[#475569] hover:text-[#0F172A]'
                  }`}
                >
                  <Icon
                    className={`h-3.5 w-3.5 shrink-0 ${
                      active ? 'text-[#2563EB]' : 'text-[#64748B]'
                    }`}
                  />
                  <span>{lang === 'zh' ? zh : en}</span>
                </button>
              );
            })}
          </nav>

          {/* Right compact controls: Ambient sync signal · + Idea · Ctrl+K */}
          <div className="flex items-center gap-2 shrink-0">
            <button
              type="button"
              data-testid="header-discover-projects"
              onMouseEnter={() => void preloadProjectDiscoveryModal()}
              onFocus={() => void preloadProjectDiscoveryModal()}
              onClick={() => setDiscoveryOpen(true)}
              title={ambientTitle}
              className={`tactile-press inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-[12.5px] font-medium ${
                unimportedCount > 0
                  ? 'border-[#BFDBFE] bg-[#EFF6FF] text-[#1D4ED8] hover:border-[#93C5FD]'
                  : 'border-[#E5E9F0] bg-[#F8FAFC] text-[#475569] hover:border-[#CBD5E1] hover:text-[#0F172A]'
              }`}
            >
              <span
                aria-hidden="true"
                className={`h-2 w-2 rounded-full shrink-0 ${ambientDotCls}`}
              />
              <span>{ambientLabel}</span>
            </button>

            <button
              type="button"
              data-testid="topbar-quick-idea"
              onMouseEnter={() => void preloadQuickIdeaModal()}
              onFocus={() => void preloadQuickIdeaModal()}
              onClick={() => {
                setPaletteOpen(false);
                setQuickIdeaOpen(true);
              }}
              title={tx('记灵感 (Ctrl+I)', 'Quick Idea (Ctrl+I)')}
              className="tactile-press inline-flex items-center gap-1.5 rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 text-[12.5px] font-medium text-[#334155] shadow-[var(--shadow-btn-secondary)] hover:border-[#94A3B8] hover:text-[#0F172A]"
            >
              <Lightbulb className="h-3.5 w-3.5 shrink-0 text-[#6D28D9]" />
              <span>{tx('+ 灵感', '+ Idea')}</span>
            </button>

            <button
              type="button"
              onMouseEnter={() => void preloadCommandPalette()}
              onFocus={() => void preloadCommandPalette()}
              onClick={() => setPaletteOpen(true)}
              className="tactile-press inline-flex items-center gap-1 rounded-lg border border-[#E5E9F0] bg-[#F8FAFC] px-2.5 py-1.5 text-[12px] font-medium text-[#475569] hover:border-[#CBD5E1] hover:text-[#0F172A]"
            >
              <Command className="h-3.5 w-3.5 text-[#64748B]" />
              <span>Ctrl+K</span>
            </button>
          </div>
        </div>
      </header>

      <main className="mx-auto max-w-[1440px] px-4 py-6 sm:px-8 sm:py-7">
        <div key={tab} className="tab-fade">
          {tab === 'analytics' && (
            <OverviewView
              analytics={analytics}
              projects={projects}
              shippedPulse={shippedPulse}
              onOpenProject={(p) => {
                setSelectedProject(p);
                setTab('board');
              }}
              onGoBoard={() => setTab('board')}
              onOpenDiscovery={() => setDiscoveryOpen(true)}
              onRefresh={() => void refreshAll()}
              onNotice={showNotice}
            />
          )}

          <Suspense fallback={null}>
            {tab === 'board' && (
              <BoardView
                projects={projects}
                ideas={ideas}
                progressSummaries={shippedPulse?.project_summaries}
                selectedProject={selectedProject}
                onSelectProject={setSelectedProject}
                onRefresh={() => void refreshAll()}
                onOpenDiscovery={() => setDiscoveryOpen(true)}
                onNotice={showNotice}
              />
            )}

            {tab === 'ideas' && (
              <IdeasView
                ideas={ideas}
                projects={projects}
                onRefresh={() => void refreshAll()}
                onIncubated={(p) => {
                  setSelectedProject(p);
                  setTab('board');
                }}
                onOpenProject={(p) => {
                  setSelectedProject(p);
                  setTab('board');
                }}
                onNotice={showNotice}
              />
            )}

            {tab === 'usage' && <UsageView />}

            {tab === 'sync' && (
              <SyncView
                workbench={skillsWorkbench}
                instructions={instructionsOverview}
                intent={syncIntent}
                onConsumeIntent={() => setSyncIntent(null)}
                onRefreshWorkbench={refreshSkillsAndInstructions}
                onNotice={showNotice}
              />
            )}

            {tab === 'sessions' && (
              <SessionsView
                initialSessions={sessionsCache}
                hasAutoIndexed={sessionsAutoIndexedRef.current}
                projects={projects}
                onOpenProject={(p) => {
                  setSelectedProject(p);
                  setTab('board');
                }}
                onSessionsUpdated={handleSessionsUpdated}
                onAutoIndexed={handleSessionsAutoIndexed}
                onIndexSessions={runSessionIndex}
                onNotice={showNotice}
              />
            )}

            {tab === 'settings' && (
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
            )}
          </Suspense>
        </div>
      </main>

      {paletteOpen && (
        <Suspense fallback={null}>
          <CommandPalette
            open={paletteOpen}
            onClose={() => setPaletteOpen(false)}
            projects={projects}
            skills={skillsWorkbench?.skills ?? []}
            activeProject={selectedProject ?? projects[0] ?? null}
            onNavigate={setTab}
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
            onOpenDiscovery={() => setDiscoveryOpen(true)}
            onIdeasChanged={() => void refreshAll()}
            onNotice={showNotice}
          />
        </Suspense>
      )}

      {quickIdeaOpen && (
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

      {discoveryOpen && (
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
  );
}
