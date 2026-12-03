import './styles/layers.css';
import './styles/index.css';

import {
  Fragment,
  Suspense,
  lazy,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type JSX,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
} from 'react';
import {
  Blocks,
  Bot,
  Check,
  ChevronsUpDown,
  Eye,
  EyeOff,
  FileSliders,
  Gauge,
  GitBranch,
  History,
  House,
  Languages,
  Lock,
  LogIn,
  Network,
  PackageOpen,
  Puzzle,
  ServerCog,
  Settings,
  Sprout,
} from '../assets/work-flow-action-icons';
import { AppErrorBoundary } from './AppErrorBoundary';
import { AppUpdateProvider } from './appUpdate';
import { CoreRuntimeProvider, useCoreRuntime } from './coreRuntime';
import { CoreUpdateProvider, useCoreUpdate } from './coreUpdate';
import { EmptyState } from './components/EmptyState';
import { PluginNavChildren, PluginNavToggle } from './components/SidebarPluginNav';
import { ThemeSelector } from './components/ThemeSelector';
import { WorkspaceScrollbars } from './components/WorkspaceScrollbars';
import { usePluginNavLayout } from './components/usePluginNavLayout';
import { setEcpaHostElement } from './embedHost';
import { I18nProvider, languageOptions, useI18n, type AppLocale } from './i18n';
import { canOpenAppPage, requestAppNavigation } from './navigation';
import { KernelPage } from './pages/Kernel';
import { CpaConnectionDialog, CpaWorkspaceTarget } from './pages/RemoteCpaPage';
import type { UsageTab } from './pages/UsageRecordsPage';
import { forgetUpdatedPlugins, pluginUpdateIndicatorState } from './pluginUpdateModel';
import { initializePrivacyMode, usePrivacyMode } from './privacy';
import {
  ensureEcpaBrowserMock,
  isEmbeddedBrowserMock,
  isTauri,
} from './services/platform';
import {
  findPluginNavEntry,
  isPluginRoute,
  resolvePluginNavLayout,
  type PluginNavOverride,
} from './services/pluginNavigation';
import { closePluginWebview } from './services/pluginWebview';
import { getCpaConnection, type CpaConnection } from './services/remoteCpa';
import { initializeUsagePreferences } from './services/usagePreferences';
import { initializeWindowActivity, setEmbeddedHostActive } from './services/windowActivity';
import {
  initializeTheme,
  initializeThemePreferences,
  reapplyActiveTheme,
  reloadCustomThemes,
  useResolvedThemeAppearance,
  useThemePreference,
} from './theme';
import { usePluginNavEntries } from './usePluginNavEntries';

export type EcpaDeepLinkPage =
  | 'home'
  | 'usage'
  | 'mcp-skills'
  | 'api-access'
  | 'oauth'
  | 'quota'
  | 'routing'
  | 'agents'
  | 'easy-mode'
  | 'config'
  | 'versions'
  | 'plugins';

export interface EcpaNavigationIntent {
  id: number;
  page: EcpaDeepLinkPage;
  mcpSkillsSubTab?: 'ecpa' | 'workflow';
  usageSubTab?: UsageTab;
}

export interface EcpaWorkspaceProps {
  active: boolean;
  lang: 'zh' | 'en';
  onLangChange?: (lang: 'zh' | 'en') => void;
  intent?: EcpaNavigationIntent | null;
  onConsumeIntent?: () => void;
  renderSkillsWorkbenchView: (ctx: { isDark: boolean }) => ReactNode;
}

const ECPA_ACTIVE_PAGE_STORAGE_KEY = 'wf:ecpa:active-page';

const loadAgentsPage = () => import('./pages/AgentsPage').then((m) => ({ default: m.AgentsPage }));
const loadApiAccessPage = () => import('./pages/ApiAccessPage').then((m) => ({ default: m.ApiAccessPage }));
const loadConfigPanelPage = () => import('./pages/ConfigPanel').then((m) => ({ default: m.ConfigPanelPage }));
const loadConfigManagementPage = () => import('./pages/configManagement/ConfigManagementPage');
const loadEasyModePage = () => import('./pages/EasyModePage').then((m) => ({ default: m.EasyModePage }));
const loadOAuthManagementPage = () => import('./pages/ManagementPages').then((m) => ({ default: m.OAuthManagementPage }));
const loadMcpSkillsPage = () => import('./pages/McpSkillsPage').then((m) => ({ default: m.McpSkillsPage }));
const loadPluginResourcePage = () => import('./pages/PluginResourcePage').then((m) => ({ default: m.PluginResourcePage }));
const loadPluginsPage = () => import('./pages/PluginsPage').then((m) => ({ default: m.PluginsPage }));
const loadQuotaPage = () => import('./pages/QuotaPage').then((m) => ({ default: m.QuotaPage }));
const loadUsageRecordsPage = () => import('./pages/UsageRecordsPage').then((m) => ({ default: m.UsageRecordsPage }));
const loadVersionManagementPage = () =>
  import('./pages/VersionManagementPage').then((m) => ({ default: m.VersionManagementPage }));
