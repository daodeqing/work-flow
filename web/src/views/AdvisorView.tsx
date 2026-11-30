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
  AlertTriangle,
  BookmarkPlus,
  Bot,
  Check,
  Copy,
  FilePlus2,
  FileText,
  FolderGit2,
  FolderOpen,
  Layers,
  MessageSquare,
  Pin,
  PinOff,
  Plus,
  RefreshCw,
  Send,
  Settings2,
  ShieldAlert,
  ShieldCheck,
  Sparkles,
  Square,
  Terminal,
  Trash2,
  X,
  Zap,
} from 'lucide-react';
import { toast } from 'sonner';
import { advisorApi } from '../api/advisor';
import { intelligenceApi } from '../api/intelligence';
import { AdvisorMarkdown } from '../components/AdvisorMarkdown';
import {
  AdvisorModelToolbar,
  formatReasoningEffortLabel,
} from '../components/AdvisorModelToolbar';
import { AdvisorThinkingTrace } from '../components/AdvisorThinkingTrace';
import { EvidenceCapsules } from '../components/EvidenceCapsules';
import { PROJECT_STATUS_THEMES } from '../components/StatusBadge';
import { Button } from '../components/ui/Button';
import { ViewSkeleton } from '../components/ui/Skeleton';
import { useFieldShake } from '../hooks/useFieldShake';
import { useI18n } from '../i18n';
import {
  ALL_INCLUDE_SECTIONS,
  BUDGET_TOKEN_CAPS,
  formatTokensCompact,
  isCliBackend,
  loadAdvisorPrefs,
  parseAdvisorMessageMetadata,
  resolveBackendSelection,
  saveAdvisorPrefs,
  subscribeAdvisorPrefs,
  truncateLabel,
  type AdvisorMode,
  type AdvisorPreferences,
} from '../lib/advisorPrefs';
import type {
  AdvisorBackendDto,
  AdvisorBudgetMode,
  AdvisorContextBundleDto,
  AdvisorConversationDto,
  AdvisorIncludeSection,
  AdvisorMessageDto,
  AdvisorMessageMetadata,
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
import { PipelinePanel } from './advisor/PipelinePanel';
import { PortfolioPanel } from './advisor/PortfolioPanel';
import { SkillAuditPanel } from './advisor/SkillAuditPanel';
import { ToolsRetroPanel } from './advisor/ToolsRetroPanel';

export type AdvisorSubTab =
  | 'chat'
  | 'pipeline'
  | 'portfolio'
  | 'habits'
  | 'skills'
  | 'instructions'
  | 'tools';
type LeftHistoryTab = 'chats' | 'reports';

interface AdvisorViewProps {
  projects: ProjectDto[];
  selectedProject: ProjectDto | null;
  initialSubTab?: AdvisorSubTab | null;
  onConsumeInitialSubTab?: () => void;
  onOpenProject?: (projectId: string) => void;
  onDiagnoseProject?: (projectId: string) => void;
  onRefreshApp?: () => void;
  onNotice: (msg: string) => void;
}

const STACK_TRACE_RE =
  /(Traceback \(most recent call last\)|panicked at|thread ['"][^'"]+['"] panicked|^\s*at\s+\S+\s*\(.*:\d+:\d+\)|(?:Type|Reference|Syntax|Runtime|Value|Key|Index)Error:|UnhandledPromiseRejection|error\[E\d{4}\])/im;

function looksLikeErrorStack(text: string): boolean {
  if (text.length < 28) return false;
  return STACK_TRACE_RE.test(text);
}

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
    const compact = splitCompactMarkdownLines(rawMd, 230).slice(0, 46);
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
    .replace(/[#*`>_~|]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim()
    .slice(0, 240);
}

export function AdvisorView({
  projects,
  selectedProject,
  initialSubTab,
  onConsumeInitialSubTab,
  onOpenProject,
  onDiagnoseProject,
  onRefreshApp,
  onNotice,
}: AdvisorViewProps) {
  const { tx } = useI18n();
  const [subTab, setSubTab] = useState<AdvisorSubTab>(() => initialSubTab ?? 'chat');

  useEffect(() => {
    if (initialSubTab) {
      setSubTab(initialSubTab);
      onConsumeInitialSubTab?.();
    }
  }, [initialSubTab, onConsumeInitialSubTab]);

  // Shared persisted preferences (synced with AdvisorDrawer)
  const [prefs, setPrefs] = useState<AdvisorPreferences>(() => loadAdvisorPrefs());
  useEffect(() => subscribeAdvisorPrefs(setPrefs), []);

  const updatePrefs = useCallback((patch: Partial<AdvisorPreferences>) => {
    const next = saveAdvisorPrefs(patch);
    setPrefs(next);
  }, []);

  // Context & scope controls
  const [scenario, setScenario] = useState<AdvisorScenario>('global');
  const [targetId, setTargetId] = useState<string>(selectedProject?.id ?? '');
  const [selectedProjectIds, setSelectedProjectIds] = useState<string[]>(() => {
    const active = projects.filter(
      (p) => p.status === 'in_progress' || p.status === 'incubating',
    );
    return (active.length > 0 ? active : projects).map((p) => p.id);
  });
  const scopeTouchedRef = useRef(false);

  useEffect(() => {
    if (scopeTouchedRef.current) {
      setSelectedProjectIds((prev) => prev.filter((id) => projects.some((p) => p.id === id)));
      return;
    }
    const active = projects.filter(
      (p) => p.status === 'in_progress' || p.status === 'incubating',
    );
    setSelectedProjectIds((active.length > 0 ? active : projects).map((p) => p.id));
  }, [projects]);

  // Backends, config setup & context bundle
  const [bundle, setBundle] = useState<AdvisorContextBundleDto | null>(null);
  const [loadingContext, setLoadingContext] = useState(false);
  const [backends, setBackends] = useState<AdvisorBackendDto[]>([]);
  const [showConfigPanel, setShowConfigPanel] = useState(false);
  const [cliKindInput, setCliKindInput] = useState('codex');
  const [cliPathInput, setCliPathInput] = useState('');
  const [cliLabelInput, setCliLabelInput] = useState('');
  const [registeringCli, setRegisteringCli] = useState(false);
  const [manualFilePath, setManualFilePath] = useState('');
  const [testingConn, setTestingConn] = useState(false);

  // Conversations, messages, reports & live streaming trace
  const [historyTab, setHistoryTab] = useState<LeftHistoryTab>('chats');
  const [conversations, setConversations] = useState<AdvisorConversationDto[]>([]);
  const [activeConvId, setActiveConvId] = useState<string | null>(null);
  const [messages, setMessages] = useState<AdvisorMessageDto[]>([]);
  const [reports, setReports] = useState<AdvisorReportDto[]>([]);
  const [inspectedReport, setInspectedReport] = useState<AdvisorReportDto | null>(null);
  const [ignoredCacheFp, setIgnoredCacheFp] = useState<string | null>(null);
  const [savedExpIds, setSavedExpIds] = useState<Record<string, boolean>>({});

  // Composer & stream state
  const [inputText, setInputText] = useState('');
  const [dismissedStackBanner, setDismissedStackBanner] = useState(false);
  const [sanitizingStack, setSanitizingStack] = useState(false);
  const [isStreaming, setIsStreaming] = useState(false);
  const [streamingId, setStreamingId] = useState<string | null>(null);
  const [streamDraft, setStreamDraft] = useState('');
  const [thinkingDraft, setThinkingDraft] = useState('');
  const [toolSteps, setToolSteps] = useState<string[]>([]);
  const [elapsedSec, setElapsedSec] = useState(0);
  const [generatingBrief, setGeneratingBrief] = useState(false);

  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const feedEndRef = useRef<HTMLDivElement>(null);
  const streamStartRef = useRef<number>(0);
  const activeSessionRef = useRef<{ streamId: string; dispose: () => void } | null>(null);
  const initialLoadedRef = useRef(false);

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
  const [stickyTopOffset, setStickyTopOffset] = useState(0);
  const [pageScrolled, setPageScrolled] = useState(false);

  const { fieldClass, triggerError, clearError } = useFieldShake<'composer'>();

  useEffect(() => {
    const updateOffset = () => {
      const hdr = document.querySelector('header');
      setStickyTopOffset(hdr ? Math.round(hdr.getBoundingClientRect().height) : 0);
    };
    const onScroll = () => setPageScrolled(window.scrollY > 8);
    updateOffset();
    onScroll();
    window.addEventListener('scroll', onScroll, { passive: true });
    window.addEventListener('resize', updateOffset, { passive: true });
    const hdr = document.querySelector('header');
    const ro = hdr && typeof ResizeObserver !== 'undefined' ? new ResizeObserver(updateOffset) : null;
    if (hdr && ro) ro.observe(hdr);
    return () => {
      window.removeEventListener('scroll', onScroll);
      window.removeEventListener('resize', updateOffset);
      ro?.disconnect();
    };
  }, []);

  // Resolve active mode / backend / model / effort cleanly from backends + persisted prefs
  const resolved = useMemo(() => resolveBackendSelection(backends, prefs), [backends, prefs]);
  const selectedBackend = resolved.backend;
  const activeMode = resolved.mode;
  const activeBackendId = resolved.backendId;
  const activeModelId = resolved.modelId;
  const activeEffort = resolved.reasoningEffort;
  const budgetMode: AdvisorBudgetMode = prefs.budgetMode;
  const includeSections: AdvisorIncludeSection[] = prefs.includeSections;

  // Build context request payload
  const buildContextPayload = useCallback(
    (extraQuery?: string | null) => ({
      scenario,
      target_id: scenario === 'project_brief' ? targetId || null : targetId || null,
      budget_mode: budgetMode,
      project_ids: selectedProjectIds,
      include_sections: includeSections,
      extra_query: extraQuery ?? null,
    }),
    [budgetMode, includeSections, scenario, selectedProjectIds, targetId],
  );

  // Initial load: backends + conversations + reports
  const loadBackendsAndHistory = useCallback(async () => {
    const [bks, convs, reps] = await Promise.all([
      advisorApi.listBackends().catch(() => []),
      intelligenceApi.listAdvisorConversations().catch(() => []),
      intelligenceApi.listAdvisorReports().catch(() => []),
    ]);
    setBackends(bks);
    setConversations(convs);
    setReports(reps);
    setActiveConvId((prev) => prev ?? convs[0]?.id ?? null);
  }, []);

  useEffect(() => {
    if (initialLoadedRef.current) return;
    initialLoadedRef.current = true;
    void loadBackendsAndHistory();
  }, [loadBackendsAndHistory]);

  // Debounced context rebuild whenever scope / dimensions / budget / scenario changes
  const refreshContextOnly = useCallback(async () => {
    setLoadingContext(true);
    try {
      const ctx = await intelligenceApi.buildAdvisorContext(buildContextPayload());
      setBundle(ctx);
    } catch {
      // keep previous bundle on transient failure
    } finally {
      setLoadingContext(false);
    }
  }, [buildContextPayload]);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      void refreshContextOnly();
    }, 220);
    return () => window.clearTimeout(timer);
  }, [refreshContextOnly]);

  // Load messages when conversation switches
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

  // Live elapsed timer ONLY while actively streaming (zero idle timer!)
  useEffect(() => {
    if (!isStreaming) return;
    streamStartRef.current = Date.now();
    setElapsedSec(0);
    const id = window.setInterval(() => {
      setElapsedSec((Date.now() - streamStartRef.current) / 1000);
    }, 200);
    return () => window.clearInterval(id);
  }, [isStreaming]);

  // Cleanup any active stream on unmount
  useEffect(() => {
    return () => {
      if (activeSessionRef.current) {
        activeSessionRef.current.dispose();
        activeSessionRef.current = null;
      }
    };
  }, []);

  // Auto-resize composer textarea up to 150px
  useEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = 'auto';
    const nextHeight = Math.min(150, Math.max(44, el.scrollHeight));
    el.style.height = `${nextHeight}px`;
  }, [inputText]);

  // Auto-scroll message feed on streaming updates
  useEffect(() => {
    if (isStreaming || messages.length > 0) {
      feedEndRef.current?.scrollIntoView({ behavior: 'auto', block: 'end' });
    }
  }, [messages.length, streamDraft, thinkingDraft, toolSteps.length, isStreaming]);

  // Lazy-load secondary subtabs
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

  // Compute read-only scopePaths & cwd for CLI sandbox
  const scopeInfo = useMemo(() => {
    const byId = new Map(projects.map((p) => [p.id, p]));
    const paths: string[] = [];
    const pushPath = (raw: string | null | undefined) => {
      const clean = (raw ?? '').trim();
      if (clean && !paths.includes(clean)) paths.push(clean);
    };

    if (scenario === 'project_brief' && targetId) {
      pushPath(byId.get(targetId)?.local_path);
    }
    for (const pid of selectedProjectIds) {
      pushPath(byId.get(pid)?.local_path);
    }
    for (const p of bundle?.project_scope_paths ?? []) {
      pushPath(p);
    }
    if (paths.length === 0) {
      for (const p of projects) {
        pushPath(p.local_path);
      }
    }

    return {
      cwd: paths[0] ?? null,
      scopePaths: paths,
    };
  }, [bundle?.project_scope_paths, projects, scenario, selectedProjectIds, targetId]);

  const handleToggleProject = (projectId: string) => {
    scopeTouchedRef.current = true;
    setIgnoredCacheFp(null);
    setSelectedProjectIds((prev) =>
      prev.includes(projectId) ? prev.filter((id) => id !== projectId) : [...prev, projectId],
    );
  };

  const handleScopePreset = (preset: 'active' | 'all' | 'clear') => {
    scopeTouchedRef.current = true;
    setIgnoredCacheFp(null);
    if (preset === 'active') {
      setSelectedProjectIds(
        projects
          .filter((p) => p.status === 'in_progress' || p.status === 'incubating')
          .map((p) => p.id),
      );
    } else if (preset === 'all') {
      setSelectedProjectIds(projects.map((p) => p.id));
    } else {
      setSelectedProjectIds([]);
    }
  };

  const handleToggleSection = (sec: AdvisorIncludeSection) => {
    setIgnoredCacheFp(null);
    const has = includeSections.includes(sec);
    let next: AdvisorIncludeSection[];
    if (has) {
      next = includeSections.filter((s) => s !== sec);
      if (next.length === 0) next = [...ALL_INCLUDE_SECTIONS];
    } else {
      next = [...includeSections, sec];
    }
    updatePrefs({ includeSections: next });
  };

  const handleModeChange = (nextMode: AdvisorMode) => {
    const nextSelection = resolveBackendSelection(backends, {
      ...prefs,
      mode: nextMode,
      modeExplicit: true,
    });
    updatePrefs({
      mode: nextMode,
      modeExplicit: true,
      backendId: nextSelection.backendId,
      modelId: nextSelection.modelId,
      reasoningEffort: nextSelection.reasoningEffort,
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

  const ensureConversation = async (titleSeed: string): Promise<string> => {
    if (activeConvId) return activeConvId;
    const created = await intelligenceApi.createAdvisorConversation({
      title: titleSeed.slice(0, 36) || tx('参谋会话', 'Advisor Chat'),
      context_kind: scenario,
      context_target_id: targetId || null,
      backend_id: activeBackendId || null,
      model_id: activeModelId || null,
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
    const meta: AdvisorMessageMetadata = {
      mode: 'local',
      backendLabel: tx('本地只读引擎', 'Local Deterministic'),
      modelId: 'local-brief',
      isLocal: true,
    };
    const assistantMsg = await intelligenceApi.appendAdvisorMessage(convId, {
      role: 'assistant',
      content: briefMd,
      metadata_json: JSON.stringify(meta),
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
      // best-effort report persistence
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
        .buildAdvisorContext(buildContextPayload())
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

  const handleRegisterCli = async () => {
    const cleanPath = cliPathInput.trim();
    if (!cleanPath) {
      if (advisorApi.isSupported()) {
        const picked = await advisorApi.pickCliExecutable().catch(() => null);
        if (picked) setCliPathInput(picked);
      }
      return;
    }
    if (!advisorApi.isSupported()) {
      onNotice(tx('CLI 登记需在桌面端运行', 'CLI registration requires Desktop shell'));
      return;
    }
    setRegisteringCli(true);
    try {
      const added = await advisorApi.registerCliPath(
        cliKindInput,
        cleanPath,
        cliLabelInput.trim() || null,
      );
      const next = await advisorApi.listBackends();
      setBackends(next);
      updatePrefs({
        mode: 'cli',
        modeExplicit: true,
        backendId: added.id,
        modelId: added.models[0] ?? activeModelId,
      });
      setCliPathInput('');
      setCliLabelInput('');
      onNotice(tx(`已登记 ${added.label}`, `Registered ${added.label}`));
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('登记 CLI 失败', 'CLI registration failed'));
    } finally {
      setRegisteringCli(false);
    }
  };

  const handleImportFile = async (overridePath?: string) => {
    try {
      let path = (overridePath ?? manualFilePath).trim();
      if (!path && advisorApi.isSupported()) {
        path = (await advisorApi.pickClientConfigFile()) ?? '';
      }
      if (!path) return;
      if (!advisorApi.isSupported()) {
        setManualFilePath(path);
        onNotice(
          tx('本地配置文件只读导入需在桌面端运行', 'Read-only config import requires Desktop shell'),
        );
        return;
      }
      const added = await advisorApi.importClientFile(path);
      const next = await advisorApi.listBackends();
      setBackends(next);
      updatePrefs({
        mode: isCliBackend(added) ? 'cli' : 'api',
        modeExplicit: true,
        backendId: added.id,
        modelId: added.models[0] ?? 'gpt-5.4',
      });
      setManualFilePath('');
      onNotice(tx(`已只读导入 ${added.label}`, `Imported ${added.label} (read-only)`));
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('导入配置文件失败', 'Import failed'));
    }
  };

  const handleTestBackend = async (overrideBackendId?: string, overrideModelId?: string) => {
    const bId = overrideBackendId ?? activeBackendId;
    const mId = overrideModelId ?? activeModelId;
    if (!bId) return;
    setTestingConn(true);
    try {
      const res = await advisorApi.testConnection(bId, mId || 'default');
      onNotice(res.message);
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('连通测试失败', 'Connection test failed'));
    } finally {
      setTestingConn(false);
    }
  };

  const handleRemoveBackend = async (id: string) => {
    try {
      await advisorApi.removeClientFile(id);
      const next = await advisorApi.listBackends();
      setBackends(next);
      onNotice(tx('已移除自定义配置', 'Removed backend'));
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('移除失败', 'Remove failed'));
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
        const meta: AdvisorMessageMetadata = {
          backendLabel: cached.backend_label,
          modelId: cached.model_id,
        };
        const assistantMsg = await intelligenceApi.appendAdvisorMessage(convId, {
          role: 'assistant',
          content: cached.content_markdown,
          metadata_json: JSON.stringify(meta),
        });
        setMessages((prev) => [...prev, assistantMsg]);
      }
      onNotice(tx('已加载缓存报告', 'Loaded cached report'));
    } catch {
      onNotice(tx('已打开缓存报告预览', 'Opened cached report preview'));
    }
  };

  const handleAbortStream = async () => {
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

  const runAdvisorPrompt = async (prompt: string, overrideScenario?: AdvisorScenario) => {
    const clean = prompt.trim();
    if (!clean || isStreaming) return;
    if (overrideScenario && overrideScenario !== scenario) {
      setScenario(overrideScenario);
    }
    setInputText('');
    setDismissedStackBanner(false);

    try {
      const convId = await ensureConversation(clean);
      const userMsg = await intelligenceApi.appendAdvisorMessage(convId, {
        role: 'user',
        content: clean,
      });
      setMessages((prev) => [...prev, userMsg]);

      const activeScenario = overrideScenario ?? scenario;
      const freshCtx = await intelligenceApi
        .buildAdvisorContext({
          ...buildContextPayload(clean),
          scenario: activeScenario,
        })
        .catch(() => bundle);
      if (freshCtx) setBundle(freshCtx);

      const canStream =
        advisorApi.isSupported() &&
        Boolean(activeBackendId) &&
        Boolean(activeModelId) &&
        Boolean(selectedBackend?.available);

      if (!canStream) {
        await emitDeterministicBrief(
          convId,
          freshCtx,
          clean,
          tx(
            '未检测到在线模型，已自动生成本地确定性简报',
            'No online backend; generated local deterministic brief',
          ),
        );
        return;
      }

      let answerBuf = '';
      let reasoningBuf = '';
      const toolsBuf: string[] = [];
      const startedAt = Date.now();

      setStreamDraft('');
      setThinkingDraft('');
      setToolSteps([]);
      setIsStreaming(true);

      const historyMsgs = [...messages, userMsg].slice(-8).map((m) => ({
        role: m.role,
        content: m.content,
      }));

      const finalScopePaths = Array.from(
        new Set([...scopeInfo.scopePaths, ...(freshCtx?.project_scope_paths ?? [])]),
      );
      const finalCwd = scopeInfo.cwd ?? finalScopePaths[0] ?? null;

      try {
        const session = await advisorApi.streamChat(
          {
            backendId: activeBackendId,
            modelId: activeModelId,
            systemPrompt: `${freshCtx?.system_prompt ?? ''}\n\n${freshCtx?.context_markdown ?? ''}`,
            messages: historyMsgs,
            maxTokens: 2400,
            reasoningEffort: activeEffort || 'auto',
            cwd: finalCwd,
            scopePaths: finalScopePaths,
          },
          async (ev) => {
            if (ev.kind === 'delta') {
              answerBuf += ev.text;
              setStreamDraft(answerBuf);
            } else if (ev.kind === 'reasoning') {
              reasoningBuf += ev.text;
              setThinkingDraft(reasoningBuf);
            } else if (ev.kind === 'tool') {
              const stepText = (ev.text || '').trim();
              if (stepText && toolsBuf[toolsBuf.length - 1] !== stepText) {
                toolsBuf.push(stepText);
                setToolSteps([...toolsBuf]);
              }
            } else if (ev.kind === 'done') {
              const finalElapsed = Number(((Date.now() - startedAt) / 1000).toFixed(1));
              setIsStreaming(false);
              setStreamingId(null);
              setStreamDraft('');
              setThinkingDraft('');
              setToolSteps([]);
              session.dispose();
              if (activeSessionRef.current?.streamId === session.streamId) {
                activeSessionRef.current = null;
              }
              if (answerBuf.trim()) {
                const meta: AdvisorMessageMetadata = {
                  reasoning: reasoningBuf.trim() || undefined,
                  tools: toolsBuf.length > 0 ? toolsBuf : undefined,
                  mode: activeMode,
                  backendId: activeBackendId,
                  backendLabel: selectedBackend?.label ?? activeBackendId,
                  modelId: activeModelId,
                  reasoningEffort: activeEffort,
                  elapsedSec: finalElapsed,
                };
                const assistantMsg = await intelligenceApi.appendAdvisorMessage(convId, {
                  role: 'assistant',
                  content: answerBuf,
                  metadata_json: JSON.stringify(meta),
                });
                setMessages((prev) => [...prev, assistantMsg]);
                try {
                  const rep = await intelligenceApi.createAdvisorReport({
                    report_kind: activeScenario,
                    target_id: targetId || null,
                    title: clean.slice(0, 48),
                    backend_label: selectedBackend?.label ?? activeBackendId,
                    model_id: activeModelId,
                    prompt_fingerprint: freshCtx?.prompt_fingerprint ?? '',
                    estimated_input_tokens: freshCtx?.estimated_input_tokens ?? 0,
                    content_markdown: answerBuf,
                  });
                  setReports((prev) => [rep, ...prev]);
                } catch {
                  // best-effort report persistence
                }
              }
            } else if (ev.kind === 'error') {
              setIsStreaming(false);
              setStreamingId(null);
              setStreamDraft('');
              setThinkingDraft('');
              setToolSteps([]);
              session.dispose();
              if (activeSessionRef.current?.streamId === session.streamId) {
                activeSessionRef.current = null;
              }
              if (!answerBuf.trim()) {
                await emitDeterministicBrief(
                  convId,
                  freshCtx,
                  clean,
                  ev.text
                    ? `${truncateLabel(ev.text, 64)} · ${tx('已回退本地简报', 'Fell back to local brief')}`
                    : tx('模型流中断，已自动回退为本地简报', 'Stream failed; fell back to local brief'),
                );
              } else {
                onNotice(ev.text || tx('参谋回答中断', 'Advisor error'));
              }
            }
          },
        );
        activeSessionRef.current = session;
        setStreamingId(session.streamId);
      } catch {
        setIsStreaming(false);
        setStreamingId(null);
        setStreamDraft('');
        setThinkingDraft('');
        setToolSteps([]);
        await emitDeterministicBrief(
          convId,
          freshCtx,
          clean,
          tx('模型调用失败，已自动回退为本地简报', 'Backend unavailable; fell back to local brief'),
        );
      }
    } catch (err) {
      setIsStreaming(false);
      onNotice(err instanceof Error ? err.message : tx('发送提问失败', 'Failed to send prompt'));
    }
  };

  const handleSanitizeAndAsk = async () => {
    const raw = inputText.trim();
    if (!raw || sanitizingStack) return;
    setSanitizingStack(true);
    try {
      const res = await intelligenceApi.sanitizeText(raw);
      const redactions = res.redactions_count ?? 0;
      if (redactions > 0) {
        onNotice(tx(`已自动脱敏 ${redactions} 处敏感信息`, `Redacted ${redactions} sensitive item(s)`));
      }
      setDismissedStackBanner(true);
      await runAdvisorPrompt(
        `${tx('请帮我排查以下已脱敏报错并给出定位思路：', 'Triage this sanitized error and suggest root causes:')}\n\n\`\`\`\n${res.sanitized}\n\`\`\``,
        'error_triage',
      );
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('脱敏失败', 'Sanitization failed'));
    } finally {
      setSanitizingStack(false);
    }
  };

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    if (!inputText.trim()) {
      const msg = tx('请输入参谋提问内容', 'Enter a question first');
      triggerError('composer', msg);
      toast.error(msg);
      return;
    }
    clearError('composer');
    void runAdvisorPrompt(inputText);
  };

  const handleTextareaKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      if (!isStreaming) {
        if (!inputText.trim()) {
          const msg = tx('请输入参谋提问内容', 'Enter a question first');
          triggerError('composer', msg);
          toast.error(msg);
          return;
        }
        clearError('composer');
        void runAdvisorPrompt(inputText);
      }
    }
  };

  // Token Budget Meter calculations (3-tier: 2K / 6K / 16K)
  const tokenCap = BUDGET_TOKEN_CAPS[budgetMode] ?? 6000;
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

  const sortedReports = useMemo(
    () => [...reports].sort((a, b) => Number(b.pinned) - Number(a.pinned)),
    [reports],
  );

  const cliBackends = useMemo(() => backends.filter(isCliBackend), [backends]);
  const apiBackends = useMemo(() => backends.filter((b) => !isCliBackend(b)), [backends]);
  const showStackBanner = !dismissedStackBanner && looksLikeErrorStack(inputText);

  const scopedProjectsCount =
    typeof bundle?.included_projects_count === 'number' && bundle.included_projects_count > 0
      ? bundle.included_projects_count
      : selectedProjectIds.length > 0
        ? selectedProjectIds.length
        : projects.length;
  const stalledCount = useMemo(() => projects.filter((p) => p.stalled).length, [projects]);
  const topCapsule = bundle?.evidence_capsules?.[0] ?? null;

  const launchCards = useMemo(
    () => [
      {
        id: 'weekly',
        icon: Zap,
        accent: 'text-[#2563EB] bg-[#EFF6FF] border-[#BFDBFE]',
        title: tx('本周作战诊断', 'Weekly Diagnosis'),
        desc: tx(
          '结合全部在途项目提交、会话与习惯，生成 Top 3 推进动作',
          'Synthesize repo commits, sessions & habits into top 3 actions',
        ),
        scenario: 'global' as AdvisorScenario,
        prompt: tx(
          '基于当前选中的项目代码提交、工作区改动、近期会话、习惯指标与四端规则概况，给我一份本周极简作战简报：用表格列出项目优先级，并给出 3 个最该推进的动作 + 1 个习惯改进 + 1 条清理建议。',
          'Based on scoped project commits, dirty files, recent sessions, habits & 4-client rules, deliver a concise weekly battle brief with a priority table, top 3 actions, 1 habit tweak, and 1 cleanup.',
        ),
      },
      {
        id: 'stalled',
        icon: AlertTriangle,
        accent: 'text-[#D97706] bg-[#FFFBEB] border-[#FDE68A]',
        title: tx('停滞项目深挖', 'Stalled Deep Dive'),
        desc: tx(
          '扫描长期停滞与未提交脏目录，决定冲刺收尾或安全归档',
          'Inspect stale repos & dirty trees to sprint, revive, or archive',
        ),
        scenario: 'global' as AdvisorScenario,
        prompt: tx(
          '请重点排查当前停滞或存在未提交脏文件的项目，分析每个项目最后停在什么地方，并按「冲刺收尾 / 暂停归档 / 立即重启」给出明确处置建议和最小第一步。',
          'Audit stalled projects and dirty workspaces: explain where each stopped and recommend finish sprint, pause/archive, or revive with a minimal first step.',
        ),
      },
      {
        id: 'skills',
        icon: Sparkles,
        accent: 'text-[#6D28D9] bg-[#F5F3FF] border-[#DDD6FE]',
        title: tx('吃灰技能清理', 'Prune Idle Skills'),
        desc: tx(
          '识别零调用技能、重叠描述与启动 Token 税，给出瘦身清单',
          'Flag unused skills, overlaps & boot token tax with a trim plan',
        ),
        scenario: 'skill_audit' as AdvisorScenario,
        prompt: tx(
          '请审计我已安装的技能清单：指出长期吃灰、描述过长导致启动 Token 税过高、或功能重叠的技能，给出具体的保留/合并/清理建议表格。',
          'Audit installed skills for idle/unused items, high boot-token descriptions, and overlaps; output a keep/merge/prune table.',
        ),
      },
      {
        id: 'rules',
        icon: ShieldCheck,
        accent: 'text-[#059669] bg-[#ECFDF5] border-[#A7F3D0]',
        title: tx('四端指令对齐', '4-Client Rule Parity'),
        desc: tx(
          '核对 Antigravity / Codex / Claude / T3 规则漂移与超限风险',
          'Check instruction drift & size limits across all 4 AI clients',
        ),
        scenario: 'instructions_audit' as AdvisorScenario,
        prompt: tx(
          '请核对 Antigravity、Codex、Claude、T3 四端的个人指令与规则漂移情况：指出缺失关键规则、超限风险与建议统一收敛的精简版规则条目。',
          'Audit instruction drift across Antigravity, Codex, Claude, and T3: flag missing rules, cap risks, and propose a unified slim rule list.',
        ),
      },
    ],
    [tx],
  );

  const dimensionPills: { key: AdvisorIncludeSection; label: string }[] = useMemo(
    () => [
      { key: 'projects', label: tx('项目Git', 'Projects') },
      { key: 'sessions', label: tx('会话', 'Sessions') },
      { key: 'habits', label: tx('习惯', 'Habits') },
      { key: 'skills', label: tx('技能', 'Skills') },
      { key: 'instructions', label: tx('规则', 'Rules') },
      { key: 'experiences', label: tx('经验', 'Exp') },
    ],
    [tx],
  );

  return (
    <div
      data-testid="advisor-view"
      className={
        subTab === 'chat'
          ? 'lg:h-[calc(100vh-84px)] lg:min-h-[580px] flex flex-col gap-3'
          : 'space-y-4'
      }
    >
      {/* Header matching Overview/Board masthead alignment */}
      <div
        style={{ top: stickyTopOffset }}
        className={`shrink-0 sticky z-20 flex flex-wrap items-center justify-between gap-3 transition-shadow duration-150 ${
          subTab === 'chat'
            ? 'lg:static bg-[#F7F8FA] lg:bg-transparent py-1.5 lg:py-0'
            : `py-2 px-2 rounded-b-xl ${
                pageScrolled
                  ? 'bg-white border-b border-[#CBD5E1] wp-sticky-header-scrolled'
                  : 'bg-[#F7F8FA]'
              }`
        }`}
      >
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
              ['pipeline', tx('流水线', 'Pipeline')],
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
        <div className="flex-1 min-h-0 flex flex-col lg:flex-row gap-3.5">
          {/* LEFT RAIL (292px): Project Scope, Dimensions, Setup & History */}
          <aside className="surface-card w-full lg:w-[292px] lg:shrink-0 lg:h-full rounded-2xl border border-[#E3E8F0] p-3 flex flex-col gap-2.5 min-w-0 overflow-hidden">
            {/* 1. Checkable Project Scope */}
            <div className="shrink-0 space-y-1.5">
              <div className="flex items-center justify-between gap-1.5">
                <div className="inline-flex items-center gap-1.5 text-[11.5px] font-semibold text-[#334155]">
                  <FolderGit2 className="h-3.5 w-3.5 text-[#2563EB]" />
                  <span>{tx('项目作用域', 'Project Scope')}</span>
                  <span className="rounded-full bg-[#F1F5F9] px-1.5 py-0.2 text-[10.5px] font-semibold text-[#475569] tabular-nums">
                    {selectedProjectIds.length}/{projects.length}
                  </span>
                </div>
                <div className="flex items-center gap-1 text-[11px]">
                  <button
                    type="button"
                    onClick={() => handleScopePreset('active')}
                    className="rounded px-1.5 py-0.5 font-medium text-[#2563EB] hover:bg-[#EFF6FF]"
                  >
                    {tx('在途', 'Active')}
                  </button>
                  <button
                    type="button"
                    onClick={() => handleScopePreset('all')}
                    className="rounded px-1.5 py-0.5 font-medium text-[#475569] hover:bg-[#F1F5F9]"
                  >
                    {tx('全选', 'All')}
                  </button>
                  <button
                    type="button"
                    onClick={() => handleScopePreset('clear')}
                    className="rounded px-1.5 py-0.5 font-medium text-[#64748B] hover:bg-[#F1F5F9]"
                  >
                    {tx('清空', 'Clear')}
                  </button>
                </div>
              </div>

              {projects.length === 0 ? (
                <div className="rounded-lg border border-dashed border-[#CBD5E1] bg-[#FAFBFD] px-2.5 py-2 text-[11.5px] text-[#64748B]">
                  {tx('暂无已跟踪项目，扫描导入后即可勾选', 'No tracked projects yet')}
                </div>
              ) : (
                <div
                  data-testid="advisor-project-scope-list"
                  className="max-h-[144px] overflow-y-auto space-y-0.5 pr-0.5"
                >
                  {projects.map((p) => {
                    const checked = selectedProjectIds.includes(p.id);
                    const theme = PROJECT_STATUS_THEMES[p.status] ?? PROJECT_STATUS_THEMES.in_progress;
                    const isFocusedBrief = scenario === 'project_brief' && targetId === p.id;
                    return (
                      <label
                        key={p.id}
                        title={p.local_path ? `${p.name} — ${p.local_path}` : p.name}
                        className={`flex cursor-pointer items-center gap-2 rounded-lg px-2 py-1 text-[12px] select-none ${
                          isFocusedBrief
                            ? 'bg-[#EFF6FF] ring-1 ring-[#BFDBFE] text-[#1D4ED8]'
                            : checked
                              ? 'bg-[#F8FAFC] text-[#0F172A] hover:bg-[#F1F5F9]'
                              : 'text-[#64748B] hover:bg-[#F8FAFC]'
                        }`}
                      >
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={() => handleToggleProject(p.id)}
                          className="h-3.5 w-3.5 shrink-0 rounded border-[#CBD5E1] accent-[#2563EB]"
                        />
                        <span
                          aria-hidden="true"
                          className="h-2 w-2 shrink-0 rounded-full"
                          style={{ backgroundColor: theme.hex }}
                        />
                        <span className={`min-w-0 flex-1 truncate ${checked ? 'font-medium' : ''}`}>
                          {p.name}
                        </span>
                        {isFocusedBrief ? (
                          <span className="shrink-0 rounded bg-[#DBEAFE] px-1 text-[10px] font-semibold text-[#1D4ED8]">
                            {tx('焦点', 'Focus')}
                          </span>
                        ) : p.stalled ? (
                          <span className="shrink-0 rounded bg-[#FFF1F2] px-1 text-[10px] font-semibold text-[#BE123C]">
                            {tx('停滞', 'Stale')}
                          </span>
                        ) : null}
                      </label>
                    );
                  })}
                </div>
              )}
            </div>

            {/* 2. Context Dimensions & Token Meter */}
            <div className="shrink-0 border-t border-[#EEF2F7] pt-2.5 space-y-2">
              <div className="flex items-center justify-between text-[11.5px]">
                <span className="font-semibold text-[#334155]">
                  {tx('上下文维度', 'Dimensions')}
                </span>
                <span className="font-mono text-[11px] text-[#475569] tabular-nums">
                  {loadingContext ? tx('重算中…', 'Syncing...') : `~${formatTokensCompact(estimatedTokens)} / ${formatTokensCompact(tokenCap)}`}
                </span>
              </div>

              <div className="grid grid-cols-3 gap-1">
                {dimensionPills.map((dim) => {
                  const active = includeSections.includes(dim.key);
                  return (
                    <button
                      key={dim.key}
                      type="button"
                      aria-pressed={active}
                      onClick={() => handleToggleSection(dim.key)}
                      className={`tactile-press rounded-lg border px-1.5 py-1 text-[11px] font-medium truncate ${
                        active
                          ? 'border-[#BFDBFE] bg-[#EFF6FF] text-[#1D4ED8]'
                          : 'border-[#E2E8F0] bg-white text-[#64748B] hover:text-[#0F172A]'
                      }`}
                    >
                      {dim.label}
                    </button>
                  );
                })}
              </div>

              <div className="h-1.5 w-full overflow-hidden rounded-full bg-[#E2E8F0]">
                <div
                  className={`h-full rounded-full transition-[width] duration-200 ${tokenBarCls}`}
                  style={{ width: `${tokenUsagePct}%` }}
                />
              </div>
            </div>

            {/* 3. Compact CLI / Config Setup Toggle + Expandable Panel */}
            <div className="shrink-0 border-t border-[#EEF2F7] pt-2.5 space-y-2">
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-1.5 min-w-0 text-[11.5px]">
                  <span
                    className={`h-2 w-2 shrink-0 rounded-full ${
                      selectedBackend?.available ? 'bg-[#10B981]' : 'bg-[#F59E0B]'
                    }`}
                  />
                  <span className="font-medium text-[#334155] truncate">
                    {selectedBackend
                      ? truncateLabel(selectedBackend.label, 18)
                      : tx('本地只读引擎', 'Local Engine')}
                  </span>
                </div>
                <button
                  type="button"
                  data-testid="advisor-setup-toggle"
                  onClick={() => setShowConfigPanel((v) => !v)}
                  className={`tactile-press inline-flex items-center gap-1 rounded-lg border px-2 py-0.5 text-[11px] font-semibold shrink-0 ${
                    showConfigPanel
                      ? 'border-[#93C5FD] bg-[#EFF6FF] text-[#1D4ED8]'
                      : 'border-[#E2E8F0] bg-[#F8FAFC] text-[#475569] hover:border-[#CBD5E1] hover:text-[#0F172A]'
                  }`}
                >
                  <Settings2 className="h-3 w-3" />
                  <span>{tx('接入配置', 'Setup')}</span>
                </button>
              </div>

              {showConfigPanel && (
                <div
                  data-testid="advisor-config-panel"
                  className="panel-enter rounded-xl border border-[#DCE4F0] bg-[#F8FAFC] p-2.5 space-y-2.5 max-h-[230px] overflow-y-auto"
                >
                  {/* Detected CLIs */}
                  <div className="space-y-1">
                    <div className="text-[10.5px] font-semibold uppercase tracking-wide text-[#64748B]">
                      {tx('本地 Agent CLI', 'Detected CLIs')}
                    </div>
                    {cliBackends.length === 0 ? (
                      <div className="text-[11px] text-[#64748B]">
                        {tx('浏览器模式或未检出 CLI', 'No local CLI detected')}
                      </div>
                    ) : (
                      cliBackends.map((b) => (
                        <div
                          key={b.id}
                          className="flex items-center justify-between gap-1.5 rounded-lg border border-[#E2E8F0] bg-white px-2 py-1 text-[11px]"
                        >
                          <div className="min-w-0 flex-1">
                            <div className="flex items-center gap-1.5 font-semibold text-[#0F172A]">
                              <span
                                className={`h-1.5 w-1.5 rounded-full shrink-0 ${
                                  b.available ? 'bg-[#10B981]' : 'bg-[#CBD5E1]'
                                }`}
                              />
                              <span className="truncate">{truncateLabel(b.label, 16)}</span>
                            </div>
                            {b.cliPath && (
                              <div className="truncate font-mono text-[10px] text-[#64748B]" title={b.cliPath}>
                                {b.cliPath}
                              </div>
                            )}
                          </div>
                          {b.available && (
                            <button
                              type="button"
                              disabled={testingConn}
                              onClick={() => void handleTestBackend(b.id, b.models[0] ?? 'default')}
                              className="shrink-0 rounded border border-[#DBEAFE] bg-[#EFF6FF] px-1.5 py-0.5 text-[10.5px] font-semibold text-[#1D4ED8]"
                            >
                              {tx('测试', 'Test')}
                            </button>
                          )}
                        </div>
                      ))
                    )}
                  </div>

                  {/* Register Custom CLI Path */}
                  <div className="space-y-1 border-t border-[#E2E8F0] pt-2">
                    <div className="text-[10.5px] font-semibold text-[#475569]">
                      {tx('登记自定义 CLI 路径', 'Register CLI Path')}
                    </div>
                    <div className="flex items-center gap-1">
                      <select
                        aria-label={tx('CLI 类型', 'CLI kind')}
                        value={cliKindInput}
                        onChange={(e) => setCliKindInput(e.target.value)}
                        className="rounded border border-[#D6DCE6] bg-white px-1.5 py-1 text-[11px] text-[#0F172A]"
                      >
                        <option value="codex">Codex</option>
                        <option value="claude">Claude</option>
                        <option value="gemini">Gemini</option>
                        <option value="custom">{tx('自定义', 'Custom')}</option>
                      </select>
                      <input
                        type="text"
                        value={cliPathInput}
                        onChange={(e) => setCliPathInput(e.target.value)}
                        placeholder={tx('可执行文件路径…', 'Binary path...')}
                        className="min-w-0 flex-1 rounded border border-[#D6DCE6] bg-white px-2 py-1 text-[11px]"
                      />
                    </div>
                    <div className="flex items-center gap-1">
                      <input
                        type="text"
                        value={cliLabelInput}
                        onChange={(e) => setCliLabelInput(e.target.value)}
                        placeholder={tx('显示名称（可选）', 'Label (optional)')}
                        className="min-w-0 flex-1 rounded border border-[#D6DCE6] bg-white px-2 py-1 text-[11px]"
                      />
                      {advisorApi.isSupported() && (
                        <button
                          type="button"
                          onClick={() =>
                            void advisorApi
                              .pickCliExecutable()
                              .then((p) => {
                                if (p) setCliPathInput(p);
                              })
                              .catch(() => undefined)
                          }
                          className="shrink-0 rounded border border-[#D6DCE6] bg-white px-1.5 py-1 text-[11px] text-[#475569] hover:text-[#0F172A]"
                          title={tx('选择可执行文件', 'Browse binary')}
                        >
                          <FolderOpen className="h-3 w-3" />
                        </button>
                      )}
                      <Button
                        size="xs"
                        variant="primary"
                        loading={registeringCli}
                        onClick={() => void handleRegisterCli()}
                      >
                        {tx('登记', 'Add')}
                      </Button>
                    </div>
                  </div>

                  {/* Read-Only Client Config Import (.toml / .json) */}
                  <div className="space-y-1 border-t border-[#E2E8F0] pt-2">
                    <div className="flex items-center justify-between text-[10.5px] font-semibold text-[#475569]">
                      <span>{tx('只读导入配置 (.toml/.json)', 'Import Config (.toml/.json)')}</span>
                      <button
                        type="button"
                        onClick={() => void handleImportFile()}
                        className="inline-flex items-center gap-0.5 text-[#2563EB] hover:underline"
                      >
                        <FilePlus2 className="h-3 w-3" />
                        <span>{tx('浏览', 'Pick')}</span>
                      </button>
                    </div>
                    <div className="flex items-center gap-1">
                      <input
                        type="text"
                        value={manualFilePath}
                        onChange={(e) => setManualFilePath(e.target.value)}
                        placeholder="~/.codex/config.toml"
                        className="min-w-0 flex-1 rounded border border-[#D6DCE6] bg-white px-2 py-1 font-mono text-[10.5px]"
                      />
                      <Button
                        size="xs"
                        variant="secondary"
                        onClick={() => void handleImportFile()}
                      >
                        {tx('导入', 'Import')}
                      </Button>
                    </div>
                  </div>
                </div>
              )}
            </div>

            {/* 4. History & Reports (fills remaining left-rail height via flex-1) */}
            <div className="flex-1 min-h-0 border-t border-[#EEF2F7] pt-2.5 flex flex-col gap-1.5">
              <div className="shrink-0 flex items-center justify-between gap-1.5">
                <div className="inline-flex items-center rounded-lg bg-[#F1F5F9] p-0.5 border border-[#E2E8F0]">
                  <button
                    type="button"
                    onClick={() => setHistoryTab('chats')}
                    className={`rounded-md px-2 py-0.5 text-[11px] font-semibold ${
                      historyTab === 'chats'
                        ? 'bg-white text-[#0F172A] shadow-xs'
                        : 'text-[#64748B] hover:text-[#0F172A]'
                    }`}
                  >
                    {tx('对话', 'Chats')} {conversations.length > 0 ? conversations.length : ''}
                  </button>
                  <button
                    type="button"
                    onClick={() => setHistoryTab('reports')}
                    className={`rounded-md px-2 py-0.5 text-[11px] font-semibold ${
                      historyTab === 'reports'
                        ? 'bg-white text-[#0F172A] shadow-xs'
                        : 'text-[#64748B] hover:text-[#0F172A]'
                    }`}
                  >
                    {tx('报告', 'Reports')} {sortedReports.length > 0 ? sortedReports.length : ''}
                  </button>
                </div>

                <button
                  type="button"
                  onClick={() => {
                    setActiveConvId(null);
                    setMessages([]);
                    setInspectedReport(null);
                    setHistoryTab('chats');
                  }}
                  className="tactile-press inline-flex items-center gap-0.5 rounded-lg px-2 py-0.5 text-[11px] font-semibold text-[#2563EB] hover:bg-[#EFF6FF]"
                >
                  <Plus className="h-3 w-3" />
                  <span>{tx('新对话', 'New')}</span>
                </button>
              </div>

              <div className="flex-1 min-h-0 overflow-y-auto space-y-1 pr-0.5">
                {historyTab === 'chats' ? (
                  conversations.length > 0 ? (
                    conversations.map((c) => (
                      <div
                        key={c.id}
                        className={`group flex items-center gap-1 rounded-lg px-2 py-1 ${
                          activeConvId === c.id
                            ? 'bg-[#EFF6FF] text-[#1D4ED8]'
                            : 'text-[#475569] hover:bg-[#F8FAFC]'
                        }`}
                      >
                        <MessageSquare className="h-3 w-3 shrink-0 opacity-70" />
                        <button
                          type="button"
                          title={c.title}
                          onClick={() => setActiveConvId(c.id)}
                          className={`min-w-0 flex-1 py-0.5 text-left text-[11.5px] truncate ${
                            activeConvId === c.id ? 'font-semibold' : ''
                          }`}
                        >
                          {truncateLabel(c.title, 26)}
                        </button>
                        <button
                          type="button"
                          aria-label={tx('删除对话', 'Delete')}
                          onClick={() => void handleDeleteConversation(c.id)}
                          className="shrink-0 rounded p-1 text-[#94A3B8] hover:bg-[#FFF1F2] hover:text-[#BE123C]"
                        >
                          <Trash2 className="h-3 w-3" />
                        </button>
                      </div>
                    ))
                  ) : (
                    /* Compact Local Readiness Summary Card (never an empty white column) */
                    <div className="rounded-xl border border-[#E2E8F0] bg-[#F8FAFC] p-3 space-y-2 text-[11.5px]">
                      <div className="flex items-center gap-1.5 font-semibold text-[#0F172A]">
                        <ShieldCheck className="h-3.5 w-3.5 text-[#059669]" />
                        <span>{tx('本地只读就绪状态', 'Local Readiness')}</span>
                      </div>
                      <div className="space-y-1 text-[#475569]">
                        <div className="flex items-center justify-between">
                          <span>{tx('跟踪项目', 'Projects')}</span>
                          <span className="font-mono font-semibold text-[#0F172A] tabular-nums">
                            {projects.length}
                          </span>
                        </div>
                        <div className="flex items-center justify-between">
                          <span>{tx('Agent CLI', 'Agent CLIs')}</span>
                          <span className="font-mono font-semibold text-[#0F172A] tabular-nums">
                            {cliBackends.filter((b) => b.available).length}/{cliBackends.length}
                          </span>
                        </div>
                        <div className="flex items-center justify-between">
                          <span>{tx('ECPA / API', 'ECPA / API')}</span>
                          <span className="font-mono font-semibold text-[#0F172A] tabular-nums">
                            {apiBackends.filter((b) => b.available).length}/{apiBackends.length}
                          </span>
                        </div>
                      </div>
                      <div className="rounded-lg bg-white border border-[#E2E8F0] px-2 py-1.5 text-[11px] text-[#64748B]">
                        {tx('全程只读沙箱，绝不修改源码与配置文件。', 'Strictly read-only sandbox; source files untouched.')}
                      </div>
                    </div>
                  )
                ) : sortedReports.length > 0 ? (
                  sortedReports.map((r) => {
                    const selected = inspectedReport?.id === r.id;
                    return (
                      <div
                        key={r.id}
                        className={`flex items-center gap-1 rounded-lg px-2 py-1 ${
                          selected
                            ? 'bg-[#EFF6FF] text-[#1D4ED8]'
                            : 'text-[#475569] hover:bg-[#F8FAFC]'
                        }`}
                      >
                        <button
                          type="button"
                          aria-label={r.pinned ? tx('取消置顶', 'Unpin') : tx('置顶', 'Pin')}
                          onClick={() => void handleTogglePinReport(r)}
                          className={`shrink-0 rounded p-0.5 ${
                            r.pinned ? 'text-[#2563EB]' : 'text-[#94A3B8] hover:text-[#475569]'
                          }`}
                        >
                          <Pin className="h-3 w-3" />
                        </button>
                        <button
                          type="button"
                          title={r.title}
                          onClick={() => setInspectedReport(selected ? null : r)}
                          className={`min-w-0 flex-1 py-0.5 text-left text-[11.5px] truncate ${
                            selected ? 'font-semibold' : ''
                          }`}
                        >
                          {truncateLabel(r.title, 24)}
                        </button>
                        <button
                          type="button"
                          aria-label={tx('删除报告', 'Delete')}
                          onClick={() => void handleDeleteReport(r.id)}
                          className="shrink-0 rounded p-1 text-[#94A3B8] hover:bg-[#FFF1F2] hover:text-[#BE123C]"
                        >
                          <Trash2 className="h-3 w-3" />
                        </button>
                      </div>
                    );
                  })
                ) : (
                  <div className="rounded-xl border border-[#E2E8F0] bg-[#F8FAFC] p-3 text-[11.5px] text-[#64748B] space-y-1">
                    <div className="font-semibold text-[#334155]">
                      {tx('暂无归档报告', 'No saved reports')}
                    </div>
                    <div>
                      {tx('执行「本周诊断」或「本地简报」后自动归档。', 'Run Weekly Brief or Local Brief to archive reports.')}
                    </div>
                  </div>
                )}
              </div>
            </div>
          </aside>

          {/* MAIN CHAT DESK: Top Bar + Evidence + Feed/Executive Empty State + Multi-Line Composer */}
          <section className="surface-card flex-1 min-w-0 lg:h-full flex flex-col min-h-[540px] rounded-2xl border border-[#E3E8F0] overflow-hidden">
            {/* Compact Top Action Bar */}
            <div className="shrink-0 flex flex-wrap items-center justify-between gap-2 border-b border-[#EEF2F7] bg-[#FAFBFD] px-3.5 py-2.5">
              <div className="flex flex-wrap items-center gap-2 min-w-0">
                <Bot className="h-4 w-4 shrink-0 text-[#2563EB]" />
                <select
                  aria-label={tx('参谋场景', 'Scenario')}
                  value={scenario}
                  onChange={(e) => {
                    setScenario(e.target.value as AdvisorScenario);
                    setIgnoredCacheFp(null);
                  }}
                  className="rounded-lg border border-[#D6DCE6] bg-white px-2.5 py-1 text-[12px] font-semibold text-[#0F172A] focus:border-[#2563EB] focus:outline-none"
                >
                  <option value="global">{tx('全局体检', 'Global')}</option>
                  <option value="project_brief">{tx('项目深挖', 'Project')}</option>
                  <option value="habits">{tx('习惯模型', 'Habits')}</option>
                  <option value="skill_audit">{tx('技能清理', 'Skills')}</option>
                  <option value="instructions_audit">{tx('指令对齐', 'Rules')}</option>
                  <option value="weekly_retro">{tx('工程复盘', 'Retro')}</option>
                  <option value="friction_distill">{tx('摩擦蒸馏', 'Friction')}</option>
                </select>

                {scenario === 'project_brief' && (
                  <select
                    aria-label={tx('目标项目', 'Target project')}
                    value={targetId}
                    onChange={(e) => {
                      setTargetId(e.target.value);
                      setIgnoredCacheFp(null);
                    }}
                    className="max-w-[200px] rounded-lg border border-[#BFDBFE] bg-[#EFF6FF] px-2 py-1 text-[12px] font-medium text-[#1D4ED8] focus:outline-none"
                  >
                    <option value="">{tx('选择项目…', 'Select project...')}</option>
                    {projects.map((p) => (
                      <option key={p.id} value={p.id}>
                        {p.name}
                      </option>
                    ))}
                  </select>
                )}

                {bundle && (
                  <span className="hidden sm:inline-flex items-center gap-1 rounded-md border border-[#E2E8F0] bg-white px-2 py-0.5 font-mono text-[11px] text-[#475569] tabular-nums">
                    <Layers className="h-3 w-3 text-[#64748B]" />
                    <span>~{formatTokensCompact(estimatedTokens)}</span>
                    <span>·</span>
                    <span>{tx(`${scopedProjectsCount} 项目`, `${scopedProjectsCount} proj`)}</span>
                  </span>
                )}
              </div>

              <div className="flex flex-wrap items-center gap-1.5">
                <Button
                  size="xs"
                  variant="primary"
                  disabled={isStreaming}
                  leadingIcon={<Zap className="h-3.5 w-3.5" />}
                  onClick={() => void runAdvisorPrompt(launchCards[0].prompt, 'global')}
                >
                  {tx('本周诊断', 'Weekly')}
                </Button>
                <Button
                  size="xs"
                  variant="secondary"
                  loading={generatingBrief}
                  disabled={isStreaming}
                  leadingIcon={<FileText className="h-3.5 w-3.5" />}
                  onClick={() => void handleLocalBrief()}
                >
                  {tx('本地简报', 'Brief')}
                </Button>
                <Button
                  size="xs"
                  variant="ghost"
                  onClick={() => {
                    setActiveConvId(null);
                    setMessages([]);
                    setInspectedReport(null);
                  }}
                >
                  {tx('新对话', 'New')}
                </Button>
                <Button
                  size="xs"
                  variant="ghost"
                  leadingIcon={<RefreshCw className="h-3.5 w-3.5" />}
                  onClick={() => {
                    setIgnoredCacheFp(null);
                    void loadBackendsAndHistory();
                    void refreshContextOnly();
                  }}
                >
                  {tx('刷新', 'Refresh')}
                </Button>
              </div>
            </div>

            {/* Optional Top Banners: Cache Hit, Collapsible Evidence Capsules, Inspected Report */}
            {(cachedReport || (bundle && bundle.evidence_capsules.length > 0) || inspectedReport) && (
              <div className="shrink-0 border-b border-[#EEF2F7] px-3.5 py-2 space-y-2 bg-white">
                {cachedReport && (
                  <div
                    data-testid="advisor-cache-banner"
                    className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[#BFDBFE] bg-[#EFF6FF] px-3 py-1.5 text-[12px]"
                  >
                    <div className="flex flex-wrap items-center gap-1.5 min-w-0">
                      <Sparkles className="h-3.5 w-3.5 shrink-0 text-[#2563EB]" />
                      <span className="font-semibold text-[#1D4ED8]">
                        {tx('命中指纹缓存', 'Cache Hit')}
                      </span>
                      <span className="text-[#334155] truncate max-w-[220px]">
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
                        {tx('加载缓存', 'Load')}
                      </Button>
                      <Button
                        size="xs"
                        variant="secondary"
                        onClick={() => {
                          setIgnoredCacheFp(bundle?.prompt_fingerprint ?? '__force__');
                          void refreshContextOnly();
                          onNotice(tx('已忽略缓存，可重新生成', 'Cache bypassed'));
                        }}
                      >
                        {tx('强制重算', 'Recompute')}
                      </Button>
                    </div>
                  </div>
                )}

                {bundle && bundle.evidence_capsules.length > 0 && (
                  <EvidenceCapsules capsules={bundle.evidence_capsules} />
                )}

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
                          aria-label={tx('关闭预览', 'Close')}
                          onClick={() => setInspectedReport(null)}
                          className="rounded p-1 text-[#64748B] hover:bg-[#E2E8F0] hover:text-[#0F172A]"
                        >
                          <X className="h-3.5 w-3.5" />
                        </button>
                      </div>
                    </div>
                    <div className="max-h-[220px] overflow-y-auto pr-1">
                      <AdvisorMarkdown
                        content={inspectedReport.content_markdown}
                        compact
                        onCopied={onNotice}
                      />
                    </div>
                  </div>
                )}
              </div>
            )}

            {/* Main Scrollable Feed / Executive Empty State */}
            <div className="flex-1 min-h-0 overflow-y-auto px-4 py-3.5 space-y-3 bg-white">
              {messages.length === 0 && !streamDraft && !thinkingDraft && !isStreaming && (
                <div className="mx-auto max-w-[920px] space-y-4 py-2">
                  {/* Live Situation Ribbon (4 KPI mini-cards from bundle — ZERO extra fetches) */}
                  <div
                    data-testid="advisor-situation-ribbon"
                    className="grid grid-cols-2 gap-2.5 xl:grid-cols-4"
                  >
                    <div className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] px-3 py-2.5 space-y-1">
                      <div className="text-[11px] font-medium text-[#64748B]">
                        {tx('纳入项目', 'Scoped Projects')}
                      </div>
                      <div className="flex items-baseline justify-between gap-2">
                        <span className="text-[18px] font-semibold text-[#0F172A] tabular-nums">
                          {scopedProjectsCount}
                        </span>
                        <span className="text-[11px] font-medium text-[#475569] tabular-nums">
                          {stalledCount > 0
                            ? tx(`${stalledCount} 停滞`, `${stalledCount} stale`)
                            : tx('节奏健康', 'Healthy')}
                        </span>
                      </div>
                    </div>

                    <div className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] px-3 py-2.5 space-y-1">
                      <div className="text-[11px] font-medium text-[#64748B]">
                        {tx('上下文深度', 'Context Depth')}
                      </div>
                      <div className="flex items-baseline justify-between gap-2">
                        <span className="font-mono text-[16px] font-semibold text-[#0F172A] tabular-nums">
                          ~{formatTokensCompact(estimatedTokens)}
                        </span>
                        <span className="text-[11px] font-medium text-[#2563EB] tabular-nums">
                          {formatTokensCompact(tokenCap)} · {bundle?.evidence_capsules.length ?? 0} {tx('胶囊', 'caps')}
                        </span>
                      </div>
                    </div>

                    <div className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] px-3 py-2.5 space-y-1">
                      <div className="text-[11px] font-medium text-[#64748B]">
                        {tx('推理引擎', 'Active Engine')}
                      </div>
                      <div className="flex items-center justify-between gap-1.5 min-w-0">
                        <span className="text-[13px] font-semibold text-[#0F172A] truncate">
                          {selectedBackend ? truncateLabel(selectedBackend.label, 14) : tx('本地简报', 'Local')}
                        </span>
                        <span className="shrink-0 rounded bg-[#EFF6FF] px-1.5 py-0.5 text-[10.5px] font-semibold text-[#1D4ED8]">
                          {activeMode === 'cli' ? 'CLI' : 'ECPA'}
                        </span>
                      </div>
                    </div>

                    <div className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] px-3 py-2.5 space-y-1">
                      <div className="text-[11px] font-medium text-[#64748B]">
                        {tx('当前焦点信号', 'Top Signal')}
                      </div>
                      <div className="text-[12.5px] font-semibold text-[#0F172A] truncate" title={topCapsule?.detail || topCapsule?.label}>
                        {topCapsule
                          ? truncateLabel(topCapsule.label, 22)
                          : tx('只读就绪', 'Ready')}
                      </div>
                    </div>
                  </div>

                  {/* 2x2 Actionable Diagnostic Launch Cards */}
                  <div className="space-y-2">
                    <div className="flex items-center justify-between">
                      <span className="text-[12px] font-semibold text-[#475569]">
                        {tx('一键深度诊断', 'Quick Launch Diagnostics')}
                      </span>
                      <span className="text-[11px] text-[#64748B]">
                        {activeMode === 'cli'
                          ? tx('Agent CLI 只读沙箱可实时检索选中仓库', 'Agent CLI inspects checked repos read-only')
                          : tx('ECPA / API 模式支持多模型推理链', 'ECPA / API mode with live reasoning')}
                      </span>
                    </div>

                    <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                      {launchCards.map((card) => {
                        const Icon = card.icon;
                        return (
                          <div
                            key={card.id}
                            onClick={() => void runAdvisorPrompt(card.prompt, card.scenario)}
                            className="card-interactive cursor-pointer rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-3.5 hover:border-[#93C5FD] hover:bg-white space-y-2"
                          >
                            <div className="flex items-center justify-between gap-2">
                              <div className="flex items-center gap-2 min-w-0">
                                <span
                                  className={`flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border ${card.accent}`}
                                >
                                  <Icon className="h-3.5 w-3.5" />
                                </span>
                                <span className="text-[13.5px] font-semibold text-[#0F172A] truncate">
                                  {card.title}
                                </span>
                              </div>
                              <button
                                type="button"
                                onClick={(e) => {
                                  e.stopPropagation();
                                  void runAdvisorPrompt(card.prompt, card.scenario);
                                }}
                                className="tactile-press shrink-0 rounded-lg border border-[#DBEAFE] bg-[#EFF6FF] px-2 py-0.5 text-[11px] font-semibold text-[#1D4ED8] hover:bg-[#DBEAFE]"
                              >
                                {tx('启动', 'Run')}
                              </button>
                            </div>
                            <div className="text-[12px] leading-snug text-[#64748B]">
                              {card.desc}
                            </div>
                          </div>
                        );
                      })}
                    </div>
                  </div>
                </div>
              )}

              {/* Message History */}
              {messages.map((m) => {
                const meta = m.role === 'assistant' ? parseAdvisorMessageMetadata(m.metadata_json) : {};
                return (
                  <div
                    key={m.id}
                    className={
                      m.role === 'user'
                        ? 'ml-6 lg:ml-14 rounded-2xl border border-[#DBEAFE] bg-[#EFF6FF] px-3.5 py-2.5 text-[13px] text-[#0F172A] whitespace-pre-wrap break-words'
                        : 'mr-1 lg:mr-8 rounded-2xl border border-[#E3E8F0] bg-[#FAFBFD] px-4 py-3 space-y-2.5'
                    }
                  >
                    {m.role === 'assistant' && (meta.backendLabel || meta.modelId) && (
                      <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-[#64748B]">
                        {meta.mode === 'cli' ? (
                          <Terminal className="h-3 w-3 text-[#0891B2]" />
                        ) : (
                          <Bot className="h-3 w-3 text-[#2563EB]" />
                        )}
                        <span className="font-semibold text-[#334155]">
                          {meta.backendLabel || (meta.mode === 'cli' ? 'Agent CLI' : 'AI Advisor')}
                        </span>
                        {meta.modelId && (
                          <span className="rounded bg-white border border-[#E2E8F0] px-1.5 py-0.2 font-mono text-[10.5px] text-[#475569]">
                            {meta.modelId}
                          </span>
                        )}
                        {meta.reasoningEffort && meta.reasoningEffort !== 'auto' && meta.reasoningEffort !== 'none' && (
                          <span className="rounded bg-[#EFF6FF] px-1.5 py-0.2 text-[10.5px] font-medium text-[#1D4ED8]">
                            {tx('推理', 'Effort')}: {formatReasoningEffortLabel(meta.reasoningEffort, tx)}
                          </span>
                        )}
                      </div>
                    )}

                    {m.role === 'assistant' && (meta.reasoning || (meta.tools && meta.tools.length > 0)) && (
                      <AdvisorThinkingTrace
                        reasoning={meta.reasoning}
                        tools={meta.tools}
                        elapsedSec={meta.elapsedSec}
                        mode={meta.mode}
                      />
                    )}

                    {m.role === 'assistant' ? (
                      <AdvisorMarkdown content={m.content} onCopied={onNotice} />
                    ) : (
                      <div>{m.content}</div>
                    )}

                    {m.role === 'assistant' && (
                      <div className="flex items-center gap-1.5 border-t border-[#EEF2F7] pt-2">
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
                );
              })}

              {/* Active Live Streaming Card (visible IMMEDIATELY before first token!) */}
              {isStreaming && (
                <div
                  data-testid="advisor-streaming-card"
                  className="mr-1 lg:mr-8 rounded-2xl border border-[#BFDBFE] bg-[#F8FAFF] px-4 py-3 space-y-2.5"
                >
                  <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-[#475569]">
                    <div className="flex items-center gap-1.5 min-w-0">
                      {activeMode === 'cli' ? (
                        <Terminal className="h-3.5 w-3.5 text-[#0891B2]" />
                      ) : (
                        <Bot className="h-3.5 w-3.5 text-[#2563EB]" />
                      )}
                      <span className="font-semibold text-[#0F172A]">
                        {selectedBackend?.label ?? tx('AI 参谋', 'AI Advisor')}
                      </span>
                      {activeModelId && (
                        <span className="rounded bg-white border border-[#DBEAFE] px-1.5 py-0.2 font-mono text-[10.5px] text-[#1D4ED8]">
                          {activeModelId}
                        </span>
                      )}
                    </div>
                    <span className="font-mono text-[11px] text-[#2563EB] tabular-nums">
                      {elapsedSec.toFixed(1)}s
                    </span>
                  </div>

                  <AdvisorThinkingTrace
                    isStreaming
                    reasoning={thinkingDraft}
                    tools={toolSteps}
                    elapsedSec={elapsedSec}
                    mode={activeMode}
                  />

                  {streamDraft ? (
                    <AdvisorMarkdown content={streamDraft} onCopied={onNotice} />
                  ) : (
                    <div className="text-[12px] text-[#64748B]">
                      {activeMode === 'cli'
                        ? tx('正在只读沙箱执行分析并等待回答输出…', 'Running read-only sandbox analysis...')
                        : tx('正在生成回答…', 'Generating answer...')}
                    </div>
                  )}
                </div>
              )}

              <div ref={feedEndRef} />
            </div>

            {/* Multi-Line Auto-Resizing Composer with Cursor/Claude Bottom Pill Toolbar */}
            <form
              noValidate
              onSubmit={handleSubmit}
              className="shrink-0 border-t border-[#E3E8F0] bg-[#FAFBFD] p-3 space-y-2"
            >
              {showStackBanner && (
                <div className="panel-enter flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[#FDE68A] bg-[#FFFBEB] px-3 py-1.5 text-[12px]">
                  <div className="flex items-center gap-1.5 text-[#92400E] min-w-0">
                    <ShieldAlert className="h-3.5 w-3.5 shrink-0 text-[#D97706]" />
                    <span className="font-medium truncate">
                      {tx('检测到报错栈 · 建议先自动脱敏再提问', 'Stack trace detected · sanitize before sending')}
                    </span>
                  </div>
                  <div className="flex items-center gap-1.5 shrink-0">
                    <Button
                      size="xs"
                      variant="primary"
                      loading={sanitizingStack}
                      onClick={() => void handleSanitizeAndAsk()}
                    >
                      {tx('脱敏提问', 'Sanitize')}
                    </Button>
                    <button
                      type="button"
                      aria-label={tx('忽略', 'Dismiss')}
                      onClick={() => setDismissedStackBanner(true)}
                      className="rounded p-1 text-[#92400E] hover:bg-[#FEF3C7]"
                    >
                      <X className="h-3.5 w-3.5" />
                    </button>
                  </div>
                </div>
              )}

              <div
                className={fieldClass(
                  'composer',
                  'rounded-xl border border-[#CBD5E1] bg-white transition-[border-color,box-shadow] duration-150 focus-within:border-[#2563EB] focus-within:ring-2 focus-within:ring-[#2563EB]/12',
                )}
              >
                <textarea
                  ref={textareaRef}
                  rows={2}
                  value={inputText}
                  onChange={(e) => {
                    setInputText(e.target.value);
                    clearError('composer');
                    if (dismissedStackBanner && !looksLikeErrorStack(e.target.value)) {
                      setDismissedStackBanner(false);
                    }
                  }}
                  onKeyDown={handleTextareaKeyDown}
                  placeholder={tx(
                    '向只读参谋提问（Enter 发送 · Shift+Enter 换行，支持粘贴报错栈自动脱敏）…',
                    'Ask the read-only advisor (Enter to send, Shift+Enter for newline)...',
                  )}
                  className="block w-full resize-none border-0 bg-transparent px-3.5 pt-2.5 pb-1.5 text-[13px] leading-relaxed text-[#0F172A] placeholder:text-[#94A3B8] focus:outline-none max-h-[150px] overflow-y-auto"
                />

                {/* Bottom Pill Toolbar + Send/Stop */}
                <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[#EEF2F7] px-2.5 py-2">
                  <AdvisorModelToolbar
                    backends={backends}
                    mode={activeMode}
                    backendId={activeBackendId}
                    modelId={activeModelId}
                    reasoningEffort={activeEffort}
                    budgetMode={budgetMode}
                    estimatedTokens={estimatedTokens}
                    pinnedModels={prefs.pinnedModels}
                    testingConn={testingConn}
                    onChangeMode={handleModeChange}
                    onSelectBackend={handleSelectBackend}
                    onSelectModel={(m) => updatePrefs({ modelId: m })}
                    onTogglePinModel={handleTogglePinModel}
                    onChangeReasoningEffort={(effort) => updatePrefs({ reasoningEffort: effort })}
                    onChangeBudgetMode={(bm) => {
                      setIgnoredCacheFp(null);
                      updatePrefs({ budgetMode: bm });
                    }}
                    onTestBackend={() => void handleTestBackend()}
                    onRemoveBackend={(id) => void handleRemoveBackend(id)}
                    onOpenConfig={() => setShowConfigPanel(true)}
                  />

                  <div className="flex items-center gap-1.5 shrink-0 ml-auto">
                    {isStreaming ? (
                      <Button
                        size="xs"
                        variant="danger"
                        leadingIcon={<Square className="h-3.5 w-3.5" />}
                        onClick={() => void handleAbortStream()}
                      >
                        {tx('中止', 'Stop')}
                      </Button>
                    ) : (
                      <Button
                        type="submit"
                        size="xs"
                        variant="primary"
                        leadingIcon={<Send className="h-3.5 w-3.5" />}
                      >
                        {tx('发送', 'Send')}
                      </Button>
                    )}
                  </div>
                </div>
              </div>
            </form>
          </section>
        </div>
      )}

      {subTab === 'pipeline' && (
        <PipelinePanel
          projects={projects}
          selectedProject={selectedProject}
          backends={backends}
          onNotice={onNotice}
        />
      )}

      {subTab !== 'chat' && subTab !== 'pipeline' && loadingSubTab ? (
        <ViewSkeleton
          variant="advisor"
          label={tx('正在加载参谋子面板…', 'Loading advisor panel...')}
        />
      ) : (
        <>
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
        </>
      )}
    </div>
  );
}
