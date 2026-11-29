import { useEffect, useMemo, useState, type FormEvent, type KeyboardEvent } from 'react';
import {
  Activity,
  Bug,
  Copy,
  FolderOpen,
  HeartPulse,
  Lightbulb,
  Sparkles,
  Volume2,
  VolumeX,
  X,
} from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import { hubApi } from '../api/client';
import { intelligenceApi } from '../api/intelligence';
import { useI18n } from '../i18n';
import type {
  ErrorTriageResponseDto,
  PortfolioBriefDto,
  ProjectDto,
  WorkModeProfileDto,
  WorkflowHabitsDto,
} from '../types/api';
import { Button } from './ui/Button';
import { useModalLayer } from './ui/modalStack';
import { FAST_EXIT_TRANSITION, SPRING_MODAL_ENTER } from './ui/motion';

interface MiniHudOverlayProps {
  open: boolean;
  onClose: () => void;
  projects: ProjectDto[];
  onSelectProject: (p: ProjectDto) => void;
  onIdeasChanged: () => void;
  onOpenAdvisor: () => void;
  onNotice: (msg: string) => void;
}

const ERROR_DETECT_RE =
  /(\berror\b|\bexception\b|\bpanic\b|\btraceback\b|\bTypeError\b|\bReferenceError\b|\bSyntaxError\b|ERR_|\bfailed\b|at\s+\S+:\d+)/i;

function looksLikeErrorInput(text: string): boolean {
  const trimmed = text.trim();
  if (!trimmed) return false;
  if (trimmed.includes('\n') && trimmed.split(/\r?\n/).filter((l) => l.trim()).length >= 2) {
    return true;
  }
  return ERROR_DETECT_RE.test(trimmed);
}

function readSoundPref(): boolean {
  try {
    return window.localStorage.getItem('wp_sound_notify') === '1';
  } catch {
    return false;
  }
}

export function MiniHudOverlay({
  open,
  onClose,
  projects,
  onSelectProject,
  onIdeasChanged,
  onOpenAdvisor,
  onNotice,
}: MiniHudOverlayProps) {
  return (
    <AnimatePresence>
      {open && (
        <MiniHudOverlayInner
          key="mini-hud-inner"
          onClose={onClose}
          projects={projects}
          onSelectProject={onSelectProject}
          onIdeasChanged={onIdeasChanged}
          onOpenAdvisor={onOpenAdvisor}
          onNotice={onNotice}
        />
      )}
    </AnimatePresence>
  );
}