const loadRoutingPage = () => import('./pages/routing/RoutingPage').then((m) => ({ default: m.RoutingPage }));

const AgentsPage = lazy(loadAgentsPage);
const ApiAccessPage = lazy(loadApiAccessPage);
const ConfigPanelPage = lazy(loadConfigPanelPage);
const ConfigManagementPage = lazy(loadConfigManagementPage);
const EasyModePage = lazy(loadEasyModePage);
const OAuthManagementPage = lazy(loadOAuthManagementPage);
const McpSkillsPage = lazy(loadMcpSkillsPage);
const PluginResourcePage = lazy(loadPluginResourcePage);
const PluginsPage = lazy(loadPluginsPage);
const QuotaPage = lazy(loadQuotaPage);
const UsageRecordsPage = lazy(loadUsageRecordsPage);
const VersionManagementPage = lazy(loadVersionManagementPage);
const RoutingPage = lazy(loadRoutingPage);

function HomePage() {
  return <KernelPage view="home" />;
}

const pages = [
  { id: 'easy', labelKey: 'app.nav.easy', icon: House, component: HomePage },
  { id: 'home', labelKey: 'app.nav.home', icon: House, component: HomePage },
  { id: 'api', labelKey: 'app.nav.api', icon: Network, component: ApiAccessPage },
  { id: 'oauth', labelKey: 'app.nav.oauth', icon: LogIn, component: OAuthManagementPage },
  { id: 'quota', labelKey: 'app.nav.quota', icon: Gauge, component: QuotaPage },
  { id: 'routing', labelKey: 'app.nav.routing', icon: GitBranch, component: RoutingPage },
  { id: 'agents', labelKey: 'app.nav.agents', icon: Bot, component: AgentsPage },
  { id: 'usage-records', labelKey: 'app.nav.usageRecords', icon: History, component: UsageRecordsPage },
  { id: 'config', labelKey: 'app.nav.config', icon: Settings, component: ConfigPanelPage },
  { id: 'config-management', labelKey: 'app.nav.configManagement', icon: FileSliders, component: null },
  { id: 'versions', labelKey: 'app.nav.versions', icon: PackageOpen, component: VersionManagementPage },
  { id: 'plugins', labelKey: 'app.nav.plugins', icon: Puzzle, component: PluginsPage },
  { id: 'mcp-skills', labelKey: 'app.nav.mcpSkills', icon: Blocks, component: McpSkillsPage },
] as const;

type PageId = (typeof pages)[number]['id'];
type AppPageId = PageId | `/plugin-pages/${string}`;

const pagePrefetchers: Partial<Record<PageId, () => Promise<unknown>>> = {
  easy: loadEasyModePage,
  api: loadApiAccessPage,
  oauth: loadOAuthManagementPage,
  quota: loadQuotaPage,
  routing: loadRoutingPage,
  agents: loadAgentsPage,
  'usage-records': loadUsageRecordsPage,
  config: loadConfigPanelPage,
  'config-management': loadConfigManagementPage,
  versions: loadVersionManagementPage,
  plugins: loadPluginsPage,
  'mcp-skills': loadMcpSkillsPage,
};

const prefetchedPages = new Set<PageId>();

function prefetchEcpaPage(pageId: PageId) {
  if (prefetchedPages.has(pageId)) return;
  const loader = pagePrefetchers[pageId];
  if (!loader) return;
  prefetchedPages.add(pageId);
  void loader().catch(() => {
    prefetchedPages.delete(pageId);
  });
}

