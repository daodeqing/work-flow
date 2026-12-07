import { useEffect, useMemo, useRef, useState, type FormEvent, type ReactElement } from 'react';
import {
  ChevronDown,
  ChevronRight,
  Copy,
  Download,
  ExternalLink,
  GitBranch,
  Globe,
  KeyRound,
  Link2,
  Save,
  Sparkles,
  Unlink,
} from '../assets/work-flow-action-icons';
import { toast } from 'sonner';
import { hubApi, openExternalUrl } from '../api/client';
import { ClientDiagnosticsCard } from '../components/settings/ClientDiagnosticsCard';
import { DecisionsConfigCard } from '../components/settings/DecisionsConfigCard';
import { RemoteServersCard } from '../components/settings/RemoteServersCard';
import { Button } from '../components/ui/Button';
import { FormField } from '../components/ui/FormField';
import { ViewSkeleton } from '../components/ui/Skeleton';
import { useCardStagger } from '../components/ui/motion';
import { useFieldShake } from '../hooks/useFieldShake';
import { useI18n } from '../i18n';
import type { ProjectSummary } from '../lib/ideasDraft';
import type {
  GitHubAccountStatusDto,
  GitHubAuthOptionsDto,
  GitHubAutoMatchResponse,
  GitHubOAuthFlowStatusDto,
} from '../types/api';

export interface SettingsViewProps {
  projects?: ProjectSummary[];
  onRefreshProjects: () => void;
  onOpenGitHubImport?: () => void;
}

const connectionsCache: {
  ghStatus: GitHubAccountStatusDto | null;
  ghAuthOpts: GitHubAuthOptionsDto | null;
  oauthClientId: string;
  firstRepoSlug: string;
} = {
  ghStatus: null,
  ghAuthOpts: null,
  oauthClientId: '',
  firstRepoSlug: '',
};

const VALID_GH_TOKEN_PREFIX = /^(gh[pousr]_|github_pat_)/;

function validateGitHubToken(raw: string, tx: (zh: string, en: string) => string): string | null {
  const tok = raw.trim();
  if (!tok) {
    return tx('请输入 GitHub 个人访问令牌（PAT）', 'Enter a GitHub Personal Access Token');
  }
  if (/\s/.test(tok)) {
    return tx('令牌不能包含空格或换行', 'Token must not contain whitespace');
  }
  if (tok.length < 20 && !VALID_GH_TOKEN_PREFIX.test(tok)) {
    return tx(
      '令牌格式无效，请以 ghp_ 或 github_pat_ 开头',
      'Invalid token format (expected ghp_ or github_pat_)',
    );
  }
  return null;
}

