import { useCallback, useEffect, useState, type FormEvent } from 'react';
import {
  BookmarkPlus,
  Bot,
  Check,
  Copy,
  FilePlus2,
  FileText,
  Pin,
  PinOff,
  RefreshCw,
  Send,
  Sparkles,
  Square,
  Trash2,
  X,
  Zap,
} from 'lucide-react';
import Markdown from 'react-markdown';
import { advisorApi } from '../api/advisor';
import { intelligenceApi } from '../api/intelligence';
import { EvidenceCapsules } from '../components/EvidenceCapsules';
import { Button } from '../components/ui/Button';
import { useI18n } from '../i18n';
import type {
  AdvisorBackendDto,
  AdvisorContextBundleDto,
  AdvisorConversationDto,
  AdvisorMessageDto,
  AdvisorReportDto,
  AdvisorScenario,
  ConfigSnapshotDto,
  FrictionReportDto,
  IdeaRadarResponseDto,
  InstructionAuditOverviewDto,
  PortfolioBriefDto,
  ProjectDto,
  SessionResumeGroupDto,
  SkillAuditOverviewDto,
  WeeklyRetroDto,
  WorkModeProfileDto,
  WorkflowHabitsDto,
} from '../types/api';
import { HabitsPanel } from './advisor/HabitsPanel';
import { InstructionsAuditPanel } from './advisor/InstructionsAuditPanel';
import { PortfolioPanel } from './advisor/PortfolioPanel';
import { SkillAuditPanel } from './advisor/SkillAuditPanel';
import { ToolsRetroPanel } from './advisor/ToolsRetroPanel';

type AdvisorSubTab = 'chat' | 'portfolio' | 'habits' | 'skills' | 'instructions' | 'tools';

interface AdvisorViewProps {
  projects: ProjectDto[];
  selectedProject: ProjectDto | null;
  onOpenProject?: (projectId: string) => void;
  onDiagnoseProject?: (projectId: string) => void;
  onRefreshApp?: () => void;
  onNotice: (msg: string) => void;
}

const CONFIG_PATH_HINTS = ['~/.codex/config.toml', '~/.claude/settings.json'] as const;

function splitCompactMarkdownLines(raw: string, maxChars = 240): string[] {
  const out: string[] = [];
  for (const line of raw.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed) {
      out.push('');
      continue;
    }
    if (trimmed.length <= maxChars || trimmed.startsWith('#') || trimmed.startsWith('|')) {
      out.push(trimmed);
      continue;
    }
    // Wrap long prose into concise bullet fragments so rendered <p> never overflows compact budgets.
    const isBullet = /^[-*•]\s+/.test(trimmed);
    const body = isBullet ? trimmed.replace(/^[-*•]\s+/, '') : trimmed;
    let cursor = 0;
    while (cursor < body.length) {
      const slice = body.slice(cursor, cursor + maxChars).trim();
      if (slice) out.push(`- ${slice}`);
      cursor += maxChars;
    }
  }
  return out;
}

function buildDeterministicLocalBrief(
  ctx: AdvisorContextBundleDto | null,
  prompt: string,
  tx: (zh: string, en: string) => string,
): string {
  const lines: string[] = [];
  lines.push(`### ${tx('本地确定性只读简报', 'Local Deterministic Brief')}`);
  if (prompt.trim()) {
    lines.push(`> ${tx('聚焦问题', 'Focus')}: ${prompt.trim().slice(0, 140)}`);
  }

  const capsules = ctx?.evidence_capsules ?? [];
  if (capsules.length > 0) {
    lines.push('');
    lines.push(`#### ${tx('关键证据快照', 'Evidence Snapshot')}`);
    for (const c of capsules.slice(0, 8)) {
      const detail = c.detail ? ` — ${c.detail.slice(0, 180)}` : '';
      lines.push(`- **${c.label}**${detail}`);
    }
  }

  const rawMd = (ctx?.context_markdown ?? '').trim();
  if (rawMd) {
    lines.push('');
    lines.push(`#### ${tx('本地态势摘录', 'Local Telemetry Digest')}`);
    const compact = splitCompactMarkdownLines(rawMd, 230).slice(0, 42);
    lines.push(...compact);
  } else if (capsules.length === 0) {
    lines.push('');
    lines.push(
      `- ${tx('当前工作区尚无足够本地会话与项目遥测记录，可先同步项目后重试。', 'No local session or project telemetry yet; sync projects and retry.')}`,
    );
  }

  return lines.join('\n').trim();
}