function readStoredActivePage(): AppPageId {
  if (typeof window === 'undefined') return 'home';
  try {
    const raw = window.sessionStorage.getItem(ECPA_ACTIVE_PAGE_STORAGE_KEY);
    if (!raw) return 'home';
    if (isPluginRoute(raw)) return raw as AppPageId;
    if (pages.some((page) => page.id === raw)) return raw as PageId;
  } catch {
    // Ignore sessionStorage errors in restricted environments.
  }
  return 'home';
}

function mapDeepLinkToPageId(page: EcpaDeepLinkPage): PageId {
  switch (page) {
    case 'home':
      return 'home';
    case 'usage':
      return 'usage-records';
    case 'mcp-skills':
      return 'mcp-skills';
    case 'api-access':
      return 'api';
    case 'oauth':
      return 'oauth';
    case 'quota':
      return 'quota';
    case 'routing':
      return 'routing';
    case 'agents':
      return 'agents';
    case 'easy-mode':
      return 'easy';
    case 'config':
      return 'config';
    case 'versions':
      return 'versions';
    case 'plugins':
      return 'plugins';
  }
}

interface EmbeddedAppContentProps {
  active: boolean;
  lang: 'zh' | 'en';
  onLangChange?: (lang: 'zh' | 'en') => void;
  connection: CpaConnection;
  switcher: ReactNode;
  browserMockEnabled: boolean;
  openConnection: (endpoint?: string) => void;
  intent?: EcpaNavigationIntent | null;
  onConsumeIntent?: () => void;
  renderSkillsWorkbenchView: (ctx: { isDark: boolean }) => ReactNode;
}

