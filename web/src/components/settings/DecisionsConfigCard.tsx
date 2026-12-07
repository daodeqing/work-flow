import { useEffect, useState, type FormEvent } from 'react';
import { toast } from 'sonner';
import {
  CheckCircle2,
  ExternalLink,
  KeyRound,
  RefreshCw,
  RotateCcw,
  Save,
  Sparkles,
  Trash2,
} from '../../assets/work-flow-action-icons';
import { hubApi } from '../../api/client';
import { Button } from '../ui/Button';
import { FormField } from '../ui/FormField';
import { useI18n } from '../../i18n';
import type {
  AppSettingsDto,
  DecisionsUsageSummaryDto,
  TestDecisionsResponse,
} from '../../types/api';

const DEFAULT_DECISIONS_API_URL = 'https://generativelanguage.googleapis.com/v1beta/decisions'; // DECOUPLING_ALLOW
const DEFAULT_DECISIONS_MODEL = 'gemini-decision-1';

export function DecisionsConfigCard() {
  const { tx } = useI18n();
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);

  const [apiUrl, setApiUrl] = useState(DEFAULT_DECISIONS_API_URL);
  const [model, setModel] = useState(DEFAULT_DECISIONS_MODEL);
  const [apiKeyInput, setApiKeyInput] = useState('');
  const [keyConfigured, setKeyConfigured] = useState(false);
  const [keyMasked, setKeyMasked] = useState<string | null>(null);
  const [dailyLimitInput, setDailyLimitInput] = useState<number>(10000);
  const [customLimitText, setCustomLimitText] = useState<string>('10000');
  const [usage, setUsage] = useState<DecisionsUsageSummaryDto | null>(null);
  const [resettingUsage, setResettingUsage] = useState(false);
  const [testResult, setTestResult] = useState<TestDecisionsResponse | null>(null);

  const applySettings = (dto: AppSettingsDto) => {
    setApiUrl(dto.decisions_api_url?.trim() || DEFAULT_DECISIONS_API_URL);
    setModel(dto.decisions_model?.trim() || DEFAULT_DECISIONS_MODEL);
    setKeyConfigured(Boolean(dto.decisions_api_key_configured));
    setKeyMasked(dto.decisions_api_key_masked ?? null);
    const lim = dto.decisions_daily_limit ?? 10000;
    setDailyLimitInput(lim);
    setCustomLimitText(String(lim));
  };

  const refreshUsage = async () => {
    try {
      const sum = await hubApi.getDecisionsUsage();
      setUsage(sum);
    } catch {
      // non-blocking
    }
  };

  useEffect(() => {
    let active = true;
    void Promise.all([
      hubApi.getSettings().catch(() => null),
      hubApi.getDecisionsUsage().catch(() => null),
    ])
      .then(([dto, u]) => {
        if (!active) return;
        if (dto) applySettings(dto);
        if (u) setUsage(u);
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, []);

  const handleSave = async (e: FormEvent) => {
    e.preventDefault();
    setSaving(true);
    try {
      const payload: {
        decisions_api_url?: string;
        decisions_model?: string;
        decisions_api_key?: string;
      } = {
        decisions_api_url: apiUrl.trim() || DEFAULT_DECISIONS_API_URL,
        decisions_model: model.trim() || DEFAULT_DECISIONS_MODEL,
      };
      // Leave blank when already configured so existing key stays intact
      if (apiKeyInput.trim()) {
        payload.decisions_api_key = apiKeyInput.trim();
      }
      const next = await hubApi.updateSettings(payload);
      applySettings(next);
      setApiKeyInput('');
      setTestResult(null);
      await refreshUsage();
      toast.success(tx('已保存 Gemini Decisions 配置', 'Saved Gemini Decisions settings'));
    } catch (err) {
      toast.error(
        err instanceof Error
          ? err.message
          : tx('保存 Gemini Decisions 配置失败', 'Failed to save Gemini Decisions settings'),
      );
    } finally {
      setSaving(false);
    }
  };

  const handleClearKey = async () => {
    setSaving(true);
    try {
      const next = await hubApi.updateSettings({ decisions_api_key: '' });
      applySettings(next);
      setApiKeyInput('');
      setTestResult(null);
      await refreshUsage();
      toast.success(tx('已清除 API Key（已切回本地匹配回退）', 'Cleared API key (using local fallback)'));
    } catch (err) {
      toast.error(
        err instanceof Error ? err.message : tx('清除 API Key 失败', 'Failed to clear API key'),
      );
    } finally {
      setSaving(false);
    }
  };

  const handleTest = async () => {
    setTesting(true);
    setTestResult(null);
    try {
      const res = await hubApi.testDecisions({
        api_url: apiUrl.trim() || DEFAULT_DECISIONS_API_URL,
        model: model.trim() || DEFAULT_DECISIONS_MODEL,
        ...(apiKeyInput.trim() ? { api_key: apiKeyInput.trim() } : {}),
      });
      setTestResult(res);
      await refreshUsage();
      if (res.ok) {
        toast.success(
          tx(`Decisions 连通成功 (${res.latency_ms}ms)`, `Decisions OK (${res.latency_ms}ms)`),
        );
      } else {
        toast.error(res.error || tx('Decisions 测试失败', 'Decisions test failed'));
      }
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('Decisions 测试失败', 'Test failed'));
    } finally {
      setTesting(false);
    }
  };

  return (
    <section
      data-testid="settings-decisions-card"
      className="stagger-card surface-card space-y-4 rounded-2xl p-4 sm:p-6"
    >
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-2.5">
          <Sparkles className="h-4.5 w-4.5 text-[#0F172A]" />
          <h2 className="text-[16px] font-semibold text-[#0F172A]">
            {tx('Gemini Decisions 智能路由', 'Gemini Decisions Routing')}
          </h2>
          {keyConfigured ? (
            <span className="inline-flex items-center gap-1 rounded-full border border-[#A7F3D0] bg-[#ECFDF5] px-2.5 py-0.5 text-[12px] font-semibold text-[#047857]">
              <CheckCircle2 className="h-3.5 w-3.5" />
              <span>{keyMasked || tx('已配置 Key', 'Key Configured')}</span>
            </span>
          ) : (
            <span className="rounded-full border border-[#E5E9F0] bg-[#F8FAFC] px-2.5 py-0.5 text-[12px] font-medium text-[#64748B]">
              {tx('未配置（本地规则回退）', 'Unconfigured (Local fallback)')}
            </span>
          )}
        </div>

        {keyConfigured && (
          <Button
            type="button"
            variant="ghost"
            size="xs"
            disabled={saving || loading}
            leadingIcon={<Trash2 className="h-3.5 w-3.5" />}
            onClick={() => void handleClearKey()}
          >
            {tx('清除 Key', 'Clear Key')}
          </Button>
        )}
      </div>

      <p className="text-[12.5px] leading-relaxed text-[#64748B]">
        {tx(
          '用于按需技能匹配、灵感自动归类到项目、以及工作流与主力端选择；发送前自动脱敏本地路径与凭据，未配置或离线时自动无缝回退本地匹配。',
          'Powers on-demand skill selection, idea-to-project matching, and workflow routing. Local paths and tokens are scrubbed before sending; falls back seamlessly to local rules when unconfigured or offline.',
        )}
      </p>

      <form onSubmit={(e) => void handleSave(e)} className="space-y-3">
        <div className="grid gap-3 sm:grid-cols-2">
          <FormField label={tx('Decisions API 地址', 'Decisions API URL')}>
            {(attrs) => (
              <input
                {...attrs}
                type="url"
                data-testid="decisions-api-url-input"
                value={apiUrl}
                onChange={(e) => setApiUrl(e.target.value)}
                placeholder={DEFAULT_DECISIONS_API_URL}
                disabled={loading}
                className="wf-input font-mono text-[12.5px]"
              />
            )}
          </FormField>

          <FormField label={tx('模型名', 'Model')}>
            {(attrs) => (
              <input
                {...attrs}
                type="text"
                data-testid="decisions-model-input"
                value={model}
                onChange={(e) => setModel(e.target.value)}
                placeholder={DEFAULT_DECISIONS_MODEL}
                disabled={loading}
                className="wf-input font-mono text-[12.5px]"
              />
            )}
          </FormField>
        </div>

        <FormField
          label={tx('Gemini API Key', 'Gemini API Key')}
          hint={
            keyConfigured
              ? tx('留空保持当前已保存 Key 不变', 'Leave blank to keep existing saved key')
              : undefined
          }
        >
          {(attrs) => (
            <div className="grid min-w-0 items-center gap-2 sm:grid-cols-[minmax(0,1fr)_auto_auto]">
              <div className="wf-field-icon">
                <KeyRound />
                <input
                  {...attrs}
                  type="password"
                  data-testid="decisions-api-key-input"
                  value={apiKeyInput}
                  onChange={(e) => setApiKeyInput(e.target.value)}
                  placeholder={
                    keyConfigured
                      ? keyMasked || tx('已保存，输入新 Key 可覆盖…', 'Saved; enter new key to replace...')
                      : tx('输入 AIza... Key', 'Enter AIza... API key')
                  }
                  disabled={loading}
                  className="wf-input font-mono"
                />
              </div>

              <Button
                type="submit"
                variant="primary"
                size="md"
                loading={saving}
                disabled={loading}
                leadingIcon={<Save className="h-3.5 w-3.5" />}
              >
                {tx('保存配置', 'Save')}
              </Button>

              <Button
                type="button"
                variant="secondary"
                size="md"
                data-testid="decisions-test-btn"
                loading={testing}
                disabled={loading}
                leadingIcon={<RefreshCw className="h-3.5 w-3.5" />}
                onClick={() => void handleTest()}
              >
                {tx('测试连通性', 'Test Connection')}
              </Button>
            </div>
          )}
        </FormField>
      </form>

      {testResult && (
        <div
          data-testid="decisions-test-result"
          className={`rounded-xl border px-3.5 py-2.5 text-[12px] ${
            testResult.ok
              ? 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]'
              : 'border-[#FECDD3] bg-[#FFF1F2] text-[#BE123C]'
          }`}
        >
          {testResult.ok ? (
            <span className="font-medium tabular-nums">
              {tx(
                `连通成功 · ${testResult.model} · ${testResult.latency_ms}ms`,
                `Connected · ${testResult.model} · ${testResult.latency_ms}ms`,
              )}
              {typeof testResult.noul_score === 'number'
                ? ` · score=${testResult.noul_score.toFixed(2)}`
                : ''}
              {testResult.total_tokens ? ` · ${testResult.total_tokens} tokens` : ''}
            </span>
          ) : (
            <span>
              {testResult.error || tx('连接失败', 'Connection failed')} ({testResult.latency_ms}ms)
            </span>
          )}
        </div>
      )}

      {/* Per-Key Usage & Estimated Quota Panel */}
      {usage && (
        <div
          data-testid="decisions-usage-panel"
          className="rounded-xl border border-[#E5E9F0] bg-[#FAFBFD] p-3.5 space-y-3 text-[12px]"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-2">
              <span className="font-semibold text-[#0F172A]">
                {tx('当前 Key 调用统计与额度估算', 'Per-Key Usage & Estimated Quota')}
              </span>
              <span className="rounded bg-[#F1F5F9] px-1.5 py-0.5 font-mono text-[10.5px] text-[#475569]">
                #{usage.key_fingerprint}
              </span>
            </div>
            <div className="flex items-center gap-2">
              <a
                href="https://aistudio.google.com/app/rate-limit"
                target="_blank"
                rel="noreferrer"
                className="inline-flex items-center gap-1 text-[11.5px] text-[#2563EB] hover:underline"
              >
                <span>{tx('AI Studio 配额控制台', 'AI Studio Quota')}</span>
                <ExternalLink className="h-3 w-3" />
              </a>
              <button
                type="button"
                disabled={resettingUsage}
                onClick={() => {
                  setResettingUsage(true);
                  void hubApi
                    .resetDecisionsUsage(true)
                    .then((next) => {
                      setUsage(next);
                      toast.success(tx('已清空当前 Key 的本地调用统计', 'Usage counters reset'));
                    })
                    .finally(() => setResettingUsage(false));
                }}
                className="inline-flex cursor-pointer items-center gap-1 rounded-md border border-[#DCE4F0] bg-white px-2 py-0.5 text-[11px] font-medium text-[#475569] hover:border-[#94A3B8] hover:text-[#0F172A]"
              >
                <RotateCcw className="h-3 w-3" />
                <span>{tx('重置统计', 'Reset')}</span>
              </button>
            </div>
          </div>

          <div className="grid grid-cols-2 sm:grid-cols-4 gap-2 tabular-nums">
            <div className="rounded-lg border border-[#E2E8F0] bg-white px-2.5 py-2">
              <div className="text-[10.5px] text-[#64748B]">{tx('今日请求', 'Today Calls')}</div>
              <div className="text-[15px] font-semibold text-[#0F172A]">
                {usage.today_requests}
                {usage.today_rate_limited > 0 && (
                  <span className="ml-1 text-[10.5px] font-medium text-[#DC2626]">
                    ({usage.today_rate_limited}×429)
                  </span>
                )}
              </div>
            </div>
            <div className="rounded-lg border border-[#E2E8F0] bg-white px-2.5 py-2">
              <div className="text-[10.5px] text-[#64748B]">
                {typeof usage.upstream_remaining === 'number'
                  ? tx('上游实测剩余', 'Upstream Remaining')
                  : tx('今日估算剩余 (RPD)', 'Est. Remaining Today')}
              </div>
              <div className="text-[15px] font-semibold text-[#047857]">
                {typeof usage.upstream_remaining === 'number'
                  ? `${usage.upstream_remaining.toLocaleString()}${
                      typeof usage.upstream_limit === 'number' && usage.upstream_limit > 0
                        ? ` / ${usage.upstream_limit.toLocaleString()}`
                        : ''
                    }`
                  : typeof usage.estimated_remaining_today === 'number'
                    ? `${usage.estimated_remaining_today.toLocaleString()} / ${(
                        usage.daily_limit ?? 0
                      ).toLocaleString()}`
                    : tx('不限', 'Unlimited')}
              </div>
            </div>
            <div className="rounded-lg border border-[#E2E8F0] bg-white px-2.5 py-2">
              <div className="text-[10.5px] text-[#64748B]">
                {tx('7 天 / 30 天', '7d / 30d Calls')}
              </div>
              <div className="text-[15px] font-semibold text-[#0F172A]">
                {usage.last_7d_requests ?? 0} / {usage.last_30d_requests ?? 0}
              </div>
            </div>
            <div className="rounded-lg border border-[#E2E8F0] bg-white px-2.5 py-2">
              <div className="text-[10.5px] text-[#64748B]">
                {tx('今日 / 累计 Tokens', 'Tokens (Today / Total)')}
              </div>
              <div className="text-[15px] font-semibold text-[#0F172A]">
                {(usage.today_tokens ?? 0).toLocaleString()} / {(usage.total_tokens ?? 0).toLocaleString()}
              </div>
            </div>
          </div>

          {typeof usage.daily_limit === 'number' && usage.daily_limit > 0 && (
            <div className="space-y-1">
              <div className="h-1.5 w-full rounded-full bg-[#E2E8F0] overflow-hidden">
                <div
                  className="h-full rounded-full bg-[#2563EB] transition-all"
                  style={{
                    width: `${Math.min(
                      100,
                      Math.round(((usage.today_requests ?? 0) / usage.daily_limit) * 100),
                    )}%`,
                  }}
                />
              </div>
            </div>
          )}

          <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5">
            <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-[#64748B]">
              <span>{tx('日配额基准：', 'Daily RPD tier:')}</span>
              {[
                { label: 'Free (10k)', val: 10000 },
                { label: 'Tier 1 (50k)', val: 50000 },
                { label: tx('不限', 'Unlimited'), val: 0 },
              ].map((opt) => (
                <button
                  key={opt.val}
                  type="button"
                  onClick={() => {
                    setDailyLimitInput(opt.val);
                    setCustomLimitText(String(opt.val));
                    void hubApi
                      .updateSettings({ decisions_daily_limit: opt.val })
                      .then((next) => {
                        applySettings(next);
                        void refreshUsage();
                        toast.success(tx('已更新日配额基准', 'Updated daily quota limit'));
                      });
                  }}
                  className={`cursor-pointer rounded-md border px-1.5 py-0.5 text-[10.5px] font-medium transition-colors ${
                    dailyLimitInput === opt.val
                      ? 'border-[#2563EB] bg-[#EFF6FF] text-[#1D4ED8]'
                      : 'border-[#DCE4F0] bg-white text-[#475569] hover:border-[#94A3B8]'
                  }`}
                >
                  {opt.label}
                </button>
              ))}
              <input
                type="number"
                min={0}
                value={customLimitText}
                onChange={(e) => setCustomLimitText(e.target.value)}
                aria-label={tx('自定义每日配额', 'Custom daily limit')}
                className="wf-input !w-20 !py-0.5 !px-1.5 font-mono text-[10.5px]"
              />
              <button
                type="button"
                onClick={() => {
                  const parsed = Math.max(0, Number.parseInt(customLimitText, 10) || 0);
                  setDailyLimitInput(parsed);
                  void hubApi
                    .updateSettings({ decisions_daily_limit: parsed })
                    .then((next) => {
                      applySettings(next);
                      void refreshUsage();
                      toast.success(tx('已更新自定义日配额', 'Updated custom daily quota'));
                    });
                }}
                className="cursor-pointer rounded-md border border-[#DCE4F0] bg-white px-1.5 py-0.5 text-[10.5px] font-medium text-[#334155] hover:border-[#2563EB] hover:text-[#2563EB]"
              >
                {tx('应用', 'Apply')}
              </button>
            </div>

            {(usage.by_feature ?? []).length > 0 && (
              <div className="flex flex-wrap items-center gap-1 text-[10.5px] text-[#475569]">
                {(usage.by_feature ?? []).map((f) => (
                  <span
                    key={f.feature}
                    className="rounded border border-[#E2E8F0] bg-white px-1.5 py-0.5 font-mono"
                  >
                    {f.feature}: {f.requests}
                  </span>
                ))}
              </div>
            )}
          </div>
          <div className="text-[10.5px] text-[#64748B]">
            {tx(
              '说明：Google API Key 不提供远程余额查询接口，剩余量依据上游响应头或本地每日请求计次与所选层级 RPD 自动估算。',
              'Note: Google API keys do not expose a remote balance endpoint; remaining quota uses upstream rate headers when present or local request count against your selected RPD tier.',
            )}
          </div>
        </div>
      )}
    </section>
  );
}
