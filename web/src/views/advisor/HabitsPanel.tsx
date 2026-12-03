import { useCallback, useMemo, useRef, useState, type FormEvent } from 'react';
import {
  Check,
  ChevronDown,
  ChevronUp,
  Clock,
  Copy,
  Eye,
  EyeOff,
  Flame,
  Pin,
  Plus,
  RotateCcw,
  Trash2,
} from '../../assets/work-flow-action-icons';
import { intelligenceApi } from '../../api/intelligence';
import { ClientSourceBadge } from '../../components/StatusBadge';
import { Button } from '../../components/ui/Button';
import { useI18n } from '../../i18n';
import type {
  HabitExperienceCardDto,
  WeekdayHourCellDto,
  WorkModeProfileDto,
  WorkflowHabitsDto,
} from '../../types/api';

export interface HabitsPanelProps {
  habits: WorkflowHabitsDto | null;
  workModes: WorkModeProfileDto[];
  loading: boolean;
  onRefresh: () => void;
  onNotice: (msg: string) => void;
}

type ExperienceFilter = 'all' | 'pinned' | 'dismissed';

const MODEL_SERIES_COLORS = [
  '#2563EB', // Cobalt Blue
  '#059669', // Emerald
  '#7C3AED', // Violet
  '#D97706', // Amber
  '#0891B2', // Cyan
  '#E11D48', // Rose
  '#475569', // Slate
];

const HEATMAP_LEVEL_CLASSES = [
  'bg-[#F1F5F9] border-[#E2E8F0]',
  'bg-[#DBEAFE] border-[#BFDBFE]',
  'bg-[#93C5FD] border-[#60A5FA]',
  'bg-[#3B82F6] border-[#2563EB]',
  'bg-[#1D4ED8] border-[#1E40AF]',
] as const;

const HOUR_TICKS = [0, 3, 6, 9, 12, 15, 18, 21, 23];

function safeNum(val: number | null | undefined, fallback = 0): number {
  return typeof val === 'number' && Number.isFinite(val) ? val : fallback;
}

function clampPct(val: number | null | undefined): number {
  return Math.max(0, Math.min(100, safeNum(val, 0)));
}

