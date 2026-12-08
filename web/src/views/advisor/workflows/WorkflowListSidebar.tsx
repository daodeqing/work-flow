import { useState } from 'react';
import { FolderGit2, Plus, Trash2 } from '../../../assets/work-flow-action-icons';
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
  clearingAll?: boolean;
  onSelectWorkflow: (wf: WorkflowConfig) => void;
  onCreateNew: () => void;
  onClearAll?: () => Promise<void> | void;
}

export function WorkflowListSidebar({
  workflows,
  activeWorkflowId,
  isCreatingNew,
  dirtyWorkflowIds,
  clearingAll = false,
  onSelectWorkflow,
  onCreateNew,
  onClearAll,
}: WorkflowListSidebarProps) {
  const { tx } = useI18n();
  const [confirmClearAll, setConfirmClearAll] = useState(false);

  return (
    <aside className="surface-card rounded-2xl border border-[#E3E8F0] p-3 space-y-2.5 min-w-0">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="text-[13.5px] font-semibold text-[#0F172A] truncate">
          {tx('工作流', 'Workflows')}
        </h2>
        <div className="flex items-center gap-1">
          {workflows.length > 0 && onClearAll && (
            <Button
              size="xs"
              variant="ghost"
              data-testid="workflow-clear-all-btn"
              disabled={clearingAll}
              leadingIcon={<Trash2 className="h-3 w-3" />}
              className="text-[#BE123C]"
              onClick={() => setConfirmClearAll((v) => !v)}
            >
              {tx('清空全部', 'Clear All')}
            </Button>
          )}
          <Button
            size="xs"
            variant="primary"
            data-testid="workflow-new-btn"
            leadingIcon={<Plus className="h-3.5 w-3.5" />}
            onClick={onCreateNew}
          >
            {tx('新建', 'New')}
          </Button>
        </div>
      </div>

      {confirmClearAll && workflows.length > 0 && (
        <div
          data-testid="workflow-clear-all-confirm"
          className="rounded-xl border border-[#FECDD3] bg-[#FFF1F2] p-2.5 space-y-2"
        >
          <p className="text-[11.5px] text-[#9F1239]">
            {tx(
              '清空全部工作流与已同步规则？（保留 /wf-skill、MCP 与本地文件）',
              'Clear all workflows & synced rules? (keeps /wf-skill, MCP & local files)',
            )}
          </p>
          <div className="flex items-center gap-1.5">
            <Button
              size="xs"
              variant="danger"
              data-testid="workflow-clear-all-confirm-btn"
              loading={clearingAll}
              onClick={() => {
                void Promise.resolve(onClearAll?.()).finally(() => setConfirmClearAll(false));
              }}
            >
              {tx('确认清空', 'Confirm')}
            </Button>
            <Button
              size="xs"
              variant="secondary"
              disabled={clearingAll}
              onClick={() => setConfirmClearAll(false)}
            >
              {tx('取消', 'Cancel')}
            </Button>
          </div>
        </div>
      )}

      <div data-testid="workflow-list" className="space-y-1.5 max-h-[280px] overflow-y-auto pr-0.5">
        {workflows.map((wf) => {
          const selected = !isCreatingNew && activeWorkflowId === wf.id;
          const isDirtyItem = Boolean(dirtyWorkflowIds?.has(wf.id));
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
                    title={tx('未保存', 'Unsaved')}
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
                  {tx(`${wf.subagents.length} 代理`, `${wf.subagents.length} ag`)}
                </span>
                <span className="rounded bg-white border border-[#E2E8F0] px-1.5 py-0.2 tabular-nums shrink-0">
                  {tx(`${wf.bound_project_ids.length} 项`, `${wf.bound_project_ids.length} prj`)}
                </span>
                {wf.synced_clients.length > 0 && (
                  <span className="rounded bg-[#ECFDF5] border border-[#A7F3D0] px-1.5 py-0.2 text-[#047857] tabular-nums shrink-0">
                    {tx(`已同步 ${wf.synced_clients.length}`, `${wf.synced_clients.length} synced`)}
                  </span>
                )}
              </div>
            </div>
          );
        })}

        {workflows.length === 0 && (
          <EmptyState
            title={tx('暂无工作流', 'No workflows')}
            icon={<FolderGit2 size={18} />}
          />
        )}
      </div>
    </aside>
  );
}
