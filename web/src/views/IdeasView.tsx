import {
  useCallback,
  useDeferredValue,
  useEffect,
  useMemo,
  useRef,
  useState,
  type FormEvent,
  type ReactElement,
} from 'react';
import {
  Archive,
  ArchiveRestore,
  ChevronDown,
  ChevronUp,
  ClipboardCopy,
  Copy,
  FolderKanban,
  Lightbulb,
  Plus,
  Search,
  Sparkles,
  Tag,
  Trash2,
  X,
} from '../assets/work-flow-action-icons';
import { toast } from 'sonner';
import { ApiClientError, hubApi } from '../api/client';
import { IdeaStatusBadge } from '../components/StatusBadge';
import { Button, IconButton, MorphButton } from '../components/ui/Button';
import { EmptyState } from '../components/ui/EmptyState';
import { FormField } from '../components/ui/FormField';
import { ViewSkeleton } from '../components/ui/Skeleton';
import { useCardStagger } from '../components/ui/motion';
import { useFieldShake } from '../hooks/useFieldShake';
import { useI18n } from '../i18n';
import {
  IDEA_MAIN_DRAFT_KEY,
  IDEA_PROJECT_AUTO,
  cancelPendingIdeaDelete,
  clearIdeaDraft,
  flushAllPendingIdeaDeletes,
  getCachedIdeas,
  getPendingIdeaDeleteIds,
  loadIdeaDraft,
  saveIdeaDraft,
  scheduleDelayedIdeaDelete,
  setCachedIdeas,
  type ProjectSummary,
} from '../lib/ideasDraft';
import type { IdeaDto, IdeaStatus } from '../types/api';

export interface IdeasViewProps {
  projects: ProjectSummary[];
  onRefreshProjects: () => void;
  initialProjectId?: string | null;
  onClearInitialProject?: () => void;
}

function isEditableElement(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  const tag = target.tagName;
  if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return true;
  return target.isContentEditable;
}

function parseIdeaTitleAndBody(raw: string): { title: string; body: string } {
  const lines = raw.split(/\r?\n/);
  const firstLine = (lines[0] ?? '').trim();
  const title = firstLine.length > 96 ? `${firstLine.slice(0, 96)}…` : firstLine || raw.slice(0, 96);
  return { title, body: raw };
}

