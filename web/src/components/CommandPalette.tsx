import { useEffect, useMemo, useRef, useState, type FormEvent, type KeyboardEvent } from 'react';
import {
  Activity,
  ArrowRight,
  Bot,
  Copy,
  FileCode2,
  FileText,
  FolderKanban,
  Lightbulb,
  Plus,
  Radar,
  Scissors,
  Search,
  Sparkles,
  X,
} from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import { hubApi } from '../api/client';
import { OssAccountTreeIcon } from '../assets/oss-icons';
import type { EcpaNavigationIntent } from '../ecpa/EcpaWorkspace';
import { useI18n } from '../i18n';
import type { ManagedSkillItemDto, PrimaryClient, ProjectDto } from '../types/api';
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
  onOpenMiniHud?: () => void;
  onIdeasChanged: () => void;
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
  onOpenMiniHud,
  onIdeasChanged,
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
          onOpenMiniHud={onOpenMiniHud}
          onIdeasChanged={onIdeasChanged}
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
  onOpenMiniHud,
  onIdeasChanged,
  onNotice,
}: Omit<CommandPaletteProps, 'open'>) {
  const { tx, statusLabel } = useI18n();
  const [query, setQuery] = useState('');
  const [captureMode, setCaptureMode] = useState(false);
  const [ideaContent, setIdeaContent] = useState('');
  const [ideaProjectId, setIdeaProjectId] = useState('');
  const [submitting, setSubmitting] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [activeIdx, setActiveIdx] = useState(0);

  const searchRef = useRef<HTMLInputElement>(null);
  const captureRef = useRef<HTMLTextAreaElement>(null);
  const itemRefs = useRef<(HTMLElement | null)[]>([]);

  useEffect(() => {
    if (captureMode) {
      captureRef.current?.focus();
    } else {
      searchRef.current?.focus();
    }
  }, [captureMode]);

  useModalLayer('command-palette', onClose);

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
        label: tx('ChatGPT 指令', 'ChatGPT Rules'),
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
        label: tx('Antigravity 指令', 'Antigravity Rules'),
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
        label: tx('Claude 指令', 'Claude Rules'),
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
        label: tx('扫描项目', 'Discover Projects'),
        detail: tx('本地工程', 'Local workspaces'),
        kind: 'action',
        run: () => {
          onClose();
          onOpenDiscovery();
        },
      },
      {
        id: 'capture-idea',
        label: tx('闪记灵感', 'Capture Idea'),
        detail: tx('快速记录', 'Quick note'),
        kind: 'action',
        run: () => {
          setCaptureMode(true);
          setErrorMsg(null);
        },
      },
      {
        id: 'open-advisor-tab',
        label: tx('AI 参谋工作台', 'AI Advisor View'),
        detail: tx('习惯 · 技能口碑 · 指令审计 · 复盘', 'Habits, Skills, Rules, Retro'),
        kind: 'nav',
        run: () => {
          onClose();
          onNavigate('advisor');
        },
      },
      {
        id: 'open-advisor-drawer',
        label: tx('AI 只读参谋抽屉', 'AI Advisor Drawer'),
        detail: 'Ctrl+J',
        kind: 'action',
        run: () => {
          onClose();
          onOpenAdvisorDrawer?.();
        },
      },
      {
        id: 'open-mini-hud',
        label: tx('迷你控制台 HUD', 'Mini HUD'),
        detail: 'Ctrl+Shift+Space',
        kind: 'action',
        run: () => {
          onClose();
          onOpenMiniHud?.();
        },
      },
    ];

    if (activeProject) {
      rawList.push(
        {
          id: 'copy-capsule',
          label: `${tx('复制胶囊', 'Copy Capsule')}: ${activeProject.name}`,
          detail: tx('上下文胶囊', 'Handoff capsule'),
          kind: 'action',
          run: async () => {
            try {
              const res = await hubApi.getProjectCapsule(activeProject.id);
              await navigator.clipboard?.writeText(res.capsule_text).catch(() => undefined);
              onNotice(tx(`已复制胶囊（${res.line_count} 行）`, `Copied capsule (${res.line_count} lines)`));
            } catch (err) {
              onNotice(err instanceof Error ? err.message : tx('复制胶囊失败', 'Failed to copy capsule'));
            }
            onClose();
          },
        },
        {
          id: 'slim-context',
          label: `${tx('归档上下文', 'Slim Context')}: ${activeProject.name}`,
          detail: 'STATUS.md / MEMORY.md',
          kind: 'action',
          run: async () => {
            try {
              const res = await hubApi.slimContext(activeProject.id, false);
              onNotice(tx(`已归档 ${res.archived_entries} 条历史`, `Archived ${res.archived_entries} entries`));
            } catch (err) {
              onNotice(err instanceof Error ? err.message : tx('瘦身归档失败', 'Slimming failed'));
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
      { tab: 'ecpa', label: 'EasyCLIProxyAPI', detail: tx('代理、用量、技能与会话控制台', 'Proxy, usage, skills & sessions console') },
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
        detail: 'EasyCLIProxyAPI · Usage',
        intent: { page: 'usage', usageSubTab: 'overview' },
      },
      {
        id: 'nav-sync',
        label: tx('技能与指令', 'Skills & Instructions'),
        detail: 'EasyCLIProxyAPI · Work Flow',
        intent: { page: 'mcp-skills', mcpSkillsSubTab: 'workflow' },
      },
      {
        id: 'nav-sessions',
        label: tx('Agent 使用记录', 'Agent Sessions'),
        detail: 'EasyCLIProxyAPI · Usage',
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
      searchText: `${entry.id} ${entry.label} ${entry.detail}`.toLowerCase(),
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
    onOpenMiniHud,
    onOpenSkillCreator,
    onSelectProject,
    projects,
    query,
    skills,
    statusLabel,
    tx,
  ]);

  const clampedIdx = items.length === 0 ? 0 : Math.min(activeIdx, items.length - 1);

  useEffect(() => {
    itemRefs.current[clampedIdx]?.scrollIntoView({ block: 'nearest' });
  }, [clampedIdx]);

  const handleInputKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      if (items.length > 0) {
        setActiveIdx((prev) => (prev + 1) % items.length);
      }
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      if (items.length > 0) {
        setActiveIdx((prev) => (prev - 1 + items.length) % items.length);
      }
    } else if (e.key === 'Enter' && items.length > 0) {
      e.preventDefault();
      void items[clampedIdx]?.run();
    }
  };

  const handleCaptureSubmit = async (e: FormEvent) => {
    e.preventDefault();
    const trimmed = ideaContent.trim();
    if (!trimmed) {
      setErrorMsg(tx('请输入灵感内容', 'Enter idea content first'));
      return;
    }
    setSubmitting(true);
    setErrorMsg(null);
    try {
      await hubApi.createIdea({
        content: trimmed,
        project_id: ideaProjectId || null,
        source: 'palette',
      });
      onIdeasChanged();
      onNotice(tx('灵感已闪记', 'Idea captured'));
      onClose();
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : tx('保存灵感失败', 'Failed to capture idea'));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1, transition: { duration: 0.14 } }}
      exit={{ opacity: 0, transition: FAST_EXIT_TRANSITION }}
      className="fixed inset-0 z-[1050] flex items-start justify-center bg-[#0F172A]/45 px-4 pt-16 sm:pt-24"
      onClick={(e) => {
        if (e.target === e.currentTarget) {
          onClose();
        }
      }}
    >
      <motion.div
        data-testid="command-palette"
        role="dialog"
        aria-modal="true"
        aria-label={tx('命令面板', 'Command palette')}
        initial={{ opacity: 0, scale: 0.96, y: -8 }}
        animate={{ opacity: 1, scale: 1, y: 0, transition: SPRING_MODAL_ENTER }}
        exit={{ opacity: 0, scale: 0.97, y: -4, transition: FAST_EXIT_TRANSITION }}
        className="w-full max-w-xl rounded-2xl border border-[#CBD5E1] bg-white shadow-[0_24px_60px_-16px_rgb(15_23_42/0.25)] overflow-hidden"
      >
        <div className="flex items-center gap-2.5 border-b border-[#E3E8F0] px-4 py-3.5">
          <Search className="h-4 w-4 shrink-0 text-[#2563EB]" />
          <input
            ref={searchRef}
            type="text"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setActiveIdx(0);
            }}
            onKeyDown={handleInputKeyDown}
            placeholder={tx('搜索项目、技能或命令…', 'Search...')}
            className="min-w-0 flex-1 bg-transparent text-[14.5px] text-[#0F172A] placeholder:text-[#526074] focus:outline-none"
          />
          <button
            type="button"
            data-testid="palette-capture-idea"
            onClick={() => {
              setCaptureMode((prev) => !prev);
              setErrorMsg(null);
            }}
            className="tactile-press inline-flex items-center gap-1 rounded-lg border border-[#BFDBFE] bg-[#EFF6FF] px-2.5 py-1 text-[12.5px] font-semibold text-[#1D4ED8] hover:bg-[#DBEAFE]"
          >
            <Lightbulb className="h-3.5 w-3.5" />
            <span>{tx('闪记灵感', 'Capture Idea')}</span>
          </button>
          <button
            type="button"
            onClick={onClose}
            aria-label={tx('关闭', 'Close')}
            className="tactile-press rounded-lg p-1.5 text-[#526074] hover:bg-[#F1F4F9] hover:text-[#0F172A]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {captureMode && (
          <form
            onSubmit={handleCaptureSubmit}
            className="border-b border-[#E3E8F0] bg-[#F8FAFC] p-4 space-y-3"
          >
            <textarea
              ref={captureRef}
              data-testid="quick-capture-input"
              rows={2}
              value={ideaContent}
              onChange={(e) => setIdeaContent(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' && !e.shiftKey) {
                  e.preventDefault();
                  if (ideaContent.trim() && !submitting) {
                    e.currentTarget.form?.requestSubmit();
                  }
                }
              }}
              placeholder={tx('写下你的灵感…', 'Write your idea...')}
              className="rubber-input w-full resize-y rounded-lg border border-[#D6DCE6] bg-white px-3 py-2 text-[14px] text-[#0F172A] placeholder:text-[#526074] focus:outline-none"
            />
            <div className="flex items-center justify-between gap-2">
              <select
                aria-label={tx('关联项目', 'Linked project')}
                value={ideaProjectId}
                onChange={(e) => setIdeaProjectId(e.target.value)}
                className="min-w-0 flex-1 rounded-lg border border-[#D6DCE6] bg-white px-2.5 py-1.5 text-[13px] text-[#0F172A] sm:max-w-xs focus:border-[#2563EB] focus:outline-none"
              >
                <option value="">{tx('通用', 'General')}</option>
                {projects.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                  </option>
                ))}
              </select>
              <button
                type="submit"
                data-testid="quick-capture-submit"
                disabled={!ideaContent.trim() || submitting}
                className="tactile-press shrink-0 rounded-lg border border-[#1D4ED8] bg-[#2563EB] px-4 py-1.5 text-[13px] font-semibold text-white shadow-[var(--shadow-btn-primary)] hover:bg-[#1D4ED8] disabled:pointer-events-none disabled:bg-[#E5E9F0] disabled:border-[#D8DEE8] disabled:text-[#64748B] disabled:shadow-none"
              >
                {submitting ? tx('保存中…', 'Saving...') : tx('保存', 'Save')}
              </button>
            </div>
            {errorMsg && (
              <div className="text-[13px] text-[#BE123C]">{errorMsg}</div>
            )}
          </form>
        )}

        <div role="listbox" className="max-h-80 overflow-y-auto divide-y divide-[#EEF2F7]">
          {items.length === 0 ? (
            <div className="px-4 py-7 text-center text-[13px] text-[#64748B]">
              {tx('无匹配结果', 'No results')}
            </div>
          ) : (
            items.map((item, idx) => {
              const selected = idx === clampedIdx;
              return (
                <div
                  key={item.id}
                  ref={(el) => {
                    itemRefs.current[idx] = el;
                  }}
                  role="option"
                  aria-selected={selected}
                  tabIndex={-1}
                  title={`${item.label} — ${item.detail}`}
                  onMouseEnter={() => setActiveIdx(idx)}
                  onClick={() => void item.run()}
                  className={`relative w-full cursor-pointer flex items-center justify-between gap-3 px-4 py-2.5 text-left transition-colors duration-100 ${
                    selected ? 'bg-[#EFF6FF]/90' : 'bg-white hover:bg-[#F8FAFD]'
                  }`}
                >
                  <span
                    aria-hidden="true"
                    className={`absolute left-0 top-1.5 bottom-1.5 w-1 rounded-r bg-gradient-to-b from-[#2563EB] to-[#06B6D4] transition-[opacity,transform] duration-100 ease-out ${
                      selected ? 'opacity-100 scale-y-100' : 'opacity-0 scale-y-50'
                    }`}
                  />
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
                      <OssAccountTreeIcon className="h-4 w-4 shrink-0 text-[#0F172A]" />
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
                </div>
              );
            })
          )}
        </div>

        <div className="flex items-center justify-between border-t border-[#E6EDF7] bg-[#F8FAFD] px-3.5 py-2 text-[12px] text-[#64748B]">
          <div className="flex items-center gap-3">
            <span className="inline-flex items-center gap-1">
              <kbd className="rounded border border-[#CBD5E1] bg-white px-1.5 py-0.5 font-mono text-[11px] text-[#0F172A]">
                ↑↓
              </kbd>
              <span>{tx('切换', 'Navigate')}</span>
            </span>
            <span className="inline-flex items-center gap-1">
              <kbd className="rounded border border-[#CBD5E1] bg-white px-1.5 py-0.5 font-mono text-[11px] text-[#0F172A]">
                ↵
              </kbd>
              <span>{tx('执行', 'Run')}</span>
            </span>
          </div>
          <span className="inline-flex items-center gap-1">
            <kbd className="rounded border border-[#CBD5E1] bg-white px-1.5 py-0.5 font-mono text-[11px] text-[#0F172A]">
              Esc
            </kbd>
            <span>{tx('关闭', 'Close')}</span>
          </span>
        </div>
      </motion.div>
    </motion.div>
  );
}
