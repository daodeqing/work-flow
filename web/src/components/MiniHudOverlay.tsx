import { useEffect, useState, type FormEvent } from 'react';
import { Activity, FolderOpen, Lightbulb, Sparkles, X } from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import { hubApi } from '../api/client';
import { intelligenceApi } from '../api/intelligence';
import { useI18n } from '../i18n';
import type { PortfolioBriefDto, ProjectDto } from '../types/api';
import { Button } from './ui/Button';
import { useModalLayer } from './ui/modalStack';
import { FAST_EXIT_TRANSITION, SPRING_MODAL_ENTER } from './ui/motion';

interface MiniHudOverlayProps {
  open: boolean;
  onClose: () => void;
  projects: ProjectDto[];
  onSelectProject: (p: ProjectDto) => void;
  onIdeasChanged: () => void;
  onOpenAdvisor: () => void;
  onNotice: (msg: string) => void;
}

export function MiniHudOverlay({
  open,
  onClose,
  projects,
  onSelectProject,
  onIdeasChanged,
  onOpenAdvisor,
  onNotice,
}: MiniHudOverlayProps) {
  return (
    <AnimatePresence>
      {open && (
        <MiniHudOverlayInner
          key="mini-hud-inner"
          onClose={onClose}
          projects={projects}
          onSelectProject={onSelectProject}
          onIdeasChanged={onIdeasChanged}
          onOpenAdvisor={onOpenAdvisor}
          onNotice={onNotice}
        />
      )}
    </AnimatePresence>
  );
}

function MiniHudOverlayInner({
  onClose,
  projects,
  onSelectProject,
  onIdeasChanged,
  onOpenAdvisor,
  onNotice,
}: Omit<MiniHudOverlayProps, 'open'>) {
  const { tx } = useI18n();
  useModalLayer('mini-hud-overlay', onClose);

  const [portfolio, setPortfolio] = useState<PortfolioBriefDto | null>(null);
  const [quickInput, setQuickInput] = useState('');
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    let active = true;
    intelligenceApi
      .getPortfolioBrief()
      .then((res) => {
        if (active) setPortfolio(res);
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, []);

  const recentProjects = projects
    .filter((p) => p.status === 'in_progress' || p.status === 'incubating')
    .slice(0, 3);

  const handleCapture = async (e: FormEvent) => {
    e.preventDefault();
    const text = quickInput.trim();
    if (!text) return;
    setSaving(true);
    try {
      await hubApi.createIdea({ content: text, source: 'mini_hud' });
      setQuickInput('');
      onIdeasChanged();
      onNotice(tx('灵感已写入收件箱', 'Idea saved to inbox'));
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('保存失败', 'Save failed'));
    } finally {
      setSaving(false);
    }
  };

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1, transition: { duration: 0.12 } }}
      exit={{ opacity: 0, transition: FAST_EXIT_TRANSITION }}
      className="fixed inset-0 z-[1045] flex items-start justify-center bg-[#0F172A]/35 px-4 pt-16"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <motion.div
        role="dialog"
        aria-modal="true"
        data-testid="mini-hud-overlay"
        initial={{ opacity: 0, y: -12, scale: 0.98 }}
        animate={{ opacity: 1, y: 0, scale: 1, transition: SPRING_MODAL_ENTER }}
        exit={{ opacity: 0, y: -8, scale: 0.98, transition: FAST_EXIT_TRANSITION }}
        className="w-full max-w-[480px] rounded-2xl border border-[#CBD5E1] bg-white p-4 shadow-2xl space-y-3"
      >
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <Activity className="h-4 w-4 text-[#2563EB]" />
            <span className="text-[13.5px] font-semibold text-[#0F172A]">
              {tx('Work Flow 迷你控制台', 'Work Flow Mini HUD')}
            </span>
            {portfolio && (
              <span className="rounded-full bg-[#EFF6FF] px-2 py-0.5 text-[11px] font-semibold text-[#1D4ED8] tabular-nums">
                WIP {portfolio.wip_health.in_progress_count}/{portfolio.wip_health.recommended_wip_limit}
              </span>
            )}
          </div>
          <div className="flex items-center gap-1">
            <Button
              size="xs"
              variant="subtle"
              leadingIcon={<Sparkles className="h-3 w-3 text-[#2563EB]" />}
              onClick={() => {
                onClose();
                onOpenAdvisor();
              }}
            >
              {tx('AI 参谋', 'Advisor')}
            </Button>
            <button
              type="button"
              onClick={onClose}
              aria-label={tx('关闭', 'Close')}
              className="rounded-lg p-1 text-[#64748B] hover:bg-[#F1F5F9]"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </div>

        <form onSubmit={handleCapture} className="flex items-center gap-2">
          <div className="relative flex-1 min-w-0">
            <Lightbulb className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[#D97706]" />
            <input
              autoFocus
              type="text"
              value={quickInput}
              onChange={(e) => setQuickInput(e.target.value)}
              placeholder={tx('闪记一条灵感或记录问题…', 'Capture a quick idea...')}
              className="w-full rounded-lg border border-[#D6DCE6] bg-[#FAFBFD] py-1.5 pl-8 pr-2.5 text-[12.5px] focus:border-[#2563EB] focus:bg-white focus:outline-none"
            />
          </div>
          <Button type="submit" size="sm" variant="primary" loading={saving} disabled={!quickInput.trim()}>
            {tx('保存', 'Save')}
          </Button>
        </form>

        {recentProjects.length > 0 && (
          <div className="space-y-1.5">
            <div className="text-[11px] font-semibold uppercase tracking-[0.04em] text-[#64748B]">
              {tx('近期项目快捷入口', 'Recent Projects')}
            </div>
            <div className="grid grid-cols-1 gap-1.5">
              {recentProjects.map((p) => (
                <div
                  key={p.id}
                  className="flex items-center justify-between gap-2 rounded-lg border border-[#E3E8F0] bg-[#FAFBFD] px-2.5 py-1.5"
                >
                  <button
                    type="button"
                    onClick={() => {
                      onClose();
                      onSelectProject(p);
                    }}
                    className="min-w-0 flex-1 text-left"
                  >
                    <div className="text-[12.5px] font-semibold text-[#0F172A] truncate">
                      {p.name}
                    </div>
                    <div className="text-[11px] text-[#64748B] truncate">
                      {p.next_action || p.slug}
                    </div>
                  </button>
                  {p.local_path && (
                    <Button
                      size="xs"
                      variant="ghost"
                      leadingIcon={<FolderOpen className="h-3.5 w-3.5 text-[#0891B2]" />}
                      onClick={() => void hubApi.openProjectDir(p.id).catch(() => undefined)}
                    >
                      {tx('打开', 'Open')}
                    </Button>
                  )}
                </div>
              ))}
            </div>
          </div>
        )}
      </motion.div>
    </motion.div>
  );
}
