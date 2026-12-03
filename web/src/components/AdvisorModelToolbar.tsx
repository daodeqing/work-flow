import { useEffect, useId, useMemo, useRef, useState } from 'react';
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
} from '../assets/work-flow-action-icons';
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
import { Button, IconButton } from './ui/Button';

type Popover = 'backend' | 'model' | 'effort' | 'budget';

const popoverClass =
  'panel-enter absolute bottom-full left-0 z-40 mb-2 max-w-full rounded-xl bg-[var(--wf-dialog-fill)] p-2 text-[var(--ink-primary)] shadow-[var(--wf-dialog-shadow)] ring-1 ring-[var(--wf-control-edge)]';
const optionClass = 'justify-between text-left';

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
  const pickerId = useId();
  const [openMenu, setOpenMenu] = useState<Popover | null>(null);
  const [modelQuery, setModelQuery] = useState('');
  const rootRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);
  const triggerRefs = useRef<Partial<Record<Popover, HTMLButtonElement>>>({});

  function closeMenu(restoreFocus = false) {
    if (restoreFocus && openMenu) triggerRefs.current[openMenu]?.focus({ preventScroll: true });
    setOpenMenu(null);
  }

  function triggerProps(name: Popover) {
    return {
      ref: (node: HTMLButtonElement | null) => {
        if (node) triggerRefs.current[name] = node;
        else delete triggerRefs.current[name];
      },
      'aria-expanded': openMenu === name,
      'aria-controls': openMenu === name ? `${pickerId}-${name}` : undefined,
      onClick: () => {
        if (name === 'model' && openMenu !== name) setModelQuery('');
        setOpenMenu((current) => (current === name ? null : name));
      },
    };
  }

  useEffect(() => {
    if (!openMenu) return;
    const onDown = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        setOpenMenu(null);
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.isComposing || !rootRef.current?.contains(e.target as Node)) return;
      e.preventDefault();
      e.stopPropagation();
      triggerRefs.current[openMenu]?.focus({ preventScroll: true });
      setOpenMenu(null);
    };
    document.addEventListener('mousedown', onDown);
    document.addEventListener('keydown', onKey);
    return () => {
      document.removeEventListener('mousedown', onDown);
      document.removeEventListener('keydown', onKey);
    };
  }, [openMenu]);

  useEffect(() => {
    if (!openMenu) return;
    if (openMenu === 'model') {
      searchRef.current?.focus({ preventScroll: true });
      return;
    }
    const panel = panelRef.current;
    const option = panel?.querySelector<HTMLButtonElement>('button[aria-pressed="true"]')
      ?? panel?.querySelector<HTMLButtonElement>('button:not(:disabled)');
    option?.focus({ preventScroll: true });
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
    <div ref={rootRef} className="relative flex max-w-full min-w-0 flex-wrap items-center gap-1.5">
      {/* 1. Mode Segmented Toggle: CLI / ECPA */}
      <div
        role="group"
        aria-label={tx('运行模式', 'Mode')}
        className="inline-flex shrink-0 items-center gap-0.5 rounded-lg bg-[var(--wf-control-hover)] p-0.5"
      >
        <Button
          size="xs"
          variant="ghost"
          data-testid="advisor-mode-cli"
          aria-pressed={mode === 'cli'}
          title={tx('调用本机安装的命令行工具进行只读分析', 'Use local CLI tools for read-only analysis')}
          onClick={() => {
            onChangeMode('cli');
            setOpenMenu(null);
          }}
        >
          <span
            aria-hidden="true"
            className={`h-1.5 w-1.5 rounded-full ${cliAvailable ? 'bg-[#10B981]' : 'bg-[#CBD5E1]'}`}
          />
          <span>{tx('本地 CLI', 'CLI')}</span>
        </Button>
        <Button
          size="xs"
          variant="ghost"
          data-testid="advisor-mode-api"
          aria-pressed={mode === 'api'}
          title={tx('通过本地 AI 模型代理调用云端或兼容接口', 'Call cloud or compatible models via AI Proxy')}
          onClick={() => {
            onChangeMode('api');
            setOpenMenu(null);
          }}
        >
          <span
            aria-hidden="true"
            className={`h-1.5 w-1.5 rounded-full ${apiAvailable ? 'bg-[#10B981]' : 'bg-[#CBD5E1]'}`}
          />
          <span>{tx('API 代理', 'API')}</span>
        </Button>
      </div>

      {/* 2. Backend / Agent CLI Pill */}
      <Button
        size="xs"
        data-testid="advisor-backend-pill"
        title={selectedBackend?.detail || selectedBackend?.label || backendShortLabel}
        leadingIcon={mode === 'cli' ? <Terminal /> : <Cpu />}
        {...triggerProps('backend')}
      >
        <span
          aria-hidden="true"
          className={`h-1.5 w-1.5 rounded-full shrink-0 ${
            selectedBackend?.available ? 'bg-[#10B981]' : 'bg-[#F59E0B]'
          }`}
        />
        <span className="truncate max-w-[110px]">{backendShortLabel}</span>
        <ChevronDown size={13} className="shrink-0" />
      </Button>

      {/* 3. Searchable Grouped Model Picker Pill */}
      <Button
        size="xs"
        data-testid="advisor-model-pill"
        title={modelId || tx('选择模型', 'Select model')}
        leadingIcon={<Sparkles />}
        {...triggerProps('model')}
      >
        <span className="font-mono truncate max-w-[140px]">{modelShortLabel}</span>
        <ChevronDown size={13} className="shrink-0" />
      </Button>

      {/* 4. Reasoning Effort Pill */}
      {reasoningLevels.length > 0 && (
        <Button
          size="xs"
          variant={effortActive ? 'subtle' : 'secondary'}
          data-testid="advisor-effort-pill"
          leadingIcon={<Brain />}
          {...triggerProps('effort')}
        >
          <span>
            {compact ? effortLabel : `${tx('思考', 'Effort')}: ${effortLabel}`}
          </span>
          <ChevronDown size={13} className="shrink-0" />
        </Button>
      )}

      {/* 5. Context Depth Pill (2K / 6K / 16K) */}
      {!compact && onChangeBudgetMode && (
        <Button
          size="xs"
          data-testid="advisor-budget-pill"
          title={tx(`上下文深度上限 ${budgetShort}，当前约 ${estimatedTokens} tok`, `Context cap ${budgetShort}, ~${estimatedTokens} tok`)}
          className="tabular-nums"
          leadingIcon={<Layers />}
          {...triggerProps('budget')}
        >
          <span aria-hidden="true" className={`h-1.5 w-1.5 rounded-full shrink-0 ${budgetDotCls}`} />
          <span>
            {budgetMode === 'compact'
              ? tx('精简 2K', '2K')
              : budgetMode === 'deep'
                ? tx('详尽 16K', '16K')
                : tx('标准 6K', '6K')}
            {estimatedTokens > 0 ? ` · ~${formatTokensCompact(estimatedTokens)}` : ''}
          </span>
          <ChevronDown size={13} className="shrink-0" />
        </Button>
      )}

      {/* 6. Micro 1-Click Test Button (desktop toolbar convenience) */}
      {!compact && onTestBackend && selectedBackend?.available && (
        <Button
          size="xs"
          variant="ghost"
          data-testid="advisor-test-btn"
          loading={testingConn}
          onClick={onTestBackend}
          className="hidden xl:inline-flex"
          leadingIcon={<Zap />}
        >
          {testingConn ? tx('测试中', 'Testing') : tx('测试', 'Test')}
        </Button>
      )}

      {openMenu === 'backend' && (
        <div
          ref={panelRef}
          id={`${pickerId}-backend`}
          role="group"
          aria-labelledby={`${pickerId}-backend-label`}
          className={`${popoverClass} w-[min(300px,calc(100vw-32px))] space-y-1.5`}
        >
          <div className="flex items-center justify-between px-1.5 pb-1 border-b border-[#EEF2F7]">
            <span id={`${pickerId}-backend-label`} className="text-[11px] font-semibold text-[var(--ink-muted)]">
              {mode === 'cli' ? tx('本机命令行工具 (只读分析)', 'Local CLI Tools (Read-Only)') : tx('AI 模型代理后端', 'AI Proxy Backends')}
            </span>
            {onTestBackend && selectedBackend?.available && (
              <Button
                size="xs"
                variant="subtle"
                loading={testingConn}
                onClick={onTestBackend}
                leadingIcon={<Zap />}
              >
                {testingConn ? tx('测试中', 'Testing') : tx('测试', 'Test')}
              </Button>
            )}
          </div>

          {modeBackends.length === 0 ? (
            <div className="px-2 py-2 text-[12px] text-[var(--ink-muted)]">
              {mode === 'cli'
                ? tx('未检测到本地 CLI，可在接入配置中登记路径或切换 API 代理。', 'No local CLI found. Register a path or switch to API proxy.')
                : tx('未检测到 API 代理后端，可导入配置或使用本地总结。', 'No API backend found. Import config or use local brief.')}
            </div>
          ) : (
            <div className="max-h-[220px] overflow-y-auto space-y-1">
              {modeBackends.map((b) => {
                const active = b.id === selectedBackend?.id;
                return (
                  <div key={b.id} className="flex items-center gap-1">
                    <Button
                      size="xs"
                      variant="ghost"
                      aria-pressed={active}
                      onClick={() => {
                        onSelectBackend(b.id);
                        closeMenu(true);
                      }}
                      className={`${optionClass} min-w-0 flex-1 py-1`}
                    >
                      <span className="block min-w-0">
                        <span className="flex items-center gap-1.5">
                          <span
                            aria-hidden="true"
                            className={`h-1.5 w-1.5 rounded-full shrink-0 ${
                              b.available ? 'bg-[#10B981]' : 'bg-[#CBD5E1]'
                            }`}
                          />
                          <span className="truncate">{truncateLabel(b.label, 24)}</span>
                        </span>
                        {(b.cliPath || b.detail) && (
                          <span className="block truncate font-mono text-[10.5px] font-normal text-[var(--ink-muted)]">
                            {truncateLabel(b.cliPath || b.detail, 34)}
                          </span>
                        )}
                      </span>
                      <span
                        className={`shrink-0 rounded px-1.5 py-0.5 text-[10px] font-semibold ${
                          b.available
                            ? 'bg-[#ECFDF5] text-[#047857]'
                            : 'bg-[#F1F5F9] text-[#64748B]'
                        }`}
                      >
                        {b.available ? tx('可用', 'Ready') : tx('离线', 'Off')}
                      </span>
                    </Button>
                    {b.removable && onRemoveBackend && (
                      <IconButton
                        size="xs"
                        variant="danger"
                        label={tx(`移除 ${b.label}`, `Remove ${b.label}`)}
                        icon={<Trash2 />}
                        onClick={() => onRemoveBackend(b.id)}
                      />
                    )}
                  </div>
                );
              })}
            </div>
          )}

          {onOpenConfig && (
            <div className="flex flex-wrap items-center justify-between gap-1 border-t border-[var(--border-hairline)] pt-1.5">
              <Button
                size="xs"
                variant="ghost"
                leadingIcon={<Settings2 />}
                onClick={() => {
                  closeMenu(true);
                  onOpenConfig();
                }}
              >
                {tx('接入配置', 'Setup')}
              </Button>
              <Button
                size="xs"
                variant="ghost"
                onClick={() => {
                  onChangeMode(mode === 'cli' ? 'api' : 'cli');
                }}
              >
                {mode === 'cli' ? tx('切到 API 代理', 'Use API Proxy') : tx('切到本地工具', 'Use CLI')}
              </Button>
            </div>
          )}
        </div>
      )}

      {openMenu === 'model' && (
        <div
          ref={panelRef}
          id={`${pickerId}-model`}
          role="group"
          aria-label={tx('选择模型', 'Select model')}
          className={`${popoverClass} w-[min(320px,calc(100vw-32px))] space-y-2`}
        >
          <div className="wf-field-icon">
            <Search aria-hidden="true" />
            <input
              ref={searchRef}
              type="search"
              aria-label={tx('搜索模型名称', 'Search model names')}
              value={modelQuery}
              onChange={(e) => setModelQuery(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
                  e.preventDefault();
                  const pick = firstMatchModel || modelQuery.trim();
                  if (pick) {
                    onSelectModel(pick);
                    closeMenu(true);
                  }
                }
              }}
              placeholder={tx('搜索模型名称…', 'Search model names...')}
              className="wf-input py-1 pr-18 text-[13px] [&::-webkit-search-cancel-button]:hidden"
            />
            <div className="absolute inset-y-0 right-1 flex items-center gap-0.5">
              {modelQuery && (
                <IconButton
                  size="xs"
                  label={tx('清空模型搜索', 'Clear model search')}
                  icon={<X />}
                  onClick={() => {
                    setModelQuery('');
                    searchRef.current?.focus();
                  }}
                />
              )}
              <span
                aria-label={tx(`共 ${availableModels.length} 个模型`, `${availableModels.length} models`)}
                className="min-w-7 rounded bg-[var(--wf-control-hover)] px-1 py-0.5 text-center text-[11px] font-semibold text-[var(--ink-muted)] tabular-nums"
              >
                {availableModels.length}
              </span>
            </div>
          </div>

          <div className="max-h-[260px] overflow-y-auto space-y-2 pr-0.5">
            {groupedModels.length === 0 ? (
              <div className="px-2 py-3 text-center space-y-1.5">
                <div role="status" className="text-[12px] text-[var(--ink-muted)]">
                  {tx('无匹配模型', 'No matching models')}
                </div>
                {modelQuery.trim() && (
                  <Button
                    size="xs"
                    variant="primary"
                    onClick={() => {
                      onSelectModel(modelQuery.trim());
                      closeMenu(true);
                    }}
                  >
                    {tx('使用自定义模型', 'Use custom model')}
                  </Button>
                )}
              </div>
            ) : (
              groupedModels.map((group) => (
                <div key={group.family} className="space-y-0.5">
                  <div className="flex items-center gap-1 px-2 py-0.5 text-[10.5px] font-semibold uppercase tracking-wide text-[var(--ink-muted)]">
                    {group.family === 'Pinned' && <Star size={12} />}
                    {group.family === 'Pinned'
                      ? tx('常用收藏', 'Pinned')
                      : group.family}
                  </div>
                  {group.items.map((m) => {
                    const active = m === modelId;
                    const pinned = pinnedSet.has(m);
                    const hasReasoning = isReasoningCapableModel(m);
                    return (
                      <div key={m} className="flex items-center gap-1">
                        <Button
                          size="xs"
                          variant="ghost"
                          title={m}
                          aria-label={m}
                          aria-pressed={active}
                          onClick={() => {
                            onSelectModel(m);
                            closeMenu(true);
                          }}
                          className="min-w-0 flex-1 justify-start text-left"
                        >
                          <span className="inline-flex w-3.5 shrink-0 justify-center">
                            {active && <Check size={14} />}
                          </span>
                          <span className={`font-mono truncate ${active ? 'font-semibold' : ''}`}>
                            {truncateLabel(m, 28)}
                          </span>
                          {hasReasoning && (
                            <span className="shrink-0 rounded bg-[#F5F3FF] px-1 py-0.2 text-[9.5px] font-semibold text-[#6D28D9]">
                              {tx('推理', 'R')}
                            </span>
                          )}
                        </Button>
                        <IconButton
                          size="xs"
                          label={pinned ? tx(`取消收藏 ${m}`, `Unpin ${m}`) : tx(`收藏 ${m}`, `Pin ${m}`)}
                          aria-pressed={pinned}
                          icon={<Star className={pinned ? 'fill-current' : undefined} />}
                          onClick={() => onTogglePinModel(m)}
                        />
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
        <div
          ref={panelRef}
          id={`${pickerId}-effort`}
          role="group"
          aria-labelledby={`${pickerId}-effort-label`}
          className={`${popoverClass} w-[min(196px,calc(100vw-32px))] space-y-1`}
        >
          <div id={`${pickerId}-effort-label`} className="px-2 py-0.5 text-[11px] font-semibold text-[var(--ink-muted)]">
            {tx('思考 / 推理深度', 'Reasoning Effort')}
          </div>
          {reasoningLevels.map((lvl) => {
            const active = lvl === reasoningEffort;
            return (
              <Button
                key={lvl}
                size="xs"
                variant="ghost"
                aria-pressed={active}
                onClick={() => {
                  onChangeReasoningEffort(lvl);
                  closeMenu(true);
                }}
                className={`${optionClass} w-full`}
              >
                <span>{formatReasoningEffortLabel(lvl, tx)}</span>
                {active && <Check size={14} />}
              </Button>
            );
          })}
        </div>
      )}

      {openMenu === 'budget' && !compact && onChangeBudgetMode && (
        <div
          ref={panelRef}
          id={`${pickerId}-budget`}
          role="group"
          aria-labelledby={`${pickerId}-budget-label`}
          className={`${popoverClass} w-[min(216px,calc(100vw-32px))] space-y-1.5`}
        >
          <div className="flex items-center justify-between px-1 text-[11px] font-semibold text-[var(--ink-muted)]">
            <span id={`${pickerId}-budget-label`}>{tx('附带背景篇幅', 'Context Depth')}</span>
            <span className="font-mono tabular-nums">
              ~{formatTokensCompact(estimatedTokens)} / {budgetShort}
            </span>
          </div>
          <div className="px-1 text-[11px] text-[var(--ink-muted)]">
            {tx('控制每次提问附带多少项目资料', 'Controls how much project context is attached')}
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
              <Button
                key={bm}
                size="xs"
                variant="ghost"
                aria-pressed={active}
                onClick={() => {
                  onChangeBudgetMode(bm);
                  closeMenu(true);
                }}
                className={`${optionClass} w-full`}
              >
                <span>{label}</span>
                {active && <Check size={14} />}
              </Button>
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
