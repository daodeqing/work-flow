import { useState, type JSX } from 'react';
import { RefreshCw } from '../assets/work-flow-action-icons';
import { Button } from '../components/ui/Button';
import { useI18n } from '../i18n';
import { WORKFLOW_SWR_KEYS, getWorkflowSwr } from '../lib/workflowDraft';
import type { WorkflowConfig } from '../types/api';
import { PipelinePanel } from './advisor/PipelinePanel';
import type { WorkflowProjectSummary } from './advisor/workflows/workflowHelpers';

export type ProjectSummary = WorkflowProjectSummary;

export interface WorkflowsViewProps {
  projects: ProjectSummary[];
  initialWorkflowId?: string | null;
  onClearInitialWorkflow?: () => void;
  refreshTick?: number;
}

export function WorkflowsView({
  projects,
  initialWorkflowId,
  onClearInitialWorkflow,
  refreshTick,
}: WorkflowsViewProps): JSX.Element {
  const { tx } = useI18n();
  const [workflowCount, setWorkflowCount] = useState<number>(
    () => (getWorkflowSwr<WorkflowConfig[]>(WORKFLOW_SWR_KEYS.workflows) ?? []).length,
  );
  const [refreshing, setRefreshing] = useState(false);
  const [manualRefreshTick, setManualRefreshTick] = useState(0);

  return (
    <div data-testid="workflows-view" className="space-y-4 min-w-0">
      <header className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-2.5 min-w-0">
          <h1 className="text-[20px] font-semibold tracking-tight text-[#0F172A]">
            {tx('工作流', 'Workflows')}
          </h1>
          <span
            data-testid="workflows-count-badge"
            className="rounded-full border border-[#E2E8F0] bg-[#F8FAFC] px-2.5 py-0.5 text-[12px] font-medium text-[#475569] tabular-nums"
          >
            {tx(`${workflowCount} 套`, `${workflowCount}`)}
          </span>
        </div>

        <Button
          size="sm"
          variant="secondary"
          data-testid="workflows-masthead-refresh-btn"
          loading={refreshing}
          leadingIcon={<RefreshCw className="h-3.5 w-3.5" />}
          onClick={() => setManualRefreshTick((n) => n + 1)}
        >
          {tx('刷新探测', 'Refresh')}
        </Button>
      </header>

      <PipelinePanel
        projects={projects}
        initialWorkflowId={initialWorkflowId}
        onClearInitialWorkflow={onClearInitialWorkflow}
        refreshTick={refreshTick}
        manualRefreshTick={manualRefreshTick}
        onWorkflowCountChange={setWorkflowCount}
        onRefreshingChange={setRefreshing}
      />
    </div>
  );
}

export default WorkflowsView;
