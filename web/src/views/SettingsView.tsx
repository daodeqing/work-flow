import { useEffect, useRef, useState, type FormEvent } from 'react';
import {
  ChevronDown,
  ChevronRight,
  Copy,
  ExternalLink,
  GitBranch,
  Globe,
  Link2,
  Pause,
  Play,
  RefreshCw,
  Save,
  Server,
  ShieldCheck,
  Smartphone,
  Sparkles,
  Unlink,
} from 'lucide-react';
import { toast } from 'sonner';
import { ApiClientError, hubApi, openExternalUrl } from '../api/client';
import { OssCryptoKeyIcon } from '../assets/oss-icons';
import { RemoteServersCard } from '../components/settings/RemoteServersCard';
import { Button, MorphButton, StretchToggle } from '../components/ui/Button';
import { LottieSyncBeacon } from '../components/ui/LottieMicro';
import { ViewSkeleton } from '../components/ui/Skeleton';
import { useCardStagger } from '../components/ui/motion';
import { useFieldShake } from '../hooks/useFieldShake';
import { useI18n } from '../i18n';
import type {
  AppSettingsDto,
  GitHubAccountStatusDto,
  GitHubAuthOptionsDto,
  GitHubAutoMatchResponse,
  GitHubOAuthFlowStatusDto,
  HealthResponse,
  McpTargetClient,
  WatcherStatusDto,
} from '../types/api';

const MCP_CLIENTS: { id: McpTargetClient; label: string }[] = [
  { id: 'antigravity', label: 'Antigravity' },
  { id: 'codex', label: 'ChatGPT (Codex)' },
  { id: 'claude', label: 'Claude' },
];

function formatSyncTime(iso: string | null | undefined, lang: 'zh' | 'en'): string {
  if (!iso) return lang === 'zh' ? '尚未同步' : 'Not yet';
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return iso.slice(0, 19);
  const diffSec = Math.max(0, Math.floor((Date.now() - ts) / 1000));
  if (diffSec < 60) return lang === 'zh' ? '刚刚' : 'Just now';
  const mins = Math.floor(diffSec / 60);
  if (mins < 60) return lang === 'zh' ? `${mins} 分钟前` : `${mins}m ago`;
  const hrs = Math.floor(mins / 60);
  return lang === 'zh' ? `${hrs} 小时前` : `${hrs}h ago`;
}

interface SettingsViewProps {
  initialSettings?: AppSettingsDto | null;
  initialHealth?: HealthResponse | null;
  initialWatcherStatus?: WatcherStatusDto | null;
  onWatcherStatusChange?: (next: WatcherStatusDto) => void;
  onNotice: (msg: string) => void;
  onRefresh: () => void;
  onOpenMobileView?: () => void;
}

