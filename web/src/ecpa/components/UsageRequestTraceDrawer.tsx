import { useEffect, useState } from 'react';
import { Activity, Check, Copy, RefreshCw } from '../../assets/work-flow-action-icons';
import { Dialog } from './Dialog';
import { EmptyState } from './EmptyState';
import { useI18n } from '../i18n';
import { usePrivacyMask } from '../privacy';
import { getUsageRequestTrace, type UsageRequestTrace } from '../services/usage';
import './UsageRequestTraceDrawer.css';

interface UsageRequestTraceDrawerProps {
  requestId: string | null;
  onClose: () => void;
}

type TraceState =
  | { status: 'loading' }
  | { status: 'error'; message: string }
  | { status: 'ready'; trace: UsageRequestTrace };

export function UsageRequestTraceDrawer({ requestId, onClose }: UsageRequestTraceDrawerProps) {
  return requestId ? <UsageRequestTraceContent key={requestId} requestId={requestId} onClose={onClose} /> : null;
}

function UsageRequestTraceContent({ requestId, onClose }: { requestId: string; onClose: () => void }) {
  const { t, locale, formatDate, formatNumber } = useI18n();
  const privacy = usePrivacyMask();
  const zh = locale.startsWith('zh');
  const [refreshCount, setRefreshCount] = useState(0);
  const [state, setState] = useState<TraceState>({ status: 'loading' });
  const [copyStatus, setCopyStatus] = useState<'copied' | 'error' | null>(null);
  const loading = state.status === 'loading';

  useEffect(() => {
    let current = true;
    void getUsageRequestTrace(requestId).then(
      trace => { if (current) setState({ status: 'ready', trace }); },
      error => { if (current) setState({ status: 'error', message: String(error instanceof Error ? error.message : error) }); },
    );
    return () => { current = false; };
  }, [requestId, refreshCount]);

  const traceKindLabel = (kind: string) => {
    switch (kind) {
      case 'retry_failover':
        return zh ? '失败重试切换' : 'Retry failover';
      case 'websocket_multiturn':
        return zh ? '多轮长连接复用' : 'Multi-turn reuse';
      default:
        return zh ? '单次请求尝试' : 'Single attempt';
    }
  };

  const statusLabel = (status: string) => {
    switch (status) {
      case 'success':
        return zh ? '最终成功' : 'Succeeded';
      case 'failed':
        return zh ? '最终失败' : 'Failed';
      case 'canceled':
        return zh ? '已取消' : 'Canceled';
      default:
        return zh ? '未找到记录' : 'Not found';
    }
  };

  const copyId = async () => {
    try {
      await navigator.clipboard.writeText(requestId);
      setCopyStatus('copied');
    } catch {
      setCopyStatus('error');
    }
  };

  const trace = state.status === 'ready' ? state.trace : null;
  return (
    <Dialog
      className="config-dialog usage-trace-dialog"
      title={zh ? '请求链路追踪' : 'Request attempt trace'}
      icon={<Activity size={19} aria-hidden="true" />}
      onClose={onClose}
      dismissOnBackdrop
      actionsClassName="usage-trace-actions"
      actions={<>
        <button
          type="button"
          className="secondary-button"
          disabled={loading}
          aria-busy={loading || undefined}
          onClick={() => {
            setState({ status: 'loading' });
            setRefreshCount(count => count + 1);
          }}
        >
          <RefreshCw size={15} className={loading ? 'spin' : undefined} aria-hidden="true" />
          {state.status === 'error' ? t('common.retry') : t('common.refresh')}
        </button>
        <button type="button" className="primary-button" onClick={onClose}>{t('common.close')}</button>
      </>}
    >
      <div className="usage-trace-content" data-testid="usage-request-trace-drawer">
        <div className="usage-trace-identity">
          <div>
            <span>{zh ? '请求 ID' : 'Request ID'}</span>
            <code>{privacy.enabled ? privacy.identifier(requestId) : requestId}</code>
          </div>
          <button type="button" className="secondary-button small-button" onClick={() => void copyId()}>
            {copyStatus === 'copied' ? <Check size={14} aria-hidden="true" /> : <Copy size={14} aria-hidden="true" />}
            {zh ? '复制 ID' : 'Copy ID'}
          </button>
        </div>
        {copyStatus && (
          <p className="usage-trace-copy-feedback" role={copyStatus === 'error' ? 'alert' : 'status'}>
            {copyStatus === 'error' ? t('common.copyFailed') : zh ? '已复制请求 ID' : 'Request ID copied'}
          </p>
        )}

        {loading && <EmptyState variant="compact" role="status">{zh ? '正在查询请求记录…' : 'Loading trace attempts…'}</EmptyState>}
        {state.status === 'error' && (
          <EmptyState variant="compact" tone="error" role="alert" title={zh ? '无法加载请求链路' : 'Could not load the request trace'}>
            {privacy.text(state.message)}
          </EmptyState>
        )}

        {trace && <>
          <dl className="usage-trace-metrics">
            <div><dt>{zh ? '链路模式' : 'Mode'}</dt><dd>{traceKindLabel(trace.traceKind)}</dd></div>
            <div><dt>{zh ? '尝试次数' : 'Attempts'}</dt><dd>{formatNumber(trace.totalAttempts)}</dd></div>
            <div><dt>{zh ? '最终结果' : 'Final status'}</dt><dd data-outcome={trace.finalStatus}>{statusLabel(trace.finalStatus)}</dd></div>
            <div>
              <dt>{zh ? '最终账号 / 模型' : 'Final route'}</dt>
              <dd>
                {privacy.text(trace.finalAccount || trace.finalProvider || '—')}
                {trace.finalModel ? ' · ' + privacy.text(trace.finalModel) : ''}
              </dd>
            </div>
          </dl>
          {trace.summary && <p className="usage-trace-summary">{privacy.text(trace.summary)}</p>}
          {trace.attempts.length === 0 ? (
            <EmptyState variant="box" role="status" icon={<Activity size={18} />} title={zh ? '暂无匹配记录' : 'No matching attempts'}>
              {zh ? '采集完成后可刷新查看。' : 'Refresh after usage collection finishes.'}
            </EmptyState>
          ) : (
            <ol className="usage-trace-attempts">
              {trace.attempts.map((attempt, index) => {
                const outcome = attempt.canceled ? 'canceled' : attempt.failed ? 'failed' : 'success';
                const outcomeLabel = outcome === 'canceled'
                  ? (zh ? '已取消' : 'Canceled')
                  : outcome === 'failed' ? (zh ? '失败' : 'Failed') : (zh ? '成功' : 'Succeeded');
                return (
                  <li className="usage-trace-attempt" key={attempt.id + '-' + index}>
                    {attempt.switchReason && <p className="usage-trace-switch">{privacy.text(attempt.switchReason)}</p>}
                    <header className="usage-trace-attempt-head">
                      <div>
                        <span className="usage-trace-attempt-number">#{index + 1}</span>
                        <strong data-outcome={outcome}>
                          {outcomeLabel}{attempt.failureStatus > 0 ? ' · HTTP ' + attempt.failureStatus : ''}
                        </strong>
                        <span>{privacy.text(attempt.sourceDisplay || attempt.provider || '—')}</span>
                        {attempt.provider && attempt.sourceDisplay && attempt.sourceDisplay !== attempt.provider &&
                          <span>{privacy.text(attempt.provider)}</span>}
                      </div>
                      <span className="usage-trace-timing">
                        {formatNumber(attempt.latencyMs)} ms · <time dateTime={attempt.timestamp}>
                          {formatDate(attempt.timestamp, { hour: '2-digit', minute: '2-digit', second: '2-digit' })}
                        </time>
                      </span>
                    </header>
                    <div className="usage-trace-attempt-meta">
                      <span>{zh ? '请求模型' : 'Requested'} <code>{privacy.text(attempt.requestedModel || '—')}</code></span>
                      {attempt.responseModel && attempt.responseModel !== attempt.requestedModel && (
                        <span>{zh ? '响应模型' : 'Response'} <code>{privacy.text(attempt.responseModel)}</code></span>
                      )}
                      {attempt.authIndex && (
                        <span>{zh ? '凭证' : 'Auth'} <code>{privacy.enabled ? privacy.identifier(attempt.authIndex) : attempt.authIndex}</code></span>
                      )}
                      {attempt.totalTokens > 0 && <span>Tokens {formatNumber(attempt.totalTokens)}</span>}
                    </div>
                    {attempt.failureReason && <p className="usage-trace-error-detail">{privacy.text(attempt.failureReason)}</p>}
                  </li>
                );
              })}
            </ol>
          )}
        </>}
      </div>
    </Dialog>
  );
}
