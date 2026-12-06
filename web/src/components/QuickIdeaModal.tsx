import { useEffect, useRef, useState, type FormEvent, type ReactElement } from 'react';
import { AnimatePresence, motion, useReducedMotion } from 'motion/react';
import { toast } from 'sonner';
import { hubApi } from '../api/client';
import { FolderKanban, Lightbulb, X } from '../assets/work-flow-action-icons';
import { useFieldShake } from '../hooks/useFieldShake';
import { useI18n } from '../i18n';
import {
  IDEA_MODAL_DRAFT_KEY,
  IDEA_PROJECT_AUTO,
  clearIdeaDraft,
  getCachedIdeas,
  loadIdeaDraft,
  saveIdeaDraft,
  setCachedIdeas,
  type ProjectSummary,
} from '../lib/ideasDraft';
import { Button, IconButton } from './ui/Button';
import { FormField } from './ui/FormField';
import { useModalLayer } from './ui/modalStack';
import { FAST_EXIT_TRANSITION, SPRING_MODAL_ENTER } from './ui/motion';

export interface QuickIdeaModalProps {
  open: boolean;
  projects: ProjectSummary[];
  defaultProjectId?: string | null;
  onClose: () => void;
  onCreated: () => void;
}

export function QuickIdeaModal({
  open,
  projects,
  defaultProjectId,
  onClose,
  onCreated,
}: QuickIdeaModalProps): ReactElement | null {
  return (
    <AnimatePresence>
      {open && (
        <QuickIdeaDialog
          key="quick-idea-dialog"
          projects={projects}
          defaultProjectId={defaultProjectId}
          onClose={onClose}
          onCreated={onCreated}
        />
      )}
    </AnimatePresence>
  );
}

