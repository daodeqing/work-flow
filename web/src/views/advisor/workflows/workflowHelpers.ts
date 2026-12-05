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

export function emptyWorkflowDraft(defaultClientId = 'codex'): WorkflowDraft {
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

export interface WorkflowTemplateSpec {
  id: string;
  labelZh: string;
  labelEn: string;
  summaryZh: string;
  summaryEn: string;
  name: string;
  description: string;
  plannerResponsibility: string;
  plannerEffort: string;
  executionRules: string;
  subagents: {
    name: string;
    responsibility: string;
    is_readonly: boolean;
    reasoning_effort: string;
  }[];
}

export const WORKFLOW_TEMPLATES: WorkflowTemplateSpec[] = [
  {
    id: 'master-fullstack-review',
    labelZh: '主控统筹 + 全栈实现 + 独立复核 + 周期检查',
    labelEn: 'Master Orchestration + Full-Stack + Independent Review',
    summaryZh: '适合中大型功能开发：含实现者、前端/后端只读复核、周期清理检查与核实官。',
    summaryEn: 'For complex delivery: implementer, frontend/backend read-only reviewers, cleanup check & verifier.',
    name: '主控统筹 + 全栈实现 + 跨模型独立复核 + 周期检查',
    description: '由整体规划者统筹拆解任务与分支隔离，子代理协作实现、只读复核与清理验证。',
    plannerEffort: 'high',
    plannerResponsibility:
      '拆解任务并先提交任务计划、验收标准和规范到主分支；为写代码任务分配隔离的工作副本和临时分支；协调全栈实现与只读复核；每完成 4-5 个任务安排全局只读清理检查并核实真问题；全部通过后重跑全量测试与关键流程实测，确认无误再合并主分支、保留归档记录并更新文档。',
    executionRules: [
      '1. 先提交任务计划、验收标准和开发规范到主分支，子代理按规范执行。',
      '2. 需要修改代码的子代理使用独立工作副本与临时分支，禁止直接修改主分支。',
      '3. 只读检查子代理严格保持只读，不修改业务代码，仅输出问题清单与位置。',
      '4. 每完成 4-5 个开发任务触发一次周期全局清理检查，并由核实官逐条核验。',
      '5. 所有检查通过并重跑全量测试后，再合并主分支并更新文档。',
    ].join('\n'),
    subagents: [
      {
        name: '全栈实现执行者',
        is_readonly: false,
        reasoning_effort: 'high',
        responsibility:
          '在独立工作分支中按主控拆解的任务计划完成前后端代码编写、单元测试补充与本地构建验证。',
      },
      {
        name: '前端只读检查子代理',
        is_readonly: true,
        reasoning_effort: 'high',
        responsibility:
          '以只读模式审核前端改动、交互逻辑、深色主题对比度与文案规范；发现问题退回实现者修改并复核。',
      },
      {
        name: '后端只读检查子代理',
        is_readonly: true,
        reasoning_effort: 'xhigh',
        responsibility:
          '以只读模式审核接口边界、持久化安全、并发锁、错误处理与测试覆盖，输出明确修改建议。',
      },
      {
        name: '周期全局清理检查',
        is_readonly: true,
        reasoning_effort: 'high',
        responsibility:
          '每完成阶段性任务后全局扫描冗余代码、未清理临时文件、不一致接口契约与潜在回归。',
      },
      {
        name: '清理问题核实官',
        is_readonly: true,
        reasoning_effort: 'high',
        responsibility:
          '逐条复核清理检查发现的问题，区分真实缺陷与误报，并确认修复后测试全部通过。',
      },
    ],
  },
  {
    id: 'feature-delivery',
    labelZh: '功能开发 + 测试验证 + 安全审计',
    labelEn: 'Feature Delivery + QA Verification + Security Audit',
    summaryZh: '轻量三段式协作：需求拆解 -> 开发实现 -> 测试回归与安全只读审计。',
    summaryEn: 'Lean 3-stage pipeline: planning -> implementation -> QA & read-only security audit.',
    name: '功能迭代 + 测试验证 + 安全审计',
    description: '高效完成中等规模需求：专注代码实现、自动化回归测试与边界安全检查。',
    plannerEffort: 'high',
    plannerResponsibility:
      '明确需求边界与验收标准，安排功能开发子代理交付改动，并组织测试验证官与安全审计员并发只读把关。',
    executionRules: [
      '1. 先定义接口契约与测试用例清单，再开始编码。',
      '2. 任何公共接口变更必须配套单元测试或集成测试。',
      '3. 安全审计与回归测试未全部通过前禁止合并。',
    ].join('\n'),
    subagents: [
      {
        name: '功能实现工程师',
        is_readonly: false,
        reasoning_effort: 'high',
        responsibility: '负责核心功能模块实现、类型定义对齐与单元测试编写。',
      },
      {
        name: '测试与回归验证官',
        is_readonly: true,
        reasoning_effort: 'high',
        responsibility: '以只读方式审阅测试覆盖度、边界条件与命令实测输出，确保无静默跳过或回归。',
      },
      {
        name: '安全与契约审计员',
        is_readonly: true,
        reasoning_effort: 'high',
        responsibility: '以只读方式检查权限边界、凭证安全、路径校验与错误降级行为。',
      },
    ],
  },
  {
    id: 'bugfix-triage',
    labelZh: '故障排查 + 最小修复 + 复测闭环',
    labelEn: 'Root Cause Triage + Minimal Fix + Regression Check',
    summaryZh: '适合线上缺陷排查：先只读定位根因，再最小改动修复与回归复测。',
    summaryEn: 'For bugfixing: read-only root cause diagnosis followed by minimal targeted fix & regression check.',
    name: '故障排查 + 最小修复 + 复测闭环',
    description: '围绕复现路径只读定位根因，限制修改范围在最小必要集合并完成复测验证。',
    plannerEffort: 'high',
    plannerResponsibility:
      '收集故障现象与日志上下文，先调度根因分析员复现与定位，审核修复方案后再交由修复执行者落地并验证。',
    executionRules: [
      '1. 未找到可复现根因前禁止盲目修改无关代码。',
      '2. 修复补丁应保持最小改动范围，并补充对应的防回归测试。',
    ].join('\n'),
    subagents: [
      {
        name: '根因只读分析员',
        is_readonly: true,
        reasoning_effort: 'high',
        responsibility: '只读追踪调用链、日志与状态流转，准确定位问题触发条件与影响面。',
      },
      {
        name: '最小修复与复测员',
        is_readonly: false,
        reasoning_effort: 'high',
        responsibility: '基于根因分析实施最小必要修复，编写回归测试并实测确认故障消除。',
      },
    ],
  },
];

export function applyTemplateToDraft(
  template: WorkflowTemplateSpec,
  prev: WorkflowDraft,
  fallbackClientId = 'codex',
): WorkflowDraft {
  const clientId = prev.planner.client_id?.trim() || fallbackClientId;
  return {
    ...prev,
    name: template.name,
    description: template.description,
    planner: {
      ...prev.planner,
      client_id: clientId,
      reasoning_effort: template.plannerEffort || prev.planner.reasoning_effort || 'high',
      responsibility: template.plannerResponsibility,
    },
    subagents: template.subagents.map((s) => ({
      name: s.name,
      responsibility: s.responsibility,
      is_readonly: s.is_readonly,
      client_id: clientId,
      model_id: '',
      reasoning_effort: s.reasoning_effort || 'high',
      custom_params: '',
    })),
    execution_rules: template.executionRules,
  };
}

export function pickDefaultClientId(
  clientOptions: ClientOption[],
  discovered: WorkflowDiscoveredClientDto[],
): string {
  const withModels = new Set(
    discovered
      .filter((d) => (d.discoveredModels?.length ?? 0) > 0 || (d.modelDetails?.length ?? 0) > 0)
      .map((d) => d.clientId.trim().toLowerCase()),
  );
  const preferredOrder = ['codex', 't3', 'claude', 'antigravity'];
  for (const cid of preferredOrder) {
    const opt = clientOptions.find((c) => c.id.trim().toLowerCase() === cid);
    if (opt && withModels.has(cid)) return opt.id;
  }
  const anyWithModels = clientOptions.find((c) => withModels.has(c.id.trim().toLowerCase()));
  if (anyWithModels) return anyWithModels.id;
  const anyInstalled = clientOptions.find((c) => c.installed || c.detected);
  return anyInstalled?.id || clientOptions[0]?.id || 'codex';
}

export function workflowToDraft(wf: WorkflowConfig): WorkflowDraft {
  const plannerClientId = wf.planner?.client_id || 'codex';
  return {
    id: wf.id,
    is_builtin: wf.is_builtin,
    command_slug: wf.command_slug ?? '',
    name: wf.name,
    description: wf.description ?? '',
    planner: {
      client_id: plannerClientId,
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
      client_id: plannerClientId,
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
  plannerClientId: string,
  preserveExistingIds: boolean,
): WorkflowSubagentInput[] {
  const resolvedClient = plannerClientId.trim() || 'codex';
  return subagents.map((s, idx) => {
    const input: WorkflowSubagentInput = {
      sort_order: idx + 1,
      name: s.name.trim(),
      responsibility: s.responsibility.trim(),
      is_readonly: Boolean(s.is_readonly),
      client_id: resolvedClient,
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
  const plannerClientId = draft.planner.client_id.trim() || 'codex';
  return {
    name: draft.name.trim(),
    description: draft.description.trim(),
    planner: {
      client_id: plannerClientId,
      model_id: draft.planner.model_id.trim(),
      reasoning_effort: draft.planner.reasoning_effort.trim(),
      custom_params: draft.planner.custom_params.trim(),
      responsibility: draft.planner.responsibility.trim(),
    },
    subagents: draftToSubagentInputs(draft.subagents, plannerClientId, false),
    execution_rules: draft.execution_rules.trim(),
    bound_project_ids: draft.bound_project_ids,
  };
}

export function draftToUpdateRequest(draft: WorkflowDraft): UpdateWorkflowRequest {
  const plannerClientId = draft.planner.client_id.trim() || 'codex';
  return {
    name: draft.name.trim(),
    description: draft.description.trim(),
    planner: {
      client_id: plannerClientId,
      model_id: draft.planner.model_id.trim(),
      reasoning_effort: draft.planner.reasoning_effort.trim(),
      custom_params: draft.planner.custom_params.trim(),
      responsibility: draft.planner.responsibility.trim(),
    },
    subagents: draftToSubagentInputs(draft.subagents, plannerClientId, true),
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
  displayName?: string;
  provider: string;
  sourceLabel: string;
  supportedEfforts?: string[];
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
    {
      id: string;
      displayName?: string;
      provider: string;
      sourceLabel: string;
      supportedEfforts?: string[];
      explicitRecommended: boolean;
      order: number;
    }
  >();
  let seq = 0;

  const push = (
    m: string | null | undefined,
    sourceLabel: string,
    explicitRecommended = false,
    extra?: {
      displayName?: string;
      provider?: string;
      supportedEfforts?: string[];
    },
  ) => {
    const clean = (m ?? '').trim();
    if (!clean) return;
    const existing = byId.get(clean);
    if (!existing) {
      byId.set(clean, {
        id: clean,
        displayName: extra?.displayName,
        provider: extra?.provider || inferModelProvider(clean),
        sourceLabel,
        supportedEfforts: extra?.supportedEfforts,
        explicitRecommended,
        order: seq++,
      });
    } else if (explicitRecommended && !existing.explicitRecommended) {
      existing.explicitRecommended = true;
    }
  };

  // Strictly only show models discovered for the currently selected client
  for (const d of discovered) {
    if (d.clientId.trim().toLowerCase() !== lowerClient) continue;
    for (const detail of d.modelDetails ?? []) {
      push(detail.id, detail.sourceLabel || '客户端已发现', true, {
        displayName: detail.displayName || undefined,
        provider: detail.provider || undefined,
        supportedEfforts:
          detail.supportedEfforts && detail.supportedEfforts.length > 0
            ? detail.supportedEfforts
            : undefined,
      });
    }
    for (const m of d.discoveredModels ?? []) {
      push(m, '客户端已发现', true);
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

  // Preserve an already-saved model value if absent from the live catalog
  const saved = currentModelId.trim();
  if (saved && !byId.has(saved)) {
    push(saved, '当前已保存配置', false);
  }

  const options: WorkflowModelOption[] = Array.from(byId.values())
    .map((item) => ({
      id: item.id,
      displayName: item.displayName,
      provider: item.provider,
      sourceLabel: item.sourceLabel,
      supportedEfforts: item.supportedEfforts,
      recommended: item.explicitRecommended,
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
