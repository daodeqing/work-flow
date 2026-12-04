import type {
  AdvisorBackendDto,
  ClientSource,
  CreateWorkflowRequest,
  CustomClientEntry,
  CustomModelEntry,
  UpdateWorkflowRequest,
  WorkflowConfig,
  WorkflowDiscoveredClientDto,
  WorkflowPlannerConfig,
  WorkflowSubagentInput,
} from '../../../types/api';

export interface WorkflowProjectSummary {
  id: string;
  name: string;
  slug?: string;
  latest_client_source?: ClientSource | null;
  client_label?: string | null;
}

export function truncateLabel(text: string, maxChars: number): string {
  const clean = (text || '').replace(/\s+/g, ' ').trim();
  if (clean.length <= maxChars) return clean;
  return `${clean.slice(0, Math.max(1, maxChars - 1))}…`;
}

export interface SubagentDraft {
  id?: string;
  name: string;
  responsibility: string;
  is_readonly: boolean;
  client_id: string;
  model_id: string;
  reasoning_effort: string;
  custom_params: string;
}

export interface WorkflowDraft {
  id: string | null;
  is_builtin: boolean;
  command_slug: string;
  name: string;
  description: string;
  planner: WorkflowPlannerConfig;
  subagents: SubagentDraft[];
  execution_rules: string;
  bound_project_ids: string[];
  synced_clients: string[];
}

export interface ClientOption {
  id: string;
  label: string;
  kind: string;
  installed: boolean;
  detected: boolean;
  configPath: string | null;
  binaryPath: string | null;
  ruleSyncSupported: boolean;
  mcpSyncSupported: boolean;
  isCustom: boolean;
  cliCommand?: string;
  note?: string | null;
}

const DEFAULT_EFFORT_OPTIONS = [
  'auto',
  'none',
  'low',
  'medium',
  'high',
  'xhigh',
  'max',
] as const;

const BASELINE_CLIENT_NAMES: Record<string, string> = {
  antigravity: 'Antigravity',
  codex: 'Codex',
  claude: 'Claude Code',
  t3: 'T3',
  gemini: 'Gemini CLI',
};

export function emptyWorkflowDraft(defaultClientId = 'claude'): WorkflowDraft {
  return {
    id: null,
    is_builtin: false,
    command_slug: '',
    name: '',
    description: '',
    planner: {
      client_id: defaultClientId,
      model_id: '',
      reasoning_effort: 'high',
      custom_params: '',
      responsibility: '',
    },
    subagents: [],
    execution_rules: '',
    bound_project_ids: [],
    synced_clients: [],
  };
}

export function workflowToDraft(wf: WorkflowConfig): WorkflowDraft {
  return {
    id: wf.id,
    is_builtin: wf.is_builtin,
    command_slug: wf.command_slug ?? '',
    name: wf.name,
    description: wf.description ?? '',
    planner: {
      client_id: wf.planner?.client_id || 'claude',
      model_id: wf.planner?.model_id ?? '',
      reasoning_effort: wf.planner?.reasoning_effort || 'auto',
      custom_params: wf.planner?.custom_params ?? '',
      responsibility: wf.planner?.responsibility ?? '',
    },
    subagents: (wf.subagents ?? []).map((s) => ({
      id: s.id,
      name: s.name,
      responsibility: s.responsibility ?? '',
      is_readonly: Boolean(s.is_readonly),
      client_id: s.client_id || 'codex',
      model_id: s.model_id ?? '',
      reasoning_effort: s.reasoning_effort || 'auto',
      custom_params: s.custom_params ?? '',
    })),
    execution_rules: wf.execution_rules ?? '',
    bound_project_ids: [...(wf.bound_project_ids ?? [])],
    synced_clients: [...(wf.synced_clients ?? [])],
  };
}

