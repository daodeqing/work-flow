import { useEffect, useRef, useState, type FormEvent } from 'react';
import { FolderKanban, Lightbulb, X } from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import { toast } from 'sonner';
import { hubApi } from '../api/client';
import { useFieldShake } from '../hooks/useFieldShake';
import { useI18n } from '../i18n';
import type { ProjectDto } from '../types/api';
import { Button } from './ui/Button';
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
  const [content, setContent] = useState('');
  const [projectId, setProjectId] = useState('');
  const [submitting, setSubmitting] = useState(false);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const { triggerError, clearError, fieldClass } = useFieldShake<'content'>();

  useEffect(() => {
    textareaRef.current?.focus();
  }, []);

  useModalLayer('quick-idea-modal', onClose);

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
      toast.error(msg);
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
      toast.error(msg);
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
      initial={{ opacity: 0 }}
      animate={{ opacity: 1, transition: { duration: 0.14 } }}
      exit={{ opacity: 0, transition: FAST_EXIT_TRANSITION }}
      className="fixed inset-0 z-[1050] flex items-start justify-center bg-[#0F172A]/40 px-4 pt-20 sm:pt-24"
      onClick={(e) => {
        if (e.target === e.currentTarget) {
          onClose();
        }
      }}
    >
      <motion.div
        data-testid="quick-idea-modal"
        role="dialog"
        aria-modal="true"
        aria-label={tx('记灵感', 'Quick Idea')}
        initial={{ opacity: 0, scale: 0.96, y: -8 }}
        animate={{ opacity: 1, scale: 1, y: 0, transition: SPRING_MODAL_ENTER }}
        exit={{ opacity: 0, scale: 0.97, y: -4, transition: FAST_EXIT_TRANSITION }}
        className="w-full max-w-lg rounded-2xl border border-[#CBD5E1] bg-white shadow-[0_24px_60px_-16px_rgb(15_23_42/0.25)] overflow-hidden"
      >
        <div className="flex items-center justify-between border-b border-[#E3E8F0] px-5 py-3.5">
          <div className="flex items-center gap-2 text-[15px] font-semibold text-[#0F172A]">
            <Lightbulb className="h-4 w-4 text-[#4F46E5]" />
            <span>{tx('记灵感', 'Quick Idea')}</span>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label={tx('关闭', 'Close')}
            className="tactile-press rounded-lg p-1.5 text-[#526074] hover:bg-[#F1F4F9] hover:text-[#0F172A]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <form noValidate onSubmit={handleSubmit} className="p-5 space-y-4">
          <textarea
            ref={textareaRef}
            data-testid="quick-idea-content"
            rows={3}
            value={content}
            onChange={(e) => {
              setContent(e.target.value);
              clearError('content');
            }}
            onKeyDown={(e) => {
              if ((e.ctrlKey || e.metaKey) && e.key === 'Enter' && !submitting) {
                e.preventDefault();
                void submitIdea();
              }
            }}
            placeholder={tx('写下你的灵感…', 'Write your idea...')}
            className={fieldClass(
              'content',
              'w-full resize-y rounded-xl border border-[#D6DCE6] bg-[#FAFBFD] px-3.5 py-2.5 text-[14.5px] leading-relaxed text-[#0F172A] placeholder:text-[#526074] transition-colors focus:border-[#93C5FD] focus:bg-white focus:ring-2 focus:ring-[#2563EB]/12 focus:outline-none',
            )}
          />

          <div className="flex flex-wrap items-center justify-between gap-2.5">
            <div className="flex min-w-0 flex-1 items-center gap-2 rounded-lg border border-[#D6DCE6] bg-white px-3 py-1.5">
              <FolderKanban className="h-4 w-4 shrink-0 text-[#4F46E5]" />
              <select
                data-testid="quick-idea-project"
                aria-label={tx('关联项目', 'Project')}
                value={projectId}
                onChange={(e) => setProjectId(e.target.value)}
                className="min-w-0 flex-1 bg-transparent text-[13.5px] font-semibold text-[#0F172A] focus:outline-none"
              >
                <option value="">{tx('通用', 'General')}</option>
                {projects.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                  </option>
                ))}
              </select>
            </div>

            <div className="flex items-center gap-2 shrink-0">
              <Button type="button" variant="secondary" size="md" onClick={onClose}>
                {tx('取消', 'Cancel')}
              </Button>
              <Button
                type="submit"
                data-testid="quick-idea-submit"
                variant="primary"
                size="md"
                loading={submitting}
                disabled={submitting}
              >
                {tx('保存', 'Save')}
              </Button>
            </div>
          </div>
        </form>
      </motion.div>
    </motion.div>
  );
}
