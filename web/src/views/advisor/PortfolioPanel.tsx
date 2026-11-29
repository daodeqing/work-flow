import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  Activity,
  AlertTriangle,
  Archive,
  CheckCircle2,
  ClipboardCopy,
  Compass,
  FolderGit2,
  FolderOpen,
  GitBranch,
  PauseCircle,
  PlayCircle,
  RefreshCw,
  ShieldCheck,
  Sparkles,
  XCircle,
} from 'lucide-react';
import { hubApi } from '../../api/client';
import { intelligenceApi } from '../../api/intelligence';
import { ClientSourceBadge } from '../../components/StatusBadge';
import { Button } from '../../components/ui/Button';
import { useI18n } from '../../i18n';
import type {
  PortfolioBriefDto,
  ProjectAdvisorBriefDto,
  ProjectDto,
  ProjectStatus,
} from '../../types/api';

interface PortfolioPanelProps {
  portfolio: PortfolioBriefDto | null;
  projects: ProjectDto[];
  selectedProject: ProjectDto | null;
  loading: boolean;
  onRefresh: () => void;
  onRefreshApp?: () => void;
  onOpenProject?: (projectId: string) => void;
  onDiagnoseProject?: (projectId: string) => void;
  onNotice: (msg: string) => void;
}

function formatShortTime(iso: string | null | undefined): string {
  if (!iso) return '—';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso.slice(0, 16).replace('T', ' ');
  return `${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')} ${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
}

function safeInt(val: number | null | undefined, fallback = 0): number {
  return typeof val === 'number' && Number.isFinite(val) ? Math.round(val) : fallback;
}

function clampText(text: string | null | undefined, max = 260): string {
  const clean = (text ?? '').trim();
  if (clean.length <= max) return clean;
  return `${clean.slice(0, max - 1).trimEnd()}…`;
}

export function PortfolioPanel({
  portfolio,
  projects,
  selectedProject,
  loading,
  onRefresh,
  onRefreshApp,
  onOpenProject,
  onDiagnoseProject,
  onNotice,
}: PortfolioPanelProps) {
  const { tx } = useI18n();
  const [updatingProjectId, setUpdatingProjectId] = useState<string | null>(null);
  const [inspectId, setInspectId] = useState<string>('');
  const [projectBrief, setProjectBrief] = useState<ProjectAdvisorBriefDto | null>(null);
  const [loadingBrief, setLoadingBrief] = useState(false);
  const [briefError, setBriefError] = useState<string | null>(null);
  const inspectSectionRef = useRef<HTMLElement | null>(null);

  const inspectOptions = useMemo(() => {
    if (portfolio && portfolio.project_summaries.length > 0) {
      return portfolio.project_summaries.map((p) => ({
        id: p.project_id,
        name: p.project_name,
        stage: p.stage_label,
        completion: safeInt(p.completion_pct),
      }));
    }
    return projects.map((p) => ({
      id: p.id,
      name: p.name,
      stage: p.status,
      completion: 0,
    }));
  }, [portfolio, projects]);

  // Pick a sensible initial inspection target without resetting manual choices.
  useEffect(() => {
    if (inspectOptions.length === 0) return;
    if (inspectId && inspectOptions.some((o) => o.id === inspectId)) return;
    const preferred =
      (selectedProject && inspectOptions.find((o) => o.id === selectedProject.id)?.id) ||
      (portfolio?.stalled_decisions[0] &&
        inspectOptions.find((o) => o.id === portfolio.stalled_decisions[0].project_id)?.id) ||
      inspectOptions[0].id;
    setInspectId(preferred);
  }, [inspectOptions, inspectId, portfolio, selectedProject]);

  const fetchBrief = useCallback(
    async (projectId: string) => {
      if (!projectId) {
        setProjectBrief(null);
        setBriefError(null);
        return;
      }
      setLoadingBrief(true);
      setBriefError(null);
      try {
        const brief = await intelligenceApi.getProjectBrief(projectId);
        setProjectBrief(brief);
      } catch (err) {
        setProjectBrief(null);
        setBriefError(
          err instanceof Error
            ? err.message
            : tx('读取项目体检信息失败', 'Failed to load project brief'),
        );
      } finally {
        setLoadingBrief(false);
      }
    },
    [tx],
  );

  useEffect(() => {
    if (!inspectId) return;
    let active = true;
    setLoadingBrief(true);
    setBriefError(null);
    intelligenceApi
      .getProjectBrief(inspectId)
      .then((brief) => {
        if (active) setProjectBrief(brief);
      })
      .catch((err) => {
        if (active) {
          setProjectBrief(null);
          setBriefError(
            err instanceof Error
              ? err.message
              : tx('读取项目体检信息失败', 'Failed to load project brief'),
          );
        }
      })
      .finally(() => {
        if (active) setLoadingBrief(false);
      });
    return () => {
      active = false;
    };
  }, [inspectId, tx]);

  const handleStatusChange = async (
    projectId: string,
    projectName: string,
    nextStatus: ProjectStatus,
  ) => {
    setUpdatingProjectId(projectId);
    try {
      await hubApi.updateProject(projectId, { status: nextStatus });
      const label =
        nextStatus === 'in_progress'
          ? tx('进行中', 'In Progress')
          : nextStatus === 'paused'
            ? tx('已暂停', 'Paused')
            : tx('已归档', 'Archived');
      onNotice(`${projectName} -> ${label}`);
      onRefresh();
      onRefreshApp?.();
    } catch (err) {
      onNotice(err instanceof Error ? err.message : String(err));
    } finally {
      setUpdatingProjectId(null);
    }
  };

  const handleOpenDir = async (projectId: string) => {
    try {
      await hubApi.openProjectDir(projectId);
    } catch (err) {
      onNotice(err instanceof Error ? err.message : String(err));
    }
  };

  const handleOpenWorktree = async (projectId: string, path: string) => {
    try {
      await intelligenceApi.openProjectWorktree(projectId, path);
    } catch (err) {
      onNotice(
        err instanceof Error
          ? err.message
          : tx('打开 Worktree 目录失败', 'Failed to open worktree'),
      );
    }
  };

  const handleCopyPack = async (pack: string) => {
    try {
      await navigator.clipboard.writeText(pack);
      onNotice(tx('项目任务包已复制', 'Task pack copied'));
    } catch {
      onNotice(tx('复制失败，请检查剪贴板权限', 'Clipboard copy failed'));
    }
  };

  const handleJumpInspect = (projectId: string) => {
    setInspectId(projectId);
    inspectSectionRef.current?.scrollIntoView({ behavior: 'smooth', block: 'start' });
  };

  if (loading && !portfolio) {
    return (
      <div className="surface-card rounded-2xl border border-[#E3E8F0] p-6 text-[13px] text-[#64748B]">
        {tx('正在聚合全局 WIP 与项目态势…', 'Loading portfolio WIP governance & readiness...')}
      </div>
    );
  }

  if (!portfolio) {
    return (
      <div className="surface-card rounded-2xl border border-[#E3E8F0] p-6 flex flex-wrap items-center justify-between gap-3">
        <div className="text-[13px] text-[#475569]">
          {tx('暂未获取到全局态势数据，请重试加载。', 'Portfolio telemetry is unavailable right now.')}
        </div>
        <Button
          size="xs"
          variant="primary"
          leadingIcon={<RefreshCw className="h-3.5 w-3.5" />}
          onClick={onRefresh}
        >
          {tx('重新加载', 'Retry')}
        </Button>
      </div>
    );
  }

  const { wip_health } = portfolio;
  const inProgressCount = safeInt(wip_health.in_progress_count);
  const wipLimit = Math.max(1, safeInt(wip_health.recommended_wip_limit, 3));
  const wipRatioPct = Math.min(100, Math.round((inProgressCount / wipLimit) * 100));

  const overloadMeta =
    wip_health.overload_level === 'overloaded'
      ? {
          cls: 'border-[#FECDD3] bg-[#FFF1F2] text-[#BE123C]',
          barCls: 'bg-[#E11D48]',
          label: tx('在途过载', 'WIP Overloaded'),
        }
      : wip_health.overload_level === 'elevated'
        ? {
            cls: 'border-[#FDE68A] bg-[#FFFBEB] text-[#B45309]',
            barCls: 'bg-[#D97706]',
            label: tx('轻微偏高', 'WIP Elevated'),
          }
        : {
            cls: 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]',
            barCls: 'bg-[#059669]',
            label: tx('节奏健康', 'WIP Healthy'),
          };

  const totalPreShipCount = projectBrief?.pre_ship_checks.length ?? 0;
  const passedPreShipCount = projectBrief
    ? projectBrief.pre_ship_checks.filter((c) => c.passed).length
    : 0;
  const preShipPct =
    totalPreShipCount > 0 ? Math.round((passedPreShipCount / totalPreShipCount) * 100) : 0;

  return (
    <div data-testid="portfolio-panel" className="space-y-4">
      {/* 1. WIP Governance Hero */}
      <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2 min-w-0">
            <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-[#EFF6FF] text-[#2563EB]">
              <Compass className="h-4 w-4" />
            </span>
            <h2 className="text-[14.5px] font-semibold text-[#0F172A]">
              {tx('全局 WIP 作战态势', 'Portfolio WIP Governance')}
            </h2>
            <span
              className={`rounded-full border px-2 py-0.5 text-[11px] font-semibold ${overloadMeta.cls}`}
            >
              {overloadMeta.label}
            </span>
          </div>
          <div className="flex items-center gap-2 shrink-0">
            <span className="text-[11px] text-[#64748B] tabular-nums hidden sm:inline">
              {formatShortTime(portfolio.generated_at)}
            </span>
            <Button
              size="xs"
              variant="secondary"
              leadingIcon={<RefreshCw className="h-3.5 w-3.5" />}
              onClick={onRefresh}
              disabled={loading}
            >
              {tx('刷新态势', 'Refresh')}
            </Button>
          </div>
        </div>

        <div className="grid grid-cols-2 gap-2.5 md:grid-cols-4">
          <div className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] px-3 py-2.5 space-y-1.5">
            <div className="text-[11px] font-medium text-[#64748B]">
              {tx('在途 / 建议上限', 'In Progress / Limit')}
            </div>
            <div className="text-[19px] font-semibold leading-tight tabular-nums text-[#0F172A]">
              {inProgressCount}
              <span className="text-[13px] font-normal text-[#64748B]"> / {wipLimit}</span>
            </div>
            <div className="h-1.5 w-full overflow-hidden rounded-full bg-[#E2E8F0]">
              <div
                className={`h-full rounded-full ${overloadMeta.barCls}`}
                style={{ width: `${wipRatioPct}%` }}
              />
            </div>
          </div>

          <div className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] px-3 py-2.5">
            <div className="text-[11px] font-medium text-[#64748B]">
              {tx('临近收尾', 'Near Finish')}
            </div>
            <div className="mt-1 text-[19px] font-semibold leading-tight tabular-nums text-[#047857]">
              {safeInt(wip_health.near_finish_count)}
            </div>
            <div className="mt-0.5 text-[10.5px] text-[#64748B]">
              {tx('优先冲刺交付', 'Ready to close')}
            </div>
          </div>

          <div className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] px-3 py-2.5">
            <div className="text-[11px] font-medium text-[#64748B]">
              {tx('停滞告警', 'Stalled')}
            </div>
            <div className="mt-1 text-[19px] font-semibold leading-tight tabular-nums text-[#B45309]">
              {safeInt(wip_health.stalled_count)}
            </div>
            <div className="mt-0.5 text-[10.5px] text-[#64748B]">
              {tx('建议决定去留', 'Needs triage')}
            </div>
          </div>

          <div className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] px-3 py-2.5">
            <div className="text-[11px] font-medium text-[#64748B]">
              {tx('已完工 / 总计', 'Completed / Total')}
            </div>
            <div className="mt-1 text-[19px] font-semibold leading-tight tabular-nums text-[#2563EB]">
              {safeInt(wip_health.completed_count)}
              <span className="text-[13px] font-normal text-[#64748B]">
                {' '}
                / {safeInt(wip_health.total_projects)}
              </span>
            </div>
            <div className="mt-0.5 text-[10.5px] text-[#64748B]">
              {tx('全局项目资产', 'Tracked portfolio')}
            </div>
          </div>
        </div>

        {wip_health.focus_projects.length > 0 && (
          <div className="flex flex-wrap items-center gap-1.5 text-[12px]">
            <span className="font-medium text-[#475569]">{tx('优先收口:', 'Focus:')}</span>
            {wip_health.focus_projects.map((name) => {
              const matched = portfolio.project_summaries.find((p) => p.project_name === name);
              return (
                <button
                  key={name}
                  type="button"
                  onClick={() => matched && handleJumpInspect(matched.project_id)}
                  className="max-w-[200px] truncate rounded-full border border-[#BFDBFE] bg-[#EFF6FF] px-2.5 py-0.5 text-[11.5px] font-medium text-[#1D4ED8] hover:bg-[#DBEAFE]"
                >
                  {name}
                </button>
              );
            })}
          </div>
        )}

        {portfolio.daily_focus_items.length > 0 && (
          <div className="rounded-xl border border-[#E3E8F0] bg-[#F8FAFC] p-3">
            <div className="text-[11.5px] font-semibold text-[#334155]">
              {tx('今日聚焦建议', 'Daily Focus')}
            </div>
            <ul className="mt-1.5 space-y-1 text-[12px] text-[#334155]">
              {portfolio.daily_focus_items.map((item, idx) => (
                <li key={idx} className="flex items-start gap-2 min-w-0">
                  <span className="mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center rounded-full bg-[#EFF6FF] font-mono text-[10px] font-semibold text-[#1D4ED8]">
                    {idx + 1}
                  </span>
                  <span className="min-w-0 break-words leading-snug">{item}</span>
                </li>
              ))}
            </ul>
          </div>
        )}
      </section>

      {/* 2. Stalled Project Decision Cards */}
      <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h3 className="text-[14px] font-semibold text-[#0F172A]">
            {tx('停滞决策建议卡', 'Stalled Project Decisions')} ({portfolio.stalled_decisions.length})
          </h3>
          <span className="text-[11.5px] text-[#64748B]">
            {tx('一键切换状态：继续 / 暂停 / 归档', '1-click status triage')}
          </span>
        </div>

        {portfolio.stalled_decisions.length === 0 ? (
          <div className="rounded-xl border border-dashed border-[#CBD5E1] bg-[#FAFBFD] p-4 text-[12.5px] text-[#64748B]">
            {tx('当前没有停滞项目，保持低 WIP 节奏。', 'No stalled projects detected right now.')}
          </div>
        ) : (
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
            {portfolio.stalled_decisions.map((card) => {
              const actionBadge =
                card.recommended_action === 'finish_sprint'
                  ? {
                      cls: 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]',
                      text: tx('建议冲刺收尾', 'Finish Sprint'),
                    }
                  : card.recommended_action === 'pause_archive'
                    ? {
                        cls: 'border-[#E2E8F0] bg-[#F1F5F9] text-[#475569]',
                        text: tx('建议暂缓归档', 'Pause / Archive'),
                      }
                    : {
                        cls: 'border-[#FDE68A] bg-[#FFFBEB] text-[#B45309]',
                        text: tx('建议唤醒重启', 'Revive'),
                      };
              const busy = updatingProjectId === card.project_id;
              return (
                <article
                  key={card.project_id}
                  className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-3.5 flex flex-col justify-between gap-2.5 min-w-0"
                >
                  <div className="space-y-1.5 min-w-0">
                    <div className="flex flex-wrap items-center justify-between gap-1.5">
                      <span className="text-[13px] font-semibold text-[#0F172A] truncate max-w-[220px]">
                        {card.project_name}
                      </span>
                      <span
                        className={`rounded-full border px-2 py-0.5 text-[11px] font-semibold shrink-0 ${actionBadge.cls}`}
                      >
                        {actionBadge.text}
                      </span>
                    </div>
                    <div className="flex flex-wrap gap-2 text-[11.5px] text-[#64748B] tabular-nums">
                      <span>{tx(`闲置 ${safeInt(card.stale_days)} 天`, `${safeInt(card.stale_days)}d stale`)}</span>
                      <span>
                        {tx(`完成度 ${safeInt(card.completion_pct)}%`, `${safeInt(card.completion_pct)}% done`)}
                      </span>
                      <span>{tx(`脏文件 ${safeInt(card.dirty_files)}`, `${safeInt(card.dirty_files)} dirty`)}</span>
                      <span>{tx(`PR ${safeInt(card.open_prs)}`, `${safeInt(card.open_prs)} PRs`)}</span>
                    </div>
                    <p className="text-[12px] text-[#334155] leading-relaxed break-words">
                      {clampText(card.rationale, 240)}
                    </p>
                    {card.quick_steps.length > 0 && (
                      <ul className="space-y-0.5 text-[11.5px] text-[#475569]">
                        {card.quick_steps.slice(0, 3).map((step, i) => (
                          <li key={i} className="break-words">
                            • {step}
                          </li>
                        ))}
                      </ul>
                    )}
                  </div>

                  <div className="flex flex-wrap items-center gap-1.5 pt-2 border-t border-[#E3E8F0]">
                    <Button
                      size="xs"
                      variant="primary"
                      disabled={busy}
                      leadingIcon={<PlayCircle className="h-3 w-3" />}
                      onClick={() =>
                        void handleStatusChange(card.project_id, card.project_name, 'in_progress')
                      }
                    >
                      {tx('继续', 'Resume')}
                    </Button>
                    <Button
                      size="xs"
                      variant="secondary"
                      disabled={busy}
                      leadingIcon={<PauseCircle className="h-3 w-3" />}
                      onClick={() =>
                        void handleStatusChange(card.project_id, card.project_name, 'paused')
                      }
                    >
                      {tx('暂停', 'Pause')}
                    </Button>
                    <Button
                      size="xs"
                      variant="ghost"
                      disabled={busy}
                      leadingIcon={<Archive className="h-3 w-3" />}
                      onClick={() =>
                        void handleStatusChange(card.project_id, card.project_name, 'archived')
                      }
                    >
                      {tx('归档', 'Archive')}
                    </Button>
                    <div className="ml-auto flex items-center gap-1">
                      <Button
                        size="xs"
                        variant="subtle"
                        onClick={() => handleJumpInspect(card.project_id)}
                      >
                        {tx('体检', 'Inspect')}
                      </Button>
                      {onDiagnoseProject && (
                        <Button
                          size="xs"
                          variant="accent"
                          leadingIcon={<Sparkles className="h-3 w-3" />}
                          onClick={() => onDiagnoseProject(card.project_id)}
                        >
                          {tx('诊断', 'Diagnose')}
                        </Button>
                      )}
                    </div>
                  </div>
                </article>
              );
            })}
          </div>
        )}
      </section>

      {/* 3. Silent Progress & Git Hygiene Alerts */}
      <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5 min-w-0">
          <div className="flex items-center gap-2">
            <Activity className="h-4 w-4 shrink-0 text-[#7C3AED]" />
            <h3 className="text-[14px] font-semibold text-[#0F172A]">
              {tx('静默进展预警', 'Silent Progress Alerts')} ({portfolio.silent_progress_projects.length})
            </h3>
          </div>
          {portfolio.silent_progress_projects.length === 0 ? (
            <div className="text-[12px] text-[#64748B]">
              {tx('近期会话均有交接记录，暂无静默推进偏差。', 'All recent sessions have up-to-date handoffs.')}
            </div>
          ) : (
            <div className="space-y-2">
              {portfolio.silent_progress_projects.map((item) => (
                <div
                  key={item.project_id}
                  className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-2.5 flex flex-wrap items-center justify-between gap-2 min-w-0"
                >
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-1.5 text-[12.5px] font-semibold text-[#0F172A]">
                      <span className="truncate max-w-[180px]">{item.project_name}</span>
                      <span className="rounded-full bg-[#F5F3FF] px-1.5 py-0.5 text-[10.5px] font-medium text-[#6D28D9] shrink-0">
                        {tx(
                          `${safeInt(item.silent_progress_sessions)} 次未记录`,
                          `${safeInt(item.silent_progress_sessions)} unlogged`,
                        )}
                      </span>
                    </div>
                    <div className="mt-0.5 text-[11px] text-[#64748B] truncate">
                      {tx('会话', 'Session')}: {formatShortTime(item.last_session_at)} ·{' '}
                      {tx('交接', 'Handoff')}: {formatShortTime(item.last_handoff_at)}
                    </div>
                  </div>
                  <div className="flex items-center gap-1 shrink-0">
                    {onOpenProject && (
                      <Button
                        size="xs"
                        variant="secondary"
                        onClick={() => onOpenProject(item.project_id)}
                      >
                        {tx('打开', 'Open')}
                      </Button>
                    )}
                    {onDiagnoseProject && (
                      <Button
                        size="xs"
                        variant="subtle"
                        onClick={() => onDiagnoseProject(item.project_id)}
                      >
                        {tx('复盘', 'Brief')}
                      </Button>
                    )}
                  </div>
                </div>
              ))}
            </div>
          )}
        </section>

        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5 min-w-0">
          <div className="flex items-center gap-2">
            <AlertTriangle className="h-4 w-4 shrink-0 text-[#D97706]" />
            <h3 className="text-[14px] font-semibold text-[#0F172A]">
              {tx('Git 卫生检查', 'Git Hygiene Alerts')} ({portfolio.hygiene_alerts.length})
            </h3>
          </div>
          {portfolio.hygiene_alerts.length === 0 ? (
            <div className="text-[12px] text-[#64748B]">
              {tx('本地工作区干净，无大额未提交或未推送滞留。', 'Working trees look clean across tracked projects.')}
            </div>
          ) : (
            <div className="space-y-2">
              {portfolio.hygiene_alerts.map((item) => (
                <div
                  key={item.project_id}
                  className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-2.5 flex flex-wrap items-center justify-between gap-2 min-w-0"
                >
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-1.5 text-[12.5px] font-semibold text-[#0F172A]">
                      <span className="truncate max-w-[160px]">{item.project_name}</span>
                      {item.branch && (
                        <span className="inline-flex items-center gap-1 rounded bg-[#F1F5F9] px-1.5 py-0.5 font-mono text-[10.5px] font-normal text-[#475569] max-w-[130px] truncate">
                          <GitBranch className="h-3 w-3 shrink-0" />
                          <span className="truncate">{item.branch}</span>
                        </span>
                      )}
                    </div>
                    <div className="mt-1 flex flex-wrap gap-1.5 text-[11px] tabular-nums">
                      {safeInt(item.changed_files) > 0 && (
                        <span className="rounded bg-[#FFFBEB] px-1.5 py-0.5 text-[#B45309]">
                          {tx(`脏文件 ${safeInt(item.changed_files)}`, `${safeInt(item.changed_files)} dirty`)}
                        </span>
                      )}
                      {safeInt(item.unpushed_commits) > 0 && (
                        <span className="rounded bg-[#EFF6FF] px-1.5 py-0.5 text-[#1D4ED8]">
                          {tx(
                            `待推送 ${safeInt(item.unpushed_commits)}`,
                            `${safeInt(item.unpushed_commits)} unpushed`,
                          )}
                        </span>
                      )}
                      {safeInt(item.stash_count) > 0 && (
                        <span className="rounded bg-[#F1F5F9] px-1.5 py-0.5 text-[#475569]">
                          stash {safeInt(item.stash_count)}
                        </span>
                      )}
                      {safeInt(item.worktree_count) > 1 && (
                        <span className="rounded bg-[#F5F3FF] px-1.5 py-0.5 text-[#6D28D9]">
                          worktrees {safeInt(item.worktree_count)}
                        </span>
                      )}
                    </div>
                  </div>
                  <div className="flex items-center gap-1 shrink-0">
                    <Button
                      size="xs"
                      variant="ghost"
                      leadingIcon={<FolderOpen className="h-3 w-3" />}
                      onClick={() => void handleOpenDir(item.project_id)}
                    >
                      {tx('目录', 'Folder')}
                    </Button>
                    <Button
                      size="xs"
                      variant="secondary"
                      onClick={() => handleJumpInspect(item.project_id)}
                    >
                      {tx('体检', 'Inspect')}
                    </Button>
                  </div>
                </div>
              ))}
            </div>
          )}
        </section>
      </div>

      {/* 4. Single-Project Deep Inspection */}
      <section
        ref={inspectSectionRef}
        className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3"
      >
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2 min-w-0">
            <ShieldCheck className="h-4 w-4 shrink-0 text-[#059669]" />
            <h3 className="text-[14px] font-semibold text-[#0F172A] truncate">
              {tx('单项目深度体检 · Pre-Ship 与时间线', 'Single-Project Readiness & Storyline')}
            </h3>
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            <select
              aria-label={tx('选择体检项目', 'Select project to inspect')}
              value={inspectId}
              onChange={(e) => setInspectId(e.target.value)}
              className="max-w-[210px] rounded-lg border border-[#D6DCE6] bg-white px-2.5 py-1 text-[12px]"
            >
              {inspectOptions.map((opt) => (
                <option key={opt.id} value={opt.id}>
                  {opt.name} ({opt.completion}%)
                </option>
              ))}
            </select>
            <Button
              size="xs"
              variant="secondary"
              disabled={!inspectId || loadingBrief}
              onClick={() => void fetchBrief(inspectId)}
            >
              {tx('重新扫描', 'Rescan')}
            </Button>
            {projectBrief?.task_context_pack && (
              <Button
                size="xs"
                variant="secondary"
                leadingIcon={<ClipboardCopy className="h-3 w-3" />}
                onClick={() => void handleCopyPack(projectBrief.task_context_pack)}
              >
                {tx('复制任务包', 'Copy Pack')}
              </Button>
            )}
            {inspectId && onDiagnoseProject && (
              <Button
                size="xs"
                variant="primary"
                leadingIcon={<Sparkles className="h-3 w-3" />}
                onClick={() => onDiagnoseProject(inspectId)}
              >
                {tx('AI 诊断', 'AI Diagnose')}
              </Button>
            )}
          </div>
        </div>

        {briefError && (
          <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[#FECDD3] bg-[#FFF1F2] px-3 py-2 text-[12px] text-[#BE123C]">
            <span className="min-w-0 break-words">{briefError}</span>
            <Button size="xs" variant="secondary" onClick={() => void fetchBrief(inspectId)}>
              {tx('重试', 'Retry')}
            </Button>
          </div>
        )}

        {loadingBrief && !projectBrief ? (
          <div className="text-[12.5px] text-[#64748B]">
            {tx('正在读取仓库状态、Pre-Ship 检查与近期事件…', 'Scanning repository readiness & storyline...')}
          </div>
        ) : !projectBrief ? (
          <div className="text-[12.5px] text-[#64748B]">
            {tx('选择一个项目查看发布前体检清单与时间线。', 'Select a project to inspect Pre-Ship readiness & timeline.')}
          </div>
        ) : (
          <div className="space-y-3">
            {/* Project Telemetry Strip */}
            <div className="flex flex-wrap items-center gap-2 rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] px-3 py-2 text-[12px]">
              <span className="font-semibold text-[#0F172A]">{projectBrief.stage_label}</span>
              <span className="rounded bg-[#EFF6FF] px-1.5 py-0.5 text-[11px] font-semibold text-[#1D4ED8] tabular-nums">
                {safeInt(projectBrief.completion_pct)}%
              </span>
              {projectBrief.dominant_client && (
                <ClientSourceBadge source={projectBrief.dominant_client} compact />
              )}
              {projectBrief.dominant_model && (
                <span className="rounded bg-[#F1F5F9] px-1.5 py-0.5 font-mono text-[11px] text-[#334155]">
                  {projectBrief.dominant_model}
                </span>
              )}
              {projectBrief.git_branch && (
                <span className="inline-flex items-center gap-1 font-mono text-[11px] text-[#475569]">
                  <GitBranch className="h-3 w-3 shrink-0" />
                  {projectBrief.git_branch}
                </span>
              )}
              {safeInt(projectBrief.failed_ci_count) > 0 && (
                <span className="rounded bg-[#FFF1F2] px-1.5 py-0.5 text-[11px] font-semibold text-[#BE123C]">
                  {tx(
                    `CI 失败 ${safeInt(projectBrief.failed_ci_count)}`,
                    `Failed CI: ${safeInt(projectBrief.failed_ci_count)}`,
                  )}
                </span>
              )}
              {safeInt(projectBrief.linked_ideas_count) > 0 && (
                <span className="rounded bg-[#F5F3FF] px-1.5 py-0.5 text-[11px] text-[#6D28D9]">
                  {tx(
                    `关联灵感 ${safeInt(projectBrief.linked_ideas_count)}`,
                    `Linked ideas: ${safeInt(projectBrief.linked_ideas_count)}`,
                  )}
                </span>
              )}
            </div>

            <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
              {/* Pre-Ship Checks */}
              <div className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-3 space-y-2 min-w-0">
                <div className="flex items-center justify-between text-[12.5px] font-semibold text-[#0F172A]">
                  <span>{tx('发售前自检清单', 'Pre-Ship Readiness')}</span>
                  <span
                    className={`tabular-nums ${
                      totalPreShipCount > 0 && passedPreShipCount === totalPreShipCount
                        ? 'text-[#047857]'
                        : 'text-[#2563EB]'
                    }`}
                  >
                    {passedPreShipCount}/{totalPreShipCount} ({preShipPct}%)
                  </span>
                </div>
                <div className="h-1.5 w-full overflow-hidden rounded-full bg-[#E2E8F0]">
                  <div
                    className={`h-full rounded-full ${
                      totalPreShipCount > 0 && passedPreShipCount === totalPreShipCount
                        ? 'bg-[#059669]'
                        : 'bg-[#2563EB]'
                    }`}
                    style={{ width: `${preShipPct}%` }}
                  />
                </div>
                <div className="space-y-1.5 pt-0.5">
                  {projectBrief.pre_ship_checks.map((chk) => (
                    <div key={chk.key} className="flex items-start gap-2 text-[12px] min-w-0">
                      {chk.passed ? (
                        <CheckCircle2 className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[#059669]" />
                      ) : (
                        <XCircle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[#DC2626]" />
                      )}
                      <div className="min-w-0 break-words">
                        <span className="font-medium text-[#0F172A]">{chk.label}</span>
                        {chk.detail && (
                          <span className="ml-1.5 text-[11.5px] text-[#64748B]">{chk.detail}</span>
                        )}
                      </div>
                    </div>
                  ))}
                </div>
                {projectBrief.deterministic_next_steps.length > 0 && (
                  <div className="pt-2 border-t border-[#E3E8F0]">
                    <div className="text-[11.5px] font-semibold text-[#334155]">
                      {tx('确定性下一步', 'Next Steps')}
                    </div>
                    <ol className="mt-1 space-y-0.5 text-[11.5px] text-[#475569]">
                      {projectBrief.deterministic_next_steps.map((s, idx) => (
                        <li key={idx} className="break-words">
                          {idx + 1}. {s}
                        </li>
                      ))}
                    </ol>
                  </div>
                )}
              </div>

              {/* Project Storyline */}
              <div className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-3 space-y-2 min-w-0">
                <div className="text-[12.5px] font-semibold text-[#0F172A]">
                  {tx('近期演进脉络', 'Project Storyline')} ({projectBrief.storyline.length})
                </div>
                {projectBrief.storyline.length === 0 ? (
                  <div className="text-[12px] text-[#64748B]">
                    {tx('暂无近期事件记录。', 'No recent storyline events found.')}
                  </div>
                ) : (
                  <div className="max-h-[260px] overflow-y-auto space-y-1.5 pr-1">
                    {projectBrief.storyline.map((ev, idx) => (
                      <div
                        key={idx}
                        className="rounded-lg border border-[#E3E8F0] bg-white px-2.5 py-2 text-[11.5px]"
                      >
                        <div className="flex flex-wrap items-center justify-between gap-1">
                          <div className="flex flex-wrap items-center gap-1.5 font-medium text-[#0F172A] min-w-0">
                            <span className="rounded bg-[#F1F5F9] px-1 py-0.5 font-mono text-[10px] text-[#475569] shrink-0">
                              {ev.kind}
                            </span>
                            {ev.client && <ClientSourceBadge source={ev.client} compact />}
                            <span className="break-words">{ev.title}</span>
                          </div>
                          <span className="font-mono text-[10.5px] text-[#64748B] shrink-0">
                            {formatShortTime(ev.timestamp)}
                          </span>
                        </div>
                        {ev.detail && (
                          <div className="mt-1 text-[11px] text-[#64748B] line-clamp-2 break-words">
                            {ev.detail}
                          </div>
                        )}
                      </div>
                    ))}
                  </div>
                )}
              </div>
            </div>

            {projectBrief.worktrees.length > 0 && (
              <div className="flex flex-wrap items-center gap-1.5 text-[11.5px]">
                <span className="inline-flex items-center gap-1 font-medium text-[#475569]">
                  <FolderGit2 className="h-3.5 w-3.5" />
                  Worktrees:
                </span>
                {projectBrief.worktrees.map((wt) => (
                  <button
                    key={wt.path}
                    type="button"
                    onClick={() => void handleOpenWorktree(projectBrief.project_id, wt.path)}
                    className={`max-w-[240px] truncate rounded-full border px-2.5 py-0.5 text-[11px] ${
                      wt.dirty
                        ? 'border-[#FDE68A] bg-[#FFFBEB] text-[#B45309]'
                        : 'border-[#E3E8F0] bg-white text-[#334155]'
                    } hover:border-[#93C5FD]`}
                  >
                    {wt.branch || wt.head_short || 'detached'}
                    {wt.dirty ? ` · ${safeInt(wt.changed_files)} dirty` : ''}
                  </button>
                ))}
              </div>
            )}
          </div>
        )}
      </section>
    </div>
  );
}