function draftToSubagentInputs(
  subagents: SubagentDraft[],
  preserveExistingIds: boolean,
): WorkflowSubagentInput[] {
  return subagents.map((s, idx) => {
    const input: WorkflowSubagentInput = {
      sort_order: idx + 1,
      name: s.name.trim(),
      responsibility: s.responsibility.trim(),
      is_readonly: Boolean(s.is_readonly),
      client_id: s.client_id.trim() || 'codex',
      model_id: s.model_id.trim(),
      reasoning_effort: s.reasoning_effort.trim(),
      custom_params: s.custom_params.trim(),
    };
    // Omit id for newly added subagents or new workflows to avoid cross-workflow 409 conflicts
    if (preserveExistingIds && s.id && s.id.trim()) {
      input.id = s.id.trim();
    }
    return input;
  });
}

export function draftToCreateRequest(draft: WorkflowDraft): CreateWorkflowRequest {
  return {
    name: draft.name.trim(),
    description: draft.description.trim(),
    planner: {
      client_id: draft.planner.client_id.trim() || 'claude',
      model_id: draft.planner.model_id.trim(),
      reasoning_effort: draft.planner.reasoning_effort.trim(),
      custom_params: draft.planner.custom_params.trim(),
      responsibility: draft.planner.responsibility.trim(),
    },
    subagents: draftToSubagentInputs(draft.subagents, false),
    execution_rules: draft.execution_rules.trim(),
    bound_project_ids: draft.bound_project_ids,
  };
}

export function draftToUpdateRequest(draft: WorkflowDraft): UpdateWorkflowRequest {
  return {
    name: draft.name.trim(),
    description: draft.description.trim(),
    planner: {
      client_id: draft.planner.client_id.trim() || 'claude',
      model_id: draft.planner.model_id.trim(),
      reasoning_effort: draft.planner.reasoning_effort.trim(),
      custom_params: draft.planner.custom_params.trim(),
      responsibility: draft.planner.responsibility.trim(),
    },
    subagents: draftToSubagentInputs(draft.subagents, true),
    execution_rules: draft.execution_rules.trim(),
  };
}

function isAgentClientId(id: string, kind?: string): boolean {
  const lower = id.trim().toLowerCase();
  if (!lower) return false;
  if (
    lower === 'ecpa_kernel' ||
    lower.startsWith('ecpa_oauth:') ||
    lower.startsWith('acp:') ||
    lower.startsWith('local:')
  ) {
    return false;
  }
  if (kind === 'api_provider' || kind === 'local_file') {
    return false;
  }
  return true;
}

export interface WorkflowModelOption {
  id: string;
  provider: string;
  sourceLabel: string;
  recommended: boolean;
}

function inferModelProvider(modelId: string): string {
  const m = modelId.trim().toLowerCase();
  if (m.includes('claude')) return 'Anthropic · Claude';
  if (
    m.startsWith('gpt-') ||
    m.startsWith('o1') ||
    m.startsWith('o3') ||
    m.startsWith('o4') ||
    m.includes('codex')
  ) {
    return 'OpenAI · Codex';
  }
  if (m.includes('gemini')) return 'Google · Gemini';
  if (m.includes('deepseek')) return 'DeepSeek';
  if (m.includes('qwen')) return 'Qwen';
  if (m.includes('kimi') || m.includes('moonshot')) return 'Kimi';
  if (m.includes('glm')) return 'GLM';
  return '已启用模型';
}

function isModelRecommendedForClient(modelId: string, clientId: string): boolean {
  const c = clientId.trim().toLowerCase();
  const m = modelId.trim().toLowerCase();
  if (!c || !m) return false;
  if (c.includes('claude')) return m.includes('claude');
  if (c.includes('codex')) {
    return (
      m.includes('codex') ||
      m.startsWith('gpt-') ||
      m.startsWith('o1') ||
      m.startsWith('o3') ||
      m.startsWith('o4')
    );
  }
  if (c.includes('gemini') || c.includes('antigravity')) {
    return m.includes('gemini') || m.includes('claude') || m.startsWith('gpt-');
  }
  return false;
}

