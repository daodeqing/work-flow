import { invokeNativeTauri, isNativeTauriRuntime, requestJson } from './client';
import { workflowsApi } from './workflows';
import type {
  CustomClientEntry,
  CustomModelEntry,
  WorkflowDiscoveredClientDto,
} from '../types/api';

export const advisorApi = {
  discoverWorkflowClients: async (): Promise<WorkflowDiscoveredClientDto[]> => {
    try {
      const live = await requestJson<WorkflowDiscoveredClientDto[]>(
        '/api/v1/workflows/clients/discover',
      );
      if (Array.isArray(live) && live.length > 0) {
        return live;
      }
    } catch {
      // Fallback to native Tauri IPC or browser static discovery when hub endpoint is unavailable
    }
    if (isNativeTauriRuntime()) {
      return invokeNativeTauri<WorkflowDiscoveredClientDto[]>('workflow_discover_clients');
    }
    return synthesizeBrowserWorkflowClients();
  },
};

const RESERVED_BROWSER_CLIENTS = new Set([
  'antigravity',
  'codex',
  'claude',
  'gemini',
  't3',
  'cindy',
  'cindy_global',
  'manual',
]);

function collectModelsForClient(
  clientId: string,
  customModels: CustomModelEntry[],
): string[] {
  const lower = clientId.trim().toLowerCase();
  const seen = new Set<string>();
  const out: string[] = [];
  for (const m of customModels) {
    const scope = (m.client_id ?? '').trim().toLowerCase();
    if (!scope || scope === lower || scope === `cli:custom:${lower}`) {
      if (m.model_id && !seen.has(m.model_id)) {
        seen.add(m.model_id);
        out.push(m.model_id);
      }
    }
  }
  return out;
}

async function synthesizeBrowserWorkflowClients(): Promise<WorkflowDiscoveredClientDto[]> {
  const [customClients, customModels] = await Promise.all([
    workflowsApi.listCustomClients().catch((): CustomClientEntry[] => []),
    workflowsApi.listCustomModels().catch((): CustomModelEntry[] => []),
  ]);

  const builtinClients: {
    clientId: string;
    name: string;
    kind: string;
    configPath: string | null;
    capabilities: string[];
    ruleSyncSupported: boolean;
    mcpSyncSupported: boolean;
  }[] = [
    {
      clientId: 'antigravity',
      name: 'Antigravity',
      kind: 'ide_and_cli',
      configPath: '~/.gemini/GEMINI.md',
      capabilities: ['launch_folder', 'rule_sync', 'mcp_sync', 'prompt_copy'],
      ruleSyncSupported: true,
      mcpSyncSupported: true,
    },
    {
      clientId: 'codex',
      name: 'Codex',
      kind: 'cli',
      configPath: '~/.codex/config.toml',
      capabilities: ['cli', 'cli_launch', 'rule_sync', 'mcp_sync', 'reasoning', 'prompt_copy'],
      ruleSyncSupported: true,
      mcpSyncSupported: true,
    },
    {
      clientId: 'claude',
      name: 'Claude Code',
      kind: 'cli',
      configPath: '~/.claude/settings.json',
      capabilities: ['cli', 'cli_launch', 'rule_sync', 'mcp_sync', 'reasoning', 'prompt_copy'],
      ruleSyncSupported: true,
      mcpSyncSupported: true,
    },
    {
      clientId: 't3',
      name: 'T3',
      kind: 'web_export',
      configPath: null,
      capabilities: ['rule_sync', 'prompt_copy'],
      ruleSyncSupported: true,
      mcpSyncSupported: false,
    },
  ];

  const results: WorkflowDiscoveredClientDto[] = builtinClients.map((c) => ({
    clientId: c.clientId,
    name: c.name,
    kind: c.kind,
    installed: false,
    detected: false,
    binaryPath: null,
    configPath: c.configPath,
    discoveredModels: collectModelsForClient(c.clientId, customModels),
    capabilities: c.capabilities,
    ruleSyncSupported: c.ruleSyncSupported,
    mcpSyncSupported: c.mcpSyncSupported,
    removable: false,
    note: 'Browser fallback list (desktop runtime required for local binary probing)',
  }));

  for (const custom of customClients) {
    const cid = custom.id.trim();
    if (!cid || RESERVED_BROWSER_CLIENTS.has(cid.toLowerCase())) continue;
    const hasRule = Boolean(custom.rule_file_path?.trim());
    const hasMcp = Boolean(custom.mcp_config_path?.trim());
    const hasCli = Boolean(custom.cli_command?.trim());
    const capabilities = ['prompt_copy'];
    if (hasCli) capabilities.push('cli', 'cli_launch');
    if (hasRule) capabilities.push('rule_sync');
    if (hasMcp) capabilities.push('mcp_sync');

    results.push({
      clientId: cid,
      name: custom.name || cid,
      kind: 'custom',
      installed: false,
      detected: true,
      binaryPath: custom.cli_command || null,
      configPath: custom.rule_file_path || custom.mcp_config_path || null,
      discoveredModels: collectModelsForClient(cid, customModels),
      capabilities,
      ruleSyncSupported: hasRule || hasMcp,
      mcpSyncSupported: hasMcp,
      removable: true,
      note: custom.description || null,
    });
  }

  return results;
}
