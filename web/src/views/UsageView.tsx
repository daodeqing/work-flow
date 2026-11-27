import { useEffect, useRef, useState } from 'react';
import { Activity, AlertTriangle, Coins, Cpu, Database, RefreshCw, Zap } from 'lucide-react';
import { hubApi } from '../api/client';
import { UsageDailyTrendChart, UsageProviderShareChart } from '../components/Charts';
import { useI18n } from '../i18n';
import type { UsageSummaryDto } from '../types/api';

type UsageWindowDays = 7 | 30 | 90 | 'all';

function safeCount(raw: number | null | undefined): number {
  return typeof raw === 'number' && Number.isFinite(raw) ? Math.max(0, raw) : 0;
}

function formatCompactTokens(raw: number | null | undefined): string {
  const n = safeCount(raw);
  if (n >= 1_000_000_000) return `${(n / 1_000_000_000).toFixed(2)}B`;
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`;
  if (n >= 10_000) return `${(n / 1_000).toFixed(1)}K`;
  return Math.round(n).toLocaleString();
}

function formatExactInt(raw: number | null | undefined): string {
  return Math.round(safeCount(raw)).toLocaleString();
}

function formatUsd(raw: number | null | undefined): string {
  const n = typeof raw === 'number' && Number.isFinite(raw) ? Math.max(0, raw) : 0;
  if (n > 0 && n < 0.01) return `$${n.toFixed(4)}`;
  return `$${n.toFixed(2)}`;
}

function formatQuotaTime(ms: number | null | undefined): string {
  if (typeof ms !== 'number' || !Number.isFinite(ms) || ms <= 0) {
    return '—';
  }
  const d = new Date(ms);
  if (Number.isNaN(d.getTime())) {
    return '—';
  }
  const mm = String(d.getMonth() + 1).padStart(2, '0');
  const dd = String(d.getDate()).padStart(2, '0');
  const hh = String(d.getHours()).padStart(2, '0');
  const min = String(d.getMinutes()).padStart(2, '0');
  return `${mm}/${dd} ${hh}:${min}`;
}

function clampPercent(raw: number | null | undefined): number {
  if (typeof raw !== 'number' || !Number.isFinite(raw)) return 0;
  return Math.min(100, Math.max(0, Math.round(raw)));
}

export function UsageView() {
  const { tx } = useI18n();
  const [days, setDays] = useState<UsageWindowDays>(30);
  const [summary, setSummary] = useState<UsageSummaryDto | null>(null);
  const [summaryDays, setSummaryDays] = useState<UsageWindowDays | null>(null);
  const [loading, setLoading] = useState(true);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [refreshSeq, setRefreshSeq] = useState(0);
  const reqSeqRef = useRef(0);

  useEffect(() => {
    const controller = new AbortController();
    const seq = ++reqSeqRef.current;
    setLoading(true);
    setErrorMsg(null);
    if (summaryDays !== days) {
      setSummary(null);
    }

    hubApi
      .getUsageSummary(days, controller.signal)
      .then((res) => {
        if (controller.signal.aborted || seq !== reqSeqRef.current) return;
        setSummary(res);
        setSummaryDays(days);
        setErrorMsg(null);
      })
      .catch((err: unknown) => {
        if (controller.signal.aborted || seq !== reqSeqRef.current) return;
        if (err instanceof Error && err.name === 'AbortError') return;
        setSummary(null);
        setSummaryDays(null);
        setErrorMsg(
          err instanceof Error && err.message
            ? err.message
            : tx('读取用量统计失败', 'Failed to load usage summary'),
        );
      })
      .finally(() => {
        if (!controller.signal.aborted && seq === reqSeqRef.current) {
          setLoading(false);
        }
      });

    return () => {
      controller.abort();
    };
  }, [days, refreshSeq]);

  const activeSummary = !errorMsg && summaryDays === days ? summary : null;
  const cpa = activeSummary?.sources?.easy_cli_proxy;
  const ct = activeSummary?.sources?.cockpit_tools;
  const totals = activeSummary?.totals;
  const daily = activeSummary?.daily ?? [];
  const byProvider = activeSummary?.by_provider ?? [];
  const byModel = activeSummary?.by_model ?? [];
  const quotas = activeSummary?.quotas ?? [];

  const totalTokens = safeCount(totals?.total_tokens);
  const totalRequests = safeCount(totals?.total_requests);
  const failedRequests = safeCount(totals?.failed_requests);
  const cacheAndReasoning =
    safeCount(totals?.cache_read_tokens) +
    safeCount(totals?.cache_creation_tokens) +
    safeCount(totals?.reasoning_tokens);
  const estCost = totals?.estimated_cost_usd ?? 0;

  const isEmpty =
    !loading &&
    !errorMsg &&
    activeSummary !== null &&
    totalTokens === 0 &&
    totalRequests === 0 &&
    quotas.length === 0;

  const windowOptions: { value: UsageWindowDays; testId: string; label: string }[] = [
    { value: 7, testId: 'usage-days-7', label: tx('7 天', '7d') },
    { value: 30, testId: 'usage-days-30', label: tx('30 天', '30d') },
    { value: 90, testId: 'usage-days-90', label: tx('90 天', '90d') },
    { value: 'all', testId: 'usage-days-all', label: tx('全部', 'All') },
  ];

  return (
    <div className="space-y-6">
      {/* Unified Single-Row Masthead */}
      <div className="flex min-h-[40px] flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-2.5 min-w-0">
          <h1 className="text-[22px] font-semibold leading-tight tracking-[-0.025em] text-[#0F172A]">
            {tx('用量统计', 'Usage')}
          </h1>

          <span
            data-testid="usage-source-cpa"
            className={`inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[12px] font-medium ${
              cpa?.available
                ? 'border-[#BFDBFE] bg-[#EFF6FF] text-[#1D4ED8]'
                : 'border-[#E3E8F0] bg-white text-[#475569]'
            }`}
          >
            <Database className="h-3 w-3 shrink-0" />
            <span>
              {cpa?.available
                ? `CPA · ${formatExactInt(cpa.db_events_count)}`
                : tx('CPA 未发现', 'CPA N/A')}
            </span>
          </span>

          <span
            data-testid="usage-source-cockpit"
            className={`inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[12px] font-medium ${
              ct?.available
                ? 'border-[#DDD6FE] bg-[#F5F3FF] text-[#6D28D9]'
                : 'border-[#E3E8F0] bg-white text-[#475569]'
            }`}
          >
            <span>
              {ct?.available
                ? `Cockpit · ${formatExactInt(ct.token_cache_entries)}`
                : tx('Cockpit 未发现', 'Cockpit N/A')}
            </span>
          </span>

          <span
            data-testid="usage-live-status"
            className={`inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[12px] font-medium ${
              cpa?.live_8317_online
                ? 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]'
                : 'border-[#E3E8F0] bg-white text-[#475569]'
            }`}
          >
            <span
              aria-hidden="true"
              className={`h-1.5 w-1.5 rounded-full ${
                cpa?.live_8317_online ? 'bg-[#10B981]' : 'bg-[#64748B]'
              }`}
            />
            <span>
              {cpa?.live_8317_online
                ? tx(
                    `在线 · 队列 ${cpa.live_queue_len ?? 0} · 认证 ${cpa.live_auth_count ?? 0}`,
                    `Live · Q ${cpa.live_queue_len ?? 0} · Auth ${cpa.live_auth_count ?? 0}`,
                  )
                : tx('静态', 'Static')}
            </span>
          </span>
        </div>

        <div className="flex flex-wrap items-center gap-2 shrink-0">
          <div
            role="group"
            aria-label={tx('统计周期', 'Time range')}
            className="inline-flex items-center rounded-xl border border-[#E3E8F0] bg-[#F1F4F9] p-1"
          >
            {windowOptions.map((opt) => {
              const active = days === opt.value;
              return (
                <button
                  key={String(opt.value)}
                  type="button"
                  data-testid={opt.testId}
                  onClick={() => setDays(opt.value)}
                  className={`rounded-lg px-2.5 py-1 text-[12.5px] font-semibold transition-colors ${
                    active
                      ? 'bg-white text-[#0F172A] shadow-[0_1px_2px_rgb(15_23_42/0.07)]'
                      : 'text-[#475569] hover:text-[#0F172A]'
                  }`}
                >
                  {opt.label}
                </button>
              );
            })}
          </div>

          <button
            type="button"
            data-testid="usage-refresh-btn"
            onClick={() => setRefreshSeq((prev) => prev + 1)}
            disabled={loading}
            className="tactile-press inline-flex items-center gap-1.5 rounded-lg border border-[#D6DCE6] bg-white px-3 py-1.5 text-[13px] font-medium text-[#334155] shadow-[var(--shadow-btn-secondary)] hover:border-[#94A3B8] hover:text-[#0F172A] disabled:opacity-60"
          >
            <RefreshCw className="h-3.5 w-3.5 shrink-0" />
            <span>{tx('刷新', 'Refresh')}</span>
          </button>
        </div>
      </div>

      {errorMsg && (
        <div
          data-testid="usage-error-banner"
          role="alert"
          className="flex flex-wrap items-center justify-between gap-2 rounded-2xl border border-[#FECDD3] bg-[#FFF1F2] px-4 py-3 text-[13px] text-[#BE123C]"
        >
          <div className="flex items-center gap-2 min-w-0">
            <AlertTriangle className="h-4 w-4 shrink-0" />
            <span className="truncate font-semibold">
              {tx('用量加载失败', 'Usage load failed')}
            </span>
            <span className="truncate text-[12.5px] opacity-90">{errorMsg}</span>
          </div>
          <button
            type="button"
            data-testid="usage-retry-btn"
            onClick={() => setRefreshSeq((prev) => prev + 1)}
            disabled={loading}
            className="tactile-press shrink-0 rounded-lg border border-[#FDA4AF] bg-white px-3 py-1 text-[12.5px] font-semibold text-[#BE123C] hover:bg-[#FFE4E6] disabled:opacity-60"
          >
            {tx('重试', 'Retry')}
          </button>
        </div>
      )}

      {/* 4 Clean Architectural KPI Cards */}
      {!errorMsg && (
      <>
      <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        <div
          data-testid="usage-kpi-tokens"
          className="surface-card rounded-2xl p-5"
        >
          <div className="flex items-center justify-between gap-2 text-[13px] font-medium text-[#475569]">
            <span>{tx('总 Token', 'Total Tokens')}</span>
            <Zap className="h-4 w-4 text-[#2563EB]" />
          </div>
          <div
            title={formatExactInt(totalTokens)}
            className="mt-2.5 text-[28px] font-semibold leading-none tracking-[-0.03em] text-[#0F172A] tabular-nums"
          >
            {formatCompactTokens(totalTokens)}
          </div>
          <div className="mt-2 text-[12.5px] text-[#526074] tabular-nums">
            {`${tx('入', 'In')} ${formatCompactTokens(totals?.input_tokens)} · ${tx('出', 'Out')} ${formatCompactTokens(totals?.output_tokens)}`}
          </div>
        </div>

        <div
          data-testid="usage-kpi-requests"
          className="surface-card rounded-2xl p-5"
        >
          <div className="flex items-center justify-between gap-2 text-[13px] font-medium text-[#475569]">
            <span>{tx('请求次数', 'Requests')}</span>
            <Activity className="h-4 w-4 text-[#6D28D9]" />
          </div>
          <div className="mt-2.5 text-[28px] font-semibold leading-none tracking-[-0.03em] text-[#0F172A] tabular-nums">
            {formatExactInt(totalRequests)}
          </div>
          <div className="mt-2 text-[12.5px] text-[#526074] tabular-nums">
            {failedRequests > 0
              ? `${tx('失败', 'Failed')} ${formatExactInt(failedRequests)}`
              : tx('成功 100%', '100% OK')}
          </div>
        </div>

        <div
          data-testid="usage-kpi-cache"
          className="surface-card rounded-2xl p-5"
        >
          <div className="flex items-center justify-between gap-2 text-[13px] font-medium text-[#475569]">
            <span>{tx('缓存/推理', 'Cache & Think')}</span>
            <Cpu className="h-4 w-4 text-[#059669]" />
          </div>
          <div
            title={formatExactInt(cacheAndReasoning)}
            className="mt-2.5 text-[28px] font-semibold leading-none tracking-[-0.03em] text-[#0F172A] tabular-nums"
          >
            {formatCompactTokens(cacheAndReasoning)}
          </div>
          <div className="mt-2 text-[12.5px] text-[#526074] tabular-nums">
            {`${tx('缓存读', 'Cache')} ${formatCompactTokens(totals?.cache_read_tokens)} · ${tx('推理', 'Think')} ${formatCompactTokens(totals?.reasoning_tokens)}`}
          </div>
        </div>

        <div
          data-testid="usage-kpi-cost"
          className="surface-card rounded-2xl p-5"
        >
          <div className="flex items-center justify-between gap-2 text-[13px] font-medium text-[#475569]">
            <span>{tx('估算费用', 'Cost')}</span>
            <Coins className="h-4 w-4 text-[#D97706]" />
          </div>
          <div className="mt-2.5 text-[28px] font-semibold leading-none tracking-[-0.03em] text-[#0F172A] tabular-nums">
            {formatUsd(estCost)}
          </div>
          <div className="mt-2 text-[12.5px] text-[#526074] tabular-nums">
            {`${tx('模型数', 'Models')} ${byModel.length}`}
          </div>
        </div>
      </div>

      {isEmpty && (
        <div
          data-testid="usage-empty-state"
          className="rounded-2xl border border-dashed border-[#CBD5E1] bg-white px-5 py-7 text-center"
        >
          <div className="text-[14.5px] font-semibold text-[#334155]">
            {tx('暂无用量记录', 'No usage data')}
          </div>
        </div>
      )}

      {/* Charts Row */}
      <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
        <section
          data-testid="usage-trend-section"
          className="surface-card min-w-0 xl:col-span-7 rounded-2xl p-5"
        >
          <UsageDailyTrendChart daily={daily} />
        </section>

        <section
          data-testid="usage-provider-section"
          className="surface-card min-w-0 xl:col-span-5 rounded-2xl p-5"
        >
          <UsageProviderShareChart items={byProvider} />
        </section>
      </div>

      {/* Models & Quotas Grid */}
      <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
        <section
          data-testid="usage-models-section"
          className="surface-card min-w-0 xl:col-span-7 rounded-2xl p-5"
        >
          <div className="flex items-center justify-between gap-2 pb-3 border-b border-[#EEF2F7]">
            <h2 className="text-[15.5px] font-semibold text-[#0F172A]">
              {tx('模型明细', 'By Model')}
            </h2>
            <span className="text-[12px] font-medium text-[#526074] tabular-nums">
              {byModel.length}
            </span>
          </div>

          {byModel.length === 0 ? (
            <div className="py-8 text-center text-[13px] text-[#526074]">
              {tx('暂无数据', 'No data')}
            </div>
          ) : (
            <div className="mt-2 w-full overflow-x-auto">
              <table className="w-full border-collapse text-left text-[13px]">
                <thead>
                  <tr className="border-b border-[#EEF2F7] text-[#475569]">
                    <th className="py-2.5 pr-3 font-semibold">{tx('模型', 'Model')}</th>
                    <th className="py-2.5 px-2 font-semibold">{tx('渠道', 'Provider')}</th>
                    <th className="py-2.5 px-2 text-right font-semibold">{tx('请求', 'Reqs')}</th>
                    <th className="py-2.5 px-2 text-right font-semibold">Token</th>
                    <th className="py-2.5 pl-2 text-right font-semibold">{tx('费用', 'Cost')}</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-[#F1F4F9]">
                  {byModel.slice(0, 20).map((row) => (
                    <tr key={`${row.provider}-${row.model}`} className="hover:bg-[#F8FAFC]">
                      <td
                        title={row.model}
                        className="py-2.5 pr-3 font-mono text-[12.5px] font-medium text-[#0F172A] break-all max-w-[240px]"
                      >
                        {row.model}
                      </td>
                      <td className="py-2.5 px-2 text-[#475569] whitespace-nowrap">
                        {row.provider}
                      </td>
                      <td className="py-2.5 px-2 text-right text-[#334155] tabular-nums whitespace-nowrap">
                        {formatExactInt(row.requests)}
                      </td>
                      <td
                        title={formatExactInt(row.total_tokens)}
                        className="py-2.5 px-2 text-right font-semibold text-[#0F172A] tabular-nums whitespace-nowrap"
                      >
                        {formatCompactTokens(row.total_tokens)}
                      </td>
                      <td className="py-2.5 pl-2 text-right text-[#475569] tabular-nums whitespace-nowrap">
                        {formatUsd(row.estimated_cost_usd)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </section>

        <section
          data-testid="usage-quotas-section"
          className="surface-card min-w-0 xl:col-span-5 rounded-2xl p-5"
        >
          <div className="flex items-center justify-between gap-2 pb-3 border-b border-[#EEF2F7]">
            <h2 className="text-[15.5px] font-semibold text-[#0F172A]">
              {tx('平台配额', 'Quotas')}
            </h2>
            <span className="text-[12px] font-medium text-[#526074] tabular-nums">
              {quotas.length}
            </span>
          </div>

          {quotas.length === 0 ? (
            <div className="py-8 text-center text-[13px] text-[#526074]">
              {tx('暂无数据', 'No data')}
            </div>
          ) : (
            <div className="mt-2 divide-y divide-[#EEF2F7]">
              {quotas.slice(0, 12).map((q, idx) => {
                const pct = clampPercent(q.remaining);
                const barTone =
                  pct <= 20
                    ? 'bg-[#E11D48]'
                    : pct <= 50
                      ? 'bg-[#D97706]'
                      : 'bg-[#059669]';
                return (
                  <div
                    key={`${q.platform}-${q.metric}-${q.observed_at_ms}-${idx}`}
                    className="py-3 first:pt-2 last:pb-1"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex items-center gap-2 min-w-0">
                        <span className="shrink-0 rounded-md border border-[#E3E8F0] bg-[#F8FAFC] px-1.5 py-0.5 text-[11px] font-semibold text-[#475569]">
                          {q.platform}
                        </span>
                        <span className="truncate text-[13px] font-semibold text-[#0F172A]">
                          {q.label}
                        </span>
                      </div>
                      <span className="shrink-0 text-[13px] font-bold text-[#0F172A] tabular-nums">
                        {`${pct}%`}
                      </span>
                    </div>
                    <div className="mt-2 h-1.5 w-full overflow-hidden rounded-full bg-[#EDF1F7]">
                      <div
                        className={`h-full rounded-full ${barTone}`}
                        style={{ width: `${pct}%` }}
                      />
                    </div>
                    <div className="mt-1.5 flex items-center justify-between text-[11.5px] text-[#526074] tabular-nums">
                      <span>{q.metric}</span>
                      <span>
                        {`${tx('重置', 'Reset')}: ${formatQuotaTime(q.reset_at_ms)}`}
                      </span>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </section>
      </div>
      </>
      )}
    </div>
  );
}