function extractShortTitle(markdown: string, fallback: string): string {
  for (const line of markdown.split(/\r?\n/)) {
    const clean = line.replace(/^[#>*\-\s`]+/, '').trim();
    if (clean.length >= 4) {
      return clean.slice(0, 56);
    }
  }
  return fallback;
}

function extractCompactSummary(markdown: string): string {
  return markdown
    .replace(/```[\s\S]*?```/g, ' ')
    .replace(/[#*`>_~]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim()
    .slice(0, 240);
}

export function AdvisorView({
  projects,
  selectedProject,
  onOpenProject,
  onDiagnoseProject,
  onRefreshApp,
  onNotice,
}: AdvisorViewProps) {
  const { tx } = useI18n();
  const [subTab, setSubTab] = useState<AdvisorSubTab>('chat');

  // Subtab 1: Chat + Context + Backends
  const [scenario, setScenario] = useState<AdvisorScenario>('global');
  const [budgetMode, setBudgetMode] = useState<'compact' | 'standard'>('compact');
  const [targetId, setTargetId] = useState<string>(selectedProject?.id ?? '');
  const [bundle, setBundle] = useState<AdvisorContextBundleDto | null>(null);
  const [backends, setBackends] = useState<AdvisorBackendDto[]>([]);
  const [backendId, setBackendId] = useState('');
  const [modelId, setModelId] = useState('');
  const [manualFilePath, setManualFilePath] = useState('');
  const [showImportPath, setShowImportPath] = useState(false);

  const [conversations, setConversations] = useState<AdvisorConversationDto[]>([]);
  const [activeConvId, setActiveConvId] = useState<string | null>(null);
  const [messages, setMessages] = useState<AdvisorMessageDto[]>([]);
  const [reports, setReports] = useState<AdvisorReportDto[]>([]);
  const [inspectedReport, setInspectedReport] = useState<AdvisorReportDto | null>(null);
  const [ignoredCacheFp, setIgnoredCacheFp] = useState<string | null>(null);
  const [savedExpIds, setSavedExpIds] = useState<Record<string, boolean>>({});
  const [inputText, setInputText] = useState('');
  const [streamDraft, setStreamDraft] = useState('');
  const [streamingId, setStreamingId] = useState<string | null>(null);
  const [testingConn, setTestingConn] = useState(false);
  const [generatingBrief, setGeneratingBrief] = useState(false);

  // Lazy-loaded subtab datasets
  const [portfolio, setPortfolio] = useState<PortfolioBriefDto | null>(null);
  const [habits, setHabits] = useState<WorkflowHabitsDto | null>(null);
  const [workModes, setWorkModes] = useState<WorkModeProfileDto[]>([]);
  const [skillsAudit, setSkillsAudit] = useState<SkillAuditOverviewDto | null>(null);
  const [instrAudit, setInstrAudit] = useState<InstructionAuditOverviewDto | null>(null);
  const [snapshots, setSnapshots] = useState<ConfigSnapshotDto[]>([]);
  const [retroDays, setRetroDays] = useState<7 | 30>(7);
  const [retro, setRetro] = useState<WeeklyRetroDto | null>(null);
  const [friction, setFriction] = useState<FrictionReportDto | null>(null);
  const [ideaRadar, setIdeaRadar] = useState<IdeaRadarResponseDto | null>(null);
  const [resumeGroups, setResumeGroups] = useState<SessionResumeGroupDto[]>([]);
  const [loadingSubTab, setLoadingSubTab] = useState(false);

  const loadContextAndChat = useCallback(async () => {
    const [bks, convs, reps, ctx] = await Promise.all([
      advisorApi.listBackends().catch(() => []),
      intelligenceApi.listAdvisorConversations().catch(() => []),
      intelligenceApi.listAdvisorReports().catch(() => []),
      intelligenceApi
        .buildAdvisorContext({
          scenario,
          target_id: targetId || null,
          budget_mode: budgetMode,
        })
        .catch(() => null),
    ]);
    setBackends(bks);
    setConversations(convs);
    setReports(reps);
    setBundle(ctx);
    if (bks.length > 0 && !backendId) {
      const pick = bks.find((b) => b.available) ?? bks[0];
      setBackendId(pick.id);
      setModelId(pick.models[0] ?? 'gpt-5.4');
    }
    if (!activeConvId && convs[0]) {
      setActiveConvId(convs[0].id);
    }
  }, [activeConvId, backendId, budgetMode, scenario, targetId]);

  useEffect(() => {
    void loadContextAndChat();
  }, [loadContextAndChat]);

  useEffect(() => {
    if (!activeConvId) {
      setMessages([]);
      return;
    }
    void intelligenceApi
      .listAdvisorMessages(activeConvId)
      .then(setMessages)
      .catch(() => undefined);
  }, [activeConvId]);

  const loadSubTabData = useCallback(
    async (tab: AdvisorSubTab) => {
      if (tab === 'chat') return;
      setLoadingSubTab(true);
      try {
        if (tab === 'portfolio') {
          setPortfolio(await intelligenceApi.getPortfolioBrief());
        } else if (tab === 'habits') {
          const [h, wm] = await Promise.all([
            intelligenceApi.getHabits(30),
            intelligenceApi.listWorkModes(),
          ]);
          setHabits(h);
          setWorkModes(wm);
        } else if (tab === 'skills') {
          setSkillsAudit(await intelligenceApi.getSkillsAudit());
        } else if (tab === 'instructions') {
          const [ia, sn] = await Promise.all([
            intelligenceApi.getInstructionsAudit(),
            intelligenceApi.listSnapshots(),
          ]);
          setInstrAudit(ia);
          setSnapshots(sn);
        } else if (tab === 'tools') {
          const [rt, fr, ir, rg] = await Promise.all([
            intelligenceApi.getWeeklyRetro(retroDays),
            intelligenceApi.getFrictionReport(20),
            intelligenceApi.getIdeaRadar(),
            intelligenceApi.listSessionResumeGroups(50),
          ]);
          setRetro(rt);
          setFriction(fr);
          setIdeaRadar(ir);
          setResumeGroups(rg);
        }
      } catch (err) {
        onNotice(
          err instanceof Error ? err.message : tx('加载子面板数据失败', 'Failed to load panel'),
        );
      } finally {
        setLoadingSubTab(false);
      }
    },
    [onNotice, retroDays, tx],
  );

  useEffect(() => {
    void loadSubTabData(subTab);
  }, [loadSubTabData, subTab]);

  const ensureConversation = async (titleSeed: string): Promise<string> => {
    if (activeConvId) return activeConvId;
    const created = await intelligenceApi.createAdvisorConversation({
      title: titleSeed.slice(0, 36) || tx('参谋会话', 'Advisor Chat'),
      context_kind: scenario,
      context_target_id: targetId || null,
      backend_id: backendId || null,
      model_id: modelId || null,
    });
    setActiveConvId(created.id);
    setConversations((prev) => [created, ...prev]);
    return created.id;
  };

  const emitDeterministicBrief = async (
    convId: string,
    freshCtx: AdvisorContextBundleDto | null,
    promptText: string,
    reasonNotice?: string,
  ) => {
    const briefMd = buildDeterministicLocalBrief(freshCtx, promptText, tx);
    const assistantMsg = await intelligenceApi.appendAdvisorMessage(convId, {
      role: 'assistant',
      content: briefMd,
    });
    setMessages((prev) => [...prev, assistantMsg]);
    try {
      const rep = await intelligenceApi.createAdvisorReport({
        report_kind: scenario,
        target_id: targetId || null,
        title: (promptText || tx('本地确定性简报', 'Local Brief')).slice(0, 48),
        backend_label: tx('本地只读引擎', 'Local Deterministic'),
        model_id: 'local-brief',
        prompt_fingerprint: freshCtx?.prompt_fingerprint ?? '',
        estimated_input_tokens: freshCtx?.estimated_input_tokens ?? 0,
        content_markdown: briefMd,
      });
      setReports((prev) => [rep, ...prev]);
    } catch {
      // report persistence is best-effort
    }
    if (reasonNotice) onNotice(reasonNotice);
  };

  const handleLocalBrief = async () => {
    setGeneratingBrief(true);
    try {
      const promptLabel = tx('生成本地只读态势简报', 'Generate local deterministic brief');
      const convId = await ensureConversation(promptLabel);
      const userMsg = await intelligenceApi.appendAdvisorMessage(convId, {
        role: 'user',
        content: promptLabel,
      });
      setMessages((prev) => [...prev, userMsg]);
      const freshCtx = await intelligenceApi
        .buildAdvisorContext({
          scenario,
          target_id: targetId || null,
          budget_mode: budgetMode,
        })
        .catch(() => bundle);
      if (freshCtx) setBundle(freshCtx);
      await emitDeterministicBrief(
        convId,
        freshCtx,
        promptLabel,
        tx('已生成本地确定性简报', 'Generated local deterministic brief'),
      );
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('生成本地简报失败', 'Local brief failed'));
    } finally {
      setGeneratingBrief(false);
    }
  };

  const handleImportFile = async (overridePath?: string) => {
    try {
      let path = (overridePath ?? manualFilePath).trim();
      if (!path && advisorApi.isSupported()) {
        path = (await advisorApi.pickClientConfigFile()) ?? '';
      }
      if (!path) {
        setShowImportPath(true);
        return;
      }
      if (!advisorApi.isSupported()) {
        setShowImportPath(true);
        setManualFilePath(path);
        onNotice(
          tx('本地配置文件只读导入需在桌面端运行', 'Read-only config import requires Desktop shell'),
        );
        return;
      }
      const added = await advisorApi.importClientFile(path);
      const next = await advisorApi.listBackends();
      setBackends(next);
      setBackendId(added.id);
      setModelId(added.models[0] ?? 'gpt-5.4');
      setManualFilePath('');
      setShowImportPath(false);
      onNotice(tx(`已只读导入 ${added.label}`, `Imported ${added.label} (read-only)`));
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('导入配置文件失败', 'Import failed'));
    }
  };

  const handleTestBackend = async () => {
    if (!backendId || !modelId) return;
    setTestingConn(true);
    try {
      const res = await advisorApi.testConnection(backendId, modelId);
      onNotice(res.message);
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('连通测试失败', 'Connection test failed'));
    } finally {
      setTestingConn(false);
    }
  };

  const handleDeleteConversation = async (convId: string) => {
    try {
      await intelligenceApi.deleteAdvisorConversation(convId);
      setConversations((prev) => {
        const next = prev.filter((c) => c.id !== convId);
        if (activeConvId === convId) {
          setActiveConvId(next[0]?.id ?? null);
          if (!next[0]) setMessages([]);
        }
        return next;
      });
      onNotice(tx('已删除参谋对话', 'Conversation deleted'));
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('删除对话失败', 'Delete failed'));
    }
  };

  const handleSaveExperience = async (msg: AdvisorMessageDto) => {
    try {
      await intelligenceApi.createExperience({
        category: scenario === 'friction_distill' ? 'friction' : 'workflow',
        title: extractShortTitle(msg.content, tx('AI 参谋洞察', 'Advisor Insight')),
        summary: extractCompactSummary(msg.content) || msg.content.slice(0, 220),
        evidence: (bundle?.evidence_capsules ?? [])
          .slice(0, 4)
          .map((c) => `${c.label}: ${c.detail}`),
        source: 'ai_advisor',
        pinned: false,
      });
      setSavedExpIds((prev) => ({ ...prev, [msg.id]: true }));
      onNotice(tx('已沉淀为经验卡', 'Saved as experience card'));
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('保存经验失败', 'Save experience failed'));
    }
  };

  const handleTogglePinReport = async (rep: AdvisorReportDto) => {
    try {
      const updated = await intelligenceApi.patchAdvisorReport(rep.id, !rep.pinned);
      setReports((prev) => prev.map((r) => (r.id === updated.id ? updated : r)));
      setInspectedReport((prev) => (prev?.id === updated.id ? updated : prev));
      onNotice(
        updated.pinned ? tx('报告已置顶', 'Report pinned') : tx('已取消置顶', 'Report unpinned'),
      );
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('更新置顶状态失败', 'Pin update failed'));
    }
  };

  const handleDeleteReport = async (repId: string) => {
    try {
      await intelligenceApi.deleteAdvisorReport(repId);
      setReports((prev) => prev.filter((r) => r.id !== repId));
      setInspectedReport((prev) => (prev?.id === repId ? null : prev));
      onNotice(tx('报告已删除', 'Report deleted'));
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('删除报告失败', 'Delete report failed'));
    }
  };

  const handleLoadCachedReport = async (cached: AdvisorReportDto) => {
    setInspectedReport(cached);
    setReports((prev) => (prev.some((r) => r.id === cached.id) ? prev : [cached, ...prev]));
    try {
      const convId = await ensureConversation(cached.title || tx('缓存简报', 'Cached Brief'));
      const alreadyLoaded = messages.some(
        (m) => m.role === 'assistant' && m.content.trim() === cached.content_markdown.trim(),
      );
      if (!alreadyLoaded) {
        const assistantMsg = await intelligenceApi.appendAdvisorMessage(convId, {
          role: 'assistant',
          content: cached.content_markdown,
        });
        setMessages((prev) => [...prev, assistantMsg]);
      }
      onNotice(tx('已加载缓存报告', 'Loaded cached report'));
    } catch {
      onNotice(tx('已打开缓存报告预览', 'Opened cached report preview'));
    }
  };

  const runAdvisorPrompt = async (prompt: string) => {
    const clean = prompt.trim();
    if (!clean) return;
    setInputText('');

    try {
      const convId = await ensureConversation(clean);
      const userMsg = await intelligenceApi.appendAdvisorMessage(convId, {
        role: 'user',
        content: clean,
      });
      setMessages((prev) => [...prev, userMsg]);

      const freshCtx = await intelligenceApi
        .buildAdvisorContext({
          scenario,
          target_id: targetId || null,
          budget_mode: budgetMode,
          extra_query: clean,
        })
        .catch(() => bundle);
      if (freshCtx) setBundle(freshCtx);

      const selectedBackend = backends.find((b) => b.id === backendId);
      const canStream =
        advisorApi.isSupported() &&
        Boolean(backendId) &&
        Boolean(modelId) &&
        Boolean(selectedBackend?.available);

      if (!canStream) {
        await emitDeterministicBrief(
          convId,
          freshCtx,
          clean,
          tx(
            '未检测到在线模型，已自动生成本地确定性简报',
            'No online LLM backend; generated local deterministic brief',
          ),
        );
        return;
      }

      let buf = '';
      setStreamDraft('');
      const historyMsgs = [...messages, userMsg].slice(-8).map((m) => ({
        role: m.role,
        content: m.content,
      }));

      try {
        const session = await advisorApi.streamChat(
          {
            backendId,
            modelId,
            systemPrompt: `${freshCtx?.system_prompt ?? ''}\n\n${freshCtx?.context_markdown ?? ''}`,
            messages: historyMsgs,
            maxTokens: 1800,
          },
          async (ev) => {
            if (ev.kind === 'delta') {
              buf += ev.text;
              setStreamDraft(buf);
            } else if (ev.kind === 'done') {
              setStreamingId(null);
              setStreamDraft('');
              session.dispose();
              if (buf.trim()) {
                const assistantMsg = await intelligenceApi.appendAdvisorMessage(convId, {
                  role: 'assistant',
                  content: buf,
                });
                setMessages((prev) => [...prev, assistantMsg]);
                const rep = await intelligenceApi.createAdvisorReport({
                  report_kind: scenario,
                  target_id: targetId || null,
                  title: clean.slice(0, 48),
                  backend_label: selectedBackend?.label ?? backendId,
                  model_id: modelId,
                  prompt_fingerprint: freshCtx?.prompt_fingerprint ?? '',
                  estimated_input_tokens: freshCtx?.estimated_input_tokens ?? 0,
                  content_markdown: buf,
                });
                setReports((prev) => [rep, ...prev]);
              }
            } else if (ev.kind === 'error') {
              setStreamingId(null);
              setStreamDraft('');
              session.dispose();
              if (!buf.trim()) {
                await emitDeterministicBrief(
                  convId,
                  freshCtx,
                  clean,
                  tx('模型流中断，已自动回退为本地简报', 'Stream failed; fell back to local brief'),
                );
              } else {
                onNotice(ev.text || tx('参谋回答中断', 'Advisor error'));
              }
            }
          },
        );
        setStreamingId(session.streamId);
      } catch {
        setStreamingId(null);
        setStreamDraft('');
        await emitDeterministicBrief(
          convId,
          freshCtx,
          clean,
          tx('模型调用失败，已自动回退为本地简报', 'LLM unavailable; fell back to local brief'),
        );
      }
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('发送提问失败', 'Failed to send prompt'));
    }
  };

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    void runAdvisorPrompt(inputText);
  };

  // Token Budget Meter calculations
  const tokenCap = budgetMode === 'compact' ? 2000 : 6000;
  const estimatedTokens =
    typeof bundle?.estimated_input_tokens === 'number' &&
    Number.isFinite(bundle.estimated_input_tokens)
      ? bundle.estimated_input_tokens
      : 0;
  const tokenUsagePct = Math.min(100, Math.round((estimatedTokens / tokenCap) * 100));
  const tokenBarCls =
    tokenUsagePct >= 95
      ? 'bg-[#E11D48]'
      : tokenUsagePct >= 75
        ? 'bg-[#D97706]'
        : 'bg-[#059669]';

  const cachedReport =
    bundle?.cached_report && ignoredCacheFp !== bundle.prompt_fingerprint
      ? bundle.cached_report
      : null;

  const sortedReports = [...reports].sort((a, b) => Number(b.pinned) - Number(a.pinned));

  return (
    <div data-testid="advisor-view" className="space-y-4">
      {/* Header matching Overview/Board masthead alignment */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3 min-h-[40px]">
          <h1 className="text-[22px] font-semibold leading-tight tracking-[-0.02em] text-[#0F172A]">
            {tx('AI 参谋与工作流洞察', 'AI Advisor & Intelligence')}
          </h1>
          <span className="rounded-full border border-[#DBEAFE] bg-[#EFF6FF] px-2.5 py-0.5 text-[11.5px] font-medium text-[#1D4ED8]">
            {tx('严格只读 · 零入侵', 'Read-Only')}
          </span>
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          {(
            [
              ['chat', tx('参谋对话', 'Chat')],
              ['portfolio', tx('作战态势', 'Portfolio')],
              ['habits', tx('习惯与模型', 'Habits')],
              ['skills', tx('技能口碑', 'Skills')],
              ['instructions', tx('指令审计', 'Rules')],
              ['tools', tx('工具与复盘', 'Tools')],
            ] as [AdvisorSubTab, string][]
          ).map(([id, label]) => (
            <Button
              key={id}
              data-testid={`advisor-tab-${id}`}
              size="xs"
              variant={subTab === id ? 'primary' : 'secondary'}
              onClick={() => setSubTab(id)}
            >
              {label}
            </Button>
          ))}
        </div>
      </div>

      {subTab === 'chat' && (
        <div className="grid grid-cols-1 gap-4 lg:grid-cols-[268px_minmax(0,1fr)]">
          {/* Sidebar: Scenario, Token Meter, Backends & History */}
          <aside className="surface-card rounded-2xl border border-[#E3E8F0] p-3.5 space-y-3 min-w-0">
            <div className="space-y-1.5">
              <div className="text-[11.5px] font-semibold text-[#64748B]">
                {tx('参谋场景 & 预算', 'Scenario & Budget')}
              </div>
              <select
                aria-label={tx('参谋场景', 'Advisor Scenario')}
                value={scenario}
                onChange={(e) => {
                  setScenario(e.target.value as AdvisorScenario);
                  setIgnoredCacheFp(null);
                }}
                className="w-full rounded-lg border border-[#D6DCE6] bg-white px-2.5 py-1.5 text-[12px]"
              >
                <option value="global">{tx('全局体检', 'Global')}</option>
                <option value="habits">{tx('习惯与模型', 'Habits')}</option>
                <option value="skill_audit">{tx('Skill 清理', 'Skills')}</option>
                <option value="instructions_audit">{tx('指令对齐', 'Rules')}</option>
                <option value="project_brief">{tx('项目深度简报', 'Project')}</option>
                <option value="weekly_retro">{tx('工程复盘', 'Retro')}</option>
                <option value="friction_distill">{tx('摩擦蒸馏', 'Friction')}</option>
              </select>

              {scenario === 'project_brief' && (
                <select
                  aria-label={tx('目标项目', 'Target project')}
                  value={targetId}
                  onChange={(e) => setTargetId(e.target.value)}
                  className="w-full rounded-lg border border-[#D6DCE6] bg-white px-2.5 py-1 text-[12px]"
                >
                  <option value="">{tx('选择项目…', 'Select project...')}</option>
                  {projects.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name}
                    </option>
                  ))}
                </select>
              )}

              <div className="flex items-center gap-1.5">
                <Button
                  size="xs"
                  variant={budgetMode === 'compact' ? 'primary' : 'secondary'}
                  onClick={() => setBudgetMode('compact')}
                >
                  2K {tx('精简', 'Compact')}
                </Button>
                <Button
                  size="xs"
                  variant={budgetMode === 'standard' ? 'primary' : 'secondary'}
                  onClick={() => setBudgetMode('standard')}
                >
                  6K {tx('标准', 'Standard')}
                </Button>
              </div>

              {/* Live Context Token Budget Meter */}
              <div className="rounded-lg border border-[#E3E8F0] bg-[#FAFBFD] px-2.5 py-2 space-y-1">
                <div className="flex items-center justify-between text-[11px] tabular-nums">
                  <span className="font-medium text-[#475569]">
                    {tx('上下文预算', 'Token Budget')}
                  </span>
                  <span className="font-mono text-[#0F172A]">
                    ~{estimatedTokens} / {tokenCap}
                  </span>
                </div>
                <div className="h-1.5 w-full overflow-hidden rounded-full bg-[#E2E8F0]">
                  <div
                    className={`h-full rounded-full ${tokenBarCls}`}
                    style={{ width: `${tokenUsagePct}%` }}
                  />
                </div>
              </div>
            </div>

            <div className="border-t border-[#EEF2F7] pt-3 space-y-2">
              <div className="flex items-center justify-between text-[11.5px] font-semibold text-[#64748B]">
                <span>{tx('本地客户端接入', 'Advisor Backend')}</span>
                <button
                  type="button"
                  onClick={() => void handleImportFile()}
                  className="inline-flex items-center gap-1 text-[#2563EB] hover:underline"
                >
                  <FilePlus2 className="h-3 w-3" />
                  <span>{tx('导入', 'Import')}</span>
                </button>
              </div>

              {/* 1-click Read-Only Local Config Path Hints */}
              <div className="flex flex-wrap gap-1">
                {CONFIG_PATH_HINTS.map((hint) => (
                  <button
                    key={hint}
                    type="button"
                    onClick={() => {
                      setShowImportPath(true);
                      setManualFilePath(hint);
                    }}
                    className="rounded border border-[#E3E8F0] bg-[#F8FAFC] px-1.5 py-0.5 font-mono text-[10.5px] text-[#475569] hover:border-[#93C5FD] hover:text-[#1D4ED8] truncate max-w-full"
                    title={tx('点击填入只读路径', 'Fill read-only config path')}
                  >
                    {hint}
                  </button>
                ))}
              </div>

              {showImportPath && (
                <div className="flex items-center gap-1">
                  <input
                    type="text"
                    value={manualFilePath}
                    onChange={(e) => setManualFilePath(e.target.value)}
                    placeholder="~/.codex/config.toml"
                    className="min-w-0 flex-1 rounded border border-[#D6DCE6] px-2 py-1 text-[11px]"
                  />
                  <Button size="xs" variant="primary" onClick={() => void handleImportFile()}>
                    {tx('确定', 'OK')}
                  </Button>
                </div>
              )}

              {backends.length > 0 ? (
                <>
                  <select
                    aria-label={tx('后端选择', 'Backend')}
                    value={backendId}
                    onChange={(e) => {
                      const nextId = e.target.value;
                      setBackendId(nextId);
                      const matched = backends.find((b) => b.id === nextId);
                      if (matched?.models[0]) setModelId(matched.models[0]);
                    }}
                    className="w-full rounded-lg border border-[#D6DCE6] bg-white px-2 py-1 text-[12px]"
                  >
                    {backends.map((b) => (
                      <option key={b.id} value={b.id}>
                        {b.label} {!b.available ? `(${tx('离线', 'off')})` : ''}
                      </option>
                    ))}
                  </select>
                  <select
                    aria-label={tx('模型选择', 'Model')}
                    value={modelId}
                    onChange={(e) => setModelId(e.target.value)}
                    className="w-full rounded-lg border border-[#D6DCE6] bg-white px-2 py-1 text-[12px]"
                  >
                    {(backends.find((b) => b.id === backendId)?.models ?? [modelId]).map((m) => (
                      <option key={m} value={m}>
                        {m}
                      </option>
                    ))}
                  </select>
                  <div className="flex items-center gap-1.5">
                    <Button
                      size="xs"
                      variant="secondary"
                      loading={testingConn}
                      onClick={() => void handleTestBackend()}
                    >
                      {tx('测试', 'Test')}
                    </Button>
                    {backends.find((b) => b.id === backendId)?.removable && (
                      <Button
                        size="xs"
                        variant="ghost"
                        aria-label={tx('移除后端', 'Remove backend')}
                        onClick={() =>
                          void advisorApi
                            .removeClientFile(backendId)
                            .then(() => advisorApi.listBackends().then(setBackends))
                        }
                      >
                        <Trash2 className="h-3 w-3 text-[#BE123C]" />
                      </Button>
                    )}
                  </div>
                </>
              ) : (
                <div className="text-[11.5px] text-[#64748B]">
                  {tx('离线 / 浏览器模式：支持本地确定性简报。', 'Offline / Browser: local deterministic brief ready.')}
                </div>
              )}
            </div>

            {conversations.length > 0 && (
              <div className="border-t border-[#EEF2F7] pt-3 space-y-1.5">
                <div className="flex items-center justify-between text-[11.5px] font-semibold text-[#64748B]">
                  <span>{tx('参谋对话历史', 'History')}</span>
                  <button
                    type="button"
                    onClick={() => {
                      setActiveConvId(null);
                      setMessages([]);
                    }}
                    className="text-[#2563EB] hover:underline"
                  >
                    {tx('新对话', 'New')}
                  </button>
                </div>
                <div className="space-y-1 max-h-44 overflow-y-auto">
                  {conversations.slice(0, 8).map((c) => (
                    <div
                      key={c.id}
                      className={`group flex items-center gap-1 rounded-lg px-1.5 py-0.5 ${
                        activeConvId === c.id
                          ? 'bg-[#EFF6FF] text-[#1D4ED8]'
                          : 'text-[#475569] hover:bg-[#F1F5F9]'
                      }`}
                    >
                      <button
                        type="button"
                        onClick={() => setActiveConvId(c.id)}
                        className={`min-w-0 flex-1 py-0.5 text-left text-[11.5px] truncate ${
                          activeConvId === c.id ? 'font-semibold' : ''
                        }`}
                      >
                        {c.title}
                      </button>
                      <button
                        type="button"
                        aria-label={tx('删除对话', 'Delete conversation')}
                        onClick={() => void handleDeleteConversation(c.id)}
                        className="shrink-0 rounded p-1 text-[#94A3B8] hover:bg-[#FFF1F2] hover:text-[#BE123C]"
                      >
                        <Trash2 className="h-3 w-3" />
                      </button>
                    </div>
                  ))}
                </div>
              </div>
            )}
          </aside>

          {/* Main Conversation + Golden Opening + Evidence Capsules + Report Inspector */}
          <section className="surface-card flex flex-col rounded-2xl border border-[#E3E8F0] p-4 space-y-3 min-h-[480px] min-w-0">
            <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[#EEF2F7] pb-3">
              <div className="flex flex-wrap items-center gap-2 min-w-0">
                <Bot className="h-4 w-4 shrink-0 text-[#2563EB]" />
                <span className="text-[13.5px] font-semibold text-[#0F172A]">
                  {tx('黄金开场诊断 & 对话工作台', 'Golden Prompt & Advisor Desk')}
                </span>
                {bundle && (
                  <span className="rounded bg-[#F1F5F9] px-2 py-0.5 font-mono text-[11px] text-[#475569] tabular-nums">
                    ~{estimatedTokens} tok
                  </span>
                )}
              </div>
              <div className="flex flex-wrap items-center gap-1.5">
                <Button
                  size="xs"
                  variant="primary"
                  leadingIcon={<Zap className="h-3.5 w-3.5" />}
                  onClick={() =>
                    void runAdvisorPrompt(
                      tx(
                        '基于本地项目进度、习惯指标与四端规则概况，给我一份本周极简作战简报：3个最该推进的动作 + 1个习惯改进 + 1条清理建议。',
                        'Give a concise weekly brief: 3 top actions, 1 habit tweak, 1 cleanup item.',
                      ),
                    )
                  }
                >
                  {tx('本周诊断', 'Weekly Brief')}
                </Button>
                <Button
                  size="xs"
                  variant="secondary"
                  loading={generatingBrief}
                  leadingIcon={<FileText className="h-3.5 w-3.5" />}
                  onClick={() => void handleLocalBrief()}
                >
                  {tx('本地简报', 'Local Brief')}
                </Button>
                <Button
                  size="xs"
                  variant="ghost"
                  leadingIcon={<RefreshCw className="h-3.5 w-3.5" />}
                  onClick={() => {
                    setIgnoredCacheFp(null);
                    void loadContextAndChat();
                  }}
                >
                  {tx('重算上下文', 'Refresh')}
                </Button>
              </div>
            </div>

            {/* Fingerprint Cache Hit Banner */}
            {cachedReport && (
              <div
                data-testid="advisor-cache-banner"
                className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[#BFDBFE] bg-[#EFF6FF] px-3 py-2 text-[12px]"
              >
                <div className="flex flex-wrap items-center gap-1.5 min-w-0">
                  <Sparkles className="h-3.5 w-3.5 shrink-0 text-[#2563EB]" />
                  <span className="font-semibold text-[#1D4ED8]">
                    {tx('命中指纹缓存', 'Fingerprint Cache Hit')}
                  </span>
                  <span className="text-[#334155] truncate max-w-[240px]">
                    {cachedReport.title}
                  </span>
                  <span className="rounded bg-white px-1.5 py-0.5 font-mono text-[10.5px] text-[#475569]">
                    {cachedReport.model_id}
                  </span>
                </div>
                <div className="flex items-center gap-1.5 shrink-0">
                  <Button
                    size="xs"
                    variant="primary"
                    onClick={() => void handleLoadCachedReport(cachedReport)}
                  >
                    {tx('加载缓存', 'Load Cache')}
                  </Button>
                  <Button
                    size="xs"
                    variant="secondary"
                    onClick={() => {
                      setIgnoredCacheFp(bundle?.prompt_fingerprint ?? '__force__');
                      void loadContextAndChat();
                      onNotice(tx('已忽略缓存，可重新生成', 'Cache bypassed'));
                    }}
                  >
                    {tx('强制重算', 'Recompute')}
                  </Button>
                </div>
              </div>
            )}

            {bundle && <EvidenceCapsules capsules={bundle.evidence_capsules} />}

            {/* Inline Interactive Report Inspector */}
            {inspectedReport && (
              <div
                data-testid="advisor-report-inspector"
                className="rounded-xl border border-[#CBD5E1] bg-[#FAFBFD] p-3 space-y-2"
              >
                <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[#E3E8F0] pb-2">
                  <div className="flex flex-wrap items-center gap-1.5 min-w-0">
                    <FileText className="h-3.5 w-3.5 shrink-0 text-[#2563EB]" />
                    <span className="text-[12.5px] font-semibold text-[#0F172A] truncate max-w-[260px]">
                      {inspectedReport.title}
                    </span>
                    <span className="rounded bg-[#F1F5F9] px-1.5 py-0.5 font-mono text-[10.5px] text-[#475569]">
                      {inspectedReport.backend_label} · {inspectedReport.model_id}
                    </span>
                  </div>
                  <div className="flex items-center gap-1 shrink-0">
                    <Button
                      size="xs"
                      variant={inspectedReport.pinned ? 'primary' : 'secondary'}
                      leadingIcon={
                        inspectedReport.pinned ? (
                          <PinOff className="h-3 w-3" />
                        ) : (
                          <Pin className="h-3 w-3" />
                        )
                      }
                      onClick={() => void handleTogglePinReport(inspectedReport)}
                    >
                      {inspectedReport.pinned ? tx('取消置顶', 'Unpin') : tx('置顶', 'Pin')}
                    </Button>
                    <Button
                      size="xs"
                      variant="secondary"
                      leadingIcon={<Copy className="h-3 w-3" />}
                      onClick={() =>
                        void navigator.clipboard
                          ?.writeText(inspectedReport.content_markdown)
                          .then(() => onNotice(tx('已复制报告正文', 'Copied report')))
                      }
                    >
                      {tx('复制', 'Copy')}
                    </Button>
                    <Button
                      size="xs"
                      variant="danger"
                      leadingIcon={<Trash2 className="h-3 w-3" />}
                      onClick={() => void handleDeleteReport(inspectedReport.id)}
                    >
                      {tx('删除', 'Delete')}
                    </Button>
                    <button
                      type="button"
                      aria-label={tx('关闭预览', 'Close preview')}
                      onClick={() => setInspectedReport(null)}
                      className="rounded p-1 text-[#64748B] hover:bg-[#E2E8F0] hover:text-[#0F172A]"
                    >
                      <X className="h-3.5 w-3.5" />
                    </button>
                  </div>
                </div>
                <div className="prose prose-sm max-w-none max-h-[240px] overflow-y-auto pr-1 text-[12px] leading-relaxed text-[#0F172A]">
                  <Markdown>{inspectedReport.content_markdown}</Markdown>
                </div>
              </div>
            )}

            <div className="flex-1 overflow-y-auto space-y-2.5 pr-1">
              {messages.length === 0 && !streamDraft && (
                <div className="rounded-xl border border-dashed border-[#CBD5E1] bg-[#FAFBFD] p-4 text-[12.5px] text-[#475569] space-y-2">
                  <div className="font-semibold text-[#0F172A]">
                    {tx(
                      '点击上方「本周诊断」「本地简报」或下方快捷提问开始',
                      'Start with Weekly Brief, Local Brief, or a quick prompt',
                    )}
                  </div>
                  <div className="flex flex-wrap gap-1.5">
                    {[
                      tx('先收哪个项目？', 'Project to finish?'),
                      tx('清理吃灰技能？', 'Prune idle skills?'),
                      tx('四端规则漂移？', 'Any rule drift?'),
                    ].map((q) => (
                      <Button key={q} size="xs" variant="secondary" onClick={() => void runAdvisorPrompt(q)}>
                        <Sparkles className="h-3 w-3 text-[#2563EB]" />
                        <span>{q}</span>
                      </Button>
                    ))}
                  </div>
                </div>
              )}

              {messages.map((m) => (
                <div
                  key={m.id}
                  className={`rounded-xl p-3 text-[12.5px] space-y-2 ${
                    m.role === 'user'
                      ? 'ml-8 border border-[#DBEAFE] bg-[#EFF6FF] text-[#0F172A]'
                      : 'mr-4 border border-[#E3E8F0] bg-[#FAFBFD] text-[#0F172A]'
                  }`}
                >
                  <div className="prose prose-sm max-w-none leading-relaxed">
                    <Markdown>{m.content}</Markdown>
                  </div>
                  {m.role === 'assistant' && (
                    <div className="flex items-center gap-1.5 border-t border-[#EEF2F7] pt-1.5">
                      <Button
                        size="xs"
                        variant={savedExpIds[m.id] ? 'subtle' : 'secondary'}
                        disabled={Boolean(savedExpIds[m.id])}
                        leadingIcon={
                          savedExpIds[m.id] ? (
                            <Check className="h-3 w-3 text-[#059669]" />
                          ) : (
                            <BookmarkPlus className="h-3 w-3 text-[#2563EB]" />
                          )
                        }
                        onClick={() => void handleSaveExperience(m)}
                      >
                        {savedExpIds[m.id] ? tx('已存经验', 'Saved') : tx('存经验', 'Save Exp')}
                      </Button>
                      <Button
                        size="xs"
                        variant="ghost"
                        leadingIcon={<Copy className="h-3 w-3" />}
                        onClick={() =>
                          void navigator.clipboard
                            ?.writeText(m.content)
                            .then(() => onNotice(tx('已复制内容', 'Copied reply')))
                        }
                      >
                        {tx('复制', 'Copy')}
                      </Button>
                    </div>
                  )}
                </div>
              ))}

              {streamDraft && (
                <div className="mr-4 rounded-xl border border-[#BFDBFE] bg-[#F8FAFF] p-3 text-[12.5px]">
                  <div className="prose prose-sm max-w-none leading-relaxed">
                    <Markdown>{streamDraft}</Markdown>
                  </div>
                </div>
              )}
            </div>

            {sortedReports.length > 0 && (
              <div className="flex flex-wrap items-center gap-1.5 border-t border-[#EEF2F7] pt-2 text-[11.5px]">
                <Pin className="h-3 w-3 shrink-0 text-[#2563EB]" />
                <span className="text-[#64748B]">{tx('历史报告:', 'Reports:')}</span>
                {sortedReports.slice(0, 6).map((r) => {
                  const selected = inspectedReport?.id === r.id;
                  return (
                    <button
                      key={r.id}
                      type="button"
                      onClick={() => setInspectedReport(selected ? null : r)}
                      className={`inline-flex items-center gap-1 rounded border px-2 py-0.5 truncate max-w-[168px] ${
                        selected
                          ? 'border-[#2563EB] bg-[#EFF6FF] font-semibold text-[#1D4ED8]'
                          : 'border-[#E3E8F0] bg-[#FAFBFD] text-[#334155] hover:border-[#93C5FD]'
                      }`}
                    >
                      {r.pinned && <Pin className="h-2.5 w-2.5 shrink-0 text-[#2563EB]" />}
                      <span className="truncate">{r.title}</span>
                    </button>
                  );
                })}
              </div>
            )}

            <form
              onSubmit={handleSubmit}
              className="flex items-center gap-2 border-t border-[#EEF2F7] pt-3"
            >
              <input
                type="text"
                value={inputText}
                onChange={(e) => setInputText(e.target.value)}
                placeholder={tx('向 AI 参谋提问…', 'Ask the read-only advisor...')}
                className="min-w-0 flex-1 rounded-lg border border-[#D6DCE6] bg-white px-3 py-1.5 text-[12.5px] focus:border-[#2563EB] focus:outline-none"
              />
              {streamingId ? (
                <Button
                  size="sm"
                  variant="danger"
                  leadingIcon={<Square className="h-3.5 w-3.5" />}
                  onClick={() =>
                    void advisorApi.abortStream(streamingId).then(() => setStreamingId(null))
                  }
                >
                  {tx('中止', 'Stop')}
                </Button>
              ) : (
                <Button
                  type="submit"
                  size="sm"
                  variant="primary"
                  disabled={!inputText.trim()}
                  leadingIcon={<Send className="h-3.5 w-3.5" />}
                >
                  {tx('发送', 'Send')}
                </Button>
              )}
            </form>
          </section>
        </div>
      )}

      {subTab === 'portfolio' && (
        <PortfolioPanel
          portfolio={portfolio}
          projects={projects}
          selectedProject={selectedProject}
          loading={loadingSubTab}
          onRefresh={() => void loadSubTabData('portfolio')}
          onRefreshApp={onRefreshApp}
          onOpenProject={onOpenProject}
          onDiagnoseProject={(projectId) => {
            if (onDiagnoseProject) {
              onDiagnoseProject(projectId);
            } else {
              setTargetId(projectId);
              setScenario('project_brief');
              setSubTab('chat');
            }
          }}
          onNotice={onNotice}
        />
      )}

      {subTab === 'habits' && (
        <HabitsPanel
          habits={habits}
          workModes={workModes}
          loading={loadingSubTab}
          onRefresh={() => void loadSubTabData('habits')}
          onNotice={onNotice}
        />
      )}

      {subTab === 'skills' && (
        <SkillAuditPanel
          audit={skillsAudit}
          loading={loadingSubTab}
          onRefresh={() => void loadSubTabData('skills')}
          onNotice={onNotice}
        />
      )}

      {subTab === 'instructions' && (
        <InstructionsAuditPanel
          audit={instrAudit}
          snapshots={snapshots}
          loading={loadingSubTab}
          onRefresh={() => void loadSubTabData('instructions')}
          onNotice={onNotice}
        />
      )}

      {subTab === 'tools' && (
        <ToolsRetroPanel
          projects={projects}
          retro={retro}
          retroDays={retroDays}
          onChangeRetroDays={setRetroDays}
          friction={friction}
          ideaRadar={ideaRadar}
          resumeGroups={resumeGroups}
          onRefresh={() => {
            void loadSubTabData('tools');
            onRefreshApp?.();
          }}
          onNotice={onNotice}
        />
      )}
    </div>
  );
}
