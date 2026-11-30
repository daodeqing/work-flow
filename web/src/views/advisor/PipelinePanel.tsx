import { useCallback, useEffect, useMemo, useState, type FormEvent } from 'react';
import {
  AlertTriangle,
  Cloud,
  GitBranch,
  Layers,
  Plus,
  RefreshCw,
  ShieldCheck,
  Trash2,
} from 'lucide-react';
import { toast } from 'sonner';
import { pipelineApi } from '../../api/pipeline';
import { remoteServersApi } from '../../api/remoteServers';
import { Button } from '../../components/ui/Button';
import { ViewSkeleton } from '../../components/ui/Skeleton';
import { useFieldShake } from '../../hooks/useFieldShake';
import { useI18n } from '../../i18n';
import type {
  AdvisorBackendDto,
  GitHubActionsRunItemDto,
  PipelineRoleProfileDto,
  PipelineRunDetailDto,
  PipelineRunDto,
  PipelineSliceScopeKind,
  PipelineTier,
  ProjectDto,
} from '../../types/api';
import { PipelineRoleMatrix } from './PipelineRoleMatrix';
import { PipelineSliceDrawer } from './PipelineSliceDrawer';
import { PipelineTriageBoard } from './PipelineTriageBoard';

interface PipelinePanelProps {
  projects: ProjectDto[];
  selectedProject: ProjectDto | null;
  backends: AdvisorBackendDto[];
  onNotice: (msg: string) => void;
}

type StudioSubView = 'slices' | 'roles' | 'triage';

