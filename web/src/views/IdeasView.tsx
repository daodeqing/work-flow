import { useEffect, useMemo, useRef, useState, type FormEvent } from 'react';
import {
  Archive,
  ArrowUpRight,
  CheckCircle2,
  FolderKanban,
  Lightbulb,
  Plus,
  Search,
  Sparkles,
  Tag,
  Trash2,
} from 'lucide-react';
import { motion } from 'motion/react';
import { toast } from 'sonner';
import { hubApi } from '../api/client';
import { ProjectPortrait } from '../components/ProjectPortrait';
import { IdeaStatusBadge } from '../components/StatusBadge';
import { Button, MorphButton } from '../components/ui/Button';
import { useSlidingPill } from '../components/ui/SlidingPill';
import { SPRING_PILL_TRANSITION, useCardStagger } from '../components/ui/motion';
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
  const { tx, lang, ideaStatusLabel } = useI18n();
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

  const captureInputRef = useRef<HTMLTextAreaElement>(null);
  const incNameInputRef = useRef<HTMLInputElement>(null);
  const { triggerError, clearError, fieldClass } = useFieldShake<'content' | 'incName'>();
  const filterNavRef = useRef<HTMLDivElement>(null);
  const filterPill = useSlidingPill(filterNavRef, `${statusFilter}-${lang}`);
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

  const handleCreate = async (e: FormEvent) => {
    e.preventDefault();
    if (addStatus === 'loading') return;
    const trimmed = content.trim();
    if (!trimmed) {
      const msg = tx('请先写下你的灵感内容', 'Please enter your idea');
      triggerError('content', msg);
      toast.error(msg);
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
      toast.error(msg);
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
      toast.error(msg);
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

      {/* Two-Step Quick Capture */}
      <form
        noValidate
        data-testid="ideas-quick-capture"
        onSubmit={handleCreate}
        className="surface-card relative overflow-hidden rounded-2xl p-5 space-y-3 transition-[border-color,box-shadow] duration-150 focus-within:border-[#93C5FD] focus-within:ring-2 focus-within:ring-[#2563EB]/10"
      >
        <textarea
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
          className={fieldClass(
            'content',
            'w-full resize-y rounded-xl border border-transparent bg-transparent px-2 py-1 text-[15px] leading-relaxed text-[#0F172A] placeholder:text-[#526074] focus:outline-none',
          )}
        />

        <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[#EEF2F7] pt-3">
          <div className="flex min-w-0 flex-1 items-center gap-2 rounded-lg border border-[#E3E8F0] bg-[#F8FAFC] px-3 py-1.5 sm:max-w-xs">
            <FolderKanban className="h-4 w-4 shrink-0 text-[#4F46E5]" />
            <select
              data-testid="idea-project-select"
              aria-label={tx('关联项目', 'Project')}
              value={selectedProjectId}
              onChange={(e) => setSelectedProjectId(e.target.value)}
              className="min-w-0 flex-1 bg-transparent py-0.5 text-[13.5px] font-semibold text-[#0F172A] focus:outline-none"
            >
              <option value="">{tx('通用', 'General')}</option>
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
            variant="accent"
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

      {/* Project Filter Pill Bar */}
      <div
        data-testid="idea-project-filter"
        className="flex flex-wrap items-center gap-2"
      >
        <button
          type="button"
          onClick={() => setProjectFilter('all')}
          className={`tactile-press relative inline-flex items-center gap-1.5 rounded-full border px-3 py-1 text-[12.5px] font-semibold ${
            projectFilter === 'all'
              ? 'border-[#1E293B] bg-[#0F172A] text-white'
              : 'border-[#E3E8F0] bg-white text-[#475569] hover:border-[#CBD5E1] hover:text-[#0F172A]'
          }`}
        >
          {projectFilter === 'all' && (
            <motion.span
              layoutId="ideas-project-pill"
              aria-hidden="true"
              transition={SPRING_PILL_TRANSITION}
              className="pointer-events-none absolute inset-0 rounded-full ring-1 ring-[#0F172A]/25"
            />
          )}
          <Sparkles className="h-3 w-3" />
          <span>{tx('全部', 'All')}</span>
          <span className="tabular-nums opacity-90">{ideas.length}</span>
        </button>

        <button
          type="button"
          onClick={() => setProjectFilter('general')}
          className={`tactile-press relative inline-flex items-center gap-1.5 rounded-full border px-3 py-1 text-[12.5px] font-semibold ${
            projectFilter === 'general'
              ? 'border-[#2563EB] bg-[#EFF6FF] text-[#1D4ED8]'
              : 'border-[#E3E8F0] bg-white text-[#475569] hover:border-[#CBD5E1] hover:text-[#0F172A]'
          }`}
        >
          {projectFilter === 'general' && (
            <motion.span
              layoutId="ideas-project-pill"
              aria-hidden="true"
              transition={SPRING_PILL_TRANSITION}
              className="pointer-events-none absolute inset-0 rounded-full ring-1 ring-[#2563EB]/25"
            />
          )}
          <Lightbulb className="h-3 w-3 text-[#6D28D9]" />
          <span>{tx('通用', 'General')}</span>
          <span className="tabular-nums text-[#526074]">{projectPillCounts.generalCount}</span>
        </button>

        {pillProjects.slice(0, 8).map((p) => {
          const count = projectPillCounts.byProject.get(p.id) ?? 0;
          const active = projectFilter === p.id;
          return (
            <button
              key={p.id}
              type="button"
              onClick={() => setProjectFilter(active ? 'all' : p.id)}
              className={`tactile-press relative inline-flex items-center gap-1.5 rounded-full border px-3 py-1 text-[12.5px] font-medium ${
                active
                  ? 'border-[#2563EB] bg-[#EFF6FF] text-[#1D4ED8]'
                  : 'border-[#E3E8F0] bg-white text-[#334155] hover:border-[#CBD5E1]'
              }`}
            >
              {active && (
                <motion.span
                  layoutId="ideas-project-pill"
                  aria-hidden="true"
                  transition={SPRING_PILL_TRANSITION}
                  className="pointer-events-none absolute inset-0 rounded-full ring-1 ring-[#2563EB]/25"
                />
              )}
              <span title={p.name} className="max-w-[130px] truncate">
                {p.name.length > 24 ? `${p.name.slice(0, 23)}…` : p.name}
              </span>
              <span className="text-[11.5px] font-semibold text-[#526074] tabular-nums">
                {count}
              </span>
            </button>
          );
        })}
      </div>

      {/* Search & Status Filter */}
      <div className="flex flex-wrap items-center gap-3">
        <div className="rubber-search-wrap min-w-0 flex-1 sm:max-w-xs">
          <Search className="rubber-search-icon pointer-events-none absolute left-3 top-2.5 h-4 w-4 text-[#526074]" />
          <input
            type="text"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder={tx('搜索灵感…', 'Search ideas...')}
            className="rubber-input w-full rounded-xl border border-[#D6DCE6] bg-white pl-9 pr-3 py-1.5 text-[13.5px] text-[#0F172A] focus:outline-none"
          />
        </div>
        <div
          ref={filterNavRef}
          role="group"
          aria-label={tx('状态筛选', 'Status filter')}
          className="relative flex flex-wrap items-center gap-0.5 rounded-xl border border-[#E3E8F0] bg-[#F1F4F9] p-1"
        >
          <span
            aria-hidden="true"
            className="pointer-events-none absolute left-0 top-0 rounded-lg border border-[#E2E8F0] bg-white shadow-[0_1px_2px_rgb(15_23_42/0.07)] transition-[transform,width,height,opacity] duration-200 ease-[var(--ease-out)]"
            style={{
              opacity: filterPill.ready ? 1 : 0,
              width: filterPill.width,
              height: filterPill.height,
              transform: `translate3d(${filterPill.left}px, ${filterPill.top}px, 0)`,
            }}
          />
          {IDEA_FILTER_KEYS.map((key) => {
            const active = statusFilter === key;
            return (
              <button
                key={key}
                type="button"
                data-pill-key={`${key}-${lang}`}
                aria-pressed={active}
                onClick={() => setStatusFilter(key)}
                className={`tactile-press relative z-10 rounded-lg px-2.5 py-1 text-[12.5px] font-semibold ${
                  active
                    ? `${filterPill.ready ? 'bg-transparent' : 'bg-white'} text-[#0F172A]`
                    : 'text-[#475569] hover:text-[#0F172A]'
                }`}
              >
                {key === 'all' ? tx('全部', 'All') : ideaStatusLabel(key)}
              </button>
            );
          })}
        </div>
      </div>

      {/* Idea List */}
      <div ref={listRef} className="grid grid-cols-1 gap-3 2xl:grid-cols-2 items-start">
        {filtered.length === 0 ? (
          <div className="surface-card col-span-full rounded-2xl p-10 text-center text-[14px] text-[#526074]">
            {tx('暂无灵感', 'No ideas')}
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
                  <div className="flex items-start gap-3 min-w-0 flex-1">
                    {/* Quick done / archive toggle */}
                    <button
                      type="button"
                      onClick={() => void handleArchive(idea)}
                      title={
                        idea.status === 'archived'
                          ? tx('恢复待处理', 'Restore')
                          : tx('归档', 'Archive')
                      }
                      className="tactile-press mt-0.5 shrink-0 rounded-full p-0.5 text-[#CBD5E1] hover:text-[#059669]"
                    >
                      <CheckCircle2
                        className={`h-4.5 w-4.5 ${
                          isResolved ? 'text-[#059669] morph-check-pop' : ''
                        }`}
                      />
                    </button>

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
                          <button
                            type="button"
                            onClick={() => onOpenProject(linkedProject)}
                            className="tactile-press inline-flex items-center gap-1.5 rounded-full border border-[#BFDBFE] bg-[#EFF6FF] pl-1 pr-2.5 py-0.5 text-[12px] font-semibold text-[#1D4ED8] hover:border-[#3B82F6]"
                          >
                            <ProjectPortrait
                              name={linkedProject.name}
                              slug={linkedProject.slug}
                              status={linkedProject.status}
                              size="xs"
                              className="!h-4 !w-4 !rounded-full"
                            />
                            <span title={linkedProject.name} className="max-w-[140px] truncate">
                              {linkedProject.name.length > 24 ? `${linkedProject.name.slice(0, 23)}…` : linkedProject.name}
                            </span>
                          </button>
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

                      {previewBody && (
                        <p className="text-[13.5px] leading-[1.6] text-[#475569] break-words">
                          {previewBody}
                        </p>
                      )}

                      <div className="flex flex-wrap items-center gap-1.5 pt-0.5 text-[12px] font-medium text-[#6D28D9]">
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
                              type="text"
                              value={tagsDraft}
                              onChange={(e) => setTagsDraft(e.target.value)}
                              placeholder="#perf #ui"
                              className="rubber-input w-36 rounded-md border border-[#C4B5FD] bg-white px-2.5 py-0.5 text-[12px] text-[#0F172A] focus:outline-none"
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
                          <button
                            type="button"
                            onClick={() => {
                              setEditingTagsId(idea.id);
                              setTagsDraft(idea.tags.map((t) => `#${t}`).join(' '));
                            }}
                            className="tactile-press inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-[12px] font-medium text-[#526074] hover:bg-[#F5F3FF] hover:text-[#6D28D9]"
                          >
                            <Tag className="h-3 w-3" />
                            <span>{idea.tags.length > 0 ? tx('标签', 'Tags') : tx('+ 标签', '+ Tag')}</span>
                          </button>
                        )}
                      </div>
                    </div>
                  </div>

                  {/* Right actions: re-bind project + incubate + archive + delete */}
                  <div className="flex flex-wrap items-center gap-2 shrink-0">
                    <select
                      aria-label={tx('关联项目', 'Project')}
                      value={idea.project_id ?? ''}
                      onChange={(e) => void handleRebindProject(idea, e.target.value)}
                      className="w-48 max-w-[200px] rounded-lg border border-[#E3E8F0] bg-[#F8FAFC] px-2.5 py-1 text-[12.5px] font-medium text-[#334155] focus:border-[#2563EB] focus:outline-none"
                    >
                      <option value="">{tx('通用', 'General')}</option>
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
                        {tx('孵化', 'Incubate')}
                      </Button>
                    )}

                    <Button
                      variant="secondary"
                      size="xs"
                      leadingIcon={<Archive className="h-3 w-3" />}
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
                    onSubmit={(e) => void handleIncubate(idea, e)}
                    className="panel-enter border-t border-[#EEF2F7] pt-3.5 grid grid-cols-1 gap-2.5 sm:grid-cols-12"
                  >
                    <input
                      ref={incNameInputRef}
                      type="text"
                      data-testid={`incubate-name-input-${idea.id}`}
                      value={incName}
                      onChange={(e) => {
                        setIncName(e.target.value);
                        clearError('incName');
                      }}
                      placeholder={tx('项目名称', 'Project name')}
                      className={fieldClass(
                        'incName',
                        'rubber-input sm:col-span-4 rounded-lg border border-[#D6DCE6] bg-white px-3 py-1.5 text-[13px] focus:outline-none',
                      )}
                    />
                    <input
                      type="text"
                      value={incPath}
                      onChange={(e) => setIncPath(e.target.value)}
                      placeholder={tx('本地路径', 'Local path')}
                      className="rubber-input sm:col-span-4 rounded-lg border border-[#D6DCE6] bg-white px-3 py-1.5 text-[13px] focus:outline-none"
                    />
                    <input
                      type="text"
                      value={incNext}
                      onChange={(e) => setIncNext(e.target.value)}
                      placeholder={tx('下一步', 'Next action')}
                      className="rubber-input sm:col-span-2 rounded-lg border border-[#D6DCE6] bg-white px-3 py-1.5 text-[13px] focus:outline-none"
                    />
                    <MorphButton
                      type="submit"
                      data-testid={`incubate-submit-btn-${idea.id}`}
                      variant="primary"
                      size="sm"
                      className="sm:col-span-2"
                      status={incubateBusyId === idea.id ? 'loading' : 'idle'}
                      disabled={incubateBusyId === idea.id}
                      idleLabel={tx('孵化', 'Confirm')}
                      loadingLabel={tx('孵化中…', 'Working...')}
                      successLabel={tx('已孵化', 'Done')}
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
