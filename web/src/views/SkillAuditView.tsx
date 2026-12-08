import {
  Suspense,
  lazy,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type JSX,
} from 'react';
import { toast } from 'sonner';
import { Download, FileCode2, RefreshCw, ShieldCheck } from '../assets/work-flow-action-icons';
import { hubApi } from '../api/client';
import { intelligenceApi } from '../api/intelligence';
import { Button } from '../components/ui/Button';
import { Skeleton } from '../components/ui/Skeleton';
import { useI18n } from '../i18n';
import {
  WORKFLOW_SWR_KEYS,
  createSeqGuard,
  getWorkflowSwr,
  setWorkflowSwr,
} from '../lib/workflowDraft';
import type {
  ClientInstructionDto,
  ExtraClientInstructionDto,
  InstructionAuditOverviewDto,
  ProjectAgentsOverviewResponse,
  SkillAuditOverviewDto,
  SkillUserReviewDto,
} from '../types/api';
import { SkillAuditPanel } from './advisor/SkillAuditPanel';

const AgentsWorkbenchPanel = lazy(() =>
  import('./advisor/AgentsWorkbenchPanel').then((m) => ({ default: m.AgentsWorkbenchPanel })),
);
const SkillInstallModal = lazy(() =>
  import('./advisor/SkillInstallModal').then((m) => ({ default: m.SkillInstallModal })),
);

export interface SkillAuditViewProps {
  initialQuery?: string | null;
  onClearInitialQuery?: () => void;
  refreshTick?: number;
}

type AuditSubTab = 'skills' | 'agents';

