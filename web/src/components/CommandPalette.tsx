import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import {
  Activity,
  ArrowRight,
  ChevronRight,
  Copy,
  FileCode2,
  FileText,
  FolderKanban,
  Lightbulb,
  Network,
  Plus,
  Radar,
  Scissors,
  Search,
  SearchX,
  Sparkles,
  X,
} from '../assets/work-flow-action-icons';
import { AnimatePresence, motion, useReducedMotion } from 'motion/react';
import { hubApi } from '../api/client';
import { intelligenceApi } from '../api/intelligence';
import type { EcpaNavigationIntent } from '../ecpa/EcpaWorkspace';
import { useI18n } from '../i18n';
import type { ManagedSkillItemDto, PrimaryClient, ProjectDto, WorkModeProfileDto } from '../types/api';
import { Button, IconButton } from './ui/Button';
import { EmptyState } from './ui/EmptyState';
import { useModalLayer } from './ui/modalStack';
import { FAST_EXIT_TRANSITION, SPRING_MODAL_ENTER } from './ui/motion';

export type DesktopTab =
  | 'analytics'
  | 'board'
  | 'ideas'
  | 'advisor'
  | 'ecpa'
  | 'settings';

interface PaletteItem {
  id: string;
  label: string;
  detail: string;
  searchText: string;
  kind: 'action' | 'skill' | 'project' | 'nav';
  run: () => void | Promise<void>;
}

interface CommandPaletteProps {
  open: boolean;
  onClose: () => void;
  projects: ProjectDto[];
  skills?: ManagedSkillItemDto[];
  activeProject: ProjectDto | null;
  onNavigate: (tab: DesktopTab) => void;
  onNavigateEcpa?: (intent: Omit<EcpaNavigationIntent, 'id'>) => void;
  onOpenSkillCreator?: () => void;
  onOpenClientInstructions?: (client: PrimaryClient) => void;
  onInspectSkill?: (slug: string) => void;
  onSelectProject: (project: ProjectDto) => void;
  onOpenDiscovery: () => void;
  onOpenAdvisorDrawer?: () => void;
  onOpenQuickIdea?: () => void;
  onNotice: (msg: string) => void;
}

export function CommandPalette({
  open,
  onClose,
  projects,
  skills = [],
  activeProject,
  onNavigate,
  onNavigateEcpa,
  onOpenSkillCreator,
  onOpenClientInstructions,
  onInspectSkill,
  onSelectProject,
  onOpenDiscovery,
  onOpenAdvisorDrawer,
  onOpenQuickIdea,
  onNotice,
}: CommandPaletteProps) {
  return (
    <AnimatePresence>
      {open && (
        <CommandPaletteModal
          key="command-palette-modal"
          onClose={onClose}
          projects={projects}
          skills={skills}
          activeProject={activeProject}
          onNavigate={onNavigate}
          onNavigateEcpa={onNavigateEcpa}
          onOpenSkillCreator={onOpenSkillCreator}
          onOpenClientInstructions={onOpenClientInstructions}
          onInspectSkill={onInspectSkill}
          onSelectProject={onSelectProject}
          onOpenDiscovery={onOpenDiscovery}
          onOpenAdvisorDrawer={onOpenAdvisorDrawer}
          onOpenQuickIdea={onOpenQuickIdea}
          onNotice={onNotice}
        />
      )}
    </AnimatePresence>
  );
}

