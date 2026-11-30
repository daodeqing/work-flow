import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { invokeNativeTauri, isNativeTauriRuntime } from './client';
import type {
  AdvisorBackendDto,
  AdvisorStreamEventPayload,
  AdvisorStreamRequest,
  AdvisorTestResultDto,
  LaunchWorktreeCliRequest,
  PipelineReadonlyReviewRequest,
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

  runReadonlyReview: async (
    request: PipelineReadonlyReviewRequest,
    onEvent: (ev: AdvisorStreamEventPayload) => void,
  ): Promise<{ streamId: string; dispose: () => void }> =>
    startBufferedAdvisorStream('pipeline_run_readonly_review', { request }, onEvent),

  runShadowReview: async (
    request: PipelineReadonlyReviewRequest,
    onEvent: (ev: AdvisorStreamEventPayload) => void,
  ): Promise<{ streamId: string; dispose: () => void }> =>
    startBufferedAdvisorStream('pipeline_run_shadow_review', { request }, onEvent),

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

  launchWorktreeCli: async (params: LaunchWorktreeCliRequest): Promise<string> => {
    if (!isNativeTauriRuntime()) {
      throw new Error('Launching native terminal requires Desktop mode.');
    }
    return invokeNativeTauri<string>('pipeline_launch_worktree_cli', {
      client: params.client,
      worktreePath: params.worktreePath,
      sessionId: params.sessionId?.trim() || null,
      modelId: params.modelId?.trim() || null,
      reasoningEffort: params.reasoningEffort?.trim() || null,
    });
  },
};
