import { useEffect, useMemo, useRef, useState, type FormEvent } from 'react';
import {
  Archive,
  ArchiveRestore,
  ArrowUpRight,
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
import { hubApi } from '../api/client';
import { ProjectPortrait } from '../components/ProjectPortrait';
import { IdeaStatusBadge } from '../components/StatusBadge';
import { Button, IconButton, MorphButton } from '../components/ui/Button';
import { EmptyState } from '../components/ui/EmptyState';
import { FormField } from '../components/ui/FormField';
import { useCardStagger } from '../components/ui/motion';
import { useFieldShake } from '../hooks/useFieldShake';
import { useI18n } from '../i18n';
import type { IdeaDto, IdeaStatus, ProjectDto } from '../types/api';

const IDEA_FILTER_KEYS: ('all' | IdeaStatus)[] = [
  'all',
  'inbox',
  'incubated',
  'archived',
];

interface IdeasViewProps {
  ideas: IdeaDto[];
  projects: ProjectDto[];
  onRefresh: () => void;
  onIncubated: (project: ProjectDto) => void;
  onOpenProject: (project: ProjectDto) => void;
  onNotice: (msg: string) => void;
}

export function IdeasView({
  ideas,
  projects,
  onRefresh,
  onIncubated,
  onOpenProject,
  onNotice,
}: IdeasViewProps) {
  const { tx, ideaStatusLabel } = useI18n();
  const [content, setContent] = useState('');
  const [selectedProjectId, setSelectedProjectId] = useState('');
  const [addStatus, setAddStatus] = useState<'idle' | 'loading' | 'success'>('idle');

  const [search, setSearch] = useState('');
  const [statusFilter, setStatusFilter] = useState<'all' | IdeaStatus>('all');
  const [projectFilter, setProjectFilter] = useState<string>('all'); // 'all' | 'general' | projectId
  const [incubatingId, setIncubatingId] = useState<string | null>(null);
  const [incubateBusyId, setIncubateBusyId] = useState<string | null>(null);
  const [incName, setIncName] = useState('');
  const [incPath, setIncPath] = useState('');
  const [incNext, setIncNext] = useState('');
  const [editingTagsId, setEditingTagsId] = useState<string | null>(null);
  const [tagsDraft, setTagsDraft] = useState('');
  const [savingTags, setSavingTags] = useState(false);
  const [expandedIds, setExpandedIds] = useState<Set<string>>(() => new Set());

  const captureInputRef = useRef<HTMLTextAreaElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const incNameInputRef = useRef<HTMLInputElement>(null);
  const tagsInputRef = useRef<HTMLInputElement>(null);
  const tagsTriggerIdRef = useRef<string | null>(null);
  const { triggerError, clearError, fieldClass, errorMessage } = useFieldShake<'content' | 'incName'>();
  const listRef = useRef<HTMLDivElement>(null);
  useCardStagger(listRef, '.idea-card', `${statusFilter}-${projectFilter}`);

  useEffect(() => {
    if (selectedProjectId && !projects.some((p) => p.id === selectedProjectId)) {
      setSelectedProjectId('');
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

  useEffect(() => {
    if (addStatus !== 'success') return;
    const t = window.setTimeout(() => setAddStatus('idle'), 1400);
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

  useEffect(() => {
    if (incubatingId) incNameInputRef.current?.focus();
  }, [incubatingId]);

  const projectById = useMemo(() => {
    const map = new Map<string, ProjectDto>();
    for (const p of projects) {
      map.set(p.id, p);
    }
    return map;
  }, [projects]);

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

  const contextIdeaCopyText = (idea: IdeaDto, linkedProject: ProjectDto | null): string => {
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
      onNotice(notice);
    } catch {
      toast.error(tx('复制失败，请检查剪贴板权限', 'Clipboard copy failed'));
    }
  };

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
    setAddStatus('loading');
    clearError('content');
    try {
      const linkedProject = selectedProjectId ? projectById.get(selectedProjectId) : null;
      await hubApi.createIdea({
        content: trimmed,
        project_id: selectedProjectId || null,
        project_hint: linkedProject?.name,
        source: 'desktop',
      });
      setContent('');
      setAddStatus('success');
      onNotice(
        linkedProject
          ? tx(`已记入「${linkedProject.name}」`, `Added to "${linkedProject.name}"`)
          : tx('灵感已记录', 'Idea added'),
      );
      onRefresh();
    } catch (err) {
      setAddStatus('idle');
      toast.error(err instanceof Error ? err.message : tx('创建灵感失败', 'Failed to create idea'));
    }
  };

  const handleSaveTags = async (idea: IdeaDto, e: FormEvent) => {
    e.preventDefault();
    if (savingTags) return;
    setSavingTags(true);
    try {
      const tags = tagsDraft
        .split(/[,\s]+/)
        .map((t) => t.replace(/^#/, '').trim())
        .filter(Boolean);
      await hubApi.updateIdea(idea.id, { tags });
      setEditingTagsId(null);
      setTagsDraft('');
      onNotice(tx('标签已更新', 'Tags updated'));
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('更新标签失败', 'Failed to update tags'));
    } finally {
      setSavingTags(false);
    }
  };

  const handleRebindProject = async (idea: IdeaDto, nextProjectId: string) => {
    try {
      await hubApi.updateIdea(idea.id, {
        project_id: nextProjectId ? nextProjectId : null,
      });
      const target = nextProjectId ? projectById.get(nextProjectId) : null;
      onNotice(
        target
          ? tx(`已关联到「${target.name}」`, `Linked to "${target.name}"`)
          : tx('已设为通用灵感', 'Set to General'),
      );
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('关联项目失败', 'Failed to link project'));
    }
  };

  const handleIncubate = async (idea: IdeaDto, e?: FormEvent): Promise<boolean> => {
    e?.preventDefault();
    if (incubateBusyId === idea.id) return false;
    const trimmedName = incName.trim();
    if (!trimmedName) {
      const msg = tx('请输入孵化项目名称', 'Project name is required');
      triggerError('incName', msg);
      incNameInputRef.current?.focus();
      return false;
    }
    setIncubateBusyId(idea.id);
    clearError('incName');
    try {
      const res = await hubApi.incubateIdea(idea.id, {
        name: trimmedName,
        local_path: incPath.trim() || undefined,
        next_action: incNext.trim() || undefined,
        initial_status: 'in_progress',
      });
      setIncubatingId(null);
      setIncName('');
      setIncPath('');
      setIncNext('');
      onNotice(tx(`已孵化项目「${res.project.name}」`, `Incubated "${res.project.name}"`));
      onRefresh();
      onIncubated(res.project);
      return true;
    } catch (err) {
      const msg = err instanceof Error ? err.message : tx('孵化失败', 'Incubation failed');
      triggerError('incName', msg);
      incNameInputRef.current?.focus();
      return false;
    } finally {
      setIncubateBusyId(null);
    }
  };

  const handleArchive = async (idea: IdeaDto) => {
    try {
      const nextStatus: IdeaStatus =
        idea.status === 'archived' ? 'inbox' : 'archived';
      await hubApi.updateIdea(idea.id, { status: nextStatus });
      onNotice(
        nextStatus === 'archived'
          ? tx('灵感已归档', 'Idea archived')
          : tx('已恢复到待处理', 'Restored to inbox'),
      );
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('更新失败', 'Update failed'));
    }
  };

  const handleDelete = async (idea: IdeaDto) => {
    try {
      await hubApi.deleteIdea(idea.id);
      onNotice(tx('灵感已删除', 'Idea deleted'));
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('删除失败', 'Delete failed'));
    }
  };

  const filtered = ideas.filter((idea) => {
    if (statusFilter !== 'all' && idea.status !== statusFilter) return false;
    if (projectFilter === 'general' && idea.project_id) return false;
    if (
      projectFilter !== 'all' &&
      projectFilter !== 'general' &&
      idea.project_id !== projectFilter
    ) {
      return false;
    }
    const q = search.trim().toLowerCase();
    if (!q) return true;
    return (
      idea.title.toLowerCase().includes(q) ||
      idea.body.toLowerCase().includes(q) ||
      (idea.project_name ?? '').toLowerCase().includes(q) ||
      idea.tags.some((t) => t.toLowerCase().includes(q))
    );
  });

  // Keep project filter bar focused on projects with ideas (+ a few active projects) so it never bloats into 2+ rows of `0` pills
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
                if ((e.ctrlKey || e.metaKey) && e.key === 'Enter' && addStatus !== 'loading') {
                  e.preventDefault();
                  e.currentTarget.form?.requestSubmit();
                }
              }}
              placeholder={tx('写下你的灵感…', 'Write your idea...')}
              className={fieldClass('content', 'wf-input')}
            />
          )}
        </FormField>

        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="wf-field-icon w-full sm:max-w-xs">
            <FolderKanban />
            <select
              data-testid="idea-project-select"
              aria-label={tx('关联项目', 'Project')}
              value={selectedProjectId}
              onChange={(e) => setSelectedProjectId(e.target.value)}
              className="wf-input"
            >
              <option value="">{tx('通用（不绑定具体项目）', 'General (Unlinked)')}</option>
              {projects.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
          </div>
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
      </form>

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

      <div className="flex flex-wrap items-center gap-3">
        <div className="flex min-w-0 w-full items-center gap-1.5 sm:max-w-xs">
          <div className="wf-field-icon min-w-0 flex-1">
            <Search />
            <input
              ref={searchInputRef}
              type="text"
              role="searchbox"
              aria-label={tx('搜索灵感', 'Search ideas')}
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder={tx('搜索灵感…', 'Search ideas...')}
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
          {IDEA_FILTER_KEYS.map((key) => (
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
      <div ref={listRef} className="grid grid-cols-1 gap-3 2xl:grid-cols-2 items-start">
        {filtered.length === 0 ? (
          <div className="surface-card col-span-full rounded-2xl">
            <EmptyState
              icon={<Lightbulb size={18} />}
              title={ideas.length ? tx('暂无匹配的灵感', 'No matching ideas') : tx('还没有灵感', 'No ideas yet')}
              description={ideas.length
                ? tx('试试其他关键词或筛选条件。', 'Try another search or filter.')
                : tx('在上方写下第一条灵感。', 'Write your first idea above.')}
            />
          </div>
        ) : (
          filtered.map((idea) => {
            const isIncOpen = incubatingId === idea.id;
            const isEditingTags = editingTagsId === idea.id;
            const isResolved = idea.status === 'incubated' || idea.status === 'archived';
            const linkedProject = idea.project_id ? projectById.get(idea.project_id) ?? null : null;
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

                      {linkedProject ? (
                        <Button
                          size="xs"
                          variant="subtle"
                          title={linkedProject.name}
                          onClick={() => onOpenProject(linkedProject)}
                        >
                          <ProjectPortrait
                            name={linkedProject.name}
                            slug={linkedProject.slug}
                            status={linkedProject.status}
                            size="xs"
                            className="!h-4 !w-4 !rounded-full"
                          />
                          <span className="max-w-[140px] truncate">
                            {linkedProject.name}
                          </span>
                        </Button>
                      ) : linkedName ? (
                        <span className="inline-flex items-center gap-1 rounded-full border border-[#BFDBFE] bg-[#EFF6FF] px-2.5 py-0.5 text-[12px] font-semibold text-[#1D4ED8]">
                          {linkedName}
                        </span>
                      ) : (
                        <span className="inline-flex items-center rounded-full border border-[#E3E8F0] bg-[#F8FAFC] px-2.5 py-0.5 text-[12px] font-medium text-[#475569]">
                          {tx('通用', 'General')}
                        </span>
                      )}

                      <IdeaStatusBadge status={idea.status} />
                    </div>

                    {showBody && (
                      isExpanded ? (
                        <div id={`idea-body-${idea.id}`} className="rounded-xl border border-[#E2E8F0] bg-[#FAFBFD] px-3 py-2 text-[13.5px] leading-[1.6] text-[#334155] whitespace-pre-wrap break-words">
                          {trimmedBody}
                        </div>
                      ) : (
                        <p id={`idea-body-${idea.id}`} className="text-[13.5px] leading-[1.6] text-[#475569] break-words">
                          {previewBody}
                        </p>
                      )
                    )}

                    <div className="flex flex-wrap items-center gap-1.5 pt-0.5 text-[12px] font-medium text-[#6D28D9]">
                      <Button
                        size="xs"
                        variant="subtle"
                        leadingIcon={<Copy />}
                        data-testid={`idea-copy-raw-${idea.id}`}
                        onClick={() =>
                          void handleCopyIdea(
                            rawIdeaCopyText(idea),
                            tx('已复制灵感原文', 'Copied raw idea'),
                          )
                        }
                      >
                        {tx('复制原文', 'Copy Raw')}
                      </Button>
                      <Button
                        size="xs"
                        variant="subtle"
                        leadingIcon={<ClipboardCopy />}
                        data-testid={`idea-copy-context-${idea.id}`}
                        onClick={() =>
                          void handleCopyIdea(
                            contextIdeaCopyText(idea, linkedProject),
                            tx('已连同项目背景复制', 'Copied with context'),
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
                          className="rounded-md bg-[#F5F3FF] px-2 py-0.5 border border-[#DDD6FE]"
                        >
                          #{tag}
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
                          <Button
                            type="submit"
                            variant="primary"
                            size="xs"
                            loading={savingTags}
                          >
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

                  {/* Right actions: re-bind project + incubate + archive + delete */}
                  <div className="flex w-full min-w-0 flex-wrap items-center gap-2 lg:w-auto">
                    <select
                      aria-label={tx('关联项目', 'Project')}
                      value={idea.project_id ?? ''}
                      onChange={(e) => void handleRebindProject(idea, e.target.value)}
                      className="wf-input w-full sm:w-48"
                    >
                      <option value="">{tx('通用（不绑定具体项目）', 'General (Unlinked)')}</option>
                      {projects.map((p) => (
                        <option key={p.id} value={p.id}>
                          {p.name}
                        </option>
                      ))}
                    </select>

                    {!idea.project_id && idea.status !== 'incubated' && (
                      <Button
                        variant="primary"
                        size="xs"
                        aria-expanded={isIncOpen}
                        aria-controls={isIncOpen ? `idea-incubate-${idea.id}` : undefined}
                        title={tx('将这条灵感正式转为可追踪的项目', 'Convert this idea into a tracked project')}
                        leadingIcon={<ArrowUpRight className="h-3 w-3" />}
                        onClick={() => {
                          clearError('incName');
                          if (isIncOpen) {
                            setIncubatingId(null);
                          } else {
                            setIncubatingId(idea.id);
                            setIncName(idea.title);
                            setIncPath('');
                            setIncNext('');
                          }
                        }}
                      >
                        {tx('转为项目', 'Incubate')}
                      </Button>
                    )}

                    <Button
                      variant="secondary"
                      size="xs"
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
                      leadingIcon={<Trash2 className="h-3 w-3" />}
                      onClick={() => void handleDelete(idea)}
                    >
                      {tx('删除', 'Delete')}
                    </Button>
                  </div>
                </div>

                {isIncOpen && (
                  <form
                    noValidate
                    id={`idea-incubate-${idea.id}`}
                    onSubmit={(e) => void handleIncubate(idea, e)}
                    className="panel-enter grid grid-cols-1 items-start gap-3 border-t border-[#EEF2F7] pt-3.5 lg:grid-cols-12"
                  >
                    <div className="min-w-0 lg:col-span-4">
                      <FormField label={tx('项目名称', 'Project name')} error={errorMessage('incName')}>
                        {(attrs) => (
                          <input
                            {...attrs}
                            ref={incNameInputRef}
                            type="text"
                            data-testid={`incubate-name-input-${idea.id}`}
                            value={incName}
                            onChange={(e) => {
                              setIncName(e.target.value);
                              clearError('incName');
                            }}
                            className={fieldClass('incName', 'wf-input')}
                          />
                        )}
                      </FormField>
                    </div>
                    <div className="min-w-0 lg:col-span-3">
                      <FormField label={tx('本地路径', 'Local path')}>
                        {(attrs) => (
                          <input
                            {...attrs}
                            type="text"
                            value={incPath}
                            onChange={(e) => setIncPath(e.target.value)}
                            className="wf-input"
                          />
                        )}
                      </FormField>
                    </div>
                    <div className="min-w-0 lg:col-span-3">
                      <FormField label={tx('下一步', 'Next action')}>
                        {(attrs) => (
                          <input
                            {...attrs}
                            type="text"
                            value={incNext}
                            onChange={(e) => setIncNext(e.target.value)}
                            className="wf-input"
                          />
                        )}
                      </FormField>
                    </div>
                    <MorphButton
                      type="submit"
                      data-testid={`incubate-submit-btn-${idea.id}`}
                      variant="primary"
                      size="md"
                      className="justify-self-start lg:col-span-2 lg:mt-[25px] lg:justify-self-stretch"
                      status={incubateBusyId === idea.id ? 'loading' : 'idle'}
                      disabled={incubateBusyId === idea.id}
                      idleLabel={tx('确认转入', 'Confirm')}
                      loadingLabel={tx('创建中…', 'Working...')}
                      successLabel={tx('已转入', 'Done')}
                    />
                  </form>
                )}
              </article>
            );
          })
        )}
      </div>
    </div>
  );
}
