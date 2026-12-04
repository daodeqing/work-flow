import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import {
  invokeNativeTauri,
  isNativeTauriRuntime,
  requestJson,
  resolveHubBaseUrl,
} from './client';
import type {
  DispatchWorkflowRequest,
  GitHubActionsRunItemDto,
  GitHubWorkflowDispatchDto,
  RemoteLogEventPayload,
  RemoteOpResultDto,
  RemoteServerSummaryDto,
  RemoteServerUpsertInput,
  SshConfigImportCandidateDto,
} from '../types/remoteServers';

function assertDesktopRuntime(): void {
  if (!isNativeTauriRuntime()) {
    throw new Error('远程服务器 SSH 控制仅支持桌面端安全沙箱运行。');
  }
}

export const remoteServersApi = {
  isSupported: (): boolean => isNativeTauriRuntime(),

  listServers: async (): Promise<RemoteServerSummaryDto[]> => {
    if (!isNativeTauriRuntime()) return [];
    return invokeNativeTauri<RemoteServerSummaryDto[]>('remote_servers_list');
  },

  upsertServer: async (
    input: RemoteServerUpsertInput,
  ): Promise<RemoteServerSummaryDto> => {
    assertDesktopRuntime();
    return invokeNativeTauri<RemoteServerSummaryDto>('remote_servers_upsert', {
      input,
    });
  },

  deleteServer: async (serverId: string): Promise<boolean> => {
    assertDesktopRuntime();
    return invokeNativeTauri<boolean>('remote_servers_delete', { serverId });
  },

  importSshConfig: async (): Promise<SshConfigImportCandidateDto[]> => {
    assertDesktopRuntime();
    return invokeNativeTauri<SshConfigImportCandidateDto[]>(
      'remote_servers_import_ssh_config',
    );
  },

  pickPrivateKeyFile: async (): Promise<string | null> => {
    if (!isNativeTauriRuntime()) return null;
    const selected = await openDialog({
      multiple: false,
      directory: false,
    });
    return typeof selected === 'string' ? selected : null;
  },

  pickBinaryFile: async (): Promise<string | null> => {
    if (!isNativeTauriRuntime()) return null;
    const selected = await openDialog({
      multiple: false,
      directory: false,
    });
    return typeof selected === 'string' ? selected : null;
  },

  pickRepoDirectory: async (): Promise<string | null> => {
    if (!isNativeTauriRuntime()) return null;
    const selected = await openDialog({
      multiple: false,
      directory: true,
    });
    return typeof selected === 'string' ? selected : null;
  },

  probeServer: async (
    serverId: string,
    trustHostKey = false,
  ): Promise<RemoteOpResultDto> => {
    assertDesktopRuntime();
    return invokeNativeTauri<RemoteOpResultDto>('remote_servers_probe', {
      serverId,
      trustHostKey,
    });
  },

  bootstrapRunner: async (params: {
    serverId: string;
    repoSlug: string;
    runnerRole?: string;
    runnerName?: string;
    installXwin?: boolean;
    manualRegistrationToken?: string;
    trustHostKey?: boolean;
  }): Promise<RemoteOpResultDto> => {
    assertDesktopRuntime();
    return invokeNativeTauri<RemoteOpResultDto>('remote_servers_bootstrap_runner', {
      serverId: params.serverId,
      repoSlug: params.repoSlug,
      runnerRole: params.runnerRole ?? null,
      runnerName: params.runnerName ?? null,
      installXwin: params.installXwin ?? false,
      manualRegistrationToken: params.manualRegistrationToken ?? null,
      hubBaseUrl: await resolveHubBaseUrl(),
      trustHostKey: params.trustHostKey ?? false,
    });
  },

  deployRelay: async (params: {
    serverId: string;
    relayBinaryPath: string;
    listenPort?: number;
    relayToken?: string;
    trustHostKey?: boolean;
  }): Promise<RemoteOpResultDto> => {
    assertDesktopRuntime();
    return invokeNativeTauri<RemoteOpResultDto>('remote_servers_deploy_relay', {
      serverId: params.serverId,
      relayBinaryPath: params.relayBinaryPath,
      listenPort: params.listenPort ?? 18421,
      relayToken: params.relayToken ?? null,
      trustHostKey: params.trustHostKey ?? false,
    });
  },

  runVerifyBundle: async (params: {
    serverId: string;
    repoPath: string;
    profile?: 'rust_check' | 'web_build' | 'full_verify';
    trustHostKey?: boolean;
  }): Promise<RemoteOpResultDto> => {
    assertDesktopRuntime();
    return invokeNativeTauri<RemoteOpResultDto>('remote_servers_run_verify_bundle', {
      serverId: params.serverId,
      repoPath: params.repoPath,
      profile: params.profile ?? 'rust_check',
      trustHostKey: params.trustHostKey ?? false,
    });
  },

  diskGc: async (
    serverId: string,
    trustHostKey = false,
  ): Promise<RemoteOpResultDto> => {
    assertDesktopRuntime();
    return invokeNativeTauri<RemoteOpResultDto>('remote_servers_disk_gc', {
      serverId,
      trustHostKey,
    });
  },

  abortJob: async (jobId: string): Promise<boolean> => {
    if (!isNativeTauriRuntime()) return false;
    return invokeNativeTauri<boolean>('remote_servers_abort_job', { jobId });
  },

  openSshTerminal: async (serverId: string): Promise<void> => {
    assertDesktopRuntime();
    return invokeNativeTauri<void>('remote_servers_open_ssh_terminal', {
      serverId,
    });
  },

  listenLogs: async (
    onLog: (ev: RemoteLogEventPayload) => void,
  ): Promise<UnlistenFn> => {
    if (!isNativeTauriRuntime()) return () => undefined;
    return listen<RemoteLogEventPayload>('remote-server-log', (event) => {
      onLog(event.payload);
    });
  },

  // Hub GitHub Actions helpers
  listActionsRuns: (
    ownerRepo: string,
    branch?: string,
    limit = 6,
  ): Promise<GitHubActionsRunItemDto[]> => {
    const [owner, repo] = ownerRepo.split('/');
    const q = new URLSearchParams();
    if (branch) q.set('branch', branch);
    q.set('limit', String(limit));
    return requestJson<GitHubActionsRunItemDto[]>(
      `/api/v1/github/repos/${encodeURIComponent(owner)}/${encodeURIComponent(repo)}/actions/runs?${q.toString()}`,
    );
  },

  dispatchWorkflow: (
    ownerRepo: string,
    body: DispatchWorkflowRequest,
  ): Promise<GitHubWorkflowDispatchDto> => {
    const [owner, repo] = ownerRepo.split('/');
    return requestJson<GitHubWorkflowDispatchDto>(
      `/api/v1/github/repos/${encodeURIComponent(owner)}/${encodeURIComponent(repo)}/actions/dispatch`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    );
  },
};
