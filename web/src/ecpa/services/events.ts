import { listen as nativeListen } from '@tauri-apps/api/event';
import { isTauri } from './platform';
import type { CoreStatus } from './coreLifecycle';
import type { AppUpdateTask } from './appUpdates';
import type { CoreInstallTask } from './coreVersions';
import type { CodexSessionRepairProgress } from './codexSessionState';
import type { AgentUsageSyncProgress, AgentUsageSyncResult } from './agentUsage';

type Handler<T> = (event: { payload: T }) => void;

function safeListen<T>(event: string, handler: Handler<T>): Promise<() => void> {
  if (!isTauri()) {
    return Promise.resolve(() => {});
  }
  return nativeListen<T>(event, handler).catch(() => () => {});
}

export type ConfigFilesChangedPayload = {
  affectsCoreConfig?: boolean;
};

export const onCoreStatusChanged = (handler: Handler<CoreStatus>): Promise<() => void> => safeListen('core-status-changed', handler);
export const onAppUpdateProgress = (handler: Handler<AppUpdateTask>): Promise<() => void> => safeListen('app-update-progress', handler);
export const onCoreInstallProgress = (handler: Handler<CoreInstallTask>): Promise<() => void> => safeListen('core-install-progress', handler);
export const onCodexSessionRepairProgress = (handler: Handler<CodexSessionRepairProgress>): Promise<() => void> => safeListen('codex-session-repair-progress', handler);
export const onConfigFilesChanged = (handler: Handler<ConfigFilesChangedPayload | null | undefined>): Promise<() => void> =>
  safeListen('config-files-changed', handler);
export const onUsageRecordsUpdated = (handler: () => void): Promise<() => void> => safeListen('usage-records-updated', () => handler());
export const onAgentUsageSyncProgress = (handler: Handler<AgentUsageSyncProgress>): Promise<() => void> => safeListen('agent-usage-sync-progress', handler);
export const onAgentUsageSynced = (handler: Handler<AgentUsageSyncResult | null>): Promise<() => void> => safeListen('agent-usage-synced', handler);
export const onWindowsCloseRequested = (handler: () => void): Promise<() => void> => safeListen('windows-close-requested', () => handler());