export function buildClientOptions(
  discovered: WorkflowDiscoveredClientDto[],
  customClients: CustomClientEntry[],
  backends: AdvisorBackendDto[],
  extraClientIds: string[] = [],
): ClientOption[] {
  const map = new Map<string, ClientOption>();

  const ensure = (id: string, defaults?: Partial<ClientOption>) => {
    const clean = id.trim();
    if (!clean) return;
    const existing = map.get(clean);
    if (!existing) {
      map.set(clean, {
        id: clean,
        label: defaults?.label || BASELINE_CLIENT_NAMES[clean] || clean,
        kind: defaults?.kind || 'cli',
        installed: Boolean(defaults?.installed),
        detected: Boolean(defaults?.detected),
        configPath: defaults?.configPath ?? null,
        binaryPath: defaults?.binaryPath ?? null,
        ruleSyncSupported: Boolean(defaults?.ruleSyncSupported),
        mcpSyncSupported: Boolean(defaults?.mcpSyncSupported),
        isCustom: Boolean(defaults?.isCustom),
        cliCommand: defaults?.cliCommand,
        note: defaults?.note ?? null,
      });
    } else if (defaults) {
      map.set(clean, {
        ...existing,
        label: defaults.label || existing.label,
        kind: defaults.kind || existing.kind,
        installed: existing.installed || Boolean(defaults.installed),
        detected: existing.detected || Boolean(defaults.detected),
        configPath: defaults.configPath ?? existing.configPath,
        binaryPath: defaults.binaryPath ?? existing.binaryPath,
        ruleSyncSupported: existing.ruleSyncSupported || Boolean(defaults.ruleSyncSupported),
        mcpSyncSupported: existing.mcpSyncSupported || Boolean(defaults.mcpSyncSupported),
        isCustom: existing.isCustom || Boolean(defaults.isCustom),
        cliCommand: defaults.cliCommand ?? existing.cliCommand,
        note: defaults.note ?? existing.note,
      });
    }
  };

  // Baseline clients
  ensure('antigravity', {
    label: 'Antigravity',
    kind: 'ide_and_cli',
    ruleSyncSupported: true,
    mcpSyncSupported: true,
  });
  ensure('codex', {
    label: 'Codex',
    kind: 'cli',
    ruleSyncSupported: true,
    mcpSyncSupported: true,
  });
  ensure('claude', {
    label: 'Claude Code',
    kind: 'cli',
    ruleSyncSupported: true,
    mcpSyncSupported: true,
  });
  ensure('t3', {
    label: 'T3',
    kind: 'web_export',
    ruleSyncSupported: true,
    mcpSyncSupported: false,
  });

  // Only keep real agent clients (filter out ECPA kernel, OAuth credential files, ACP bridges, local providers)
  for (const d of discovered) {
    if (!isAgentClientId(d.clientId, d.kind)) continue;
    ensure(d.clientId, {
      label: d.name || d.clientId,
      kind: d.kind,
      installed: d.installed,
      detected: d.detected,
      configPath: d.configPath,
      binaryPath: d.binaryPath,
      ruleSyncSupported: d.ruleSyncSupported,
      mcpSyncSupported: d.mcpSyncSupported,
      isCustom: d.kind === 'custom',
      note: d.note,
    });
  }

  for (const cc of customClients) {
    const hasRule = Boolean(cc.rule_file_path?.trim());
    const hasMcp = Boolean(cc.mcp_config_path?.trim());
    ensure(cc.id, {
      label: cc.name || cc.id,
      kind: 'custom',
      detected: true,
      configPath: cc.rule_file_path || cc.mcp_config_path || null,
      binaryPath: cc.cli_command || null,
      ruleSyncSupported: hasRule || hasMcp,
      mcpSyncSupported: hasMcp,
      isCustom: true,
      cliCommand: cc.cli_command,
      note: cc.description || null,
    });
  }

  for (const b of backends) {
    if (!b.id) continue;
    if (!isAgentClientId(b.id, b.sourceKind || b.mode)) continue;
    ensure(b.id, {
      label: b.label || b.id,
      kind: b.sourceKind || b.mode || 'cli',
      installed: b.available,
      detected: b.available,
      binaryPath: b.cliPath ?? null,
    });
  }

  for (const extra of extraClientIds) {
    if (extra && extra.trim() && isAgentClientId(extra)) {
      ensure(extra.trim());
    }
  }

  return Array.from(map.values());
}