function EmbeddedAppContent({
  active: workspaceActive,
  lang,
  onLangChange,
  connection,
  switcher,
  browserMockEnabled,
  openConnection,
  intent,
  onConsumeIntent,
  renderSkillsWorkbenchView,
}: EmbeddedAppContentProps) {
  const remote = connection.remoteActive;
  const { locale, setLocale, t } = useI18n();
  const { latest: coreLatest, hasUpdate: coreHasUpdate } = useCoreUpdate();
  const [active, setActive] = useState<AppPageId>(() =>
    intent ? mapDeepLinkToPageId(intent.page) : readStoredActivePage(),
  );
  const [mcpSkillsSubTab, setMcpSkillsSubTab] = useState<'ecpa' | 'workflow'>(
    () => intent?.mcpSkillsSubTab ?? 'ecpa',
  );
  const [usageNavigation, setUsageNavigation] = useState<{ tab: UsageTab; key: number } | null>(() =>
    intent?.page === 'usage' && intent.usageSubTab
      ? { tab: intent.usageSubTab, key: intent.id }
      : null,
  );
  const lastConsumedIntentIdRef = useRef<number | null>(null);
  const lastExternalLangRef = useRef<'zh' | 'en' | null>(null);
  const workspaceRef = useRef<HTMLDivElement>(null);

  const [theme, setTheme] = useThemePreference();
  const resolvedAppearance = useResolvedThemeAppearance();
  const isDark = resolvedAppearance === 'dark';

  // Sync language cleanly whenever Work Flow's topbar toggles `lang`
  useEffect(() => {
    if (lastExternalLangRef.current === lang) return;
    lastExternalLangRef.current = lang;
    const isCurrentlyZh = locale.toLowerCase().startsWith('zh');
    if (lang === 'zh' && !isCurrentlyZh) {
      setLocale('zh-CN');
    } else if (lang === 'en' && isCurrentlyZh) {
      setLocale('en');
    }
  }, [lang, locale, setLocale]);

  const handleSelectLocale = useCallback(
    (nextLocale: AppLocale) => {
      setLocale(nextLocale);
      const nextHostLang: 'zh' | 'en' = nextLocale.toLowerCase().startsWith('zh') ? 'zh' : 'en';
      lastExternalLangRef.current = nextHostLang;
      if (nextHostLang !== lang) {
        onLangChange?.(nextHostLang);
      }
    },
    [lang, onLangChange, setLocale],
  );

  useEffect(() => {
    if (!intent || intent.id === lastConsumedIntentIdRef.current) return;
    lastConsumedIntentIdRef.current = intent.id;
    const targetPage = mapDeepLinkToPageId(intent.page);
    setActive(targetPage);
    if (intent.page === 'mcp-skills' && intent.mcpSkillsSubTab) {
      setMcpSkillsSubTab(intent.mcpSkillsSubTab);
    }
    if (intent.page === 'usage') {
      setUsageNavigation(
        intent.usageSubTab ? { tab: intent.usageSubTab, key: intent.id } : null,
      );
    }
    onConsumeIntent?.();
  }, [intent, onConsumeIntent]);

  useEffect(() => {
    if (!workspaceActive) {
      void closePluginWebview().catch(() => undefined);
    }
  }, [workspaceActive]);

  useLayoutEffect(() => {
    workspaceRef.current?.scrollTo({ top: 0, left: 0, behavior: 'instant' });
  }, [active]);

  useEffect(() => {
    try {
      window.sessionStorage.setItem(ECPA_ACTIVE_PAGE_STORAGE_KEY, String(active));
    } catch {
      // Ignore sessionStorage errors in restricted environments.
    }
  }, [active]);

  const [languageMenuOpen, setLanguageMenuOpen] = useState(false);
  const [themeMenuOpen, setThemeMenuOpen] = useState(false);
  const [privacyMode, setPrivacyMode] = usePrivacyMode();
  const languageMenuRef = useRef<HTMLDivElement>(null);
  const languageButtonRef = useRef<HTMLButtonElement>(null);
  const { status } = useCoreRuntime();
  const coreReady = remote || Boolean(status?.ready);
  const [navElement, setNavElement] = useState<HTMLElement | null>(null);
  const { entries: pluginEntries, plugins: installedPluginList, fetched: pluginEntriesFetched, pluginUpdates } =
    usePluginNavEntries(coreReady, remote ? connection.revision : undefined);
  const pluginEntry = findPluginNavEntry(pluginEntries, active);
  const configManagementAvailable = isTauri() || browserMockEnabled;
  const navPages = pages.filter(
    (page) => page.id !== 'easy' && (page.id !== 'config-management' || configManagementAvailable),
  );
  const { layout: autoPluginLayout, compact: navCompact } = usePluginNavLayout(
    navElement,
    navPages.length,
    pluginEntries.length,
  );
  const [pluginReload, setPluginReload] = useState(0);
  const [pluginNavOverride, setPluginNavOverride] = useState<PluginNavOverride | null>(null);
  useEffect(() => setPluginNavOverride(null), [autoPluginLayout, pluginEntries.length]);
  const pluginNavLayout = navCompact
    ? 'expanded'
    : resolvePluginNavLayout(autoPluginLayout, pluginEntries.length, pluginNavOverride);
  const pluginNavExpanded = pluginNavLayout === 'expanded';
  const pluginChildActive = pluginEntries.some((entry) => entry.route === active);

  useLayoutEffect(() => {
    const row = navElement?.querySelector<HTMLElement>('button.active');
    if (!navElement || !row) return;
    const box = navElement.getBoundingClientRect();
    const rect = row.getBoundingClientRect();
    if (rect.left < box.left || rect.right > box.right) navElement.scrollLeft += rect.left - box.left;
    if (rect.top < box.top) navElement.scrollTop += rect.top - box.top;
    else if (rect.bottom > box.bottom) navElement.scrollTop += rect.bottom - box.bottom;
  }, [navElement, active, pluginEntries.length, pluginNavExpanded]);

  const activePage = pages.find((page) => page.id === active);
  const ActivePage = activePage?.component;
  const selectedLanguage = languageOptions.find((option) => option.value === locale) ?? languageOptions[0];
  const availableUpdateLabel = coreHasUpdate
    ? `${t('kernel.versions.coreCardTitle')}: ${t('kernel.update.available')} ${coreLatest?.version ?? ''}`.trim()
    : '';

  useEffect(() => {
    if (!canOpenAppPage(active, coreReady)) {
      setActive('home');
    }
  }, [active, coreReady, remote]);

  useEffect(() => {
    if (status !== null && !status.ready) void closePluginWebview().catch(() => undefined);
  }, [status]);

  useEffect(() => {
    if (pluginEntriesFetched && isPluginRoute(active) && !pluginEntry) {
      setActive('plugins');
    }
  }, [active, pluginEntry, pluginEntriesFetched]);

  useEffect(() => {
    if (!languageMenuOpen) return undefined;
    const closeFromOutside = (event: PointerEvent) => {
      if (!languageMenuRef.current?.contains(event.target as Node)) {
        setLanguageMenuOpen(false);
      }
    };
    const closeFromKeyboard = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return;
      setLanguageMenuOpen(false);
      languageButtonRef.current?.focus();
    };
    document.addEventListener('pointerdown', closeFromOutside);
    document.addEventListener('keydown', closeFromKeyboard);
    return () => {
      document.removeEventListener('pointerdown', closeFromOutside);
      document.removeEventListener('keydown', closeFromKeyboard);
    };
  }, [languageMenuOpen]);

  const handleLanguageListKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return;
    const options = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>('[role="option"]'));
    if (!options.length) return;
    const current = options.indexOf(document.activeElement as HTMLButtonElement);
    const next =
      event.key === 'Home'
        ? 0
        : event.key === 'End'
          ? options.length - 1
          : event.key === 'ArrowDown'
            ? (Math.max(current, -1) + 1) % options.length
            : (current <= 0 ? options.length : current) - 1;
    event.preventDefault();
    options[next]?.focus();
  };

  const handleConsumeUsageSubTab = useCallback((key: number) => {
    setUsageNavigation((current) => (current?.key === key ? null : current));
  }, []);

  const select = useCallback(
    (pageId: AppPageId) => {
      if ((pageId === 'config-management' && !configManagementAvailable) || !canOpenAppPage(pageId, coreReady)) {
        return;
      }
      setUsageNavigation(null);
      if (pageId !== active) requestAppNavigation(() => setActive(pageId));
      else if (isPluginRoute(pageId)) setPluginReload((value) => value + 1);
    },
    [active, coreReady, configManagementAvailable],
  );

  useEffect(() => {
    const handleNavigate = (event: Event) => {
      const customEvent = event as CustomEvent<AppPageId>;
      if (customEvent.detail) {
        select(customEvent.detail);
      }
    };
    window.addEventListener('app:navigate', handleNavigate);
    return () => window.removeEventListener('app:navigate', handleNavigate);
  }, [select]);

  return (
    <>
      <div className={`app-shell${active === 'easy' ? ' app-shell-easy-mode' : ''}`}>
        {active !== 'easy' ? (
          <aside className="sidebar">
            <div className="sidebar-brand" title={t('app.desktopConsole')}>
              <div className="brand-logo-button" aria-hidden="true">
                <img src="/icon.svg" alt="" className="brand-mark brand-logo" />
              </div>
              <div className="sidebar-brand-text">
                <strong>Work Flow</strong>
                <span>{t('app.desktopConsole')}</span>
              </div>
            </div>

            {switcher}

            <nav
              ref={setNavElement}
              className="nav-section"
              aria-label={t('app.navigation')}
              data-plugin-layout={pluginEntries.length ? pluginNavLayout : undefined}
            >
              {navPages.map((page) => {
                const Icon = page.icon;
                const label = t(page.labelKey);
                const hasPluginChildren = page.id === 'plugins' && pluginEntries.length > 0;
                const isActive =
                  page.id === active || (hasPluginChildren && !pluginNavExpanded && pluginChildActive);
                const locked = !canOpenAppPage(page.id, coreReady);
                const updateIndicator =
                  page.id === 'versions'
                    ? (coreHasUpdate ? 'available' : null)
                    : page.id === 'plugins'
                      ? pluginUpdateIndicatorState(pluginUpdates)
                      : null;
                const updateIndicatorLabel =
                  page.id === 'plugins'
                    ? Object.keys(pluginUpdates).length > 0
                      ? `${t('plugins.updateAvailable')} (${Object.keys(pluginUpdates).length})`
                      : ''
                    : availableUpdateLabel;
                const row = (
                  <button
                    key={page.id}
                    type="button"
                    data-testid={`ecpa-nav-${page.id}`}
                    className={[isActive ? 'active' : '', locked ? 'locked' : ''].filter(Boolean).join(' ')}
                    aria-current={page.id === active ? 'page' : undefined}
                    disabled={locked}
                    title={locked ? `${label} — ${t('app.nav.lockedHint')}` : label}
                    onPointerEnter={() => prefetchEcpaPage(page.id)}
                    onFocus={() => prefetchEcpaPage(page.id)}
                    onClick={() => select(page.id)}
                  >
                    <Icon size={16} strokeWidth={1.75} aria-hidden="true" />
                    <span>{label}</span>
                    {locked ? (
                      <Lock size={12} strokeWidth={1.75} className="nav-lock-icon" aria-hidden="true" />
                    ) : updateIndicator ? (
                      <i
                        className={`nav-update-indicator ${updateIndicator}`}
                        title={updateIndicatorLabel}
                        aria-label={updateIndicatorLabel}
                      />
                    ) : null}
                  </button>
                );
                if (!hasPluginChildren) return row;
                return (
                  <Fragment key={page.id}>
                    <div className="nav-plugin-parent">
                      {row}
                      <PluginNavToggle
                        expanded={pluginNavExpanded}
                        onToggle={() =>
                          setPluginNavOverride({
                            layout: pluginNavExpanded ? 'collapsed' : 'expanded',
                            auto: autoPluginLayout,
                            count: pluginEntries.length,
                          })
                        }
                      />
                    </div>
                    {pluginNavExpanded ? (
                      <PluginNavChildren
                        entries={pluginEntries}
                        active={active}
                        locked={!coreReady}
                        onSelect={(route) => select(route as AppPageId)}
                      />
                    ) : null}
                  </Fragment>
                );
              })}
            </nav>

            <div className="sidebar-bottom">
              <div className="sidebar-links">
                <button
                  type="button"
                  className="sidebar-link sidebar-easy-entry"
                  title={t('app.nav.easy')}
                  onPointerEnter={() => prefetchEcpaPage('easy')}
                  onFocus={() => prefetchEcpaPage('easy')}
                  onClick={() => select('easy')}
                >
                  <Sprout size={16} strokeWidth={1.75} aria-hidden="true" />
                  <span>{t('app.nav.easy')}</span>
                </button>
              </div>

              <div className="sidebar-utility">
                <div ref={languageMenuRef} className="sidebar-language">
                  <button
                    ref={languageButtonRef}
                    type="button"
                    className="sidebar-language-trigger"
                    aria-label={t('app.language')}
                    title={t('app.language')}
                    aria-haspopup="listbox"
                    aria-expanded={languageMenuOpen}
                    aria-controls="sidebar-language-list"
                    onClick={() => {
                      setThemeMenuOpen(false);
                      setLanguageMenuOpen((open) => !open);
                    }}
                    onKeyDown={(event) => {
                      if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
                      event.preventDefault();
                      setThemeMenuOpen(false);
                      setLanguageMenuOpen(true);
                      window.requestAnimationFrame(() => {
                        const options = languageMenuRef.current?.querySelectorAll<HTMLButtonElement>('[role="option"]');
                        options?.[event.key === 'ArrowUp' ? options.length - 1 : 0]?.focus();
                      });
                    }}
                  >
                    <Languages size={16} strokeWidth={1.75} aria-hidden="true" />
                    <span lang={selectedLanguage.value}>{selectedLanguage.nativeLabel}</span>
                    <ChevronsUpDown size={12} strokeWidth={1.75} aria-hidden="true" />
                  </button>
                  {languageMenuOpen ? (
                    <div
                      id="sidebar-language-list"
                      className="sidebar-language-list"
                      data-theme-surface="overlay"
                      role="listbox"
                      aria-label={t('app.language')}
                      onKeyDown={handleLanguageListKeyDown}
                    >
                      {languageOptions.map((option) => {
                        const selected = option.value === locale;
                        return (
                          <button
                            key={option.value}
                            type="button"
                            className={selected ? 'selected' : ''}
                            role="option"
                            aria-selected={selected}
                            onClick={() => {
                              handleSelectLocale(option.value);
                              setLanguageMenuOpen(false);
                              window.requestAnimationFrame(() => languageButtonRef.current?.focus());
                            }}
                          >
                            <span lang={option.value}>{option.nativeLabel}</span>
                            {selected ? <Check size={14} strokeWidth={2} aria-hidden="true" /> : null}
                          </button>
                        );
                      })}
                    </div>
                  ) : null}
                </div>

                <div className="sidebar-utility-actions">
                  <button
                    type="button"
                    className={`sidebar-privacy-toggle${privacyMode ? ' active' : ''}`}
                    aria-pressed={privacyMode}
                    aria-label={t('app.privacy.label')}
                    title={t(privacyMode ? 'app.privacy.disable' : 'app.privacy.enable')}
                    onClick={() => setPrivacyMode(!privacyMode)}
                  >
                    {privacyMode ? (
                      <EyeOff size={14} strokeWidth={1.75} aria-hidden="true" />
                    ) : (
                      <Eye size={14} strokeWidth={1.75} aria-hidden="true" />
                    )}
                  </button>
                  <ThemeSelector
                    value={theme}
                    onChange={setTheme}
                    open={themeMenuOpen}
                    onOpenChange={(open) => {
                      setThemeMenuOpen(open);
                      if (open) setLanguageMenuOpen(false);
                    }}
                  />
                </div>
              </div>
            </div>
          </aside>
        ) : null}

        <div id="app-workspace" className="workspace" ref={workspaceRef} data-overlay-scrollbars>
          <main className="content" key={`${connection.remoteActive}:${connection.revision}`}>
            <div key={String(active)} className="ecpa-page-stage">
              <Suspense fallback={<p role="status">{t('common.loading')}</p>}>
                {active === 'mcp-skills' ? (
                  <McpSkillsPage
                    subTab={mcpSkillsSubTab}
                    onSubTabChange={setMcpSkillsSubTab}
                    isDark={isDark}
                    renderSkillsWorkbenchView={renderSkillsWorkbenchView}
                  />
                ) : active === 'config-management' && configManagementAvailable ? (
                  <ConfigManagementPage
                    revision={connection.revision}
                    remote={remote || connection.remoteSelected || connection.needsRepair}
                    preview={browserMockEnabled}
                    reconnect={() => openConnection(connection.endpoint ?? '')}
                  />
                ) : connection.needsRepair ? (
                  <p role="alert">{t('remote.error.profileInvalid')}</p>
                ) : !canOpenAppPage(active, coreReady) ? (
                  <CoreLockedPage />
                ) : pluginEntry ? (
                  <PluginResourcePage key={pluginEntry.route} entry={pluginEntry} reloadToken={pluginReload} />
                ) : ActivePage ? (
                  active === 'easy' ? (
                    <EasyModePage
                      onExit={() => select('home')}
                      theme={theme}
                      setTheme={setTheme}
                      locale={locale}
                      setLocale={handleSelectLocale}
                    />
                  ) : active === 'versions' ? (
                    <VersionManagementPage />
                  ) : ActivePage === PluginsPage ? (
                    <PluginsPage
                      discoveredPlugins={installedPluginList}
                      discoveredUpdates={pluginUpdates}
                      onPluginUpdatesResolved={forgetUpdatedPlugins}
                    />
                  ) : ActivePage === UsageRecordsPage ? (
                    <UsageRecordsPage
                      subTab={usageNavigation?.tab}
                      subTabRequestKey={usageNavigation?.key}
                      onConsumeSubTab={handleConsumeUsageSubTab}
                    />
                  ) : (
                    <ActivePage />
                  )
                ) : null}
              </Suspense>
            </div>
          </main>
        </div>
      </div>

      <WorkspaceScrollbars viewportRef={workspaceRef} viewportId="app-workspace" />
    </>
  );
}