export function SkillAuditView({
  initialQuery,
  onClearInitialQuery,
  refreshTick = 0,
}: SkillAuditViewProps): JSX.Element {
  const { tx } = useI18n();

  const [subTab, setSubTab] = useState<AuditSubTab>('skills');
  const [installModalOpen, setInstallModalOpen] = useState(false);

  // Skills state
  const [audit, setAudit] = useState<SkillAuditOverviewDto | null>(() =>
    getWorkflowSwr<SkillAuditOverviewDto>(WORKFLOW_SWR_KEYS.skillAudit),
  );
  const [loading, setLoading] = useState<boolean>(() => audit === null);
  const [rescanning, setRescanning] = useState(false);

  // Agents state (global + project-level, lazy-loaded when Agents sub-tab is opened)
  const [instructions, setInstructions] = useState<ClientInstructionDto[]>([]);
  const [extraInstructions, setExtraInstructions] = useState<ExtraClientInstructionDto[]>([]);
  const [instructionAudit, setInstructionAudit] = useState<InstructionAuditOverviewDto | null>(null);
  const [projectAgents, setProjectAgents] = useState<ProjectAgentsOverviewResponse | null>(null);
  const [agentsLoading, setAgentsLoading] = useState(false);
  const [agentsLoadedOnce, setAgentsLoadedOnce] = useState(false);

  const seqGuardRef = useRef(createSeqGuard());
  const agentsSeqRef = useRef(createSeqGuard());
  const prevRefreshTickRef = useRef(refreshTick);

  const fetchAudit = useCallback(
    async (manual = false) => {
      const seq = seqGuardRef.current.next();
      if (manual) {
        setRescanning(true);
      } else if (!audit) {
        setLoading(true);
      }
      try {
        const fresh = await intelligenceApi.getSkillsAudit();
        if (!seqGuardRef.current.isLatest(seq)) return;
        setAudit(fresh);
        setWorkflowSwr(WORKFLOW_SWR_KEYS.skillAudit, fresh);
        if (manual) {
          toast.success(tx('已刷新', 'Refreshed'));
        }
      } catch (err) {
        if (seqGuardRef.current.isLatest(seq)) {
          toast.error(
            err instanceof Error ? err.message : tx('加载技能与指令失败', 'Failed to load skills & instructions'),
          );
        }
      } finally {
        if (seqGuardRef.current.isLatest(seq)) {
          setLoading(false);
          setRescanning(false);
        }
      }
    },
    [audit, tx],
  );

  const fetchAgents = useCallback(
    async (manual = false) => {
      const seq = agentsSeqRef.current.next();
      if (manual) {
        setRescanning(true);
      } else if (!agentsLoadedOnce) {
        setAgentsLoading(true);
      }
      try {
        const [instOverview, instAudit, projAgents] = await Promise.all([
          hubApi.getInstructions(),
          intelligenceApi.getInstructionsAudit().catch(() => null),
          hubApi.listProjectAgentFiles(),
        ]);
        if (!agentsSeqRef.current.isLatest(seq)) return;
        setInstructions(instOverview.clients ?? []);
        setExtraInstructions(instOverview.extra_clients ?? []);
        if (instAudit) setInstructionAudit(instAudit);
        setProjectAgents(projAgents);
        setAgentsLoadedOnce(true);
        if (manual) {
          toast.success(tx('已刷新', 'Refreshed'));
        }
      } catch (err) {
        if (agentsSeqRef.current.isLatest(seq)) {
          toast.error(
            err instanceof Error
              ? err.message
              : tx('加载 Agents 指令失败', 'Failed to load agent instructions'),
          );
        }
      } finally {
        if (agentsSeqRef.current.isLatest(seq)) {
          setAgentsLoading(false);
          setRescanning(false);
        }
      }
    },
    [agentsLoadedOnce, tx],
  );

  // Initial mount SWR silent revalidation for Skills
  useEffect(() => {
    const seqGuard = seqGuardRef.current;
    const agentsGuard = agentsSeqRef.current;
    void fetchAudit(false);
    return () => {
      seqGuard.invalidate();
      agentsGuard.invalidate();
    };
  }, []); // eslint-disable-line react-hooks/exhaustive-deps

  // Deep-link initialQuery always focuses Skills tab
  useEffect(() => {
    if (initialQuery) {
      setSubTab('skills');
    }
  }, [initialQuery]);

  // Lazy-fetch Agents data when switching to Agents tab
  useEffect(() => {
    if (subTab === 'agents' && !agentsLoadedOnce) {
      void fetchAgents(false);
    }
  }, [agentsLoadedOnce, fetchAgents, subTab]);

  // Revalidate silently on App-level SSE refreshTick
  useEffect(() => {
    if (refreshTick === prevRefreshTickRef.current) return;
    prevRefreshTickRef.current = refreshTick;
    void fetchAudit(false);
    if (agentsLoadedOnce) {
      void fetchAgents(false);
    }
  }, [agentsLoadedOnce, fetchAgents, fetchAudit, refreshTick]);

  const handleOptimisticReviewChange = useCallback(
    (slug: string, review: SkillUserReviewDto) => {
      setAudit((prev) => {
        if (!prev) return prev;
        const next: SkillAuditOverviewDto = {
          ...prev,
          skills: prev.skills.map((s) => (s.slug === slug ? { ...s, user_review: review } : s)),
        };
        setWorkflowSwr(WORKFLOW_SWR_KEYS.skillAudit, next);
        return next;
      });
    },
    [],
  );

  const mastheadCounts = useMemo(() => {
    if (!audit) return { total: 0, healthy: 0, warn: 0 };
    const overlapSet = new Set<string>();
    for (const pair of audit.overlap_pairs ?? []) {
      if (pair.skill_a) overlapSet.add(pair.skill_a);
      if (pair.skill_b) overlapSet.add(pair.skill_b);
    }
    let warn = 0;
    for (const s of audit.skills) {
      const hasWarn =
        s.lint.cross_client_drift ||
        (s.lint.warnings?.length ?? 0) > 0 ||
        overlapSet.has(s.slug) ||
        overlapSet.has(s.name);
      if (hasWarn) warn += 1;
    }
    const total = audit.skills.length;
    const healthy = Math.max(0, total - warn);
    return { total, healthy, warn };
  }, [audit]);

  const agentsSummaryCounts = useMemo(() => {
    const allGlobal = [...instructions, ...extraInstructions];
    const globalActive = allGlobal.filter((c) => c.exists).length;
    const projectFiles = projectAgents?.total_files ?? 0;
    return { globalActive, globalTotal: allGlobal.length || 4, projectFiles };
  }, [extraInstructions, instructions, projectAgents?.total_files]);

  return (
    <div data-testid="skill-audit-view" className="space-y-4 min-w-0">
      <header className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-2.5 min-w-0">
          <h1 className="text-[20px] font-semibold tracking-tight text-[#0F172A]">
            {tx('技能与指令', 'Skills & Instructions')}
          </h1>

          {/* Segmented switcher: Skills / Agents Instructions */}
          <div
            role="tablist"
            aria-label={tx('技能与 Agents 切换', 'Skills and Agents switcher')}
            className="wf-audit-segmented inline-flex items-center rounded-xl border border-[#DCE4F0] bg-[#F1F5F9] p-0.5 text-[12px]"
          >
            <button
              type="button"
              role="tab"
              data-testid="skill-audit-tab-skills"
              aria-selected={subTab === 'skills'}
              onClick={() => setSubTab('skills')}
              className={`cursor-pointer inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1 font-semibold transition-colors ${
                subTab === 'skills'
                  ? 'bg-white text-[#0F172A] shadow-xs'
                  : 'text-[#64748B] hover:text-[#0F172A]'
              }`}
            >
              <ShieldCheck className="h-3.5 w-3.5" />
              <span>{tx('技能 Skills', 'Skills')}</span>
              {audit && (
                <span className="rounded-full bg-[#EFF6FF] px-1.5 py-0.25 text-[10.5px] font-bold text-[#1D4ED8] tabular-nums">
                  {mastheadCounts.total}
                </span>
              )}
            </button>
            <button
              type="button"
              role="tab"
              data-testid="skill-audit-tab-agents"
              aria-selected={subTab === 'agents'}
              onClick={() => setSubTab('agents')}
              className={`cursor-pointer inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1 font-semibold transition-colors ${
                subTab === 'agents'
                  ? 'bg-white text-[#0F172A] shadow-xs'
                  : 'text-[#64748B] hover:text-[#0F172A]'
              }`}
            >
              <FileCode2 className="h-3.5 w-3.5" />
              <span>{tx('Agents 指令', 'Agents')}</span>
              {agentsLoadedOnce && (
                <span className="rounded-full bg-[#EFF6FF] px-1.5 py-0.25 text-[10.5px] font-bold text-[#1D4ED8] tabular-nums">
                  {agentsSummaryCounts.globalActive + agentsSummaryCounts.projectFiles}
                </span>
              )}
            </button>
          </div>

          {subTab === 'skills' && audit && (
            <div className="flex flex-wrap items-center gap-1.5 text-[12px] font-medium tabular-nums">
              <span
                data-testid="skills-total-count"
                className="rounded-full border border-[#E2E8F0] bg-[#F8FAFC] px-2.5 py-0.5 text-[#334155]"
              >
                {tx(`共 ${mastheadCounts.total}`, `${mastheadCounts.total} total`)}
              </span>
              <span
                data-testid="skills-healthy-count"
                className="rounded-full border border-[#A7F3D0] bg-[#ECFDF5] px-2.5 py-0.5 text-[#047857]"
              >
                {tx(`健康 ${mastheadCounts.healthy}`, `${mastheadCounts.healthy} healthy`)}
              </span>
              {mastheadCounts.warn > 0 && (
                <span
                  data-testid="skills-warn-count"
                  className="rounded-full border border-[#FCD34D] bg-[#FFFBEB] px-2.5 py-0.5 text-[#92400E]"
                >
                  {tx(`提醒 ${mastheadCounts.warn}`, `${mastheadCounts.warn} warn`)}
                </span>
              )}
            </div>
          )}

          {subTab === 'agents' && agentsLoadedOnce && (
            <div className="flex flex-wrap items-center gap-1.5 text-[12px] font-medium tabular-nums">
              <span className="rounded-full border border-[#E2E8F0] bg-[#F8FAFC] px-2.5 py-0.5 text-[#334155]">
                {tx(
                  `全局 ${agentsSummaryCounts.globalActive}/${agentsSummaryCounts.globalTotal}`,
                  `Global ${agentsSummaryCounts.globalActive}/${agentsSummaryCounts.globalTotal}`,
                )}
              </span>
              <span className="rounded-full border border-[#BFDBFE] bg-[#EFF6FF] px-2.5 py-0.5 text-[#1D4ED8]">
                {tx(
                  `项目级 ${agentsSummaryCounts.projectFiles} 文件`,
                  `${agentsSummaryCounts.projectFiles} project files`,
                )}
              </span>
            </div>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {subTab === 'skills' && (
            <Button
              size="sm"
              variant="primary"
              data-testid="skills-install-open-btn"
              leadingIcon={<Download className="h-3.5 w-3.5" />}
              onClick={() => setInstallModalOpen(true)}
            >
              {tx('下载安装 Skill', 'Install Skill')}
            </Button>
          )}
          <Button
            size="sm"
            variant="secondary"
            data-testid="skills-audit-rescan-btn"
            loading={rescanning}
            leadingIcon={<RefreshCw className="h-3.5 w-3.5" />}
            onClick={() => void (subTab === 'agents' ? fetchAgents(true) : fetchAudit(true))}
          >
            {tx('重新扫描', 'Rescan')}
          </Button>
        </div>
      </header>

      {installModalOpen && (
        <Suspense fallback={null}>
          <SkillInstallModal
            open={installModalOpen}
            onClose={() => setInstallModalOpen(false)}
            onInstalled={() => {
              void fetchAudit(true);
            }}
          />
        </Suspense>
      )}

      {subTab === 'skills' ? (
        <SkillAuditPanel
          audit={audit}
          loading={loading}
          initialQuery={initialQuery}
          onClearInitialQuery={onClearInitialQuery}
          onRefresh={() => void fetchAudit(false)}
          onOptimisticReviewChange={handleOptimisticReviewChange}
        />
      ) : (
        <Suspense
          fallback={
            <div className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
              <Skeleton className="h-5 w-48" rounded="md" />
              <Skeleton className="h-64 w-full" rounded="xl" />
            </div>
          }
        >
          <AgentsWorkbenchPanel
            instructions={instructions}
            extraInstructions={extraInstructions}
            instructionAudit={instructionAudit}
            projectAgents={projectAgents}
            loading={agentsLoading}
            onRefresh={() => void fetchAgents(false)}
          />
        </Suspense>
      )}
    </div>
  );
}

export default SkillAuditView;
