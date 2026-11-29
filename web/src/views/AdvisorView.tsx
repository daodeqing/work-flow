import { useCallback, useEffect, useState, type FormEvent } from 'react';
import {
  Bot,
  FilePlus2,
  Pin,
  RefreshCw,
  Send,
  Sparkles,
  Square,
  Trash2,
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
  ProjectDto,
  SessionResumeGroupDto,
  SkillAuditOverviewDto,
  WeeklyRetroDto,
  WorkModeProfileDto,
  WorkflowHabitsDto,
} from '../types/api';
import { HabitsPanel } from './advisor/HabitsPanel';
import { InstructionsAuditPanel } from './advisor/InstructionsAuditPanel';
import { SkillAuditPanel } from './advisor/SkillAuditPanel';
import { ToolsRetroPanel } from './advisor/ToolsRetroPanel';

type AdvisorSubTab = 'chat' | 'habits' | 'skills' | 'instructions' | 'tools';

interface AdvisorViewProps {
  projects: ProjectDto[];
  selectedProject: ProjectDto | null;
  onNotice: (msg: string) => void;
}

export function AdvisorView({
  projects,
  selectedProject,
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
  const [inputText, setInputText] = useState('');
  const [streamDraft, setStreamDraft] = useState('');
  const [streamingId, setStreamingId] = useState<string | null>(null);
  const [testingConn, setTestingConn] = useState(false);

  // Lazy-loaded subtab datasets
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
    void intelligenceApi.listAdvisorMessages(activeConvId).then(setMessages).catch(() => undefined);
  }, [activeConvId]);

  const loadSubTabData = useCallback(
    async (tab: AdvisorSubTab) => {
      if (tab === 'chat') return;
      setLoadingSubTab(true);
      try {
        if (tab === 'habits') {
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
      } finally {
        setLoadingSubTab(false);
      }
    },
    [retroDays],
  );

  useEffect(() => {
    void loadSubTabData(subTab);
  }, [loadSubTabData, subTab]);

  const handleImportFile = async () => {
    try {
      let path = manualFilePath.trim();
      if (!path && advisorApi.isSupported()) {
        path = (await advisorApi.pickClientConfigFile()) ?? '';
      }
      if (!path) {
        setShowImportPath(true);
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

  const runAdvisorPrompt = async (prompt: string) => {
    const clean = prompt.trim();
    if (!clean) return;
    setInputText('');

    let convId = activeConvId;
    if (!convId) {
      const created = await intelligenceApi.createAdvisorConversation({
        title: clean.slice(0, 36),
        context_kind: scenario,
        context_target_id: targetId || null,
        backend_id: backendId || null,
        model_id: modelId || null,
      });
      convId = created.id;
      setActiveConvId(convId);
      setConversations((prev) => [created, ...prev]);
    }

    const userMsg = await intelligenceApi.appendAdvisorMessage(convId, {
      role: 'user',
      content: clean,
    });
    setMessages((prev) => [...prev, userMsg]);

    if (!advisorApi.isSupported() || !backendId || !modelId) {
      onNotice(tx('浏览器模式仅构建只读上下文，AI 回答请在桌面端触发', 'AI streaming runs in Desktop shell'));
      return;
    }

    const freshCtx = await intelligenceApi.buildAdvisorContext({
      scenario,
      target_id: targetId || null,
      budget_mode: budgetMode,
      extra_query: clean,
    });
    setBundle(freshCtx);

    let buf = '';
    setStreamDraft('');
    const historyMsgs = [...messages, userMsg].slice(-8).map((m) => ({
      role: m.role,
      content: m.content,
    }));

    const session = await advisorApi.streamChat(
      {
        backendId,
        modelId,
        systemPrompt: `${freshCtx.system_prompt}\n\n${freshCtx.context_markdown}`,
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
          if (buf.trim() && convId) {
            const assistantMsg = await intelligenceApi.appendAdvisorMessage(convId, {
              role: 'assistant',
              content: buf,
            });
            setMessages((prev) => [...prev, assistantMsg]);
            const rep = await intelligenceApi.createAdvisorReport({
              report_kind: scenario,
              target_id: targetId || null,
              title: clean.slice(0, 48),
              backend_label: backends.find((b) => b.id === backendId)?.label ?? backendId,
              model_id: modelId,
              prompt_fingerprint: freshCtx.prompt_fingerprint,
              estimated_input_tokens: freshCtx.estimated_input_tokens,
              content_markdown: buf,
            });
            setReports((prev) => [rep, ...prev]);
          }
        } else if (ev.kind === 'error') {
          setStreamingId(null);
          session.dispose();
          onNotice(ev.text || tx('参谋回答中断', 'Advisor error'));
        }
      },
    );
    setStreamingId(session.streamId);
  };

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    void runAdvisorPrompt(inputText);
  };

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
        <div className="grid grid-cols-1 gap-4 lg:grid-cols-[260px_minmax(0,1fr)]">
          {/* Sidebar: Scenario, Backends & History */}
          <aside className="surface-card rounded-2xl border border-[#E3E8F0] p-3.5 space-y-3">
            <div className="space-y-1.5">
              <div className="text-[11.5px] font-semibold text-[#64748B]">
                {tx('参谋场景 & 预算', 'Scenario & Budget')}
              </div>
              <select
                value={scenario}
                onChange={(e) => setScenario(e.target.value as AdvisorScenario)}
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
                  value={targetId}
                  onChange={(e) => setTargetId(e.target.value)}
                  className="w-full rounded-lg border border-[#D6DCE6] bg-white px-2.5 py-1 text-[12px]"
                >
                  <option value="">{tx('选择项目…', 'Select project...')}</option>
                  {projects.map((p) => (
                    <option key={p.id} value={p.id}>{p.name}</option>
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
                      <option key={b.id} value={b.id}>{b.label}</option>
                    ))}
                  </select>
                  <select
                    value={modelId}
                    onChange={(e) => setModelId(e.target.value)}
                    className="w-full rounded-lg border border-[#D6DCE6] bg-white px-2 py-1 text-[12px]"
                  >
                    {(backends.find((b) => b.id === backendId)?.models ?? [modelId]).map((m) => (
                      <option key={m} value={m}>{m}</option>
                    ))}
                  </select>
                  <div className="flex items-center gap-1.5">
                    <Button size="xs" variant="secondary" loading={testingConn} onClick={() => void handleTestBackend()}>
                      {tx('测试', 'Test')}
                    </Button>
                    {backends.find((b) => b.id === backendId)?.removable && (
                      <Button
                        size="xs"
                        variant="ghost"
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
                  {tx('当前为浏览器调试环境，仅支持只读上下文构建。', 'Browser preview: context preview mode.')}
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
                <div className="space-y-1 max-h-40 overflow-y-auto">
                  {conversations.slice(0, 6).map((c) => (
                    <button
                      key={c.id}
                      type="button"
                      onClick={() => setActiveConvId(c.id)}
                      className={`w-full rounded-lg px-2 py-1 text-left text-[11.5px] truncate ${
                        activeConvId === c.id
                          ? 'bg-[#EFF6FF] font-semibold text-[#1D4ED8]'
                          : 'text-[#475569] hover:bg-[#F1F5F9]'
                      }`}
                    >
                      {c.title}
                    </button>
                  ))}
                </div>
              </div>
            )}
          </aside>

          {/* Main Conversation + Golden Opening + Evidence Capsules */}
          <section className="surface-card flex flex-col rounded-2xl border border-[#E3E8F0] p-4 space-y-3 min-h-[480px]">
            <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[#EEF2F7] pb-3">
              <div className="flex items-center gap-2">
                <Bot className="h-4 w-4 text-[#2563EB]" />
                <span className="text-[13.5px] font-semibold text-[#0F172A]">
                  {tx('黄金开场诊断 & 对话工作台', 'Golden Prompt & Advisor Desk')}
                </span>
                {bundle && (
                  <span className="rounded bg-[#F1F5F9] px-2 py-0.5 font-mono text-[11px] text-[#475569]">
                    ~{bundle.estimated_input_tokens} tok
                  </span>
                )}
              </div>
              <div className="flex items-center gap-1.5">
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
                  variant="ghost"
                  leadingIcon={<RefreshCw className="h-3.5 w-3.5" />}
                  onClick={() => void loadContextAndChat()}
                >
                  {tx('重算上下文', 'Refresh')}
                </Button>
              </div>
            </div>

            {bundle && <EvidenceCapsules capsules={bundle.evidence_capsules} />}

            <div className="flex-1 overflow-y-auto space-y-2.5 pr-1">
              {messages.length === 0 && !streamDraft && (
                <div className="rounded-xl border border-dashed border-[#CBD5E1] bg-[#FAFBFD] p-4 text-[12.5px] text-[#475569] space-y-2">
                  <div className="font-semibold text-[#0F172A]">
                    {tx('点击上方「本周诊断」或下方快捷提问开始', 'Click Weekly Brief or ask a question below')}
                  </div>
                  <div className="flex flex-wrap gap-1.5">
                    {[
                      tx('哪个项目最该先收尾？', 'Which project to finish first?'),
                      tx('有哪些吃灰 Skill 可清理？', 'Which idle skills to prune?'),
                      tx('四端规则有何漂移？', 'Any rule drift across clients?'),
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
                  className={`rounded-xl p-3 text-[12.5px] ${
                    m.role === 'user'
                      ? 'ml-8 border border-[#DBEAFE] bg-[#EFF6FF] text-[#0F172A]'
                      : 'mr-4 border border-[#E3E8F0] bg-[#FAFBFD] text-[#0F172A]'
                  }`}
                >
                  <div className="prose prose-sm max-w-none leading-relaxed">
                    <Markdown>{m.content}</Markdown>
                  </div>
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

            {reports.length > 0 && (
              <div className="flex flex-wrap items-center gap-1.5 border-t border-[#EEF2F7] pt-2 text-[11.5px]">
                <Pin className="h-3 w-3 text-[#2563EB]" />
                <span className="text-[#64748B]">{tx('最近报告:', 'Reports:')}</span>
                {reports.slice(0, 3).map((r) => (
                  <button
                    key={r.id}
                    type="button"
                    onClick={() =>
                      void navigator.clipboard
                        ?.writeText(r.content_markdown)
                        .then(() => onNotice(tx('已复制报告正文', 'Copied report')))
                    }
                    className="rounded border border-[#E3E8F0] bg-[#FAFBFD] px-2 py-0.5 text-[#334155] hover:border-[#2563EB] truncate max-w-[160px]"
                  >
                    {r.title}
                  </button>
                ))}
              </div>
            )}

            <form onSubmit={handleSubmit} className="flex items-center gap-2 border-t border-[#EEF2F7] pt-3">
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
                  onClick={() => void advisorApi.abortStream(streamingId).then(() => setStreamingId(null))}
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
          onRefresh={() => void loadSubTabData('tools')}
          onNotice={onNotice}
        />
      )}
    </div>
  );
}
