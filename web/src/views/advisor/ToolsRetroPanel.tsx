import { useMemo, useState, type FormEvent } from 'react';
import {
  Activity,
  AlertTriangle,
  BookmarkPlus,
  Check,
  ChevronDown,
  ChevronUp,
  Clock,
  Copy,
  Download,
  ExternalLink,
  Flame,
  Lightbulb,
  Link2,
  Rocket,
  Route,
  Search,
  ShieldAlert,
  ShieldCheck,
  Sparkles,
  Terminal,
} from 'lucide-react';
import { advisorApi } from '../../api/advisor';
import { hubApi, openExternalUrl } from '../../api/client';
import { intelligenceApi } from '../../api/intelligence';
import { ClientSourceBadge } from '../../components/StatusBadge';
import { Button } from '../../components/ui/Button';
import { useI18n } from '../../i18n';
import type {
  ClientSource,
  DevPortItemDto,
  ErrorTriageResponseDto,
  FrictionPatternDto,
  FrictionReportDto,
  IdeaProjectMatchDto,
  IdeaRadarResponseDto,
  PrimaryClient,
  ProjectDto,
  SanitizeTextResponse,
  SecretScanResponseDto,
  SessionResumeGroupDto,
  SessionSnippetHitDto,
  TaskRouteRecommendationDto,
  WeeklyRetroDto,
} from '../../types/api';

export interface ToolsRetroPanelProps {
  projects: ProjectDto[];
  retro: WeeklyRetroDto | null;
  retroDays: 7 | 30;
  onChangeRetroDays: (d: 7 | 30) => void;
  friction: FrictionReportDto | null;
  ideaRadar: IdeaRadarResponseDto | null;
  resumeGroups: SessionResumeGroupDto[];
  onRefresh: () => void;
  onRefreshApp?: () => void;
  onOpenProject?: (projectId: string) => void;
  onNotice: (msg: string) => void;
}

type ResumeClientFilter = 'all' | PrimaryClient;
type SessionOutcome = 'smooth' | 'tweaked' | 'off_track';

const RESUME_CLIENT_FILTERS: { id: ResumeClientFilter; zh: string; en: string }[] = [
  { id: 'all', zh: '全部', en: 'All' },
  { id: 'antigravity', zh: 'Antigravity', en: 'Antigravity' },
  { id: 'codex', zh: 'Codex', en: 'Codex' },
  { id: 'claude', zh: 'Claude', en: 'Claude' },
  { id: 't3', zh: 'T3', en: 'T3' },
];

function safeNum(v: number | null | undefined): number {
  return typeof v === 'number' && Number.isFinite(v) ? v : 0;
}

function formatHour(h: number): string {
  const clamped = Math.max(0, Math.min(23, Math.round(safeNum(h))));
  return `${String(clamped).padStart(2, '0')}:00`;
}

function formatShortDate(iso: string | null | undefined): string {
  if (!iso) return '';
  if (/^\d{4}-\d{2}-\d{2}$/.test(iso)) return iso;
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso.slice(0, 10);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
}

