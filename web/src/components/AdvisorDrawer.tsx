import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type FormEvent,
  type KeyboardEvent,
} from 'react';
import {
  ArrowRight,
  Bot,
  ClipboardCopy,
  Copy,
  FileText,
  Pin,
  Send,
  ShieldCheck,
  Sparkles,
  Square,
  X,
} from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import { advisorApi } from '../api/advisor';
import { intelligenceApi } from '../api/intelligence';
import { useI18n } from '../i18n';
import {
  isCliBackend,
  loadAdvisorPrefs,
  resolveBackendSelection,
  saveAdvisorPrefs,
  subscribeAdvisorPrefs,
  type AdvisorMode,
  type AdvisorPreferences,
} from '../lib/advisorPrefs';
import type {
  AdvisorBackendDto,
  AdvisorContextBundleDto,
  PortfolioBriefDto,
  ProjectAdvisorBriefDto,
  ProjectDto,
} from '../types/api';
import { AdvisorMarkdown } from './AdvisorMarkdown';
import { AdvisorModelToolbar } from './AdvisorModelToolbar';
import { AdvisorThinkingTrace } from './AdvisorThinkingTrace';
import { EvidenceCapsules } from './EvidenceCapsules';
import { Button } from './ui/Button';
import { useModalLayer } from './ui/modalStack';
import { FAST_EXIT_TRANSITION, SPRING_DRAWER_TRANSITION } from './ui/motion';

interface AdvisorDrawerProps {
  open: boolean;
  onClose: () => void;
  targetProject: ProjectDto | null;
  onOpenFullAdvisor: () => void;
  onNotice: (msg: string) => void;
}

function buildDrawerLocalAnswer(
  prompt: string,
  ctx: AdvisorContextBundleDto | null,
  projectBrief: ProjectAdvisorBriefDto | null,
  portfolio: PortfolioBriefDto | null,
  tx: (zh: string, en: string) => string,
): string {
  const lines: string[] = [];
  lines.push(`### ${tx('本地确定性答复', 'Local Deterministic Brief')}`);
  if (prompt.trim()) {
    lines.push(`> ${prompt.trim().slice(0, 120)}`);
  }

  const actions = projectBrief
    ? projectBrief.deterministic_next_steps
    : (portfolio?.daily_focus_items ?? []);
  if (actions.length > 0) {
    lines.push('');
    lines.push(`#### ${tx('优先行动', 'Priority Actions')}`);
    for (const step of actions.slice(0, 4)) {
      lines.push(`- ${step.slice(0, 200)}`);
    }
  }

  const capsules = ctx?.evidence_capsules ?? [];
  if (capsules.length > 0) {
    lines.push('');
    lines.push(`#### ${tx('本地证据', 'Local Evidence')}`);
    for (const c of capsules.slice(0, 6)) {
      lines.push(`- **${c.label}**: ${(c.detail || '').slice(0, 160)}`);
    }
  }

  const rawMd = (ctx?.context_markdown ?? '').trim();
  if (rawMd) {
    lines.push('');
    lines.push(`#### ${tx('上下文摘录', 'Context Digest')}`);
    for (const line of rawMd.split(/\r?\n/).slice(0, 24)) {
      const clean = line.trim();
      if (!clean) continue;
      if (clean.length <= 220) {
        lines.push(clean);
      } else {
        lines.push(`- ${clean.slice(0, 219)}…`);
      }
    }
  }

  return lines.join('\n').trim();
}

export function AdvisorDrawer({
  open,
  onClose,
  targetProject,
  onOpenFullAdvisor,
  onNotice,
}: AdvisorDrawerProps) {
  return (
    <AnimatePresence>
      {open && (
        <AdvisorDrawerInner
          key="advisor-drawer-inner"
          onClose={onClose}
          targetProject={targetProject}
          onOpenFullAdvisor={onOpenFullAdvisor}
          onNotice={onNotice}
        />
      )}
    </AnimatePresence>
  );
}

