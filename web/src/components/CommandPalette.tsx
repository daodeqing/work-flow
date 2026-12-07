import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import {
  ArrowRight,
  ChevronRight,
  FileCode2,
  FolderKanban,
  GitBranch,
  Lightbulb,
  Link2,
  Radar,
  Search,
  SearchX,
  ShieldCheck,
  Sparkles,
  X,
} from '../assets/work-flow-action-icons';
import { AnimatePresence, motion, useReducedMotion } from 'motion/react';
import { useI18n } from '../i18n';
import type { DesktopTab } from '../lib/uiPrefs';
import type { ProjectDto, WorkflowConfig } from '../types/api';
import { Button, IconButton } from './ui/Button';
import { EmptyState } from './ui/EmptyState';
import { useModalLayer } from './ui/modalStack';
import { FAST_EXIT_TRANSITION, SPRING_MODAL_ENTER } from './ui/motion';

export type { DesktopTab } from '../lib/uiPrefs';

export interface PaletteSkillSummary {
  slug: string;
  name: string;
  description?: string | null;
}

interface PaletteItem {
  id: string;
  label: string;
  detail: string;
  searchText: string;
  kind: 'action' | 'nav' | 'project' | 'workflow' | 'skill';
  run: () => void | Promise<void>;
}

export interface CommandPaletteProps {
  open: boolean;
  onClose: () => void;
  projects: ProjectDto[];
  workflows?: WorkflowConfig[];
  skills?: PaletteSkillSummary[];
  onNavigate: (tab: DesktopTab) => void;
  onSelectProject: (project: ProjectDto) => void;
  onSelectWorkflow: (workflowId: string) => void;
  onSelectSkill: (query: string) => void;
  onOpenDiscovery: () => void;
  onOpenQuickIdea: () => void;
}

export function CommandPalette({
  open,
  onClose,
  projects,
  workflows = [],
  skills = [],
  onNavigate,
  onSelectProject,
  onSelectWorkflow,
  onSelectSkill,
  onOpenDiscovery,
  onOpenQuickIdea,
}: CommandPaletteProps) {
  return (
    <AnimatePresence>
      {open && (
        <CommandPaletteModal
          key="command-palette-modal"
          onClose={onClose}
          projects={projects}
          workflows={workflows}
          skills={skills}
          onNavigate={onNavigate}
          onSelectProject={onSelectProject}
          onSelectWorkflow={onSelectWorkflow}
          onSelectSkill={onSelectSkill}
          onOpenDiscovery={onOpenDiscovery}
          onOpenQuickIdea={onOpenQuickIdea}
        />
      )}
    </AnimatePresence>
  );
}