function formatTokens(tokens: number | null | undefined): string {
  const n = Math.max(0, Math.round(safeNum(tokens, 0)));
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}k`;
  return String(n);
}

function formatDurationMs(ms: number | null | undefined): string {
  const v = safeNum(ms, 0);
  if (v <= 0) return '—';
  if (v >= 1000) return `${(v / 1000).toFixed(2)}s`;
  return `${Math.round(v)}ms`;
}

function scoreThresholdMeta(score: number, tx: (zh: string, en: string) => string) {
  if (score >= 80) {
    return {
      stroke: '#059669',
      barCls: 'bg-[#059669]',
      textCls: 'text-[#047857]',
      badgeCls: 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]',
      label: tx('健康', 'Healthy'),
    };
  }
  if (score >= 60) {
    return {
      stroke: '#2563EB',
      barCls: 'bg-[#2563EB]',
      textCls: 'text-[#1D4ED8]',
      badgeCls: 'border-[#BFDBFE] bg-[#EFF6FF] text-[#1D4ED8]',
      label: tx('良好', 'Good'),
    };
  }
  if (score >= 40) {
    return {
      stroke: '#D97706',
      barCls: 'bg-[#D97706]',
      textCls: 'text-[#92400E]',
      badgeCls: 'border-[#FCD34D] bg-[#FEF3C7] text-[#92400E]',
      label: tx('需留意', 'Watch'),
    };
  }
  return {
    stroke: '#E11D48',
    barCls: 'bg-[#E11D48]',
    textCls: 'text-[#BE123C]',
    badgeCls: 'border-[#FECDD3] bg-[#FFF1F2] text-[#BE123C]',
    label: tx('偏低', 'Low'),
  };
}

function localizeHealthPillar(
  key: string,
  fallbackLabel: string,
  fallbackDetail: string,
  lang: 'zh' | 'en',
): { label: string; detail: string } {
  if (lang !== 'zh') {
    return { label: fallbackLabel, detail: fallbackDetail };
  }
  switch (key) {
    case 'focus_wip': {
      const m = fallbackDetail.match(/(\d+)\s+in progress,\s*(\d+)\s+stalled/i);
      return {
        label: '在研聚焦',
        detail: m ? `${m[1]} 项推进中，${m[2]} 项停滞` : fallbackDetail,
      };
    }
    case 'skill_hygiene': {
      const m = fallbackDetail.match(/(\d+)\s+total skills\s*\((\d+)\s+single-client\)/i);
      return {
        label: '技能整洁度',
        detail: m ? `共 ${m[1]} 个技能（${m[2]} 个仅单端）` : fallbackDetail,
      };
    }
    case 'instruction_parity': {
      const m = fallbackDetail.match(/(\d+)\s+clients present/i);
      return {
        label: '规则一致性',
        detail: m ? `已接入 ${m[1]} 个客户端` : fallbackDetail,
      };
    }
    case 'rhythm_balance': {
      const m = fallbackDetail.match(/([\d.]+)%\s+late night/i);
      return {
        label: '作息节律',
        detail: m ? `深夜占比 ${m[1]}%` : fallbackDetail,
      };
    }
    default:
      return { label: fallbackLabel, detail: fallbackDetail };
  }
}

function localizeProviderLabel(provider: string | null | undefined, lang: 'zh' | 'en'): string {
  const clean = (provider ?? '').trim();
  if (!clean) return lang === 'zh' ? '本地' : 'local';
  if (lang === 'zh') {
    if (clean === 'session_log') return '会话日志';
    if (clean === 'local') return '本地';
  }
  return clean;
}

function localizeExperienceCategory(
  category: string | null | undefined,
  tx: (zh: string, en: string) => string,
): string {
  switch ((category ?? '').trim().toLowerCase()) {
    case 'routing':
      return tx('模型路由', 'routing');
    case 'rhythm':
      return tx('工作节律', 'rhythm');
    case 'wip':
      return tx('在研聚焦', 'wip');
    case 'project_model':
      return tx('项目偏好', 'project_model');
    case 'friction':
      return tx('卡点避坑', 'friction');
    case 'workflow':
      return tx('工作流', 'workflow');
    default:
      return category ?? '';
  }
}

function localizeExperienceCard(
  exp: HabitExperienceCardDto,
  lang: 'zh' | 'en',
): {
  title: string;
  summary: string;
  evidence: string[];
  suggestedRule: string | null;
} {
  const evidence = exp.evidence ?? [];
  const suggestedRule = exp.suggested_rule_text ?? null;
  if (lang !== 'zh' || exp.source !== 'deterministic') {
    return { title: exp.title, summary: exp.summary, evidence, suggestedRule };
  }

  let title = exp.title;
  let summary = exp.summary;
  let nextRule = suggestedRule;

  const stackTitle = title.match(/^Primary stack:\s*(.+?)\s+\+\s+(.+)$/);
  if (stackTitle) {
    title = `主力组合：${stackTitle[1]} + ${stackTitle[2]}`;
  } else if (title === 'High late-night coding share') {
    title = '深夜编码占比较高';
  } else {
    const stalledMatch = title.match(/^(\d+)\s+stalled project\(s\) need triage$/);
    if (stalledMatch) {
      title = `${stalledMatch[1]} 个停滞项目待整理`;
    } else {
      const favorsMatch = title.match(/^(.+?)\s+favors\s+(.+)$/);
      if (favorsMatch) {
        title = `${favorsMatch[1]} 偏爱使用 ${favorsMatch[2]}`;
      }
    }
  }

  const acrossMatch = summary.match(
    /^Across\s+(\d+)\s+recent sessions,\s+(.+?)\s+on\s+(.+?)\s+is your highest-frequency pairing\.$/,
  );
  if (acrossMatch) {
    summary = `最近 ${acrossMatch[1]} 次会话中，你在 ${acrossMatch[3]} 上最高频使用的模型是 ${acrossMatch[2]}。`;
  } else {
    const nightSummary = summary.match(
      /^([\d.]+)%\s+of sessions happen between 23:00 and 05:00; consider writing compact handoffs before sleep\.$/,
    );
    if (nightSummary) {
      summary = `有 ${nightSummary[1]}% 的会话发生在 22:00–05:00，建议在休息前留一条简短交接记录。`;
    } else if (
      summary ===
      'Close or archive stalled work before starting new incubating threads to keep context crisp.'
    ) {
      summary = '开启新探索前，建议先收口或归档长期未推进的项目，避免上下文分散。';
    } else {
      const projSummary = summary.match(/^(\d+)\s+of\s+(\d+)\s+sessions on\s+(.+?)\s+used\s+(.+)\.$/);
      if (projSummary) {
        summary = `项目「${projSummary[3]}」最近 ${projSummary[2]} 次会话中，有 ${projSummary[1]} 次使用了 ${projSummary[4]}。`;
      }
    }
  }

  if (
    nextRule ===
    'Before stopping after 23:00, run handoff_update with exact next verification command.'
  ) {
    nextRule = '夜间停手前，用 handoff_update 记下明天可直接执行的下一步验证命令。';
  }

  const localizedEvidence = evidence.map((item) => {
    const m1 = item.match(/^(\d+)\s+sessions indexed$/);
    if (m1) return `已统计 ${m1[1]} 次会话`;
    const m2 = item.match(/^Late-night share:\s*([\d.]+%)$/);
    if (m2) return `深夜占比：${m2[1]}`;
    const m3 = item.match(/^Stalled projects:\s*(\d+)$/);
    if (m3) return `停滞项目：${m3[1]} 个`;
    const m4 = item.match(/^Project:\s*(.+)$/);
    if (m4) return `项目：${m4[1]}`;
    return item;
  });

  return {
    title,
    summary,
    evidence: localizedEvidence,
    suggestedRule: nextRule,
  };
}

function HealthRadialGauge({
  score,
  tx,
}: {
  score: number;
  tx: (zh: string, en: string) => string;
}) {
  const pct = clampPct(score);
  const rounded = Math.round(pct);
  const meta = scoreThresholdMeta(rounded, tx);

  const size = 112;
  const strokeWidth = 9;
  const radius = (size - strokeWidth) / 2;
  const circumference = 2 * Math.PI * radius;
  const dashOffset = circumference * (1 - pct / 100);

  return (
    <div
      className="flex flex-col items-center justify-center rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] px-4 py-3 sm:w-[144px] shrink-0"
      aria-label={tx(`工作流健康分 ${rounded} 分`, `Workflow health score ${rounded} of 100`)}
    >
      <div className="relative h-[112px] w-[112px]">
        <svg
          width={size}
          height={size}
          viewBox={`0 0 ${size} ${size}`}
          className="block"
          aria-hidden="true"
        >
          <circle
            cx={size / 2}
            cy={size / 2}
            r={radius}
            fill="none"
            stroke="#E2E8F0"
            strokeWidth={strokeWidth}
          />
          <circle
            cx={size / 2}
            cy={size / 2}
            r={radius}
            fill="none"
            stroke={meta.stroke}
            strokeWidth={strokeWidth}
            strokeLinecap="round"
            strokeDasharray={circumference}
            strokeDashoffset={dashOffset}
            transform={`rotate(-90 ${size / 2} ${size / 2})`}
          />
        </svg>
        <div className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center leading-none">
          <span className={`text-[26px] font-bold tracking-[-0.03em] tabular-nums ${meta.textCls}`}>
            {rounded}
          </span>
          <span className="mt-0.5 text-[10.5px] font-medium text-[#64748B] tabular-nums">
            / 100
          </span>
        </div>
      </div>
      <span
        className={`mt-2 inline-flex items-center rounded-full border px-2 py-0.5 text-[11px] font-semibold ${meta.badgeCls}`}
      >
        {meta.label}
      </span>
    </div>
  );
}

export function HabitsPanel({
  habits,
  workModes,
  loading,
  onRefresh,
  onNotice,
}: HabitsPanelProps) {
  const { tx, lang } = useI18n();
  const [newExpTitle, setNewExpTitle] = useState('');
  const [newExpSummary, setNewExpSummary] = useState('');
  const [newModeName, setNewModeName] = useState('');

  // Heatmap interactive hover/focus cell
  const [activeCell, setActiveCell] = useState<WeekdayHourCellDto | null>(null);

  // Experience cards state
  const [expFilter, setExpFilter] = useState<ExperienceFilter>('all');
  const [allExperiences, setAllExperiences] = useState<HabitExperienceCardDto[] | null>(null);
  const [loadingDismissed, setLoadingDismissed] = useState(false);
  const [expandedEvidenceIds, setExpandedEvidenceIds] = useState<Record<string, boolean>>({});
  const [copiedRuleId, setCopiedRuleId] = useState<string | null>(null);

  const weekdayLabels = useMemo(
    () => [
      tx('周一', 'Mon'),
      tx('周二', 'Tue'),
      tx('周三', 'Wed'),
      tx('周四', 'Thu'),
      tx('周五', 'Fri'),
      tx('周六', 'Sat'),
      tx('周日', 'Sun'),
    ],
    [tx],
  );

  // Build 7x24 heatmap lookup map + intensity max
  const { heatmapLookup, heatmapMaxSessions, heatmapTotalSessions } = useMemo(() => {
    const map = new Map<string, WeekdayHourCellDto>();
    let maxSess = 0;
    let totalSess = 0;
    for (const c of habits?.rhythm_heatmap ?? []) {
      const wd = Math.max(0, Math.min(6, Math.round(safeNum(c.weekday, 0))));
      const hr = Math.max(0, Math.min(23, Math.round(safeNum(c.hour, 0))));
      const sessions = Math.max(0, Math.round(safeNum(c.sessions, 0)));
      const messages = Math.max(0, Math.round(safeNum(c.messages, 0)));
      const normalized: WeekdayHourCellDto = {
        weekday: wd,
        hour: hr,
        sessions,
        messages,
      };
      map.set(`${wd}-${hr}`, normalized);
      if (sessions > maxSess) maxSess = sessions;
      totalSess += sessions;
    }
    return {
      heatmapLookup: map,
      heatmapMaxSessions: maxSess,
      heatmapTotalSessions: totalSess,
    };
  }, [habits?.rhythm_heatmap]);

  const sortedPeakHours = useMemo(() => {
    const raw = habits?.peak_hours ?? [];
    return [...new Set(raw.map((h) => Math.max(0, Math.min(23, Math.round(safeNum(h, 0))))))].sort(
      (a, b) => a - b,
    );
  }, [habits?.peak_hours]);

  // Build deterministic model color map across Project x Model Matrix
  const { modelColorMap, legendModels } = useMemo(() => {
    const counts = new Map<string, number>();
    for (const row of habits?.project_model_matrix ?? []) {
      for (const m of row.models ?? []) {
        counts.set(m.model, (counts.get(m.model) ?? 0) + safeNum(m.sessions, 0));
      }
    }
    const ranked = [...counts.entries()].sort((a, b) => b[1] - a[1]).map(([name]) => name);
    const colorMap = new Map<string, string>();
    ranked.forEach((name, idx) => {
      colorMap.set(name, MODEL_SERIES_COLORS[idx % MODEL_SERIES_COLORS.length]);
    });
    return {
      modelColorMap: colorMap,
      legendModels: ranked.slice(0, 6),
    };
  }, [habits?.project_model_matrix]);

  const fetchingDismissedRef = useRef(false);

  const fetchAllExperiences = useCallback(async () => {
    if (fetchingDismissedRef.current) return;
    fetchingDismissedRef.current = true;
    setLoadingDismissed(true);
    try {
      const list = await intelligenceApi.listExperiences(true);
      setAllExperiences(list);
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('加载经验卡失败', 'Failed to load cards'));
    } finally {
      fetchingDismissedRef.current = false;
      setLoadingDismissed(false);
    }
  }, [onNotice, tx]);

  const handleSelectExpFilter = (next: ExperienceFilter) => {
    setExpFilter(next);
    if (next === 'dismissed') {
      void fetchAllExperiences();
    }
  };

  const handleAddExp = async (e: FormEvent) => {
    e.preventDefault();
    if (!newExpTitle.trim() || !newExpSummary.trim()) return;
    await intelligenceApi.createExperience({
      category: 'workflow',
      title: newExpTitle.trim(),
      summary: newExpSummary.trim(),
      source: 'manual',
      pinned: true,
    });
    setNewExpTitle('');
    setNewExpSummary('');
    onRefresh();
    if (allExperiences !== null) {
      void fetchAllExperiences();
    }
    onNotice(tx('经验卡已添加', 'Experience card added'));
  };

  const handlePatchExp = async (
    exp: HabitExperienceCardDto,
    patch: { pinned?: boolean; dismissed?: boolean },
  ) => {
    try {
      await intelligenceApi.patchExperience(exp.id, patch);
      onRefresh();
      if (allExperiences !== null || expFilter === 'dismissed') {
        await fetchAllExperiences();
      }
      if (patch.dismissed === true) {
        onNotice(tx('已忽略该经验卡', 'Experience card dismissed'));
      } else if (patch.dismissed === false) {
        onNotice(tx('已恢复该经验卡', 'Experience card restored'));
      }
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('更新失败', 'Update failed'));
    }
  };

  const handleDeleteExp = async (id: string) => {
    try {
      await intelligenceApi.deleteExperience(id);
      onRefresh();
      if (allExperiences !== null || expFilter === 'dismissed') {
        await fetchAllExperiences();
      }
      onNotice(tx('经验卡已删除', 'Experience card deleted'));
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('删除失败', 'Delete failed'));
    }
  };

  const handleCopyRule = async (exp: HabitExperienceCardDto) => {
    const ruleText = localizeExperienceCard(exp, lang).suggestedRule;
    if (!ruleText) return;
    try {
      await navigator.clipboard?.writeText(ruleText);
      setCopiedRuleId(exp.id);
      onNotice(tx('已复制规则文本', 'Copied rule text'));
      window.setTimeout(() => {
        setCopiedRuleId((prev) => (prev === exp.id ? null : prev));
      }, 1500);
    } catch {
      onNotice(tx('复制失败', 'Copy failed'));
    }
  };

  const handleAddMode = async (e: FormEvent) => {
    e.preventDefault();
    if (!newModeName.trim()) return;
    await intelligenceApi.upsertWorkMode({ name: newModeName.trim(), is_active: true });
    setNewModeName('');
    onRefresh();
    onNotice(tx('工作模式已保存', 'Work mode saved'));
  };

  if (loading && !habits) {
    return (
      <div className="surface-card rounded-2xl border border-[#E3E8F0] p-6 text-[13px] text-[#64748B]">
        {tx('正在分析习惯与模型矩阵…', 'Analyzing workflow habits & model ROI...')}
      </div>
    );
  }

  if (!habits) return null;

  const activeExperiences = habits.experiences.filter((e) => !e.dismissed);
  const pinnedExperiences = activeExperiences.filter((e) => e.pinned);
  const dismissedExperiences = (allExperiences ?? []).filter((e) => e.dismissed);

  const visibleExperiences =
    expFilter === 'all'
      ? activeExperiences
      : expFilter === 'pinned'
        ? pinnedExperiences
        : dismissedExperiences;

  const getHeatLevel = (sessions: number): 0 | 1 | 2 | 3 | 4 => {
    if (sessions <= 0 || heatmapMaxSessions <= 0) return 0;
    const ratio = sessions / heatmapMaxSessions;
    if (ratio <= 0.25) return 1;
    if (ratio <= 0.5) return 2;
    if (ratio <= 0.75) return 3;
    return 4;
  };

  return (
    <div className="space-y-4">
      {/* 1. Health Score Radial Gauge & 4 Pillar Progress Bars */}
      <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3.5">
        <div className="flex flex-wrap items-start justify-between gap-2">
          <div className="min-w-0">
            <h2 className="text-[14.5px] font-semibold text-[#0F172A]">
              {tx('工作流健康分', 'Workflow Health')}
            </h2>
            <p
              title={tx('深夜占比统计 22:00–05:00 时段的会话比例', 'Late-night covers sessions between 22:00 and 05:00')}
              className="mt-0.5 text-[12px] text-[#64748B] tabular-nums"
            >
              {tx(
                `近 ${safeNum(habits.window_days)} 天共 ${safeNum(habits.total_sessions_analyzed)} 次会话 · 深夜(22-5点)占比 ${safeNum(habits.late_night_share_pct).toFixed(0)}% · 日均切换 ${safeNum(habits.context_switch_avg_projects_per_day).toFixed(1)} 个项目`,
                `${safeNum(habits.total_sessions_analyzed)} sessions (${safeNum(habits.window_days)}d) · Late-night ${safeNum(habits.late_night_share_pct).toFixed(0)}% · ${safeNum(habits.context_switch_avg_projects_per_day).toFixed(1)} proj/day`,
              )}
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            {habits.dominant_client && (
              <ClientSourceBadge source={habits.dominant_client} compact />
            )}
            {habits.dominant_model && (
              <span className="rounded-full border border-[#BFDBFE] bg-[#EFF6FF] px-2.5 py-0.5 text-[11.5px] font-semibold text-[#1D4ED8] max-w-[220px] truncate">
                {tx('主力模型', 'Top Model')}: {habits.dominant_model}
              </span>
            )}
          </div>
        </div>

        <div className="flex flex-col gap-3 sm:flex-row sm:items-stretch">
          <HealthRadialGauge score={habits.health_score.overall} tx={tx} />

          <div className="grid min-w-0 flex-1 grid-cols-1 gap-2.5 sm:grid-cols-2">
            {habits.health_score.pillars.map((pillar) => {
              const pScore = Math.round(clampPct(pillar.score));
              const meta = scoreThresholdMeta(pScore, tx);
              const localized = localizeHealthPillar(pillar.key, pillar.label, pillar.detail, lang);
              return (
                <div
                  key={pillar.key}
                  className="flex flex-col justify-between rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-3"
                >
                  <div>
                    <div className="flex items-center justify-between gap-2 text-[12.5px] font-semibold text-[#0F172A]">
                      <span className="truncate">{localized.label}</span>
                      <span className={`shrink-0 tabular-nums ${meta.textCls}`}>
                        {pScore}
                        <span className="text-[10.5px] font-normal text-[#64748B]">/100</span>
                      </span>
                    </div>
                    <div
                      className="mt-2 h-1.5 w-full overflow-hidden rounded-full bg-[#E2E8F0]"
                      role="progressbar"
                      aria-valuenow={pScore}
                      aria-valuemin={0}
                      aria-valuemax={100}
                      aria-label={localized.label}
                    >
                      <div
                        className={`h-full rounded-full transition-[width] duration-300 ${meta.barCls}`}
                        style={{ width: `${pScore}%` }}
                      />
                    </div>
                  </div>
                  <div className="mt-2 text-[11.5px] leading-snug text-[#64748B] line-clamp-2">
                    {localized.detail}
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      </section>

      {/* 2. Interactive 7x24 Coding Rhythm Heatmap */}
      <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2 min-w-0">
            <h3 className="text-[13.5px] font-semibold text-[#0F172A] inline-flex items-center gap-1.5">
              <Clock className="h-3.5 w-3.5 text-[#2563EB]" />
              <span>{tx('每周 24 小时工作节律', '7×24 Coding Rhythm Heatmap')}</span>
            </h3>
            <span className="text-[11px] text-[#64748B]">
              {tx('按星期与时段统计历史会话活跃度', 'Session activity by weekday and hour')}
            </span>
            {sortedPeakHours.length > 0 && (
              <div className="flex flex-wrap items-center gap-1">
                <span className="text-[11px] text-[#64748B]">{tx('高峰:', 'Peak:')}</span>
                {sortedPeakHours.slice(0, 5).map((hr) => (
                  <span
                    key={hr}
                    className="rounded-full border border-[#BFDBFE] bg-[#EFF6FF] px-2 py-0.5 font-mono text-[10.5px] font-semibold text-[#1D4ED8] tabular-nums"
                  >
                    {String(hr).padStart(2, '0')}:00
                  </span>
                ))}
              </div>
            )}
          </div>

          <div
            className="rounded-lg border border-[#E3E8F0] bg-[#FAFBFD] px-2.5 py-1 text-[11.5px] text-[#334155] tabular-nums min-h-[26px] flex items-center"
            aria-live="polite"
          >
            {activeCell ? (
              <span>
                <strong className="font-semibold text-[#0F172A]">
                  {weekdayLabels[activeCell.weekday]}
                </strong>{' '}
                · {String(activeCell.hour).padStart(2, '0')}:00–
                {String(activeCell.hour).padStart(2, '0')}:59 ·{' '}
                <strong className="font-semibold text-[#2563EB]">{activeCell.sessions}</strong>{' '}
                {tx('会话', 'sessions')} ·{' '}
                <strong className="font-semibold text-[#0F172A]">{activeCell.messages}</strong>{' '}
                {tx('消息', 'msgs')}
              </span>
            ) : (
              <span className="text-[#64748B]">
                {heatmapTotalSessions > 0
                  ? tx(
                      `悬停或聚焦方格查看详情 · 共 ${heatmapTotalSessions} 次分布`,
                      `Hover or focus a cell · ${heatmapTotalSessions} slotted sessions`,
                    )
                  : tx('近阶段暂无时段分布记录', 'No hourly rhythm data yet')}
              </span>
            )}
          </div>
        </div>

        <div className="overflow-x-auto pb-1">
          <div className="min-w-[520px] space-y-1">
            {/* Hour tick labels */}
            <div className="grid grid-cols-[40px_repeat(24,minmax(0,1fr))] gap-1 items-center text-[10px] font-mono text-[#64748B] tabular-nums">
              <span />
              {Array.from({ length: 24 }, (_, hr) => (
                <span key={hr} className="text-center leading-none">
                  {HOUR_TICKS.includes(hr) ? String(hr).padStart(2, '0') : ''}
                </span>
              ))}
            </div>

            {/* 7 weekday rows x 24 hour cells */}
            <div
              role="grid"
              aria-label={tx('每周 24 小时会话热力图', 'Weekly 24-hour coding rhythm heatmap')}
              className="space-y-1"
              onMouseLeave={() => setActiveCell(null)}
            >
              {weekdayLabels.map((dayLabel, wd) => (
                <div
                  key={wd}
                  role="row"
                  className="grid grid-cols-[40px_repeat(24,minmax(0,1fr))] gap-1 items-center"
                >
                  <span className="text-[11px] font-medium text-[#475569] pr-1 text-right select-none">
                    {dayLabel}
                  </span>
                  {Array.from({ length: 24 }, (_, hr) => {
                    const cell = heatmapLookup.get(`${wd}-${hr}`) ?? {
                      weekday: wd,
                      hour: hr,
                      sessions: 0,
                      messages: 0,
                    };
                    const level = getHeatLevel(cell.sessions);
                    const isSelected =
                      activeCell?.weekday === wd && activeCell?.hour === hr;
                    const hourRange = `${String(hr).padStart(2, '0')}:00–${String(hr).padStart(2, '0')}:59`;
                    const ariaText = tx(
                      `${dayLabel} ${hourRange}: ${cell.sessions} 会话, ${cell.messages} 消息`,
                      `${dayLabel} ${hourRange}: ${cell.sessions} sessions, ${cell.messages} messages`,
                    );

                    return (
                      <div
                        key={hr}
                        role="gridcell"
                        tabIndex={0}
                        aria-label={ariaText}
                        title={ariaText}
                        onMouseEnter={() => setActiveCell(cell)}
                        onFocus={() => setActiveCell(cell)}
                        onBlur={() =>
                          setActiveCell((prev) =>
                            prev?.weekday === wd && prev?.hour === hr ? null : prev,
                          )
                        }
                        className={`h-4 rounded-[4px] border cursor-pointer transition-transform duration-100 focus:outline-none focus:ring-2 focus:ring-[#2563EB] ${
                          HEATMAP_LEVEL_CLASSES[level]
                        } ${isSelected ? 'ring-1 ring-[#1D4ED8] scale-[1.08]' : ''}`}
                      />
                    );
                  })}
                </div>
              ))}
            </div>

            {/* Intensity scale legend */}
            <div className="flex items-center justify-end gap-1.5 pt-1 text-[10.5px] text-[#64748B]">
              <span>{tx('低频', 'Less')}</span>
              {HEATMAP_LEVEL_CLASSES.map((cls, idx) => (
                <span
                  key={idx}
                  aria-hidden="true"
                  className={`inline-block h-3 w-3 rounded-[3px] border ${cls}`}
                />
              ))}
              <span>{tx('高频', 'More')}</span>
            </div>
          </div>
        </div>
      </section>

      {/* 3. Client Boot Tax & Profile */}
      <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
        <div className="space-y-0.5">
          <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
            {tx('各客户端使用习惯与基础规则占用', 'Client Habits & Rule Load')}
          </h3>
          <div className="text-[11px] text-[#64748B]">
            {tx('每次开启新对话自动加载的规则与技能体积占比（24KB 为单端建议上限）', 'Rule & skill size pre-loaded on every new chat (24KB recommended cap)')}
          </div>
        </div>
        <div className="grid grid-cols-1 gap-2.5 md:grid-cols-2 lg:grid-cols-3">
          {habits.boot_taxes.map((bt) => {
            const prof = habits.client_profiles.find((p) => p.client === bt.client);
            const trendDelta = prof ? safeNum(prof.trend_delta_pct, 0) : 0;
            return (
              <div
                key={bt.client}
                className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-3 space-y-1.5"
              >
                <div className="flex items-center justify-between gap-2">
                  <ClientSourceBadge source={bt.client} />
                  <div className="flex items-center gap-1.5">
                    {prof && Math.abs(trendDelta) >= 1 && (
                      <span
                        className={`rounded-full px-1.5 py-0.5 text-[10px] font-semibold tabular-nums ${
                          trendDelta > 0
                            ? 'bg-[#ECFDF5] text-[#047857]'
                            : 'bg-[#FFF1F2] text-[#BE123C]'
                        }`}
                      >
                        {trendDelta > 0 ? '+' : ''}
                        {trendDelta.toFixed(0)}%
                      </span>
                    )}
                    {bt.antigravity_cap_pct !== null && Number.isFinite(bt.antigravity_cap_pct) && (
                      <span
                        className={`rounded-full px-2 py-0.5 text-[10.5px] font-semibold tabular-nums ${
                          bt.antigravity_cap_pct >= 85
                            ? 'bg-[#FFF1F2] text-[#BE123C]'
                            : 'bg-[#ECFDF5] text-[#047857]'
                        }`}
                      >
                        24KB {Math.round(bt.antigravity_cap_pct)}%
                      </span>
                    )}
                  </div>
                </div>
                <div className="text-[11.5px] text-[#475569] tabular-nums">
                  {tx('开场预加载', 'Preload')}: ~{formatTokens(bt.total_boot_tokens)} {tx('词元', 'tok')} (
                  {safeNum(bt.skill_count)} {tx('个技能', 'skills')})
                </div>
                {prof && (
                  <div className="text-[11.5px] text-[#64748B] truncate tabular-nums">
                    {safeNum(prof.sessions_window)} {tx('会话', 'sessions')} ·{' '}
                    {safeNum(prof.share_pct).toFixed(0)}%
                    {prof.top_models[0] ? ` · ${prof.top_models[0]}` : ''}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      </section>

      {/* 4. Project x Model Distribution Matrix with Stacked Share Bars */}
      <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
            {tx('项目 × 模型分布矩阵', 'Project × Model Matrix')}
          </h3>
          {legendModels.length > 0 && (
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] text-[#475569]">
              {legendModels.map((modelName) => (
                <span key={modelName} className="inline-flex items-center gap-1.5 max-w-[160px]">
                  <span
                    className="h-2 w-2 rounded-full shrink-0"
                    style={{ backgroundColor: modelColorMap.get(modelName) ?? '#64748B' }}
                  />
                  <span className="font-mono truncate">{modelName}</span>
                </span>
              ))}
            </div>
          )}
        </div>

        {habits.project_model_matrix.length === 0 ? (
          <p className="text-[12px] text-[#64748B]">
            {tx('暂无模型使用记录', 'No session models indexed yet')}
          </p>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[600px] text-left text-[12px]">
              <thead className="border-b border-[#E3E8F0] text-[#64748B]">
                <tr>
                  <th className="py-1.5 pr-3 font-medium">{tx('项目 / 端', 'Project / Client')}</th>
                  <th className="py-1.5 pr-3 font-medium w-[42%]">
                    {tx('模型占比分布', 'Model Share')}
                  </th>
                  <th className="py-1.5 pr-3 font-medium text-right">{tx('估算 Token', 'Tokens')}</th>
                  <th className="py-1.5 font-medium text-right">{tx('会话', 'Sessions')}</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[#EEF2F7]">
                {habits.project_model_matrix.slice(0, 10).map((row) => {
                  const sortedModels = [...(row.models ?? [])].sort(
                    (a, b) => safeNum(b.share_pct) - safeNum(a.share_pct),
                  );
                  return (
                    <tr key={row.project_id}>
                      <td className="py-2 pr-3 align-middle">
                        <div className="flex flex-wrap items-center gap-1.5">
                          <span className="font-medium text-[#0F172A] truncate max-w-[160px]">
                            {row.project_name}
                          </span>
                          {row.dominant_client && (
                            <ClientSourceBadge source={row.dominant_client} compact />
                          )}
                        </div>
                      </td>
                      <td className="py-2 pr-3 align-middle">
                        {sortedModels.length > 0 ? (
                          <div className="space-y-1">
                            <div className="flex h-2.5 w-full overflow-hidden rounded-full bg-[#E2E8F0]">
                              {sortedModels.map((m) => {
                                const widthPct = clampPct(m.share_pct);
                                if (widthPct <= 0) return null;
                                const color = modelColorMap.get(m.model) ?? '#64748B';
                                const tip = `${m.model}: ${safeNum(m.share_pct).toFixed(1)}% · ${safeNum(m.sessions)} ${tx('会话', 'sessions')} · ~${formatTokens(m.token_estimate)} tok`;
                                return (
                                  <div
                                    key={m.model}
                                    title={tip}
                                    aria-label={tip}
                                    className="h-full first:rounded-l-full last:rounded-r-full border-r border-white/60 last:border-r-0"
                                    style={{
                                      width: `${widthPct}%`,
                                      backgroundColor: color,
                                    }}
                                  />
                                );
                              })}
                            </div>
                            <div className="flex flex-wrap items-center gap-x-2.5 gap-y-0.5 text-[11px] text-[#64748B] tabular-nums">
                              {sortedModels.slice(0, 3).map((m) => (
                                <span
                                  key={m.model}
                                  className="inline-flex items-center gap-1 max-w-[155px]"
                                >
                                  <span
                                    className="h-1.5 w-1.5 rounded-full shrink-0"
                                    style={{
                                      backgroundColor: modelColorMap.get(m.model) ?? '#64748B',
                                    }}
                                  />
                                  <span className="font-mono truncate">{m.model}</span>
                                  <span>{safeNum(m.share_pct).toFixed(0)}%</span>
                                </span>
                              ))}
                              {sortedModels.length > 3 && (
                                <span className="text-[10.5px]">+{sortedModels.length - 3}</span>
                              )}
                            </div>
                          </div>
                        ) : (
                          <span className="font-mono text-[11.5px] text-[#2563EB]">
                            {row.dominant_model || '—'}
                          </span>
                        )}
                      </td>
                      <td className="py-2 pr-3 text-right align-middle font-mono text-[11.5px] text-[#475569] tabular-nums whitespace-nowrap">
                        ~{formatTokens(row.token_estimate)}
                      </td>
                      <td className="py-2 text-right align-middle tabular-nums text-[#0F172A] font-medium whitespace-nowrap">
                        {safeNum(row.total_sessions)}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </section>

      {/* 5. Model ROI & Feedback Full Telemetry Table */}
      <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
              {tx('模型使用效果与体感反馈', 'Model Effectiveness & Feedback')}
            </h3>
            <p className="text-[11px] text-[#64748B]">
              {tx('按模型和账号的详细费用统计请前往「AI 模型代理 → 用量统计」查看', 'View per-model & account cost breakdown in ECPA → Usage')}
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2 text-[11px] text-[#64748B]">
            <span className="inline-flex items-center gap-1">
              <span className="h-2 w-2 rounded-full bg-[#059669]" />
              {tx('顺畅', 'Smooth')}
            </span>
            <span className="inline-flex items-center gap-1">
              <span className="h-2 w-2 rounded-full bg-[#D97706]" />
              {tx('微调', 'Tweaked')}
            </span>
            <span className="inline-flex items-center gap-1">
              <span className="h-2 w-2 rounded-full bg-[#E11D48]" />
              {tx('跑偏', 'Off-track')}
            </span>
          </div>
        </div>

        {habits.model_roi.length === 0 ? (
          <p className="text-[12px] text-[#64748B]">
            {tx('暂无 ECPA / 会话模型统计', 'No model metrics yet')}
          </p>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[600px] text-left text-[12px]">
              <thead className="border-b border-[#E3E8F0] text-[#64748B]">
                <tr>
                  <th className="py-1.5 pr-3 font-medium">{tx('模型', 'Model')}</th>
                  <th className="py-1.5 px-2 font-medium text-right">{tx('成功率', 'Success')}</th>
                  <th
                    title={tx('首字响应延迟 (TTFT)', 'Time to First Token (TTFT)')}
                    className="py-1.5 px-2 font-medium text-right"
                  >
                    {tx('首字延迟', 'TTFT')}
                  </th>
                  <th className="py-1.5 px-2 font-medium text-right">{tx('平均耗时', 'Latency')}</th>
                  <th className="py-1.5 px-2 font-medium text-right">{tx('缓存命中', 'Cache')}</th>
                  <th className="py-1.5 pl-2 font-medium text-right">{tx('体感反馈', 'Feedback')}</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[#EEF2F7]">
                {habits.model_roi.slice(0, 10).map((r) => {
                  const okRate = clampPct(r.success_rate_pct);
                  const cacheRate = clampPct(r.cache_hit_rate_pct);
                  const smooth = Math.max(0, Math.round(safeNum(r.smooth_tags)));
                  const tweaked = Math.max(0, Math.round(safeNum(r.tweaked_tags)));
                  const offTrack = Math.max(0, Math.round(safeNum(r.off_track_tags)));
                  const hasFeedback = smooth + tweaked + offTrack > 0;
                  const okCls =
                    okRate >= 95
                      ? 'text-[#047857]'
                      : okRate >= 85
                        ? 'text-[#1D4ED8]'
                        : okRate >= 70
                          ? 'text-[#92400E]'
                          : 'text-[#BE123C]';

                  return (
                    <tr key={`${r.provider}-${r.model}`}>
                      <td className="py-2 pr-3 align-middle">
                        <div className="font-mono text-[11.5px] font-semibold text-[#0F172A] truncate max-w-[190px]">
                          {r.model}
                        </div>
                        <div className="text-[10.5px] text-[#64748B] tabular-nums">
                          {localizeProviderLabel(r.provider, lang)} · {safeNum(r.requests)} {tx('次请求', 'req')} ·{' '}
                          {safeNum(r.sessions)} {tx('次会话', 'sess')}
                        </div>
                      </td>
                      <td className={`py-2 px-2 text-right align-middle font-semibold tabular-nums whitespace-nowrap ${okCls}`}>
                        {okRate.toFixed(1)}%
                      </td>
                      <td className="py-2 px-2 text-right align-middle font-mono text-[11.5px] text-[#475569] tabular-nums whitespace-nowrap">
                        {formatDurationMs(r.avg_ttft_ms)}
                      </td>
                      <td className="py-2 px-2 text-right align-middle font-mono text-[11.5px] text-[#475569] tabular-nums whitespace-nowrap">
                        {formatDurationMs(r.avg_latency_ms)}
                      </td>
                      <td className="py-2 px-2 text-right align-middle tabular-nums whitespace-nowrap">
                        <span
                          className={`rounded-full px-2 py-0.5 text-[11px] font-medium ${
                            cacheRate >= 50
                              ? 'bg-[#ECFDF5] text-[#047857]'
                              : cacheRate > 0
                                ? 'bg-[#EFF6FF] text-[#1D4ED8]'
                                : 'text-[#64748B]'
                          }`}
                        >
                          {cacheRate > 0 ? `${cacheRate.toFixed(0)}%` : '—'}
                        </span>
                      </td>
                      <td className="py-2 pl-2 text-right align-middle whitespace-nowrap">
                        {hasFeedback ? (
                          <div className="inline-flex items-center justify-end gap-1 tabular-nums">
                            <span
                              title={tx('顺畅', 'Smooth')}
                              className="rounded-full border border-[#A7F3D0] bg-[#ECFDF5] px-1.5 py-0.5 text-[10.5px] font-semibold text-[#047857]"
                            >
                              {smooth}
                            </span>
                            <span
                              title={tx('微调', 'Tweaked')}
                              className="rounded-full border border-[#FCD34D] bg-[#FEF3C7] px-1.5 py-0.5 text-[10.5px] font-semibold text-[#92400E]"
                            >
                              {tweaked}
                            </span>
                            <span
                              title={tx('跑偏', 'Off-track')}
                              className="rounded-full border border-[#FECDD3] bg-[#FFF1F2] px-1.5 py-0.5 text-[10.5px] font-semibold text-[#BE123C]"
                            >
                              {offTrack}
                            </span>
                          </div>
                        ) : (
                          <span className="text-[11px] text-[#64748B]">—</span>
                        )}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </section>

      {/* 6. Burn Spikes */}
      {habits.burn_spikes.length > 0 && (
        <section className="surface-card rounded-2xl border border-[#FCD34D] bg-[#FEF3C7]/40 p-4 space-y-2.5">
          <div className="flex items-center gap-1.5 text-[13px] font-semibold text-[#92400E]">
            <Flame className="h-4 w-4 shrink-0" />
            <span>{tx('异常高消耗 / 长对话预警', 'High-Burn / Long Session Alerts')}</span>
          </div>
          <div className="grid grid-cols-1 gap-2 md:grid-cols-2">
            {habits.burn_spikes.slice(0, 4).map((b) => (
              <div
                key={b.session_id}
                className="rounded-xl border border-[#FCD34D] bg-white px-3 py-2 text-[12px] space-y-1"
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="font-semibold text-[#0F172A] truncate">{b.title}</span>
                  <span className="shrink-0 font-mono text-[11px] text-[#92400E] tabular-nums">
                    {safeNum(b.message_count)} {tx('条消息', 'msgs')} · ~{formatTokens(b.token_estimate)} {tx('词元', 'tok')}
                  </span>
                </div>
                <div className="flex items-center justify-between gap-2 text-[11px] text-[#64748B]">
                  <span className="truncate">
                    {b.project_name || b.client} · {b.primary_model || tx('未知模型', 'unknown')}
                  </span>
                  <span className="shrink-0 rounded-full bg-[#FEF3C7] px-1.5 py-0.5 text-[10px] font-medium text-[#92400E]">
                    {b.flag === 'loop_suspect'
                      ? tx('疑似循环', 'Loop')
                      : tx('高消耗', 'High Burn')}
                  </span>
                </div>
              </div>
            ))}
          </div>
        </section>
      )}

      {/* 7. Personal Experience Cards & Work Modes */}
      <div className="grid grid-cols-1 gap-4 xl:grid-cols-2">
        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
              {tx('个人工作流经验卡', 'Personal Experience Cards')}
            </h3>
            <div className="flex items-center gap-1">
              {(
                [
                  ['all', tx('全部', 'All'), activeExperiences.length],
                  ['pinned', tx('置顶', 'Pinned'), pinnedExperiences.length],
                  [
                    'dismissed',
                    tx('已忽略', 'Dismissed'),
                    allExperiences !== null ? dismissedExperiences.length : null,
                  ],
                ] as [ExperienceFilter, string, number | null][]
              ).map(([key, label, count]) => (
                <Button
                  key={key}
                  size="xs"
                  variant={expFilter === key ? 'primary' : 'secondary'}
                  onClick={() => handleSelectExpFilter(key)}
                >
                  {count !== null ? `${label} ${count}` : label}
                </Button>
              ))}
            </div>
          </div>

          <form onSubmit={(e) => void handleAddExp(e)} className="flex flex-wrap gap-2">
            <input
              type="text"
              value={newExpTitle}
              onChange={(e) => setNewExpTitle(e.target.value)}
              placeholder={tx('经验标题', 'Title')}
              className="w-36 rounded-lg border border-[#D6DCE6] bg-white px-2.5 py-1 text-[12px]"
            />
            <input
              type="text"
              value={newExpSummary}
              onChange={(e) => setNewExpSummary(e.target.value)}
              placeholder={tx('做法与结论', 'Summary / rule')}
              className="min-w-0 flex-1 rounded-lg border border-[#D6DCE6] bg-white px-2.5 py-1 text-[12px]"
            />
            <Button
              type="submit"
              size="xs"
              variant="primary"
              leadingIcon={<Plus className="h-3 w-3" />}
            >
              {tx('添加', 'Add')}
            </Button>
          </form>

          {expFilter === 'dismissed' && loadingDismissed ? (
            <div className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-3 text-[12px] text-[#64748B]">
              {tx('正在加载已忽略经验卡…', 'Loading dismissed cards...')}
            </div>
          ) : visibleExperiences.length === 0 ? (
            <div className="rounded-xl border border-dashed border-[#CBD5E1] bg-[#FAFBFD] p-3 text-[12px] text-[#64748B]">
              {expFilter === 'dismissed'
                ? tx('暂无已忽略的经验卡', 'No dismissed experience cards')
                : expFilter === 'pinned'
                  ? tx('暂无置顶经验卡', 'No pinned experience cards')
                  : tx('暂无个人经验卡，可在上方记录一条', 'No experience cards yet')}
            </div>
          ) : (
            <div className="space-y-2">
              {visibleExperiences.map((exp) => {
                const localizedCard = localizeExperienceCard(exp, lang);
                const evidenceList = localizedCard.evidence;
                const isExpanded = Boolean(expandedEvidenceIds[exp.id]);
                const isCopied = copiedRuleId === exp.id;
                return (
                  <div
                    key={exp.id}
                    className={`rounded-xl border p-3 space-y-2 ${
                      exp.dismissed
                        ? 'border-[#CBD5E1] bg-[#F8FAFC] opacity-85'
                        : exp.pinned
                          ? 'border-[#BFDBFE] bg-[#FAFBFD]'
                          : 'border-[#E3E8F0] bg-[#FAFBFD]'
                    }`}
                  >
                    <div className="flex items-start justify-between gap-2">
                      <div className="min-w-0 flex flex-wrap items-center gap-1.5">
                        <span className="text-[12.5px] font-semibold text-[#0F172A] truncate">
                          {localizedCard.title}
                        </span>
                        {exp.category && (
                          <span className="rounded-full border border-[#E3E8F0] bg-white px-1.5 py-0.5 text-[10px] font-medium text-[#64748B]">
                            {localizeExperienceCategory(exp.category, tx)}
                          </span>
                        )}
                      </div>
                      <div className="flex items-center gap-1 shrink-0">
                        {!exp.dismissed && (
                          <Button
                            size="xs"
                            variant={exp.pinned ? 'primary' : 'ghost'}
                            aria-label={exp.pinned ? tx('取消置顶', 'Unpin') : tx('置顶', 'Pin')}
                            title={exp.pinned ? tx('取消置顶', 'Unpin') : tx('置顶', 'Pin')}
                            onClick={() => void handlePatchExp(exp, { pinned: !exp.pinned })}
                          >
                            <Pin className="h-3 w-3" />
                          </Button>
                        )}
                        <Button
                          size="xs"
                          variant={exp.dismissed ? 'secondary' : 'ghost'}
                          leadingIcon={
                            exp.dismissed ? (
                              <RotateCcw className="h-3 w-3" />
                            ) : (
                              <EyeOff className="h-3 w-3" />
                            )
                          }
                          onClick={() => void handlePatchExp(exp, { dismissed: !exp.dismissed })}
                        >
                          {exp.dismissed ? tx('恢复', 'Restore') : tx('忽略', 'Dismiss')}
                        </Button>
                        <Button
                          size="xs"
                          variant="ghost"
                          aria-label={tx('删除', 'Delete')}
                          title={tx('删除', 'Delete')}
                          onClick={() => void handleDeleteExp(exp.id)}
                        >
                          <Trash2 className="h-3 w-3 text-[#BE123C]" />
                        </Button>
                      </div>
                    </div>

                    <div className="text-[12px] leading-relaxed text-[#475569]">
                      {localizedCard.summary}
                    </div>

                    {localizedCard.suggestedRule && (
                      <div className="flex items-center justify-between gap-2 rounded-lg border border-[#DBEAFE] bg-[#EFF6FF]/60 px-2.5 py-1.5 text-[11.5px]">
                        <span className="font-mono text-[#1D4ED8] truncate">
                          {localizedCard.suggestedRule}
                        </span>
                        <Button
                          size="xs"
                          variant="secondary"
                          leadingIcon={
                            isCopied ? (
                              <Check className="h-3 w-3 text-[#059669]" />
                            ) : (
                              <Copy className="h-3 w-3" />
                            )
                          }
                          onClick={() => void handleCopyRule(exp)}
                        >
                          {isCopied ? tx('已复制', 'Copied') : tx('复制规则', 'Copy Rule')}
                        </Button>
                      </div>
                    )}

                    {evidenceList.length > 0 && (
                      <div className="pt-0.5">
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
                            setExpandedEvidenceIds((prev) => ({
                              ...prev,
                              [exp.id]: !prev[exp.id],
                            }))
                          }
                        >
                          {tx(`依据 (${evidenceList.length})`, `Evidence (${evidenceList.length})`)}
                        </Button>
                        {isExpanded && (
                          <ul className="mt-1.5 space-y-1 rounded-lg border border-[#E3E8F0] bg-white px-3 py-2 text-[11.5px] text-[#475569] list-disc list-inside">
                            {evidenceList.map((item, idx) => (
                              <li key={idx} className="leading-snug break-words">
                                {item}
                              </li>
                            ))}
                          </ul>
                        )}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </section>

        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
          <div className="flex items-center justify-between gap-2">
            <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
              {tx('常用工作模式', 'Work Modes')}
            </h3>
            <span className="inline-flex items-center gap-1 text-[11px] text-[#64748B] tabular-nums">
              <Eye className="h-3 w-3" />
              {workModes.length}
            </span>
          </div>
          <form onSubmit={(e) => void handleAddMode(e)} className="flex items-center gap-2">
            <input
              type="text"
              value={newModeName}
              onChange={(e) => setNewModeName(e.target.value)}
              placeholder={tx('如：Rust 后端冲刺 / 前端重构', 'e.g. Deep Refactor')}
              className="min-w-0 flex-1 rounded-lg border border-[#D6DCE6] bg-white px-2.5 py-1 text-[12px]"
            />
            <Button
              type="submit"
              size="xs"
              variant="primary"
              leadingIcon={<Plus className="h-3 w-3" />}
            >
              {tx('保存模式', 'Save')}
            </Button>
          </form>
          <div className="space-y-1.5">
            {workModes.length === 0 ? (
              <p className="text-[12px] text-[#64748B]">
                {tx('暂无自定义工作模式', 'No work modes yet')}
              </p>
            ) : (
              workModes.map((m) => (
                <div
                  key={m.id}
                  className={`flex items-center justify-between gap-2 rounded-xl border px-3 py-2 ${
                    m.is_active
                      ? 'border-[#2563EB] bg-[#EFF6FF]/60'
                      : 'border-[#E3E8F0] bg-[#FAFBFD]'
                  }`}
                >
                  <div className="min-w-0">
                    <div className="text-[12.5px] font-medium text-[#0F172A] truncate">
                      {m.icon} {m.name}
                    </div>
                    {m.preferred_model_id && (
                      <div className="font-mono text-[10.5px] text-[#64748B] truncate">
                        {m.preferred_model_id}
                      </div>
                    )}
                  </div>
                  <div className="flex items-center gap-1 shrink-0">
                    {m.is_active ? (
                      <span className="rounded-full bg-[#EFF6FF] border border-[#BFDBFE] px-2 py-0.5 text-[10.5px] font-semibold text-[#1D4ED8]">
                        {tx('当前', 'Active')}
                      </span>
                    ) : (
                      <Button
                        size="xs"
                        variant="secondary"
                        onClick={() => void intelligenceApi.activateWorkMode(m.id).then(onRefresh)}
                      >
                        {tx('激活', 'Activate')}
                      </Button>
                    )}
                    <Button
                      size="xs"
                      variant="ghost"
                      aria-label={tx('删除', 'Delete')}
                      title={tx('删除', 'Delete')}
                      onClick={() => void intelligenceApi.deleteWorkMode(m.id).then(onRefresh)}
                    >
                      <Trash2 className="h-3 w-3 text-[#BE123C]" />
                    </Button>
                  </div>
                </div>
              ))
            )}
          </div>
        </section>
      </div>
    </div>
  );
}