export function PipelinePanel({
  projects,
  selectedProject,
  backends,
  onNotice,
}: PipelinePanelProps) {
  const { tx } = useI18n();
  const [projectId, setProjectId] = useState<string>(
    selectedProject?.id || projects[0]?.id || '',
  );
  const [runs, setRuns] = useState<PipelineRunDto[]>([]);
  const [activeRunId, setActiveRunId] = useState<string | null>(null);
  const [detail, setDetail] = useState<PipelineRunDetailDto | null>(null);
  const [roles, setRoles] = useState<PipelineRoleProfileDto[]>([]);
  const [selectedSliceId, setSelectedSliceId] = useState<string | null>(null);
  const [subView, setSubView] = useState<StudioSubView>('slices');
  const [loading, setLoading] = useState(false);

  // Create Run modal/inline state
  const [showNewRun, setShowNewRun] = useState(false);
  const [runTitle, setRunTitle] = useState('');
  const [runTier, setRunTier] = useState<PipelineTier>('standard');
  const [runBranch, setRunBranch] = useState('main');
  const [runCadence, setRunCadence] = useState('4');
  const [runPlanDoc, setRunPlanDoc] = useState('docs/PIPELINE_PLAN.md');

  // Create Slice inline form
  const [showNewSlice, setShowNewSlice] = useState(false);
  const [sliceTitle, setSliceTitle] = useState('');
  const [sliceScope, setSliceScope] = useState<PipelineSliceScopeKind>('fullstack');
  const [sliceGlobs, setSliceGlobs] = useState('');
  const [sliceContract, setSliceContract] = useState('');

  // Optional on-demand Cloud Build Actions badge (zero idle polling)
  const [latestCiRun, setLatestCiRun] = useState<GitHubActionsRunItemDto | null>(null);
  const [loadingCi, setLoadingCi] = useState(false);

  const { fieldClass, triggerError, clearError } = useFieldShake<'runTitle' | 'sliceTitle'>();

  useEffect(() => {
    if (selectedProject?.id) {
      setProjectId(selectedProject.id);
    }
  }, [selectedProject?.id]);

  const currentProject = useMemo(
    () => projects.find((p) => p.id === projectId) ?? null,
    [projects, projectId],
  );

  const loadRunsAndRoles = useCallback(async (pickRunId?: string | null) => {
    setLoading(true);
    try {
      const [roleList, runList] = await Promise.all([
        pipelineApi.listRoles(),
        pipelineApi.listRuns(projectId || undefined),
      ]);
      setRoles(roleList);
      setRuns(runList);
      const nextId =
        pickRunId && runList.some((r) => r.id === pickRunId)
          ? pickRunId
          : activeRunId && runList.some((r) => r.id === activeRunId)
            ? activeRunId
            : runList[0]?.id ?? null;
      setActiveRunId(nextId);
      if (nextId) {
        const d = await pipelineApi.getRunDetail(nextId);
        setDetail(d);
      } else {
        setDetail(null);
      }
    } catch (err) {
      onNotice(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, [projectId, activeRunId, onNotice]);

  useEffect(() => {
    void loadRunsAndRoles();
  }, [projectId]); // eslint-disable-line react-hooks/exhaustive-deps

  const refreshActiveRun = useCallback(async () => {
    if (!activeRunId) {
      await loadRunsAndRoles();
      return;
    }
    try {
      const [d, rl] = await Promise.all([
        pipelineApi.getRunDetail(activeRunId),
        pipelineApi.listRoles(),
      ]);
      setDetail(d);
      setRoles(rl);
    } catch (err) {
      onNotice(err instanceof Error ? err.message : String(err));
    }
  }, [activeRunId, loadRunsAndRoles, onNotice]);

  const handleSelectRun = async (id: string) => {
    setActiveRunId(id);
    setSelectedSliceId(null);
    if (!id) {
      setDetail(null);
      return;
    }
    try {
      const d = await pipelineApi.getRunDetail(id);
      setDetail(d);
    } catch (err) {
      onNotice(err instanceof Error ? err.message : String(err));
    }
  };

  const handleCreateRun = async (e: FormEvent) => {
    e.preventDefault();
    if (!projectId) {
      toast.error(tx('请先选择项目。', 'Select a project first.'));
      return;
    }
    if (!runTitle.trim()) {
      const msg = tx('请输入流水线名称', 'Enter a run title');
      triggerError('runTitle', msg);
      toast.error(msg);
      return;
    }
    try {
      const created = await pipelineApi.createRun({
        project_id: projectId,
        title: runTitle.trim(),
        tier: runTier,
        base_branch: runBranch.trim() || 'main',
        audit_cadence: Number(runCadence) || 4,
        plan_doc_path: runPlanDoc.trim() || 'docs/PIPELINE_PLAN.md',
      });
      setRunTitle('');
      clearError('runTitle');
      setShowNewRun(false);
      setActiveRunId(created.run.id);
      setDetail(created);
      await loadRunsAndRoles(created.run.id);
      onNotice(tx('流水线已创建。', 'Pipeline run created.'));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err));
    }
  };

  const handleDeleteRun = async () => {
    if (!detail) return;
    try {
      await pipelineApi.deleteRun(detail.run.id);
      setSelectedSliceId(null);
      setActiveRunId(null);
      await loadRunsAndRoles(null);
      onNotice(tx('流水线已删除。', 'Pipeline run deleted.'));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err));
    }
  };

  const handleCreateSlice = async (e: FormEvent) => {
    e.preventDefault();
    if (!detail) return;
    if (!sliceTitle.trim()) {
      const msg = tx('请输入切片标题', 'Enter a slice title');
      triggerError('sliceTitle', msg);
      toast.error(msg);
      return;
    }
    try {
      const created = await pipelineApi.createSlice(detail.run.id, {
        title: sliceTitle.trim(),
        scope_kind: sliceScope,
        allowed_globs: sliceGlobs
          .split(/[\n,]/)
          .map((s) => s.trim())
          .filter(Boolean),
        contract_markdown: sliceContract.trim() || undefined,
      });
      setSliceTitle('');
      clearError('sliceTitle');
      setSliceGlobs('');
      setSliceContract('');
      setShowNewSlice(false);
      setSelectedSliceId(created.id);
      await refreshActiveRun();
      onNotice(tx(`已添加切片 S${created.seq}。`, `Added slice S${created.seq}.`));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err));
    }
  };

  const handleRefreshCloudCi = async () => {
    if (!currentProject?.github_repo) {
      onNotice(tx('当前项目未绑定 GitHub 仓库。', 'No GitHub repo configured for project.'));
      return;
    }
    setLoadingCi(true);
    try {
      const items = await remoteServersApi.listActionsRuns(
        currentProject.github_repo,
        detail?.run.base_branch,
        1,
      );
      setLatestCiRun(items[0] ?? null);
    } catch (err) {
      onNotice(err instanceof Error ? err.message : String(err));
    } finally {
      setLoadingCi(false);
    }
  };

  const selectedSlice = useMemo(
    () => detail?.slices.find((s) => s.id === selectedSliceId) ?? null,
    [detail, selectedSliceId],
  );

  return (
    <div className="flex-1 min-h-0 overflow-y-auto space-y-3 pr-0.5 min-w-0">
      {/* Top Control Header */}
      <div className="surface-card rounded-2xl border border-[#E3E8F0] p-3 flex flex-wrap items-center justify-between gap-2.5">
        <div className="flex flex-wrap items-center gap-2 min-w-0">
          <select
            value={projectId}
            onChange={(e) => {
              setProjectId(e.target.value);
              setSelectedSliceId(null);
            }}
            className="rounded-lg border border-[#D8E1EB] bg-white px-2.5 py-1 text-[12px] font-medium text-[#0F172A] max-w-[200px]"
          >
            {projects.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>

          <select
            value={activeRunId ?? ''}
            onChange={(e) => void handleSelectRun(e.target.value)}
            className="rounded-lg border border-[#D8E1EB] bg-white px-2.5 py-1 text-[12px] text-[#0F172A] max-w-[240px]"
          >
            {runs.length === 0 ? (
              <option value="">{tx('暂无流水线', 'No runs yet')}</option>
            ) : (
              runs.map((r) => (
                <option key={r.id} value={r.id}>
                  {r.title} ({r.slices_merged}/{r.slices_total})
                </option>
              ))
            )}
          </select>

          {currentProject?.github_repo && (
            <button
              type="button"
              onClick={() => void handleRefreshCloudCi()}
              disabled={loadingCi}
              className="inline-flex items-center gap-1 rounded-full border border-[#DBEAFE] bg-[#EFF6FF] px-2.5 py-0.5 text-[11px] font-medium text-[#1D4ED8] hover:bg-[#DBEAFE]"
            >
              <Cloud className="h-3 w-3" />
              {latestCiRun
                ? `CI: ${latestCiRun.conclusion || latestCiRun.status}`
                : tx('查云编译', 'Cloud CI')}
            </button>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          {(
            [
              ['slices', tx('切片 DAG', 'Slices')],
              ['roles', tx('角色矩阵', 'Roles')],
              ['triage', tx('周期体检', 'Audit')],
            ] as [StudioSubView, string][]
          ).map(([id, label]) => (
            <Button
              key={id}
              size="xs"
              variant={subView === id ? 'primary' : 'secondary'}
              onClick={() => setSubView(id)}
            >
              {label}
            </Button>
          ))}
          <Button
            size="xs"
            variant="subtle"
            leadingIcon={<Plus className="h-3 w-3" />}
            onClick={() => setShowNewRun((v) => !v)}
          >
            {tx('新建流水线', 'New Run')}
          </Button>
          <Button
            size="xs"
            variant="ghost"
            loading={loading}
            leadingIcon={<RefreshCw className="h-3 w-3" />}
            onClick={() => void refreshActiveRun()}
          >
            {tx('刷新', 'Refresh')}
          </Button>
        </div>
      </div>

      {/* Create Run collapsible form */}
      {showNewRun && (
        <form
          noValidate
          onSubmit={(e) => void handleCreateRun(e)}
          className="surface-card rounded-2xl border border-[#BFDBFE] p-3 grid grid-cols-1 sm:grid-cols-6 gap-2 items-end"
        >
          <label className="sm:col-span-2 block space-y-1">
            <span className="text-[11px] font-medium text-[#475569]">
              {tx('流水线名称', 'Run Title')}
            </span>
            <input
              value={runTitle}
              onChange={(e) => {
                setRunTitle(e.target.value);
                clearError('runTitle');
              }}
              placeholder="Feature Delivery v1"
              className={fieldClass(
                'runTitle',
                'w-full rounded-lg border border-[#D8E1EB] bg-white px-2.5 py-1 text-[12px] focus:outline-none',
              )}
            />
          </label>
          <label className="block space-y-1">
            <span className="text-[11px] font-medium text-[#475569]">Tier</span>
            <select
              value={runTier}
              onChange={(e) => setRunTier(e.target.value as PipelineTier)}
              className="w-full rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 text-[12px]"
            >
              <option value="fast">fast</option>
              <option value="standard">standard</option>
              <option value="flagship">flagship</option>
            </select>
          </label>
          <label className="block space-y-1">
            <span className="text-[11px] font-medium text-[#475569]">
              {tx('主干分支', 'Base Branch')}
            </span>
            <input
              value={runBranch}
              onChange={(e) => setRunBranch(e.target.value)}
              className="w-full rounded-lg border border-[#D8E1EB] px-2.5 py-1 font-mono text-[11.5px]"
            />
          </label>
          <label className="block space-y-1">
            <span className="text-[11px] font-medium text-[#475569]">
              {tx('体检周期', 'Audit N')}
            </span>
            <input
              value={runCadence}
              onChange={(e) => setRunCadence(e.target.value)}
              className="w-full rounded-lg border border-[#D8E1EB] px-2.5 py-1 font-mono text-[11.5px]"
            />
          </label>
          <div className="flex items-center gap-1.5">
            <Button size="xs" variant="primary" type="submit">
              {tx('创建', 'Create')}
            </Button>
            <Button
              size="xs"
              variant="ghost"
              type="button"
              onClick={() => {
                setShowNewRun(false);
                clearError('runTitle');
              }}
            >
              {tx('取消', 'Cancel')}
            </Button>
          </div>
          <label className="sm:col-span-6 block space-y-1">
            <span className="text-[11px] font-medium text-[#475569]">
              {tx('规划树路径', 'Plan Doc Path')}
            </span>
            <input
              value={runPlanDoc}
              onChange={(e) => setRunPlanDoc(e.target.value)}
              className="w-full rounded-lg border border-[#D8E1EB] px-2.5 py-1 font-mono text-[11px]"
            />
          </label>
        </form>
      )}

      {loading ? (
        <ViewSkeleton
          variant="pipeline"
          label={tx('正在加载交付流水线…', 'Loading pipeline...')}
        />
      ) : (
        <>
          {/* Audit Due Banner */}
          {detail?.run.audit_due && subView !== 'triage' && (
            <div className="rounded-2xl border border-[#FDE68A] bg-[#FFFBEB] px-3.5 py-2.5 flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2 text-[12px] text-[#92400E]">
                <AlertTriangle className="h-4 w-4 shrink-0" />
                <span>
                  {tx(
                    `已累计合入 ${detail.run.completed_slices_since_audit} 个切片，建议安排独立只读跨切片冗余体检。`,
                    `${detail.run.completed_slices_since_audit} slices merged since last audit; periodic read-only hygiene review recommended.`,
                  )}
                </span>
              </div>
              <Button size="xs" variant="primary" onClick={() => setSubView('triage')}>
                {tx('前往体检', 'Go Audit')}
              </Button>
            </div>
          )}

          {/* Subview 1: Roles Matrix */}
          {subView === 'roles' && (
            <PipelineRoleMatrix
              roles={roles}
              backends={backends}
              onRolesUpdated={setRoles}
              onNotice={onNotice}
            />
          )}

          {/* Subview 2: Periodic Triage */}
          {subView === 'triage' &&
            (detail ? (
              <PipelineTriageBoard
                detail={detail}
                roles={roles}
                backends={backends}
                onRefresh={() => void refreshActiveRun()}
                onNotice={onNotice}
              />
            ) : (
              <div className="surface-card rounded-2xl border border-[#E3E8F0] p-6 text-center text-[12.5px] text-[#64748B]">
                {tx('请先创建或选择一条流水线以运行周期体检。', 'Select or create a pipeline run first.')}
              </div>
            ))}

          {/* Subview 3: Slice DAG & Inspector */}
          {subView === 'slices' && (
            <div className="space-y-3 min-w-0">
              {!detail ? (
                <div className="surface-card rounded-2xl border border-[#E3E8F0] p-6 text-center space-y-2">
                  <Layers className="h-6 w-6 text-[#94A3B8] mx-auto" />
                  <p className="text-[12.5px] text-[#475569]">
                    {tx(
                      '当前项目尚未创建交付流水线。点击上方「新建流水线」即可按小切片工作流拆解推进。',
                      'No pipeline run for this project yet. Click New Run to start slice-gated delivery.',
                    )}
                  </p>
                </div>
              ) : (
                <>
                  {/* Active Run Meta Strip */}
                  <div className="surface-card rounded-2xl border border-[#E3E8F0] p-3 flex flex-wrap items-center justify-between gap-2">
                    <div className="flex flex-wrap items-center gap-2 text-[11.5px] text-[#475569]">
                      <span className="font-semibold text-[#0F172A]">{detail.run.title}</span>
                      <span className="rounded bg-[#F1F5F9] px-1.5 py-0.5 font-mono text-[10.5px]">
                        {detail.run.base_branch}
                      </span>
                      <span className="rounded bg-[#EFF6FF] px-1.5 py-0.5 text-[#1D4ED8] text-[10.5px]">
                        {detail.run.tier}
                      </span>
                      <span className="font-mono text-[11px] tabular-nums">
                        {detail.run.slices_merged}/{detail.run.slices_total} {tx('已合入', 'merged')}
                      </span>
                    </div>
                    <div className="flex flex-wrap items-center gap-1.5">
                      <Button
                        size="xs"
                        variant="primary"
                        leadingIcon={<Plus className="h-3 w-3" />}
                        onClick={() => setShowNewSlice((v) => !v)}
                      >
                        {tx('新增切片', 'Add Slice')}
                      </Button>
                      <Button
                        size="xs"
                        variant="danger"
                        leadingIcon={<Trash2 className="h-3 w-3" />}
                        onClick={() => void handleDeleteRun()}
                      >
                        {tx('删流水线', 'Delete Run')}
                      </Button>
                    </div>
                  </div>

                  {/* New Slice Form */}
                  {showNewSlice && (
                    <form
                      noValidate
                      onSubmit={(e) => void handleCreateSlice(e)}
                      className="surface-card rounded-2xl border border-[#BFDBFE] p-3 space-y-2"
                    >
                      <div className="grid grid-cols-1 sm:grid-cols-4 gap-2">
                        <input
                          value={sliceTitle}
                          onChange={(e) => {
                            setSliceTitle(e.target.value);
                            clearError('sliceTitle');
                          }}
                          placeholder={tx('切片标题 (例如：设置页 SSH 绑定卡片)', 'Slice title')}
                          className={fieldClass(
                            'sliceTitle',
                            'sm:col-span-2 rounded-lg border border-[#D8E1EB] bg-white px-2.5 py-1 text-[12px] focus:outline-none',
                          )}
                        />
                        <select
                          value={sliceScope}
                          onChange={(e) => setSliceScope(e.target.value as PipelineSliceScopeKind)}
                          className="rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 text-[12px]"
                        >
                          <option value="frontend">frontend</option>
                          <option value="backend">backend</option>
                          <option value="fullstack">fullstack</option>
                          <option value="design_mockup">design_mockup</option>
                          <option value="hygiene">hygiene</option>
                        </select>
                        <input
                          value={sliceGlobs}
                          onChange={(e) => setSliceGlobs(e.target.value)}
                          placeholder="allowed globs (optional)"
                          className="rounded-lg border border-[#D8E1EB] px-2.5 py-1 font-mono text-[11px]"
                        />
                      </div>
                      <div className="flex flex-wrap items-center gap-2">
                        <input
                          value={sliceContract}
                          onChange={(e) => setSliceContract(e.target.value)}
                          placeholder={tx('任务契约要点...', 'Slice contract summary...')}
                          className="flex-1 min-w-[200px] rounded-lg border border-[#D8E1EB] px-2.5 py-1 text-[11.5px]"
                        />
                        <Button size="xs" variant="primary" type="submit">
                          {tx('创建切片', 'Create')}
                        </Button>
                        <Button
                          size="xs"
                          variant="ghost"
                          type="button"
                          onClick={() => {
                            setShowNewSlice(false);
                            clearError('sliceTitle');
                          }}
                        >
                          {tx('取消', 'Cancel')}
                        </Button>
                      </div>
                    </form>
                  )}

                  {/* DAG Slice Lanes */}
                  <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-2.5">
                    {detail.slices.map((s) => {
                      const isActive = s.id === selectedSliceId;
                      return (
                        <button
                          key={s.id}
                          type="button"
                          onClick={() => setSelectedSliceId(isActive ? null : s.id)}
                          className={`text-left rounded-2xl border p-3 transition-colors space-y-2 min-w-0 ${
                            isActive
                              ? 'border-[#2563EB] bg-[#EFF6FF]'
                              : 'surface-card border-[#E3E8F0] hover:border-[#93C5FD]'
                          }`}
                        >
                          <div className="flex items-center justify-between gap-2">
                            <div className="flex items-center gap-1.5 min-w-0">
                              <span className="rounded bg-[#0F172A] px-1.5 py-0.5 font-mono text-[10px] font-semibold text-white shrink-0">
                                S{String(s.seq).padStart(2, '0')}
                              </span>
                              <span className="text-[12.5px] font-semibold text-[#0F172A] truncate">
                                {s.title}
                              </span>
                            </div>
                            <span className="rounded-full border border-[#CBD5E1] bg-white px-2 py-0.5 text-[10px] font-medium text-[#334155] shrink-0">
                              {s.status}
                            </span>
                          </div>

                          <div className="flex flex-wrap items-center gap-1.5 text-[10.5px] text-[#64748B]">
                            <span className="rounded bg-[#F1F5F9] px-1.5 py-0.5 font-mono">
                              {s.scope_kind}
                            </span>
                            {s.temp_branch && (
                              <span className="inline-flex items-center gap-0.5 rounded bg-white border border-[#E2E8F0] px-1.5 py-0.5 font-mono truncate max-w-[140px]">
                                <GitBranch className="h-2.5 w-2.5 shrink-0" />
                                {s.temp_branch}
                              </span>
                            )}
                            {s.conflict_overlaps.length > 0 && (
                              <span className="inline-flex items-center gap-0.5 rounded bg-[#FFFBEB] border border-[#FDE68A] px-1.5 py-0.5 text-[#B45309]">
                                <AlertTriangle className="h-2.5 w-2.5" />
                                {s.conflict_overlaps.length}
                              </span>
                            )}
                            {s.preflight_report && (
                              <span
                                className={`inline-flex items-center gap-0.5 rounded px-1.5 py-0.5 ${
                                  s.preflight_report.passed
                                    ? 'bg-[#ECFDF5] text-[#047857]'
                                    : 'bg-[#FEF2F2] text-[#B91C1C]'
                                }`}
                              >
                                <ShieldCheck className="h-2.5 w-2.5" />
                                {s.preflight_report.passed ? 'Gate OK' : 'Blocked'}
                              </span>
                            )}
                          </div>
                        </button>
                      );
                    })}
                  </div>

                  {/* Selected Slice Drawer */}
                  {selectedSlice && (
                    <PipelineSliceDrawer
                      detail={detail}
                      slice={selectedSlice}
                      roles={roles}
                      backends={backends}
                      onClose={() => setSelectedSliceId(null)}
                      onRefresh={() => void refreshActiveRun()}
                      onNotice={onNotice}
                    />
                  )}
                </>
              )}
            </div>
          )}
        </>
      )}
    </div>
  );
}
