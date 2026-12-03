import { useEffect, useRef, useState } from 'react';
import { Check, ChevronDown, GitBranch, GitPullRequest, Play, Tag } from '../assets/work-flow-action-icons';
import { toast } from 'sonner';
import { hubApi, invokeNativeTauri, isNativeTauriRuntime } from '../api/client';
import { useI18n } from '../i18n';
import type { ProjectDto, ProjectProgressSummaryDto, ProjectStatus } from '../types/api';
import { resolveProjectClientBadges } from '../utils/projects';
import {
  achievementKindMeta,
  formatAchievementRefBadge,
} from './AchievementVisuals';
import { ProjectChatLineChart } from './Charts';
import { ProjectPortrait } from './ProjectPortrait';
import {
  CLIENT_BRAND_THEMES,
  PROJECT_STATUS_THEMES,
  StalledBadge,
  StatusAnimatedIcon,
} from './StatusBadge';
import { Button } from './ui/Button';
import { OlaSpotlightSurface } from './ui/OlaSpotlight';

const STATUS_SPOT_RGB: Record<ProjectStatus, string> = {
  in_progress: '37 99 235',
  incubating: '124 58 237',
  completed: '5 150 105',
  paused: '217 119 6',
  archived: '100 116 139',
};

const ALL_STATUSES: ProjectStatus[] = [
  'in_progress',
  'incubating',
  'completed',
  'paused',
  'archived',
];

export interface ProjectShowcaseCardProps {
  project: ProjectDto;
  progress?: ProjectProgressSummaryDto;
  selected?: boolean;
  subtitleHint?: string;
  batchMode?: boolean;
  batchChecked?: boolean;
  onToggleBatch?: (project: ProjectDto) => void;
  testId?: string;
  onInspect: (project: ProjectDto) => void;
  onStatusChange: (project: ProjectDto, status: ProjectStatus) => Promise<void>;
}

/**
 * Compact, high-density "项目画像卡" (Project Portrait Card).
 * Displays SVG Portrait + Name + Clickable Animated Status Pill + Client Dots
 * + Compact Maturity Bar / Latest Shipped Anchor + 7-Day Smooth Chat Line Chart.
 */