export function SettingsView({
  projects,
  onRefreshProjects,
  onOpenGitHubImport,
}: SettingsViewProps): ReactElement {
  const { tx, lang, toggleLang } = useI18n();

  const [initialLoading, setInitialLoading] = useState(
    () => connectionsCache.ghStatus === null,
  );
  const [ghStatus, setGhStatus] = useState<GitHubAccountStatusDto | null>(
    () => connectionsCache.ghStatus,
  );
  const [ghAuthOpts, setGhAuthOpts] = useState<GitHubAuthOptionsDto | null>(
    () => connectionsCache.ghAuthOpts,
  );
  const [oauthClientIdInput, setOauthClientIdInput] = useState(
    () => connectionsCache.oauthClientId,
  );
  const [cachedRepoSlug, setCachedRepoSlug] = useState(
    () => connectionsCache.firstRepoSlug,
  );

  const [ghAdvancedOpen, setGhAdvancedOpen] = useState(false);
  const [ghFlow, setGhFlow] = useState<GitHubOAuthFlowStatusDto | null>(null);
  const [ghTokenInput, setGhTokenInput] = useState('');
  const [ghBusy, setGhBusy] = useState(false);
  const [ghStartingOAuth, setGhStartingOAuth] = useState(false);
  const [ghCliConnecting, setGhCliConnecting] = useState(false);
  const [ghMatching, setGhMatching] = useState(false);
  const [ghMatchRes, setGhMatchRes] = useState<GitHubAutoMatchResponse | null>(null);

  const { fieldClass, triggerError, clearError, errorMessage } = useFieldShake<'ghToken'>();
  const rootRef = useRef<HTMLDivElement>(null);
  useCardStagger(rootRef, '.stagger-card', initialLoading ? 'loading' : 'ready');

  useEffect(() => {
    let active = true;
    Promise.all([
      hubApi.getGitHubStatus().catch(() => null),
      hubApi.getSettings().catch(() => null),
    ])
      .then(([gh, settings]) => {
        if (!active) return;
        if (gh) {
          connectionsCache.ghStatus = gh;
          setGhStatus(gh);
        }
        if (settings?.github_oauth_client_id !== undefined) {
          const cid = settings.github_oauth_client_id ?? '';
          connectionsCache.oauthClientId = cid;
          setOauthClientIdInput(cid);
        }

        if (gh?.connected) {
          if (!connectionsCache.firstRepoSlug) {
            void hubApi
              .listGitHubRepos(false)
              .then((repos) => {
                if (!active || repos.length === 0) return;
                const slug = repos[0]?.full_name ?? '';
                if (slug) {
                  connectionsCache.firstRepoSlug = slug;
                  setCachedRepoSlug(slug);
                }
              })
              .catch(() => null);
          }
        } else {
          void hubApi
            .getGitHubAuthOptions()
            .then((opts) => {
              if (!active) return;
              connectionsCache.ghAuthOpts = opts;
              setGhAuthOpts(opts);
            })
            .catch(() => null);
        }
      })
      .finally(() => {
        if (active) setInitialLoading(false);
      });

    return () => {
      active = false;
    };
  }, []);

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
            if (next.account) {
              connectionsCache.ghStatus = next.account;
              setGhStatus(next.account);
            }
            const matchedMsg =
              next.matched_count && next.matched_count > 0
                ? tx(` · 已匹配 ${next.matched_count} 个项目`, ` · matched ${next.matched_count}`)
                : '';
            toast.success(
              tx(
                `GitHub 已连接 (@${next.account?.username ?? ''})${matchedMsg}`,
                `GitHub connected (@${next.account?.username ?? ''})${matchedMsg}`,
              ),
            );
            onRefreshProjects();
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
  }, [ghFlow, onRefreshProjects, tx]);

  const trackedGitHubCount = useMemo(() => {
    const seen = new Set<string>();
    for (const p of projects ?? []) {
      if (p.github_repo?.trim()) {
        seen.add(p.github_repo.trim().toLowerCase());
      }
    }
    return seen.size;
  }, [projects]);

  const defaultRepoSlug = useMemo(() => {
    const fromMatch = ghMatchRes?.matched[0]?.github_repo?.trim();
    if (fromMatch) return fromMatch;
    const fromProjects = projects?.find((p) => Boolean(p.github_repo?.trim()))?.github_repo?.trim();
    if (fromProjects) return fromProjects;
    return cachedRepoSlug;
  }, [cachedRepoSlug, ghMatchRes, projects]);

  const handleStartBrowserOAuth = async () => {
    setGhStartingOAuth(true);
    try {
      const flow = await hubApi.startGitHubOAuth({ open_browser: true });
      setGhFlow(flow);
      if (flow.user_code) {
        await navigator.clipboard?.writeText(flow.user_code).catch(() => undefined);
        toast.success(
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
      connectionsCache.ghStatus = next;
      setGhStatus(next);
      setGhFlow(null);
      setGhMatchRes(null);
      toast.success(
        tx(
          `已关联 @${next.username ?? ''}`,
          `Connected @${next.username ?? ''}`,
        ),
      );
      onRefreshProjects();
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
    const errMsg = validateGitHubToken(ghTokenInput, tx);
    if (errMsg) {
      triggerError('ghToken', errMsg);
      return;
    }
    setGhBusy(true);
    try {
      const next = await hubApi.saveGitHubToken(ghTokenInput.trim());
      connectionsCache.ghStatus = next;
      setGhStatus(next);
      setGhTokenInput('');
      clearError('ghToken');
      setGhMatchRes(null);
      toast.success(
        tx(
          `GitHub 已连接 (@${next.username ?? ''})`,
          `GitHub connected (@${next.username ?? ''})`,
        ),
      );
      onRefreshProjects();
    } catch (err) {
      const msg =
        err instanceof Error ? err.message : tx('连接 GitHub 失败', 'GitHub connect failed');
      triggerError('ghToken', msg);
    } finally {
      setGhBusy(false);
    }
  };

  const handleSaveOAuthClientId = async () => {
    setGhBusy(true);
    try {
      const trimmed = oauthClientIdInput.trim();
      await hubApi.updateSettings({
        github_oauth_client_id: trimmed,
      });
      connectionsCache.oauthClientId = trimmed;
      const opts = await hubApi.getGitHubAuthOptions().catch(() => null);
      if (opts) {
        connectionsCache.ghAuthOpts = opts;
        setGhAuthOpts(opts);
      }
      toast.success(tx('OAuth 应用 ID 已保存', 'OAuth Client ID saved'));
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
      connectionsCache.ghStatus = next;
      connectionsCache.firstRepoSlug = '';
      setGhStatus(next);
      setCachedRepoSlug('');
      setGhMatchRes(null);
      setGhFlow(null);
      void hubApi
        .getGitHubAuthOptions()
        .then((opts) => {
          connectionsCache.ghAuthOpts = opts;
          setGhAuthOpts(opts);
        })
        .catch(() => null);
      toast.success(tx('已断开 GitHub', 'GitHub disconnected'));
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
      if (nextStatus) {
        connectionsCache.ghStatus = nextStatus;
        setGhStatus(nextStatus);
      }
      toast.success(
        tx(
          `已匹配 ${res.matched.length} 个项目`,
          `Matched ${res.matched.length} project(s)`,
        ),
      );
      onRefreshProjects();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('匹配项目失败', 'Auto-match failed'));
    } finally {
      setGhMatching(false);
    }
  };

  if (initialLoading) {
    return (
      <ViewSkeleton
        variant="settings"
        label={tx('正在加载连接配置…', 'Loading connections...')}
      />
    );
  }

  return (
    <div ref={rootRef} className="space-y-5">
      {/* Compact Header: Connections + Language Toggle */}
      <div className="flex min-h-[40px] flex-wrap items-center justify-between gap-3">
        <div className="space-y-0.5">
          <h1 className="text-[22px] font-semibold leading-tight tracking-[-0.025em] text-[#0F172A]">
            {tx('连接', 'Connections')}
          </h1>
          <p className="text-[13px] text-[#64748B]">
            {tx(
              '管理 GitHub 仓库关联与远程编译服务器。',
              'Manage GitHub repository linking and remote build servers.',
            )}
          </p>
        </div>

        <Button
          variant="secondary"
          size="sm"
          data-testid="lang-toggle"
          onClick={toggleLang}
          title={tx('切换语言', 'Switch language')}
          leadingIcon={<Globe className="h-3.5 w-3.5" />}
        >
          {lang === 'zh' ? '中 / EN' : 'EN / 中'}
        </Button>
      </div>

      {/* 1. First-Class Card: GitHub Connection */}
      <section
        data-testid="settings-github-card"
        className="stagger-card surface-card space-y-4 rounded-2xl p-4 sm:p-6"
      >
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex flex-wrap items-center gap-2.5">
            <GitBranch className="h-4.5 w-4.5 text-[#0F172A]" />
            <h2 className="text-[16px] font-semibold text-[#0F172A]">
              {tx('GitHub 连接', 'GitHub Connection')}
            </h2>
            {ghStatus?.connected ? (
              <span className="inline-flex items-center gap-1.5 rounded-full border border-[#A7F3D0] bg-[#ECFDF5] px-2.5 py-0.5 text-[12px] font-semibold text-[#047857]">
                <span>@{ghStatus.username || 'github'}</span>
                <span className="text-[#059669]/80 tabular-nums">
                  · {tx(`${ghStatus.cached_repos_count} 仓库`, `${ghStatus.cached_repos_count} repos`)}
                  {ghStatus.cached_repos_count > 0
                    ? tx(` · 已追踪 ${trackedGitHubCount}`, ` · ${trackedGitHubCount} tracked`)
                    : ''}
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
                {onOpenGitHubImport && (
                  <Button
                    type="button"
                    data-testid="github-import-repos-btn"
                    variant="secondary"
                    size="sm"
                    leadingIcon={<Download className="h-3.5 w-3.5" />}
                    onClick={onOpenGitHubImport}
                  >
                    {tx('导入仓库', 'Import Repos')}
                  </Button>
                )}
                <Button
                  type="button"
                  data-testid="github-auto-match-btn"
                  variant="primary"
                  size="sm"
                  loading={ghMatching}
                  leadingIcon={<Sparkles className="h-3.5 w-3.5" />}
                  onClick={() => void handleAutoMatchGitHub()}
                >
                  {tx('自动匹配', 'Auto Match')}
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
            ) : ghAuthOpts?.gh_cli_logged_in && ghAuthOpts.gh_cli_username && !ghAuthOpts.oauth_client_id_configured ? (
              <>
                <Button
                  type="button"
                  data-testid="github-connect-gh-btn"
                  variant="primary"
                  size="sm"
                  loading={ghCliConnecting}
                  disabled={ghStartingOAuth || ghFlow?.status === 'pending'}
                  leadingIcon={<Link2 className="h-3.5 w-3.5" />}
                  onClick={() => void handleConnectGhCli()}
                >
                  {tx(
                    `连接 GitHub (@${ghAuthOpts.gh_cli_username})`,
                    `Connect GitHub (@${ghAuthOpts.gh_cli_username})`,
                  )}
                </Button>
                <Button
                  type="button"
                  data-testid="github-oauth-start-btn"
                  variant="secondary"
                  size="sm"
                  loading={ghStartingOAuth}
                  disabled={ghCliConnecting || ghFlow?.status === 'pending'}
                  leadingIcon={<ExternalLink className="h-3.5 w-3.5" />}
                  onClick={() => void handleStartBrowserOAuth()}
                >
                  {tx('浏览器重新授权', 'Re-authorize')}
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
                  {tx('连接 GitHub', 'Connect GitHub')}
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
            className="panel-enter space-y-3 rounded-xl border border-[#BFDBFE] bg-[#F5F9FF] p-4"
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
                    className="select-all rounded-lg border border-[#93C5FD] bg-white px-3.5 py-1.5 font-mono text-[18px] font-bold tracking-[0.12em] text-[#1D4ED8] tabular-nums"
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
                        void navigator.clipboard
                          ?.writeText(ghFlow.user_code)
                          .catch(() => undefined);
                        toast.success(tx('已复制授权码', 'Code copied'));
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
          <div className="panel-enter space-y-1.5 rounded-xl border border-[#E5E9F0] bg-[#FAFBFD] px-3.5 py-2.5 text-[12.5px]">
            <div className="font-semibold text-[#0F172A] tabular-nums">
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
                    className="rounded-lg border border-[#CBD5E1] bg-white px-2 py-0.5 text-[11.5px] text-[#334155]"
                  >
                    {m.project_name} →{' '}
                    <span className="font-mono font-semibold">{m.github_repo}</span>
                  </span>
                ))}
              </div>
            )}
          </div>
        )}

        {/* Progressive-disclosure manual credentials (default collapsed) */}
        <div className="border-t border-[#EEF2F7] pt-3">
          <Button
            size="sm"
            variant="ghost"
            data-testid="github-advanced-toggle"
            aria-expanded={ghAdvancedOpen}
            aria-controls={ghAdvancedOpen ? 'settings-github-credentials' : undefined}
            leadingIcon={ghAdvancedOpen ? <ChevronDown /> : <ChevronRight />}
            onClick={() => setGhAdvancedOpen((v) => !v)}
          >
            {tx('手动凭据配置', 'Manual Credentials')}
          </Button>

          {ghAdvancedOpen && (
            <div
              id="settings-github-credentials"
              className="panel-enter mt-3 space-y-4 rounded-xl border border-[#E5E9F0] bg-[#FAFBFD] p-3 sm:p-4"
            >
              <form noValidate onSubmit={handleSaveGitHubToken}>
                <FormField
                  label={tx('个人访问令牌（PAT）', 'Personal Access Token')}
                  error={errorMessage('ghToken')}
                >
                  {(attrs) => (
                    <div className="grid min-w-0 items-center gap-2 sm:grid-cols-[minmax(0,1fr)_auto]">
                      <div className="wf-field-icon">
                        <KeyRound />
                        <input
                          {...attrs}
                          type="password"
                          data-testid="github-token-input"
                          value={ghTokenInput}
                          onChange={(e) => {
                            setGhTokenInput(e.target.value);
                            clearError('ghToken');
                          }}
                          placeholder={
                            ghStatus?.token_masked
                              ? tx(
                                  `已保存 (${ghStatus.token_masked})`,
                                  `Saved (${ghStatus.token_masked})`,
                                )
                              : 'ghp_... / github_pat_...'
                          }
                          className={fieldClass('ghToken', 'wf-input font-mono')}
                        />
                      </div>
                      <Button
                        type="submit"
                        data-testid="github-connect-btn"
                        variant="secondary"
                        size="md"
                        loading={ghBusy}
                        disabled={ghBusy}
                        leadingIcon={<Link2 />}
                        className="justify-self-start"
                      >
                        {ghStatus?.connected ? tx('更新令牌', 'Update') : tx('连接', 'Connect')}
                      </Button>
                    </div>
                  )}
                </FormField>
              </form>

              <div className="border-t border-[#E5E9F0] pt-3">
                <FormField
                  label={tx('自定义 OAuth 应用 ID（可选）', 'Custom OAuth Client ID (Optional)')}
                >
                  {(attrs) => (
                    <div className="grid min-w-0 items-center gap-2 sm:grid-cols-[minmax(0,1fr)_auto]">
                      <input
                        {...attrs}
                        type="text"
                        data-testid="github-oauth-client-id-input"
                        value={oauthClientIdInput}
                        onChange={(e) => setOauthClientIdInput(e.target.value)}
                        placeholder="Ov23li..."
                        className="wf-input font-mono"
                      />
                      <Button
                        variant="secondary"
                        size="md"
                        disabled={ghBusy}
                        onClick={() => void handleSaveOAuthClientId()}
                        leadingIcon={<Save />}
                        className="justify-self-start"
                      >
                        {tx('保存', 'Save')}
                      </Button>
                    </div>
                  )}
                </FormField>
              </div>
            </div>
          )}
        </div>
      </section>

      {/* 2. First-Class Card: AI Client Discovery & Scan Diagnostics */}
      <ClientDiagnosticsCard />

      {/* 3. First-Class Card: Gemini Decisions Routing */}
      <DecisionsConfigCard />

      {/* 4. First-Class Card: Remote Servers (Promoted from collapsed Advanced) */}
      <RemoteServersCard defaultRepoSlug={defaultRepoSlug} />
    </div>
  );
}

export default SettingsView;
