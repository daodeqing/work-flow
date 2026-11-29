import { useState, type FormEvent } from 'react';
import {
  Activity,
  Copy,
  Download,
  ExternalLink,
  Flame,
  Lightbulb,
  Route,
  Search,
  ShieldCheck,
  Terminal,
} from 'lucide-react';
import { advisorApi } from '../../api/advisor';
import { openExternalUrl } from '../../api/client';
import { intelligenceApi } from '../../api/intelligence';
import { ClientSourceBadge } from '../../components/StatusBadge';
import { Button } from '../../components/ui/Button';
import { useI18n } from '../../i18n';
import type {
  DevPortItemDto,
  ErrorTriageResponseDto,
  FrictionReportDto,
  IdeaRadarResponseDto,
  ProjectDto,
  SecretScanResponseDto,
  SessionResumeGroupDto,
  SessionSnippetHitDto,
  TaskRouteRecommendationDto,
  WeeklyRetroDto,
} from '../../types/api';

interface ToolsRetroPanelProps {
  projects: ProjectDto[];
  retro: WeeklyRetroDto | null;
  retroDays: 7 | 30;
  onChangeRetroDays: (d: 7 | 30) => void;
  friction: FrictionReportDto | null;
  ideaRadar: IdeaRadarResponseDto | null;
  resumeGroups: SessionResumeGroupDto[];
  onRefresh: () => void;
  onNotice: (msg: string) => void;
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
  onNotice,
}: ToolsRetroPanelProps) {
  const { tx } = useI18n();

  // On-demand Dev Ports (0 background polling!)
  const [ports, setPorts] = useState<DevPortItemDto[] | null>(null);
  const [portsBusy, setPortsBusy] = useState(false);

  // Snippets search
  const [snippetQ, setSnippetQ] = useState('');
  const [snippets, setSnippets] = useState<SessionSnippetHitDto[]>([]);
  const [snippetsBusy, setSnippetsBusy] = useState(false);

  // Task router
  const [taskInput, setTaskInput] = useState('');
  const [routeResult, setRouteResult] = useState<TaskRouteRecommendationDto | null>(null);

  // Error triage
  const [errorInput, setErrorInput] = useState('');
  const [triageResult, setTriageResult] = useState<ErrorTriageResponseDto | null>(null);

  // Secret scan
  const [scanProjectId, setScanProjectId] = useState(projects[0]?.id ?? '');
  const [scanResult, setScanResult] = useState<SecretScanResponseDto | null>(null);
  const [scanBusy, setScanBusy] = useState(false);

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

  const handleSearchSnippets = async (e: FormEvent) => {
    e.preventDefault();
    setSnippetsBusy(true);
    try {
      const hits = await intelligenceApi.searchSnippets({ q: snippetQ.trim(), limit: 15 });
      setSnippets(hits);
    } finally {
      setSnippetsBusy(false);
    }
  };

  const handleTaskRoute = async (e: FormEvent) => {
    e.preventDefault();
    if (!taskInput.trim()) return;
    const rec = await intelligenceApi.recommendTaskRoute({
      task_description: taskInput.trim(),
      project_id: scanProjectId || null,
    });
    setRouteResult(rec);
  };

  const handleErrorTriage = async (e: FormEvent) => {
    e.preventDefault();
    if (!errorInput.trim()) return;
    const res = await intelligenceApi.triageError({
      error_text: errorInput.trim(),
      project_id: scanProjectId || null,
    });
    setTriageResult(res);
  };

  const handleSecretScan = async () => {
    if (!scanProjectId) return;
    setScanBusy(true);
    try {
      const res = await intelligenceApi.secretScanProject(scanProjectId);
      setScanResult(res);
    } finally {
      setScanBusy(false);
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

  return (
    <div className="space-y-4">
      {/* 1. Weekly/Monthly Engineering Retro + On-Demand Dev Ports */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h2 className="text-[14px] font-semibold text-[#0F172A]">
              {tx('工程复盘', 'Engineering Retro')} ({retroDays}d)
            </h2>
            <div className="flex items-center gap-1">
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
                      void navigator.clipboard
                        ?.writeText(retro.markdown_export)
                        .then(() => onNotice(tx('已复制复盘稿', 'Copied retro Markdown')))
                    }
                  >
                    {tx('复制', 'Copy')}
                  </Button>
                  <Button
                    size="xs"
                    variant="ghost"
                    leadingIcon={<Download className="h-3 w-3" />}
                    onClick={handleDownloadRetroMd}
                  >
                    .md
                  </Button>
                </>
              )}
            </div>
          </div>
          {retro && (
            <div className="space-y-2">
              <div className="flex flex-wrap gap-3 text-[12px] text-[#475569] tabular-nums">
                <span>{retro.total_sessions} {tx('会话', 'sessions')}</span>
                <span>{retro.merged_prs} PR</span>
                <span>{retro.releases_count} Release</span>
                <span>{retro.completed_milestones} {tx('里程碑', 'milestones')}</span>
              </div>
              <pre className="max-h-44 overflow-auto rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-2.5 text-[11.5px] whitespace-pre-wrap text-[#334155]">
                {retro.markdown_export}
              </pre>
            </div>
          )}
        </section>

        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
          <div className="flex items-center justify-between gap-2">
            <div>
              <h2 className="text-[14px] font-semibold text-[#0F172A]">
                {tx('本机开发端口快览', 'Dev Ports Quick View')}
              </h2>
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
            <div className="text-[12px] text-[#64748B]">{tx('未检测到常见开发端口', 'No dev ports active')}</div>
          ) : (
            <div className="space-y-1.5 max-h-48 overflow-y-auto">
              {ports.map((pt) => (
                <div
                  key={`${pt.port}-${pt.pid}`}
                  className="flex items-center justify-between gap-2 rounded-lg border border-[#E3E8F0] bg-[#FAFBFD] px-2.5 py-1.5 text-[12px]"
                >
                  <div className="min-w-0">
                    <span className="font-mono font-semibold text-[#2563EB]">:{pt.port}</span>
                    <span className="ml-2 font-medium text-[#0F172A]">{pt.process_name}</span>
                    {pt.project_name && (
                      <span className="ml-2 rounded bg-[#ECFDF5] px-1.5 py-0.5 text-[10.5px] font-medium text-[#047857]">
                        {pt.project_name}
                      </span>
                    )}
                    <span className="ml-2 text-[11px] text-[#64748B] tabular-nums">PID {pt.pid}</span>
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
      </div>

      {/* 2. Native Session Resume Grouped by Project x Git Branch */}
      <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
        <div className="flex items-center justify-between gap-2">
          <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
            {tx('原生会话一键续接（项目 × 分支）', 'Session Resume (Project × Branch)')}
          </h3>
          <span className="text-[12px] text-[#64748B]">{resumeGroups.length} {tx('分组', 'groups')}</span>
        </div>
        <div className="grid grid-cols-1 gap-2.5 md:grid-cols-2">
          {resumeGroups.slice(0, 6).map((grp, i) => (
            <div key={i} className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-3 space-y-2">
              <div className="flex items-center justify-between gap-2 text-[12px] font-semibold text-[#0F172A]">
                <span className="truncate">{grp.project_name}</span>
                {grp.git_branch && (
                  <span className="rounded bg-white px-2 py-0.5 font-mono text-[11px] text-[#2563EB] border border-[#E3E8F0]">
                    {grp.git_branch}
                  </span>
                )}
              </div>
              <div className="space-y-1.5">
                {grp.sessions.slice(0, 3).map((sess) => (
                  <div
                    key={sess.id}
                    className="flex items-center justify-between gap-2 rounded-lg border border-[#E3E8F0] bg-white px-2.5 py-1.5 text-[11.5px]"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-1.5">
                        <ClientSourceBadge source={sess.client} compact />
                        <span className="font-medium text-[#0F172A] truncate">{sess.title}</span>
                      </div>
                      {sess.primary_model && (
                        <div className="text-[10.5px] font-mono text-[#64748B] truncate">
                          {sess.primary_model}
                        </div>
                      )}
                    </div>
                    <div className="flex items-center gap-1 shrink-0">
                      <Button
                        size="xs"
                        variant={sess.feedback?.outcome === 'smooth' ? 'primary' : 'ghost'}
                        onClick={() =>
                          void intelligenceApi
                            .upsertSessionFeedback(sess.id, { outcome: 'smooth' })
                            .then(onRefresh)
                        }
                      >
                        👍
                      </Button>
                      {sess.resume_command && (
                        <>
                          <Button
                            size="xs"
                            variant="secondary"
                            onClick={() =>
                              void navigator.clipboard
                                ?.writeText(sess.resume_command ?? '')
                                .then(() => onNotice(tx('已复制续接命令', 'Copied resume cmd')))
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
                                    onNotice(err instanceof Error ? err.message : 'Launch failed'),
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
                ))}
              </div>
            </div>
          ))}
        </div>
      </section>

      {/* 3. Friction Distiller & Idea Radar */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5">
          <div className="flex items-center gap-1.5 text-[13.5px] font-semibold text-[#0F172A]">
            <Flame className="h-4 w-4 text-[#D97706]" />
            <span>{tx('高频摩擦句蒸馏', 'Prompt Friction Distiller')}</span>
          </div>
          {!friction || friction.patterns.length === 0 ? (
            <div className="text-[12px] text-[#64748B]">
              {tx('未发现重复纠偏模式。', 'No repeated friction patterns detected.')}
            </div>
          ) : (
            <div className="space-y-2">
              {friction.patterns.slice(0, 4).map((p) => (
                <div key={p.id} className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-2.5 text-[12px] space-y-1">
                  <div className="flex items-center justify-between gap-2">
                    <span className="font-semibold text-[#0F172A]">{p.pattern_summary}</span>
                    <span className="tabular-nums text-[11px] text-[#B45309]">{p.occurrences}x</span>
                  </div>
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[11.5px] text-[#475569] truncate">{p.draft_rule}</span>
                    <Button
                      size="xs"
                      variant="ghost"
                      onClick={() =>
                        void navigator.clipboard
                          ?.writeText(p.draft_rule)
                          .then(() => onNotice(tx('已复制规则草稿', 'Copied draft rule')))
                      }
                    >
                      {tx('复制规则', 'Copy')}
                    </Button>
                  </div>
                </div>
              ))}
            </div>
          )}
        </section>

        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5">
          <div className="flex items-center gap-1.5 text-[13.5px] font-semibold text-[#0F172A]">
            <Lightbulb className="h-4 w-4 text-[#7C3AED]" />
            <span>{tx('灵感落地雷达', 'Idea-to-Project Radar')}</span>
          </div>
          {!ideaRadar || ideaRadar.matches.length === 0 ? (
            <div className="text-[12px] text-[#64748B]">{tx('收件箱暂无待匹配灵感', 'No inbox ideas to match')}</div>
          ) : (
            <div className="space-y-1.5">
              {ideaRadar.matches.slice(0, 4).map((m) => (
                <div
                  key={m.idea_id}
                  className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] px-3 py-2 text-[12px] space-y-0.5"
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="font-semibold text-[#0F172A] truncate">{m.idea_title}</span>
                    <span className="shrink-0 rounded bg-[#F5F3FF] px-1.5 py-0.5 text-[10.5px] font-medium text-[#6D28D9]">
                      {m.recommended_project_name || m.action_hint}
                    </span>
                  </div>
                  <div className="text-[11px] text-[#64748B] truncate">{m.rationale}</div>
                </div>
              ))}
            </div>
          )}
        </section>
      </div>

      {/* 4. Task Router, Snippet Vault, Error Triage & Secret Scan */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5">
          <div className="flex items-center gap-1.5 text-[13.5px] font-semibold text-[#0F172A]">
            <Route className="h-4 w-4 text-[#2563EB]" />
            <span>{tx('任务路由器', 'Task Router')}</span>
          </div>
          <form onSubmit={(e) => void handleTaskRoute(e)} className="flex items-center gap-2">
            <input
              type="text"
              value={taskInput}
              onChange={(e) => setTaskInput(e.target.value)}
              placeholder={tx('描述要做的任务，推荐端/模型/Skill…', 'Describe task to route...')}
              className="min-w-0 flex-1 rounded-lg border border-[#D6DCE6] px-2.5 py-1 text-[12px]"
            />
            <Button type="submit" size="xs" variant="primary">
              {tx('路由', 'Route')}
            </Button>
          </form>
          {routeResult && (
            <div className="rounded-xl border border-[#DBEAFE] bg-[#F8FAFF] p-2.5 text-[12px] space-y-1">
              <div className="font-semibold text-[#0F172A]">
                {routeResult.recommended_client} · {routeResult.recommended_model}
              </div>
              <div className="text-[#475569]">{routeResult.rationale[0]}</div>
              <Button
                size="xs"
                variant="subtle"
                onClick={() =>
                  void navigator.clipboard
                    ?.writeText(routeResult.opening_prompt)
                    .then(() => onNotice(tx('已复制开场 Prompt', 'Copied opening prompt')))
                }
              >
                {tx('复制开场白', 'Copy Prompt')}
              </Button>
            </div>
          )}

          <div className="pt-2 border-t border-[#EEF2F7] space-y-2">
            <div className="flex items-center justify-between gap-2">
              <span className="inline-flex items-center gap-1 text-[13px] font-semibold text-[#0F172A]">
                <ShieldCheck className="h-4 w-4 text-[#059669]" />
                {tx('发版前本地密钥体检', 'Secret Hygiene Scan')}
              </span>
              <div className="flex items-center gap-1.5">
                <select
                  value={scanProjectId}
                  onChange={(e) => setScanProjectId(e.target.value)}
                  className="max-w-[140px] rounded border border-[#D6DCE6] bg-white px-2 py-1 text-[11.5px]"
                >
                  {projects.map((p) => (
                    <option key={p.id} value={p.id}>{p.name}</option>
                  ))}
                </select>
                <Button size="xs" variant="secondary" loading={scanBusy} onClick={() => void handleSecretScan()}>
                  {tx('体检', 'Scan')}
                </Button>
              </div>
            </div>
            {scanResult && (
              <div className="text-[12px] text-[#334155]">
                {scanResult.passed
                  ? tx(`通过（扫描 ${scanResult.scanned_files} 个文件，0 隐患）`, `Clean (${scanResult.scanned_files} files)`)
                  : tx(`发现 ${scanResult.findings.length} 处疑似敏感片段`, `${scanResult.findings.length} findings`)}
              </div>
            )}
          </div>
        </section>

        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5">
          <div className="flex items-center gap-1.5 text-[13.5px] font-semibold text-[#0F172A]">
            <Search className="h-4 w-4 text-[#0891B2]" />
            <span>{tx('片段金库 & 报错分诊', 'Snippet Vault & Error Triage')}</span>
          </div>
          <form onSubmit={(e) => void handleSearchSnippets(e)} className="flex items-center gap-2">
            <input
              type="text"
              value={snippetQ}
              onChange={(e) => setSnippetQ(e.target.value)}
              placeholder={tx('搜索历史会话代码块 / 命令…', 'Search code snippets...')}
              className="min-w-0 flex-1 rounded-lg border border-[#D6DCE6] px-2.5 py-1 text-[12px]"
            />
            <Button type="submit" size="xs" variant="secondary" loading={snippetsBusy}>
              {tx('搜片段', 'Search')}
            </Button>
          </form>
          {snippets.length > 0 && (
            <div className="max-h-28 overflow-y-auto space-y-1">
              {snippets.slice(0, 5).map((hit) => (
                <div key={hit.id} className="flex items-center justify-between gap-2 rounded bg-[#FAFBFD] px-2 py-1 text-[11px] font-mono">
                  <span className="truncate">{hit.language}: {hit.content}</span>
                  <Button
                    size="xs"
                    variant="ghost"
                    onClick={() =>
                      void navigator.clipboard
                        ?.writeText(hit.content)
                        .then(() => onNotice(tx('已复制代码', 'Copied snippet')))
                    }
                  >
                    <Copy className="h-3 w-3" />
                  </Button>
                </div>
              ))}
            </div>
          )}

          <form onSubmit={(e) => void handleErrorTriage(e)} className="flex items-center gap-2 pt-1">
            <input
              type="text"
              value={errorInput}
              onChange={(e) => setErrorInput(e.target.value)}
              placeholder={tx('粘贴报错栈：先查本地历史再生成脱敏求助包…', 'Paste error for triage...')}
              className="min-w-0 flex-1 rounded-lg border border-[#D6DCE6] px-2.5 py-1 text-[12px]"
            />
            <Button type="submit" size="xs" variant="primary">
              {tx('分诊', 'Triage')}
            </Button>
          </form>
          {triageResult && (
            <div className="rounded-lg border border-[#E3E8F0] bg-[#FAFBFD] p-2 text-[11.5px] space-y-1">
              <div>
                {tx(`命中 ${triageResult.local_matches.length} 条本地同类记录`, `${triageResult.local_matches.length} local matches`)}
              </div>
              <Button
                size="xs"
                variant="subtle"
                onClick={() =>
                  void navigator.clipboard
                    ?.writeText(triageResult.suggested_ai_prompt)
                    .then(() => onNotice(tx('已复制脱敏求助词', 'Copied sanitized prompt')))
                }
              >
                {tx('复制脱敏包', 'Copy Sanitized')}
              </Button>
            </div>
          )}
        </section>
      </div>
    </div>
  );
}
