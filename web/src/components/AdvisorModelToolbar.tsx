import { useEffect, useMemo, useRef, useState } from 'react';
import {
  Brain,
  Check,
  ChevronDown,
  Cpu,
  Layers,
  Search,
  Settings2,
  Sparkles,
  Star,
  Terminal,
  Trash2,
  X,
  Zap,
} from 'lucide-react';
import { useI18n } from '../i18n';
import {
  BUDGET_TOKEN_CAPS,
  formatTokensCompact,
  getBackendReasoningLevels,
  isCliBackend,
  truncateLabel,
  type AdvisorMode,
} from '../lib/advisorPrefs';
import type { AdvisorBackendDto, AdvisorBudgetMode } from '../types/api';

type OpenPopover = 'backend' | 'model' | 'effort' | 'budget' | null;

type ModelFamily = 'Pinned' | 'OpenAI' | 'Claude' | 'Gemini' | 'DeepSeek' | 'Other';

const FAMILY_ORDER: ModelFamily[] = ['Pinned', 'OpenAI', 'Claude', 'Gemini', 'DeepSeek', 'Other'];

function classifyModelFamily(modelId: string): Exclude<ModelFamily, 'Pinned'> {
  const lower = modelId.toLowerCase();
  if (
    lower.includes('gpt') ||
    lower.includes('codex') ||
    lower.includes('chatgpt') ||
    /^o[134](?:[-.]|$)/.test(lower)
  ) {
    return 'OpenAI';
  }
  if (lower.includes('claude') || lower.includes('sonnet') || lower.includes('opus') || lower.includes('haiku')) {
    return 'Claude';
  }
  if (lower.includes('gemini')) {
    return 'Gemini';
  }
  if (lower.includes('deepseek')) {
    return 'DeepSeek';
  }
  return 'Other';
}

function isReasoningCapableModel(modelId: string): boolean {
  const lower = modelId.toLowerCase();
  return (
    /^o[134]/.test(lower) ||
    lower.includes('gpt-5') ||
    lower.includes('codex') ||
    lower.includes('claude-3-7') ||
    lower.includes('claude-4') ||
    lower.includes('opus-4') ||
    lower.includes('sonnet-4') ||
    lower.includes('gemini-2.5') ||
    lower.includes('gemini-3') ||
    lower.includes('r1') ||
    lower.includes('reasoner') ||
    lower.includes('thinking')
  );
}

export function formatReasoningEffortLabel(
  effort: string,
  tx: (zh: string, en: string) => string,
): string {
  switch (effort) {
    case 'auto':
      return tx('自动', 'Auto');
    case 'none':
      return tx('关', 'Off');
    case 'low':
      return tx('低', 'Low');
    case 'medium':
      return tx('中', 'Med');
    case 'high':
      return tx('高', 'High');
    case 'xhigh':
      return tx('超高', 'XHigh');
    case 'max':
      return tx('极高', 'Max');
    default:
      return effort;
  }
}

export interface AdvisorModelToolbarProps {
  backends: AdvisorBackendDto[];
  mode: AdvisorMode;
  backendId: string;
  modelId: string;
  reasoningEffort: string;
  budgetMode?: AdvisorBudgetMode;
  estimatedTokens?: number;
  pinnedModels: string[];
  compact?: boolean;
  testingConn?: boolean;
  onChangeMode: (mode: AdvisorMode) => void;
  onSelectBackend: (backendId: string) => void;
  onSelectModel: (modelId: string) => void;
  onTogglePinModel: (modelId: string) => void;
  onChangeReasoningEffort: (effort: string) => void;
  onChangeBudgetMode?: (budget: AdvisorBudgetMode) => void;
  onTestBackend?: () => void;
  onRemoveBackend?: (backendId: string) => void;
  onOpenConfig?: () => void;
}