function MiniHudOverlayInner({
  onClose,
  projects,
  onSelectProject,
  onIdeasChanged,
  onOpenAdvisor,
  onNotice,
}: Omit<MiniHudOverlayProps, 'open'>) {
  const { tx } = useI18n();
  useModalLayer('mini-hud-overlay', onClose);

  const [portfolio, setPortfolio] = useState<PortfolioBriefDto | null>(null);
  const [habits, setHabits] = useState<WorkflowHabitsDto | null>(null);
  const [workModes, setWorkModes] = useState<WorkModeProfileDto[]>([]);
  const [switchingModeId, setSwitchingModeId] = useState<string | null>(null);
  const [soundEnabled, setSoundEnabled] = useState<boolean>(() => readSoundPref());

  const [quickInput, setQuickInput] = useState('');
  const [saving, setSaving] = useState(false);
  const [triaging, setTriaging] = useState(false);
  const [triageResult, setTriageResult] = useState<ErrorTriageResponseDto | null>(null);

  useEffect(() => {
    let active = true;
    Promise.all([
      intelligenceApi.getPortfolioBrief().catch(() => null),
      intelligenceApi.getHabits(30).catch(() => null),
      intelligenceApi.listWorkModes().catch(() => []),
    ]).then(([pf, hb, wm]) => {
      if (!active) return;
      setPortfolio(pf);
      setHabits(hb);
      setWorkModes(wm);
    });
    return () => {
      active = false;
    };
  }, []);

  const recentProjects = useMemo(
    () =>
      projects
        .filter((p) => p.status === 'in_progress' || p.status === 'incubating')
        .slice(0, 3),
    [projects],
  );

  const isErrorLike = useMemo(() => looksLikeErrorInput(quickInput), [quickInput]);

  const toggleSound = () => {
    const next = !soundEnabled;
    setSoundEnabled(next);
    try {
      window.localStorage.setItem('wp_sound_notify', next ? '1' : '0');
    } catch {
      // ignore storage failure
    }
    onNotice(
      next
        ? tx('已开启新回复提示音', 'Completion chime enabled')
        : tx('已静音新回复提示音', 'Completion chime muted'),
    );
  };

  const handleActivateWorkMode = async (modeId: string) => {
    if (!modeId) return;
    setSwitchingModeId(modeId);
    try {
      const activated = await intelligenceApi.activateWorkMode(modeId);
      setWorkModes((prev) =>
        prev.map((m) => ({
          ...m,
          is_active: m.id === activated.id,
        })),
      );
      onNotice(tx(`已切换模式：${activated.name}`, `Switched mode: ${activated.name}`));
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('切换模式失败', 'Mode switch failed'));
    } finally {
      setSwitchingModeId(null);
    }
  };

  const submitCapture = async () => {
    const text = quickInput.trim();
    if (!text) return;
    setSaving(true);
    try {
      await hubApi.createIdea({ content: text, source: 'mini_hud' });
      setQuickInput('');
      setTriageResult(null);
      onIdeasChanged();
      onNotice(tx('灵感已写入收件箱', 'Idea saved to inbox'));
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('保存失败', 'Save failed'));
    } finally {
      setSaving(false);
    }
  };

  const handleCapture = (e: FormEvent) => {
    e.preventDefault();
    void submitCapture();
  };

  const handleInputKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing && !quickInput.includes('\n')) {
      e.preventDefault();
      void submitCapture();
    }
  };

  const handleTriageError = async () => {
    const text = quickInput.trim();
    if (!text) return;
    setTriaging(true);
    try {
      const res = await intelligenceApi.triageError({
        error_text: text,
        project_id: recentProjects[0]?.id ?? null,
      });
      setTriageResult(res);
      onNotice(
        tx(
          `分诊完成：命中 ${res.local_matches.length} 条本地记录`,
          `Triaged: ${res.local_matches.length} local matches`,
        ),
      );
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('报错分诊失败', 'Error triage failed'));
    } finally {
      setTriaging(false);
    }
  };

  const healthOverall =
    typeof habits?.health_score?.overall === 'number' &&
    Number.isFinite(habits.health_score.overall)
      ? Math.round(habits.health_score.overall)
      : null;

  const healthBadgeCls =
    healthOverall === null
      ? 'border-[#E2E8F0] bg-[#F8FAFC] text-[#475569]'
      : healthOverall >= 80
        ? 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]'
        : healthOverall >= 60
          ? 'border-[#FDE68A] bg-[#FFFBEB] text-[#B45309]'
          : 'border-[#FECDD3] bg-[#FFF1F2] text-[#BE123C]';

  const activeWorkMode = workModes.find((m) => m.is_active) ?? null;
  const topFocusItems = portfolio?.daily_focus_items.slice(0, 2) ?? [];

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1, transition: { duration: 0.12 } }}
      exit={{ opacity: 0, transition: FAST_EXIT_TRANSITION }}
      className="fixed inset-0 z-[1045] flex items-start justify-center bg-[#0F172A]/35 px-4 pt-12 overflow-y-auto"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <motion.div
        role="dialog"
        aria-modal="true"
        data-testid="mini-hud-overlay"
        initial={{ opacity: 0, y: -12, scale: 0.98 }}
        animate={{ opacity: 1, y: 0, scale: 1, transition: SPRING_MODAL_ENTER }}
        exit={{ opacity: 0, y: -8, scale: 0.98, transition: FAST_EXIT_TRANSITION }}
        className="w-full max-w-[520px] rounded-2xl border border-[#CBD5E1] bg-white p-4 shadow-2xl space-y-3 mb-8"
      >
        <div className="flex items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2 min-w-0">
            <Activity className="h-4 w-4 shrink-0 text-[#2563EB]" />
            <span className="text-[13.5px] font-semibold text-[#0F172A]">
              {tx('Work Flow 迷你控制台', 'Work Flow Mini HUD')}
            </span>
            {portfolio && (
              <span className="rounded-full bg-[#EFF6FF] px-2 py-0.5 text-[11px] font-semibold text-[#1D4ED8] tabular-nums">
                WIP {portfolio.wip_health.in_progress_count}/{portfolio.wip_health.recommended_wip_limit}
              </span>
            )}
          </div>
          <div className="flex items-center gap-1 shrink-0">
            <Button
              size="xs"
              variant="subtle"
              leadingIcon={<Sparkles className="h-3 w-3 text-[#2563EB]" />}
              onClick={() => {
                onClose();
                onOpenAdvisor();
              }}
            >
              {tx('AI 参谋', 'Advisor')}
            </Button>
            <button
              type="button"
              onClick={onClose}
              aria-label={tx('关闭', 'Close')}
              className="rounded-lg p-1 text-[#64748B] hover:bg-[#F1F5F9]"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </div>

        {/* Compact Status Strip: Health Score + Work Mode Quick Switcher + Notification Sound */}
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] px-2.5 py-2">
          <div className="flex flex-wrap items-center gap-1.5 min-w-0">
            {healthOverall !== null && (
              <span
                data-testid="mini-hud-health-pill"
                className={`inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[11px] font-semibold tabular-nums ${healthBadgeCls}`}
              >
                <HeartPulse className="h-3 w-3" />
                <span>
                  {tx('健康', 'Health')} {healthOverall}
                </span>
              </span>
            )}

            {workModes.length > 0 && (
              <select
                aria-label={tx('切换工作模式', 'Switch work mode')}
                value={activeWorkMode?.id ?? ''}
                disabled={switchingModeId !== null}
                onChange={(e) => void handleActivateWorkMode(e.target.value)}
                className="max-w-[170px] rounded-lg border border-[#D6DCE6] bg-white px-2 py-0.5 text-[11.5px] font-medium text-[#0F172A]"
              >
                {!activeWorkMode && (
                  <option value="">{tx('选择工作模式…', 'Work mode...')}</option>
                )}
                {workModes.map((m) => (
                  <option key={m.id} value={m.id}>
                    {m.icon ? `${m.icon} ` : ''}
                    {m.name}
                  </option>
                ))}
              </select>
            )}
          </div>

          <Button
            size="xs"
            variant={soundEnabled ? 'secondary' : 'ghost'}
            aria-pressed={soundEnabled}
            data-testid="mini-hud-sound-toggle"
            leadingIcon={
              soundEnabled ? (
                <Volume2 className="h-3.5 w-3.5 text-[#2563EB]" />
              ) : (
                <VolumeX className="h-3.5 w-3.5 text-[#94A3B8]" />
              )
            }
            onClick={toggleSound}
          >
            {soundEnabled ? tx('提示音开', 'Sound On') : tx('提示音关', 'Muted')}
          </Button>
        </div>

        {/* Top 2 Daily Focus Items */}
        {topFocusItems.length > 0 && (
          <div className="rounded-xl border border-[#E3E8F0] bg-[#F8FAFC] px-3 py-2 space-y-1">
            <div className="text-[11px] font-semibold uppercase tracking-[0.04em] text-[#64748B]">
              {tx('今日聚焦 Top 2', 'Daily Focus Top 2')}
            </div>
            <ul className="space-y-1 text-[12px] text-[#334155]">
              {topFocusItems.map((item, idx) => (
                <li key={idx} className="flex items-start gap-1.5">
                  <span className="font-mono text-[11px] font-semibold text-[#2563EB]">
                    {idx + 1}.
                  </span>
                  <span className="min-w-0 break-words leading-snug">{item}</span>
                </li>
              ))}
            </ul>
          </div>
        )}

        {/* Quick Capture + Smart Error-Stack Auto-Detection */}
        <form onSubmit={handleCapture} className="space-y-2">
          <div className="flex items-start gap-2">
            <div className="relative flex-1 min-w-0">
              {isErrorLike ? (
                <Bug className="pointer-events-none absolute left-2.5 top-2.5 h-3.5 w-3.5 text-[#DC2626]" />
              ) : (
                <Lightbulb className="pointer-events-none absolute left-2.5 top-2.5 h-3.5 w-3.5 text-[#D97706]" />
              )}
              <textarea
                autoFocus
                rows={isErrorLike ? 3 : 1}
                value={quickInput}
                onChange={(e) => setQuickInput(e.target.value)}
                onKeyDown={handleInputKeyDown}
                placeholder={tx(
                  '闪记灵感，或直接粘贴报错堆栈触发分诊…',
                  'Capture idea or paste error stack to triage...',
                )}
                className="w-full resize-none rounded-lg border border-[#D6DCE6] bg-[#FAFBFD] py-1.5 pl-8 pr-2.5 text-[12.5px] leading-snug focus:border-[#2563EB] focus:bg-white focus:outline-none"
              />
            </div>
            <div className="flex flex-col gap-1.5 shrink-0">
              <Button
                type="submit"
                size="sm"
                variant="primary"
                loading={saving}
                disabled={!quickInput.trim()}
              >
                {tx('保存', 'Save')}
              </Button>
              {isErrorLike && (
                <Button
                  size="xs"
                  variant="danger"
                  data-testid="mini-hud-triage-btn"
                  loading={triaging}
                  leadingIcon={<Bug className="h-3 w-3" />}
                  onClick={() => void handleTriageError()}
                >
                  {tx('报错分诊', 'Triage')}
                </Button>
              )}
            </div>
          </div>
        </form>

        {/* Inline Error Triage Result */}
        {triageResult && (
          <div
            data-testid="mini-hud-triage-result"
            className="rounded-xl border border-[#FECDD3] bg-[#FFF8F8] p-3 space-y-2"
          >
            <div className="flex flex-wrap items-center justify-between gap-1.5">
              <div className="flex items-center gap-1.5 text-[12px] font-semibold text-[#9F1239]">
                <Bug className="h-3.5 w-3.5" />
                <span>
                  {tx(
                    `命中 ${triageResult.local_matches.length} 条本地记录`,
                    `${triageResult.local_matches.length} local matches`,
                  )}
                </span>
              </div>
              <div className="flex items-center gap-1">
                <Button
                  size="xs"
                  variant="secondary"
                  leadingIcon={<Copy className="h-3 w-3" />}
                  onClick={() =>
                    void navigator.clipboard
                      ?.writeText(
                        triageResult.suggested_ai_prompt || triageResult.sanitized_error_text,
                      )
                      .then(() => onNotice(tx('已复制脱敏分诊包', 'Copied sanitized triage pack')))
                  }
                >
                  {tx('复制脱敏包', 'Copy Sanitized')}
                </Button>
                <button
                  type="button"
                  aria-label={tx('收起分诊结果', 'Dismiss triage')}
                  onClick={() => setTriageResult(null)}
                  className="rounded p-1 text-[#64748B] hover:bg-[#FFE4E6]"
                >
                  <X className="h-3.5 w-3.5" />
                </button>
              </div>
            </div>

            {triageResult.local_matches.length === 0 ? (
              <div className="text-[11.5px] text-[#475569]">
                {tx(
                  '本地历史暂无匹配，可直接复制上方脱敏包交给 AI 排查。',
                  'No local history match yet; copy the sanitized pack above for AI debugging.',
                )}
              </div>
            ) : (
              <div className="max-h-40 overflow-y-auto space-y-1.5 pr-0.5">
                {triageResult.local_matches.slice(0, 4).map((m, idx) => (
                  <div
                    key={`${m.source_type}-${idx}`}
                    className="rounded-lg border border-[#F1F5F9] bg-white px-2.5 py-1.5 text-[11.5px]"
                  >
                    <div className="flex flex-wrap items-center gap-1.5 font-medium text-[#0F172A]">
                      <span className="rounded bg-[#FFF1F2] px-1.5 py-0.5 font-mono text-[10px] text-[#BE123C]">
                        {m.source_type}
                      </span>
                      <span className="truncate max-w-[240px]">{m.title}</span>
                      {m.project_name && (
                        <span className="text-[10.5px] text-[#64748B]">· {m.project_name}</span>
                      )}
                    </div>
                    {m.excerpt && (
                      <div className="mt-0.5 text-[11px] text-[#475569] line-clamp-2 break-words">
                        {m.excerpt}
                      </div>
                    )}
                  </div>
                ))}
              </div>
            )}
          </div>
        )}

        {recentProjects.length > 0 && (
          <div className="space-y-1.5">
            <div className="text-[11px] font-semibold uppercase tracking-[0.04em] text-[#64748B]">
              {tx('近期项目快捷入口', 'Recent Projects')}
            </div>
            <div className="grid grid-cols-1 gap-1.5">
              {recentProjects.map((p) => (
                <div
                  key={p.id}
                  className="flex items-center justify-between gap-2 rounded-lg border border-[#E3E8F0] bg-[#FAFBFD] px-2.5 py-1.5"
                >
                  <button
                    type="button"
                    onClick={() => {
                      onClose();
                      onSelectProject(p);
                    }}
                    className="min-w-0 flex-1 text-left"
                  >
                    <div className="text-[12.5px] font-semibold text-[#0F172A] truncate">
                      {p.name}
                    </div>
                    <div className="text-[11px] text-[#64748B] truncate">
                      {p.next_action || p.slug}
                    </div>
                  </button>
                  {p.local_path && (
                    <Button
                      size="xs"
                      variant="ghost"
                      leadingIcon={<FolderOpen className="h-3.5 w-3.5 text-[#0891B2]" />}
                      onClick={() => void hubApi.openProjectDir(p.id).catch(() => undefined)}
                    >
                      {tx('打开', 'Open')}
                    </Button>
                  )}
                </div>
              ))}
            </div>
          </div>
        )}
      </motion.div>
    </motion.div>
  );
}
