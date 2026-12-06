import { useEffect, useState, type FormEvent } from 'react';
import { toast } from 'sonner';
import {
  CheckCircle2,
  KeyRound,
  RefreshCw,
  Save,
  Sparkles,
  Trash2,
} from '../../assets/work-flow-action-icons';
import { hubApi } from '../../api/client';
import { Button } from '../ui/Button';
import { FormField } from '../ui/FormField';
import { useI18n } from '../../i18n';
import type { AppSettingsDto, TestDecisionsResponse } from '../../types/api';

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
  const [testResult, setTestResult] = useState<TestDecisionsResponse | null>(null);

  const applySettings = (dto: AppSettingsDto) => {
    setApiUrl(dto.decisions_api_url?.trim() || DEFAULT_DECISIONS_API_URL);
    setModel(dto.decisions_model?.trim() || DEFAULT_DECISIONS_MODEL);
    setKeyConfigured(Boolean(dto.decisions_api_key_configured));
    setKeyMasked(dto.decisions_api_key_masked ?? null);
  };

  useEffect(() => {
    let active = true;
    void hubApi
      .getSettings()
      .then((dto) => {
        if (active) applySettings(dto);
      })
      .catch(() => {
        // Ignore initial load error; user can still edit and save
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
              {testResult.noul_score !== null
                ? ` · score=${testResult.noul_score.toFixed(2)}`
                : ''}
            </span>
          ) : (
            <span>
              {testResult.error || tx('连接失败', 'Connection failed')} ({testResult.latency_ms}ms)
            </span>
          )}
        </div>
      )}
    </section>
  );
}