export function AdvisorModelToolbar({
  backends,
  mode,
  backendId,
  modelId,
  reasoningEffort,
  budgetMode = 'standard',
  estimatedTokens = 0,
  pinnedModels,
  compact = false,
  testingConn = false,
  onChangeMode,
  onSelectBackend,
  onSelectModel,
  onTogglePinModel,
  onChangeReasoningEffort,
  onChangeBudgetMode,
  onTestBackend,
  onRemoveBackend,
  onOpenConfig,
}: AdvisorModelToolbarProps) {
  const { tx } = useI18n();
  const [openMenu, setOpenMenu] = useState<OpenPopover>(null);
  const [modelQuery, setModelQuery] = useState('');
  const rootRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!openMenu) return;
    const onDown = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        setOpenMenu(null);
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setOpenMenu(null);
    };
    document.addEventListener('mousedown', onDown);
    document.addEventListener('keydown', onKey);
    return () => {
      document.removeEventListener('mousedown', onDown);
      document.removeEventListener('keydown', onKey);
    };
  }, [openMenu]);

  useEffect(() => {
    if (openMenu === 'model') {
      setModelQuery('');
      window.setTimeout(() => searchRef.current?.focus(), 20);
    }
  }, [openMenu]);

  const cliBackends = useMemo(() => backends.filter(isCliBackend), [backends]);
  const apiBackends = useMemo(() => backends.filter((b) => !isCliBackend(b)), [backends]);
  const modeBackends = mode === 'cli' ? cliBackends : apiBackends;

  const cliAvailable = cliBackends.some((b) => b.available);
  const apiAvailable = apiBackends.some((b) => b.available);

  const selectedBackend = useMemo(
    () => backends.find((b) => b.id === backendId) ?? modeBackends[0] ?? null,
    [backends, backendId, modeBackends],
  );

  const reasoningLevels = useMemo(
    () => getBackendReasoningLevels(selectedBackend),
    [selectedBackend],
  );

  const availableModels = useMemo(() => {
    const raw = selectedBackend?.models ?? [];
    const list = raw.length > 0 ? raw : modelId ? [modelId] : [];
    return Array.from(new Set(list));
  }, [selectedBackend, modelId]);

  const pinnedSet = useMemo(() => new Set(pinnedModels), [pinnedModels]);

  const groupedModels = useMemo(() => {
    const q = modelQuery.trim().toLowerCase();
    const filtered = q
      ? availableModels.filter((m) => m.toLowerCase().includes(q))
      : availableModels;

    const groups = new Map<ModelFamily, string[]>();
    for (const fam of FAMILY_ORDER) groups.set(fam, []);

    for (const m of filtered) {
      if (pinnedSet.has(m)) {
        groups.get('Pinned')!.push(m);
      } else {
        groups.get(classifyModelFamily(m))!.push(m);
      }
    }

    return FAMILY_ORDER.map((family) => ({
      family,
      items: groups.get(family) ?? [],
    })).filter((g) => g.items.length > 0);
  }, [availableModels, modelQuery, pinnedSet]);

  const firstMatchModel = groupedModels[0]?.items[0] ?? null;

  const effortActive = reasoningEffort !== 'auto' && reasoningEffort !== 'none';
  const effortLabel = formatReasoningEffortLabel(reasoningEffort || 'auto', tx);

  const tokenCap = BUDGET_TOKEN_CAPS[budgetMode] ?? 6000;
  const usagePct = Math.min(100, Math.round((estimatedTokens / tokenCap) * 100));
  const budgetDotCls =
    usagePct >= 95 ? 'bg-[#E11D48]' : usagePct >= 75 ? 'bg-[#D97706]' : 'bg-[#059669]';
  const budgetShort = budgetMode === 'compact' ? '2K' : budgetMode === 'deep' ? '16K' : '6K';

  const backendShortLabel = selectedBackend
    ? truncateLabel(selectedBackend.label, compact ? 13 : 16)
    : mode === 'cli'
      ? tx('无 CLI', 'No CLI')
      : tx('离线', 'Offline');

  const modelShortLabel = modelId
    ? truncateLabel(modelId, compact ? 16 : 22)
    : tx('选模型', 'Model');

  return (
    <div ref={rootRef} className="relative flex flex-wrap items-center gap-1.5 min-w-0">
      {/* 1. Mode Segmented Toggle: CLI / ECPA */}
      <div
        role="group"
        aria-label={tx('运行模式', 'Mode')}
        className="inline-flex items-center rounded-lg border border-[#E2E8F0] bg-[#F1F5F9] p-0.5 shrink-0"
      >
        <button
          type="button"
          data-testid="advisor-mode-cli"
          aria-pressed={mode === 'cli'}
          onClick={() => {
            onChangeMode('cli');
            setOpenMenu(null);
          }}
          className={`tactile-press inline-flex items-center gap-1 rounded-md px-2 py-0.5 text-[11.5px] font-semibold ${
            mode === 'cli'
              ? 'bg-white text-[#0F172A] shadow-xs'
              : 'text-[#64748B] hover:text-[#0F172A]'
          }`}
        >
          <span
            aria-hidden="true"
            className={`h-1.5 w-1.5 rounded-full ${cliAvailable ? 'bg-[#10B981]' : 'bg-[#CBD5E1]'}`}
          />
          <span>CLI</span>
        </button>
        <button
          type="button"
          data-testid="advisor-mode-api"
          aria-pressed={mode === 'api'}
          onClick={() => {
            onChangeMode('api');
            setOpenMenu(null);
          }}
          className={`tactile-press inline-flex items-center gap-1 rounded-md px-2 py-0.5 text-[11.5px] font-semibold ${
            mode === 'api'
              ? 'bg-white text-[#0F172A] shadow-xs'
              : 'text-[#64748B] hover:text-[#0F172A]'
          }`}
        >
          <span
            aria-hidden="true"
            className={`h-1.5 w-1.5 rounded-full ${apiAvailable ? 'bg-[#10B981]' : 'bg-[#CBD5E1]'}`}
          />
          <span>ECPA</span>
        </button>
      </div>

      {/* 2. Backend / Agent CLI Pill */}
      <button
        type="button"
        data-testid="advisor-backend-pill"
        title={selectedBackend?.detail || selectedBackend?.label || backendShortLabel}
        onClick={() => setOpenMenu((cur) => (cur === 'backend' ? null : 'backend'))}
        className="tactile-press inline-flex items-center gap-1 rounded-lg border border-[#D8E0EB] bg-white px-2 py-1 text-[11.5px] font-medium text-[#1E293B] hover:border-[#93C5FD] hover:bg-[#F8FAFC]"
      >
        {mode === 'cli' ? (
          <Terminal className="h-3 w-3 shrink-0 text-[#0891B2]" />
        ) : (
          <Cpu className="h-3 w-3 shrink-0 text-[#2563EB]" />
        )}
        <span
          aria-hidden="true"
          className={`h-1.5 w-1.5 rounded-full shrink-0 ${
            selectedBackend?.available ? 'bg-[#10B981]' : 'bg-[#F59E0B]'
          }`}
        />
        <span className="truncate max-w-[110px]">{backendShortLabel}</span>
        <ChevronDown className="h-3 w-3 shrink-0 text-[#94A3B8]" />
      </button>

      {/* 3. Searchable Grouped Model Picker Pill */}
      <button
        type="button"
        data-testid="advisor-model-pill"
        title={modelId || tx('选择模型', 'Select model')}
        onClick={() => setOpenMenu((cur) => (cur === 'model' ? null : 'model'))}
        className="tactile-press inline-flex items-center gap-1 rounded-lg border border-[#D8E0EB] bg-white px-2 py-1 text-[11.5px] font-medium text-[#0F172A] hover:border-[#93C5FD] hover:bg-[#F8FAFC]"
      >
        <Sparkles className="h-3 w-3 shrink-0 text-[#6D28D9]" />
        <span className="font-mono truncate max-w-[140px]">{modelShortLabel}</span>
        <ChevronDown className="h-3 w-3 shrink-0 text-[#94A3B8]" />
      </button>

      {/* 4. Reasoning Effort Pill */}
      {reasoningLevels.length > 0 && (
        <button
          type="button"
          data-testid="advisor-effort-pill"
          onClick={() => setOpenMenu((cur) => (cur === 'effort' ? null : 'effort'))}
          className={`tactile-press inline-flex items-center gap-1 rounded-lg border px-2 py-1 text-[11.5px] font-medium ${
            effortActive
              ? 'border-[#BFDBFE] bg-[#EFF6FF] text-[#1D4ED8]'
              : 'border-[#D8E0EB] bg-white text-[#475569] hover:border-[#93C5FD] hover:text-[#0F172A]'
          }`}
        >
          <Brain className={`h-3 w-3 shrink-0 ${effortActive ? 'text-[#2563EB]' : 'text-[#64748B]'}`} />
          <span>
            {compact ? effortLabel : `${tx('推理', 'Effort')}: ${effortLabel}`}
          </span>
          <ChevronDown className="h-3 w-3 shrink-0 opacity-70" />
        </button>
      )}

      {/* 5. Context Depth Pill (2K / 6K / 16K) */}
      {!compact && onChangeBudgetMode && (
        <button
          type="button"
          data-testid="advisor-budget-pill"
          title={tx(`上下文深度上限 ${budgetShort}，当前约 ${estimatedTokens} tok`, `Context cap ${budgetShort}, ~${estimatedTokens} tok`)}
          onClick={() => setOpenMenu((cur) => (cur === 'budget' ? null : 'budget'))}
          className="tactile-press inline-flex items-center gap-1 rounded-lg border border-[#D8E0EB] bg-white px-2 py-1 text-[11.5px] font-medium text-[#334155] hover:border-[#93C5FD] tabular-nums"
        >
          <Layers className="h-3 w-3 shrink-0 text-[#64748B]" />
          <span className={`h-1.5 w-1.5 rounded-full shrink-0 ${budgetDotCls}`} />
          <span>
            {budgetShort}
            {estimatedTokens > 0 ? ` · ~${formatTokensCompact(estimatedTokens)}` : ''}
          </span>
          <ChevronDown className="h-3 w-3 shrink-0 text-[#94A3B8]" />
        </button>
      )}

      {/* 6. Micro 1-Click Test Button (desktop toolbar convenience) */}
      {!compact && onTestBackend && selectedBackend?.available && (
        <button
          type="button"
          data-testid="advisor-test-btn"
          disabled={testingConn}
          onClick={() => onTestBackend()}
          className="tactile-press hidden xl:inline-flex items-center gap-1 rounded-lg border border-[#E2E8F0] bg-[#F8FAFC] px-2 py-1 text-[11px] font-medium text-[#475569] hover:border-[#93C5FD] hover:text-[#1D4ED8] disabled:opacity-60"
        >
          <Zap className="h-3 w-3 shrink-0 text-[#2563EB]" />
          <span>{testingConn ? tx('测试中', 'Testing') : tx('测试', 'Test')}</span>
        </button>
      )}

      {/* Upward Popovers anchored cleanly to toolbar left edge (zero right-edge clipping in drawers/mobile) */}
      {openMenu === 'backend' && (
        <div className="panel-enter absolute bottom-full left-0 z-40 mb-2 w-[300px] max-w-[calc(100vw-32px)] rounded-xl border border-[#CBD5E1] bg-white p-2 shadow-xl space-y-1.5">
          <div className="flex items-center justify-between px-1.5 pb-1 border-b border-[#EEF2F7]">
            <span className="text-[11px] font-semibold text-[#64748B]">
              {mode === 'cli' ? tx('Agent CLI (只读沙箱)', 'Agent CLIs (Read-Only)') : tx('ECPA / API 后端', 'ECPA / API Backends')}
            </span>
            {onTestBackend && selectedBackend?.available && (
              <button
                type="button"
                disabled={testingConn}
                onClick={() => onTestBackend()}
                className="tactile-press inline-flex items-center gap-1 rounded-md border border-[#DBEAFE] bg-[#EFF6FF] px-2 py-0.5 text-[11px] font-semibold text-[#1D4ED8] hover:bg-[#DBEAFE]"
              >
                <Zap className="h-3 w-3" />
                <span>{testingConn ? tx('测试中', 'Testing') : tx('测试', 'Test')}</span>
              </button>
            )}
          </div>

          {modeBackends.length === 0 ? (
            <div className="px-2 py-2 text-[11.5px] text-[#64748B]">
              {mode === 'cli'
                ? tx('未检测到本地 CLI，可在接入配置中登记路径或切换 ECPA。', 'No local CLI found. Register a path or switch to ECPA.')
                : tx('未检测到 ECPA / API 后端，可导入配置或使用本地简报。', 'No API backend found. Import config or use local brief.')}
            </div>
          ) : (
            <div className="max-h-[220px] overflow-y-auto space-y-1">
              {modeBackends.map((b) => {
                const active = b.id === selectedBackend?.id;
                return (
                  <div
                    key={b.id}
                    className={`flex items-center gap-1 rounded-lg px-2 py-1.5 ${
                      active ? 'bg-[#EFF6FF] text-[#1D4ED8]' : 'hover:bg-[#F8FAFC] text-[#1E293B]'
                    }`}
                  >
                    <button
                      type="button"
                      onClick={() => {
                        onSelectBackend(b.id);
                        setOpenMenu(null);
                      }}
                      className="flex min-w-0 flex-1 items-center justify-between gap-2 text-left"
                    >
                      <div className="min-w-0">
                        <div className="flex items-center gap-1.5 text-[12px] font-semibold">
                          <span
                            className={`h-1.5 w-1.5 rounded-full shrink-0 ${
                              b.available ? 'bg-[#10B981]' : 'bg-[#CBD5E1]'
                            }`}
                          />
                          <span className="truncate">{truncateLabel(b.label, 24)}</span>
                        </div>
                        {(b.cliPath || b.detail) && (
                          <div className="truncate font-mono text-[10.5px] text-[#64748B]">
                            {truncateLabel(b.cliPath || b.detail, 34)}
                          </div>
                        )}
                      </div>
                      <span
                        className={`shrink-0 rounded px-1.5 py-0.5 text-[10px] font-semibold ${
                          b.available
                            ? 'bg-[#ECFDF5] text-[#047857]'
                            : 'bg-[#F1F5F9] text-[#64748B]'
                        }`}
                      >
                        {b.available ? tx('可用', 'Ready') : tx('离线', 'Off')}
                      </span>
                    </button>
                    {b.removable && onRemoveBackend && (
                      <button
                        type="button"
                        aria-label={tx('移除', 'Remove')}
                        onClick={() => onRemoveBackend(b.id)}
                        className="shrink-0 rounded p-1 text-[#94A3B8] hover:bg-[#FFF1F2] hover:text-[#BE123C]"
                      >
                        <Trash2 className="h-3 w-3" />
                      </button>
                    )}
                  </div>
                );
              })}
            </div>
          )}

          {onOpenConfig && (
            <div className="border-t border-[#EEF2F7] pt-1.5 flex items-center justify-between">
              <button
                type="button"
                onClick={() => {
                  setOpenMenu(null);
                  onOpenConfig();
                }}
                className="tactile-press inline-flex items-center gap-1 rounded-lg px-2 py-1 text-[11.5px] font-medium text-[#2563EB] hover:bg-[#EFF6FF]"
              >
                <Settings2 className="h-3.5 w-3.5" />
                <span>{tx('接入配置', 'Setup')}</span>
              </button>
              <button
                type="button"
                onClick={() => {
                  onChangeMode(mode === 'cli' ? 'api' : 'cli');
                }}
                className="text-[11px] font-medium text-[#64748B] hover:text-[#0F172A] px-1.5 py-0.5"
              >
                {mode === 'cli' ? tx('切到 ECPA', 'Use ECPA') : tx('切到 CLI', 'Use CLI')}
              </button>
            </div>
          )}
        </div>
      )}

      {openMenu === 'model' && (
        <div className="panel-enter absolute bottom-full left-0 z-40 mb-2 w-[320px] max-w-[calc(100vw-32px)] rounded-xl border border-[#CBD5E1] bg-white p-2 shadow-xl space-y-2">
          {/* Search bar with flex sibling icon (zero icon-text overlap) */}
          <div className="flex items-center gap-1.5 rounded-lg border border-[#D6DCE6] bg-[#F8FAFC] px-2.5 py-1.5 focus-within:border-[#2563EB] focus-within:bg-white">
            <Search className="h-3.5 w-3.5 shrink-0 text-[#64748B]" />
            <input
              ref={searchRef}
              type="text"
              value={modelQuery}
              onChange={(e) => setModelQuery(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault();
                  const pick = firstMatchModel || modelQuery.trim();
                  if (pick) {
                    onSelectModel(pick);
                    setOpenMenu(null);
                  }
                }
              }}
              placeholder={tx('搜索模型（如 gpt-5 / claude / gemini）…', 'Search models...')}
              className="min-w-0 flex-1 bg-transparent text-[12px] text-[#0F172A] placeholder:text-[#94A3B8] focus:outline-none"
            />
            {modelQuery && (
              <button
                type="button"
                aria-label={tx('清空', 'Clear')}
                onClick={() => setModelQuery('')}
                className="shrink-0 text-[#94A3B8] hover:text-[#475569]"
              >
                <X className="h-3 w-3" />
              </button>
            )}
            <span className="shrink-0 rounded bg-[#E2E8F0] px-1.5 py-0.5 text-[10px] font-semibold text-[#475569] tabular-nums">
              {availableModels.length}
            </span>
          </div>

          <div className="max-h-[260px] overflow-y-auto space-y-2 pr-0.5">
            {groupedModels.length === 0 ? (
              <div className="px-2 py-3 text-center space-y-1.5">
                <div className="text-[11.5px] text-[#64748B]">
                  {tx('无匹配模型', 'No matching models')}
                </div>
                {modelQuery.trim() && (
                  <button
                    type="button"
                    onClick={() => {
                      onSelectModel(modelQuery.trim());
                      setOpenMenu(null);
                    }}
                    className="rounded-lg border border-[#BFDBFE] bg-[#EFF6FF] px-2.5 py-1 text-[11.5px] font-medium text-[#1D4ED8]"
                  >
                    {tx('使用自定义模型', 'Use custom model')}
                  </button>
                )}
              </div>
            ) : (
              groupedModels.map((group) => (
                <div key={group.family} className="space-y-0.5">
                  <div className="px-2 py-0.5 text-[10.5px] font-semibold uppercase tracking-wide text-[#64748B]">
                    {group.family === 'Pinned'
                      ? tx('★ 常用收藏', '★ Pinned')
                      : group.family}
                  </div>
                  {group.items.map((m) => {
                    const active = m === modelId;
                    const pinned = pinnedSet.has(m);
                    const hasReasoning = isReasoningCapableModel(m);
                    return (
                      <div
                        key={m}
                        className={`flex items-center gap-1 rounded-lg px-1.5 py-1 ${
                          active
                            ? 'bg-[#EFF6FF] text-[#1D4ED8]'
                            : 'text-[#1E293B] hover:bg-[#F8FAFC]'
                        }`}
                      >
                        <button
                          type="button"
                          title={m}
                          onClick={() => {
                            onSelectModel(m);
                            setOpenMenu(null);
                          }}
                          className="flex min-w-0 flex-1 items-center gap-1.5 text-left text-[12px]"
                        >
                          <span className="inline-flex w-3.5 shrink-0 justify-center">
                            {active && <Check className="h-3.5 w-3.5 text-[#2563EB]" />}
                          </span>
                          <span className={`font-mono truncate ${active ? 'font-semibold' : ''}`}>
                            {truncateLabel(m, 28)}
                          </span>
                          {hasReasoning && (
                            <span className="shrink-0 rounded bg-[#F5F3FF] px-1 py-0.2 text-[9.5px] font-semibold text-[#6D28D9]">
                              {tx('推理', 'R')}
                            </span>
                          )}
                        </button>
                        <button
                          type="button"
                          aria-label={pinned ? tx('取消收藏', 'Unpin') : tx('收藏模型', 'Pin')}
                          onClick={() => onTogglePinModel(m)}
                          className={`shrink-0 rounded p-1 ${
                            pinned
                              ? 'text-[#D97706] hover:bg-[#FFFBEB]'
                              : 'text-[#CBD5E1] hover:bg-[#F1F5F9] hover:text-[#64748B]'
                          }`}
                        >
                          <Star className={`h-3 w-3 ${pinned ? 'fill-[#F59E0B]' : ''}`} />
                        </button>
                      </div>
                    );
                  })}
                </div>
              ))
            )}
          </div>
        </div>
      )}

      {openMenu === 'effort' && reasoningLevels.length > 0 && (
        <div className="panel-enter absolute bottom-full left-0 z-40 mb-2 w-[196px] rounded-xl border border-[#CBD5E1] bg-white p-1.5 shadow-xl space-y-1">
          <div className="px-2 py-0.5 text-[10.5px] font-semibold text-[#64748B]">
            {tx('思考 / 推理深度', 'Reasoning Effort')}
          </div>
          {reasoningLevels.map((lvl) => {
            const active = lvl === reasoningEffort;
            return (
              <button
                key={lvl}
                type="button"
                onClick={() => {
                  onChangeReasoningEffort(lvl);
                  setOpenMenu(null);
                }}
                className={`flex w-full items-center justify-between rounded-lg px-2 py-1 text-[12px] ${
                  active
                    ? 'bg-[#EFF6FF] font-semibold text-[#1D4ED8]'
                    : 'text-[#334155] hover:bg-[#F8FAFC]'
                }`}
              >
                <span>{formatReasoningEffortLabel(lvl, tx)}</span>
                {active && <Check className="h-3.5 w-3.5 text-[#2563EB]" />}
              </button>
            );
          })}
        </div>
      )}

      {openMenu === 'budget' && !compact && onChangeBudgetMode && (
        <div className="panel-enter absolute bottom-full left-0 z-40 mb-2 w-[216px] rounded-xl border border-[#CBD5E1] bg-white p-2 shadow-xl space-y-1.5">
          <div className="flex items-center justify-between px-1 text-[10.5px] font-semibold text-[#64748B]">
            <span>{tx('上下文深度', 'Context Depth')}</span>
            <span className="font-mono tabular-nums">
              ~{formatTokensCompact(estimatedTokens)} / {budgetShort}
            </span>
          </div>
          {(
            [
              ['compact', tx('2K 精简', '2K Compact')],
              ['standard', tx('6K 标准', '6K Standard')],
              ['deep', tx('16K 深度', '16K Deep')],
            ] as [AdvisorBudgetMode, string][]
          ).map(([bm, label]) => {
            const active = bm === budgetMode;
            return (
              <button
                key={bm}
                type="button"
                onClick={() => {
                  onChangeBudgetMode(bm);
                  setOpenMenu(null);
                }}
                className={`flex w-full items-center justify-between rounded-lg px-2 py-1 text-[12px] ${
                  active
                    ? 'bg-[#EFF6FF] font-semibold text-[#1D4ED8]'
                    : 'text-[#334155] hover:bg-[#F8FAFC]'
                }`}
              >
                <span>{label}</span>
                {active && <Check className="h-3.5 w-3.5 text-[#2563EB]" />}
              </button>
            );
          })}
          <div className="h-1.5 w-full overflow-hidden rounded-full bg-[#E2E8F0]">
            <div
              className={`h-full rounded-full ${budgetDotCls}`}
              style={{ width: `${usagePct}%` }}
            />
          </div>
        </div>
      )}
    </div>
  );
}