function formatShortTime(iso: string | null | undefined): string {
  if (!iso) return '';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso.slice(0, 16).replace('T', ' ');
  return `${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')} ${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
}

function formatMatchPct(score: number): string {
  const safe = safeNum(score);
  const pct = safe <= 1 ? Math.round(safe * 100) : Math.round(safe);
  return `${Math.max(0, Math.min(100, pct))}%`;
}

export function ToolsRetroPanel({
  projects,
  retro,
  retroDays,
  onChangeRetroDays,
  friction,
  ideaRadar,
  resumeGroups,
  onRefresh,
  onRefreshApp,
  onNotice,
}: ToolsRetroPanelProps) {
  const { tx } = useI18n();

  // Retro markdown preview collapse toggle
  const [showRetroMd, setShowRetroMd] = useState(true);

  // On-demand Dev Ports (0 background polling!)
  const [ports, setPorts] = useState<DevPortItemDto[] | null>(null);
  const [portsBusy, setPortsBusy] = useState(false);

  // Session resume filters & optimistic 3-state feedback
  const [resumeClientFilter, setResumeClientFilter] = useState<ResumeClientFilter>('all');
  const [resumeQuery, setResumeQuery] = useState('');
  const [feedbackOverrides, setFeedbackOverrides] = useState<Record<string, SessionOutcome>>({});
  const [feedbackBusyId, setFeedbackBusyId] = useState<string | null>(null);

  // Idea Radar actions
  const [ideaBusyKey, setIdeaBusyKey] = useState<string | null>(null);

  // Friction Distiller actions & sample excerpts toggles
  const [savingExpId, setSavingExpId] = useState<string | null>(null);
  const [savedExpIds, setSavedExpIds] = useState<Record<string, boolean>>({});
  const [expandedFrictionIds, setExpandedFrictionIds] = useState<Record<string, boolean>>({});

  // Snippets search
  const [snippetQ, setSnippetQ] = useState('');
  const [snippets, setSnippets] = useState<SessionSnippetHitDto[]>([]);
  const [snippetsBusy, setSnippetsBusy] = useState(false);
  const [snippetsSearched, setSnippetsSearched] = useState(false);

  // Task router
  const [taskInput, setTaskInput] = useState('');
  const [routeResult, setRouteResult] = useState<TaskRouteRecommendationDto | null>(null);
  const [routeBusy, setRouteBusy] = useState(false);

  // Error triage
  const [errorInput, setErrorInput] = useState('');
  const [triageResult, setTriageResult] = useState<ErrorTriageResponseDto | null>(null);
  const [triageBusy, setTriageBusy] = useState(false);

  // Secret scan
  const [scanProjectId, setScanProjectId] = useState(projects[0]?.id ?? '');
  const [scanResult, setScanResult] = useState<SecretScanResponseDto | null>(null);
  const [scanBusy, setScanBusy] = useState(false);

  // Privacy Sanitizer Playground
  const [sanitizeInput, setSanitizeInput] = useState('');
  const [sanitizeResult, setSanitizeResult] = useState<SanitizeTextResponse | null>(null);
  const [sanitizeBusy, setSanitizeBusy] = useState(false);

  const effectiveScanProjectId =
    scanProjectId && projects.some((p) => p.id === scanProjectId)
      ? scanProjectId
      : (projects[0]?.id ?? '');

  const copyText = async (text: string, msg: string) => {
    try {
      await navigator.clipboard?.writeText(text);
      onNotice(msg);
    } catch {
      onNotice(tx('剪贴板写入失败', 'Clipboard copy failed'));
    }
  };

  const handleProbePorts = async () => {
    setPortsBusy(true);
    try {
      const list = await intelligenceApi.getDevPorts();
      setPorts(list);
      onNotice(tx(`发现 ${list.length} 个监听端口`, `Found ${list.length} listening ports`));
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('探测端口失败', 'Port probe failed'));
    } finally {
      setPortsBusy(false);
    }
  };

  const handleSessionFeedback = async (sessionId: string, outcome: SessionOutcome) => {
    setFeedbackBusyId(sessionId);
    setFeedbackOverrides((prev) => ({ ...prev, [sessionId]: outcome }));
    try {
      await intelligenceApi.upsertSessionFeedback(sessionId, { outcome });
      const label =
        outcome === 'smooth'
          ? tx('顺畅', 'Smooth')
          : outcome === 'tweaked'
            ? tx('需微调', 'Tweaked')
            : tx('跑偏', 'Off track');
      onNotice(tx(`已标记会话反馈：${label}`, `Marked session: ${label}`));
      onRefresh();
    } catch (err) {
      setFeedbackOverrides((prev) => {
        const next = { ...prev };
        delete next[sessionId];
        return next;
      });
      onNotice(err instanceof Error ? err.message : tx('保存反馈失败', 'Feedback failed'));
    } finally {
      setFeedbackBusyId(null);
    }
  };

  const handleLinkIdea = async (m: IdeaProjectMatchDto) => {
    if (!m.recommended_project_id) return;
    const key = `link:${m.idea_id}`;
    setIdeaBusyKey(key);
    try {
      await hubApi.updateIdea(m.idea_id, { project_id: m.recommended_project_id });
      onNotice(
        tx(
          `已关联「${m.idea_title}」至 ${m.recommended_project_name ?? '目标项目'}`,
          `Linked "${m.idea_title}" to ${m.recommended_project_name ?? 'project'}`,
        ),
      );
      onRefresh();
      onRefreshApp?.();
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('关联项目失败', 'Link failed'));
    } finally {
      setIdeaBusyKey(null);
    }
  };

  const handleIncubateIdea = async (m: IdeaProjectMatchDto) => {
    const key = `incubate:${m.idea_id}`;
    setIdeaBusyKey(key);
    try {
      const res = await hubApi.incubateIdea(m.idea_id, {
        name: m.idea_title,
        initial_status: 'incubating',
        description: m.rationale || undefined,
      });
      onNotice(
        tx(
          `已孵化新项目「${res.project.name}」`,
          `Incubated project "${res.project.name}"`,
        ),
      );
      onRefresh();
      onRefreshApp?.();
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('孵化项目失败', 'Incubate failed'));
    } finally {
      setIdeaBusyKey(null);
    }
  };

  const handleSaveFrictionExperience = async (p: FrictionPatternDto) => {
    setSavingExpId(p.id);
    try {
      await intelligenceApi.createExperience({
        category: 'friction',
        title: p.pattern_summary,
        summary: p.draft_rule,
        evidence: p.sample_excerpts,
        suggested_rule_text: p.draft_rule,
        source: 'friction_distiller',
        pinned: false,
      });
      setSavedExpIds((prev) => ({ ...prev, [p.id]: true }));
      onNotice(tx('已存入经验卡', 'Saved to experience cards'));
      onRefresh();
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('保存经验失败', 'Save experience failed'));
    } finally {
      setSavingExpId(null);
    }
  };

  const handleSearchSnippets = async (e: FormEvent) => {
    e.preventDefault();
    setSnippetsBusy(true);
    try {
      const hits = await intelligenceApi.searchSnippets({ q: snippetQ.trim(), limit: 15 });
      setSnippets(hits);
      setSnippetsSearched(true);
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('搜索片段失败', 'Snippet search failed'));
    } finally {
      setSnippetsBusy(false);
    }
  };

  const handleTaskRoute = async (e: FormEvent) => {
    e.preventDefault();
    if (!taskInput.trim()) return;
    setRouteBusy(true);
    try {
      const rec = await intelligenceApi.recommendTaskRoute({
        task_description: taskInput.trim(),
        project_id: effectiveScanProjectId || null,
      });
      setRouteResult(rec);
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('任务路由失败', 'Task routing failed'));
    } finally {
      setRouteBusy(false);
    }
  };

  const handleErrorTriage = async (e: FormEvent) => {
    e.preventDefault();
    if (!errorInput.trim()) return;
    setTriageBusy(true);
    try {
      const res = await intelligenceApi.triageError({
        error_text: errorInput.trim(),
        project_id: effectiveScanProjectId || null,
      });
      setTriageResult(res);
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('报错分诊失败', 'Error triage failed'));
    } finally {
      setTriageBusy(false);
    }
  };

  const handleSecretScan = async () => {
    if (!effectiveScanProjectId) return;
    setScanBusy(true);
    try {
      const res = await intelligenceApi.secretScanProject(effectiveScanProjectId);
      setScanResult(res);
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('密钥体检失败', 'Secret scan failed'));
    } finally {
      setScanBusy(false);
    }
  };

  const handleSanitizeTest = async (e: FormEvent) => {
    e.preventDefault();
    if (!sanitizeInput.trim()) return;
    setSanitizeBusy(true);
    try {
      const res = await intelligenceApi.sanitizeText(sanitizeInput);
      setSanitizeResult(res);
      onNotice(
        tx(
          `本地脱敏完成（替换 ${res.redactions_count} 处）`,
          `Sanitized (${res.redactions_count} redactions)`,
        ),
      );
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('脱敏测试失败', 'Sanitize test failed'));
    } finally {
      setSanitizeBusy(false);
    }
  };

  const handleDownloadRetroMd = () => {
    if (!retro) return;
    const blob = new Blob([retro.markdown_export], { type: 'text/markdown;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `work-flow-retro-${retro.window_days}d.md`;
    a.click();
    URL.revokeObjectURL(url);
  };

  const filteredResumeGroups = useMemo(() => {
    const q = resumeQuery.trim().toLowerCase();
    return resumeGroups
      .map((grp) => {
        const grpMatch =
          !q ||
          grp.project_name.toLowerCase().includes(q) ||
          (grp.git_branch ?? '').toLowerCase().includes(q);
        const sessions = grp.sessions.filter((sess) => {
          if (resumeClientFilter !== 'all' && sess.client !== resumeClientFilter) {
            return false;
          }
          if (!q || grpMatch) return true;
          return (
            sess.title.toLowerCase().includes(q) ||
            (sess.primary_model ?? '').toLowerCase().includes(q) ||
            (sess.resume_command ?? '').toLowerCase().includes(q)
          );
        });
        return { ...grp, sessions };
      })
      .filter((grp) => grp.sessions.length > 0);
  }, [resumeGroups, resumeClientFilter, resumeQuery]);

  const filteredSessionCount = useMemo(
    () => filteredResumeGroups.reduce((acc, g) => acc + g.sessions.length, 0),
    [filteredResumeGroups],
  );

  return (
    <div className="space-y-4">
      {/* 1. Engineering Retro Hero */}
      <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2 min-w-0">
            <h2 className="text-[14.5px] font-semibold text-[#0F172A]">
              {tx('工程复盘', 'Engineering Retro')} ({retroDays}d)
            </h2>
            {retro && (retro.range_start || retro.range_end) && (
              <span className="rounded-full border border-[#E3E8F0] bg-[#FAFBFD] px-2.5 py-0.5 font-mono text-[11px] text-[#64748B] tabular-nums">
                {formatShortDate(retro.range_start)} ~ {formatShortDate(retro.range_end)}
              </span>
            )}
          </div>
          <div className="flex flex-wrap items-center gap-1">
            <Button
              size="xs"
              variant={retroDays === 7 ? 'primary' : 'secondary'}
              onClick={() => onChangeRetroDays(7)}
            >
              7d
            </Button>
            <Button
              size="xs"
              variant={retroDays === 30 ? 'primary' : 'secondary'}
              onClick={() => onChangeRetroDays(30)}
            >
              30d
            </Button>
            {retro && (
              <>
                <Button
                  size="xs"
                  variant="subtle"
                  leadingIcon={<Copy className="h-3 w-3" />}
                  onClick={() =>
                    void copyText(
                      retro.markdown_export,
                      tx('已复制复盘稿', 'Copied retro Markdown'),
                    )
                  }
                >
                  {tx('复制', 'Copy')}
                </Button>
                <Button
                  size="xs"
                  variant="secondary"
                  leadingIcon={<Download className="h-3 w-3" />}
                  onClick={handleDownloadRetroMd}
                >
                  .md
                </Button>
                <Button
                  size="xs"
                  variant="ghost"
                  leadingIcon={
                    showRetroMd ? (
                      <ChevronUp className="h-3 w-3" />
                    ) : (
                      <ChevronDown className="h-3 w-3" />
                    )
                  }
                  onClick={() => setShowRetroMd((v) => !v)}
                >
                  {showRetroMd ? tx('收起', 'Hide') : tx('预览', 'Preview')}
                </Button>
              </>
            )}
          </div>
        </div>

        {retro ? (
          <div className="space-y-3">
            {/* 5-KPI Summary Grid */}
            <div className="grid grid-cols-2 gap-2 sm:grid-cols-5">
              <div className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] px-3 py-2">
                <div className="text-[11px] text-[#64748B]">{tx('会话数', 'Sessions')}</div>
                <div className="mt-0.5 text-[18px] font-semibold text-[#0F172A] tabular-nums">
                  {safeNum(retro.total_sessions)}
                </div>
              </div>
              <div className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] px-3 py-2">
                <div className="text-[11px] text-[#64748B]">{tx('交接记录', 'Handoffs')}</div>
                <div className="mt-0.5 text-[18px] font-semibold text-[#2563EB] tabular-nums">
                  {safeNum(retro.total_handoffs)}
                </div>
              </div>
              <div className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] px-3 py-2">
                <div className="text-[11px] text-[#64748B]">{tx('合并 PR', 'Merged PRs')}</div>
                <div className="mt-0.5 text-[18px] font-semibold text-[#047857] tabular-nums">
                  {safeNum(retro.merged_prs)}
                </div>
              </div>
              <div className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] px-3 py-2">
                <div className="text-[11px] text-[#64748B]">{tx('发版', 'Releases')}</div>
                <div className="mt-0.5 text-[18px] font-semibold text-[#7C3AED] tabular-nums">
                  {safeNum(retro.releases_count)}
                </div>
              </div>
              <div className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] px-3 py-2">
                <div className="text-[11px] text-[#64748B]">{tx('里程碑', 'Milestones')}</div>
                <div className="mt-0.5 text-[18px] font-semibold text-[#D97706] tabular-nums">
                  {safeNum(retro.completed_milestones)}
                </div>
              </div>
            </div>

            {/* Active & Stalled Pills + Peak Hours + Top Client/Model */}
            <div className="flex flex-wrap items-center gap-2 text-[11.5px]">
              {retro.peak_hours.length > 0 && (
                <span className="inline-flex items-center gap-1 rounded-full border border-[#DBEAFE] bg-[#EFF6FF] px-2.5 py-0.5 font-medium text-[#1D4ED8] tabular-nums">
                  <Clock className="h-3 w-3" />
                  <span>
                    {tx('高峰时段', 'Peak')}: {retro.peak_hours.slice(0, 4).map(formatHour).join(', ')}
                  </span>
                </span>
              )}
              {retro.top_client && <ClientSourceBadge source={retro.top_client} compact />}
              {retro.top_model && (
                <span className="rounded-full border border-[#E3E8F0] bg-[#F1F5F9] px-2.5 py-0.5 font-mono text-[11px] text-[#334155]">
                  {retro.top_model}
                </span>
              )}
            </div>

            {(retro.active_projects.length > 0 || retro.stalled_projects.length > 0) && (
              <div className="flex flex-wrap items-center gap-2 text-[11.5px]">
                {retro.active_projects.length > 0 && (
                  <div className="flex flex-wrap items-center gap-1">
                    <span className="font-medium text-[#475569]">{tx('活跃:', 'Active:')}</span>
                    {retro.active_projects.map((name) => (
                      <span
                        key={name}
                        className="rounded-full border border-[#A7F3D0] bg-[#ECFDF5] px-2 py-0.5 text-[11px] font-medium text-[#047857]"
                      >
                        {name}
                      </span>
                    ))}
                  </div>
                )}
                {retro.stalled_projects.length > 0 && (
                  <div className="flex flex-wrap items-center gap-1">
                    <span className="font-medium text-[#475569]">{tx('停滞:', 'Stalled:')}</span>
                    {retro.stalled_projects.map((name) => (
                      <span
                        key={name}
                        className="rounded-full border border-[#FDE68A] bg-[#FFFBEB] px-2 py-0.5 text-[11px] font-medium text-[#B45309]"
                      >
                        {name}
                      </span>
                    ))}
                  </div>
                )}
              </div>
            )}

            {/* Next Week Focus Action List */}
            {retro.next_week_focus.length > 0 && (
              <div className="rounded-xl border border-[#E3E8F0] bg-[#F8FAFC] p-3">
                <div className="text-[11.5px] font-semibold text-[#334155]">
                  {tx('下周聚焦动作', 'Next Week Focus')}
                </div>
                <ol className="mt-1.5 space-y-1 text-[12px] text-[#334155]">
                  {retro.next_week_focus.map((item, idx) => (
                    <li key={idx} className="flex items-start gap-1.5">
                      <span className="mt-0.5 font-mono text-[11px] text-[#2563EB] tabular-nums">
                        {idx + 1}.
                      </span>
                      <span>{item}</span>
                    </li>
                  ))}
                </ol>
              </div>
            )}

            {/* Collapsible / Scrollable Markdown Preview */}
            {showRetroMd && (
              <pre className="max-h-48 overflow-auto rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-3 font-mono text-[11.5px] whitespace-pre-wrap text-[#334155]">
                {retro.markdown_export}
              </pre>
            )}
          </div>
        ) : (
          <div className="text-[12px] text-[#64748B]">
            {tx('正在加载复盘统计…', 'Loading retro summary...')}
          </div>
        )}
      </section>

      {/* 2. Actionable Idea-to-Project Radar & Prompt Friction Distiller */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3 min-w-0">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-1.5 text-[13.5px] font-semibold text-[#0F172A]">
              <Lightbulb className="h-4 w-4 text-[#7C3AED]" />
              <span>{tx('灵感落地雷达', 'Idea-to-Project Radar')}</span>
            </div>
            {ideaRadar && (
              <span className="rounded-full bg-[#F5F3FF] px-2 py-0.5 text-[11px] font-semibold text-[#6D28D9] tabular-nums">
                {ideaRadar.total_inbox_ideas} {tx('条收件箱', 'inbox')}
              </span>
            )}
          </div>

          {!ideaRadar || ideaRadar.matches.length === 0 ? (
            <div className="rounded-xl border border-dashed border-[#CBD5E1] p-4 text-[12px] text-[#64748B]">
              {tx('收件箱暂无待匹配灵感。', 'No inbox ideas to match.')}
            </div>
          ) : (
            <div className="max-h-80 overflow-y-auto space-y-2 pr-1">
              {ideaRadar.matches.map((m) => {
                const linking = ideaBusyKey === `link:${m.idea_id}`;
                const incubating = ideaBusyKey === `incubate:${m.idea_id}`;
                const busy = linking || incubating;
                return (
                  <div
                    key={m.idea_id}
                    className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-3 text-[12px] space-y-2"
                  >
                    <div className="flex flex-wrap items-start justify-between gap-1.5">
                      <span className="font-semibold text-[#0F172A] break-words">
                        {m.idea_title}
                      </span>
                      <div className="flex items-center gap-1 shrink-0">
                        <span className="rounded bg-[#F1F5F9] px-1.5 py-0.5 font-mono text-[10.5px] text-[#475569]">
                          {m.triage_kind}
                        </span>
                        {m.match_score > 0 && (
                          <span className="rounded bg-[#EFF6FF] px-1.5 py-0.5 text-[10.5px] font-semibold text-[#1D4ED8] tabular-nums">
                            {formatMatchPct(m.match_score)}
                          </span>
                        )}
                      </div>
                    </div>

                    <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
                      <span className="rounded-full border border-[#DDD6FE] bg-[#F5F3FF] px-2 py-0.5 font-medium text-[#6D28D9]">
                        {m.recommended_project_name || m.action_hint}
                      </span>
                      <span className="text-[#64748B]">{m.rationale}</span>
                    </div>

                    <div className="flex flex-wrap items-center justify-end gap-1.5 border-t border-[#EEF2F7] pt-2">
                      {m.recommended_project_id && (
                        <Button
                          size="xs"
                          variant="secondary"
                          loading={linking}
                          disabled={busy}
                          leadingIcon={<Link2 className="h-3 w-3" />}
                          onClick={() => void handleLinkIdea(m)}
                        >
                          {tx('关联', 'Link')}
                        </Button>
                      )}
                      <Button
                        size="xs"
                        variant="primary"
                        loading={incubating}
                        disabled={busy}
                        leadingIcon={<Rocket className="h-3 w-3" />}
                        onClick={() => void handleIncubateIdea(m)}
                      >
                        {tx('孵化', 'Incubate')}
                      </Button>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </section>

        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3 min-w-0">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-1.5 text-[13.5px] font-semibold text-[#0F172A]">
              <Flame className="h-4 w-4 text-[#D97706]" />
              <span>{tx('高频摩擦句蒸馏', 'Prompt Friction Distiller')}</span>
            </div>
            {friction && (
              <span className="rounded-full bg-[#FFFBEB] px-2 py-0.5 text-[11px] font-medium text-[#B45309] tabular-nums">
                {friction.scanned_sessions} {tx('会话扫描', 'scanned')}
              </span>
            )}
          </div>

          {!friction || friction.patterns.length === 0 ? (
            <div className="rounded-xl border border-dashed border-[#CBD5E1] p-4 text-[12px] text-[#64748B]">
              {tx('未发现重复纠偏模式。', 'No repeated friction patterns detected.')}
            </div>
          ) : (
            <div className="max-h-80 overflow-y-auto space-y-2.5 pr-1">
              {friction.patterns.map((p) => {
                const isExpanded = Boolean(expandedFrictionIds[p.id]);
                const isSaved = Boolean(savedExpIds[p.id]);
                return (
                  <div
                    key={p.id}
                    className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-3 text-[12px] space-y-2"
                  >
                    <div className="flex flex-wrap items-start justify-between gap-2">
                      <span className="font-semibold text-[#0F172A]">{p.pattern_summary}</span>
                      <span className="shrink-0 rounded-full border border-[#FDE68A] bg-[#FFFBEB] px-2 py-0.5 text-[11px] font-semibold text-[#B45309] tabular-nums">
                        {p.occurrences}x
                      </span>
                    </div>

                    {p.affected_clients.length > 0 && (
                      <div className="flex flex-wrap items-center gap-1">
                        {p.affected_clients.map((client) => (
                          <ClientSourceBadge key={client} source={client} compact />
                        ))}
                      </div>
                    )}

                    <div className="rounded-lg border border-[#E3E8F0] bg-white px-2.5 py-1.5 text-[11.5px] text-[#334155]">
                      {p.draft_rule}
                    </div>

                    <div className="flex flex-wrap items-center justify-between gap-1.5">
                      {p.sample_excerpts.length > 0 ? (
                        <Button
                          size="xs"
                          variant="ghost"
                          leadingIcon={
                            isExpanded ? (
                              <ChevronUp className="h-3 w-3" />
                            ) : (
                              <ChevronDown className="h-3 w-3" />
                            )
                          }
                          onClick={() =>
                            setExpandedFrictionIds((prev) => ({
                              ...prev,
                              [p.id]: !prev[p.id],
                            }))
                          }
                        >
                          {tx(`例句 (${p.sample_excerpts.length})`, `Samples (${p.sample_excerpts.length})`)}
                        </Button>
                      ) : (
                        <span />
                      )}

                      <div className="flex items-center gap-1.5">
                        <Button
                          size="xs"
                          variant="secondary"
                          leadingIcon={<Copy className="h-3 w-3" />}
                          onClick={() =>
                            void copyText(
                              p.draft_rule,
                              tx('已复制规则草稿', 'Copied draft rule'),
                            )
                          }
                        >
                          {tx('复制规则', 'Copy Rule')}
                        </Button>
                        <Button
                          size="xs"
                          variant={isSaved ? 'subtle' : 'primary'}
                          loading={savingExpId === p.id}
                          disabled={isSaved}
                          leadingIcon={
                            isSaved ? (
                              <Check className="h-3 w-3 text-[#059669]" />
                            ) : (
                              <BookmarkPlus className="h-3 w-3" />
                            )
                          }
                          onClick={() => void handleSaveFrictionExperience(p)}
                        >
                          {isSaved ? tx('已存', 'Saved') : tx('存经验', 'Save Exp')}
                        </Button>
                      </div>
                    </div>

                    {isExpanded && p.sample_excerpts.length > 0 && (
                      <ul className="space-y-1 border-t border-[#EEF2F7] pt-2 text-[11px] text-[#475569]">
                        {p.sample_excerpts.map((ex, idx) => (
                          <li
                            key={idx}
                            className="rounded border border-[#EEF2F7] bg-white px-2 py-1 font-mono break-words"
                          >
                            “{ex}”
                          </li>
                        ))}
                      </ul>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </section>
      </div>

      {/* 3. Native Session Resume Grouped by Project x Git Branch */}
      <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
              {tx('原生会话一键续接（项目 × 分支）', 'Session Resume (Project × Branch)')}
            </h3>
            <span className="rounded-full bg-[#F1F5F9] px-2 py-0.5 text-[11px] font-medium text-[#475569] tabular-nums">
              {filteredResumeGroups.length} {tx('分组', 'groups')} · {filteredSessionCount}{' '}
              {tx('会话', 'sessions')}
            </span>
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            <div className="flex flex-wrap items-center gap-1">
              {RESUME_CLIENT_FILTERS.map((f) => (
                <Button
                  key={f.id}
                  size="xs"
                  variant={resumeClientFilter === f.id ? 'primary' : 'secondary'}
                  onClick={() => setResumeClientFilter(f.id)}
                >
                  {tx(f.zh, f.en)}
                </Button>
              ))}
            </div>
            <input
              type="text"
              value={resumeQuery}
              onChange={(e) => setResumeQuery(e.target.value)}
              placeholder={tx('搜索项目/分支/标题…', 'Search project/branch/title...')}
              className="w-44 rounded-lg border border-[#D6DCE6] bg-white px-2.5 py-1 text-[12px] focus:border-[#2563EB] focus:outline-none"
            />
          </div>
        </div>

        {filteredResumeGroups.length === 0 ? (
          <div className="rounded-xl border border-dashed border-[#CBD5E1] p-4 text-[12px] text-[#64748B]">
            {tx('当前筛选条件下暂无可续接会话。', 'No sessions match current filters.')}
          </div>
        ) : (
          <div className="grid grid-cols-1 gap-2.5 md:grid-cols-2">
            {filteredResumeGroups.slice(0, 8).map((grp) => (
              <div
                key={`${grp.project_key}-${grp.git_branch ?? 'default'}`}
                className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-3 space-y-2 min-w-0"
              >
                <div className="flex items-center justify-between gap-2 text-[12px] font-semibold text-[#0F172A]">
                  <span className="truncate">{grp.project_name}</span>
                  {grp.git_branch && (
                    <span className="shrink-0 rounded bg-white px-2 py-0.5 font-mono text-[11px] text-[#2563EB] border border-[#E3E8F0] max-w-[140px] truncate">
                      {grp.git_branch}
                    </span>
                  )}
                </div>
                <div className="space-y-1.5">
                  {grp.sessions.slice(0, 4).map((sess) => {
                    const currentOutcome =
                      feedbackOverrides[sess.id] ?? (sess.feedback?.outcome as SessionOutcome | undefined);
                    const fbBusy = feedbackBusyId === sess.id;
                    return (
                      <div
                        key={sess.id}
                        className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[#E3E8F0] bg-white px-2.5 py-1.5 text-[11.5px]"
                      >
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-1.5 min-w-0">
                            <ClientSourceBadge source={sess.client} compact />
                            <span className="font-medium text-[#0F172A] truncate" title={sess.title}>
                              {sess.title}
                            </span>
                          </div>
                          <div className="mt-0.5 flex flex-wrap items-center gap-2 text-[10.5px] text-[#64748B] tabular-nums">
                            {sess.primary_model && (
                              <span className="font-mono truncate max-w-[150px]">
                                {sess.primary_model}
                              </span>
                            )}
                            <span>{safeNum(sess.message_count)} msg</span>
                          </div>
                        </div>

                        <div className="flex items-center gap-1 shrink-0">
                          <Button
                            size="xs"
                            variant={currentOutcome === 'smooth' ? 'primary' : 'ghost'}
                            disabled={fbBusy}
                            title={tx('顺畅', 'Smooth')}
                            aria-label={tx('顺畅', 'Smooth')}
                            onClick={() => void handleSessionFeedback(sess.id, 'smooth')}
                          >
                            👍
                          </Button>
                          <Button
                            size="xs"
                            variant={currentOutcome === 'tweaked' ? 'accent' : 'ghost'}
                            disabled={fbBusy}
                            title={tx('微调', 'Tweaked')}
                            aria-label={tx('微调', 'Tweaked')}
                            onClick={() => void handleSessionFeedback(sess.id, 'tweaked')}
                          >
                            🔧
                          </Button>
                          <Button
                            size="xs"
                            variant={currentOutcome === 'off_track' ? 'danger' : 'ghost'}
                            disabled={fbBusy}
                            title={tx('跑偏', 'Off Track')}
                            aria-label={tx('跑偏', 'Off Track')}
                            onClick={() => void handleSessionFeedback(sess.id, 'off_track')}
                          >
                            ⚠️
                          </Button>

                          {sess.resume_command && (
                            <>
                              <Button
                                size="xs"
                                variant="secondary"
                                onClick={() =>
                                  void copyText(
                                    sess.resume_command ?? '',
                                    tx('已复制续接命令', 'Copied resume cmd'),
                                  )
                                }
                              >
                                {tx('复制', 'Copy')}
                              </Button>
                              {advisorApi.isSupported() && (
                                <Button
                                  size="xs"
                                  variant="primary"
                                  leadingIcon={<Terminal className="h-3 w-3" />}
                                  onClick={() =>
                                    void advisorApi
                                      .launchSessionResume(
                                        sess.client,
                                        sess.external_session_id,
                                        sess.workspace_path,
                                      )
                                      .catch((err) =>
                                        onNotice(
                                          err instanceof Error ? err.message : 'Launch failed',
                                        ),
                                      )
                                  }
                                >
                                  {tx('终端', 'Launch')}
                                </Button>
                              )}
                            </>
                          )}
                        </div>
                      </div>
                    );
                  })}
                </div>
              </div>
            ))}
          </div>
        )}
      </section>

      {/* 4. Error Triage + Secret Hygiene Scan & Privacy Sanitizer Playground */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        {/* Error Triage */}
        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3 min-w-0">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-1.5 text-[13.5px] font-semibold text-[#0F172A]">
              <AlertTriangle className="h-4 w-4 text-[#E11D48]" />
              <span>{tx('报错历史分诊', 'Error Triage')}</span>
            </div>
            {triageResult && (
              <span className="rounded-full bg-[#EFF6FF] px-2 py-0.5 text-[11px] font-semibold text-[#1D4ED8] tabular-nums">
                {triageResult.local_matches.length} {tx('命中', 'matches')}
              </span>
            )}
          </div>

          <form onSubmit={(e) => void handleErrorTriage(e)} className="space-y-2">
            <textarea
              rows={3}
              value={errorInput}
              onChange={(e) => setErrorInput(e.target.value)}
              placeholder={tx(
                '粘贴报错堆栈或日志：先检索本地历史再生成脱敏求助包…',
                'Paste error stack trace: search local history & build sanitized prompt...',
              )}
              className="w-full rounded-xl border border-[#D6DCE6] bg-white px-2.5 py-2 font-mono text-[11.5px] focus:border-[#2563EB] focus:outline-none"
            />
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-[11px] text-[#64748B]">
                {tx('自动擦除本机路径与密钥后再复制', 'Local paths & secrets scrubbed before sharing')}
              </span>
              <Button
                type="submit"
                size="xs"
                variant="primary"
                loading={triageBusy}
                disabled={!errorInput.trim()}
              >
                {tx('分诊', 'Triage')}
              </Button>
            </div>
          </form>

          {triageResult && (
            <div className="space-y-2.5 border-t border-[#EEF2F7] pt-2.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex flex-wrap items-center gap-1">
                  {triageResult.query_terms.slice(0, 5).map((term, idx) => (
                    <span
                      key={idx}
                      className="rounded bg-[#F1F5F9] px-1.5 py-0.5 font-mono text-[10.5px] text-[#475569]"
                    >
                      {term}
                    </span>
                  ))}
                </div>
                <Button
                  size="xs"
                  variant="primary"
                  leadingIcon={<Copy className="h-3 w-3" />}
                  onClick={() =>
                    void copyText(
                      triageResult.suggested_ai_prompt,
                      tx('已复制脱敏求助包', 'Copied sanitized prompt'),
                    )
                  }
                >
                  {tx('复制脱敏包', 'Copy Sanitized')}
                </Button>
              </div>

              {/* Full Local Matches List */}
              {triageResult.local_matches.length === 0 ? (
                <div className="rounded-lg border border-dashed border-[#CBD5E1] px-2.5 py-2 text-[11.5px] text-[#64748B]">
                  {tx('本地暂无同类报错记录，可直接复制下方脱敏求助包。', 'No local matches found; use the sanitized prompt below.')}
                </div>
              ) : (
                <div className="max-h-52 overflow-y-auto space-y-1.5 pr-1">
                  {triageResult.local_matches.map((m, idx) => (
                    <div
                      key={`${m.session_id ?? m.title}-${idx}`}
                      className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-2.5 text-[11.5px] space-y-1"
                    >
                      <div className="flex flex-wrap items-center justify-between gap-1.5">
                        <div className="flex flex-wrap items-center gap-1.5 min-w-0">
                          <span className="rounded bg-[#EFF6FF] px-1.5 py-0.5 font-mono text-[10px] font-semibold uppercase text-[#1D4ED8]">
                            {m.source_type}
                          </span>
                          <span className="font-semibold text-[#0F172A] truncate">{m.title}</span>
                          {m.project_name && (
                            <span className="rounded bg-[#ECFDF5] px-1.5 py-0.5 text-[10.5px] font-medium text-[#047857]">
                              {m.project_name}
                            </span>
                          )}
                          {m.client && <ClientSourceBadge source={m.client as ClientSource} compact />}
                        </div>
                        {m.timestamp && (
                          <span className="font-mono text-[10px] text-[#64748B] shrink-0">
                            {formatShortTime(m.timestamp)}
                          </span>
                        )}
                      </div>
                      <div className="font-mono text-[11px] text-[#475569] line-clamp-3 break-words">
                        {m.excerpt}
                      </div>
                    </div>
                  ))}
                </div>
              )}

              {/* Sanitized Preview */}
              <div className="space-y-1">
                <div className="text-[11px] font-semibold text-[#475569]">
                  {tx('脱敏预览', 'Sanitized Preview')}
                </div>
                <pre className="max-h-28 overflow-auto rounded-lg border border-[#E3E8F0] bg-[#FAFBFD] p-2 font-mono text-[11px] whitespace-pre-wrap break-all text-[#334155]">
                  {triageResult.sanitized_error_text}
                </pre>
              </div>
            </div>
          )}
        </section>

        {/* Secret Scan + Privacy Sanitizer Playground */}
        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3.5 min-w-0">
          {/* Secret Hygiene Scan */}
          <div className="space-y-2.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="inline-flex items-center gap-1.5 text-[13.5px] font-semibold text-[#0F172A]">
                <ShieldCheck className="h-4 w-4 text-[#059669]" />
                {tx('发版前本地密钥体检', 'Secret Hygiene Scan')}
              </span>
              <div className="flex items-center gap-1.5">
                <select
                  aria-label={tx('选择扫描项目', 'Select project to scan')}
                  value={effectiveScanProjectId}
                  onChange={(e) => setScanProjectId(e.target.value)}
                  className="max-w-[150px] rounded-lg border border-[#D6DCE6] bg-white px-2 py-1 text-[11.5px]"
                >
                  {projects.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name}
                    </option>
                  ))}
                </select>
                <Button
                  size="xs"
                  variant="secondary"
                  loading={scanBusy}
                  disabled={!effectiveScanProjectId}
                  onClick={() => void handleSecretScan()}
                >
                  {tx('体检', 'Scan')}
                </Button>
              </div>
            </div>

            {scanResult && (
              <div className="space-y-2">
                <div
                  className={`flex items-center justify-between gap-2 rounded-xl border px-3 py-2 text-[12px] ${
                    scanResult.passed && scanResult.findings.length === 0
                      ? 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]'
                      : 'border-[#FECDD3] bg-[#FFF1F2] text-[#BE123C]'
                  }`}
                >
                  <span className="inline-flex items-center gap-1.5 font-medium">
                    {scanResult.passed && scanResult.findings.length === 0 ? (
                      <ShieldCheck className="h-3.5 w-3.5 shrink-0" />
                    ) : (
                      <ShieldAlert className="h-3.5 w-3.5 shrink-0" />
                    )}
                    {scanResult.passed && scanResult.findings.length === 0
                      ? tx(
                          `通过（扫描 ${scanResult.scanned_files} 个文件，0 隐患）`,
                          `Clean (${scanResult.scanned_files} files, 0 findings)`,
                        )
                      : tx(
                          `发现 ${scanResult.findings.length} 处疑似敏感片段（扫描 ${scanResult.scanned_files} 个文件）`,
                          `${scanResult.findings.length} findings across ${scanResult.scanned_files} files`,
                        )}
                  </span>
                </div>

                {scanResult.findings.length > 0 && (
                  <div className="max-h-44 overflow-y-auto space-y-1.5 pr-1">
                    {scanResult.findings.map((f, idx) => (
                      <div
                        key={`${f.file}-${f.line}-${idx}`}
                        className="rounded-xl border border-[#FECDD3] bg-[#FFF8F9] p-2.5 text-[11.5px] space-y-1"
                      >
                        <div className="flex flex-wrap items-center justify-between gap-1.5">
                          <span className="font-mono font-semibold text-[#0F172A] break-all">
                            {f.file}:{f.line}
                          </span>
                          <span className="shrink-0 rounded bg-[#FFE4E6] px-1.5 py-0.5 font-mono text-[10.5px] font-semibold text-[#BE123C]">
                            {f.rule}
                          </span>
                        </div>
                        <div className="rounded border border-[#FECDD3]/70 bg-white px-2 py-1 font-mono text-[11px] text-[#475569] break-all">
                          {f.excerpt}
                        </div>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            )}
          </div>

          {/* Interactive Privacy Sanitizer Playground */}
          <div className="border-t border-[#EEF2F7] pt-3 space-y-2.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-1.5 text-[13px] font-semibold text-[#0F172A]">
                <Sparkles className="h-4 w-4 text-[#2563EB]" />
                <span>{tx('隐私脱敏演练场', 'Privacy Sanitizer Playground')}</span>
              </div>
              {sanitizeResult && (
                <span
                  className={`rounded-full border px-2 py-0.5 text-[11px] font-semibold tabular-nums ${
                    sanitizeResult.redactions_count > 0
                      ? 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]'
                      : 'border-[#E3E8F0] bg-[#F1F5F9] text-[#475569]'
                  }`}
                >
                  {tx(
                    `已脱敏 ${sanitizeResult.redactions_count} 处`,
                    `${sanitizeResult.redactions_count} redactions`,
                  )}
                </span>
              )}
            </div>

            <form onSubmit={(e) => void handleSanitizeTest(e)} className="space-y-2">
              <textarea
                rows={3}
                value={sanitizeInput}
                onChange={(e) => setSanitizeInput(e.target.value)}
                placeholder={tx(
                  '粘贴含本机路径、Token、API Key 或邮箱的文本，测试本地脱敏效果…',
                  'Paste text with local paths, tokens, keys, or emails to test redaction...',
                )}
                className="w-full rounded-xl border border-[#D6DCE6] bg-white px-2.5 py-2 font-mono text-[11.5px] focus:border-[#2563EB] focus:outline-none"
              />
              <div className="flex flex-wrap items-center justify-end gap-1.5">
                {sanitizeInput && (
                  <Button
                    size="xs"
                    variant="ghost"
                    onClick={() => {
                      setSanitizeInput('');
                      setSanitizeResult(null);
                    }}
                  >
                    {tx('清空', 'Clear')}
                  </Button>
                )}
                <Button
                  type="submit"
                  size="xs"
                  variant="primary"
                  loading={sanitizeBusy}
                  disabled={!sanitizeInput.trim()}
                >
                  {tx('脱敏测试', 'Sanitize')}
                </Button>
              </div>
            </form>

            {sanitizeResult && (
              <div className="space-y-1.5">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[11px] font-semibold text-[#475569]">
                    {tx('脱敏输出', 'Sanitized Output')}
                  </span>
                  <Button
                    size="xs"
                    variant="subtle"
                    leadingIcon={<Copy className="h-3 w-3" />}
                    onClick={() =>
                      void copyText(
                        sanitizeResult.sanitized,
                        tx('已复制脱敏结果', 'Copied sanitized text'),
                      )
                    }
                  >
                    {tx('复制结果', 'Copy Result')}
                  </Button>
                </div>
                <pre className="max-h-36 overflow-auto rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-2.5 font-mono text-[11.5px] whitespace-pre-wrap break-all text-[#0F172A]">
                  {sanitizeResult.sanitized}
                </pre>
              </div>
            )}
          </div>
        </section>
      </div>

      {/* 5. On-Demand Dev Ports + Task Router & Snippet Vault */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3 min-w-0">
          <div className="flex items-center justify-between gap-2">
            <div>
              <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
                {tx('本机开发端口快览', 'Dev Ports Quick View')}
              </h3>
              <p className="text-[11.5px] text-[#64748B]">
                {tx('0 后台常驻：仅在点击时单次扫描监听端口', '0 background polling: probes only on click')}
              </p>
            </div>
            <Button
              size="xs"
              variant="primary"
              loading={portsBusy}
              leadingIcon={<Activity className="h-3.5 w-3.5" />}
              onClick={() => void handleProbePorts()}
            >
              {tx('探测端口', 'Scan Ports')}
            </Button>
          </div>
          {ports === null ? (
            <div className="text-[12px] text-[#64748B]">
              {tx('点击右上角「探测端口」按需检查本机服务。', 'Click Scan Ports to inspect local services.')}
            </div>
          ) : ports.length === 0 ? (
            <div className="text-[12px] text-[#64748B]">
              {tx('未检测到常见开发端口。', 'No dev ports active.')}
            </div>
          ) : (
            <div className="space-y-1.5 max-h-48 overflow-y-auto pr-1">
              {ports.map((pt) => (
                <div
                  key={`${pt.port}-${pt.pid}`}
                  className="flex items-center justify-between gap-2 rounded-lg border border-[#E3E8F0] bg-[#FAFBFD] px-2.5 py-1.5 text-[12px]"
                >
                  <div className="min-w-0 truncate">
                    <span className="font-mono font-semibold text-[#2563EB]">:{pt.port}</span>
                    <span className="ml-2 font-medium text-[#0F172A]">{pt.process_name}</span>
                    {pt.project_name && (
                      <span className="ml-2 rounded bg-[#ECFDF5] px-1.5 py-0.5 text-[10.5px] font-medium text-[#047857]">
                        {pt.project_name}
                      </span>
                    )}
                    <span className="ml-2 text-[11px] text-[#64748B] tabular-nums">
                      PID {pt.pid}
                    </span>
                  </div>
                  <Button
                    size="xs"
                    variant="ghost"
                    leadingIcon={<ExternalLink className="h-3 w-3" />}
                    onClick={() => void openExternalUrl(pt.url)}
                  >
                    {tx('打开', 'Open')}
                  </Button>
                </div>
              ))}
            </div>
          )}
        </section>

        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3 min-w-0">
          <div className="space-y-2">
            <div className="flex items-center gap-1.5 text-[13.5px] font-semibold text-[#0F172A]">
              <Route className="h-4 w-4 text-[#2563EB]" />
              <span>{tx('任务路由器', 'Task Router')}</span>
            </div>
            <form onSubmit={(e) => void handleTaskRoute(e)} className="flex items-center gap-2">
              <input
                type="text"
                value={taskInput}
                onChange={(e) => setTaskInput(e.target.value)}
                placeholder={tx('描述任务，推荐端/模型/Skill…', 'Describe task to route...')}
                className="min-w-0 flex-1 rounded-lg border border-[#D6DCE6] bg-white px-2.5 py-1 text-[12px]"
              />
              <Button
                type="submit"
                size="xs"
                variant="primary"
                loading={routeBusy}
                disabled={!taskInput.trim()}
              >
                {tx('路由', 'Route')}
              </Button>
            </form>
            {routeResult && (
              <div className="rounded-xl border border-[#DBEAFE] bg-[#F8FAFF] p-2.5 text-[12px] space-y-1.5">
                <div className="flex flex-wrap items-center gap-1.5">
                  <ClientSourceBadge source={routeResult.recommended_client} compact />
                  <span className="font-mono text-[11.5px] font-semibold text-[#0F172A]">
                    {routeResult.recommended_model}
                  </span>
                  {routeResult.fallback_model && (
                    <span className="font-mono text-[10.5px] text-[#64748B]">
                      ({tx('备选', 'fallback')}: {routeResult.fallback_model})
                    </span>
                  )}
                </div>
                {routeResult.recommended_skills.length > 0 && (
                  <div className="flex flex-wrap gap-1">
                    {routeResult.recommended_skills.map((sk) => (
                      <span
                        key={sk}
                        className="rounded bg-white border border-[#DBEAFE] px-1.5 py-0.5 font-mono text-[10.5px] text-[#1D4ED8]"
                      >
                        /{sk}
                      </span>
                    ))}
                  </div>
                )}
                {routeResult.rationale.length > 0 && (
                  <div className="text-[11.5px] text-[#475569]">{routeResult.rationale[0]}</div>
                )}
                <Button
                  size="xs"
                  variant="subtle"
                  leadingIcon={<Copy className="h-3 w-3" />}
                  onClick={() =>
                    void copyText(
                      routeResult.opening_prompt,
                      tx('已复制开场 Prompt', 'Copied opening prompt'),
                    )
                  }
                >
                  {tx('复制开场白', 'Copy Prompt')}
                </Button>
              </div>
            )}
          </div>

          <div className="border-t border-[#EEF2F7] pt-3 space-y-2">
            <div className="flex items-center gap-1.5 text-[13px] font-semibold text-[#0F172A]">
              <Search className="h-4 w-4 text-[#0891B2]" />
              <span>{tx('历史片段金库', 'Snippet Vault')}</span>
            </div>
            <form onSubmit={(e) => void handleSearchSnippets(e)} className="flex items-center gap-2">
              <input
                type="text"
                value={snippetQ}
                onChange={(e) => setSnippetQ(e.target.value)}
                placeholder={tx('搜索历史会话代码块 / 命令…', 'Search code snippets...')}
                className="min-w-0 flex-1 rounded-lg border border-[#D6DCE6] bg-white px-2.5 py-1 text-[12px]"
              />
              <Button type="submit" size="xs" variant="secondary" loading={snippetsBusy}>
                {tx('搜片段', 'Search')}
              </Button>
            </form>
            {snippets.length > 0 ? (
              <div className="max-h-36 overflow-y-auto space-y-1.5 pr-1">
                {snippets.slice(0, 6).map((hit) => (
                  <div
                    key={hit.id}
                    className="flex items-center justify-between gap-2 rounded-lg border border-[#EEF2F7] bg-[#FAFBFD] px-2.5 py-1.5 text-[11px] font-mono"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-1.5 mb-0.5">
                        <span className="rounded bg-white border border-[#E3E8F0] px-1 py-0.2 text-[10px] text-[#2563EB]">
                          {hit.language || 'text'}
                        </span>
                        {hit.project_name && (
                          <span className="text-[10px] font-sans text-[#64748B] truncate">
                            {hit.project_name}
                          </span>
                        )}
                      </div>
                      <div className="truncate text-[#0F172A]">{hit.content}</div>
                    </div>
                    <Button
                      size="xs"
                      variant="ghost"
                      title={tx('复制片段', 'Copy snippet')}
                      onClick={() =>
                        void copyText(hit.content, tx('已复制代码片段', 'Copied snippet'))
                      }
                    >
                      <Copy className="h-3 w-3" />
                    </Button>
                  </div>
                ))}
              </div>
            ) : snippetsSearched ? (
              <div className="text-[11.5px] text-[#64748B]">
                {tx('未找到匹配代码块。', 'No matching snippets found.')}
              </div>
            ) : null}
          </div>
        </section>
      </div>
    </div>
  );
}