export function buildSelectableModels(
  clientId: string,
  customModels: CustomModelEntry[],
  discovered: WorkflowDiscoveredClientDto[],
  backends: AdvisorBackendDto[],
  currentModelId = '',
): WorkflowModelOption[] {
  const lowerClient = clientId.trim().toLowerCase();
  const byId = new Map<
    string,
    { id: string; sourceLabel: string; explicitRecommended: boolean; order: number }
  >();
  let seq = 0;

  const push = (
    m: string | null | undefined,
    sourceLabel: string,
    explicitRecommended = false,
  ) => {
    const clean = (m ?? '').trim();
    if (!clean) return;
    const existing = byId.get(clean);
    if (!existing) {
      byId.set(clean, {
        id: clean,
        sourceLabel,
        explicitRecommended,
        order: seq++,
      });
    } else if (explicitRecommended && !existing.explicitRecommended) {
      existing.explicitRecommended = true;
    }
  };

  const isEcpaId = (id: string) => {
    const l = id.trim().toLowerCase();
    return l === 'ecpa_kernel' || l.startsWith('ecpa_oauth:') || l.startsWith('acp:');
  };

  // 1. Live aggregated & bound account models (/v1/models)
  for (const d of discovered) {
    if (d.clientId.trim().toLowerCase() === 'ecpa_kernel') {
      for (const m of d.discoveredModels ?? []) push(m, '已启用模型');
    }
  }
  for (const b of backends) {
    if (b.id.trim().toLowerCase() === 'ecpa_kernel') {
      for (const m of b.models ?? []) push(m, '已启用模型');
    }
  }
  for (const d of discovered) {
    const did = d.clientId.trim().toLowerCase();
    if (did !== 'ecpa_kernel' && isEcpaId(did)) {
      for (const m of d.discoveredModels ?? []) push(m, '已发现模型');
    }
  }
  for (const b of backends) {
    const bid = b.id.trim().toLowerCase();
    if (bid !== 'ecpa_kernel' && isEcpaId(bid)) {
      for (const m of b.models ?? []) push(m, '已发现模型');
    }
  }

  // 2. Client-scoped discovered & custom models (marked recommended for active client)
  for (const d of discovered) {
    if (d.clientId.trim().toLowerCase() === lowerClient) {
      for (const m of d.discoveredModels ?? []) push(m, '客户端已发现', true);
    }
  }
  for (const b of backends) {
    const bid = b.id.trim().toLowerCase();
    const bKind = (b.cliKind ?? '').trim().toLowerCase();
    if (bid === lowerClient || bKind === lowerClient) {
      for (const m of b.models ?? []) push(m, '客户端已发现', true);
    }
  }
  for (const cm of customModels) {
    const scope = (cm.client_id ?? '').trim().toLowerCase();
    if (scope && (scope === lowerClient || scope === `cli:custom:${lowerClient}`)) {
      push(cm.model_id, '自定义模型', true);
    }
  }

  // 3. Remaining global / discovered / backend / custom models
  for (const cm of customModels) {
    if (!cm.client_id || !cm.client_id.trim()) {
      push(cm.model_id, '全局已启用模型');
    }
  }
  for (const d of discovered) {
    for (const m of d.discoveredModels ?? []) push(m, '客户端已发现');
  }
  for (const b of backends) {
    for (const m of b.models ?? []) push(m, '已发现模型');
  }
  for (const cm of customModels) {
    push(cm.model_id, '自定义模型');
  }

  // 4. Preserve already-saved model value if absent from live list
  const saved = currentModelId.trim();
  if (saved && !byId.has(saved)) {
    push(saved, '当前已保存配置');
  }

  const options: WorkflowModelOption[] = Array.from(byId.values())
    .map((item) => ({
      id: item.id,
      provider: inferModelProvider(item.id),
      sourceLabel: item.sourceLabel,
      recommended:
        item.explicitRecommended || isModelRecommendedForClient(item.id, clientId),
      _order: item.order,
    }))
    .sort((a, b) => {
      if (a.recommended !== b.recommended) return a.recommended ? -1 : 1;
      return a._order - b._order;
    })
    .map(({ _order: _unused, ...rest }) => rest);

  return options;
}

