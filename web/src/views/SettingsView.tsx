import { useEffect, useState, type FormEvent } from 'react';
import {
  GitBranch,
  Globe,
  Link2,
  RefreshCw,
  Save,
  Server,
  ShieldCheck,
  Smartphone,
  Sparkles,
  Unlink,
} from 'lucide-react';
import { ApiClientError, hubApi } from '../api/client';
import { Button, MorphButton, StretchToggle } from '../components/ui/Button';
import { useI18n } from '../i18n';
import type {
  AppSettingsDto,
  GitHubAccountStatusDto,
  GitHubAutoMatchResponse,
  HealthResponse,
  McpTargetClient,
} from '../types/api';

const MCP_CLIENTS: { id: McpTargetClient; label: string }[] = [
  { id: 'antigravity', label: 'Antigravity' },
  { id: 'codex', label: 'ChatGPT (Codex)' },
  { id: 'claude', label: 'Claude' },
];

interface SettingsViewProps {
  initialSettings?: AppSettingsDto | null;
  initialHealth?: HealthResponse | null;
  onNotice: (msg: string) => void;
  onRefresh: () => void;
  onOpenMobileView?: () => void;
}

export function SettingsView({
  initialSettings,
  initialHealth,
  onNotice,
  onRefresh,
  onOpenMobileView,
}: SettingsViewProps) {
  const { tx, lang, setLang } = useI18n();
  const [settings, setSettings] = useState<AppSettingsDto | null>(initialSettings ?? null);
  const [health, setHealth] = useState<HealthResponse | null>(initialHealth ?? null);
  const [staleDays, setStaleDays] = useState(() =>
    initialSettings ? String(initialSettings.stale_days) : '7',
  );
  const [relayUrl, setRelayUrl] = useState(() => initialSettings?.relay_url ?? '');
  const [t3ExportDir, setT3ExportDir] = useState(() => initialSettings?.t3_export_dir ?? '');
  const [saveStatus, setSaveStatus] = useState<'idle' | 'loading' | 'success'>('idle');
  const [banner, setBanner] = useState<{ kind: 'info' | 'warn'; text: string } | null>(
    null,
  );

  // MCP registration controls (moved here from Skills & Prompts hub for cleanliness)
  const [mcpClients, setMcpClients] = useState<Set<McpTargetClient>>(
    new Set(['antigravity', 'codex', 'claude']),
  );
  const [mcpBackupId, setMcpBackupId] = useState<string | undefined>(undefined);

  // GitHub PAT connection & auto-match state
  const [ghStatus, setGhStatus] = useState<GitHubAccountStatusDto | null>(null);
  const [ghTokenInput, setGhTokenInput] = useState('');
  const [ghBusy, setGhBusy] = useState(false);
  const [ghMatching, setGhMatching] = useState(false);
  const [ghMatchRes, setGhMatchRes] = useState<GitHubAutoMatchResponse | null>(null);

  useEffect(() => {
    if (saveStatus !== 'success') return;
    const t = window.setTimeout(() => setSaveStatus('idle'), 1400);
    return () => window.clearTimeout(t);
  }, [saveStatus]);

  useEffect(() => {
    let active = true;
    Promise.all([
      hubApi.getSettings(),
      hubApi.getHealth(),
      hubApi.getGitHubStatus().catch(() => null),
    ])
      .then(([s, h, gh]) => {
        if (!active) return;
        setSettings(s);
        setHealth(h);
        if (gh) setGhStatus(gh);
        setStaleDays(String(s.stale_days));
        setRelayUrl(s.relay_url ?? '');
        setT3ExportDir(s.t3_export_dir ?? '');
      })
      .catch((err) => {
        if (!active) return;
        setBanner({
          kind: 'warn',
          text: err instanceof Error ? err.message : tx('加载设置失败', 'Failed to load settings'),
        });
      });
    return () => {
      active = false;
    };
  }, [tx]);

  const handleSaveGitHubToken = async (e: FormEvent) => {
    e.preventDefault();
    const tok = ghTokenInput.trim();
    if (!tok) return;
    setGhBusy(true);
    setBanner(null);
    try {
      const next = await hubApi.saveGitHubToken(tok);
      setGhStatus(next);
      setGhTokenInput('');
      setGhMatchRes(null);
      onNotice(
        tx(
          `GitHub 已连接 (@${next.username ?? ''})`,
          `GitHub connected (@${next.username ?? ''})`,
        ),
      );
      onRefresh();
    } catch (err) {
      setBanner({
        kind: 'warn',
        text: err instanceof Error ? err.message : tx('连接 GitHub 失败', 'GitHub connect failed'),
      });
    } finally {
      setGhBusy(false);
    }
  };

  const handleDisconnectGitHub = async () => {
    setGhBusy(true);
    setBanner(null);
    try {
      const next = await hubApi.clearGitHubToken();
      setGhStatus(next);
      setGhMatchRes(null);
      onNotice(tx('已断开 GitHub', 'GitHub disconnected'));
    } catch (err) {
      setBanner({
        kind: 'warn',
        text: err instanceof Error ? err.message : tx('断开失败', 'Disconnect failed'),
      });
    } finally {
      setGhBusy(false);
    }
  };

  const handleAutoMatchGitHub = async () => {
    setGhMatching(true);
    setBanner(null);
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
      setBanner({
        kind: 'warn',
        text: err instanceof Error ? err.message : tx('匹配项目失败', 'Auto-match failed'),
      });
    } finally {
      setGhMatching(false);
    }
  };

  const handleSave = async (e: FormEvent) => {
    e.preventDefault();
    setSaveStatus('loading');
    setBanner(null);
    try {
      const parsedDays = Math.max(1, Number.parseInt(staleDays, 10) || 7);
      const updated = await hubApi.updateSettings({
        stale_days: parsedDays,
        relay_url: relayUrl.trim(),
        t3_export_dir: t3ExportDir.trim(),
      });
      setSettings(updated);
      setSaveStatus('success');
      onNotice(tx('设置已保存', 'Settings saved'));
      onRefresh();
    } catch (err) {
      setSaveStatus('idle');
      setBanner({
        kind: 'warn',
        text: err instanceof Error ? err.message : tx('保存设置失败', 'Failed to save settings'),
      });
    }
  };

  const handleRelaySync = async (): Promise<boolean> => {
    setBanner(null);
    try {
      const res = await hubApi.relaySyncNow();
      setBanner({
        kind: 'info',
        text: tx(
          `同步完成（${res.synced_at}）：拉取 ${res.pulled_ideas} 条灵感，推送 ${res.pushed_projects} 个项目。`,
          `Synced at ${res.synced_at}: pulled ${res.pulled_ideas} ideas, pushed ${res.pushed_projects} projects.`,
        ),
      });
      onNotice(tx('中继同步完成', 'Relay sync complete'));
      onRefresh();
      return true;
    } catch (err) {
      if (err instanceof ApiClientError && (err.status === 400 || err.status === 501)) {
        setBanner({
          kind: 'info',
          text: err.message,
        });
      } else {
        setBanner({
          kind: 'warn',
          text: err instanceof Error ? err.message : tx('中继同步失败', 'Relay sync failed'),
        });
      }
      return false;
    }
  };

  const handleMcpRegister = async (): Promise<boolean> => {
    const list = Array.from(mcpClients);
    if (list.length === 0) return false;
    setBanner(null);
    try {
      const res = await hubApi.registerMcp(list);
      setMcpBackupId(res.backup_id);
      setBanner({
        kind: 'info',
        text: tx(
          `MCP 已安全注入 ${res.modified_files.length} 份客户端配置`,
          `MCP registered in ${res.modified_files.length} config files`,
        ),
      });
      onNotice(
        tx(
          `MCP 注册完成（${res.modified_files.length} 文件）`,
          `MCP registered (${res.modified_files.length} files)`,
        ),
      );
      return true;
    } catch (err) {
      setBanner({
        kind: 'warn',
        text: err instanceof Error ? err.message : tx('MCP 注册失败', 'MCP registration failed'),
      });
      return false;
    }
  };

  const handleMcpRollback = async () => {
    setBanner(null);
    try {
      const res = await hubApi.rollbackMcp(mcpBackupId);
      setBanner({
        kind: 'info',
        text: tx(
          `MCP 回滚已恢复 ${res.restored_files.length} 个配置文件`,
          `MCP rollback restored ${res.restored_files.length} files`,
        ),
      });
    } catch (err) {
      setBanner({
        kind: 'warn',
        text: err instanceof Error ? err.message : tx('MCP 回滚失败', 'MCP rollback failed'),
      });
    }
  };

  const rssMb =
    health && Number.isFinite(health.rss_bytes)
      ? (health.rss_bytes / (1024 * 1024)).toFixed(1)
      : '0.0';

  return (
    <div className="space-y-6">
      <div className="flex min-h-[40px] flex-wrap items-center justify-between gap-3">
        <h1 className="text-[22px] font-semibold leading-tight tracking-[-0.025em] text-[#0F172A]">
          {tx('设置', 'Settings')}
        </h1>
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

      {banner && (
        <div
          className={`panel-enter rounded-xl border px-4 py-3 text-[13px] ${
            banner.kind === 'warn'
              ? 'border-[#FECDD3] bg-[#FFF1F2] text-[#BE123C]'
              : 'border-[#BFDBFE] bg-[#EFF6FF] text-[#1D4ED8]'
          }`}
        >
          {banner.text}
        </div>
      )}

      <div className="grid grid-cols-1 gap-5 lg:grid-cols-3 lg:items-stretch">
        <form
          onSubmit={handleSave}
          className="surface-card relative flex flex-col justify-between overflow-hidden lg:col-span-2 rounded-2xl p-6 space-y-5"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h2 className="text-[16px] font-semibold text-[#0F172A]">
              {tx('常规与中继', 'General & Relay')}
            </h2>

            <div className="inline-flex items-center gap-0.5 rounded-xl border border-[#E3E8F0] bg-[#F1F4F9] p-1">
              <Globe className="ml-1.5 mr-0.5 h-3.5 w-3.5 text-[#4F46E5]" />
              <button
                type="button"
                onClick={() => setLang('zh')}
                className={`tactile-press rounded-lg px-2.5 py-0.5 text-[12.5px] font-semibold ${
                  lang === 'zh'
                    ? 'bg-white text-[#0F172A] shadow-[0_1px_2px_rgb(15_23_42/0.07)]'
                    : 'text-[#475569] hover:text-[#0F172A]'
                }`}
              >
                简体中文
              </button>
              <button
                type="button"
                onClick={() => setLang('en')}
                className={`tactile-press rounded-lg px-2.5 py-0.5 text-[12.5px] font-semibold ${
                  lang === 'en'
                    ? 'bg-white text-[#0F172A] shadow-[0_1px_2px_rgb(15_23_42/0.07)]'
                    : 'text-[#475569] hover:text-[#0F172A]'
                }`}
              >
                English
              </button>
            </div>
          </div>

          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <label className="space-y-1.5 block">
              <span className="text-[13px] font-semibold text-[#334155]">
                {tx('停滞预警（天）', 'Stalled (days)')}
              </span>
              <input
                type="number"
                min={1}
                max={365}
                value={staleDays}
                onChange={(e) => setStaleDays(e.target.value)}
                className="rubber-input w-full rounded-lg border border-[#D6DCE6] bg-white px-3 py-2 text-[14px] text-[#0F172A] tabular-nums focus:outline-none"
              />
            </label>

            <label className="space-y-1.5 block">
              <span className="text-[13px] font-semibold text-[#334155]">
                {tx('中继地址', 'Relay URL')}
              </span>
              <input
                type="text"
                value={relayUrl}
                onChange={(e) => setRelayUrl(e.target.value)}
                placeholder="https://relay.example.com"
                className="rubber-input w-full rounded-lg border border-[#D6DCE6] bg-white px-3 py-2 text-[14px] text-[#0F172A] focus:outline-none"
              />
            </label>

            <label className="space-y-1.5 block sm:col-span-2">
              <span className="text-[13px] font-semibold text-[#334155]">
                {tx('T3 导出目录', 'T3 Export Directory')}
              </span>
              <input
                type="text"
                value={t3ExportDir}
                onChange={(e) => setT3ExportDir(e.target.value)}
                placeholder={tx('可选导出目录', 'Optional directory')}
                className="rubber-input w-full rounded-lg border border-[#D6DCE6] bg-white px-3 py-2 text-[14px] text-[#0F172A] focus:outline-none"
              />
            </label>
          </div>

          <div className="flex flex-wrap items-center gap-2.5 pt-1">
            <MorphButton
              type="submit"
              variant="primary"
              size="md"
              status={saveStatus}
              idleLabel={tx('保存设置', 'Save Settings')}
              loadingLabel={tx('保存中…', 'Saving...')}
              successLabel={tx('已保存', 'Saved')}
              idleIcon={<Save className="h-3.5 w-3.5" />}
            />

            <MorphButton
              variant="secondary"
              size="md"
              idleLabel={tx('中继同步', 'Relay Sync')}
              loadingLabel={tx('同步中…', 'Syncing...')}
              successLabel={tx('已同步', 'Synced')}
              idleIcon={<RefreshCw className="h-3.5 w-3.5" />}
              onAction={handleRelaySync}
            />
          </div>
        </form>

        <section className="surface-card relative overflow-hidden rounded-2xl p-6 space-y-4">
          <div className="flex items-center gap-2">
            <Server className="h-4.5 w-4.5 text-[#059669]" />
            <h2 className="text-[16px] font-semibold text-[#0F172A]">
              {tx('服务状态', 'Hub Status')}
            </h2>
          </div>
          <dl className="divide-y divide-[#EEF2F7] text-[13.5px]">
            <div className="flex items-center justify-between gap-2 py-2.5 first:pt-0">
              <dt className="text-[#475569]">{tx('服务状态', 'Status')}</dt>
              <dd className="rounded-full border border-[#A7F3D0] bg-[#ECFDF5] px-2.5 py-0.5 text-[12px] font-semibold text-[#047857]">
                {health?.status ?? 'ok'}
              </dd>
            </div>
            <div className="flex items-center justify-between gap-2 py-2.5">
              <dt className="text-[#475569]">{tx('版本号', 'Version')}</dt>
              <dd className="font-semibold text-[#0F172A] tabular-nums">
                {health?.version ?? '0.1.0'}
              </dd>
            </div>
            <div className="flex items-center justify-between gap-2 py-2.5">
              <dt className="text-[#475569]">{tx('监听端口', 'Port')}</dt>
              <dd className="font-semibold text-[#0F172A] tabular-nums">
                {settings?.port ?? 18420}
              </dd>
            </div>
            <div className="flex items-center justify-between gap-2 py-2.5">
              <dt className="text-[#475569]">{tx('运行时长', 'Uptime')}</dt>
              <dd className="font-semibold text-[#0F172A] tabular-nums">
                {health?.uptime_sec ?? 0}s
              </dd>
            </div>
            <div className="flex items-center justify-between gap-2 py-2.5">
              <dt className="text-[#475569]">{tx('内存占用', 'Resident Memory')}</dt>
              <dd className="font-semibold text-[#0F172A] tabular-nums">
                {rssMb} MB
              </dd>
            </div>
            <div className="flex items-center justify-between gap-2 py-2.5 last:pb-0">
              <dt className="text-[#475569]">{tx('中继口令', 'Relay Token')}</dt>
              <dd className="font-semibold text-[#0F172A]">
                {settings?.relay_token_configured
                  ? tx('已配置', 'Configured')
                  : tx('未配置', 'Not set')}
              </dd>
            </div>
          </dl>
        </section>
      </div>

      {/* GitHub PAT Connection & Repo Matching */}
      <section
        data-testid="settings-github-card"
        className="surface-card relative overflow-hidden rounded-2xl p-6 space-y-4"
      >
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex flex-wrap items-center gap-2.5">
            <GitBranch className="h-4.5 w-4.5 text-[#0F172A]" />
            <h2 className="text-[16px] font-semibold text-[#0F172A]">
              {tx('GitHub 连接', 'GitHub')}
            </h2>
            {ghStatus?.connected ? (
              <span className="inline-flex items-center gap-1.5 rounded-full border border-[#A7F3D0] bg-[#ECFDF5] px-2.5 py-0.5 text-[12px] font-semibold text-[#047857]">
                <span>@{ghStatus.username || 'github'}</span>
                <span className="text-[#059669]/75 tabular-nums">
                  · {tx(`${ghStatus.cached_repos_count} 仓库`, `${ghStatus.cached_repos_count} repos`)}
                </span>
              </span>
            ) : (
              <span className="rounded-full border border-[#E3E8F0] bg-[#F8FAFC] px-2.5 py-0.5 text-[12px] font-medium text-[#526074]">
                {tx('未连接', 'Disconnected')}
              </span>
            )}
          </div>

          {ghStatus?.connected && (
            <div className="flex flex-wrap items-center gap-2">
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
            </div>
          )}
        </div>

        <form onSubmit={handleSaveGitHubToken} className="flex flex-wrap items-center gap-2.5">
          <input
            type="password"
            data-testid="github-token-input"
            value={ghTokenInput}
            onChange={(e) => setGhTokenInput(e.target.value)}
            placeholder={
              ghStatus?.token_masked
                ? tx(`已保存 (${ghStatus.token_masked})，可输入新 PAT 替换`, `Saved (${ghStatus.token_masked})`)
                : 'ghp_... / github_pat_...'
            }
            className="rubber-input min-w-[240px] flex-1 rounded-lg border border-[#D6DCE6] bg-white px-3 py-2 font-mono text-[13.5px] text-[#0F172A] focus:outline-none"
          />
          <Button
            type="submit"
            data-testid="github-connect-btn"
            variant={ghStatus?.connected ? 'secondary' : 'primary'}
            size="md"
            loading={ghBusy}
            disabled={!ghTokenInput.trim() || ghBusy}
            leadingIcon={<Link2 className="h-3.5 w-3.5" />}
          >
            {ghStatus?.connected ? tx('更新令牌', 'Update') : tx('连接', 'Connect')}
          </Button>
        </form>

        {ghMatchRes && (
          <div className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] px-3.5 py-2.5 text-[12.5px] space-y-1.5">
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
                    {m.project_name} → <span className="font-mono font-semibold">{m.github_repo}</span>
                  </span>
                ))}
              </div>
            )}
          </div>
        )}
      </section>

      {/* MCP Client Registration */}
      <section className="surface-card relative overflow-hidden rounded-2xl p-6 space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2">
            <ShieldCheck className="h-4.5 w-4.5 text-[#059669]" />
            <h2 className="text-[16px] font-semibold text-[#0F172A]">
              {tx('MCP 注册', 'MCP Registration')}
            </h2>
          </div>
          <div className="flex flex-wrap items-center gap-2">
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
        </div>
        <div className="flex flex-wrap gap-2.5 text-[13px]">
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
      </section>
    </div>
  );
}
