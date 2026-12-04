import { useCallback, useEffect, useMemo, useRef, useState, type JSX } from 'react';
import { toast } from 'sonner';
import { RefreshCw } from '../assets/work-flow-action-icons';
import { intelligenceApi } from '../api/intelligence';
import { Button } from '../components/ui/Button';
import { useI18n } from '../i18n';
import {
  WORKFLOW_SWR_KEYS,
  createSeqGuard,
  getWorkflowSwr,
  setWorkflowSwr,
} from '../lib/workflowDraft';
import type { SkillAuditOverviewDto, SkillUserReviewDto } from '../types/api';
import { SkillAuditPanel } from './advisor/SkillAuditPanel';

export interface SkillAuditViewProps {
  initialQuery?: string | null;
  onClearInitialQuery?: () => void;
  refreshTick?: number;
}

export function SkillAuditView({
  initialQuery,
  onClearInitialQuery,
  refreshTick = 0,
}: SkillAuditViewProps): JSX.Element {
  const { tx } = useI18n();

  const [audit, setAudit] = useState<SkillAuditOverviewDto | null>(() =>
    getWorkflowSwr<SkillAuditOverviewDto>(WORKFLOW_SWR_KEYS.skillAudit),
  );
  const [loading, setLoading] = useState<boolean>(() => audit === null);
  const [rescanning, setRescanning] = useState(false);

  const seqGuardRef = useRef(createSeqGuard());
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
          toast.success(tx('已完成跨端技能扫描', 'Skill audit refreshed'));
        }
      } catch (err) {
        if (seqGuardRef.current.isLatest(seq)) {
          toast.error(
            err instanceof Error ? err.message : tx('加载技能体检失败', 'Failed to load skill audit'),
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

  // Initial mount SWR silent revalidation
  useEffect(() => {
    const seqGuard = seqGuardRef.current;
    void fetchAudit(false);
    return () => {
      seqGuard.invalidate();
    };
  }, []); // eslint-disable-line react-hooks/exhaustive-deps

  // Revalidate silently on App-level SSE refreshTick
  useEffect(() => {
    if (refreshTick === prevRefreshTickRef.current) return;
    prevRefreshTickRef.current = refreshTick;
    void fetchAudit(false);
  }, [fetchAudit, refreshTick]);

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

  return (
    <div data-testid="skill-audit-view" className="space-y-4 min-w-0">
      <header className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-2 min-w-0">
          <h1 className="text-[20px] font-semibold tracking-tight text-[#0F172A]">
            {tx('技能体检', 'Skill Audit')}
          </h1>
          {audit && (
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
        </div>

        <Button
          size="sm"
          variant="secondary"
          data-testid="skills-audit-rescan-btn"
          loading={rescanning}
          leadingIcon={<RefreshCw className="h-3.5 w-3.5" />}
          onClick={() => void fetchAudit(true)}
        >
          {tx('重新扫描', 'Rescan')}
        </Button>
      </header>

      <SkillAuditPanel
        audit={audit}
        loading={loading}
        initialQuery={initialQuery}
        onClearInitialQuery={onClearInitialQuery}
        onRefresh={() => void fetchAudit(false)}
        onOptimisticReviewChange={handleOptimisticReviewChange}
      />
    </div>
  );
}

export default SkillAuditView;
