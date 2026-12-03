import { useEffect, useRef, useState, type FormEvent } from 'react';
import { AnimatePresence, motion, useReducedMotion } from 'motion/react';
import { hubApi } from '../api/client';
import { FolderKanban, Lightbulb, X } from '../assets/work-flow-action-icons';
import { useFieldShake } from '../hooks/useFieldShake';
import { useI18n } from '../i18n';
import type { ProjectDto } from '../types/api';
import { Button, IconButton } from './ui/Button';
import { FormField } from './ui/FormField';
import { useModalLayer } from './ui/modalStack';
import { FAST_EXIT_TRANSITION, SPRING_MODAL_ENTER } from './ui/motion';

interface QuickIdeaModalProps {
  open: boolean;
  projects: ProjectDto[];
  onClose: () => void;
  onCreated: () => void;
  onNotice: (msg: string) => void;
}

export function QuickIdeaModal({
  open,
  projects,
  onClose,
  onCreated,
  onNotice,
}: QuickIdeaModalProps) {
  return (
    <AnimatePresence>
      {open && (
        <QuickIdeaDialog
          key="quick-idea-dialog"
          projects={projects}
          onClose={onClose}
          onCreated={onCreated}
          onNotice={onNotice}
        />
      )}
    </AnimatePresence>
  );
}

function QuickIdeaDialog({
  projects,
  onClose,
  onCreated,
  onNotice,
}: Omit<QuickIdeaModalProps, 'open'>) {
  const { tx } = useI18n();
  const reduceMotion = useReducedMotion();
  const [content, setContent] = useState('');
  const [projectId, setProjectId] = useState('');
  const [submitting, setSubmitting] = useState(false);
  const dialogRef = useRef<HTMLDivElement>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const { triggerError, clearError, fieldClass, errorMessage } = useFieldShake<'content'>();
  useModalLayer('quick-idea-modal', onClose, { dialogRef, initialFocusRef: textareaRef });

  useEffect(() => {
    if (projectId && !projects.some((p) => p.id === projectId)) {
      setProjectId('');
    }
  }, [projects, projectId]);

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
      const linked = projectId ? projects.find((p) => p.id === projectId) : undefined;
      await hubApi.createIdea({
        content: trimmed,
        project_id: projectId || null,
        project_hint: linked?.name,
        source: 'topbar',
      });
      onCreated();
      onNotice(
        linked
          ? tx(`已记入「${linked.name}」`, `Saved to "${linked.name}"`)
          : tx('灵感已保存', 'Idea saved'),
      );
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
        <div className="wf-dialog__header flex items-center justify-between">
          <div className="flex items-center gap-2 text-[15px] font-semibold text-[#0F172A]">
            <Lightbulb className="h-4 w-4 text-[#4F46E5]" aria-hidden="true" />
            <span>{tx('记灵感', 'Quick Idea')}</span>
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
                    if ((e.ctrlKey || e.metaKey) && e.key === 'Enter' && !submitting && !e.nativeEvent.isComposing) {
                      e.preventDefault();
                      void submitIdea();
                    }
                  }}
                  placeholder={tx('写下你的灵感…', 'Write your idea...')}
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

          <div className="wf-dialog__footer flex flex-wrap items-center justify-end gap-2">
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
        </form>
      </motion.div>
    </motion.div>
  );
}