export function buildEffortOptions(currentEffort?: string | null): string[] {
  const out: string[] = [...DEFAULT_EFFORT_OPTIONS];
  const clean = (currentEffort ?? '').trim();
  if (clean && !out.includes(clean)) {
    out.push(clean);
  }
  return out;
}

export function formatClientDisplayName(
  clientId: string,
  options: ClientOption[],
): string {
  const matched = options.find((c) => c.id === clientId);
  return matched?.label || BASELINE_CLIENT_NAMES[clientId] || clientId;
}

function computeFallbackCommandSlug(
  name: string,
  id?: string | null,
  isBuiltin?: boolean,
): string {
  const trimmed = name.trim();
  if (
    (isBuiltin || id === 'builtin-master-fullstack-review') &&
    (trimmed.includes('参考模板') || trimmed.includes('主控统筹'))
  ) {
    return 'wf-默认模板';
  }
  let out = '';
  let prevDash = false;
  let charCount = 0;
  for (const ch of trimmed) {
    const isAsciiAlnum = /[A-Za-z0-9]/.test(ch);
    const isUnicodeLetterOrNum = /[\p{L}\p{N}]/u.test(ch);
    if (isAsciiAlnum || isUnicodeLetterOrNum) {
      out += isAsciiAlnum ? ch.toLowerCase() : ch;
      prevDash = false;
      charCount += 1;
      if (charCount >= 20) break;
    } else if (out.length > 0 && !prevDash) {
      out += '-';
      prevDash = true;
    }
  }
  out = out.replace(/^-+|-+$/g, '');
  if (!out) {
    const shortId = (id ?? 'custom').replace(/[^A-Za-z0-9]/g, '').slice(0, 8) || 'custom';
    return `wf-${shortId.toLowerCase()}`;
  }
  return `wf-${out}`;
}

export function formatWorkflowSlashCommand(wf: {
  id?: string | null;
  name: string;
  is_builtin?: boolean;
  command_slug?: string | null;
}): string {
  const raw = (wf.command_slug ?? '').trim().replace(/^\/+/, '');
  if (raw) {
    return `/${raw}`;
  }
  if (!wf.name.trim() && !wf.id) {
    return '/wf-...';
  }
  return `/${computeFallbackCommandSlug(wf.name, wf.id, wf.is_builtin)}`;
}

/**
 * Compare editable fields of two WorkflowDrafts (excluding bound_project_ids & synced_clients
 * which are persisted immediately via dedicated endpoints).
 */
export function areWorkflowDraftsEqual(a: WorkflowDraft, b: WorkflowDraft): boolean {
  if (
    a.name !== b.name ||
    a.description !== b.description ||
    a.execution_rules !== b.execution_rules
  ) {
    return false;
  }
  if (
    a.planner.client_id !== b.planner.client_id ||
    a.planner.model_id !== b.planner.model_id ||
    a.planner.reasoning_effort !== b.planner.reasoning_effort ||
    a.planner.custom_params !== b.planner.custom_params ||
    a.planner.responsibility !== b.planner.responsibility
  ) {
    return false;
  }
  if (a.subagents.length !== b.subagents.length) return false;
  for (let i = 0; i < a.subagents.length; i += 1) {
    const sa = a.subagents[i];
    const sb = b.subagents[i];
    if (
      sa.name !== sb.name ||
      sa.responsibility !== sb.responsibility ||
      Boolean(sa.is_readonly) !== Boolean(sb.is_readonly) ||
      sa.client_id !== sb.client_id ||
      sa.model_id !== sb.model_id ||
      sa.reasoning_effort !== sb.reasoning_effort ||
      sa.custom_params !== sb.custom_params
    ) {
      return false;
    }
  }
  return true;
}
