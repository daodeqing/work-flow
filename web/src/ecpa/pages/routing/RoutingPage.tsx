import { Suspense, lazy, useCallback, useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Activity, EyeOff, Network, Play, RefreshCw, Save } from '../../../assets/work-flow-action-icons';
import { Dialog } from '../../components/Dialog';
import { Select } from '../../components/Select';
import { UsageRequestTraceDrawer } from '../../components/UsageRequestTraceDrawer';
import { useI18n } from '../../i18n';
import { APP_NAVIGATION_REQUEST_EVENT, type AppNavigationRequest } from '../../navigation';
import { remoteTargetRevision } from '../../services/remoteCpa';
import { applyRoutingPlan, probeRoutingTest, readRoutingBoard, validateRoutingPlan, type RoutingBoard, type RoutingTestProbeResponse } from '../../services/routing';
import { diffPlan, draftFromBoard, resolveRoute, type RoutingDraft } from './routingPlan';
import { PolicyStrip } from './PolicyStrip';
import { TierLadder } from './TierLadder';
import './RoutingPage.css';

const LazyRoutingPlanKonvaMap = lazy(() => import('./RoutingPlanKonvaMap'));

const ROUTING_HIDE_DISABLED_KEY = 'cpa-gui.routing-hide-disabled';

export function RoutingPage() {
  const { t, locale } = useI18n();
  const zh = locale.startsWith('zh');
  const [board, setBoard] = useState<RoutingBoard | null>(null);
  const [plan, setPlan] = useState<RoutingDraft | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [saved, setSaved] = useState(false);
  const [needsRefresh, setNeedsRefresh] = useState(false);
  const [pendingConfirm, setPendingConfirm] = useState(false);
  const [probeModels, setProbeModels] = useState<string[]>([]);
  const [probeModel, setProbeModel] = useState('');
  const [probing, setProbing] = useState(false);
  const [probeError, setProbeError] = useState('');
  const [probeResult, setProbeResult] = useState<RoutingTestProbeResponse | null>(null);
  const [traceRequestId, setTraceRequestId] = useState<string | null>(null);
  const [hideDisabled, setHideDisabled] = useState(() => {
    try {
      return typeof window !== "undefined" && window.localStorage.getItem(ROUTING_HIDE_DISABLED_KEY) === "true";
    } catch {
      return false;
    }
  });
  const toggleHideDisabled = () => {
    setHideDisabled(prev => {
      const next = !prev;
      try {
        if (typeof window !== "undefined") window.localStorage.setItem(ROUTING_HIDE_DISABLED_KEY, String(next));
      } catch { /* storage preference */ }
      return next;
    });
  };
  const diff = board && plan ? diffPlan(board, plan) : null;
  const dirty = !!diff?.changes.length;
  const accept = (value: RoutingBoard) => { setBoard(value); setPlan(draftFromBoard(value)); setNeedsRefresh(false); };
  const refresh = useCallback(async () => {
    setBusy(true); setError(''); setSaved(false);
    try { accept(await readRoutingBoard()); } catch (failure) { setError(String(failure)); } finally { setBusy(false); }
  }, []);
  useEffect(() => { void refresh(); }, [refresh]);
  useEffect(() => {
    let active = true;
    void invoke<{ name?: string; id?: string }[]>('get_core_models', { targetRevision: remoteTargetRevision() })
      .then(list => {
        if (!active || !Array.isArray(list)) return;
        const names = list.map(m => String(m?.name || m?.id || '').trim()).filter(Boolean);
        setProbeModels(names);
        setProbeModel(prev => prev || names[0] || '');
      })
      .catch(() => {});
    return () => { active = false; };
  }, []);
  const runProbeTest = async () => {
    const model = probeModel.trim();
    if (!model || probing) return;
    setProbing(true);
    setProbeError('');
    setProbeResult(null);
    try {
      const res = await probeRoutingTest(model);
      setProbeResult(res);
    } catch (failure) {
      setProbeError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setProbing(false);
    }
  };
  useEffect(() => {
    const navigate = (event: Event) => {
      if (busy || (dirty && !window.confirm(t('routing.leave')))) (event as AppNavigationRequest).preventDefault();
    };
    const unload = (event: BeforeUnloadEvent) => { if (dirty || busy) { event.preventDefault(); event.returnValue = ''; } };
    window.addEventListener(APP_NAVIGATION_REQUEST_EVENT, navigate);
    window.addEventListener('beforeunload', unload);
    return () => { window.removeEventListener(APP_NAVIGATION_REQUEST_EVENT, navigate); window.removeEventListener('beforeunload', unload); };
  }, [busy, dirty, t]);
  let invalidReason = '';
  if (board && diff) {
    try { validateRoutingPlan(board, diff.plan); }
    catch (failure) { invalidReason = failure instanceof Error ? failure.message : String(failure); }
  }
  const apply = async () => {
    if (!diff || busy) return;
    setBusy(true); setError(''); setSaved(false);
    try { accept(await applyRoutingPlan(diff.plan)); setSaved(true); }
    catch (failure) { setError(String(failure)); setNeedsRefresh(true); }
    finally { setBusy(false); }
  };
  const disabled = busy || needsRefresh || !!board?.partial.length;
  const describeChange = (change: NonNullable<typeof diff>['changes'][number]) => {
    const member = board?.members.find(item => item.key === change.key);
      const name = change.kind === 'setting' ? t(`routing.${change.field as keyof RoutingBoard['settings']}`) : (member?.remark || member?.name);
    const field = change.kind === 'priority' ? t('routing.priority') : change.kind === 'weight' ? t('routing.weightIndex', { index: Number(change.field) + 1 }) : '';
    const display = (value: unknown) => typeof value === 'boolean' ? t(value ? 'routing.on' : 'routing.off') : value === null || value === '' ? t('routing.inherited') : value === 'round-robin' || value === 'weighted-round-robin' || value === 'fill-first' ? t(`routing.${value}`) : String(value);
    return { name, field, detail: t('routing.changeDetail', { from: display(change.from), to: display(change.to) }) };
  };
  return <section className="page routing-page" aria-busy={busy}>
    <header className="routing-heading"><div><h1><Network size={24} />{t('routing.title')}</h1><p>{t('routing.description')}</p></div><div className="routing-actions">
      {diff && dirty && <details className="routing-changes"><summary className="routing-summary-pill">{t('routing.changeCount', { count: diff.changes.length })}</summary><div className="routing-change-list routing-change-list--popover">{diff.changes.map((change, index) => { const described = describeChange(change); return <div key={index}><strong>{described.name || t('routing.title')}</strong><span>{described.field}</span><span>{described.detail}</span></div>; })}</div></details>}
      <button type="button" className="secondary-button" disabled={busy} aria-pressed={hideDisabled} onClick={toggleHideDisabled}><EyeOff size={15} /><span>{t('routing.hideDisabled')}</span></button>
      <button type="button" className="secondary-button" disabled={busy} onClick={() => { if (!dirty || window.confirm(t('routing.leave'))) void refresh(); }}><RefreshCw size={15} />{t('routing.refresh')}</button>
      <button type="button" className="secondary-button" disabled={!dirty || busy} onClick={() => { if (board) { setPlan(draftFromBoard(board)); setSaved(false); } }}>{t('routing.reset')}</button>
      <button type="button" className="primary-button" disabled={disabled || !dirty || !!invalidReason} onClick={() => setPendingConfirm(true)}><Save size={15} />{t(busy ? 'routing.saving' : 'routing.apply')}</button>
      {dirty && invalidReason && <p className="routing-action-hint" role="status">{invalidReason}</p>}
    </div></header>
    {pendingConfirm && <Dialog alert className="close-dialog routing-confirm-dialog" backdropClassName="close-dialog-backdrop" tabIndex={-1} labelledBy="routing-confirm-title" describedBy="routing-confirm-description" onClose={() => setPendingConfirm(false)} closeDisabled={busy}>
      <div className="close-dialog-heading"><h2 id="routing-confirm-title">{t('routing.reviewTitle')}</h2></div>
      <p id="routing-confirm-description">{t('routing.reviewHint', { count: diff?.changes.length ?? 0 })}</p>
      <div className="close-dialog-actions">
        <button type="button" className="close-choice-button secondary-button" disabled={busy} onClick={() => setPendingConfirm(false)}><span>{t('common.cancel')}</span></button>
        <button type="button" className="close-choice-button primary-button" disabled={busy} onClick={() => { setPendingConfirm(false); void apply(); }}><span>{busy ? t('routing.saving') : t('routing.apply')}</span></button>
      </div></Dialog>}
    {error && <p role="alert" className="routing-error">{error}</p>}
    {board?.partial.length ? <p role="alert" className="routing-error">{t('routing.partial')} ({board.partial.join(', ')})</p> : null}
    <div role="status" className="routing-status">{saved ? t('routing.saved') : dirty ? t('routing.dirty') : busy ? t('routing.loading') : ''}</div>
    <section className="routing-probe surface-panel" data-testid="routing-probe-bar" aria-labelledby="routing-probe-title">
      <h2 id="routing-probe-title">{zh ? '分发试发验证' : 'Live Routing Probe'}</h2>
      <form className="routing-probe-form" onSubmit={event => {
        event.preventDefault();
        void runProbeTest();
      }}>
        {probeModels.length > 0 && (
          <label>
            <span>{zh ? '可用模型' : 'Available models'}</span>
            <Select
              value={probeModels.includes(probeModel) ? probeModel : ''}
              disabled={probing}
              onChange={event => setProbeModel(event.currentTarget.value)}
            >
              <option value="" disabled>{zh ? '选择一个模型' : 'Choose a model'}</option>
              {probeModels.map(model => <option key={model} value={model}>{model}</option>)}
            </Select>
          </label>
        )}
        <label className="routing-probe-model">
          <span>{zh ? '模型 ID' : 'Model ID'}</span>
          <input
            className="config-dialog-text-input"
            type="text"
            data-testid="routing-probe-model-input"
            value={probeModel}
            readOnly={probing}
            onChange={event => setProbeModel(event.currentTarget.value)}
            placeholder={zh ? '例如 gpt-5.4' : 'For example, gpt-5.4'}
          />
        </label>
        <button
          type="submit"
          data-testid="routing-probe-submit-btn"
          className="secondary-button small-button"
          disabled={probing || !probeModel.trim()}
          aria-busy={probing || undefined}
        >
          {probing ? <RefreshCw size={14} className="spin" aria-hidden="true" /> : <Play size={14} aria-hidden="true" />}
          {probing ? (zh ? '试发中…' : 'Testing…') : (zh ? '发送测试请求' : 'Send Test Request')}
        </button>
      </form>

      {probeError && <p role="alert" className="routing-probe-error">{probeError}</p>}

      {probeResult && (
        <div data-testid="routing-probe-result" className="routing-probe-result">
          <div className="routing-probe-facts" role="status">
            <strong data-outcome={probeResult.ok ? 'success' : 'error'}>
              {probeResult.ok ? (zh ? '试发成功' : 'Succeeded') : (zh ? '试发失败' : 'Failed')}
              {probeResult.httpStatus > 0 ? ` · HTTP ${probeResult.httpStatus}` : ''}
            </strong>
            <span>{probeResult.latencyMs} ms</span>
            {probeResult.failureStage && (
              <span data-outcome="error">{zh ? '阶段' : 'Stage'} {probeResult.failureStage}</span>
            )}
            <span>
              {zh ? '实际命中' : 'Route'}{' '}
              {probeResult.matchedUsageEvent
                ? `${probeResult.resolvedAccount || probeResult.resolvedProvider || '—'} · ${probeResult.resolvedModel || probeResult.responseModel || probeResult.requestedModel}`
                : probeResult.responseModel
                  ? `${probeResult.responseModel}（${zh ? '用量采集尚未落库' : 'usage pending'}）`
                  : (zh ? '暂未关联到底层尝试记录' : 'no matched usage event yet')}
            </span>
            {probeResult.errorMessage && <span data-outcome="error">{probeResult.errorMessage}</span>}
          </div>
          <button
            type="button"
            data-testid="routing-probe-trace-btn"
            className="secondary-button small-button"
            aria-haspopup="dialog"
            onClick={() => setTraceRequestId(probeResult.requestId)}
          >
            <Activity size={14} aria-hidden="true" />
            {zh ? '查看完整链路' : 'View Full Trace'}
          </button>
        </div>
      )}
    </section>
    {board && plan && diff && <>
      <Suspense fallback={<div style={{ height: 152 }} />}>
        <LazyRoutingPlanKonvaMap board={board} draft={plan} tierPriorities={diff.tierPriorities} preview={resolveRoute(board, plan)} />
      </Suspense>
      <div className="routing-workspace"><div className="routing-board"><TierLadder board={board} draft={plan} tierPriorities={diff.tierPriorities} preview={resolveRoute(board, plan)} disabled={disabled} hideDisabled={hideDisabled} onChange={next => { if (diffPlan(board, next)) { setPlan(next); setSaved(false); setError(''); } else setError(t('routing.fixedConflict')); }} /></div>
        <aside className="routing-aside"><PolicyStrip settings={plan.settings} disabled={disabled} onChange={settings => { setPlan({ ...plan, settings }); setSaved(false); }} /></aside>
      </div>
    </>}
    <UsageRequestTraceDrawer requestId={traceRequestId} onClose={() => setTraceRequestId(null)} />
  </section>;
}
