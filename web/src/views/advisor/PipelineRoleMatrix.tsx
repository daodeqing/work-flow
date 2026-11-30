import { useEffect, useMemo, useState } from 'react';
import {
  ArrowDown,
  ArrowUp,
  Cpu,
  FlaskConical,
  Lock,
  Plus,
  Save,
  Sparkles,
  Trash2,
} from 'lucide-react';
import { pipelineApi } from '../../api/pipeline';
import { Button } from '../../components/ui/Button';
import { useI18n } from '../../i18n';
import type {
  AdvisorBackendDto,
  PipelineRolePreset,
  PipelineRoleProfileDto,
  RoleFallbackEntryDto,
} from '../../types/api';

interface PipelineRoleMatrixProps {
  roles: PipelineRoleProfileDto[];
  backends: AdvisorBackendDto[];
  onRolesUpdated: (next: PipelineRoleProfileDto[]) => void;
  onNotice: (msg: string) => void;
}

const CLIENT_OPTIONS = ['claude', 'codex', 'gemini', 'ecpa_api', 'antigravity', 'manual_dispatch'];
const MODE_OPTIONS = ['cli_readonly', 'cli_implement', 'ecpa_api', 'manual_dispatch'];
const EFFORT_OPTIONS = ['auto', 'low', 'medium', 'high', 'xhigh', 'max', 'none'];

const PRESET_META: { id: PipelineRolePreset; zh: string; en: string }[] = [
  { id: 'balanced_split', zh: '均衡跨模型', en: 'Balanced Split' },
  { id: 'cli_readonly_first', zh: 'CLI 只读优先', en: 'CLI Read-Only' },
  { id: 'ecpa_hybrid', zh: 'ECPA 混合', en: 'ECPA Hybrid' },
];

