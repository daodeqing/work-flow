import { Suspense, lazy, useCallback, useEffect, useRef, useState } from 'react';
import {
  Activity,
  BarChart3,
  Command,
  FolderKanban,
  Globe,
  Lightbulb,
  Radar,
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

const IS_RELAY_TARGET = import.meta.env.VITE_TARGET === 'relay';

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

export default function App() {
  const { lang, toggleLang, tx } = useI18n();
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
      const [pList, gAnalytics, pulse, iList] = await Promise.all([
        hubApi.listProjects(),
        hubApi.getGlobalAnalytics(),
        hubApi.getRecentAchievements({ days: 14, limit: 18 }).catch(() => null),
        ideasLoadedRef.current ? hubApi.listIdeas() : Promise.resolve(null),
      ]);
      setProjects(pList);
      setAnalytics(gAnalytics);
      if (pulse) setShippedPulse(pulse);
      if (iList) setIdeas(iList);
      setSelectedProject((prev) => {
        if (!prev) return null;
        return pList.find((p) => p.id === prev.id) ?? null;
      });
    } catch {
      // keep UI clean without console errors
    }
  }, [mobileMode]);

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
    if (tab !== 'analytics') {
      void preloadProjectDiscoveryModal();
      void preloadQuickIdeaModal();
      void preloadCommandPalette();
    } else {
      const t = window.setTimeout(() => {
        void preloadCommandPalette();
        void preloadQuickIdeaModal();
      }, 60);
      return () => window.clearTimeout(t);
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
    const onCoreChange = () => void refreshAll();
    const onSyncChange = () => {
      if (skillsLoadedRef.current) {
        void refreshSkillsAndInstructions();
      }
      void refreshAll();
    };
    for (const evt of ['idea_created', 'project_updated', 'project_deleted', 'handoff_created']) {
      es.addEventListener(evt, onCoreChange);
    }
    es.addEventListener('sync_completed', onSyncChange);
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
        void refreshAll();
      }
    });
    return () => {
      es.close();
    };
  }, [mobileMode, refreshAll, refreshSkillsAndInstructions]);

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

  return (
    <div className="workbench-canvas min-h-screen text-[#0F172A]">
      <header className="sticky top-0 z-30 border-b border-[#E3E8F0] bg-white">
        <div className="mx-auto flex max-w-[1440px] flex-wrap items-center justify-between gap-3 px-4 py-2.5 sm:px-8">
          {/* Brand masthead */}
          <div className="flex items-center gap-2.5 shrink-0">
            <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-[#0F172A] p-1.5 shadow-[0_1px_2px_rgb(15_23_42/0.18)]">
              <img src="/icon.svg" alt="" className="h-4.5 w-4.5 rounded-sm brightness-110" />
            </div>
            <div className="leading-tight">
              <span className="text-[15.5px] font-semibold tracking-[-0.02em] text-[#0F172A]">
                {tx('多端工作台', 'Work Platform')}
              </span>
            </div>
          </div>

          {/* Streamlined 7-tab sliding-pill navigation */}
          <nav
            ref={navRef}
            aria-label={tx('主导航', 'Navigation')}
            className="relative flex flex-wrap items-center gap-0.5 rounded-xl border border-[#E3E8F0] bg-[#F1F4F9] p-1"
          >
            <span
              aria-hidden="true"
              className="pointer-events-none absolute left-0 top-0 rounded-lg border border-[#E2E8F0] bg-white shadow-[0_1px_3px_rgb(15_23_42/0.07)] transition-[transform,width,height,opacity] duration-200 ease-[var(--ease-out)]"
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
                  className={`tactile-press relative z-10 inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-[13px] font-semibold ${
                    active
                      ? `${navPill.ready ? 'bg-transparent' : 'bg-white'} text-[#0F172A]`
                      : 'text-[#475569] hover:text-[#0F172A]'
                  }`}
                >
                  <Icon
                    className={`h-3.5 w-3.5 shrink-0 ${
                      active ? 'text-[#2563EB]' : 'text-[#526074]'
                    }`}
                  />
                  <span>{lang === 'zh' ? zh : en}</span>
                </button>
              );
            })}
          </nav>

          {/* Right compact controls with disciplined hierarchy */}
          <div className="flex items-center gap-2 shrink-0">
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
              className="tactile-press inline-flex items-center gap-1.5 rounded-lg border border-[#D6DCE6] bg-white px-2.5 py-1.5 text-[13px] font-medium text-[#334155] shadow-[var(--shadow-btn-secondary)] hover:border-[#94A3B8] hover:text-[#0F172A]"
            >
              <Lightbulb className="h-3.5 w-3.5 shrink-0 text-[#6D28D9]" />
              <span>{tx('+ 灵感', '+ Idea')}</span>
            </button>

            <button
              type="button"
              data-testid="header-discover-projects"
              onMouseEnter={() => void preloadProjectDiscoveryModal()}
              onFocus={() => void preloadProjectDiscoveryModal()}
              onClick={() => setDiscoveryOpen(true)}
              className="tactile-press inline-flex items-center gap-1.5 rounded-lg border border-[#1D4ED8] bg-[#2563EB] px-3 py-1.5 text-[13px] font-medium text-white shadow-[var(--shadow-btn-primary)] hover:bg-[#1D4ED8]"
            >
              <Radar className="h-3.5 w-3.5 shrink-0" />
              <span>{tx('扫描项目', 'Discover')}</span>
            </button>

            <button
              type="button"
              data-testid="lang-toggle"
              onClick={toggleLang}
              title={tx('切换语言', 'Switch language')}
              className="tactile-press inline-flex items-center gap-1 rounded-lg border border-transparent px-2 py-1.5 text-[12.5px] font-medium text-[#475569] hover:bg-[#F1F4F9] hover:text-[#0F172A]"
            >
              <Globe className="h-3.5 w-3.5 text-[#526074]" />
              <span>{lang === 'zh' ? '中/EN' : 'EN/中'}</span>
            </button>

            <button
              type="button"
              onClick={() => setPaletteOpen(true)}
              className="tactile-press inline-flex items-center gap-1 rounded-lg border border-[#E3E8F0] bg-[#F8FAFC] px-2.5 py-1.5 text-[12px] font-medium text-[#475569] hover:border-[#CBD5E1] hover:text-[#0F172A]"
            >
              <Command className="h-3.5 w-3.5 text-[#526074]" />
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

      <Suspense fallback={null}>
        {(paletteOpen || tab !== 'analytics') && (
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
        )}
      </Suspense>

      <Suspense fallback={null}>
        {(quickIdeaOpen || tab !== 'analytics') && (
          <QuickIdeaModal
            open={quickIdeaOpen}
            onClose={() => setQuickIdeaOpen(false)}
            projects={projects}
            onCreated={() => void refreshAll()}
            onNotice={showNotice}
          />
        )}
      </Suspense>

      <Suspense fallback={null}>
        {(discoveryOpen || tab !== 'analytics') && (
          <ProjectDiscoveryModal
            open={discoveryOpen}
            onClose={() => setDiscoveryOpen(false)}
            onImported={() => void refreshAll()}
            onNotice={showNotice}
          />
        )}
      </Suspense>
    </div>
  );
}