function parseTagsInput(raw: string): string[] {
  const seen = new Set<string>();
  const result: string[] = [];
  for (const token of raw.split(/[,\s]+/)) {
    const cleaned = token.replace(/^#/, '').trim();
    if (!cleaned || seen.has(cleaned.toLowerCase())) continue;
    seen.add(cleaned.toLowerCase());
    result.push(cleaned);
  }
  return result;
}

export function IdeasView({
  projects,
  onRefreshProjects,
  initialProjectId,
  onClearInitialProject,
}: IdeasViewProps): ReactElement {
  const { tx, ideaStatusLabel } = useI18n();

  const cachedOnMount = useMemo(() => getCachedIdeas(), []);
  const draftOnMount = useMemo(() => loadIdeaDraft(IDEA_MAIN_DRAFT_KEY), []);

  const [ideas, setIdeas] = useState<IdeaDto[]>(() => {
    if (!cachedOnMount) return [];
    const pending = getPendingIdeaDeleteIds();
    return pending.size > 0
      ? cachedOnMount.filter((item) => !pending.has(item.id))
      : cachedOnMount;
  });
  const [initialLoading, setInitialLoading] = useState(() => cachedOnMount === null);

  const [content, setContent] = useState(() => draftOnMount?.content ?? '');
  const [selectedProjectId, setSelectedProjectId] = useState(
    () => draftOnMount?.projectId ?? IDEA_PROJECT_AUTO,
  );
  const [draftSaved, setDraftSaved] = useState(() => Boolean(draftOnMount?.content));
  const [addStatus, setAddStatus] = useState<'idle' | 'loading' | 'success'>('idle');
  const [reclassifyingIds, setReclassifyingIds] = useState<Set<string>>(() => new Set());

  const [search, setSearch] = useState('');
  const deferredSearch = useDeferredValue(search);
  const [statusFilter, setStatusFilter] = useState<'all' | IdeaStatus>('all');
  const [projectFilter, setProjectFilter] = useState<string>('all'); // 'all' | 'general' | projectId

  const [editingTagsId, setEditingTagsId] = useState<string | null>(null);
  const [tagsDraft, setTagsDraft] = useState('');
  const [expandedIds, setExpandedIds] = useState<Set<string>>(() => new Set());

  const captureInputRef = useRef<HTMLTextAreaElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const tagsInputRef = useRef<HTMLInputElement>(null);
  const tagsTriggerIdRef = useRef<string | null>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const seqRef = useRef(0);
  const mountedRef = useRef(true);

  const { triggerError, clearError, fieldClass, errorMessage } = useFieldShake<'content'>();
  useCardStagger(listRef, '.idea-card', `${statusFilter}-${projectFilter}`);

  // Helper to update ideas state and SWR cache in lockstep
  const updateIdeasState = useCallback(
    (updater: (prev: IdeaDto[]) => IdeaDto[]) => {
      setIdeas((prev) => {
        const next = updater(prev);
        setCachedIdeas(next);
        return next;
      });
    },
    [],
  );

  // Monotonic SWR fetch
  const fetchIdeas = useCallback(async () => {
    const reqSeq = ++seqRef.current;
    try {
      const remote = await hubApi.listIdeas();
      if (!mountedRef.current || reqSeq !== seqRef.current) return;
      const pending = getPendingIdeaDeleteIds();
      const visible =
        pending.size > 0 ? remote.filter((item) => !pending.has(item.id)) : remote;
      setIdeas(visible);
      setCachedIdeas(visible);
    } catch (err) {
      if (!mountedRef.current || reqSeq !== seqRef.current) return;
      if (getCachedIdeas() === null) {
        toast.error(
          err instanceof Error ? err.message : tx('加载灵感失败', 'Failed to load ideas'),
        );
      }
    } finally {
      if (mountedRef.current && reqSeq === seqRef.current) {
        setInitialLoading(false);
      }
    }
  }, [tx]);

  useEffect(() => {
    mountedRef.current = true;
    void fetchIdeas();
    return () => {
      mountedRef.current = false;
      flushAllPendingIdeaDeletes();
    };
  }, [fetchIdeas]);

  // Apply deep-linked initialProjectId filter when navigated from Overview
  useEffect(() => {
    if (!initialProjectId) return;
    setProjectFilter(initialProjectId);
    if (!selectedProjectId || selectedProjectId === IDEA_PROJECT_AUTO) {
      setSelectedProjectId(initialProjectId);
    }
    onClearInitialProject?.();
  }, [initialProjectId, onClearInitialProject, selectedProjectId]);

  // Keep selectedProjectId & projectFilter valid if projects list changes
  useEffect(() => {
    if (
      selectedProjectId &&
      selectedProjectId !== IDEA_PROJECT_AUTO &&
      !projects.some((p) => p.id === selectedProjectId)
    ) {
      setSelectedProjectId(IDEA_PROJECT_AUTO);
    }
  }, [projects, selectedProjectId]);

  useEffect(() => {
    if (
      projectFilter !== 'all' &&
      projectFilter !== 'general' &&
      !projects.some((p) => p.id === projectFilter)
    ) {
      setProjectFilter('all');
    }
  }, [projects, projectFilter]);

  // Auto-save composer draft to localStorage
  useEffect(() => {
    const saved = saveIdeaDraft(IDEA_MAIN_DRAFT_KEY, {
      content,
      projectId: selectedProjectId,
    });
    setDraftSaved(saved && content.trim().length > 0);
  }, [content, selectedProjectId]);

  useEffect(() => {
    if (addStatus !== 'success') return;
    const t = window.setTimeout(() => setAddStatus('idle'), 1200);
    return () => window.clearTimeout(t);
  }, [addStatus]);

  useEffect(() => {
    if (editingTagsId) {
      tagsInputRef.current?.focus();
    } else if (tagsTriggerIdRef.current) {
      document.getElementById(tagsTriggerIdRef.current)?.focus();
      tagsTriggerIdRef.current = null;
    }
  }, [editingTagsId]);

  // Keyboard shortcuts: `/` focuses search, `Esc` closes tag editor or clears search
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === '/' && !e.ctrlKey && !e.metaKey && !e.altKey && !isEditableElement(e.target)) {
        e.preventDefault();
        searchInputRef.current?.focus();
        searchInputRef.current?.select();
        return;
      }
      if (e.key === 'Escape') {
        if (editingTagsId) {
          e.preventDefault();
          setEditingTagsId(null);
          return;
        }
        if (
          search &&
          (document.activeElement === searchInputRef.current || !isEditableElement(e.target))
        ) {
          e.preventDefault();
          setSearch('');
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [editingTagsId, search]);

  const projectById = useMemo(() => {
    const map = new Map<string, ProjectSummary>();
    for (const p of projects) {
      map.set(p.id, p);
    }
    return map;
  }, [projects]);

  const hasIncubated = useMemo(
    () => ideas.some((item) => item.status === 'incubated'),
    [ideas],
  );

  const filterKeys = useMemo<('all' | IdeaStatus)[]>(
    () =>
      hasIncubated
        ? ['all', 'inbox', 'incubated', 'archived']
        : ['all', 'inbox', 'archived'],
    [hasIncubated],
  );

  useEffect(() => {
    if (statusFilter === 'incubated' && !hasIncubated) {
      setStatusFilter('all');
    }
  }, [hasIncubated, statusFilter]);

  const projectPillCounts = useMemo(() => {
    let generalCount = 0;
    const byProject = new Map<string, number>();
    for (const idea of ideas) {
      const pid = idea.project_id ?? null;
      if (!pid) {
        generalCount += 1;
      } else {
        byProject.set(pid, (byProject.get(pid) ?? 0) + 1);
      }
    }
    return { generalCount, byProject };
  }, [ideas]);

  const pillProjects = useMemo(() => {
    const withIdeas = projects.filter((p) => (projectPillCounts.byProject.get(p.id) ?? 0) > 0);
    const others = projects.filter((p) => (projectPillCounts.byProject.get(p.id) ?? 0) === 0);
    const combined = [...withIdeas, ...others.slice(0, Math.max(0, 6 - withIdeas.length))];
    return combined.sort(
      (a, b) =>
        (projectPillCounts.byProject.get(b.id) ?? 0) -
        (projectPillCounts.byProject.get(a.id) ?? 0),
    );
  }, [projects, projectPillCounts.byProject]);

  const filtered = useMemo(() => {
    const q = deferredSearch.trim().toLowerCase();
    return ideas.filter((idea) => {
      if (statusFilter !== 'all' && idea.status !== statusFilter) return false;
      if (projectFilter === 'general' && idea.project_id) return false;
      if (
        projectFilter !== 'all' &&
        projectFilter !== 'general' &&
        idea.project_id !== projectFilter
      ) {
        return false;
      }
      if (!q) return true;
      return (
        idea.title.toLowerCase().includes(q) ||
        idea.body.toLowerCase().includes(q) ||
        (idea.project_name ?? '').toLowerCase().includes(q) ||
        idea.tags.some((t) => t.toLowerCase().includes(q))
      );
    });
  }, [deferredSearch, ideas, projectFilter, statusFilter]);

  const hasActiveFilter = Boolean(search.trim()) || statusFilter !== 'all' || projectFilter !== 'all';

  const toggleExpanded = (ideaId: string) => {
    setExpandedIds((prev) => {
      const next = new Set(prev);
      if (next.has(ideaId)) next.delete(ideaId);
      else next.add(ideaId);
      return next;
    });
  };

  const rawIdeaCopyText = (idea: IdeaDto): string => {
    const title = idea.title.trim();
    const body = idea.body.trim();
    if (!body || body === title) return title || body;
    if (title && body.startsWith(title)) return body;
    return title ? `${title}\n\n${body}` : body;
  };

  const contextIdeaCopyText = (idea: IdeaDto, linkedProject: ProjectSummary | null): string => {
    const raw = rawIdeaCopyText(idea);
    const lines: string[] = [];
    const projName = linkedProject?.name || idea.project_name;
    if (projName) lines.push(`${tx('项目', 'Project')}: ${projName}`);
    if (linkedProject?.local_path) lines.push(`${tx('目录', 'Dir')}: ${linkedProject.local_path}`);
    if (linkedProject?.next_action) {
      lines.push(`${tx('验收 / 下一步', 'Next / Criteria')}: ${linkedProject.next_action}`);
    }
    if (idea.tags.length > 0) {
      lines.push(`${tx('标签', 'Tags')}: ${idea.tags.map((t) => `#${t}`).join(' ')}`);
    }
    return lines.length > 0 ? `${lines.join('\n')}\n---\n${raw}` : raw;
  };

  const handleCopyIdea = async (text: string, notice: string) => {
    try {
      if (!navigator.clipboard?.writeText) {
        throw new Error('clipboard unavailable');
      }
      await navigator.clipboard.writeText(text);
      toast.success(notice);
    } catch {
      toast.error(tx('复制失败，请检查剪贴板权限', 'Clipboard copy failed'));
    }
  };

  const handleClearDraft = () => {
    setContent('');
    setSelectedProjectId(IDEA_PROJECT_AUTO);
    clearIdeaDraft(IDEA_MAIN_DRAFT_KEY);
    setDraftSaved(false);
    clearError('content');
    captureInputRef.current?.focus();
  };

  // Optimistic create (<16ms insert, reconcile server ID on resolve, rollback on error)
  const handleCreate = async (e: FormEvent) => {
    e.preventDefault();
    if (addStatus === 'loading') return;
    const trimmed = content.trim();
    if (!trimmed) {
      const msg = tx('请先写下你的灵感内容', 'Please enter your idea');
      triggerError('content', msg);
      captureInputRef.current?.focus();
      return;
    }

    clearError('content');
    const isAutoProject = selectedProjectId === IDEA_PROJECT_AUTO;
    const explicitProjectId = !isAutoProject && selectedProjectId ? selectedProjectId : null;
    const linkedProject = explicitProjectId ? projectById.get(explicitProjectId) ?? null : null;
    const tempId = `temp-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
    const nowIso = new Date().toISOString();
    const { title, body } = parseIdeaTitleAndBody(trimmed);

    const optimisticIdea: IdeaDto = {
      id: tempId,
      title,
      body,
      tags: [],
      project_hint: linkedProject?.name ?? null,
      project_id: explicitProjectId,
      project_name: linkedProject?.name ?? null,
      source: 'desktop',
      source_device: null,
      remote_seq: null,
      status: 'inbox',
      incubated_project_id: null,
      created_at: nowIso,
      updated_at: nowIso,
    };

    const previousContent = content;
    const previousProjectId = selectedProjectId;

    // Instant optimistic insert
    updateIdeasState((prev) => [optimisticIdea, ...prev]);
    setContent('');
    clearIdeaDraft(IDEA_MAIN_DRAFT_KEY);
    setDraftSaved(false);
    setAddStatus('loading');

    try {
      const created = await hubApi.createIdea({
        content: trimmed,
        project_id: explicitProjectId,
        auto_match_project: isAutoProject,
        project_hint: linkedProject?.name,
        source: 'desktop',
      });
      if (!mountedRef.current) return;
      updateIdeasState((prev) =>
        prev.map((item) => (item.id === tempId ? created : item)),
      );
      setAddStatus('success');
      if (isAutoProject) {
        toast.success(
          created.project_name
            ? tx(
                `Decisions 已归类到「${created.project_name}」`,
                `Decisions matched "${created.project_name}"`,
              )
            : tx('灵感已记录（通用）', 'Idea added (General)'),
        );
      } else {
        toast.success(
          linkedProject
            ? tx(`已记入「${linkedProject.name}」`, `Added to "${linkedProject.name}"`)
            : tx('灵感已记录（通用）', 'Idea added (General)'),
        );
      }
      onRefreshProjects();
    } catch (err) {
      if (!mountedRef.current) return;
      // Rollback optimistic insert and restore user text
      updateIdeasState((prev) => prev.filter((item) => item.id !== tempId));
      setContent(previousContent);
      setSelectedProjectId(previousProjectId);
      setAddStatus('idle');
      toast.error(
        err instanceof Error ? err.message : tx('创建灵感失败', 'Failed to create idea'),
      );
    }
  };

  // Optimistic tag save with rollback on error
  const handleSaveTags = async (idea: IdeaDto, e: FormEvent) => {
    e.preventDefault();
    if (idea.id.startsWith('temp-')) return;
    const nextTags = parseTagsInput(tagsDraft);
    const prevTags = idea.tags;

    setEditingTagsId(null);
    setTagsDraft('');
    updateIdeasState((prev) =>
      prev.map((item) => (item.id === idea.id ? { ...item, tags: nextTags } : item)),
    );

    try {
      const updated = await hubApi.updateIdea(idea.id, { tags: nextTags });
      if (!mountedRef.current) return;
      updateIdeasState((prev) =>
        prev.map((item) => (item.id === idea.id ? updated : item)),
      );
      toast.success(tx('标签已更新', 'Tags updated'));
    } catch (err) {
      if (!mountedRef.current) return;
      updateIdeasState((prev) =>
        prev.map((item) => (item.id === idea.id ? { ...item, tags: prevTags } : item)),
      );
      toast.error(
        err instanceof Error ? err.message : tx('更新标签失败', 'Failed to update tags'),
      );
    }
  };

  // Optimistic single-tag remove with rollback on error
  const handleRemoveTag = async (idea: IdeaDto, tagToRemove: string) => {
    if (idea.id.startsWith('temp-')) return;
    const prevTags = idea.tags;
    const nextTags = prevTags.filter((t) => t !== tagToRemove);

    updateIdeasState((prev) =>
      prev.map((item) => (item.id === idea.id ? { ...item, tags: nextTags } : item)),
    );

    try {
      const updated = await hubApi.updateIdea(idea.id, { tags: nextTags });
      if (!mountedRef.current) return;
      updateIdeasState((prev) =>
        prev.map((item) => (item.id === idea.id ? updated : item)),
      );
    } catch (err) {
      if (!mountedRef.current) return;
      updateIdeasState((prev) =>
        prev.map((item) => (item.id === idea.id ? { ...item, tags: prevTags } : item)),
      );
      toast.error(
        err instanceof Error ? err.message : tx('移除标签失败', 'Failed to remove tag'),
      );
    }
  };

  // Optimistic project rebind (or Decisions auto-classification) with rollback on error
  const handleRebindProject = async (idea: IdeaDto, nextProjectId: string) => {
    if (idea.id.startsWith('temp-')) return;
    if (nextProjectId === IDEA_PROJECT_AUTO) {
      setReclassifyingIds((prev) => {
        const next = new Set(prev);
        next.add(idea.id);
        return next;
      });
      try {
        const updated = await hubApi.updateIdea(idea.id, {
          auto_match_project: true,
        });
        if (!mountedRef.current) return;
        updateIdeasState((prev) =>
          prev.map((item) => (item.id === idea.id ? updated : item)),
        );
        toast.success(
          updated.project_name
            ? tx(
                `Decisions 已归类到「${updated.project_name}」`,
                `Decisions matched "${updated.project_name}"`,
              )
            : tx('Decisions 未找到高置信度项目，保持通用', 'No high-confidence match; kept as General'),
        );
        onRefreshProjects();
      } catch (err) {
        if (!mountedRef.current) return;
        if (err instanceof ApiClientError && err.code === 'decisions_not_configured') {
          toast.error(
            tx(
              '请先在「连接」页配置 Gemini Decisions API Key',
              'Configure Gemini Decisions API key in Connections first',
            ),
          );
        } else {
          toast.error(
            err instanceof Error ? err.message : tx('Decisions 判别失败', 'Decisions matching failed'),
          );
        }
      } finally {
        if (mountedRef.current) {
          setReclassifyingIds((prev) => {
            const next = new Set(prev);
            next.delete(idea.id);
            return next;
          });
        }
      }
      return;
    }

    const prevProjectId = idea.project_id ?? null;
    const prevProjectName = idea.project_name ?? null;
    const target = nextProjectId ? projectById.get(nextProjectId) ?? null : null;

    updateIdeasState((prev) =>
      prev.map((item) =>
        item.id === idea.id
          ? {
              ...item,
              project_id: nextProjectId || null,
              project_name: target?.name ?? null,
            }
          : item,
      ),
    );

    try {
      const updated = await hubApi.updateIdea(idea.id, {
        project_id: nextProjectId || null,
      });
      if (!mountedRef.current) return;
      updateIdeasState((prev) =>
        prev.map((item) => (item.id === idea.id ? updated : item)),
      );
      toast.success(
        target
          ? tx(`已关联「${target.name}」`, `Linked to "${target.name}"`)
          : tx('已设为通用灵感', 'Set to General'),
      );
    } catch (err) {
      if (!mountedRef.current) return;
      updateIdeasState((prev) =>
        prev.map((item) =>
          item.id === idea.id
            ? { ...item, project_id: prevProjectId, project_name: prevProjectName }
            : item,
        ),
      );
      toast.error(
        err instanceof Error ? err.message : tx('关联项目失败', 'Failed to link project'),
      );
    }
  };

  // Optimistic archive / restore with rollback on error
  const handleArchive = async (idea: IdeaDto) => {
    if (idea.id.startsWith('temp-')) return;
    const prevStatus = idea.status;
    const nextStatus: IdeaStatus = prevStatus === 'archived' ? 'inbox' : 'archived';

    updateIdeasState((prev) =>
      prev.map((item) => (item.id === idea.id ? { ...item, status: nextStatus } : item)),
    );

    try {
      const updated = await hubApi.updateIdea(idea.id, { status: nextStatus });
      if (!mountedRef.current) return;
      updateIdeasState((prev) =>
        prev.map((item) => (item.id === idea.id ? updated : item)),
      );
      toast.success(
        nextStatus === 'archived'
          ? tx('已归档', 'Archived')
          : tx('已恢复', 'Restored'),
      );
    } catch (err) {
      if (!mountedRef.current) return;
      updateIdeasState((prev) =>
        prev.map((item) => (item.id === idea.id ? { ...item, status: prevStatus } : item)),
      );
      toast.error(err instanceof Error ? err.message : tx('更新失败', 'Update failed'));
    }
  };

  // Optimistic delete with 5s Undo toast (no blocking confirm())
  const handleDelete = (idea: IdeaDto) => {
    if (idea.id.startsWith('temp-')) return;
    const originalIndex = ideas.findIndex((item) => item.id === idea.id);
    if (originalIndex === -1) return;

    if (editingTagsId === idea.id) {
      setEditingTagsId(null);
    }

    updateIdeasState((prev) => prev.filter((item) => item.id !== idea.id));

    scheduleDelayedIdeaDelete(
      idea,
      async (ideaId) => {
        try {
          await hubApi.deleteIdea(ideaId);
          onRefreshProjects();
        } catch (err) {
          if (!mountedRef.current) return;
          updateIdeasState((prev) => {
            if (prev.some((i) => i.id === idea.id)) return prev;
            const next = [...prev];
            next.splice(Math.min(originalIndex, next.length), 0, idea);
            return next;
          });
          toast.error(
            err instanceof Error ? err.message : tx('删除失败，已恢复', 'Delete failed; restored'),
          );
        }
      },
      5000,
    );

    toast(tx('灵感已删除', 'Idea deleted'), {
      duration: 5000,
      action: {
        label: tx('撤销', 'Undo'),
        onClick: () => {
          const restored = cancelPendingIdeaDelete(idea.id);
          if (!restored) return;
          updateIdeasState((prev) => {
            if (prev.some((i) => i.id === restored.id)) return prev;
            const next = [...prev];
            next.splice(Math.min(originalIndex, next.length), 0, restored);
            return next;
          });
          toast.success(tx('已撤销删除', 'Restored'));
        },
      },
    });
  };

  if (initialLoading) {
    return (
      <ViewSkeleton
        variant="ideas"
        label={tx('正在加载灵感…', 'Loading ideas...')}
      />
    );
  }

  return (
    <div className="space-y-6">
      <div className="flex min-h-[40px] flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3">
          <h1 className="text-[22px] font-semibold leading-tight tracking-[-0.025em] text-[#0F172A]">
            {tx('灵感', 'Ideas')}
          </h1>
          <span className="rounded-full border border-[#E3E8F0] bg-white px-2.5 py-0.5 text-[12px] font-medium text-[#475569] tabular-nums">
            {filtered.length} / {ideas.length}
          </span>
        </div>
      </div>

      {/* Local-first quick capture composer */}
      <form
        noValidate
        data-testid="ideas-quick-capture"
        onSubmit={handleCreate}
        className="surface-card space-y-3 rounded-2xl p-4 sm:p-5"
      >
        <FormField label={tx('灵感内容', 'Idea')} error={errorMessage('content')}>
          {(attrs) => (
            <textarea
              {...attrs}
              ref={captureInputRef}
              data-testid="idea-content-input"
              rows={2}
              value={content}
              onChange={(e) => {
                setContent(e.target.value);
                clearError('content');
              }}
              onKeyDown={(e) => {
                if (
                  (e.ctrlKey || e.metaKey) &&
                  e.key === 'Enter' &&
                  addStatus !== 'loading' &&
                  !e.nativeEvent.isComposing
                ) {
                  e.preventDefault();
                  e.currentTarget.form?.requestSubmit();
                }
              }}
              placeholder={tx(
                '写下你的灵感… (Ctrl+Enter 提交，按 / 快速搜索)',
                'Write your idea... (Ctrl+Enter to add, / to search)',
              )}
              className={fieldClass('content', 'wf-input')}
            />
          )}
        </FormField>

        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2.5">
            <div className="wf-field-icon w-full sm:max-w-xs">
              <FolderKanban />
              <select
                data-testid="idea-project-select"
                aria-label={tx('关联项目', 'Project')}
                value={selectedProjectId}
                onChange={(e) => setSelectedProjectId(e.target.value)}
                className="wf-input"
              >
                <option value={IDEA_PROJECT_AUTO}>
                  {tx('✨ 让 Decisions 判断', '✨ Auto (Decisions)')}
                </option>
                <option value="">{tx('通用（不绑定具体项目）', 'General (Unlinked)')}</option>
                {projects.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                  </option>
                ))}
              </select>
            </div>
            {draftSaved && (
              <span
                data-testid="idea-draft-saved-badge"
                className="rounded-full border border-[#E2E8F0] bg-[#F8FAFC] px-2.5 py-0.5 text-[11.5px] font-medium text-[#64748B]"
              >
                {tx('草稿已保存', 'Draft saved')}
              </span>
            )}
          </div>

          <div className="flex items-center gap-2">
            {(content.length > 0 || selectedProjectId !== IDEA_PROJECT_AUTO) && (
              <Button
                type="button"
                data-testid="idea-clear-draft-btn"
                variant="ghost"
                size="sm"
                onClick={handleClearDraft}
              >
                {tx('清空', 'Clear')}
              </Button>
            )}
            <MorphButton
              type="submit"
              data-testid="idea-submit-btn"
              variant="primary"
              size="md"
              status={addStatus}
              disabled={addStatus === 'loading'}
              idleLabel={tx('记灵感', 'Add Idea')}
              loadingLabel={tx('保存中…', 'Saving...')}
              successLabel={tx('已记录', 'Saved')}
              idleIcon={<Plus className="h-3.5 w-3.5" />}
            />
          </div>
        </div>
      </form>

      {/* Project Filter Pills */}
      <div
        data-testid="idea-project-filter"
        role="group"
        aria-label={tx('按项目筛选', 'Filter by project')}
        className="flex flex-wrap items-center gap-2"
      >
        <Button
          variant="secondary"
          size="xs"
          leadingIcon={<Sparkles />}
          aria-pressed={projectFilter === 'all'}
          onClick={() => setProjectFilter('all')}
        >
          <span>{tx('全部', 'All')}</span>
          <span className="tabular-nums">{ideas.length}</span>
        </Button>

        <Button
          variant="secondary"
          size="xs"
          leadingIcon={<Lightbulb />}
          aria-pressed={projectFilter === 'general'}
          title={tx('暂未关联具体项目的通用灵感', 'Ideas not yet linked to a specific project')}
          onClick={() => setProjectFilter('general')}
        >
          <span>{tx('通用', 'General')}</span>
          <span className="tabular-nums">{projectPillCounts.generalCount}</span>
        </Button>

        {pillProjects.slice(0, 8).map((p) => {
          const count = projectPillCounts.byProject.get(p.id) ?? 0;
          const active = projectFilter === p.id;
          return (
            <Button
              key={p.id}
              variant="secondary"
              size="xs"
              title={p.name}
              aria-pressed={active}
              onClick={() => setProjectFilter(active ? 'all' : p.id)}
            >
              <span className="max-w-[130px] truncate">{p.name}</span>
              <span className="tabular-nums">{count}</span>
            </Button>
          );
        })}
      </div>

      {/* Search & Status Filter */}
      <div className="flex flex-wrap items-center gap-3">
        <div className="flex min-w-0 w-full items-center gap-1.5 sm:max-w-xs">
          <div className="wf-field-icon min-w-0 flex-1">
            <Search />
            <input
              ref={searchInputRef}
              type="text"
              role="searchbox"
              data-testid="idea-search-input"
              aria-label={tx('搜索灵感', 'Search ideas')}
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder={tx('搜索灵感… (按 / 聚焦)', 'Search ideas... (press /)')}
              className="wf-input"
            />
          </div>
          {search && (
            <IconButton
              label={tx('清除搜索', 'Clear search')}
              icon={<X />}
              size="md"
              variant="secondary"
              onClick={() => {
                setSearch('');
                searchInputRef.current?.focus();
              }}
            />
          )}
        </div>
        <div
          role="group"
          aria-label={tx('状态筛选', 'Status filter')}
          className="flex flex-wrap items-center gap-1 rounded-xl border border-[#E3E8F0] bg-[#F1F4F9] p-1"
        >
          {filterKeys.map((key) => (
            <Button
              key={key}
              size="xs"
              variant="ghost"
              aria-pressed={statusFilter === key}
              onClick={() => setStatusFilter(key)}
            >
              {key === 'all' ? tx('全部', 'All') : ideaStatusLabel(key)}
            </Button>
          ))}
        </div>
      </div>

      {/* Idea List */}
      <div ref={listRef} className="grid grid-cols-1 items-start gap-3 2xl:grid-cols-2">
        {filtered.length === 0 ? (
          <div className="surface-card col-span-full flex flex-col items-center rounded-2xl pb-5">
            <EmptyState
              icon={<Lightbulb size={18} />}
              title={
                ideas.length
                  ? tx('暂无匹配的灵感', 'No matching ideas')
                  : tx('还没有灵感', 'No ideas yet')
              }
              description={
                ideas.length
                  ? tx('试试其他关键词或重置筛选条件。', 'Try another keyword or reset filters.')
                  : tx('在上方写下第一条灵感，支持草稿自动保存。', 'Capture your first idea above with automatic draft saving.')
              }
            />
            {hasActiveFilter ? (
              <Button
                variant="secondary"
                size="sm"
                onClick={() => {
                  setSearch('');
                  setStatusFilter('all');
                  setProjectFilter('all');
                }}
              >
                {tx('重置筛选', 'Reset Filters')}
              </Button>
            ) : (
              <Button
                variant="primary"
                size="sm"
                leadingIcon={<Plus className="h-3.5 w-3.5" />}
                onClick={() => captureInputRef.current?.focus()}
              >
                {tx('记灵感', 'Add Idea')}
              </Button>
            )}
          </div>
        ) : (
          filtered.map((idea) => {
            const isTemp = idea.id.startsWith('temp-');
            const isEditingTags = editingTagsId === idea.id;
            const isResolved = idea.status === 'incubated' || idea.status === 'archived';
            const linkedProject = idea.project_id
              ? projectById.get(idea.project_id) ?? null
              : null;
            const linkedName = linkedProject?.name ?? idea.project_name ?? null;
            const trimmedBody = idea.body.trim();
            const showBody = trimmedBody.length > 0 && trimmedBody !== idea.title.trim();
            const isExpandable =
              showBody && (trimmedBody.length > 240 || trimmedBody.split('\n').length > 3);
            const isExpanded = expandedIds.has(idea.id);
            const isArchived = idea.status === 'archived';
            const ArchiveIcon = isArchived ? ArchiveRestore : Archive;
            const previewBody = showBody
              ? trimmedBody.length > 240
                ? `${trimmedBody.slice(0, 240)}...`
                : trimmedBody
              : '';

            return (
              <article
                key={idea.id}
                data-testid={`idea-card-${idea.id}`}
                className="idea-card surface-card card-interactive relative overflow-hidden rounded-2xl px-5 py-4 space-y-3"
              >
                <div className="flex flex-wrap items-start justify-between gap-3">
                  <div className="min-w-0 flex-1 space-y-1.5">
                    <div className="flex flex-wrap items-center gap-2">
                      <h2 className="text-[15px] font-semibold leading-snug text-[#0F172A] break-words">
                        <span
                          className={`strike-label ${
                            isResolved ? 'strike-label--done' : ''
                          }`}
                        >
                          {idea.title}
                        </span>
                      </h2>

                      {linkedName ? (
                        <span
                          title={linkedName}
                          className="inline-flex max-w-[160px] items-center gap-1 truncate rounded-full border border-[#BFDBFE] bg-[#EFF6FF] px-2.5 py-0.5 text-[12px] font-semibold text-[#1D4ED8]"
                        >
                          {linkedName}
                        </span>
                      ) : (
                        <span className="inline-flex items-center rounded-full border border-[#E3E8F0] bg-[#F8FAFC] px-2.5 py-0.5 text-[12px] font-medium text-[#475569]">
                          {tx('通用', 'General')}
                        </span>
                      )}

                      <IdeaStatusBadge status={idea.status} />
                    </div>

                    {showBody &&
                      (isExpanded ? (
                        <div
                          id={`idea-body-${idea.id}`}
                          className="rounded-xl border border-[#E2E8F0] bg-[#FAFBFD] px-3 py-2 text-[13.5px] leading-[1.6] text-[#334155] whitespace-pre-wrap break-words"
                        >
                          {trimmedBody}
                        </div>
                      ) : (
                        <p
                          id={`idea-body-${idea.id}`}
                          className="text-[13.5px] leading-[1.6] text-[#475569] break-words"
                        >
                          {previewBody}
                        </p>
                      ))}

                    <div className="flex flex-wrap items-center gap-1.5 pt-0.5 text-[12px] font-medium text-[#6D28D9]">
                      <Button
                        size="xs"
                        variant="subtle"
                        leadingIcon={<Copy />}
                        data-testid={`idea-copy-raw-${idea.id}`}
                        onClick={() =>
                          void handleCopyIdea(
                            rawIdeaCopyText(idea),
                            tx('已复制灵感', 'Copied idea'),
                          )
                        }
                      >
                        {tx('复制', 'Copy')}
                      </Button>
                      <Button
                        size="xs"
                        variant="subtle"
                        leadingIcon={<ClipboardCopy />}
                        data-testid={`idea-copy-context-${idea.id}`}
                        onClick={() =>
                          void handleCopyIdea(
                            contextIdeaCopyText(idea, linkedProject),
                            tx('已带背景复制', 'Copied with context'),
                          )
                        }
                      >
                        {tx('带背景复制', 'Copy + Context')}
                      </Button>
                      {isExpandable && (
                        <Button
                          size="xs"
                          variant="ghost"
                          data-testid={`idea-expand-${idea.id}`}
                          aria-expanded={isExpanded}
                          aria-controls={`idea-body-${idea.id}`}
                          leadingIcon={isExpanded ? <ChevronUp /> : <ChevronDown />}
                          onClick={() => toggleExpanded(idea.id)}
                        >
                          {isExpanded ? tx('收起', 'Collapse') : tx('展开', 'Expand')}
                        </Button>
                      )}
                      {idea.tags.map((tag) => (
                        <span
                          key={tag}
                          className="inline-flex items-center gap-1 rounded-lg border border-[#DDD6FE] bg-[#F5F3FF] px-2 py-0.5 text-[12px] text-[#6D28D9]"
                        >
                          <span>#{tag}</span>
                          {!isTemp && (
                            <button
                              type="button"
                              aria-label={tx(`移除标签 ${tag}`, `Remove tag ${tag}`)}
                              onClick={() => void handleRemoveTag(idea, tag)}
                              className="rounded p-0.5 text-[#7C3AED]/70 hover:bg-[#EDE9FE] hover:text-[#5B21B6]"
                            >
                              <X className="h-2.5 w-2.5" />
                            </button>
                          )}
                        </span>
                      ))}
                      {isEditingTags ? (
                        <form
                          noValidate
                          onSubmit={(e) => void handleSaveTags(idea, e)}
                          className="panel-enter inline-flex flex-wrap items-center gap-1.5"
                        >
                          <input
                            ref={tagsInputRef}
                            type="text"
                            aria-label={tx('编辑标签', 'Edit tags')}
                            value={tagsDraft}
                            onChange={(e) => setTagsDraft(e.target.value)}
                            placeholder="#perf #ui"
                            className="wf-input w-36"
                          />
                          <Button type="submit" variant="primary" size="xs">
                            {tx('保存', 'Save')}
                          </Button>
                          <Button
                            type="button"
                            variant="ghost"
                            size="xs"
                            onClick={() => setEditingTagsId(null)}
                          >
                            {tx('取消', 'Cancel')}
                          </Button>
                        </form>
                      ) : (
                        <Button
                          size="xs"
                          variant="ghost"
                          disabled={isTemp}
                          leadingIcon={<Tag />}
                          id={`idea-tags-toggle-${idea.id}`}
                          onClick={(event) => {
                            tagsTriggerIdRef.current = event.currentTarget.id;
                            setEditingTagsId(idea.id);
                            setTagsDraft(idea.tags.map((t) => `#${t}`).join(' '));
                          }}
                        >
                          {idea.tags.length > 0 ? tx('标签', 'Tags') : tx('添加标签', 'Add Tag')}
                        </Button>
                      )}
                    </div>
                  </div>

                  {/* Right actions: re-bind project + archive/restore + delete */}
                  <div className="flex w-full min-w-0 flex-wrap items-center gap-2 lg:w-auto">
                    <select
                      aria-label={tx('关联项目', 'Project')}
                      disabled={isTemp || reclassifyingIds.has(idea.id)}
                      value={idea.project_id ?? ''}
                      onChange={(e) => void handleRebindProject(idea, e.target.value)}
                      className="wf-input w-full sm:w-44"
                    >
                      <option value={IDEA_PROJECT_AUTO}>
                        {reclassifyingIds.has(idea.id)
                          ? tx('✨ Decisions 判别中…', '✨ Matching…')
                          : tx('✨ 让 Decisions 判断', '✨ Auto (Decisions)')}
                      </option>
                      <option value="">{tx('通用（不绑定）', 'General (Unlinked)')}</option>
                      {projects.map((p) => (
                        <option key={p.id} value={p.id}>
                          {p.name}
                        </option>
                      ))}
                    </select>

                    <Button
                      variant="secondary"
                      size="xs"
                      disabled={isTemp}
                      leadingIcon={<ArchiveIcon />}
                      onClick={() => void handleArchive(idea)}
                    >
                      {idea.status === 'archived'
                        ? tx('恢复', 'Restore')
                        : tx('归档', 'Archive')}
                    </Button>

                    <Button
                      variant="danger"
                      size="xs"
                      disabled={isTemp}
                      data-testid={`idea-delete-${idea.id}`}
                      leadingIcon={<Trash2 className="h-3 w-3" />}
                      onClick={() => handleDelete(idea)}
                    >
                      {tx('删除', 'Delete')}
                    </Button>
                  </div>
                </div>
              </article>
            );
          })
        )}
      </div>
    </div>
  );
}

export default IdeasView;
