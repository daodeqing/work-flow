export type RemoteServerRole =
  | 'builder_heavy'
  | 'builder_fast'
  | 'relay_edge'
  | 'lightweight';

export type RemoteAuthMode = 'password' | 'key_file' | 'key_inline';

export interface RemoteHostProbeDto {
  osPretty: string;
  arch: string;
  cpuCores: number;
  memTotalMb: number;
  memAvailMb: number;
  diskAvailGb: number;
  hasRust: boolean;
  hasNode: boolean;
  hasPnpm: boolean;
  hasSccache: boolean;
  hasLld: boolean;
  hasXwin: boolean;
  runnerServiceActive: boolean;
  relayServiceActive: boolean;
  recommendedRole: RemoteServerRole | string;
  capabilityWarning: string | null;
  latencyMs: number;
  probedAt: string;
}

export interface RemoteServerSummaryDto {
  id: string;
  name: string;
  host: string;
  port: number;
  username: string;
  role: RemoteServerRole;
  authMode: RemoteAuthMode;
  keyPath: string | null;
  isDefaultBuilder: boolean;
  hostKeyFingerprint: string | null;
  hasPassword: boolean;
  hasPrivateKey: boolean;
  hasPassphrase: boolean;
  lastProbe: RemoteHostProbeDto | null;
  notes: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface RemoteServerUpsertInput {
  id?: string | null;
  name: string;
  host: string;
  port?: number;
  username: string;
  role?: RemoteServerRole;
  authMode?: RemoteAuthMode;
  password?: string | null;
  keyPath?: string | null;
  privateKeyPem?: string | null;
  passphrase?: string | null;
  isDefaultBuilder?: boolean;
  clearPassword?: boolean;
  clearPrivateKey?: boolean;
  clearPassphrase?: boolean;
  resetHostFingerprint?: boolean;
  notes?: string | null;
}

export interface SshConfigImportCandidateDto {
  alias: string;
  host: string;
  port: number;
  username: string;
  keyPath: string | null;
}

export interface RemoteOpResultDto {
  ok: boolean;
  jobId: string;
  exitCode: number | null;
  needsHostKeyTrust: boolean;
  observedFingerprint: string | null;
  observedKeyType: string | null;
  hostKeyMismatch: boolean;
  probe: RemoteHostProbeDto | null;
  message: string;
  outputExcerpt: string;
}

export interface RemoteLogEventPayload {
  jobId: string;
  serverId: string;
  stream: 'stdout' | 'stderr' | 'status' | 'error' | 'done' | string;
  line: string;
}

export interface GitHubArtifactItemDto {
  id: number;
  name: string;
  size_in_bytes: number;
  expired: boolean;
  archive_download_url: string;
  created_at: string | null;
}

export interface GitHubActionsRunItemDto {
  id: number;
  name: string;
  display_title: string | null;
  status: string;
  conclusion: string | null;
  head_branch: string | null;
  head_sha: string | null;
  html_url: string;
  created_at: string;
  updated_at: string;
  artifacts: GitHubArtifactItemDto[];
}

export interface DispatchWorkflowRequest {
  workflow_file?: string;
  git_ref?: string;
  try_xwin?: boolean;
  build_relay?: boolean;
}

export interface GitHubWorkflowDispatchDto {
  dispatched: boolean;
  workflow_file: string;
  git_ref: string;
  message: string;
}
