import { useEffect, useState, type FormEvent } from 'react';
import {
  ArrowRight,
  Bot,
  Copy,
  Pin,
  Send,
  Sparkles,
  Square,
  X,
} from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import Markdown from 'react-markdown';
import { advisorApi } from '../api/advisor';
import { intelligenceApi } from '../api/intelligence';
import { useI18n } from '../i18n';
import type {
  AdvisorBackendDto,
  AdvisorContextBundleDto,
  PortfolioBriefDto,
  ProjectAdvisorBriefDto,
  ProjectDto,
} from '../types/api';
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

  const [portfolio, setPortfolio] = useState<PortfolioBriefDto | null>(null);
  const [projectBrief, setProjectBrief] = useState<ProjectAdvisorBriefDto | null>(null);
  const [bundle, setBundle] = useState<AdvisorContextBundleDto | null>(null);
  const [loading, setLoading] = useState(false);

  const [backends, setBackends] = useState<AdvisorBackendDto[]>([]);
  const [backendId, setBackendId] = useState('');
  const [modelId, setModelId] = useState('');
  const [question, setQuestion] = useState('');
  const [answer, setAnswer] = useState('');
  const [streamingId, setStreamingId] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    setLoading(true);
    setAnswer('');

    const scenario = targetProject ? 'project_brief' : 'global';
    Promise.all([
      targetProject
        ? intelligenceApi.getProjectBrief(targetProject.id).catch(() => null)
        : intelligenceApi.getPortfolioBrief().catch(() => null),
      intelligenceApi
        .buildAdvisorContext({
          scenario,
          target_id: targetProject?.id ?? null,
          budget_mode: 'compact',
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
        const firstAvail = bks.find((b) => b.available) ?? bks[0];
        if (firstAvail) {
          setBackendId(firstAvail.id);
          setModelId(firstAvail.models[0] ?? 'gpt-5.4');
        }
      })
      .finally(() => {
        if (active) setLoading(false);
      });

    return () => {
      active = false;
    };
  }, [targetProject?.id]);

  const askAdvisor = async (promptText: string) => {
    const clean = promptText.trim();
    if (!clean) return;
    if (!advisorApi.isSupported() || !backendId || !modelId) {
      onNotice(
        tx(
          '浏览器预览模式暂不支持直连模型流，请使用桌面端或前往全屏参谋',
          'Direct AI streaming requires Desktop mode',
        ),
      );
      return;
    }

    setAnswer('');
    try {
      const ctx =
        bundle ??
        (await intelligenceApi.buildAdvisorContext({
          scenario: targetProject ? 'project_brief' : 'global',
          target_id: targetProject?.id ?? null,
          budget_mode: 'compact',
          extra_query: clean,
        }));
      setBundle(ctx);

      let buf = '';
      const session = await advisorApi.streamChat(
        {
          backendId,
          modelId,
          systemPrompt: `${ctx.system_prompt}\n\n${ctx.context_markdown}`,
          messages: [{ role: 'user', content: clean }],
          maxTokens: 1200,
        },
        (ev) => {
          if (ev.kind === 'delta') {
            buf += ev.text;
            setAnswer(buf);
          } else if (ev.kind === 'done') {
            setStreamingId(null);
            session.dispose();
          } else if (ev.kind === 'error') {
            setStreamingId(null);
            session.dispose();
            onNotice(ev.text || tx('AI 参谋回答中断', 'Advisor stream failed'));
          }
        },
      );
      setStreamingId(session.streamId);
    } catch (err) {
      setStreamingId(null);
      onNotice(err instanceof Error ? err.message : tx('请求 AI 参谋失败', 'Failed to invoke advisor'));
    }
  };

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    void askAdvisor(question);
  };

  const handleAbort = async () => {
    if (streamingId) {
      await advisorApi.abortStream(streamingId).catch(() => false);
      setStreamingId(null);
    }
  };

  const handlePinInsight = async () => {
    const text = answer.trim();
    if (!text) return;
    await intelligenceApi.createExperience({
      category: 'workflow',
      title: targetProject
        ? `${targetProject.name} 参谋结论`
        : tx('全局参谋建议', 'Global Advisor Insight'),
      summary: text.slice(0, 260),
      evidence: (bundle?.evidence_capsules ?? []).slice(0, 4).map((c) => `${c.label}: ${c.detail}`),
      source: 'ai_advisor',
      pinned: true,
    });
    onNotice(tx('已置顶到经验卡', 'Pinned as experience card'));
  };

  const nextSteps = targetProject
    ? (projectBrief?.deterministic_next_steps ?? [])
    : (portfolio?.daily_focus_items ?? []);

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
        className="flex h-full w-full max-w-[460px] flex-col border-l border-[#E3E8F0] bg-white shadow-2xl"
      >
        <div className="flex items-center justify-between gap-2 border-b border-[#E3E8F0] px-4 py-3">
          <div className="flex items-center gap-2 min-w-0">
            <span className="flex h-7 w-7 items-center justify-center rounded-lg bg-[#EFF6FF] text-[#2563EB]">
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
            <div className="flex items-center justify-between gap-2">
              <span className="text-[12px] font-semibold text-[#0F172A]">
                {targetProject
                  ? tx('当前项目下一步建议', 'Project Next Steps')
                  : tx('今日作战聚焦 Top 3', 'Today Focus Top 3')}
              </span>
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
            {bundle?.context_markdown && (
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
                {tx('复制上下文', 'Copy Pack')}
              </Button>
            )}
          </div>

          {advisorApi.isSupported() && backends.length > 0 && (
            <div className="grid grid-cols-2 gap-2">
              <select
                value={backendId}
                onChange={(e) => {
                  const nextId = e.target.value;
                  setBackendId(nextId);
                  const matched = backends.find((b) => b.id === nextId);
                  if (matched?.models[0]) setModelId(matched.models[0]);
                }}
                className="rounded-lg border border-[#D6DCE6] bg-white px-2 py-1 text-[12px] text-[#0F172A]"
              >
                {backends.map((b) => (
                  <option key={b.id} value={b.id}>
                    {b.label} {!b.available ? `(${tx('离线', 'off')})` : ''}
                  </option>
                ))}
              </select>
              <select
                value={modelId}
                onChange={(e) => setModelId(e.target.value)}
                className="rounded-lg border border-[#D6DCE6] bg-white px-2 py-1 text-[12px] text-[#0F172A]"
              >
                {(backends.find((b) => b.id === backendId)?.models ?? [modelId]).map((m) => (
                  <option key={m} value={m}>
                    {m}
                  </option>
                ))}
              </select>
            </div>
          )}

          {answer && (
            <div className="rounded-xl border border-[#DBEAFE] bg-[#F8FAFF] p-3 space-y-2">
              <div className="prose prose-sm max-w-none text-[12.5px] leading-relaxed text-[#0F172A]">
                <Markdown>{answer}</Markdown>
              </div>
              <div className="flex items-center gap-1.5 pt-1">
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
            </div>
          )}
        </div>

        <form
          onSubmit={handleSubmit}
          className="border-t border-[#E3E8F0] p-3 flex items-center gap-2 bg-[#FAFBFD]"
        >
          <input
            type="text"
            value={question}
            onChange={(e) => setQuestion(e.target.value)}
            placeholder={tx('向参谋追问（如：今天先收哪个项目？）', 'Ask advisor...')}
            className="min-w-0 flex-1 rounded-lg border border-[#D6DCE6] bg-white px-2.5 py-1.5 text-[12.5px] focus:border-[#2563EB] focus:outline-none"
          />
          {streamingId ? (
            <Button
              size="sm"
              variant="danger"
              leadingIcon={<Square className="h-3.5 w-3.5" />}
              onClick={() => void handleAbort()}
            >
              {tx('停止', 'Stop')}
            </Button>
          ) : (
            <Button
              type="submit"
              size="sm"
              variant="primary"
              disabled={!question.trim()}
              leadingIcon={<Send className="h-3.5 w-3.5" />}
            >
              {tx('发送', 'Ask')}
            </Button>
          )}
        </form>
      </motion.aside>
    </motion.div>
  );
}