export function ProjectShowcaseCard({
  project,
  progress,
  selected = false,
  subtitleHint,
  batchMode = false,
  batchChecked = false,
  onToggleBatch,
  testId,
  onInspect,
  onStatusChange,
}: ProjectShowcaseCardProps) {
  const { tx, statusLabel, clientLabel } = useI18n();
  const [bursting, setBursting] = useState(false);
  const [switching, setSwitching] = useState(false);
  const [resuming, setResuming] = useState(false);
  const [menuOpen, setMenuOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);
  const statusTriggerRef = useRef<HTMLButtonElement>(null);

  const buildFallbackHandoffText = () => {
    const ls = project.latest_session;
    const parts = [
      `# ${project.name} (${project.slug})`,
      project.local_path ? `目录: ${project.local_path}` : '',
      ls?.git_branch || progress?.git.branch
        ? `分支: ${ls?.git_branch || progress?.git.branch}`
        : '',
      ls ? `最近会话: ${clientLabel(ls.client)} (${ls.external_session_id})` : '',
      ls?.cd_resume_command ? `恢复命令: ${ls.cd_resume_command}` : '',
      project.next_action ? `下一步: ${project.next_action}` : '',
      project.latest_handoff_summary
        ? `上次停在:\n${project.latest_handoff_summary}`
        : '',
    ].filter(Boolean);
    return parts.join('\n');
  };

  const handleContinueDev = async (e: React.MouseEvent) => {
    e.stopPropagation();
    if (resuming) return;
    setResuming(true);
    try {
      const ls = project.latest_session;
      if (isNativeTauriRuntime() && ls?.can_direct_resume) {
        try {
          await invokeNativeTauri('advisor_launch_session_resume', {
            client: ls.client,
            sessionId: ls.external_session_id,
            workspacePath: project.local_path ?? null,
          });
          toast.success(tx(`已拉起 ${clientLabel(ls.client)} 会话继续开发`, `Resumed ${clientLabel(ls.client)} session`));
          return;
        } catch (err) {
          const fallback = ls.cd_resume_command || ls.resume_command || buildFallbackHandoffText();
          await navigator.clipboard?.writeText(fallback).catch(() => {});
          toast.warning(
            err instanceof Error
              ? tx(`直接恢复失败，已复制恢复命令/交接：${err.message}`, `Launch failed; copied command: ${err.message}`)
              : tx('直接恢复失败，已复制恢复命令', 'Launch failed; copied resume command'),
          );
          return;
        }
      }
      const capsule = await hubApi.getProjectCapsule(project.id).catch(() => null);
      const body = [
        ls?.cd_resume_command ? `# 终端恢复命令\n${ls.cd_resume_command}` : '',
        capsule?.capsule_text || buildFallbackHandoffText(),
      ]
        .filter(Boolean)
        .join('\n\n');
      await navigator.clipboard.writeText(body);
      toast.success(tx('已复制交接摘要与目录信息，可粘贴到新客户端继续', 'Copied handoff summary'));
    } catch {
      toast.error(tx('复制交接失败', 'Failed to copy handoff'));
    } finally {
      setResuming(false);
    }
  };

  useEffect(() => {
    if (!menuOpen) return;
    const onDown = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        setMenuOpen(false);
      }
    };
    window.addEventListener('mousedown', onDown);
    return () => window.removeEventListener('mousedown', onDown);
  }, [menuOpen]);

  const theme = PROJECT_STATUS_THEMES[project.status] ?? PROJECT_STATUS_THEMES.incubating;

  const sources = resolveProjectClientBadges(project);

  const handleSelectStatus = async (next: ProjectStatus) => {
    setMenuOpen(false);
    if (next === project.status || switching) return;
    setSwitching(true);
    setBursting(true);
    try {
      await onStatusChange(project, next);
    } finally {
      setSwitching(false);
      window.setTimeout(() => setBursting(false), 460);
    }
  };

  const handleCardClick = () => {
    if (batchMode && onToggleBatch) {
      onToggleBatch(project);
      return;
    }
    onInspect(project);
  };

  return (
    <article
      data-testid={testId ?? `project-card-${project.slug}`}
      onClick={handleCardClick}
      className={`showcase-card surface-card tactile-card-press relative overflow-visible cursor-pointer rounded-2xl border flex flex-col justify-between ${
        batchMode && batchChecked
          ? 'border-[#2563EB] ring-2 ring-[#3B82F6]/30 bg-[#EFF6FF]/35'
          : selected
            ? 'border-[#2563EB] ring-2 ring-[#3B82F6]/25 shadow-[0_8px_24px_-10px_rgb(37_99_235/0.22)]'
            : `${theme.cardBorder} ${theme.cardHoverBorder}`
      } ${bursting ? 'status-switch-burst' : ''}`}
    >
      <div
        aria-hidden="true"
        className="absolute inset-x-0 top-0 h-[2px] overflow-hidden rounded-t-2xl opacity-55 pointer-events-none"
      >
        <div className={`h-full w-full ${theme.barCls}`} />
      </div>

      <OlaSpotlightSurface
        spotRgb={STATUS_SPOT_RGB[project.status] ?? '37 99 235'}
        className="relative z-10 p-4 space-y-2.5 flex-1 flex flex-col rounded-2xl"
      >
        {/* Row 1: SVG Project Portrait + Name + Status Pill */}
        <div className="flex items-center justify-between gap-2.5 min-w-0">
          <div className="flex items-center gap-2.5 min-w-0 flex-1">
            {batchMode && (
              <span
                aria-hidden="true"
                className={`inline-flex h-4.5 w-4.5 shrink-0 items-center justify-center rounded-md border ${
                  batchChecked
                    ? 'border-[#2563EB] bg-[#2563EB] text-white'
                    : 'border-[#94A3B8] bg-white text-transparent'
                }`}
              >
                <Check className="h-3 w-3" />
              </span>
            )}
            <ProjectPortrait
              name={project.name}
              slug={project.slug}
              status={project.status}
              size="sm"
            />
            <div className="min-w-0 flex-1">
              <h3 className="text-[14.5px] font-semibold tracking-[-0.01em] text-[#0F172A] leading-snug">
                <button
                  type="button"
                  title={project.local_path ? `${project.name} (${project.local_path})` : project.name}
                  aria-pressed={batchMode ? batchChecked : undefined}
                  onClick={(event) => {
                    event.stopPropagation();
                    handleCardClick();
                  }}
                  className="block max-w-full cursor-pointer truncate rounded text-left hover:text-[#214ca9]"
                >
                  {project.name}
                </button>
              </h3>
              {subtitleHint && (
                <div
                  title={project.local_path ?? subtitleHint}
                  className="font-mono text-[11px] text-[#526074] truncate leading-tight"
                >
                  {subtitleHint}
                </div>
              )}
            </div>
          </div>

          <div
            ref={menuRef}
            className="relative shrink-0"
            onClick={(e) => e.stopPropagation()}
            onKeyDown={(e) => {
              if (e.key === 'Escape' && menuOpen) {
                e.stopPropagation();
                setMenuOpen(false);
                statusTriggerRef.current?.focus();
              }
            }}
          >
            <Button
              ref={statusTriggerRef}
              size="xs"
              aria-busy={switching || undefined}
              aria-disabled={switching || undefined}
              aria-expanded={menuOpen}
              title={tx('切换状态', 'Switch status')}
              onClick={() => {
                if (!switching) setMenuOpen((v) => !v);
              }}
              data-status={project.status}
              variant="subtle"
              className={`rounded-full ${theme.badgeCls}`}
            >
              <StatusAnimatedIcon status={project.status} size="xs" />
              <span>{statusLabel(project.status)}</span>
              <ChevronDown className="h-3 w-3 opacity-75" />
            </Button>

            {menuOpen && (
              <div
                role="group"
                aria-label={tx('项目状态', 'Project status')}
                className="panel-enter absolute right-0 top-full z-40 mt-1.5 w-34 rounded-xl border border-[#CBD5E1] bg-white p-1 shadow-[0_14px_34px_-8px_rgb(15_23_42/0.2)]"
              >
                {ALL_STATUSES.map((st) => {
                  const stTheme = PROJECT_STATUS_THEMES[st];
                  const active = st === project.status;
                  return (
                    <Button
                      key={st}
                      variant="ghost"
                      size="xs"
                      aria-pressed={active}
                      onClick={() => {
                        statusTriggerRef.current?.focus();
                        void handleSelectStatus(st);
                      }}
                      className="w-full justify-start text-left"
                    >
                      <span
                        className="inline-flex h-4 w-4 shrink-0 items-center justify-center rounded-full text-white"
                        style={{ backgroundColor: stTheme.hex }}
                      >
                        <StatusAnimatedIcon status={st} size="xs" />
                      </span>
                      <span className="truncate">{statusLabel(st)}</span>
                    </Button>
                  );
                })}
              </div>
            )}
          </div>
        </div>

        {/* Row 2: Clean Dot-Based Client Indicators + optional Stalled pulse */}
        <div className="flex items-center justify-between gap-2 min-h-[20px]">
          <div className="flex flex-wrap items-center gap-2.5 min-w-0">
            {sources.slice(0, 3).map((item) => {
              const cTheme =
                CLIENT_BRAND_THEMES[item.source as keyof typeof CLIENT_BRAND_THEMES] ??
                CLIENT_BRAND_THEMES.manual;
              const display = clientLabel(item.source, item.label);
              return (
                <span
                  key={`${item.source}-${item.label ?? ''}`}
                  title={display}
                  className="inline-flex items-center gap-1.5 text-[12px] font-medium text-[#334155] leading-none whitespace-nowrap max-w-[120px]"
                >
                  <span className={`h-2 w-2 rounded-full shrink-0 ${cTheme.dotCls}`} />
                  <span className="truncate">{display}</span>
                </span>
              );
            })}
            {sources.length > 3 && (
              <span className="text-[11.5px] font-semibold text-[#526074] tabular-nums">
                +{sources.length - 3}
              </span>
            )}
          </div>

          {project.stalled && <StalledBadge staleDays={project.stale_days} />}
        </div>

        {/* Row 2.5: Clean Maturity Progress + Latest Shipped Anchor */}
        {progress &&
          (progress.percent !== null ||
            progress.git.is_git_repo ||
            progress.github_repo ||
            progress.latest_achievement) && (
            <div className="space-y-1.5 pt-0.5">
              {progress.percent !== null ? (
                <div className="space-y-1">
                  <div className="flex items-center justify-between gap-2 text-[11.5px]">
                    <span className="font-medium text-[#475569] truncate">
                      {progress.stage_label}
                    </span>
                    <span className="shrink-0 font-semibold text-[#0F172A] tabular-nums">
                      {progress.completed !== null && progress.total !== null
                        ? `${progress.completed}/${progress.total} · ${progress.percent}%`
                        : `${progress.percent}%`}
                    </span>
                  </div>
                  <div className="h-[5px] w-full overflow-hidden rounded-full bg-[#EEF2F7]">
                    <div
                      className="h-full rounded-full transition-[width] duration-300"
                      style={{
                        width: `${Math.max(progress.percent, progress.percent > 0 ? 6 : 0)}%`,
                        backgroundColor: theme.hex,
                      }}
                    />
                  </div>
                </div>
              ) : (
                progress.git.is_git_repo &&
                (progress.git.latest_tag ||
                  progress.git.merged_pr_count > 0 ||
                  progress.git.commits_14d > 0) && (
                  <div className="flex flex-wrap items-center gap-2 text-[11.5px] font-medium text-[#526074] tabular-nums">
                    {progress.git.latest_tag && (
                      <span className="inline-flex items-center gap-1 text-[#1D4ED8] font-semibold">
                        <Tag className="h-3 w-3 shrink-0" />
                        <span>{progress.git.latest_tag}</span>
                      </span>
                    )}
                    {progress.git.merged_pr_count > 0 && (
                      <span className="inline-flex items-center gap-1 text-[#6D28D9] font-semibold">
                        <GitPullRequest className="h-3 w-3 shrink-0" />
                        <span>PR {progress.git.merged_pr_count}</span>
                      </span>
                    )}
                    {progress.git.commits_14d > 0 && (
                      <span>
                        {tx(`14天 ${progress.git.commits_14d}提交`, `${progress.git.commits_14d} commits`)}
                      </span>
                    )}
                  </div>
                )
              )}

              {(progress.github_repo || (progress.open_prs_count ?? 0) > 0 || progress.ci_conclusion) && (
                <div className="flex flex-wrap items-center gap-2 text-[11px] font-medium text-[#526074] tabular-nums">
                  {progress.github_repo && (
                    <span className="font-mono text-[#334155] truncate max-w-[155px]">
                      {progress.github_repo}
                    </span>
                  )}
                  {(progress.open_prs_count ?? 0) > 0 && (
                    <span className="inline-flex items-center gap-1 text-[#6D28D9] font-semibold">
                      <GitPullRequest className="h-3 w-3 shrink-0" />
                      <span>{tx(`${progress.open_prs_count} 开 PR`, `${progress.open_prs_count} open PR`)}</span>
                    </span>
                  )}
                  {progress.ci_conclusion && (
                    <span
                      title={tx(
                        `自动构建与测试状态：${progress.ci_conclusion === 'success' ? '通过' : progress.ci_conclusion === 'failure' ? '失败' : progress.ci_conclusion}`,
                        `Automated build & test (CI): ${progress.ci_conclusion}`,
                      )}
                      className={`inline-flex items-center gap-1 font-semibold ${
                        progress.ci_conclusion === 'success'
                          ? 'text-[#059669]'
                          : progress.ci_conclusion === 'failure'
                            ? 'text-[#E11D48]'
                            : 'text-[#D97706]'
                      }`}
                    >
                      <span className="h-1.5 w-1.5 rounded-full bg-current" />
                      <span>{tx('构建', 'CI')}</span>
                    </span>
                  )}
                </div>
              )}

              {progress.latest_achievement && (() => {
                const ach = progress.latest_achievement;
                const meta = achievementKindMeta(ach.kind);
                const AchIcon = meta.Icon;
                const refBadge = formatAchievementRefBadge(ach);
                return (
                  <div
                    className="flex items-center gap-1.5 text-[11.5px] text-[#475569] min-w-0"
                    title={ach.title}
                  >
                    <AchIcon className="h-3 w-3 shrink-0 text-[#526074]" />
                    {refBadge && (
                      <span className="shrink-0 font-mono text-[11px] font-semibold text-[#0F172A]">
                        {refBadge}
                      </span>
                    )}
                    <span className="min-w-0 truncate">{ach.title}</span>
                  </div>
                );
              })()}
            </div>
          )}

        {/* Row 3: Borderless 7-Day Chat Line Chart separated cleanly by hairline */}
        <div className="mt-auto border-t border-[#EEF2F7] pt-3 space-y-2.5">
          <ProjectChatLineChart
            values={project.recent_activity_7d ?? []}
            dates={project.recent_activity_dates_7d}
            status={project.status}
            size="compact"
            label={`${project.name} ${tx('近7天聊天次数', '7d chat count')}`}
          />

          {(project.latest_session || project.next_action || project.latest_handoff_summary) && (
            <div className="flex items-center justify-between gap-2 rounded-xl border border-[#E6ECF5] bg-[#FAFBFD] px-2.5 py-1.5 text-[11px]">
              <div className="min-w-0 flex-1 space-y-0.5">
                {project.latest_session && (
                  <div className="flex items-center gap-1.5 min-w-0 font-medium text-[#334155]">
                    <span className="shrink-0 font-semibold text-[#1D4ED8]">
                      {clientLabel(project.latest_session.client)}
                    </span>
                    {project.latest_session.git_branch && (
                      <span className="inline-flex items-center gap-0.5 font-mono text-[#526074] truncate max-w-[110px]">
                        <GitBranch className="h-2.5 w-2.5 shrink-0" />
                        <span className="truncate">{project.latest_session.git_branch}</span>
                      </span>
                    )}
                  </div>
                )}
                <div
                  className="truncate text-[#526074]"
                  title={
                    project.next_action ||
                    project.latest_session?.title ||
                    project.latest_handoff_summary ||
                    ''
                  }
                >
                  {project.next_action ||
                    project.latest_session?.title ||
                    project.latest_handoff_summary}
                </div>
              </div>
              <Button
                size="xs"
                variant="subtle"
                loading={resuming}
                data-testid={`project-continue-${project.slug}`}
                title={
                  project.latest_session?.can_direct_resume
                    ? tx('恢复原客户端会话继续开发', 'Resume last client session')
                    : tx('复制交接摘要继续开发', 'Copy handoff summary to continue')
                }
                onClick={handleContinueDev}
                leadingIcon={<Play />}
                className="shrink-0"
              >
                <span>{tx('继续开发', 'Resume')}</span>
              </Button>
            </div>
          )}
        </div>
      </OlaSpotlightSurface>
    </article>
  );
}
