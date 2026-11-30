import { useCallback, useEffect, useState, type FormEvent } from 'react';
import { ArrowLeft, Globe, Lock, Plus, Send } from 'lucide-react';
import { toast } from 'sonner';
import { ApiClientError, hubApi, relayApi } from '../api/client';
import { MobileMetricsChart } from '../components/Charts';
import {
  PROJECT_STATUS_THEMES,
  ProjectStatusBadge,
  StalledBadge,
} from '../components/StatusBadge';
import { Button, MorphButton } from '../components/ui/Button';
import { useI18n } from '../i18n';
import type {
  GlobalAnalyticsDto,
  IdeaDto,
  MobileOverviewResponse,
  ProjectDto,
} from '../types/api';

const IS_RELAY_TARGET =
  import.meta.env.VITE_TARGET === 'relay' || import.meta.env.MODE === 'relay';

export function MobileView({ onGoDesktop }: { onGoDesktop?: () => void }) {
  if (IS_RELAY_TARGET) {
    return <RelayMobileView />;
  }
  return <HubMobileView onGoDesktop={onGoDesktop} />;
}

function RelayMobileView() {
  const { tx, lang, toggleLang } = useI18n();
  const [tokenInput, setTokenInput] = useState('');
  const [activeToken, setActiveToken] = useState<string | null>(null);
  const [overview, setOverview] = useState<MobileOverviewResponse | null>(null);
  const [unlocking, setUnlocking] = useState(false);
  const [authError, setAuthError] = useState<string | null>(null);

  const [ideaTitle, setIdeaTitle] = useState('');
  const [ideaTags, setIdeaTags] = useState('');
  const [noteProject, setNoteProject] = useState('');
  const [noteBody, setNoteBody] = useState('');
  const [captureStatus, setCaptureStatus] = useState<'idle' | 'loading' | 'success'>('idle');
  const [noteStatus, setNoteStatus] = useState<'idle' | 'loading' | 'success'>('idle');

  useEffect(() => {
    if (captureStatus !== 'success') return;
    const t = window.setTimeout(() => setCaptureStatus('idle'), 1400);
    return () => window.clearTimeout(t);
  }, [captureStatus]);

  useEffect(() => {
    if (noteStatus !== 'success') return;
    const t = window.setTimeout(() => setNoteStatus('idle'), 1400);
    return () => window.clearTimeout(t);
  }, [noteStatus]);

  const handleUnlock = async (e: FormEvent) => {
    e.preventDefault();
    const candidate = tokenInput.trim();
    if (!candidate) {
      setAuthError(tx('请输入访问口令', 'Enter relay token'));
      return;
    }
    setUnlocking(true);
    setAuthError(null);
    try {
      const data = await relayApi.getOverview(candidate);
      setActiveToken(candidate);
      setOverview(data);
      setTokenInput('');
      if (data.projects.length > 0) {
        setNoteProject(data.projects[0].slug);
      }
      toast.success(tx('已解锁移动视图', 'Relay unlocked'));
    } catch (err) {
      if (err instanceof ApiClientError && (err.status === 401 || err.status === 403)) {
        setAuthError(tx('口令无效，请重试', 'Invalid token'));
      } else {
        setAuthError(err instanceof Error ? err.message : tx('解锁失败', 'Unlock failed'));
      }
    } finally {
      setUnlocking(false);
    }
  };

  const handleLock = () => {
    setActiveToken(null);
    setOverview(null);
    setIdeaTitle('');
    setIdeaTags('');
    setNoteProject('');
    setNoteBody('');
    setAuthError(null);
    setCaptureStatus('idle');
    setNoteStatus('idle');
  };

  const refreshOverview = async (token: string) => {
    try {
      const data = await relayApi.getOverview(token);
      setOverview(data);
    } catch {
      // keep existing overview
    }
  };

  const handleCaptureIdea = async (e: FormEvent) => {
    e.preventDefault();
    if (!activeToken || !ideaTitle.trim()) return;
    setCaptureStatus('loading');
    try {
      const tags = ideaTags
        .split(/[,\s]+/)
        .map((t) => t.replace(/^#/, '').trim())
        .filter(Boolean);
      await relayApi.postWebhookIdea(activeToken, {
        title: ideaTitle.trim(),
        tags,
        source_device: 'mobile-pwa',
      });
      setIdeaTitle('');
      setIdeaTags('');
      setCaptureStatus('success');
      toast.success(tx('已闪记至中继站', 'Captured to relay'));
      await refreshOverview(activeToken);
    } catch (err) {
      setCaptureStatus('idle');
      toast.error(err instanceof Error ? err.message : tx('闪记失败', 'Capture failed'));
    }
  };

  const handleQuickNote = async (e: FormEvent) => {
    e.preventDefault();
    if (!activeToken || !noteBody.trim()) return;
    setNoteStatus('loading');
    try {
      const target = noteProject || 'general';
      await relayApi.postWebhookIdea(activeToken, {
        title: `[Note:${target}] ${noteBody.trim().slice(0, 60)}`,
        body: noteBody.trim(),
        tags: ['note', target],
        source_device: 'mobile-pwa',
      });
      setNoteBody('');
      setNoteStatus('success');
      toast.success(tx('进度速记已入队同步', 'Note queued for sync'));
      await refreshOverview(activeToken);
    } catch (err) {
      setNoteStatus('idle');
      toast.error(err instanceof Error ? err.message : tx('发送失败', 'Note failed'));
    }
  };

  if (!activeToken || !overview) {
    return (
      <div className="workbench-canvas min-h-screen flex items-center justify-center px-4 py-8">
        <form
          id="unlock-form"
          onSubmit={handleUnlock}
          className="panel-enter surface-card relative overflow-hidden w-full max-w-sm rounded-2xl p-5 space-y-4"
        >
          <div
            aria-hidden="true"
            className="absolute inset-x-0 top-0 h-1.5 bg-gradient-to-r from-[#2563EB] via-[#06B6D4] to-[#7C3AED]"
          />
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Lock className="h-4 w-4 text-[#2563EB]" />
              <h1 className="text-[16px] font-bold text-[#0F172A]">
                {tx('访问解锁', 'Relay Access')}
              </h1>
            </div>
            <button
              type="button"
              onClick={toggleLang}
              className="rounded-lg border border-[#D5DFEE] bg-white px-2 py-0.5 text-[11.5px] font-semibold text-[#475569]"
            >
              {lang === 'zh' ? '中/EN' : 'EN/中'}
            </button>
          </div>
          <input
            data-testid="relay-token-input"
            type="password"
            value={tokenInput}
            onChange={(e) => setTokenInput(e.target.value)}
            placeholder={tx('输入访问口令', 'Enter relay token')}
            className="rubber-input min-h-[44px] w-full rounded-xl border border-[#CBD5E1] bg-white px-3 py-2 text-[14px] text-[#0F172A] focus:outline-none"
          />
          {authError && (
            <div className="text-[13px] text-[#BE123C]">{authError}</div>
          )}
          <Button
            data-testid="relay-unlock-btn"
            type="submit"
            variant="primary"
            size="touch"
            loading={unlocking}
            className="w-full"
          >
            {unlocking ? tx('解锁中…', 'Unlocking...') : tx('解锁', 'Unlock')}
          </Button>
        </form>
      </div>
    );
  }

  const metrics = overview.global_metrics;

  return (
    <div className="workbench-canvas panel-enter min-h-screen px-3 py-4 max-w-lg mx-auto space-y-4">
      <header className="flex items-center justify-between gap-2">
        <h1 className="text-[18px] font-bold text-[#0F172A]">
          Work Flow
        </h1>
        <div className="flex items-center gap-1.5">
          <Button
            variant="secondary"
            size="sm"
            leadingIcon={<Globe className="h-3.5 w-3.5 text-[#6366F1]" />}
            onClick={toggleLang}
          >
            {lang === 'zh' ? '中/EN' : 'EN/中'}
          </Button>
          <Button
            variant="secondary"
            size="sm"
            onClick={handleLock}
          >
            {tx('锁定', 'Lock')}
          </Button>
        </div>
      </header>

      {overview.workflow_brief && (
        <details
          data-testid="mobile-workflow-brief"
          className="surface-card rounded-2xl border border-[#DBEAFE] bg-[#F8FAFF] px-3.5 py-2.5 text-[12.5px]"
        >
          <summary className="flex cursor-pointer list-none items-center justify-between gap-2 font-semibold text-[#0F172A]">
            <span>{tx('今日作战简报', 'Daily Brief')}</span>
            <span className="rounded-full bg-[#EFF6FF] px-2 py-0.5 text-[11px] font-semibold text-[#1D4ED8] tabular-nums">
              {overview.workflow_brief.health_score}/100
            </span>
          </summary>
          <div className="mt-2 space-y-1.5 text-[12px] text-[#334155]">
            <div className="text-[#475569]">{overview.workflow_brief.wip_summary}</div>
            {(overview.workflow_brief.dominant_client || overview.workflow_brief.dominant_model) && (
              <div className="font-mono text-[11px] text-[#2563EB]">
                {[overview.workflow_brief.dominant_client, overview.workflow_brief.dominant_model]
                  .filter(Boolean)
                  .join(' · ')}
              </div>
            )}
            {overview.workflow_brief.daily_focus.slice(0, 3).map((item, idx) => (
              <div key={idx} className="truncate">
                • {item}
              </div>
            ))}
            {overview.workflow_brief.pinned_experiences.slice(0, 2).map((exp, idx) => (
              <div key={idx} className="rounded-lg bg-white px-2 py-1 text-[11px] text-[#475569] truncate">
                ★ {exp}
              </div>
            ))}
          </div>
        </details>
      )}

      <form
        onSubmit={handleCaptureIdea}
        className="surface-card relative overflow-hidden rounded-2xl p-3.5 space-y-2.5"
      >
        <h2 className="text-[15px] font-bold text-[#0F172A]">
          {tx('闪记灵感', 'Quick Capture')}
        </h2>
        <input
          data-testid="mobile-idea-input"
          type="text"
          value={ideaTitle}
          onChange={(e) => setIdeaTitle(e.target.value)}
          placeholder={tx('记录灵感…', 'Capture idea...')}
          className="rubber-input min-h-[44px] w-full rounded-xl border border-[#CBD5E1] bg-white px-3 py-2 text-[14px] focus:outline-none"
        />
        <div className="flex items-center gap-2">
          <input
            type="text"
            value={ideaTags}
            onChange={(e) => setIdeaTags(e.target.value)}
            placeholder={tx('#标签', '#tags')}
            className="rubber-input min-h-[44px] min-w-0 flex-1 rounded-xl border border-[#CBD5E1] bg-white px-2.5 py-2 text-[13px] focus:outline-none"
          />
          <MorphButton
            data-testid="mobile-idea-submit"
            type="submit"
            variant="primary"
            size="touch"
            status={captureStatus}
            disabled={!ideaTitle.trim()}
            idleLabel={tx('闪记', 'Capture')}
            loadingLabel={tx('发送中', 'Sending')}
            successLabel={tx('已记录', 'Saved')}
            idleIcon={<Plus className="h-3.5 w-3.5" />}
          />
        </div>
      </form>

      <section className="surface-card relative overflow-hidden rounded-2xl p-3.5 space-y-2">
        <div aria-hidden="true" className="absolute inset-x-0 top-0 h-1 bg-gradient-to-r from-[#2563EB] via-[#06B6D4] to-[#059669]" />
        <div className="flex items-center justify-between text-[13px]">
          <h2 className="text-[15px] font-bold text-[#0F172A]">{tx('进度概览', 'Metrics')}</h2>
          <span className="text-[#475569] tabular-nums">
            {tx(
              `${metrics.total_projects} 项目 / ${metrics.stalled_projects} 停滞`,
              `${metrics.total_projects} projects / ${metrics.stalled_projects} stalled`,
            )}
          </span>
        </div>
        <MobileMetricsChart items={metrics.projects_by_status ?? []} />
      </section>

      <form
        onSubmit={handleQuickNote}
        className="surface-card rounded-2xl p-3.5 space-y-2"
      >
        <h2 className="text-[15px] font-bold text-[#0F172A]">{tx('进度速记', 'Quick Note')}</h2>
        <select
          aria-label={tx('选择项目', 'Project for quick note')}
          value={noteProject}
          onChange={(e) => setNoteProject(e.target.value)}
          className="min-h-[44px] w-full rounded-xl border border-[#CBD5E1] bg-white px-2.5 py-2 text-[13px]"
        >
          <option value="general">{tx('通用', 'General')}</option>
          {overview.projects.map((p) => (
            <option key={p.id} value={p.slug}>
              {p.name}
            </option>
          ))}
        </select>
        <div className="flex items-center gap-2">
          <input
            type="text"
            value={noteBody}
            onChange={(e) => setNoteBody(e.target.value)}
            placeholder={tx('记录进展…', 'Progress note...')}
            className="rubber-input min-h-[44px] min-w-0 flex-1 rounded-xl border border-[#CBD5E1] bg-white px-2.5 py-2 text-[13px] focus:outline-none"
          />
          <MorphButton
            type="submit"
            variant="subtle"
            size="touch"
            status={noteStatus}
            disabled={!noteBody.trim()}
            idleLabel={tx('发送', 'Send')}
            loadingLabel={tx('发送中', 'Sending')}
            successLabel={tx('已发送', 'Sent')}
            idleIcon={<Send className="h-3.5 w-3.5" />}
          />
        </div>
      </form>

      <section className="space-y-2.5">
        <h2 className="text-[15px] font-bold text-[#0F172A]">{tx('我的项目', 'Projects')}</h2>
        {overview.projects.map((p) => {
          const theme = PROJECT_STATUS_THEMES[p.status] ?? PROJECT_STATUS_THEMES.incubating;
          return (
            <article
              key={p.id}
              className={`surface-card card-interactive relative overflow-hidden rounded-2xl border ${theme.cardBorder} p-3.5 space-y-1.5 min-w-0`}
            >
              <div aria-hidden="true" className={`absolute inset-x-0 top-0 h-1 ${theme.barCls}`} />
              <div className="flex flex-wrap items-center gap-2 pt-0.5">
                <span className="font-bold text-[#0F172A] break-all">
                  {p.name}
                </span>
                <ProjectStatusBadge status={p.status} />
                {p.stalled && <StalledBadge staleDays={p.stale_days} />}
              </div>
              {p.next_action && (
                <p className="text-[13px] text-[#475569] break-words">
                  {tx('下一步：', 'Next: ')}
                  {p.next_action.slice(0, 180)}
                </p>
              )}
            </article>
          );
        })}
      </section>

      {overview.recent_ideas.length > 0 && (
        <section className="space-y-2">
          <h2 className="text-[15px] font-bold text-[#0F172A]">
            {tx('最近灵感', 'Recent Ideas')}
          </h2>
          <div className="surface-card rounded-2xl divide-y divide-[#EEF3FA]">
            {overview.recent_ideas.slice(0, 8).map((idea) => (
              <div key={idea.id} className="px-3.5 py-2.5 text-[13px] break-words">
                {idea.title}
              </div>
            ))}
          </div>
        </section>
      )}
    </div>
  );
}

function HubMobileView({ onGoDesktop }: { onGoDesktop?: () => void }) {
  const { tx, lang, toggleLang } = useI18n();
  const [projects, setProjects] = useState<ProjectDto[]>([]);
  const [analytics, setAnalytics] = useState<GlobalAnalyticsDto | null>(null);
  const [ideas, setIdeas] = useState<IdeaDto[]>([]);

  const [ideaTitle, setIdeaTitle] = useState('');
  const [noteProjectId, setNoteProjectId] = useState('');
  const [noteNext, setNoteNext] = useState('');
  const [captureStatus, setCaptureStatus] = useState<'idle' | 'loading' | 'success'>('idle');
  const [updateStatus, setUpdateStatus] = useState<'idle' | 'loading' | 'success'>('idle');

  useEffect(() => {
    if (captureStatus !== 'success') return;
    const t = window.setTimeout(() => setCaptureStatus('idle'), 1400);
    return () => window.clearTimeout(t);
  }, [captureStatus]);

  useEffect(() => {
    if (updateStatus !== 'success') return;
    const t = window.setTimeout(() => setUpdateStatus('idle'), 1400);
    return () => window.clearTimeout(t);
  }, [updateStatus]);

  const loadData = useCallback(async () => {
    try {
      const [pList, aData, iList] = await Promise.all([
        hubApi.listProjects(),
        hubApi.getGlobalAnalytics(),
        hubApi.listIdeas({ limit: 10 }),
      ]);
      setProjects(pList);
      setAnalytics(aData);
      setIdeas(iList);
      setNoteProjectId((prev) =>
        prev && pList.some((p) => p.id === prev) ? prev : pList[0]?.id || '',
      );
    } catch {
      // keep last known state
    }
  }, []);

  useEffect(() => {
    void loadData();
    const es = new EventSource('/api/v1/events');
    let timer: number | null = null;
    let pendingRefresh = false;

    const scheduleRefresh = () => {
      if (document.hidden) {
        pendingRefresh = true;
        if (timer !== null) {
          window.clearTimeout(timer);
          timer = null;
        }
        return;
      }
      if (timer !== null) {
        window.clearTimeout(timer);
      }
      timer = window.setTimeout(() => {
        timer = null;
        if (document.hidden) {
          pendingRefresh = true;
          return;
        }
        void loadData();
      }, 1200);
    };

    const onVisibilityChange = () => {
      if (document.hidden) {
        if (timer !== null) {
          window.clearTimeout(timer);
          timer = null;
          pendingRefresh = true;
        }
        return;
      }
      if (pendingRefresh) {
        pendingRefresh = false;
        void loadData();
      }
    };

    for (const evt of [
      'idea_created',
      'project_updated',
      'project_deleted',
      'handoff_created',
      'sync_completed',
    ]) {
      es.addEventListener(evt, scheduleRefresh);
    }
    document.addEventListener('visibilitychange', onVisibilityChange);
    return () => {
      es.close();
      document.removeEventListener('visibilitychange', onVisibilityChange);
      if (timer !== null) {
        window.clearTimeout(timer);
      }
    };
  }, [loadData]);

  const handleCapture = async (e: FormEvent) => {
    e.preventDefault();
    if (!ideaTitle.trim()) return;
    setCaptureStatus('loading');
    try {
      await hubApi.createIdea({
        content: ideaTitle.trim(),
        source: 'mobile-hub',
      });
      setIdeaTitle('');
      setCaptureStatus('success');
      toast.success(tx('灵感已保存', 'Idea saved'));
      await loadData();
    } catch (err) {
      setCaptureStatus('idle');
      toast.error(err instanceof Error ? err.message : tx('保存失败', 'Save failed'));
    }
  };

  const handleQuickNext = async (e: FormEvent) => {
    e.preventDefault();
    if (!noteProjectId || !noteNext.trim()) return;
    setUpdateStatus('loading');
    try {
      await hubApi.updateProject(noteProjectId, {
        next_action: noteNext.trim(),
      });
      setNoteNext('');
      setUpdateStatus('success');
      toast.success(tx('下一步已更新', 'Next action updated'));
      await loadData();
    } catch (err) {
      setUpdateStatus('idle');
      toast.error(err instanceof Error ? err.message : tx('更新失败', 'Update failed'));
    }
  };

  return (
    <div className="workbench-canvas panel-enter min-h-screen px-4 py-5 max-w-lg mx-auto space-y-5">
      <header className="flex items-center justify-between gap-2">
        <h1 className="text-[20px] font-semibold tracking-[-0.02em] text-[#0F172A]">
          Work Flow
        </h1>
        <div className="flex items-center gap-2">
          <Button
            variant="secondary"
            size="sm"
            leadingIcon={<Globe className="h-3.5 w-3.5 text-[#4F46E5]" />}
            onClick={toggleLang}
          >
            {lang === 'zh' ? '中/EN' : 'EN/中'}
          </Button>
          {onGoDesktop && (
            <Button
              variant="secondary"
              size="sm"
              leadingIcon={<ArrowLeft className="h-3.5 w-3.5" />}
              onClick={onGoDesktop}
            >
              {tx('桌面版', 'Desktop')}
            </Button>
          )}
        </div>
      </header>

      <form
        onSubmit={handleCapture}
        className="surface-card relative overflow-hidden rounded-2xl p-4 space-y-3"
      >
        <h2 className="text-[15px] font-semibold text-[#0F172A]">
          {tx('闪记灵感', 'Quick Capture')}
        </h2>
        <div className="flex items-center gap-2">
          <input
            data-testid="mobile-idea-input"
            type="text"
            value={ideaTitle}
            onChange={(e) => setIdeaTitle(e.target.value)}
            placeholder={tx('记录灵感…', 'Capture idea...')}
            className="rubber-input min-h-[44px] min-w-0 flex-1 rounded-xl border border-[#D6DCE6] bg-white px-3.5 py-2 text-[14px] text-[#0F172A] placeholder:text-[#526074] focus:outline-none"
          />
          <MorphButton
            data-testid="mobile-idea-submit"
            type="submit"
            variant="primary"
            size="touch"
            status={captureStatus}
            disabled={!ideaTitle.trim()}
            idleLabel={tx('闪记', 'Capture')}
            loadingLabel={tx('保存中', 'Saving')}
            successLabel={tx('已保存', 'Saved')}
            idleIcon={<Plus className="h-3.5 w-3.5" />}
          />
        </div>
      </form>

      <section className="surface-card relative overflow-hidden rounded-2xl p-4 space-y-3">
        <div className="flex items-center justify-between text-[13px]">
          <h2 className="text-[15px] font-semibold text-[#0F172A]">{tx('进度概览', 'Metrics')}</h2>
          <span className="text-[#475569] tabular-nums">
            {tx(
              `${analytics?.total_projects ?? projects.length} 项目 / ${analytics?.inbox_ideas ?? 0} 灵感`,
              `${analytics?.total_projects ?? projects.length} projects / ${analytics?.inbox_ideas ?? 0} inbox`,
            )}
          </span>
        </div>
        <MobileMetricsChart items={analytics?.projects_by_status ?? []} />
      </section>

      {projects.length > 0 && (
        <form
          onSubmit={handleQuickNext}
          className="surface-card rounded-2xl p-4 space-y-2.5"
        >
          <h2 className="text-[15px] font-semibold text-[#0F172A]">
            {tx('更新下一步', 'Next Action')}
          </h2>
          <select
            aria-label={tx('目标项目', 'Target project')}
            value={noteProjectId}
            onChange={(e) => setNoteProjectId(e.target.value)}
            className="min-h-[44px] w-full rounded-xl border border-[#D6DCE6] bg-white px-3 py-2 text-[13.5px] text-[#0F172A]"
          >
            {projects.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
          <div className="flex items-center gap-2">
            <input
              type="text"
              value={noteNext}
              onChange={(e) => setNoteNext(e.target.value)}
              placeholder={tx('下一步…', 'Next action...')}
              className="rubber-input min-h-[44px] min-w-0 flex-1 rounded-xl border border-[#D6DCE6] bg-white px-3 py-2 text-[13.5px] focus:outline-none"
            />
            <MorphButton
              type="submit"
              variant="subtle"
              size="touch"
              status={updateStatus}
              disabled={!noteNext.trim()}
              idleLabel={tx('更新', 'Update')}
              loadingLabel={tx('保存中', 'Saving')}
              successLabel={tx('已更新', 'Done')}
            />
          </div>
        </form>
      )}

      <section className="space-y-3">
        <h2 className="text-[15px] font-semibold text-[#0F172A]">{tx('我的项目', 'Projects')}</h2>
        {projects.length === 0 ? (
          <div className="surface-card rounded-2xl p-6 text-center text-[13.5px] text-[#526074]">
            {tx('暂无项目', 'No projects.')}
          </div>
        ) : (
          projects.map((p) => {
            const theme = PROJECT_STATUS_THEMES[p.status] ?? PROJECT_STATUS_THEMES.incubating;
            return (
              <article
                key={p.id}
                className={`surface-card card-interactive relative overflow-hidden rounded-2xl border ${theme.cardBorder} p-4 space-y-2 min-w-0`}
              >
                <div aria-hidden="true" className={`absolute inset-x-0 top-0 h-[3px] ${theme.barCls}`} />
                <div className="flex flex-wrap items-center gap-2 pt-0.5">
                  <span className="font-semibold text-[#0F172A] break-all">
                    {p.name}
                  </span>
                  <ProjectStatusBadge status={p.status} />
                  {p.stalled && <StalledBadge staleDays={p.stale_days} />}
                </div>
                {p.next_action && (
                  <p className="text-[13px] leading-relaxed text-[#475569] break-words">
                    {tx('下一步：', 'Next: ')}
                    {p.next_action.slice(0, 180)}
                  </p>
                )}
              </article>
            );
          })
        )}
      </section>

      {ideas.length > 0 && (
        <section className="space-y-2.5">
          <h2 className="text-[15px] font-semibold text-[#0F172A]">
            {tx('最近灵感', 'Recent Ideas')}
          </h2>
          <div className="surface-card rounded-2xl divide-y divide-[#EEF2F7]">
            {ideas.slice(0, 6).map((i) => (
              <div key={i.id} className="px-4 py-3 text-[13.5px] text-[#0F172A] break-words">
                {i.title}
              </div>
            ))}
          </div>
        </section>
      )}
    </div>
  );
}