export function PipelineRoleMatrix({
  roles,
  backends,
  onRolesUpdated,
  onNotice,
}: PipelineRoleMatrixProps) {
  const { tx } = useI18n();
  const [drafts, setDrafts] = useState<Record<string, PipelineRoleProfileDto>>({});
  const [savingKey, setSavingKey] = useState<string | null>(null);
  const [applyingPreset, setApplyingPreset] = useState<string | null>(null);
  const [expandedRole, setExpandedRole] = useState<string | null>(null);

  useEffect(() => {
    const next: Record<string, PipelineRoleProfileDto> = {};
    for (const r of roles) {
      next[r.role_key] = r;
    }
    setDrafts(next);
  }, [roles]);

  // Dynamic model suggestions gathered from live Advisor backends + currently configured models
  const discoveredModels = useMemo(() => {
    const set = new Set<string>();
    for (const b of backends) {
      for (const m of b.models ?? []) {
        if (m.trim()) set.add(m.trim());
      }
    }
    for (const r of roles) {
      if (r.model_id?.trim()) set.add(r.model_id.trim());
      if (r.shadow_model_id?.trim()) set.add(r.shadow_model_id.trim());
    }
    return Array.from(set).sort();
  }, [backends, roles]);

  const discoveredClients = useMemo(() => {
    const set = new Set<string>(CLIENT_OPTIONS);
    for (const b of backends) {
      if (b.cliKind?.trim()) set.add(b.cliKind.trim());
    }
    return Array.from(set);
  }, [backends]);

  const updateDraft = (roleKey: string, patch: Partial<PipelineRoleProfileDto>) => {
    setDrafts((prev) => {
      const cur = prev[roleKey];
      if (!cur) return prev;
      return {
        ...prev,
        [roleKey]: { ...cur, ...patch },
      };
    });
  };

  const handleApplyPreset = async (preset: PipelineRolePreset) => {
    setApplyingPreset(preset);
    try {
      const updated = await pipelineApi.applyRolePreset({ preset });
      onRolesUpdated(updated);
      onNotice(tx('已应用角色路由预设。', 'Applied pipeline preset.'));
    } catch (err) {
      onNotice(err instanceof Error ? err.message : String(err));
    } finally {
      setApplyingPreset(null);
    }
  };

  const handleSaveRole = async (roleKey: string) => {
    const d = drafts[roleKey];
    if (!d) return;
    setSavingKey(roleKey);
    try {
      const updated = await pipelineApi.updateRole(roleKey, {
        preferred_client: d.preferred_client,
        execution_mode: d.execution_mode,
        model_id: d.model_id,
        reasoning_effort: d.reasoning_effort,
        fallback_chain: d.fallback_chain,
        shadow_client: d.shadow_client,
        shadow_mode: d.shadow_mode,
        shadow_model_id: d.shadow_model_id,
        shadow_reasoning_effort: d.shadow_reasoning_effort,
        system_guardrails: d.system_guardrails,
      });
      onRolesUpdated(roles.map((r) => (r.role_key === roleKey ? updated : r)));
      onNotice(tx(`已保存角色「${d.display_name}」。`, `Saved role ${d.display_name}.`));
    } catch (err) {
      onNotice(err instanceof Error ? err.message : String(err));
    } finally {
      setSavingKey(null);
    }
  };

  const addFallback = (roleKey: string) => {
    const d = drafts[roleKey];
    if (!d) return;
    const nextItem: RoleFallbackEntryDto = {
      client: 'codex',
      mode: d.execution_mode === 'cli_implement' ? 'cli_implement' : 'cli_readonly',
      model_id: d.model_id || 'default',
      reasoning_effort: 'high',
    };
    updateDraft(roleKey, { fallback_chain: [...d.fallback_chain, nextItem] });
  };

  const moveFallback = (roleKey: string, index: number, delta: -1 | 1) => {
    const d = drafts[roleKey];
    if (!d) return;
    const target = index + delta;
    if (target < 0 || target >= d.fallback_chain.length) return;
    const copy = [...d.fallback_chain];
    const [item] = copy.splice(index, 1);
    copy.splice(target, 0, item);
    updateDraft(roleKey, { fallback_chain: copy });
  };

  const updateFallback = (
    roleKey: string,
    index: number,
    patch: Partial<RoleFallbackEntryDto>,
  ) => {
    const d = drafts[roleKey];
    if (!d) return;
    updateDraft(roleKey, {
      fallback_chain: d.fallback_chain.map((f, idx) => (idx === index ? { ...f, ...patch } : f)),
    });
  };

  const removeFallback = (roleKey: string, index: number) => {
    const d = drafts[roleKey];
    if (!d) return;
    updateDraft(roleKey, {
      fallback_chain: d.fallback_chain.filter((_, idx) => idx !== index),
    });
  };

  return (
    <div className="space-y-3 min-w-0">
      <datalist id="pipeline-discovered-models">
        {discoveredModels.map((m) => (
          <option key={m} value={m} />
        ))}
      </datalist>

      {/* Top preset & telemetry bar */}
      <div className="surface-card rounded-2xl border border-[#E3E8F0] p-3 flex flex-wrap items-center justify-between gap-2.5">
        <div className="min-w-0">
          <div className="flex items-center gap-2 text-[13px] font-semibold text-[#0F172A]">
            <Cpu className="h-4 w-4 text-[#2563EB] shrink-0" />
            <span>{tx('模型无关角色矩阵', 'Model-Agnostic Role Matrix')}</span>
          </div>
          <p className="text-[11.5px] text-[#64748B] mt-0.5">
            {tx(
              '6 个抽象职责槽位按能力需求绑定任意客户端与模型，复核与体检角色默认强制只读。',
              '6 abstract role slots bind any client/model dynamically; review & triage default read-only.',
            )}
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-1.5">
          {PRESET_META.map((p) => (
            <Button
              key={p.id}
              size="xs"
              variant="secondary"
              loading={applyingPreset === p.id}
              leadingIcon={<Sparkles className="h-3 w-3 text-[#2563EB]" />}
              onClick={() => void handleApplyPreset(p.id)}
            >
              {tx(p.zh, p.en)}
            </Button>
          ))}
        </div>
      </div>

      {/* Role cards grid */}
      <div className="grid grid-cols-1 xl:grid-cols-2 gap-3 min-w-0">
        {roles.map((r) => {
          const d = drafts[r.role_key] ?? r;
          const isReadOnly = d.sandbox_policy === 'readonly_enforced';
          const isExpanded = expandedRole === r.role_key;

          return (
            <div
              key={r.role_key}
              className="surface-card rounded-2xl border border-[#E3E8F0] p-3.5 space-y-2.5 min-w-0"
            >
              <div className="flex flex-wrap items-start justify-between gap-2">
                <div className="min-w-0">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <span className="text-[13px] font-semibold text-[#0F172A]">
                      {d.display_name}
                    </span>
                    <span className="rounded bg-[#F1F5F9] px-1.5 py-0.5 font-mono text-[10px] text-[#475569]">
                      {d.role_key}
                    </span>
                    <span
                      className={`inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[10px] font-semibold ${
                        isReadOnly
                          ? 'border-[#BFDBFE] bg-[#EFF6FF] text-[#1D4ED8]'
                          : 'border-[#FDE68A] bg-[#FFFBEB] text-[#B45309]'
                      }`}
                    >
                      {isReadOnly && <Lock className="h-2.5 w-2.5" />}
                      {isReadOnly ? tx('强制只读', 'Read-Only') : tx('隔离 Worktree', 'Worktree')}
                    </span>
                  </div>
                  <p className="text-[11px] text-[#64748B] mt-0.5">{d.description}</p>
                </div>
                <div className="flex items-center gap-1.5 shrink-0">
                  <Button
                    size="xs"
                    variant="ghost"
                    onClick={() => setExpandedRole(isExpanded ? null : r.role_key)}
                  >
                    {isExpanded ? tx('收起备选', 'Hide') : tx('备选/影子', 'Fallback')}
                  </Button>
                  <Button
                    size="xs"
                    variant="primary"
                    loading={savingKey === r.role_key}
                    leadingIcon={<Save className="h-3 w-3" />}
                    onClick={() => void handleSaveRole(r.role_key)}
                  >
                    {tx('保存', 'Save')}
                  </Button>
                </div>
              </div>

              {/* Primary routing fields */}
              <div className="grid grid-cols-2 sm:grid-cols-4 gap-2">
                <label className="block space-y-1 min-w-0">
                  <span className="text-[10.5px] font-medium text-[#475569]">
                    {tx('首选客户端', 'Client')}
                  </span>
                  <select
                    value={d.preferred_client}
                    onChange={(e) =>
                      updateDraft(r.role_key, { preferred_client: e.target.value })
                    }
                    className="w-full rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 text-[11.5px] text-[#0F172A]"
                  >
                    {discoveredClients.map((c) => (
                      <option key={c} value={c}>
                        {c}
                      </option>
                    ))}
                  </select>
                </label>

                <label className="block space-y-1 min-w-0">
                  <span className="text-[10.5px] font-medium text-[#475569]">
                    {tx('执行模式', 'Mode')}
                  </span>
                  <select
                    value={d.execution_mode}
                    onChange={(e) =>
                      updateDraft(r.role_key, { execution_mode: e.target.value })
                    }
                    className="w-full rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 text-[11.5px] text-[#0F172A]"
                  >
                    {MODE_OPTIONS.filter(
                      (m) => !isReadOnly || m !== 'cli_implement',
                    ).map((m) => (
                      <option key={m} value={m}>
                        {m}
                      </option>
                    ))}
                  </select>
                </label>

                <label className="block space-y-1 min-w-0">
                  <span className="text-[10.5px] font-medium text-[#475569]">
                    {tx('模型 ID (可扩展)', 'Model ID')}
                  </span>
                  <input
                    list="pipeline-discovered-models"
                    value={d.model_id}
                    onChange={(e) => updateDraft(r.role_key, { model_id: e.target.value })}
                    placeholder="claude-opus-4-6 / gpt-..."
                    className="w-full rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 font-mono text-[11px] text-[#0F172A]"
                  />
                </label>

                <label className="block space-y-1 min-w-0">
                  <span className="text-[10.5px] font-medium text-[#475569]">
                    {tx('推理深度', 'Reasoning')}
                  </span>
                  <select
                    value={d.reasoning_effort}
                    onChange={(e) =>
                      updateDraft(r.role_key, { reasoning_effort: e.target.value })
                    }
                    className="w-full rounded-lg border border-[#D8E1EB] bg-white px-2 py-1 text-[11.5px] text-[#0F172A]"
                  >
                    {EFFORT_OPTIONS.map((eff) => (
                      <option key={eff} value={eff}>
                        {eff}
                      </option>
                    ))}
                  </select>
                </label>
              </div>

              {/* Capability & telemetry precision badges */}
              <div className="flex flex-wrap items-center gap-1.5 text-[10.5px] text-[#64748B]">
                <span className="rounded bg-[#F8FAFC] border border-[#E2E8F0] px-1.5 py-0.5 tabular-nums">
                  {d.capability_profile.minContextK}K+ ctx
                </span>
                {d.capability_profile.needsReasoning && (
                  <span className="rounded bg-[#F8FAFC] border border-[#E2E8F0] px-1.5 py-0.5">
                    {tx('深度推理', 'Reasoning')}
                  </span>
                )}
                {d.capability_profile.needsVision && (
                  <span className="rounded bg-[#F8FAFC] border border-[#E2E8F0] px-1.5 py-0.5">
                    {tx('多模态视觉', 'Vision')}
                  </span>
                )}
                {(r.precision_stats ?? []).slice(0, 3).map((ps) => (
                  <span
                    key={ps.model_id}
                    className="rounded-full border border-[#A7F3D0] bg-[#ECFDF5] px-2 py-0.5 text-[#047857] font-mono tabular-nums"
                  >
                    {ps.model_id}:{' '}
                    {ps.precision_pct !== null ? `${ps.precision_pct.toFixed(0)}%` : '—'} (
                    {ps.verified_true}✓/{ps.false_positive}✗)
                  </span>
                ))}
              </div>

              {/* Expandable Fallback Chain + Shadow A/B + Guardrails */}
              {isExpanded && (
                <div className="pt-2 border-t border-[#E8EDF4] space-y-2.5">
                  {/* Shadow A/B Slot */}
                  <div className="rounded-xl border border-[#E2E8F0] bg-[#F8FAFC] p-2.5 space-y-1.5">
                    <div className="flex items-center gap-1.5 text-[11px] font-semibold text-[#334155]">
                      <FlaskConical className="h-3.5 w-3.5 text-[#7C3AED]" />
                      <span>{tx('Shadow A/B 影子对照槽位 (不阻塞门禁)', 'Shadow A/B Evaluator (Non-Blocking)')}</span>
                    </div>
                    <div className="grid grid-cols-2 sm:grid-cols-4 gap-1.5">
                      <input
                        value={d.shadow_client}
                        onChange={(e) =>
                          updateDraft(r.role_key, { shadow_client: e.target.value })
                        }
                        placeholder="shadow client (optional)"
                        className="rounded border border-[#D8E1EB] bg-white px-2 py-1 text-[11px]"
                      />
                      <select
                        value={d.shadow_mode}
                        onChange={(e) =>
                          updateDraft(r.role_key, { shadow_mode: e.target.value })
                        }
                        className="rounded border border-[#D8E1EB] bg-white px-2 py-1 text-[11px]"
                      >
                        <option value="">{tx('关闭', 'Disabled')}</option>
                        <option value="cli_readonly">cli_readonly</option>
                        <option value="ecpa_api">ecpa_api</option>
                      </select>
                      <input
                        list="pipeline-discovered-models"
                        value={d.shadow_model_id}
                        onChange={(e) =>
                          updateDraft(r.role_key, { shadow_model_id: e.target.value })
                        }
                        placeholder="shadow model id"
                        className="rounded border border-[#D8E1EB] bg-white px-2 py-1 font-mono text-[11px]"
                      />
                      <select
                        value={d.shadow_reasoning_effort}
                        onChange={(e) =>
                          updateDraft(r.role_key, { shadow_reasoning_effort: e.target.value })
                        }
                        className="rounded border border-[#D8E1EB] bg-white px-2 py-1 text-[11px]"
                      >
                        {EFFORT_OPTIONS.map((eff) => (
                          <option key={eff} value={eff}>
                            {eff}
                          </option>
                        ))}
                      </select>
                    </div>
                  </div>

                  {/* Ordered fallback chain */}
                  <div className="space-y-1.5">
                    <div className="flex items-center justify-between">
                      <span className="text-[11px] font-semibold text-[#334155]">
                        {tx('降级备选链', 'Fallback Chain')}
                      </span>
                      <Button
                        size="xs"
                        variant="ghost"
                        leadingIcon={<Plus className="h-3 w-3" />}
                        onClick={() => addFallback(r.role_key)}
                      >
                        {tx('添加备选', 'Add Fallback')}
                      </Button>
                    </div>
                    {d.fallback_chain.map((fb, idx) => (
                      <div key={idx} className="flex flex-wrap items-center gap-1.5">
                        <select
                          value={fb.client}
                          onChange={(e) => updateFallback(r.role_key, idx, { client: e.target.value })}
                          className="rounded border border-[#D8E1EB] bg-white px-1.5 py-1 text-[11px]"
                        >
                          {discoveredClients.map((c) => (
                            <option key={c} value={c}>
                              {c}
                            </option>
                          ))}
                        </select>
                        <select
                          value={fb.mode}
                          onChange={(e) => updateFallback(r.role_key, idx, { mode: e.target.value })}
                          className="rounded border border-[#D8E1EB] bg-white px-1.5 py-1 text-[11px]"
                        >
                          {MODE_OPTIONS.map((m) => (
                            <option key={m} value={m}>
                              {m}
                            </option>
                          ))}
                        </select>
                        <input
                          list="pipeline-discovered-models"
                          value={fb.model_id}
                          onChange={(e) => updateFallback(r.role_key, idx, { model_id: e.target.value })}
                          className="flex-1 min-w-[110px] rounded border border-[#D8E1EB] bg-white px-2 py-1 font-mono text-[11px]"
                        />
                        <select
                          value={fb.reasoning_effort}
                          onChange={(e) =>
                            updateFallback(r.role_key, idx, { reasoning_effort: e.target.value })
                          }
                          className="rounded border border-[#D8E1EB] bg-white px-1.5 py-1 text-[11px]"
                        >
                          {EFFORT_OPTIONS.map((eff) => (
                            <option key={eff} value={eff}>
                              {eff}
                            </option>
                          ))}
                        </select>
                        <button
                          type="button"
                          onClick={() => moveFallback(r.role_key, idx, -1)}
                          className="p-1 text-[#64748B] hover:text-[#0F172A]"
                          title="Move up"
                        >
                          <ArrowUp className="h-3 w-3" />
                        </button>
                        <button
                          type="button"
                          onClick={() => moveFallback(r.role_key, idx, 1)}
                          className="p-1 text-[#64748B] hover:text-[#0F172A]"
                          title="Move down"
                        >
                          <ArrowDown className="h-3 w-3" />
                        </button>
                        <button
                          type="button"
                          onClick={() => removeFallback(r.role_key, idx)}
                          className="p-1 text-[#E11D48] hover:text-[#9F1239]"
                          title="Remove"
                        >
                          <Trash2 className="h-3 w-3" />
                        </button>
                      </div>
                    ))}
                  </div>

                  {/* Role system guardrails */}
                  <label className="block space-y-1">
                    <span className="text-[11px] font-semibold text-[#334155]">
                      {tx('角色工程护栏', 'Role Guardrails')}
                    </span>
                    <textarea
                      rows={2}
                      value={d.system_guardrails}
                      onChange={(e) =>
                        updateDraft(r.role_key, { system_guardrails: e.target.value })
                      }
                      className="w-full rounded-lg border border-[#D8E1EB] bg-white px-2.5 py-1.5 text-[11.5px] text-[#0F172A]"
                    />
                  </label>
                </div>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}