function AdvisorDrawerInner({
  onClose,
  targetProject,
  onOpenFullAdvisor,
  onNotice,
}: Omit<AdvisorDrawerProps, 'open'>) {
  const { tx } = useI18n();
  useModalLayer('advisor-drawer', onClose);

  const [prefs, setPrefs] = useState<AdvisorPreferences>(() => loadAdvisorPrefs());
  useEffect(() => subscribeAdvisorPrefs(setPrefs), []);

  const updatePrefs = useCallback((patch: Partial<AdvisorPreferences>) => {
    const next = saveAdvisorPrefs(patch);
    setPrefs(next);
  }, []);

  const [portfolio, setPortfolio] = useState<PortfolioBriefDto | null>(null);
  const [projectBrief, setProjectBrief] = useState<ProjectAdvisorBriefDto | null>(null);
  const [bundle, setBundle] = useState<AdvisorContextBundleDto | null>(null);
  const [loading, setLoading] = useState(false);

  const [backends, setBackends] = useState<AdvisorBackendDto[]>([]);
  const [question, setQuestion] = useState('');
  const [answer, setAnswer] = useState('');
  const [thinking, setThinking] = useState('');
  const [tools, setTools] = useState<string[]>([]);
  const [elapsedSec, setElapsedSec] = useState(0);
  const [isLocalAnswer, setIsLocalAnswer] = useState(false);
  const [isStreaming, setIsStreaming] = useState(false);
  const [streamingId, setStreamingId] = useState<string | null>(null);
  const [testingConn, setTestingConn] = useState(false);

  const activeSessionRef = useRef<{ streamId: string; dispose: () => void } | null>(null);
  const streamStartRef = useRef(0);
  const textareaRef = useRef<HTMLTextAreaElement>(null);

  const resolved = useMemo(() => resolveBackendSelection(backends, prefs), [backends, prefs]);
  const selectedBackend = resolved.backend;
  const activeMode = resolved.mode;
  const activeBackendId = resolved.backendId;
  const activeModelId = resolved.modelId;
  const activeEffort = resolved.reasoningEffort;

  useEffect(() => {
    let active = true;
    setLoading(true);
    setAnswer('');
    setThinking('');
    setTools([]);
    setIsLocalAnswer(false);

    const scenario = targetProject ? 'project_brief' : 'global';
    Promise.all([
      targetProject
        ? intelligenceApi.getProjectBrief(targetProject.id).catch(() => null)
        : intelligenceApi.getPortfolioBrief().catch(() => null),
      intelligenceApi
        .buildAdvisorContext({
          scenario,
          target_id: targetProject?.id ?? null,
          budget_mode: prefs.budgetMode || 'standard',
          project_ids: targetProject ? [targetProject.id] : undefined,
        })
        .catch(() => null),
      advisorApi.listBackends().catch(() => []),
    ])
      .then(([summary, ctx, bks]) => {
        if (!active) return;
        if (targetProject) {
          setProjectBrief(summary as ProjectAdvisorBriefDto | null);
          setPortfolio(null);
        } else {
          setPortfolio(summary as PortfolioBriefDto | null);
          setProjectBrief(null);
        }
        setBundle(ctx);
        setBackends(bks);
      })
      .finally(() => {
        if (active) setLoading(false);
      });

    return () => {
      active = false;
    };
  }, [targetProject?.id, prefs.budgetMode]);

  useEffect(() => {
    if (!isStreaming) return;
    streamStartRef.current = Date.now();
    setElapsedSec(0);
    const id = window.setInterval(() => {
      setElapsedSec((Date.now() - streamStartRef.current) / 1000);
    }, 200);
    return () => window.clearInterval(id);
  }, [isStreaming]);

  useEffect(() => {
    return () => {
      if (activeSessionRef.current) {
        activeSessionRef.current.dispose();
        activeSessionRef.current = null;
      }
    };
  }, []);

  useEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(110, Math.max(38, el.scrollHeight))}px`;
  }, [question]);

  const handleModeChange = (nextMode: AdvisorMode) => {
    const nextSel = resolveBackendSelection(backends, {
      ...prefs,
      mode: nextMode,
      modeExplicit: true,
    });
    updatePrefs({
      mode: nextMode,
      modeExplicit: true,
      backendId: nextSel.backendId,
      modelId: nextSel.modelId,
      reasoningEffort: nextSel.reasoningEffort,
    });
  };

  const handleSelectBackend = (nextBackendId: string) => {
    const matched = backends.find((b) => b.id === nextBackendId);
    const nextMode: AdvisorMode = matched ? (isCliBackend(matched) ? 'cli' : 'api') : activeMode;
    const nextModel =
      matched && matched.models.includes(activeModelId)
        ? activeModelId
        : matched?.models[0] ?? activeModelId;
    updatePrefs({
      mode: nextMode,
      modeExplicit: true,
      backendId: nextBackendId,
      modelId: nextModel,
    });
  };

  const handleTogglePinModel = (m: string) => {
    const exists = prefs.pinnedModels.includes(m);
    const next = exists
      ? prefs.pinnedModels.filter((item) => item !== m)
      : [m, ...prefs.pinnedModels];
    updatePrefs({ pinnedModels: next });
  };

  const handleTestBackend = async () => {
    if (!activeBackendId) return;
    setTestingConn(true);
    try {
      const res = await advisorApi.testConnection(activeBackendId, activeModelId || 'default');
      onNotice(res.message);
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('连通测试失败', 'Connection test failed'));
    } finally {
      setTestingConn(false);
    }
  };

  const askAdvisor = async (promptText: string, forceLocal = false) => {
    const clean = promptText.trim();
    if (!clean || isStreaming) return;
    setQuestion('');
    setAnswer('');
    setThinking('');
    setTools([]);
    setIsLocalAnswer(false);

    try {
      const ctx =
        (await intelligenceApi
          .buildAdvisorContext({
            scenario: targetProject ? 'project_brief' : 'global',
            target_id: targetProject?.id ?? null,
            budget_mode: prefs.budgetMode || 'standard',
            project_ids: targetProject ? [targetProject.id] : undefined,
            extra_query: clean,
          })
          .catch(() => bundle)) ?? bundle;
      if (ctx) setBundle(ctx);

      const canStream =
        !forceLocal &&
        advisorApi.isSupported() &&
        Boolean(activeBackendId) &&
        Boolean(activeModelId) &&
        Boolean(selectedBackend?.available);

      if (!canStream) {
        const localMd = buildDrawerLocalAnswer(clean, ctx, projectBrief, portfolio, tx);
        setAnswer(localMd);
        setIsLocalAnswer(true);
        if (!forceLocal) {
          onNotice(tx('已切换本地确定性简报回答', 'Generated local deterministic brief'));
        }
        return;
      }

      const cwdPath = projectBrief?.local_path ?? targetProject?.local_path ?? ctx?.project_scope_paths?.[0] ?? null;
      const scopePaths = Array.from(
        new Set(
          [
            projectBrief?.local_path,
            targetProject?.local_path,
            ...(ctx?.project_scope_paths ?? []),
          ].filter((p): p is string => typeof p === 'string' && p.trim().length > 0),
        ),
      );

      let answerBuf = '';
      let reasoningBuf = '';
      const toolsBuf: string[] = [];
      setIsStreaming(true);

      try {
        const session = await advisorApi.streamChat(
          {
            backendId: activeBackendId,
            modelId: activeModelId,
            systemPrompt: `${ctx?.system_prompt ?? ''}\n\n${ctx?.context_markdown ?? ''}`,
            messages: [{ role: 'user', content: clean }],
            maxTokens: 1800,
            reasoningEffort: activeEffort || 'auto',
            cwd: cwdPath,
            scopePaths,
          },
          (ev) => {
            if (ev.kind === 'delta') {
              answerBuf += ev.text;
              setAnswer(answerBuf);
            } else if (ev.kind === 'reasoning') {
              reasoningBuf += ev.text;
              setThinking(reasoningBuf);
            } else if (ev.kind === 'tool') {
              const stepText = (ev.text || '').trim();
              if (stepText && toolsBuf[toolsBuf.length - 1] !== stepText) {
                toolsBuf.push(stepText);
                setTools([...toolsBuf]);
              }
            } else if (ev.kind === 'done') {
              setIsStreaming(false);
              setStreamingId(null);
              session.dispose();
              if (activeSessionRef.current?.streamId === session.streamId) {
                activeSessionRef.current = null;
              }
            } else if (ev.kind === 'error') {
              setIsStreaming(false);
              setStreamingId(null);
              session.dispose();
              if (activeSessionRef.current?.streamId === session.streamId) {
                activeSessionRef.current = null;
              }
              if (!answerBuf.trim()) {
                setAnswer(buildDrawerLocalAnswer(clean, ctx, projectBrief, portfolio, tx));
                setIsLocalAnswer(true);
                onNotice(tx('流式连接中断，已展示本地简报', 'Stream error; showing local brief'));
              } else {
                onNotice(ev.text || tx('AI 参谋回答中断', 'Advisor stream failed'));
              }
            }
          },
        );
        activeSessionRef.current = session;
        setStreamingId(session.streamId);
      } catch {
        setIsStreaming(false);
        setStreamingId(null);
        setAnswer(buildDrawerLocalAnswer(clean, ctx, projectBrief, portfolio, tx));
        setIsLocalAnswer(true);
        onNotice(tx('在线模型不可用，已展示本地简报', 'Online backend unavailable; showing local brief'));
      }
    } catch (err) {
      setIsStreaming(false);
      setStreamingId(null);
      onNotice(err instanceof Error ? err.message : tx('请求 AI 参谋失败', 'Failed to invoke advisor'));
    }
  };

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    void askAdvisor(question);
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      if (question.trim() && !isStreaming) {
        void askAdvisor(question);
      }
    }
  };

  const handleAbort = async () => {
    const id = streamingId ?? activeSessionRef.current?.streamId ?? null;
    if (id) {
      await advisorApi.abortStream(id).catch(() => false);
    }
    if (activeSessionRef.current) {
      activeSessionRef.current.dispose();
      activeSessionRef.current = null;
    }
    setIsStreaming(false);
    setStreamingId(null);
  };

  const handlePinInsight = async () => {
    const text = answer.trim();
    if (!text) return;
    try {
      await intelligenceApi.createExperience({
        category: 'workflow',
        title: targetProject
          ? tx(`${targetProject.name} 参谋结论`, `${targetProject.name} Advisor Insight`)
          : tx('全局参谋建议', 'Global Advisor Insight'),
        summary: text.replace(/[#*`>-]/g, ' ').replace(/\s+/g, ' ').trim().slice(0, 240),
        evidence: (bundle?.evidence_capsules ?? [])
          .slice(0, 4)
          .map((c) => `${c.label}: ${c.detail}`),
        source: 'ai_advisor',
        pinned: true,
      });
      onNotice(tx('已置顶到经验卡', 'Pinned as experience card'));
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('置顶经验失败', 'Failed to pin insight'));
    }
  };

  const nextSteps = targetProject
    ? (projectBrief?.deterministic_next_steps ?? [])
    : (portfolio?.daily_focus_items ?? []);

  const preShipTotal = projectBrief?.pre_ship_checks.length ?? 0;
  const preShipPassed = projectBrief
    ? projectBrief.pre_ship_checks.filter((c) => c.passed).length
    : 0;
  const preShipAllPass = preShipTotal > 0 && preShipPassed === preShipTotal;

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1, transition: { duration: 0.14 } }}
      exit={{ opacity: 0, transition: FAST_EXIT_TRANSITION }}
      className="fixed inset-0 z-[1040] flex justify-end bg-[#0F172A]/30"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <motion.aside
        role="dialog"
        aria-modal="true"
        data-testid="advisor-drawer"
        initial={{ opacity: 0, x: 36 }}
        animate={{ opacity: 1, x: 0, transition: SPRING_DRAWER_TRANSITION }}
        exit={{ opacity: 0, x: 36, transition: FAST_EXIT_TRANSITION }}
        className="flex h-full w-full max-w-[520px] flex-col border-l border-[#E3E8F0] bg-white shadow-2xl"
      >
        <div className="flex items-center justify-between gap-2 border-b border-[#E3E8F0] px-4 py-3">
          <div className="flex items-center gap-2 min-w-0">
            <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-[#EFF6FF] text-[#2563EB]">
              <Bot className="h-4 w-4" />
            </span>
            <div className="min-w-0">
              <h2 className="text-[14px] font-semibold text-[#0F172A] truncate">
                {targetProject
                  ? `${tx('参谋', 'Advisor')} · ${targetProject.name}`
                  : tx('AI 只读参谋', 'Read-Only AI Advisor')}
              </h2>
              <p className="text-[11px] text-[#64748B] truncate">
                {tx('Ctrl+J 呼出 · 只读本地上下文', 'Ctrl+J · Strictly read-only')}
              </p>
            </div>
          </div>
          <div className="flex items-center gap-1 shrink-0">
            <Button
              size="xs"
              variant="subtle"
              onClick={() => {
                onClose();
                onOpenFullAdvisor();
              }}
            >
              {tx('完整参谋', 'Full View')}
            </Button>
            <button
              type="button"
              onClick={onClose}
              aria-label={tx('关闭', 'Close')}
              className="rounded-lg p-1.5 text-[#64748B] hover:bg-[#F1F5F9] hover:text-[#0F172A]"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </div>

        <div className="flex-1 overflow-y-auto px-4 py-3 space-y-3">
          {loading && (
            <div className="rounded-xl border border-[#E3E8F0] bg-[#F8FAFC] p-3 text-[12px] text-[#64748B]">
              {tx('正在聚合确定性上下文…', 'Aggregating deterministic context...')}
            </div>
          )}

          <section className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-3 space-y-2">
            <div className="flex flex-wrap items-center justify-between gap-1.5">
              <span className="text-[12px] font-semibold text-[#0F172A]">
                {targetProject
                  ? tx('当前项目下一步建议', 'Project Next Steps')
                  : tx('今日作战聚焦 Top 3', 'Today Focus Top 3')}
              </span>
              <div className="flex flex-wrap items-center gap-1.5">
                {projectBrief && preShipTotal > 0 && (
                  <span
                    data-testid="drawer-preship-pill"
                    className={`inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[11px] font-semibold tabular-nums ${
                      preShipAllPass
                        ? 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]'
                        : 'border-[#FDE68A] bg-[#FFFBEB] text-[#B45309]'
                    }`}
                  >
                    <ShieldCheck className="h-3 w-3" />
                    <span>
                      {tx('自检', 'Pre-Ship')} {preShipPassed}/{preShipTotal}
                    </span>
                  </span>
                )}
                {projectBrief && (
                  <span className="rounded-full bg-[#EFF6FF] px-2 py-0.5 text-[11px] font-medium text-[#1D4ED8] tabular-nums">
                    {projectBrief.completion_pct}% · {projectBrief.dominant_model ?? 'local'}
                  </span>
                )}
                {portfolio && (
                  <span className="rounded-full bg-[#F1F5F9] px-2 py-0.5 text-[11px] font-medium text-[#334155] tabular-nums">
                    WIP {portfolio.wip_health.in_progress_count}/{portfolio.wip_health.recommended_wip_limit}
                  </span>
                )}
              </div>
            </div>

            {nextSteps.length === 0 ? (
              <p className="text-[12px] text-[#64748B]">
                {tx('暂无紧急阻塞，节奏健康。', 'No urgent blockers detected.')}
              </p>
            ) : (
              <ul className="space-y-1 text-[12px] text-[#334155]">
                {nextSteps.slice(0, 3).map((step, i) => (
                  <li key={i} className="flex items-start gap-1.5">
                    <ArrowRight className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[#2563EB]" />
                    <span>{step}</span>
                  </li>
                ))}
              </ul>
            )}

            {bundle && <EvidenceCapsules capsules={bundle.evidence_capsules} />}
          </section>

          <div className="flex flex-wrap items-center gap-1.5">
            <Button
              size="xs"
              variant="primary"
              disabled={isStreaming}
              leadingIcon={<Sparkles className="h-3.5 w-3.5" />}
              onClick={() =>
                void askAdvisor(
                  targetProject
                    ? tx(
                        `针对项目 ${targetProject.name} 给出极简的下一步推进建议与风险提醒（不超过5点）。`,
                        `Give concise next steps & risk alerts for ${targetProject.name} (<=5 bullets).`,
                      )
                    : tx(
                        '基于当前习惯与项目上下文，给出今日最重要的3个行动建议与1个习惯优化点。',
                        'Give top 3 actions for today and 1 workflow habit adjustment.',
                      ),
                )
              }
            >
              {tx('一键诊断', 'Diagnose')}
            </Button>
            <Button
              size="xs"
              variant="secondary"
              disabled={isStreaming}
              leadingIcon={<FileText className="h-3.5 w-3.5" />}
              onClick={() =>
                void askAdvisor(
                  targetProject
                    ? tx(`项目 ${targetProject.name} 本地简报`, `Local brief for ${targetProject.name}`)
                    : tx('全局本地只读简报', 'Global local brief'),
                  true,
                )
              }
            >
              {tx('本地简报', 'Local Brief')}
            </Button>
            {projectBrief?.task_context_pack && (
              <Button
                size="xs"
                variant="secondary"
                leadingIcon={<ClipboardCopy className="h-3.5 w-3.5" />}
                onClick={() => {
                  void navigator.clipboard
                    ?.writeText(projectBrief.task_context_pack)
                    .then(() => onNotice(tx('已复制任务上下文包', 'Copied task context pack')));
                }}
              >
                {tx('复制任务包', 'Copy Task Pack')}
              </Button>
            )}
            {!projectBrief?.task_context_pack && bundle?.context_markdown && (
              <Button
                size="xs"
                variant="secondary"
                leadingIcon={<Copy className="h-3.5 w-3.5" />}
                onClick={() => {
                  void navigator.clipboard
                    ?.writeText(`${bundle.system_prompt}\n\n${bundle.context_markdown}`)
                    .then(() => onNotice(tx('已复制上下文包', 'Copied context pack')));
                }}
              >
                {tx('复制上下文', 'Copy Context')}
              </Button>
            )}
          </div>

          {(isStreaming || answer || thinking || tools.length > 0) && (
            <div className="rounded-xl border border-[#DBEAFE] bg-[#F8FAFF] p-3 space-y-2.5">
              {isLocalAnswer && (
                <div className="inline-flex items-center gap-1 rounded-full border border-[#BFDBFE] bg-white px-2 py-0.5 text-[10.5px] font-medium text-[#1D4ED8]">
                  <FileText className="h-3 w-3" />
                  <span>{tx('本地只读合成', 'Local Deterministic')}</span>
                </div>
              )}

              <AdvisorThinkingTrace
                isStreaming={isStreaming}
                reasoning={thinking}
                tools={tools}
                elapsedSec={elapsedSec}
                mode={activeMode}
                compact
              />

              {answer ? (
                <AdvisorMarkdown content={answer} compact onCopied={onNotice} />
              ) : isStreaming ? (
                <div className="text-[12px] text-[#64748B]">
                  {activeMode === 'cli'
                    ? tx('正在只读沙箱分析目标项目…', 'Inspecting repository read-only...')
                    : tx('正在生成回答…', 'Generating reply...')}
                </div>
              ) : null}

              {answer && !isStreaming && (
                <div className="flex items-center gap-1.5 pt-1 border-t border-[#DBEAFE]">
                  <Button
                    size="xs"
                    variant="subtle"
                    leadingIcon={<Pin className="h-3 w-3" />}
                    onClick={() => void handlePinInsight()}
                  >
                    {tx('置顶经验', 'Pin Card')}
                  </Button>
                  <Button
                    size="xs"
                    variant="ghost"
                    leadingIcon={<Copy className="h-3 w-3" />}
                    onClick={() =>
                      void navigator.clipboard
                        ?.writeText(answer)
                        .then(() => onNotice(tx('已复制回答', 'Copied reply')))
                    }
                  >
                    {tx('复制', 'Copy')}
                  </Button>
                </div>
              )}
            </div>
          )}
        </div>

        {/* Multi-Line Composer + Compact Model Toolbar */}
        <form
          onSubmit={handleSubmit}
          className="border-t border-[#E3E8F0] p-3 bg-[#FAFBFD]"
        >
          <div className="rounded-xl border border-[#CBD5E1] bg-white focus-within:border-[#2563EB] focus-within:ring-2 focus-within:ring-[#2563EB]/12">
            <textarea
              ref={textareaRef}
              rows={2}
              value={question}
              onChange={(e) => setQuestion(e.target.value)}
              onKeyDown={handleKeyDown}
              placeholder={tx('向参谋追问（Enter 发送 · Shift+Enter 换行）…', 'Ask advisor (Enter to send)...')}
              className="block w-full resize-none border-0 bg-transparent px-3 pt-2 pb-1 text-[12.5px] leading-relaxed text-[#0F172A] placeholder:text-[#94A3B8] focus:outline-none max-h-[110px] overflow-y-auto"
            />
            <div className="flex flex-wrap items-center justify-between gap-1.5 border-t border-[#EEF2F7] px-2 py-1.5">
              <AdvisorModelToolbar
                compact
                backends={backends}
                mode={activeMode}
                backendId={activeBackendId}
                modelId={activeModelId}
                reasoningEffort={activeEffort}
                pinnedModels={prefs.pinnedModels}
                testingConn={testingConn}
                onChangeMode={handleModeChange}
                onSelectBackend={handleSelectBackend}
                onSelectModel={(m) => updatePrefs({ modelId: m })}
                onTogglePinModel={handleTogglePinModel}
                onChangeReasoningEffort={(effort) => updatePrefs({ reasoningEffort: effort })}
                onTestBackend={() => void handleTestBackend()}
              />
              <div className="shrink-0 ml-auto">
                {isStreaming ? (
                  <Button
                    size="xs"
                    variant="danger"
                    leadingIcon={<Square className="h-3 w-3" />}
                    onClick={() => void handleAbort()}
                  >
                    {tx('停止', 'Stop')}
                  </Button>
                ) : (
                  <Button
                    type="submit"
                    size="xs"
                    variant="primary"
                    disabled={!question.trim()}
                    leadingIcon={<Send className="h-3 w-3" />}
                  >
                    {tx('发送', 'Ask')}
                  </Button>
                )}
              </div>
            </div>
          </div>
        </form>
      </motion.aside>
    </motion.div>
  );
}