function CommandPaletteModal({
  onClose,
  projects,
  workflows = [],
  skills = [],
  onNavigate,
  onSelectProject,
  onSelectWorkflow,
  onSelectSkill,
  onOpenDiscovery,
  onOpenQuickIdea,
}: Omit<CommandPaletteProps, 'open'>) {
  const { tx, statusLabel } = useI18n();
  const reduceMotion = useReducedMotion();
  const [query, setQuery] = useState('');
  const [activeIdx, setActiveIdx] = useState(0);

  const dialogRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const itemRefs = useRef<(HTMLElement | null)[]>([]);
  const resultsId = useId();

  useModalLayer('command-palette', onClose, { dialogRef, initialFocusRef: searchRef });

  const items = useMemo<PaletteItem[]>(() => {
    const rawList: Omit<PaletteItem, 'searchText'>[] = [
      {
        id: 'capture-idea',
        label: tx('记灵感', 'Capture Idea'),
        detail: tx('快速记录想法并关联项目 (Ctrl+I)', 'Quickly capture an idea (Ctrl+I)'),
        kind: 'action',
        run: () => {
          onClose();
          onOpenQuickIdea();
        },
      },
      {
        id: 'discover-projects',
        label: tx('发现新项目', 'Discover Projects'),
        detail: tx('扫描本机 AI 会话与代码目录', 'Scan local AI sessions & repos'),
        kind: 'action',
        run: () => {
          onClose();
          onOpenDiscovery();
        },
      },
      {
        id: 'auto-match-github',
        label: tx('自动匹配 GitHub 项目', 'Auto-match GitHub repos'),
        detail: tx('打开连接页匹配并同步 GitHub 仓库', 'Open Connections to match GitHub repos'),
        kind: 'action',
        run: () => {
          onNavigate('connections');
          onClose();
        },
      },
    ];

    const navTargets: { tab: DesktopTab; label: string; detail: string }[] = [
      {
        tab: 'overview',
        label: tx('总览', 'Overview'),
        detail: tx('协作总览图与快捷详情 (Alt+1)', 'Workspace Map & Quick Inspector (Alt+1)'),
      },
      {
        tab: 'ideas',
        label: tx('灵感', 'Ideas'),
        detail: tx('灵感收集与项目孵化 (Alt+2)', 'Capture & incubate ideas (Alt+2)'),
      },
      {
        tab: 'workflows',
        label: tx('工作流', 'Workflows'),
        detail: tx('AI 工作流与规则同步 (Alt+3)', 'AI workflows & rule sync (Alt+3)'),
      },
      {
        tab: 'skills',
        label: tx('技能与指令', 'Skills & Instructions'),
        detail: tx('技能下载安装、使用率、指令与体检 (Alt+4)', 'Skills install, usage, instructions & audit (Alt+4)'),
      },
      {
        tab: 'connections',
        label: tx('连接', 'Connections'),
        detail: tx('GitHub 账号与远程服务器 (Alt+5)', 'GitHub & remote servers (Alt+5)'),
      },
    ];
    for (const nav of navTargets) {
      rawList.push({
        id: `nav-${nav.tab}`,
        label: nav.label,
        detail: nav.detail,
        kind: 'nav',
        run: () => {
          onNavigate(nav.tab);
          onClose();
        },
      });
    }

    for (const p of projects) {
      rawList.push({
        id: `project-${p.id}`,
        label: p.name,
        detail: p.next_action
          ? `${tx('下一步', 'Next')}: ${p.next_action}`
          : `${tx('状态', 'Status')}: ${statusLabel(p.status)}`,
        kind: 'project',
        run: () => {
          onSelectProject(p);
          onClose();
        },
      });
    }

    for (const wf of workflows) {
      rawList.push({
        id: `workflow-${wf.id}`,
        label: `${tx('工作流', 'Workflow')}: ${wf.name}`,
        detail: wf.description?.trim() || tx('打开工作流详情', 'Open workflow'),
        kind: 'workflow',
        run: () => {
          onSelectWorkflow(wf.id);
          onClose();
        },
      });
    }

    for (const sk of skills) {
      rawList.push({
        id: `skill-${sk.slug}`,
        label: `${tx('技能', 'Skill')}: ${sk.name}`,
        detail: sk.description?.trim() || sk.slug,
        kind: 'skill',
        run: () => {
          onSelectSkill(sk.slug);
          onClose();
        },
      });
    }

    const list: PaletteItem[] = rawList.map((entry) => ({
      ...entry,
      searchText: `${entry.id} ${entry.label} ${entry.detail}`.toLowerCase(),
    }));

    const q = query.trim().toLowerCase();
    if (!q) return list;
    return list.filter((item) => item.searchText.includes(q));
  }, [
    onClose,
    onNavigate,
    onOpenDiscovery,
    onOpenQuickIdea,
    onSelectProject,
    onSelectSkill,
    onSelectWorkflow,
    projects,
    query,
    skills,
    statusLabel,
    tx,
    workflows,
  ]);

  const clampedIdx = items.length === 0 ? 0 : Math.min(activeIdx, items.length - 1);

  useEffect(() => {
    itemRefs.current[clampedIdx]?.scrollIntoView({ block: 'nearest' });
  }, [clampedIdx, items]);

  const handleInputKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.nativeEvent.isComposing) return;
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      if (items.length > 0) {
        setActiveIdx((clampedIdx + 1) % items.length);
      }
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      if (items.length > 0) {
        setActiveIdx((clampedIdx - 1 + items.length) % items.length);
      }
    } else if (e.key === 'Enter' && items.length > 0) {
      e.preventDefault();
      void items[clampedIdx]?.run();
    }
  };

  return (
    <motion.div
      initial={reduceMotion ? false : { opacity: 0 }}
      animate={{ opacity: 1, transition: { duration: 0.14 } }}
      exit={{ opacity: 0, transition: FAST_EXIT_TRANSITION }}
      className="wf-dialog-overlay fixed inset-0 z-[1050] flex items-start justify-center px-3 sm:px-4"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <motion.div
        ref={dialogRef}
        data-testid="command-palette"
        role="dialog"
        aria-modal="true"
        aria-label={tx('命令面板', 'Command palette')}
        tabIndex={-1}
        initial={reduceMotion ? false : { opacity: 0, scale: 0.96, y: -8 }}
        animate={{ opacity: 1, scale: 1, y: 0, transition: SPRING_MODAL_ENTER }}
        exit={
          reduceMotion
            ? { opacity: 0, transition: FAST_EXIT_TRANSITION }
            : { opacity: 0, scale: 0.97, y: -4, transition: FAST_EXIT_TRANSITION }
        }
        className="wf-dialog wf-palette"
      >
        <div className="wf-dialog__header wf-palette__header">
          <div className="wf-field-icon">
            <Search aria-hidden="true" />
            <input
              ref={searchRef}
              type="text"
              role="combobox"
              aria-label={tx('搜索项目、工作流、技能或视图', 'Search projects, workflows, skills or views')}
              aria-autocomplete="list"
              aria-controls={resultsId}
              aria-expanded={true}
              aria-activedescendant={items.length ? `${resultsId}-option-${clampedIdx}` : undefined}
              value={query}
              onChange={(e) => {
                setQuery(e.target.value);
                setActiveIdx(0);
              }}
              onKeyDown={handleInputKeyDown}
              placeholder={tx('搜索项目、工作流、技能或命令…', 'Search projects, workflows, skills...')}
              className="wf-input"
            />
          </div>
          <Button
            variant="secondary"
            size="sm"
            className="wf-palette__capture"
            data-testid="palette-capture-idea"
            leadingIcon={<Lightbulb />}
            onClick={() => {
              onClose();
              onOpenQuickIdea();
            }}
          >
            {tx('记灵感', 'Capture Idea')}
          </Button>
          <IconButton
            onClick={onClose}
            label={tx('关闭', 'Close')}
            icon={<X />}
            className="wf-palette__close"
          />
        </div>

        <div className="wf-dialog__body">
          <div
            id={resultsId}
            role="listbox"
            aria-label={tx('搜索结果', 'Search results')}
            className="wf-palette__results"
          >
            {items.map((item, idx) => {
              const selected = idx === clampedIdx;
              return (
                <div
                  key={item.id}
                  id={`${resultsId}-option-${idx}`}
                  data-testid={`palette-item-${item.id}`}
                  ref={(el) => {
                    itemRefs.current[idx] = el;
                  }}
                  role="option"
                  aria-selected={selected}
                  tabIndex={-1}
                  title={`${item.label} — ${item.detail}`}
                  onMouseEnter={() => setActiveIdx(idx)}
                  onClick={() => void item.run()}
                  className="wf-palette__option"
                >
                  <div className="flex items-center gap-2.5 min-w-0 flex-1">
                    {item.id === 'capture-idea' ? (
                      <Lightbulb className="h-4 w-4 shrink-0 text-[#7C3AED]" />
                    ) : item.id === 'discover-projects' ? (
                      <Radar className="h-4 w-4 shrink-0 text-[#0891B2]" />
                    ) : item.id === 'auto-match-github' ? (
                      <GitBranch className="h-4 w-4 shrink-0 text-[#059669]" />
                    ) : item.kind === 'project' ? (
                      <FolderKanban className="h-4 w-4 shrink-0 text-[#2563EB]" />
                    ) : item.kind === 'workflow' ? (
                      <Sparkles className="h-4 w-4 shrink-0 text-[#0891B2]" />
                    ) : item.kind === 'skill' ? (
                      <FileCode2 className="h-4 w-4 shrink-0 text-[#7C3AED]" />
                    ) : item.id === 'nav-skills' ? (
                      <ShieldCheck className="h-4 w-4 shrink-0 text-[#059669]" />
                    ) : item.id === 'nav-connections' ? (
                      <Link2 className="h-4 w-4 shrink-0 text-[#2563EB]" />
                    ) : (
                      <ArrowRight className="h-4 w-4 shrink-0 text-[#64748B]" />
                    )}
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-[13.5px] font-semibold text-[#0F172A]">
                        {item.label}
                      </div>
                      <div className="truncate text-[12px] text-[#475569]">
                        {item.detail}
                      </div>
                    </div>
                  </div>
                  <ChevronRight aria-hidden="true" className="wf-palette__indicator" />
                </div>
              );
            })}
          </div>
          {items.length === 0 && (
            <EmptyState
              title={tx('无匹配结果', 'No results')}
              description={tx('试试更短的关键词。', 'Try a shorter search term.')}
              icon={<SearchX size={16} />}
            />
          )}
        </div>

        <div className="wf-dialog__footer flex flex-wrap items-center justify-between gap-2 text-[12px] text-[#475569]">
          <div className="flex items-center gap-3">
            <span className="inline-flex items-center gap-1">
              <kbd className="wf-palette__key">↑↓</kbd>
              <span>{tx('切换', 'Navigate')}</span>
            </span>
            <span className="inline-flex items-center gap-1">
              <kbd className="wf-palette__key">↵</kbd>
              <span>{tx('执行', 'Run')}</span>
            </span>
          </div>
          <span className="inline-flex items-center gap-1">
            <kbd className="wf-palette__key">Esc</kbd>
            <span>{tx('关闭', 'Close')}</span>
          </span>
        </div>
      </motion.div>
    </motion.div>
  );
}