export function SettingsView({
  initialSettings,
  initialHealth,
  initialWatcherStatus,
  onWatcherStatusChange,
  onNotice,
  onRefresh,
  onOpenMobileView,
}: SettingsViewProps) {
  const { tx, lang, toggleLang } = useI18n();
  const [settings, setSettings] = useState<AppSettingsDto | null>(initialSettings ?? null);
  const [health, setHealth] = useState<HealthResponse | null>(initialHealth ?? null);
  const [watcher, setWatcher] = useState<WatcherStatusDto | null>(initialWatcherStatus ?? null);

  const [staleDays, setStaleDays] = useState(() =>
    initialSettings ? String(initialSettings.stale_days) : '7',
  );
  const [relayUrl, setRelayUrl] = useState(() => initialSettings?.relay_url ?? '');
  const [t3ExportDir, setT3ExportDir] = useState(() => initialSettings?.t3_export_dir ?? '');
  const [oauthClientIdInput, setOauthClientIdInput] = useState(
    () => initialSettings?.github_oauth_client_id ?? '',
  );
  const [saveStatus, setSaveStatus] = useState<'idle' | 'loading' | 'success'>('idle');
  const [advSaveStatus, setAdvSaveStatus] = useState<'idle' | 'loading' | 'success'>('idle');
  const [initialLoading, setInitialLoading] = useState(() => !initialSettings || !initialHealth);

  // Collapsible low-frequency sections (default collapsed for visual calm)
  const [ghAdvancedOpen, setGhAdvancedOpen] = useState(false);
  const [advancedOpen, setAdvancedOpen] = useState(false);

  // Watcher controls
  const [syncingWatcher, setSyncingWatcher] = useState(false);
  const [togglingWatcher, setTogglingWatcher] = useState(false);

  // MCP registration controls
  const [mcpClients, setMcpClients] = useState<Set<McpTargetClient>>(
    new Set(['antigravity', 'codex', 'claude']),
  );
  const [mcpBackupId, setMcpBackupId] = useState<string | undefined>(undefined);

  // GitHub browser login / gh CLI / PAT state
  const [ghStatus, setGhStatus] = useState<GitHubAccountStatusDto | null>(null);
  const [ghAuthOpts, setGhAuthOpts] = useState<GitHubAuthOptionsDto | null>(null);
  const [ghFlow, setGhFlow] = useState<GitHubOAuthFlowStatusDto | null>(null);
  const [ghTokenInput, setGhTokenInput] = useState('');
  const [ghBusy, setGhBusy] = useState(false);
  const [ghStartingOAuth, setGhStartingOAuth] = useState(false);
  const [ghCliConnecting, setGhCliConnecting] = useState(false);
  const [ghMatching, setGhMatching] = useState(false);
  const [ghMatchRes, setGhMatchRes] = useState<GitHubAutoMatchResponse | null>(null);
  const [relayTokenMissingWarn, setRelayTokenMissingWarn] = useState(false);

  const { fieldClass, triggerError, clearError } = useFieldShake<
    'ghToken' | 'staleDays' | 'relayUrl'
  >();

  useEffect(() => {
    if (initialWatcherStatus) {
      setWatcher(initialWatcherStatus);
    }
  }, [initialWatcherStatus]);

  useEffect(() => {
    if (saveStatus !== 'success') return;
    const t = window.setTimeout(() => setSaveStatus('idle'), 1400);
    return () => window.clearTimeout(t);
  }, [saveStatus]);

  useEffect(() => {
    if (advSaveStatus !== 'success') return;
    const t = window.setTimeout(() => setAdvSaveStatus('idle'), 1400);
    return () => window.clearTimeout(t);
  }, [advSaveStatus]);

  useEffect(() => {
    let active = true;
    Promise.all([
      hubApi.getSettings(),
      hubApi.getHealth(),
      hubApi.getGitHubStatus().catch(() => null),
      hubApi.getGitHubAuthOptions().catch(() => null),
      hubApi.getWatcherStatus().catch(() => null),
    ])
      .then(([s, h, gh, authOpts, w]) => {
        if (!active) return;
        setSettings(s);
        setHealth(h);
        if (gh) setGhStatus(gh);
        if (authOpts) setGhAuthOpts(authOpts);
        if (w) {
          setWatcher(w);
          onWatcherStatusChange?.(w);
        }
        setStaleDays(String(s.stale_days));
        setRelayUrl(s.relay_url ?? '');
        setT3ExportDir(s.t3_export_dir ?? '');
        setOauthClientIdInput(s.github_oauth_client_id ?? '');
      })
      .catch((err) => {
        if (!active) return;
        toast.error(err instanceof Error ? err.message : tx('加载设置失败', 'Failed to load settings'));
      })
      .finally(() => {
        if (active) setInitialLoading(false);
      });
    return () => {
      active = false;
    };
  }, [onWatcherStatusChange, tx]);

  // Poll active GitHub browser Device Flow ONLY while status === 'pending'
  useEffect(() => {
    if (!ghFlow || ghFlow.status !== 'pending') return;
    let active = true;
    const intervalMs = Math.max(2000, (ghFlow.interval_sec || 3) * 1000);
    const timer = window.setInterval(() => {
      if (document.hidden) return;
      void hubApi
        .getGitHubOAuthStatus(ghFlow.flow_id)
        .then((next) => {
          if (!active) return;
          setGhFlow(next);
          if (next.status === 'completed') {
            if (next.account) setGhStatus(next.account);
            const matchedMsg =
              next.matched_count && next.matched_count > 0
                ? tx(` · 已匹配 ${next.matched_count} 个项目`, ` · matched ${next.matched_count}`)
                : '';
            onNotice(
              tx(
                `GitHub 已连接 (@${next.account?.username ?? ''})${matchedMsg}`,
                `GitHub connected (@${next.account?.username ?? ''})${matchedMsg}`,
              ),
            );
            onRefresh();
            window.setTimeout(() => {
              if (active) setGhFlow(null);
            }, 900);
          } else if (next.status === 'failed' || next.status === 'expired') {
            toast.error(
              next.error ||
                tx('GitHub 浏览器登录未完成，请重试', 'GitHub browser login did not complete'),
            );
          }
        })
        .catch(() => {
          // transient poll failure; retry on next tick
        });
    }, intervalMs);

    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [ghFlow, onNotice, onRefresh, tx]);

  const handleStartBrowserOAuth = async () => {
    setGhStartingOAuth(true);
    try {
      const flow = await hubApi.startGitHubOAuth({ open_browser: true });
      setGhFlow(flow);
      if (flow.user_code) {
        await navigator.clipboard?.writeText(flow.user_code).catch(() => undefined);
        onNotice(
          tx(
            `已复制授权码 ${flow.user_code}，请在浏览器粘贴确认`,
            `Copied code ${flow.user_code}; confirm in browser`,
          ),
        );
      }
    } catch (err) {
      toast.error(
        err instanceof Error
          ? err.message
          : tx('启动浏览器登录失败', 'Failed to start browser login'),
      );
    } finally {
      setGhStartingOAuth(false);
    }
  };

  const handleCancelOAuth = async () => {
    if (!ghFlow) return;
    try {
      await hubApi.cancelGitHubOAuth(ghFlow.flow_id);
    } catch {
      // ignore if already finished
    }
    setGhFlow(null);
  };

  const handleConnectGhCli = async () => {
    setGhCliConnecting(true);
    try {
      const next = await hubApi.connectGitHubCli();
      setGhStatus(next);
      setGhFlow(null);
      setGhMatchRes(null);
      onNotice(
        tx(
          `已一键关联本机 @${next.username ?? ''}`,
          `Connected local @${next.username ?? ''}`,
        ),
      );
      onRefresh();
    } catch (err) {
      toast.error(
        err instanceof Error
          ? err.message
          : tx('关联本机 GitHub 失败', 'Failed to import gh CLI session'),
      );
    } finally {
      setGhCliConnecting(false);
    }
  };

  const handleSaveGitHubToken = async (e: FormEvent) => {
    e.preventDefault();
    const tok = ghTokenInput.trim();
    if (!tok) {
      const msg = tx('请输入 GitHub PAT 令牌', 'Enter GitHub PAT token');
      triggerError('ghToken', msg);
      toast.error(msg);
      return;
    }
    setGhBusy(true);
    try {
      const next = await hubApi.saveGitHubToken(tok);
      setGhStatus(next);
      setGhTokenInput('');
      clearError('ghToken');
      setGhMatchRes(null);
      onNotice(
        tx(
          `GitHub 已连接 (@${next.username ?? ''})`,
          `GitHub connected (@${next.username ?? ''})`,
        ),
      );
      onRefresh();
    } catch (err) {
      const msg = err instanceof Error ? err.message : tx('连接 GitHub 失败', 'GitHub connect failed');
      triggerError('ghToken', msg);
      toast.error(msg);
    } finally {
      setGhBusy(false);
    }
  };

  const handleSaveOAuthClientId = async () => {
    setGhBusy(true);
    try {
      const updated = await hubApi.updateSettings({
        github_oauth_client_id: oauthClientIdInput.trim(),
      });
      setSettings(updated);
      const opts = await hubApi.getGitHubAuthOptions().catch(() => null);
      if (opts) setGhAuthOpts(opts);
      onNotice(tx('OAuth Client ID 已保存', 'OAuth Client ID saved'));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('保存失败', 'Save failed'));
    } finally {
      setGhBusy(false);
    }
  };

  const handleDisconnectGitHub = async () => {
    setGhBusy(true);
    try {
      const next = await hubApi.clearGitHubToken();
      setGhStatus(next);
      setGhMatchRes(null);
      setGhFlow(null);
      onNotice(tx('已断开 GitHub', 'GitHub disconnected'));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('断开失败', 'Disconnect failed'));
    } finally {
      setGhBusy(false);
    }
  };

  const handleAutoMatchGitHub = async () => {
    setGhMatching(true);
    try {
      const res = await hubApi.autoMatchGitHub();
      setGhMatchRes(res);
      const nextStatus = await hubApi.getGitHubStatus().catch(() => null);
      if (nextStatus) setGhStatus(nextStatus);
      onNotice(
        tx(
          `已匹配 ${res.matched.length} 个项目`,
          `Matched ${res.matched.length} project(s)`,
        ),
      );
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('匹配项目失败', 'Auto-match failed'));
    } finally {
      setGhMatching(false);
    }
  };

  const handleTriggerSync = async () => {
    setSyncingWatcher(true);
    try {
      const next = await hubApi.triggerAutoSync();
      setWatcher(next);
      onWatcherStatusChange?.(next);
      onNotice(
        tx(
          `同步完成（${next.last_indexed_files} 条会话更新）`,
          `Synced (${next.last_indexed_files} sessions updated)`,
        ),
      );
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('手动同步失败', 'Manual sync failed'));
    } finally {
      setSyncingWatcher(false);
    }
  };

  const handleToggleWatcher = async () => {
    setTogglingWatcher(true);
    try {
      const nextPaused = !(watcher?.paused ?? false);
      const next = await hubApi.toggleAutoSyncWatcher(nextPaused);
      setWatcher(next);
      onWatcherStatusChange?.(next);
      onNotice(
        nextPaused
          ? tx('已暂停自动监听', 'Auto-sync paused')
          : tx('已恢复实时监听', 'Auto-sync resumed'),
      );
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('切换监听失败', 'Failed to toggle watcher'));
    } finally {
      setTogglingWatcher(false);
    }
  };

  const handleSavePrefs = async (e: FormEvent) => {
    e.preventDefault();
    const rawDays = staleDays.trim();
    const parsedDays = Number.parseInt(rawDays, 10);
    if (!rawDays || !/^\d+$/.test(rawDays) || !Number.isFinite(parsedDays) || parsedDays < 1 || parsedDays > 365) {
      const msg = tx('停滞预警天数需为 1–365 的整数', 'Stalled days must be 1–365');
      triggerError('staleDays', msg);
      toast.error(msg);
      return;
    }
    setSaveStatus('loading');
    try {
      const updated = await hubApi.updateSettings({ stale_days: parsedDays });
      setSettings(updated);
      clearError('staleDays');
      setSaveStatus('success');
      onNotice(tx('偏好已保存', 'Preferences saved'));
      onRefresh();
    } catch (err) {
      setSaveStatus('idle');
      toast.error(err instanceof Error ? err.message : tx('保存失败', 'Save failed'));
    }
  };

  const validateRelayUrlValue = (raw: string): string | null => {
    const trimmed = raw.trim();
    if (!trimmed) {
      return tx('请输入中继地址 (Relay URL)', 'Relay URL is required');
    }
    try {
      const u = new URL(trimmed);
      if (u.protocol !== 'http:' && u.protocol !== 'https:') {
        return tx('中继地址须以 http:// 或 https:// 开头', 'Relay URL must start with http:// or https://');
      }
      return null;
    } catch {
      return tx('请输入有效的中继 URL', 'Enter a valid Relay URL');
    }
  };

  const handleSaveAdvanced = async (e: FormEvent) => {
    e.preventDefault();
    const trimmedRelay = relayUrl.trim();
    const trimmedExport = t3ExportDir.trim();
    const prevExport = (settings?.t3_export_dir ?? '').trim();
    const updatingOnlyExport = Boolean(trimmedExport) && trimmedExport !== prevExport && !trimmedRelay;
    if (!updatingOnlyExport) {
      const urlErr = validateRelayUrlValue(trimmedRelay);
      if (urlErr) {
        triggerError('relayUrl', urlErr);
        toast.error(urlErr);
        return;
      }
    }
    setAdvSaveStatus('loading');
    try {
      const updated = await hubApi.updateSettings({
        relay_url: trimmedRelay,
        t3_export_dir: trimmedExport,
      });
      setSettings(updated);
      clearError('relayUrl');
      setRelayTokenMissingWarn(false);
      setAdvSaveStatus('success');
      onNotice(tx('高级设置已保存', 'Advanced settings saved'));
      onRefresh();
    } catch (err) {
      setAdvSaveStatus('idle');
      toast.error(err instanceof Error ? err.message : tx('保存设置失败', 'Failed to save settings'));
    }
  };

  const handleRelaySync = async (): Promise<boolean> => {
    const effectiveRelay = relayUrl.trim() || (settings?.relay_url ?? '').trim();
    const urlErr = validateRelayUrlValue(effectiveRelay);
    if (urlErr) {
      setAdvancedOpen(true);
      triggerError('relayUrl', urlErr);
      toast.error(urlErr);
      return false;
    }
    if (settings && !settings.relay_token_configured) {
      setAdvancedOpen(true);
      setRelayTokenMissingWarn(true);
      toast.error(tx('请先在环境或服务配置中设置中继口令 (WP_RELAY_TOKEN)', 'Relay token is required (WP_RELAY_TOKEN)'));
      return false;
    }
    setRelayTokenMissingWarn(false);
    try {
      const res = await hubApi.relaySyncNow();
      onNotice(
        tx(
          `同步完成：拉取 ${res.pulled_ideas} 条灵感，推送 ${res.pushed_projects} 个项目`,
          `Relay synced: ${res.pulled_ideas} ideas, ${res.pushed_projects} projects`,
        ),
      );
      onRefresh();
      return true;
    } catch (err) {
      const msg = err instanceof Error ? err.message : tx('中继同步失败', 'Relay sync failed');
      if (err instanceof ApiClientError && (err.status === 400 || err.status === 501)) {
        if (/url/i.test(msg)) triggerError('relayUrl', msg);
        if (/token|口令/i.test(msg)) setRelayTokenMissingWarn(true);
      }
      toast.error(msg);
      return false;
    }
  };

  const handleMcpRegister = async (): Promise<boolean> => {
    const list = Array.from(mcpClients);
    if (list.length === 0) {
      toast.error(tx('请至少选择一个目标客户端', 'Select at least one client'));
      return false;
    }
    try {
      const res = await hubApi.registerMcp(list);
      setMcpBackupId(res.backup_id);
      onNotice(
        tx(
          `MCP 注册完成（${res.modified_files.length} 文件）`,
          `MCP registered (${res.modified_files.length} files)`,
        ),
      );
      return true;
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('MCP 注册失败', 'MCP registration failed'));
      return false;
    }
  };

  const handleMcpRollback = async () => {
    try {
      const res = await hubApi.rollbackMcp(mcpBackupId);
      onNotice(
        tx(
          `MCP 回滚已恢复 ${res.restored_files.length} 个配置文件`,
          `MCP rollback restored ${res.restored_files.length} files`,
        ),
      );
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('MCP 回滚失败', 'MCP rollback failed'));
    }
  };

  const rssMb =
    health && Number.isFinite(health.rss_bytes)
      ? (health.rss_bytes / (1024 * 1024)).toFixed(1)
      : '0.0';

  const watcherPaused = Boolean(watcher?.paused || watcher?.enabled === false);
  const rootRef = useRef<HTMLDivElement>(null);
  useCardStagger(rootRef, '.stagger-card', initialLoading ? 'loading' : 'ready');

  if (initialLoading && !settings) {
    return (
      <ViewSkeleton
        variant="settings"
        label={tx('正在加载设置…', 'Loading settings...')}
      />
    );
  }

  return (
    <div ref={rootRef} className="space-y-5">
      <div className="flex min-h-[40px] flex-wrap items-center justify-between gap-3">
        <h1 className="text-[22px] font-semibold leading-tight tracking-[-0.025em] text-[#0F172A]">
          {tx('设置', 'Settings')}
        </h1>
      </div>

      {/* 1. Primary Top Card: GitHub Account Connection */}
      <section
        data-testid="settings-github-card"
        className="stagger-card surface-card rounded-2xl p-6 space-y-4"
      >
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex flex-wrap items-center gap-2.5">
            <GitBranch className="h-4.5 w-4.5 text-[#0F172A]" />
            <h2 className="text-[16px] font-semibold text-[#0F172A]">
              {tx('GitHub 账号连接', 'GitHub Account')}
            </h2>
            {ghStatus?.connected ? (
              <span className="inline-flex items-center gap-1.5 rounded-full border border-[#A7F3D0] bg-[#ECFDF5] px-2.5 py-0.5 text-[12px] font-semibold text-[#047857]">
                <span>@{ghStatus.username || 'github'}</span>
                <span className="text-[#059669]/75 tabular-nums">
                  · {tx(`${ghStatus.cached_repos_count} 仓库`, `${ghStatus.cached_repos_count} repos`)}
                </span>
              </span>
            ) : (
              <span className="rounded-full border border-[#E5E9F0] bg-[#F8FAFC] px-2.5 py-0.5 text-[12px] font-medium text-[#64748B]">
                {tx('未连接', 'Not connected')}
              </span>
            )}
          </div>

          <div className="flex flex-wrap items-center gap-2">
            {ghStatus?.connected ? (
              <>
                <Button
                  type="button"
                  data-testid="github-auto-match-btn"
                  variant="primary"
                  size="sm"
                  loading={ghMatching}
                  leadingIcon={<Sparkles className="h-3.5 w-3.5" />}
                  onClick={() => void handleAutoMatchGitHub()}
                >
                  {tx('自动匹配项目', 'Auto Match')}
                </Button>
                <Button
                  type="button"
                  data-testid="github-disconnect-btn"
                  variant="secondary"
                  size="sm"
                  disabled={ghBusy}
                  leadingIcon={<Unlink className="h-3.5 w-3.5" />}
                  onClick={() => void handleDisconnectGitHub()}
                >
                  {tx('断开', 'Disconnect')}
                </Button>
              </>
            ) : (
              <>
                <Button
                  type="button"
                  data-testid="github-oauth-start-btn"
                  variant="primary"
                  size="sm"
                  loading={ghStartingOAuth}
                  disabled={ghCliConnecting || ghFlow?.status === 'pending'}
                  leadingIcon={<ExternalLink className="h-3.5 w-3.5" />}
                  onClick={() => void handleStartBrowserOAuth()}
                >
                  {tx('打开浏览器登录', 'Browser Sign In')}
                </Button>
                {ghAuthOpts?.gh_cli_logged_in && ghAuthOpts.gh_cli_username && (
                  <Button
                    type="button"
                    data-testid="github-connect-gh-btn"
                    variant="secondary"
                    size="sm"
                    loading={ghCliConnecting}
                    disabled={ghStartingOAuth}
                    leadingIcon={<Link2 className="h-3.5 w-3.5 text-[#2563EB]" />}
                    onClick={() => void handleConnectGhCli()}
                  >
                    {tx(
                      `关联 @${ghAuthOpts.gh_cli_username}`,
                      `Use @${ghAuthOpts.gh_cli_username}`,
                    )}
                  </Button>
                )}
              </>
            )}
          </div>
        </div>

        {/* Active Device Flow verification panel */}
        {ghFlow && ghFlow.status === 'pending' && (
          <div
            data-testid="github-oauth-pending-box"
            className="panel-enter rounded-xl border border-[#BFDBFE] bg-[#F5F9FF] p-4 space-y-3"
          >
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="space-y-0.5">
                <div className="text-[13px] font-semibold text-[#0F172A]">
                  {tx('在浏览器粘贴下方授权码并确认', 'Paste this code in your browser to authorize')}
                </div>
                <div className="text-[12px] text-[#475569]">
                  {tx(
                    '授权完成后将自动绑定账号并匹配本地项目。',
                    'Work Flow will connect your account and match repositories automatically.',
                  )}
                </div>
              </div>

              <div className="flex items-center gap-2">
                {ghFlow.user_code && (
                  <span
                    data-testid="github-oauth-user-code"
                    className="rounded-lg border border-[#93C5FD] bg-white px-3.5 py-1.5 font-mono text-[18px] font-bold tracking-[0.12em] text-[#1D4ED8] select-all"
                  >
                    {ghFlow.user_code}
                  </span>
                )}
                {ghFlow.user_code && (
                  <Button
                    type="button"
                    variant="secondary"
                    size="xs"
                    leadingIcon={<Copy className="h-3.5 w-3.5" />}
                    onClick={() => {
                      if (ghFlow.user_code) {
                        void navigator.clipboard?.writeText(ghFlow.user_code).catch(() => undefined);
                        onNotice(tx('已复制授权码', 'Code copied'));
                      }
                    }}
                  >
                    {tx('复制码', 'Copy')}
                  </Button>
                )}
              </div>
            </div>

            <div className="flex flex-wrap items-center justify-between gap-2 pt-1 text-[12px]">
              <a
                href={ghFlow.verification_uri}
                target="_blank"
                rel="noreferrer"
                onClick={(e) => {
                  e.preventDefault();
                  void openExternalUrl(ghFlow.verification_uri);
                }}
                className="inline-flex items-center gap-1 font-medium text-[#2563EB] hover:underline"
              >
                <span>{ghFlow.verification_uri}</span>
                <ExternalLink className="h-3 w-3" />
              </a>
              <Button
                type="button"
                data-testid="github-oauth-cancel-btn"
                variant="ghost"
                size="xs"
                onClick={() => void handleCancelOAuth()}
              >
                {tx('取消', 'Cancel')}
              </Button>
            </div>
          </div>
        )}

        {ghMatchRes && (
          <div className="panel-enter rounded-xl border border-[#E5E9F0] bg-[#FAFBFD] px-3.5 py-2.5 text-[12.5px] space-y-1.5">
            <div className="font-semibold text-[#0F172A]">
              {tx(
                `新关联 ${ghMatchRes.matched.length} 项 · 已绑定 ${ghMatchRes.already_linked} 项 · 未匹配 ${ghMatchRes.unmatched} 项`,
                `Linked ${ghMatchRes.matched.length} · Existing ${ghMatchRes.already_linked} · Unmatched ${ghMatchRes.unmatched}`,
              )}
            </div>
            {ghMatchRes.matched.length > 0 && (
              <div className="flex flex-wrap gap-1.5">
                {ghMatchRes.matched.slice(0, 8).map((m) => (
                  <span
                    key={m.project_id}
                    className="rounded-md border border-[#CBD5E1] bg-white px-2 py-0.5 text-[11.5px] text-[#334155]"
                  >
                    {m.project_name} →{' '}
                    <span className="font-mono font-semibold">{m.github_repo}</span>
                  </span>
                ))}
              </div>
            )}
          </div>
        )}

        {/* Collapsible PAT / custom OAuth Client ID fallback */}
        <div className="border-t border-[#EEF2F7] pt-3">
          <button
            type="button"
            data-testid="github-advanced-toggle"
            onClick={() => setGhAdvancedOpen((v) => !v)}
            className="tactile-press inline-flex items-center gap-1.5 text-[12.5px] font-medium text-[#64748B] hover:text-[#0F172A]"
          >
            {ghAdvancedOpen ? (
              <ChevronDown className="h-3.5 w-3.5" />
            ) : (
              <ChevronRight className="h-3.5 w-3.5" />
            )}
            <span>{tx('高级凭据', 'Credentials')}</span>
          </button>

          {ghAdvancedOpen && (
            <div className="panel-enter mt-3 space-y-3 rounded-xl border border-[#E5E9F0] bg-[#FAFBFD] p-4">
              <form noValidate onSubmit={handleSaveGitHubToken} className="space-y-1.5">
                <label className="inline-flex items-center gap-1.5 text-[12px] font-semibold text-[#334155]">
                  <OssCryptoKeyIcon size={13} className="text-[#64748B]" />
                  <span>{tx('手动 PAT 令牌', 'Personal Access Token')}</span>
                </label>
                <div className="flex flex-wrap items-center gap-2">
                  <input
                    type="password"
                    data-testid="github-token-input"
                    value={ghTokenInput}
                    onChange={(e) => {
                      setGhTokenInput(e.target.value);
                      clearError('ghToken');
                    }}
                    placeholder={
                      ghStatus?.token_masked
                        ? tx(`已保存 (${ghStatus.token_masked})`, `Saved (${ghStatus.token_masked})`)
                        : 'ghp_... / github_pat_...'
                    }
                    className={fieldClass(
                      'ghToken',
                      'rubber-input min-w-[220px] flex-1 rounded-lg border border-[#D8DEE8] bg-white px-3 py-1.5 font-mono text-[13px] text-[#0F172A] focus:outline-none',
                    )}
                  />
                  <Button
                    type="submit"
                    data-testid="github-connect-btn"
                    variant="secondary"
                    size="sm"
                    loading={ghBusy}
                    disabled={ghBusy}
                    leadingIcon={<Link2 className="h-3.5 w-3.5" />}
                  >
                    {ghStatus?.connected ? tx('更新令牌', 'Update') : tx('连接', 'Connect')}
                  </Button>
                </div>
              </form>

              <div className="space-y-1.5 pt-2 border-t border-[#E5E9F0]">
                <label className="text-[12px] font-semibold text-[#334155] block">
                  {tx('自定义 OAuth Client ID（可选）', 'Custom OAuth Client ID (Optional)')}
                </label>
                <div className="flex flex-wrap items-center gap-2">
                  <input
                    type="text"
                    data-testid="github-oauth-client-id-input"
                    value={oauthClientIdInput}
                    onChange={(e) => setOauthClientIdInput(e.target.value)}
                    placeholder="Ov23li..."
                    className="rubber-input min-w-[220px] flex-1 rounded-lg border border-[#D8DEE8] bg-white px-3 py-1.5 font-mono text-[13px] text-[#0F172A] focus:outline-none"
                  />
                  <Button
                    type="button"
                    variant="secondary"
                    size="sm"
                    disabled={ghBusy}
                    onClick={() => void handleSaveOAuthClientId()}
                  >
                    {tx('保存', 'Save')}
                  </Button>
                </div>
              </div>
            </div>
          )}
        </div>
      </section>

      {/* 1.5 Remote Build & Relay Servers Card (DPAPI Encrypted) */}
      <RemoteServersCard
        defaultRepoSlug={ghMatchRes?.matched[0]?.github_repo ?? ''}
        onNotice={onNotice}
      />

      {/* 2. Main Card: Auto-Sync & Preferences + MCP Registration */}
      <div className="grid grid-cols-1 gap-5 lg:grid-cols-2">
        <section className="stagger-card surface-card rounded-2xl p-6 space-y-5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h2 className="text-[16px] font-semibold text-[#0F172A]">
              {tx('自动同步与偏好', 'Auto-Sync & Preferences')}
            </h2>

            <button
              type="button"
              data-testid="lang-toggle"
              onClick={toggleLang}
              className="tactile-press inline-flex items-center gap-1.5 rounded-lg border border-[#E5E9F0] bg-[#F4F6FA] px-2.5 py-1 text-[12.5px] font-semibold text-[#0F172A] hover:border-[#CBD5E1]"
            >
              <Globe className="h-3.5 w-3.5 text-[#2563EB]" />
              <span>{lang === 'zh' ? '简体中文 · EN' : 'English · 中'}</span>
            </button>
          </div>

          {/* Live Watcher Status Row */}
          <div
            data-testid="settings-watcher-status"
            className="rounded-xl border border-[#E5E9F0] bg-[#FAFBFD] p-3.5 space-y-2.5"
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2 text-[13px]">
                <LottieSyncBeacon status={watcherPaused ? 'paused' : 'live'} size={15} />
                <span className="font-semibold text-[#0F172A]">
                  {watcherPaused ? tx('监听已暂停', 'Watcher Paused') : tx('实时文件监听', 'Live Watcher')}
                </span>
                <span className="text-[12px] text-[#64748B] tabular-nums">
                  · {tx(`${watcher?.watched_dirs?.length ?? 0} 目录`, `${watcher?.watched_dirs?.length ?? 0} dirs`)}
                  {' · '}
                  {formatSyncTime(watcher?.last_sync_at, lang)}
                </span>
              </div>

              <div className="flex items-center gap-1.5">
                <Button
                  type="button"
                  data-testid="watcher-sync-now-btn"
                  variant="secondary"
                  size="xs"
                  loading={syncingWatcher}
                  leadingIcon={<RefreshCw className="h-3 w-3" />}
                  onClick={() => void handleTriggerSync()}
                >
                  {tx('立即同步', 'Sync Now')}
                </Button>
                <Button
                  type="button"
                  data-testid="watcher-pause-toggle-btn"
                  variant="ghost"
                  size="xs"
                  loading={togglingWatcher}
                  leadingIcon={
                    watcherPaused ? <Play className="h-3 w-3" /> : <Pause className="h-3 w-3" />
                  }
                  onClick={() => void handleToggleWatcher()}
                >
                  {watcherPaused ? tx('恢复', 'Resume') : tx('暂停', 'Pause')}
                </Button>
              </div>
            </div>
          </div>

          <form noValidate onSubmit={handleSavePrefs} className="flex flex-wrap items-end gap-3">
            <label className="space-y-1.5 flex-1 min-w-[160px]">
              <span className="text-[13px] font-semibold text-[#334155]">
                {tx('停滞预警（天）', 'Stalled (days)')}
              </span>
              <input
                type="number"
                min={1}
                max={365}
                value={staleDays}
                onChange={(e) => {
                  setStaleDays(e.target.value);
                  clearError('staleDays');
                }}
                className={fieldClass(
                  'staleDays',
                  'rubber-input w-full rounded-lg border border-[#D8DEE8] bg-white px-3 py-1.5 text-[14px] text-[#0F172A] tabular-nums focus:outline-none',
                )}
              />
            </label>
            <MorphButton
              type="submit"
              variant="primary"
              size="sm"
              status={saveStatus}
              idleLabel={tx('保存', 'Save')}
              loadingLabel={tx('保存中…', 'Saving...')}
              successLabel={tx('已保存', 'Saved')}
              idleIcon={<Save className="h-3.5 w-3.5" />}
            />
          </form>
        </section>

        {/* MCP Client Registration */}
        <section className="stagger-card surface-card rounded-2xl p-6 space-y-4 flex flex-col justify-between">
          <div className="space-y-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <ShieldCheck className="h-4.5 w-4.5 text-[#059669]" />
                <h2 className="text-[16px] font-semibold text-[#0F172A]">
                  {tx('MCP 注册', 'MCP Registration')}
                </h2>
              </div>
            </div>
            <p className="text-[12.5px] leading-relaxed text-[#64748B]">
              {tx(
                '让 Antigravity、Codex、Claude 在对话中直接读写 Work Flow 项目进度与记忆，自动写入本机绝对路径。',
                'Allow Antigravity, Codex, and Claude to read and update Work Flow progress directly via local MCP.',
              )}
            </p>
            <div className="flex flex-wrap gap-2 text-[13px]">
              {MCP_CLIENTS.map((c) => {
                const checked = mcpClients.has(c.id);
                return (
                  <StretchToggle
                    key={c.id}
                    checked={checked}
                    label={c.label}
                    onChange={() => {
                      setMcpClients((prev) => {
                        const next = new Set(prev);
                        if (next.has(c.id)) next.delete(c.id);
                        else next.add(c.id);
                        return next;
                      });
                    }}
                  />
                );
              })}
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-2 pt-2">
            <MorphButton
              variant="primary"
              size="sm"
              idleLabel={tx('注册 MCP', 'Register MCP')}
              loadingLabel={tx('注册中…', 'Registering...')}
              successLabel={tx('已注册', 'Registered')}
              onAction={handleMcpRegister}
            />
            <Button
              variant="secondary"
              size="sm"
              onClick={() => void handleMcpRollback()}
            >
              {tx('回滚 MCP', 'Rollback')}
            </Button>
          </div>
        </section>
      </div>

      {/* 3. Default-Collapsed Section: Advanced & Diagnostics */}
      <section className="stagger-card surface-card rounded-2xl overflow-hidden">
        <button
          type="button"
          data-testid="settings-advanced-toggle"
          onClick={() => setAdvancedOpen((v) => !v)}
          className="tactile-press w-full flex items-center justify-between gap-3 px-6 py-4 text-left hover:bg-[#FAFBFD]"
        >
          <div className="flex items-center gap-2">
            {advancedOpen ? (
              <ChevronDown className="h-4 w-4 text-[#64748B]" />
            ) : (
              <ChevronRight className="h-4 w-4 text-[#64748B]" />
            )}
            <span className="text-[14.5px] font-semibold text-[#0F172A]">
              {tx('高级与诊断', 'Advanced')}
            </span>
          </div>
          <span className="text-[12px] text-[#64748B] tabular-nums">
            v{health?.version ?? '0.1.0'} · {rssMb} MB
          </span>
        </button>

        {advancedOpen && (
          <div className="panel-enter border-t border-[#E5E9F0] p-6 grid grid-cols-1 gap-6 lg:grid-cols-3">
            <form noValidate onSubmit={handleSaveAdvanced} className="lg:col-span-2 space-y-4">
              <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                <label className="space-y-1.5 block">
                  <span className="text-[13px] font-semibold text-[#334155]">
                    {tx('中继地址', 'Relay URL')}
                  </span>
                  <input
                    type="text"
                    data-testid="settings-relay-url-input"
                    value={relayUrl}
                    onChange={(e) => {
                      setRelayUrl(e.target.value);
                      clearError('relayUrl');
                    }}
                    placeholder="https://relay.example.com"
                    className={fieldClass(
                      'relayUrl',
                      'rubber-input w-full rounded-lg border border-[#D8DEE8] bg-white px-3 py-2 text-[13.5px] text-[#0F172A] focus:outline-none',
                    )}
                  />
                </label>

                <label className="space-y-1.5 block">
                  <span className="text-[13px] font-semibold text-[#334155]">
                    {tx('T3 导出目录', 'T3 Export Directory')}
                  </span>
                  <input
                    type="text"
                    value={t3ExportDir}
                    onChange={(e) => setT3ExportDir(e.target.value)}
                    placeholder={tx('可选导出目录', 'Optional directory')}
                    className="rubber-input w-full rounded-lg border border-[#D8DEE8] bg-white px-3 py-2 text-[13.5px] text-[#0F172A] focus:outline-none"
                  />
                </label>
              </div>

              <div className="flex flex-wrap items-center gap-2.5">
                <MorphButton
                  type="submit"
                  variant="primary"
                  size="sm"
                  status={advSaveStatus}
                  idleLabel={tx('保存设置', 'Save')}
                  loadingLabel={tx('保存中…', 'Saving...')}
                  successLabel={tx('已保存', 'Saved')}
                  idleIcon={<Save className="h-3.5 w-3.5" />}
                />
                <MorphButton
                  variant="secondary"
                  size="sm"
                  idleLabel={tx('中继同步', 'Relay Sync')}
                  loadingLabel={tx('同步中…', 'Syncing...')}
                  successLabel={tx('已同步', 'Synced')}
                  idleIcon={<RefreshCw className="h-3.5 w-3.5" />}
                  onAction={handleRelaySync}
                />
                {onOpenMobileView && (
                  <Button
                    data-testid="settings-mobile-view-btn"
                    variant="secondary"
                    size="sm"
                    leadingIcon={<Smartphone className="h-3.5 w-3.5 text-[#4F46E5]" />}
                    onClick={onOpenMobileView}
                  >
                    {tx('移动视图 /m', 'Mobile /m')}
                  </Button>
                )}
              </div>
            </form>

            <div className="rounded-xl border border-[#E5E9F0] bg-[#FAFBFD] p-4 space-y-3">
              <div className="flex items-center gap-2">
                <Server className="h-4 w-4 text-[#059669]" />
                <span className="text-[13.5px] font-semibold text-[#0F172A]">
                  {tx('服务状态', 'Hub Status')}
                </span>
              </div>
              <dl className="divide-y divide-[#EEF2F7] text-[12.5px]">
                <div className="flex items-center justify-between gap-2 py-2 first:pt-0">
                  <dt className="text-[#64748B]">{tx('状态', 'Status')}</dt>
                  <dd className="font-semibold text-[#047857]">{health?.status ?? 'ok'}</dd>
                </div>
                <div className="flex items-center justify-between gap-2 py-2">
                  <dt className="text-[#64748B]">{tx('端口', 'Port')}</dt>
                  <dd className="font-semibold text-[#0F172A] tabular-nums">
                    {settings?.port ?? 18420}
                  </dd>
                </div>
                <div className="flex items-center justify-between gap-2 py-2">
                  <dt className="text-[#64748B]">{tx('运行时长', 'Uptime')}</dt>
                  <dd className="font-semibold text-[#0F172A] tabular-nums">
                    {health?.uptime_sec ?? 0}s
                  </dd>
                </div>
                <div className="flex items-center justify-between gap-2 py-2">
                  <dt className="text-[#64748B]">{tx('内存', 'Memory')}</dt>
                  <dd className="font-semibold text-[#0F172A] tabular-nums">{rssMb} MB</dd>
                </div>
                <div className="flex items-center justify-between gap-2 py-2 last:pb-0">
                  <dt className="text-[#64748B]">{tx('中继口令', 'Relay Token')}</dt>
                  <dd
                    className={`font-semibold ${
                      relayTokenMissingWarn && !settings?.relay_token_configured
                        ? 'text-[#BE123C]'
                        : 'text-[#0F172A]'
                    }`}
                  >
                    {settings?.relay_token_configured
                      ? tx('已配置', 'Configured')
                      : tx('未配置', 'Not set')}
                  </dd>
                </div>
              </dl>
            </div>
          </div>
        )}
      </section>
    </div>
  );
}
