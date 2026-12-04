import { FolderGit2, Plus } from '../../../assets/work-flow-action-icons';
import { Button } from '../../../components/ui/Button';
import { EmptyState } from '../../../components/ui/EmptyState';
import { useI18n } from '../../../i18n';
import type { WorkflowConfig } from '../../../types/api';
import { formatWorkflowSlashCommand, truncateLabel } from './workflowHelpers';

interface WorkflowListSidebarProps {
  workflows: WorkflowConfig[];
  activeWorkflowId: string | null;
  isCreatingNew: boolean;
  dirtyWorkflowIds?: Set<string>;
  onSelectWorkflow: (wf: WorkflowConfig) => void;
  onCreateNew: () => void;
}

export function WorkflowListSidebar({
  workflows,
  activeWorkflowId,
  isCreatingNew,
  dirtyWorkflowIds,
  onSelectWorkflow,
  onCreateNew,
}: WorkflowListSidebarProps) {
  const { tx } = useI18n();

  return (
    <aside className="surface-card rounded-2xl border border-[#E3E8F0] p-3 space-y-2.5 min-w-0">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-baseline gap-1.5 min-w-0">
          <h2 className="text-[13.5px] font-semibold text-[#0F172A] truncate">
            {tx('工作流列表', 'Workflows')}
          </h2>
          <span className="text-[11px] text-[#64748B] tabular-nums shrink-0">
            {tx(`${workflows.length} 套`, `${workflows.length}`)}
          </span>
        </div>
        <Button
          size="xs"
          variant="primary"
          data-testid="workflow-new-btn"
          leadingIcon={<Plus className="h-3.5 w-3.5" />}
          onClick={onCreateNew}
        >
          {tx('新建工作流', 'New Workflow')}
        </Button>
      </div>

      <div data-testid="workflow-list" className="space-y-1.5 max-h-[280px] overflow-y-auto pr-0.5">
        {workflows.map((wf) => {
          const selected = !isCreatingNew && activeWorkflowId === wf.id;
          const isDirtyItem = Boolean(dirtyWorkflowIds?.has(wf.id));
          // Keep button label <= 48 chars to obey e08 compact copy rules
          const btnLabel = wf.name.length > 44 ? truncateLabel(wf.name, 44) : wf.name;
          const slashCmd = formatWorkflowSlashCommand(wf);

          return (
            <div
              key={wf.id}
              className={`rounded-xl border p-2 transition-colors space-y-1.5 min-w-0 ${
                selected
                  ? 'border-[#2563EB] bg-[#EFF6FF]'
                  : 'border-[#E3E8F0] bg-[#FAFBFD] hover:border-[#93C5FD] hover:bg-white'
              }`}
            >
              <Button
                size="xs"
                variant="ghost"
                data-testid={`workflow-item-${wf.id}`}
                title={wf.name}
                aria-label={wf.name}
                aria-pressed={selected}
                onClick={() => onSelectWorkflow(wf)}
                className="w-full justify-between whitespace-normal text-left leading-snug"
              >
                <span className="min-w-0 wrap-anywhere">{btnLabel}</span>
                {isDirtyItem && (
                  <span
                    title={tx('有未保存草稿', 'Unsaved draft')}
                    aria-label={tx('未保存', 'Unsaved')}
                    className="h-2 w-2 shrink-0 rounded-full bg-[#F59E0B]"
                  />
                )}
              </Button>
              <div className="flex flex-wrap items-center gap-1 text-[10.5px] text-[#64748B] min-w-0">
                <span
                  data-testid={`workflow-slash-${wf.id}`}
                  title={slashCmd}
                  className="max-w-full truncate rounded border border-[#CBD5E1] bg-white px-1.5 py-0.2 font-mono text-[10px] font-medium text-[#334155]"
                >
                  {slashCmd}
                </span>
                {wf.is_builtin && (
                  <span className="rounded bg-[#DBEAFE] px-1.5 py-0.2 font-semibold text-[#1D4ED8] shrink-0">
                    {tx('内置', 'Built-in')}
                  </span>
                )}
                <span className="rounded bg-white border border-[#E2E8F0] px-1.5 py-0.2 tabular-nums shrink-0">
                  {tx(`${wf.subagents.length} 子代理`, `${wf.subagents.length} agents`)}
                </span>
                <span className="rounded bg-white border border-[#E2E8F0] px-1.5 py-0.2 tabular-nums shrink-0">
                  {tx(`${wf.bound_project_ids.length} 项目`, `${wf.bound_project_ids.length} proj`)}
                </span>
                {wf.synced_clients.length > 0 && (
                  <span className="rounded bg-[#ECFDF5] border border-[#A7F3D0] px-1.5 py-0.2 text-[#047857] tabular-nums shrink-0">
                    {tx(`已同步 ${wf.synced_clients.length}`, `Synced ${wf.synced_clients.length}`)}
                  </span>
                )}
              </div>
            </div>
          );
        })}

        {workflows.length === 0 && (
          <EmptyState
            title={tx('暂无工作流', 'No workflows yet')}
            description={tx('点击「新建工作流」创建。', 'Select New Workflow to get started.')}
            icon={<FolderGit2 size={18} />}
          />
        )}
      </div>
    </aside>
  );
}
