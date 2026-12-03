import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { invokeNativeTauri, isNativeTauriRuntime } from './client';
import { workflowsApi } from './workflows';
import type {
  AdvisorBackendDto,
  AdvisorStreamEventPayload,
  AdvisorStreamRequest,
  AdvisorTestResultDto,
  CustomClientEntry,
  CustomModelEntry,
  WorkflowDiscoveredClientDto,
} from '../types/api';

async function startBufferedAdvisorStream(
  command: string,
  payload: Record<string, unknown>,
  onEvent: (ev: AdvisorStreamEventPayload) => void,
): Promise<{ streamId: string; dispose: () => void }> {
  if (!isNativeTauriRuntime()) {
    throw new Error('AI Advisor direct client streaming requires the Desktop shell.');
  }

  let targetStreamId: string | null = null;
  const buffered: AdvisorStreamEventPayload[] = [];
  let disposed = false;

  const unlisten: UnlistenFn = await listen<AdvisorStreamEventPayload>(
    'advisor-stream-event',
    (event) => {
      if (disposed) return;
      const payloadItem = event.payload;
      if (!targetStreamId) {
        buffered.push(payloadItem);
        return;
      }
      if (payloadItem.streamId === targetStreamId) {
        onEvent(payloadItem);
      }
    },
  );

  try {
    const streamId = await invokeNativeTauri<string>(command, payload);
    targetStreamId = streamId;
    for (const item of buffered) {
      if (item.streamId === streamId) {
        onEvent(item);
      }
    }
    buffered.length = 0;
    return {
      streamId,
      dispose: () => {
        disposed = true;
        unlisten();
      },
    };
  } catch (err) {
    disposed = true;
    unlisten();
    throw err;
  }
}

export const advisorApi = {
  isSupported: (): boolean => isNativeTauriRuntime(),

  listBackends: async (): Promise<AdvisorBackendDto[]> => {
    if (!isNativeTauriRuntime()) return [];
    return invokeNativeTauri<AdvisorBackendDto[]>('advisor_list_backends');
  },

  pickClientConfigFile: async (): Promise<string | null> => {
    if (!isNativeTauriRuntime()) return null;
    const selected = await openDialog({
      multiple: false,
      directory: false,
      filters: [
        { name: 'AI Client Config', extensions: ['toml', 'json'] },
      ],
    });
    if (typeof selected === 'string') return selected;
    return null;
  },

  pickCliExecutable: async (): Promise<string | null> => {
    if (!isNativeTauriRuntime()) return null;
    const selected = await openDialog({
      multiple: false,
      directory: false,
    });
    if (typeof selected === 'string') return selected;
    return null;
  },

  registerCliPath: async (
    cliKind: string,
    path: string,
    label?: string | null,
  ): Promise<AdvisorBackendDto> => {
    return invokeNativeTauri<AdvisorBackendDto>('advisor_register_cli_path', {
      cliKind,
      path: path.trim(),
      label: label?.trim() || null,
    });
  },

  importClientFile: async (
    path: string,
    label?: string | null,
  ): Promise<AdvisorBackendDto> => {
    return invokeNativeTauri<AdvisorBackendDto>('advisor_import_client_file', {
      path,
      label: label?.trim() || null,
    });
  },

  removeClientFile: async (id: string): Promise<void> => {
    return invokeNativeTauri<void>('advisor_remove_client_file', { id });
  },

  testConnection: async (
    backendId: string,
    modelId: string,
  ): Promise<AdvisorTestResultDto> => {
    return invokeNativeTauri<AdvisorTestResultDto>('advisor_test_connection', {
      backendId,
      modelId,
    });
  },

  streamChat: async (
    request: AdvisorStreamRequest,
    onEvent: (ev: AdvisorStreamEventPayload) => void,
  ): Promise<{ streamId: string; dispose: () => void }> =>
    startBufferedAdvisorStream('advisor_stream_chat', { request }, onEvent),

  abortStream: async (streamId: string): Promise<boolean> => {
    if (!isNativeTauriRuntime()) return false;
    return invokeNativeTauri<boolean>('advisor_abort_stream', { streamId });
  },

  launchSessionResume: async (
    client: string,
    sessionId: string,
    workspacePath?: string | null,
  ): Promise<void> => {
    if (!isNativeTauriRuntime()) {
      throw new Error('Launching native terminal requires Desktop mode.');
    }
    return invokeNativeTauri<void>('advisor_launch_session_resume', {
      client,
      sessionId,
      workspacePath: workspacePath ?? null,
    });
  },

  discoverWorkflowClients: async (): Promise<WorkflowDiscoveredClientDto[]> => {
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