function QuickIdeaDialog({
  projects,
  defaultProjectId,
  onClose,
  onCreated,
}: Omit<QuickIdeaModalProps, 'open'>) {
  const { tx } = useI18n();
  const reduceMotion = useReducedMotion();
  const initialDraft = loadIdeaDraft(IDEA_MODAL_DRAFT_KEY);

  const [content, setContent] = useState(() => initialDraft?.content ?? '');
  const [projectId, setProjectId] = useState(() =>
    initialDraft ? initialDraft.projectId : defaultProjectId || IDEA_PROJECT_AUTO,
  );
  const [draftSaved, setDraftSaved] = useState(() => Boolean(initialDraft?.content));
  const [submitting, setSubmitting] = useState(false);

  const dialogRef = useRef<HTMLDivElement>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const { triggerError, clearError, fieldClass, errorMessage } = useFieldShake<'content'>();

  useModalLayer('quick-idea-modal', onClose, {
    dialogRef,
    initialFocusRef: textareaRef,
  });

  useEffect(() => {
    if (
      projectId &&
      projectId !== IDEA_PROJECT_AUTO &&
      !projects.some((p) => p.id === projectId)
    ) {
      setProjectId(IDEA_PROJECT_AUTO);
    }
  }, [projects, projectId]);

  useEffect(() => {
    const saved = saveIdeaDraft(IDEA_MODAL_DRAFT_KEY, { content, projectId });
    setDraftSaved(saved && content.trim().length > 0);
  }, [content, projectId]);

  const handleClearDraft = () => {
    setContent('');
    setProjectId(defaultProjectId || IDEA_PROJECT_AUTO);
    clearIdeaDraft(IDEA_MODAL_DRAFT_KEY);
    setDraftSaved(false);
    clearError('content');
    textareaRef.current?.focus();
  };

  const submitIdea = async () => {
    if (submitting) return;
    const trimmed = content.trim();
    if (!trimmed) {
      const msg = tx('请先写下灵感内容', 'Please enter your idea');
      triggerError('content', msg);
      textareaRef.current?.focus();
      return;
    }
    setSubmitting(true);
    clearError('content');
    try {
      const isAutoProject = projectId === IDEA_PROJECT_AUTO;
      const explicitProjectId = !isAutoProject && projectId ? projectId : null;
      const linked = explicitProjectId ? projects.find((p) => p.id === explicitProjectId) : undefined;
      const created = await hubApi.createIdea({
        content: trimmed,
        project_id: explicitProjectId,
        auto_match_project: isAutoProject,
        project_hint: linked?.name,
        source: 'topbar',
      });
      clearIdeaDraft(IDEA_MODAL_DRAFT_KEY);
      const cached = getCachedIdeas();
      if (cached) {
        setCachedIdeas([created, ...cached.filter((i) => i.id !== created.id)]);
      }
      onCreated();
      if (isAutoProject) {
        toast.success(
          created.project_name
            ? tx(
                `Decisions 已归类到「${created.project_name}」`,
                `Decisions matched "${created.project_name}"`,
              )
            : tx('灵感已保存（通用）', 'Idea saved (General)'),
        );
      } else {
        toast.success(
          linked
            ? tx(`已记入「${linked.name}」`, `Saved to "${linked.name}"`)
            : tx('灵感已保存（通用）', 'Idea saved (General)'),
        );
      }
      onClose();
    } catch (err) {
      const msg = err instanceof Error ? err.message : tx('保存失败', 'Save failed');
      triggerError('content', msg);
      textareaRef.current?.focus();
    } finally {
      setSubmitting(false);
    }
  };

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    void submitIdea();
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
        data-testid="quick-idea-modal"
        role="dialog"
        aria-modal="true"
        aria-label={tx('记灵感', 'Quick Idea')}
        tabIndex={-1}
        initial={reduceMotion ? false : { opacity: 0, scale: 0.96, y: -8 }}
        animate={{ opacity: 1, scale: 1, y: 0, transition: SPRING_MODAL_ENTER }}
        exit={
          reduceMotion
            ? { opacity: 0, transition: FAST_EXIT_TRANSITION }
            : { opacity: 0, scale: 0.97, y: -4, transition: FAST_EXIT_TRANSITION }
        }
        className="wf-dialog"
      >
        <div className="wf-dialog__header flex items-center justify-between gap-2">
          <div className="flex items-center gap-2 text-[15px] font-semibold text-[#0F172A]">
            <Lightbulb className="h-4 w-4 text-[#4F46E5]" aria-hidden="true" />
            <span>{tx('记灵感', 'Quick Idea')}</span>
            {draftSaved && (
              <span
                data-testid="quick-idea-draft-badge"
                className="rounded-full border border-[#E2E8F0] bg-[#F8FAFC] px-2 py-0.5 text-[11px] font-medium text-[#64748B]"
              >
                {tx('草稿已保存', 'Draft saved')}
              </span>
            )}
          </div>
          <IconButton
            onClick={onClose}
            label={tx('关闭', 'Close')}
            icon={<X />}
          />
        </div>

        <form noValidate onSubmit={handleSubmit} className="flex min-h-0 flex-col">
          <div className="wf-dialog__body space-y-4 px-4 py-4">
            <FormField
              label={tx('灵感内容', 'Idea')}
              error={errorMessage('content')}
            >
              {(attrs) => (
                <textarea
                  {...attrs}
                  ref={textareaRef}
                  data-testid="quick-idea-content"
                  rows={3}
                  value={content}
                  onChange={(e) => {
                    setContent(e.target.value);
                    clearError('content');
                  }}
                  onKeyDown={(e) => {
                    if (
                      (e.ctrlKey || e.metaKey) &&
                      e.key === 'Enter' &&
                      !submitting &&
                      !e.nativeEvent.isComposing
                    ) {
                      e.preventDefault();
                      void submitIdea();
                    }
                  }}
                  placeholder={tx('写下你的灵感… (Ctrl+Enter 保存)', 'Write your idea... (Ctrl+Enter to save)')}
                  className={fieldClass('content', 'wf-input')}
                />
              )}
            </FormField>
            <FormField label={tx('关联项目', 'Project')}>
              {(attrs) => (
                <div className="wf-field-icon">
                  <FolderKanban aria-hidden="true" />
                  <select
                    {...attrs}
                    data-testid="quick-idea-project"
                    value={projectId}
                    onChange={(e) => setProjectId(e.target.value)}
                    className="wf-input"
                  >
                    <option value={IDEA_PROJECT_AUTO}>
                      {tx('✨ 让 Decisions 判断', '✨ Auto (Decisions)')}
                    </option>
                    <option value="">{tx('通用（暂不绑定项目）', 'General (Unlinked)')}</option>
                    {projects.map((p) => (
                      <option key={p.id} value={p.id}>
                        {p.name}
                      </option>
                    ))}
                  </select>
                </div>
              )}
            </FormField>
          </div>

          <div className="wf-dialog__footer flex flex-wrap items-center justify-between gap-2">
            <div>
              {content.length > 0 && (
                <Button
                  type="button"
                  data-testid="quick-idea-clear-draft"
                  variant="ghost"
                  size="sm"
                  onClick={handleClearDraft}
                >
                  {tx('清空', 'Clear')}
                </Button>
              )}
            </div>
            <div className="flex items-center gap-2">
              <Button type="button" variant="secondary" size="md" onClick={onClose}>
                {tx('取消', 'Cancel')}
              </Button>
              <Button
                type="submit"
                data-testid="quick-idea-submit"
                variant="primary"
                size="md"
                loading={submitting}
                disabled={!content.trim() || submitting}
              >
                {submitting ? tx('保存中…', 'Saving…') : tx('保存', 'Save')}
              </Button>
            </div>
          </div>
        </form>
      </motion.div>
    </motion.div>
  );
}

export default QuickIdeaModal;
