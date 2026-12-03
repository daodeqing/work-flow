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
} from '../assets/work-flow-action-icons';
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
import { buildDeterministicLocalBrief, startAdvisorStream } from '../lib/advisorStream';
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
import { Button, IconButton } from './ui/Button';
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
  return buildDeterministicLocalBrief({
    ctx,
    prompt,
    tx,
    priorityActions: projectBrief
      ? projectBrief.deterministic_next_steps
      : (portfolio?.daily_focus_items ?? []),
    compact: true,
  });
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

      let streamFailedWithoutAnswer = false;
      setIsStreaming(true);

      try {
        const session = await startAdvisorStream({
          backendId: activeBackendId,
          modelId: activeModelId,
          ctx,
          messages: [{ role: 'user', content: clean }],
          maxTokens: 1800,
          reasoningEffort: activeEffort || 'auto',
          cwd: cwdPath,
          scopePaths,
          onAnswerUpdate: (acc) => setAnswer(acc),
          onThinkingUpdate: (acc) => setThinking(acc),
          onToolsUpdate: (nextTools) => setTools(nextTools),
          onDone: ({ reasoning, tools: doneTools }) => {
            void reasoning;
            void doneTools;
            setIsStreaming(false);
            setStreamingId(null);
            if (activeSessionRef.current?.streamId === session.streamId) {
              activeSessionRef.current = null;
            }
          },
          onError: ({ message, answer: partial }) => {
            streamFailedWithoutAnswer = !partial.trim();
            setIsStreaming(false);
            setStreamingId(null);
            if (activeSessionRef.current?.streamId === session.streamId) {
              activeSessionRef.current = null;
            }
            if (streamFailedWithoutAnswer) {
              setAnswer(buildDrawerLocalAnswer(clean, ctx, projectBrief, portfolio, tx));
              setIsLocalAnswer(true);
              onNotice(tx('流式连接中断，已展示本地简报', 'Stream error; showing local brief'));
            } else {
              onNotice(message || tx('AI 参谋回答中断', 'Advisor stream failed'));
            }
          },
        });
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
                  ? `${tx('AI 助手', 'Advisor')} · ${targetProject.name}`
                  : tx('AI 助手 (只读)', 'Read-Only AI Advisor')}
              </h2>
              <p className="text-[11px] text-[#64748B] truncate">
                {tx('Ctrl+J 呼出 · 仅读取本地上下文，不会改动代码', 'Ctrl+J · Strictly read-only, never edits code')}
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
            <IconButton
              onClick={onClose}
              label={tx('关闭', 'Close')}
              icon={<X />}
            />
          </div>
        </div>

        <div className="flex-1 overflow-y-auto px-4 py-3 space-y-3">
          {loading && (
            <div className="rounded-xl border border-[#E3E8F0] bg-[#F8FAFC] p-3 text-[12px] text-[#64748B]">
              {tx('正在整理项目状态与记录…', 'Summarizing project status & records...')}
            </div>
          )}

          <section className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-3 space-y-2">
            <div className="flex flex-wrap items-center justify-between gap-1.5">
              <span className="text-[12px] font-semibold text-[#0F172A]">
                {targetProject
                  ? tx('当前项目下一步建议', 'Project Next Steps')
                  : tx('今日重点行动 Top 3', 'Today Focus Top 3')}
              </span>
              <div className="flex flex-wrap items-center gap-1.5">
                {projectBrief && preShipTotal > 0 && (
                  <span
                    data-testid="drawer-preship-pill"
                    title={tx('发布或交付前的检查项通过情况', 'Pre-delivery checklist pass status')}
                    className={`inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[11px] font-semibold tabular-nums ${
                      preShipAllPass
                        ? 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]'
                        : 'border-[#FDE68A] bg-[#FFFBEB] text-[#B45309]'
                    }`}
                  >
                    <ShieldCheck className="h-3 w-3" />
                    <span>
                      {tx('交付自检', 'Pre-Ship')} {preShipPassed}/{preShipTotal}
                    </span>
                  </span>
                )}
                {projectBrief && (
                  <span className="rounded-full bg-[#EFF6FF] px-2 py-0.5 text-[11px] font-medium text-[#1D4ED8] tabular-nums">
                    {projectBrief.completion_pct}% · {projectBrief.dominant_model ?? 'local'}
                  </span>
                )}
                {portfolio && (
                  <span
                    title={tx('同时进行中的项目数 / 建议上限', 'Active projects / recommended limit')}
                    className="rounded-full bg-[#F1F5F9] px-2 py-0.5 text-[11px] font-medium text-[#334155] tabular-nums"
                  >
                    {tx('在研', 'Active')} {portfolio.wip_health.in_progress_count}/{portfolio.wip_health.recommended_wip_limit}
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
              {tx('本地快速总结', 'Local Summary')}
            </Button>
            {projectBrief?.task_context_pack && (
              <Button
                size="xs"
                variant="secondary"
                title={tx('复制包含项目目标与进展的完整背景，方便贴给其他 AI 接手', 'Copy project background & progress to paste into another AI')}
                leadingIcon={<ClipboardCopy className="h-3.5 w-3.5" />}
                onClick={() => {
                  void navigator.clipboard
                    ?.writeText(projectBrief.task_context_pack)
                    .then(() => onNotice(tx('已复制项目背景摘要', 'Copied project context pack')));
                }}
              >
                {tx('复制项目背景', 'Copy Context')}
              </Button>
            )}
            {!projectBrief?.task_context_pack && bundle?.context_markdown && (
              <Button
                size="xs"
                variant="secondary"
                title={tx('复制当前整理好的上下文资料，方便贴给其他 AI', 'Copy prepared context to paste into another AI')}
                leadingIcon={<Copy className="h-3.5 w-3.5" />}
                onClick={() => {
                  void navigator.clipboard
                    ?.writeText(`${bundle.system_prompt}\n\n${bundle.context_markdown}`)
                    .then(() => onNotice(tx('已复制上下文资料', 'Copied context pack')));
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
                  <span>{tx('本地直接汇总（未联网）', 'Local Summary (Offline)')}</span>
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
                    ? tx('正在只读分析目标项目，不会修改代码…', 'Inspecting repository read-only...')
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
                    {tx('收藏经验', 'Pin Insight')}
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