function CoreLockedPage() {
  const { t } = useI18n();
  return (
    <section className="page core-locked-page">
      <EmptyState variant="box" icon={<ServerCog size={26} />} title={t('app.coreRequired.title')}>
        {t('app.coreRequired.description')}
      </EmptyState>
    </section>
  );
}

const DEFAULT_FALLBACK_CONNECTION: CpaConnection = {
  remoteActive: false,
  remoteSelected: false,
  endpoint: null,
  needsRepair: false,
  revision: 0,
};

function EmbeddedShell({
  active,
  lang,
  onLangChange,
  intent,
  onConsumeIntent,
  renderSkillsWorkbenchView,
  initialConnection,
  browserMockEnabled,
}: EcpaWorkspaceProps & {
  initialConnection?: CpaConnection;
  browserMockEnabled: boolean;
}) {
  const { t } = useI18n();
  const [connection, setConnection] = useState<CpaConnection | undefined>(initialConnection);
  const [connectionDraft, setConnectionDraft] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    if (initialConnection) {
      setConnection(initialConnection);
      return;
    }
    let cancelled = false;
    void getCpaConnection()
      .then((next) => {
        if (!cancelled) setConnection(next);
      })
      .catch(() => {
        if (!cancelled) {
          if (browserMockEnabled) {
            setConnection(DEFAULT_FALLBACK_CONNECTION);
          } else {
            setFailed(true);
          }
        }
      });
    return () => {
      cancelled = true;
    };
  }, [attempt, browserMockEnabled, initialConnection]);

  const openConnection = (endpoint = '') => setConnectionDraft(endpoint);
  const closeConnection = () => setConnectionDraft(null);

  if (!connection) {
    return (
      <main className="cpa-remote-workspace">
        <p role={failed ? 'alert' : 'status'}>{t(failed ? 'remote.error.unknown' : 'remote.loading')}</p>
        {failed ? (
          <button
            type="button"
            className="secondary-button"
            onClick={() => {
              setFailed(false);
              setAttempt((value) => value + 1);
            }}
          >
            {t('remote.retry')}
          </button>
        ) : null}
      </main>
    );
  }

  return (
    <>
      <AppUpdateProvider enabled={false}>
        <CoreRuntimeProvider targetRevision={connection.remoteActive ? connection.revision : undefined}>
          <CoreUpdateProvider enabled={!connection.remoteActive && !browserMockEnabled}>
            <CpaWorkspaceTarget connection={connection} openConnection={openConnection} onChange={setConnection}>
              {(switcher) => (
                <EmbeddedAppContent
                  active={active}
                  lang={lang}
                  onLangChange={onLangChange}
                  connection={connection}
                  switcher={switcher}
                  browserMockEnabled={browserMockEnabled}
                  openConnection={openConnection}
                  intent={intent}
                  onConsumeIntent={onConsumeIntent}
                  renderSkillsWorkbenchView={renderSkillsWorkbenchView}
                />
              )}
            </CpaWorkspaceTarget>
          </CoreUpdateProvider>
        </CoreRuntimeProvider>
      </AppUpdateProvider>
      {connectionDraft !== null ? (
        <CpaConnectionDialog
          initialEndpoint={connectionDraft}
          connection={connection}
          close={closeConnection}
          onChange={setConnection}
        />
      ) : null}
    </>
  );
}