function CommandPaletteModal({
  onClose,
  projects,
  skills = [],
  activeProject,
  onNavigate,
  onNavigateEcpa,
  onOpenSkillCreator,
  onOpenClientInstructions,
  onInspectSkill,
  onSelectProject,
  onOpenDiscovery,
  onOpenAdvisorDrawer,
  onOpenQuickIdea,
  onNotice,
}: Omit<CommandPaletteProps, 'open'>) {
  const { tx, statusLabel } = useI18n();
  const reduceMotion = useReducedMotion();
  const [query, setQuery] = useState('');
  const [workModes, setWorkModes] = useState<WorkModeProfileDto[]>([]);
  const [activeIdx, setActiveIdx] = useState(0);

  const dialogRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const itemRefs = useRef<(HTMLElement | null)[]>([]);
  const resultsId = useId();

  useEffect(() => {
    let mounted = true;
    void intelligenceApi
      .listWorkModes()
      .then((modes) => {
        if (mounted) setWorkModes(modes);
      })
      .catch(() => undefined);
    return () => {
      mounted = false;
    };
  }, []);

  useModalLayer('command-palette', onClose, { dialogRef, initialFocusRef: searchRef });

  const items = useMemo<PaletteItem[]>(() => {
    const rawList: Omit<PaletteItem, 'searchText'>[] = [
      {
        id: 'create-skill',
        label: tx('新建技能', 'New Skill'),
        detail: 'SKILL.md',
        kind: 'action',
        run: () => {
          onClose();
          if (onOpenSkillCreator) {
            onOpenSkillCreator();
          } else if (onNavigateEcpa) {
            onNavigateEcpa({ page: 'mcp-skills', mcpSkillsSubTab: 'workflow' });
          } else {
            onNavigate('ecpa');
          }
        },
      },
      {
        id: 'edit-chatgpt-instructions',
        label: tx('Codex 个人规则', 'Codex Rules'),
        detail: '~/.codex/AGENTS.md',
        kind: 'action',
        run: () => {
          onClose();
          if (onOpenClientInstructions) {
            onOpenClientInstructions('codex');
          } else if (onNavigateEcpa) {
            onNavigateEcpa({ page: 'mcp-skills', mcpSkillsSubTab: 'workflow' });
          } else {
            onNavigate('ecpa');
          }
        },
      },
      {
        id: 'edit-antigravity-instructions',
        label: tx('Antigravity 个人规则', 'Antigravity Rules'),
        detail: '~/.gemini/GEMINI.md',
        kind: 'action',
        run: () => {
          onClose();
          if (onOpenClientInstructions) {
            onOpenClientInstructions('antigravity');
          } else if (onNavigateEcpa) {
            onNavigateEcpa({ page: 'mcp-skills', mcpSkillsSubTab: 'workflow' });
          } else {
            onNavigate('ecpa');
          }
        },
      },
      {
        id: 'edit-claude-instructions',
        label: tx('Claude 个人规则', 'Claude Rules'),
        detail: '~/.claude/CLAUDE.md',
        kind: 'action',
        run: () => {
          onClose();
          if (onOpenClientInstructions) {
            onOpenClientInstructions('claude');
          } else if (onNavigateEcpa) {
            onNavigateEcpa({ page: 'mcp-skills', mcpSkillsSubTab: 'workflow' });
          } else {
            onNavigate('ecpa');
          }
        },
      },
      {
        id: 'discover-projects',
        label: tx('扫描本地项目', 'Discover Projects'),
        detail: tx('扫描本机 AI 会话与代码目录', 'Scan local AI sessions & repos'),
        kind: 'action',
        run: () => {
          onClose();
          onOpenDiscovery();
        },
      },
      {
        id: 'capture-idea',
        label: tx('闪记灵感', 'Capture Idea'),
        detail: tx('随手记下想法并可稍后转为项目 (Ctrl+I)', 'Quick note for later incubation (Ctrl+I)'),
        kind: 'action',
        run: () => {
          onClose();
          onOpenQuickIdea?.();
        },
      },
      {
        id: 'open-advisor-tab',
        label: tx('AI 参谋工作台', 'AI Advisor View'),
        detail: tx('工作流 · 习惯 · 技能体检 · 规则对齐', 'Workflows, Habits, Skills, Rules'),
        kind: 'nav',
        run: () => {
          onClose();
          onNavigate('advisor');
        },
      },
      {
        id: 'open-advisor-drawer',
        label: tx('AI 助手抽屉', 'AI Advisor Drawer'),
        detail: 'Ctrl+J',
        kind: 'action',
        run: () => {
          onClose();
          onOpenAdvisorDrawer?.();
        },
      },
    ];

    for (const mode of workModes) {
      rawList.push({
        id: `work-mode-${mode.id}`,
        label: `${tx('切换工作模式', 'Switch Work Mode')}: ${mode.name}`,
        detail:
          [mode.preferred_model_id || mode.preferred_backend_id, mode.is_active ? tx('当前启用', 'Active') : '']
            .filter(Boolean)
            .join(' · ') || tx('工作模式配置', 'Work mode preset'),
        kind: 'action',
        run: async () => {
          try {
            await intelligenceApi.activateWorkMode(mode.id);
            onNotice(tx(`已切换工作模式：${mode.name}`, `Activated work mode: ${mode.name}`));
          } catch (err) {
            onNotice(err instanceof Error ? err.message : tx('切换工作模式失败', 'Failed to switch work mode'));
          }
          onClose();
        },
      });
    }

    if (activeProject) {
      rawList.push(
        {
          id: 'copy-capsule',
          label: `${tx('复制交接摘要', 'Copy Handoff')}: ${activeProject.name}`,
          detail: tx('生成当前项目状态摘要，方便贴给其他 AI 接手', 'Summary for handing off to another AI'),
          kind: 'action',
          run: async () => {
            try {
              const res = await hubApi.getProjectCapsule(activeProject.id);
              await navigator.clipboard?.writeText(res.capsule_text).catch(() => undefined);
              onNotice(tx(`已复制交接摘要（${res.line_count} 行）`, `Copied handoff (${res.line_count} lines)`));
            } catch (err) {
              onNotice(err instanceof Error ? err.message : tx('复制交接摘要失败', 'Failed to copy handoff'));
            }
            onClose();
          },
        },
        {
          id: 'slim-context',
          label: `${tx('精简记忆文件', 'Slim Memory')}: ${activeProject.name}`,
          detail: tx('整理 STATUS.md / MEMORY.md，减少冗余上下文', 'Trim redundant entries in STATUS.md / MEMORY.md'),
          kind: 'action',
          run: async () => {
            try {
              const res = await hubApi.slimContext(activeProject.id, false);
              onNotice(tx(`已精简归档 ${res.archived_entries} 条历史`, `Archived ${res.archived_entries} entries`));
            } catch (err) {
              onNotice(err instanceof Error ? err.message : tx('精简记忆失败', 'Slimming failed'));
            }
            onClose();
          },
        },
      );
    }

    for (const sk of skills) {
      rawList.push({
        id: `skill-${sk.slug}`,
        label: `${tx('技能', 'Skill')}: ${sk.name}`,
        detail: sk.description.trim() || `skills/${sk.slug}/SKILL.md`,
        kind: 'skill',
        run: () => {
          onClose();
          if (onInspectSkill) {
            onInspectSkill(sk.slug);
          } else if (onNavigateEcpa) {
            onNavigateEcpa({ page: 'mcp-skills', mcpSkillsSubTab: 'workflow' });
          } else {
            onNavigate('ecpa');
          }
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
          onNavigate('board');
          onClose();
        },
      });
    }

    const navTargets: { tab: DesktopTab; label: string; detail?: string }[] = [
      { tab: 'analytics', label: tx('总览', 'Overview') },
      { tab: 'board', label: tx('项目', 'Projects') },
      { tab: 'ideas', label: tx('灵感', 'Ideas') },
      { tab: 'ecpa', label: tx('AI 模型代理', 'AI Proxy'), detail: tx('大模型接口、用量统计与统一调度', 'Model APIs, usage stats & routing') },
      { tab: 'settings', label: tx('设置', 'Settings') },
    ];
    for (const nav of navTargets) {
      rawList.push({
        id: `nav-${nav.tab}`,
        label: nav.label,
        detail: nav.detail ?? tx('视图', 'View'),
        kind: 'nav',
        run: () => {
          onNavigate(nav.tab);
          onClose();
        },
      });
    }

    const ecpaShortcuts: {
      id: string;
      label: string;
      detail: string;
      intent: Omit<EcpaNavigationIntent, 'id'>;
    }[] = [
      {
        id: 'nav-usage',
        label: tx('用量统计', 'Usage'),
        detail: tx('AI 模型代理 · 用量统计', 'AI Proxy · Usage'),
        intent: { page: 'usage', usageSubTab: 'overview' },
      },
      {
        id: 'nav-sync',
        label: tx('技能与指令', 'Skills & Instructions'),
        detail: tx('AI 模型代理 · 跨端同步', 'AI Proxy · Work Flow'),
        intent: { page: 'mcp-skills', mcpSkillsSubTab: 'workflow' },
      },
      {
        id: 'nav-sessions',
        label: tx('Agent 使用记录', 'Agent Sessions'),
        detail: tx('AI 模型代理 · 使用记录', 'AI Proxy · Usage'),
        intent: { page: 'usage', usageSubTab: 'agent-usage' },
      },
    ];
    for (const sc of ecpaShortcuts) {
      rawList.push({
        id: sc.id,
        label: sc.label,
        detail: sc.detail,
        kind: 'nav',
        run: () => {
          if (onNavigateEcpa) {
            onNavigateEcpa(sc.intent);
          } else {
            onNavigate('ecpa');
          }
          onClose();
        },
      });
    }

    const list: PaletteItem[] = rawList.map((entry) => ({
      ...entry,
      searchText: `${entry.id} ${entry.label} ${entry.detail}${entry.id === 'nav-ecpa' ? ' ecpa easycliproxyapi' : ''}`.toLowerCase(),
    }));

    const q = query.trim().toLowerCase();
    if (!q) {
      return list;
    }
    return list.filter((item) => item.searchText.includes(q));
  }, [
    activeProject,
    onClose,
    onInspectSkill,
    onNavigate,
    onNavigateEcpa,
    onNotice,
    onOpenAdvisorDrawer,
    onOpenClientInstructions,
    onOpenDiscovery,
    onOpenQuickIdea,
    onOpenSkillCreator,
    onSelectProject,
    projects,
    query,
    skills,
    statusLabel,
    tx,
    workModes,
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
        if (e.target === e.currentTarget) {
          onClose();
        }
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
              aria-label={tx('搜索项目、技能或命令', 'Search projects, skills or commands')}
              aria-autocomplete="list"
              aria-controls={resultsId}
              aria-expanded={true}
              aria-activedescendant={items.length ? resultsId + '-option-' + clampedIdx : undefined}
              value={query}
              onChange={(e) => {
                setQuery(e.target.value);
                setActiveIdx(0);
              }}
              onKeyDown={handleInputKeyDown}
              placeholder={tx('搜索项目、技能或命令…', 'Search...')}
              className="wf-input"
            />
          </div>
          {onOpenQuickIdea && (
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
              {tx('闪记灵感', 'Capture Idea')}
            </Button>
          )}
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
                  id={resultsId + '-option-' + idx}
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
                    {item.id === 'create-skill' ? (
                      <Plus className="h-4 w-4 shrink-0 text-[#2563EB]" />
                    ) : item.id.startsWith('edit-') ? (
                      <FileText className="h-4 w-4 shrink-0 text-[#059669]" />
                    ) : item.id === 'discover-projects' ? (
                      <Radar className="h-4 w-4 shrink-0 text-[#0891B2]" />
                    ) : item.id === 'capture-idea' ? (
                      <Lightbulb className="h-4 w-4 shrink-0 text-[#7C3AED]" />
                    ) : item.id === 'copy-capsule' ? (
                      <Copy className="h-4 w-4 shrink-0 text-[#059669]" />
                    ) : item.id === 'slim-context' ? (
                      <Scissors className="h-4 w-4 shrink-0 text-[#D97706]" />
                    ) : item.kind === 'skill' ? (
                      <FileCode2 className="h-4 w-4 shrink-0 text-[#7C3AED]" />
                    ) : item.kind === 'project' ? (
                      <FolderKanban className="h-4 w-4 shrink-0 text-[#2563EB]" />
                    ) : item.id === 'nav-ecpa' ? (
                      <Network className="h-4 w-4 shrink-0 text-[#0F172A]" />
                    ) : item.id === 'nav-sync' ? (
                      <Sparkles className="h-4 w-4 shrink-0 text-[#2563EB]" />
                    ) : item.id === 'nav-usage' ? (
                      <Activity className="h-4 w-4 shrink-0 text-[#059669]" />
                    ) : item.id === 'nav-sessions' ? (
                      <Search className="h-4 w-4 shrink-0 text-[#0891B2]" />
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
              <kbd className="wf-palette__key">
                ↑↓
              </kbd>
              <span>{tx('切换', 'Navigate')}</span>
            </span>
            <span className="inline-flex items-center gap-1">
              <kbd className="wf-palette__key">
                ↵
              </kbd>
              <span>{tx('执行', 'Run')}</span>
            </span>
          </div>
          <span className="inline-flex items-center gap-1">
            <kbd className="wf-palette__key">
              Esc
            </kbd>
            <span>{tx('关闭', 'Close')}</span>
          </span>
        </div>
      </motion.div>
    </motion.div>
  );
}