export function EcpaWorkspace(props: EcpaWorkspaceProps): JSX.Element {
  const [ready, setReady] = useState(false);
  const [initialConnection, setInitialConnection] = useState<CpaConnection | undefined>(undefined);
  const [browserMockEnabled, setBrowserMockEnabled] = useState(false);

  const attachHostRef = useCallback((node: HTMLDivElement | null) => {
    setEcpaHostElement(node);
    if (node) {
      // Only re-apply if the theme controller has already been initialized after
      // `initializeThemePreferences()` loaded `theme-selection.json`.
      reapplyActiveTheme();
    }
  }, []);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      const mockActive = await ensureEcpaBrowserMock();
      const connection = await getCpaConnection().catch(() =>
        mockActive ? DEFAULT_FALLBACK_CONNECTION : undefined,
      );
      await initializeWindowActivity().catch(() => undefined);
      await Promise.all([
        initializeUsagePreferences().catch(() => undefined),
        initializeThemePreferences().catch(() => undefined),
        initializePrivacyMode().catch(() => undefined),
      ]);
      if (mockActive) {
        void reloadCustomThemes().catch(() => undefined);
      }
      // Initialize theme AFTER `initializeThemePreferences()` has loaded the saved selection!
      const themeController = initializeTheme();
      themeController.syncFromEnvironment();
      if (!cancelled) {
        setBrowserMockEnabled(mockActive || isEmbeddedBrowserMock());
        setInitialConnection(connection);
        setReady(true);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    setEmbeddedHostActive(props.active);
    if (props.active && ready) {
      reapplyActiveTheme();
    }
  }, [props.active, ready]);

  useEffect(() => {
    return () => {
      setEmbeddedHostActive(false);
    };
  }, []);

  return (
    <div
      ref={attachHostRef}
      className="ecpa-embed-root"
      data-testid="ecpa-embed-root"
      data-ecpa-active={props.active ? 'true' : 'false'}
    >
      {ready ? (
        <I18nProvider syncNativeLocale={!browserMockEnabled && initialConnection?.remoteActive === false}>
          <AppErrorBoundary>
            <EmbeddedShell
              {...props}
              initialConnection={initialConnection}
              browserMockEnabled={browserMockEnabled}
            />
          </AppErrorBoundary>
        </I18nProvider>
      ) : (
        <div className="ecpa-embed-loading" role="status">
          {props.lang === 'zh' ? '正在加载 AI 模型代理…' : 'Loading AI Proxy…'}
        </div>
      )}
    </div>
  );
}

export default EcpaWorkspace;
