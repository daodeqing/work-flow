import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  Cloud,
  Copy,
  Download,
  ExternalLink,
  FolderOpen,
  HardDrive,
  KeyRound,
  Lock,
  Play,
  Plus,
  RefreshCw,
  Rocket,
  Server,
  ShieldAlert,
  ShieldCheck,
  Square,
  Terminal,
  Trash2,
  X,
} from 'lucide-react';
import { toast } from 'sonner';
import { openExternalUrl } from '../../api/client';
import { remoteServersApi } from '../../api/remoteServers';
import { Button } from '../ui/Button';
import { SkeletonCard } from '../ui/Skeleton';
import { useFieldShake } from '../../hooks/useFieldShake';
import { useI18n } from '../../i18n';
import type {
  GitHubActionsRunItemDto,
  RemoteAuthMode,
  RemoteLogEventPayload,
  RemoteOpResultDto,
  RemoteServerRole,
  RemoteServerSummaryDto,
  SshConfigImportCandidateDto,
} from '../../types/remoteServers';

interface RemoteServersCardProps {
  defaultRepoSlug?: string;
  onNotice: (msg: string) => void;
}

const ROLE_META: Record<
  RemoteServerRole,
  { zh: string; en: string; cls: string }
> = {
  builder_heavy: {
    zh: '主力编译机',
    en: 'Heavy Builder',
    cls: 'border-[#BFDBFE] bg-[#EFF6FF] text-[#1D4ED8]',
  },
  builder_fast: {
    zh: '并发前端机',
    en: 'Web Builder',
    cls: 'border-[#DDD6FE] bg-[#F5F3FF] text-[#6D28D9]',
  },
  relay_edge: {
    zh: 'Relay 边缘机',
    en: 'Relay Edge',
    cls: 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]',
  },
  lightweight: {
    zh: '轻量节点',
    en: 'Lightweight',
    cls: 'border-[#FDE68A] bg-[#FFFBEB] text-[#B45309]',
  },
};

export function RemoteServersCard({
  defaultRepoSlug = '',
  onNotice,
}: RemoteServersCardProps) {
  const { tx } = useI18n();
  const supported = remoteServersApi.isSupported();
  const [servers, setServers] = useState<RemoteServerSummaryDto[]>([]);
  const [loading, setLoading] = useState(false);

  // Add / Edit server form state
  const [formOpen, setFormOpen] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [name, setName] = useState('');
  const [host, setHost] = useState('');
  const [port, setPort] = useState('22');
  const [username, setUsername] = useState('root');
  const [role, setRole] = useState<RemoteServerRole>('builder_heavy');
  const [authMode, setAuthMode] = useState<RemoteAuthMode>('password');
  const [password, setPassword] = useState('');
  const [keyPath, setKeyPath] = useState('');
  const [privateKeyPem, setPrivateKeyPem] = useState('');
  const [passphrase, setPassphrase] = useState('');
  const [isDefaultBuilder, setIsDefaultBuilder] = useState(false);
  const [notes, setNotes] = useState('');
  const [saving, setSaving] = useState(false);

  // SSH config import
  const [sshCandidates, setSshCandidates] = useState<SshConfigImportCandidateDto[]>([]);

  // Per-server action & TOFU trust state
  const [busyServerId, setBusyServerId] = useState<string | null>(null);
  const [activeJobId, setActiveJobId] = useState<string | null>(null);
  const [pendingTrust, setPendingTrust] = useState<{
    serverId: string;
    fingerprint: string;
    keyType: string;
    op: 'probe' | 'runner' | 'relay' | 'verify' | 'gc';
  } | null>(null);

  // Focused action drawer per server
  const [opDrawer, setOpDrawer] = useState<{
    serverId: string;
    kind: 'runner' | 'relay' | 'verify';
  } | null>(null);
  const [repoSlugInput, setRepoSlugInput] = useState(defaultRepoSlug);
  const [runnerRoleInput, setRunnerRoleInput] = useState<'builder_heavy' | 'builder_fast'>(
    'builder_heavy',
  );
  const [installXwinInput, setInstallXwinInput] = useState(false);
  const [manualRegToken, setManualRegToken] = useState('');
  const [relayBinPath, setRelayBinPath] = useState(
    'target/x86_64-unknown-linux-musl/release/wp-relay',
  );
  const [relayPortInput, setRelayPortInput] = useState('18421');
  const [relayTokenInput, setRelayTokenInput] = useState('');
  const [verifyRepoPath, setVerifyRepoPath] = useState('.');
  const [verifyProfile, setVerifyProfile] = useState<'rust_check' | 'web_build' | 'full_verify'>(
    'rust_check',
  );

  // Live SSH log viewer (collapsed until first run)
  const [logs, setLogs] = useState<RemoteLogEventPayload[]>([]);
  const [logOpen, setLogOpen] = useState(false);
  const [lastOpMsg, setLastOpMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const logEndRef = useRef<HTMLDivElement | null>(null);

  // Cloud GitHub Actions status (strictly on-demand, zero polling!)
  const [cloudRepo, setCloudRepo] = useState(defaultRepoSlug);
  const [actionsRuns, setActionsRuns] = useState<GitHubActionsRunItemDto[]>([]);
  const [loadingRuns, setLoadingRuns] = useState(false);
  const [dispatchingBuild, setDispatchingBuild] = useState(false);

  const { fieldClass, triggerError, clearError, clearAll } = useFieldShake<
    | 'name'
    | 'host'
    | 'port'
    | 'username'
    | 'password'
    | 'keyPath'
    | 'privateKeyPem'
    | 'repoSlug'
    | 'relayBinPath'
    | 'cloudRepo'
  >();

  const loadServers = useCallback(async () => {
    if (!supported) return;
    setLoading(true);
    try {
      const items = await remoteServersApi.listServers();
      setServers(items);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('读取服务器失败', 'Failed loading servers'));
    } finally {
      setLoading(false);
    }
  }, [supported, tx]);

  useEffect(() => {
    void loadServers();
  }, [loadServers]);

  useEffect(() => {
    if (defaultRepoSlug && !repoSlugInput) setRepoSlugInput(defaultRepoSlug);
    if (defaultRepoSlug && !cloudRepo) setCloudRepo(defaultRepoSlug);
  }, [cloudRepo, defaultRepoSlug, repoSlugInput]);

  useEffect(() => {
    if (!supported) return;
    let dispose: (() => void) | undefined;
    void remoteServersApi
      .listenLogs((ev) => {
        if (ev.stream === 'done') {
          setActiveJobId((cur) => (cur === ev.jobId ? null : cur));
          return;
        }
        setActiveJobId(ev.jobId);
        setLogOpen(true);
        setLogs((prev) => [...prev.slice(-240), ev]);
      })
      .then((fn) => {
        dispose = fn;
      });
    return () => {
      dispose?.();
    };
  }, [supported]);

  useEffect(() => {
    if (logOpen) {
      logEndRef.current?.scrollIntoView({ block: 'nearest' });
    }
  }, [logs.length, logOpen]);

  const resetForm = () => {
    setEditingId(null);
    setName('');
    setHost('');
    setPort('22');
    setUsername('ubuntu');
    setRole('builder_heavy');
    setAuthMode('password');
    setPassword('');
    setKeyPath('');
    setPrivateKeyPem('');
    setPassphrase('');
    setIsDefaultBuilder(false);
    setNotes('');
    clearAll();
  };

  const openEditForm = (s: RemoteServerSummaryDto) => {
    clearAll();
    setEditingId(s.id);
    setName(s.name);
    setHost(s.host);
    setPort(String(s.port));
    setUsername(s.username);
    setRole(s.role);
    setAuthMode(s.authMode);
    setPassword('');
    setKeyPath(s.keyPath ?? '');
    setPrivateKeyPem('');
    setPassphrase('');
    setIsDefaultBuilder(s.isDefaultBuilder);
    setNotes(s.notes ?? '');
    setFormOpen(true);
  };

  const handleSaveServer = async (e: FormEvent) => {
    e.preventDefault();
    const editingTarget = editingId ? servers.find((s) => s.id === editingId) ?? null : null;
    const errs: string[] = [];

    if (!name.trim()) {
      const m = tx('请输入节点名称', 'Server label is required');
      triggerError('name', m);
      errs.push(m);
    }
    if (!host.trim()) {
      const m = tx('请输入 IP 或主机名', 'Host is required');
      triggerError('host', m);
      errs.push(m);
    }
    const rawPort = port.trim();
    const parsedPort = Number.parseInt(rawPort, 10);
    if (!rawPort || !/^\d+$/.test(rawPort) || !Number.isFinite(parsedPort) || parsedPort < 1 || parsedPort > 65535) {
      const m = tx('SSH 端口须为 1–65535 的整数', 'SSH port must be 1–65535');
      triggerError('port', m);
      errs.push(m);
    }
    if (!username.trim()) {
      const m = tx('请输入登录账号', 'Username is required');
      triggerError('username', m);
      errs.push(m);
    }
    if (authMode === 'password' && !password && !editingTarget?.hasPassword) {
      const m = tx('请输入 SSH 登录密码', 'SSH password is required');
      triggerError('password', m);
      errs.push(m);
    } else if (authMode === 'key_file' && !keyPath.trim()) {
      const m = tx('请输入或选择私钥文件路径', 'Private key path is required');
      triggerError('keyPath', m);
      errs.push(m);
    } else if (authMode === 'key_inline' && !privateKeyPem.trim() && !editingTarget?.hasPrivateKey) {
      const m = tx('请粘贴 OpenSSH / PEM 私钥正文', 'Private key PEM is required');
      triggerError('privateKeyPem', m);
      errs.push(m);
    }

    if (errs.length > 0) {
      toast.error(errs[0]);
      return;
    }

    setSaving(true);
    try {
      await remoteServersApi.upsertServer({
        id: editingId,
        name: name.trim(),
        host: host.trim(),
        port: parsedPort,
        username: username.trim(),
        role,
        authMode,
        password: password || undefined,
        keyPath: keyPath.trim() || undefined,
        privateKeyPem: privateKeyPem.trim() || undefined,
        passphrase: passphrase || undefined,
        isDefaultBuilder,
        notes: notes.trim() || undefined,
      });
      await loadServers();
      setFormOpen(false);
      resetForm();
      onNotice(tx('已加密保存服务器凭据', 'Saved server profile (DPAPI encrypted)'));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('保存失败', 'Save failed'));
    } finally {
      setSaving(false);
    }
  };

  const handleImportSshConfig = async () => {
    try {
      const list = await remoteServersApi.importSshConfig();
      if (list.length === 0) {
        onNotice(tx('未在 ~/.ssh/config 发现可导入主机', 'No hosts found in ~/.ssh/config'));
      }
      setSshCandidates(list);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('导入失败', 'Import failed'));
    }
  };

  const handleOpOutcome = async (
    serverId: string,
    op: 'probe' | 'runner' | 'relay' | 'verify' | 'gc',
    res: RemoteOpResultDto,
  ) => {
    setLastOpMsg({ ok: res.ok, text: res.message });
    if (res.needsHostKeyTrust && res.observedFingerprint) {
      setPendingTrust({
        serverId,
        fingerprint: res.observedFingerprint,
        keyType: res.observedKeyType ?? 'ssh',
        op,
      });
      return;
    }
    if (res.hostKeyMismatch) {
      toast.error(res.message);
      return;
    }
    if (res.ok) {
      toast.success(res.message);
    } else {
      toast.error(res.message);
    }
    await loadServers();
  };

  const runProbe = async (serverId: string, trustHostKey = false) => {
    setBusyServerId(serverId);
    setPendingTrust(null);
    try {
      const res = await remoteServersApi.probeServer(serverId, trustHostKey);
      await handleOpOutcome(serverId, 'probe', res);
    } catch (err) {
      const msg = err instanceof Error ? err.message : tx('探活失败', 'Probe failed');
      setLastOpMsg({ ok: false, text: msg });
      toast.error(msg);
    } finally {
      setBusyServerId(null);
    }
  };

  const runBootstrapRunner = async (serverId: string, trustHostKey = false) => {
    if (!repoSlugInput.trim()) {
      const msg = tx('请填写 owner/repo 仓库标识', 'Enter owner/repo slug');
      triggerError('repoSlug', msg);
      toast.error(msg);
      return;
    }
    setBusyServerId(serverId);
    setPendingTrust(null);
    setLogs([]);
    setLogOpen(true);
    try {
      const res = await remoteServersApi.bootstrapRunner({
        serverId,
        repoSlug: repoSlugInput.trim(),
        runnerRole: runnerRoleInput,
        installXwin: installXwinInput,
        manualRegistrationToken: manualRegToken.trim() || undefined,
        trustHostKey,
      });
      setManualRegToken('');
      clearError('repoSlug');
      await handleOpOutcome(serverId, 'runner', res);
    } catch (err) {
      const msg = err instanceof Error ? err.message : tx('部署 Runner 失败', 'Bootstrap failed');
      setLastOpMsg({ ok: false, text: msg });
      toast.error(msg);
    } finally {
      setBusyServerId(null);
      setActiveJobId(null);
    }
  };

  const runDeployRelay = async (serverId: string, trustHostKey = false) => {
    if (!relayBinPath.trim()) {
      const msg = tx('请选择 wp-relay musl 二进制路径', 'Select wp-relay musl binary');
      triggerError('relayBinPath', msg);
      toast.error(msg);
      return;
    }
    setBusyServerId(serverId);
    setPendingTrust(null);
    setLogs([]);
    setLogOpen(true);
    try {
      const p = Number.parseInt(relayPortInput, 10);
      const res = await remoteServersApi.deployRelay({
        serverId,
        relayBinaryPath: relayBinPath.trim(),
        listenPort: Number.isFinite(p) && p > 0 ? p : 18421,
        relayToken: relayTokenInput.trim() || undefined,
        trustHostKey,
      });
      clearError('relayBinPath');
      await handleOpOutcome(serverId, 'relay', res);
    } catch (err) {
      const msg = err instanceof Error ? err.message : tx('部署 Relay 失败', 'Relay deploy failed');
      setLastOpMsg({ ok: false, text: msg });
      toast.error(msg);
    } finally {
      setBusyServerId(null);
      setActiveJobId(null);
    }
  };

  const runVerifyBundle = async (serverId: string, trustHostKey = false) => {
    setBusyServerId(serverId);
    setPendingTrust(null);
    setLogs([]);
    setLogOpen(true);
    try {
      const res = await remoteServersApi.runVerifyBundle({
        serverId,
        repoPath: verifyRepoPath.trim() || '.',
        profile: verifyProfile,
        trustHostKey,
      });
      await handleOpOutcome(serverId, 'verify', res);
    } catch (err) {
      const msg = err instanceof Error ? err.message : tx('远端校验失败', 'Remote verify failed');
      setLastOpMsg({ ok: false, text: msg });
      toast.error(msg);
    } finally {
      setBusyServerId(null);
      setActiveJobId(null);
    }
  };

  const runDiskGc = async (serverId: string, trustHostKey = false) => {
    setBusyServerId(serverId);
    setPendingTrust(null);
    try {
      const res = await remoteServersApi.diskGc(serverId, trustHostKey);
      await handleOpOutcome(serverId, 'gc', res);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('清理失败', 'GC failed'));
    } finally {
      setBusyServerId(null);
    }
  };

  const handleConfirmTrust = async () => {
    if (!pendingTrust) return;
    const { serverId, op } = pendingTrust;
    if (op === 'probe') await runProbe(serverId, true);
    else if (op === 'runner') await runBootstrapRunner(serverId, true);
    else if (op === 'relay') await runDeployRelay(serverId, true);
    else if (op === 'verify') await runVerifyBundle(serverId, true);
    else await runDiskGc(serverId, true);
  };

  const handleFetchCloudRuns = async () => {
    if (!cloudRepo.trim().includes('/')) {
      const msg = tx('请输入 owner/repo 格式仓库名', 'Enter owner/repo');
      triggerError('cloudRepo', msg);
      toast.error(msg);
      return;
    }
    setLoadingRuns(true);
    try {
      const runs = await remoteServersApi.listActionsRuns(cloudRepo.trim(), undefined, 6);
      setActionsRuns(runs);
      clearError('cloudRepo');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('查询云端构建失败', 'Failed loading runs'));
    } finally {
      setLoadingRuns(false);
    }
  };

  const handleDispatchReleaseBuild = async () => {
    if (!cloudRepo.trim().includes('/')) {
      const msg = tx('请输入 owner/repo 格式仓库名', 'Enter owner/repo');
      triggerError('cloudRepo', msg);
      toast.error(msg);
      return;
    }
    setDispatchingBuild(true);
    try {
      const res = await remoteServersApi.dispatchWorkflow(cloudRepo.trim(), {
        workflow_file: 'release-build.yml',
        git_ref: 'feat/ecpa-unified-upgrade',
        try_xwin: true,
        build_relay: true,
      });
      clearError('cloudRepo');
      onNotice(res.message);
      await handleFetchCloudRuns();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('触发云端构建失败', 'Dispatch failed'));
    } finally {
      setDispatchingBuild(false);
    }
  };

  const activeEditingHasSavedSecret = useMemo(() => {
    if (!editingId) return null;
    return servers.find((s) => s.id === editingId) ?? null;
  }, [editingId, servers]);

  return (
    <section
      data-testid="settings-remote-servers-card"
      className="stagger-card surface-card rounded-2xl p-6 space-y-5"
    >
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="space-y-1">
          <div className="flex flex-wrap items-center gap-2">
            <Cloud className="h-4.5 w-4.5 text-[#2563EB]" />
            <h2 className="text-[16px] font-semibold text-[#0F172A]">
              {tx('云端编译节点与远程服务器', 'Cloud Build Nodes & Remote Servers')}
            </h2>
            <span className="inline-flex items-center gap-1 rounded-full border border-[#A7F3D0] bg-[#ECFDF5] px-2.5 py-0.5 text-[11px] font-semibold text-[#047857]">
              <Lock className="h-3 w-3" />
              <span>{tx('DPAPI 零明文加密', 'DPAPI Zero-Plaintext')}</span>
            </span>
          </div>
          <p className="text-[12.5px] text-[#64748B]">
            {tx(
              '绑定编译机或 Relay 边缘节点（账号密码 / 私钥文件 / 私钥正文），一键部署 GitHub Runner 与拉取云端编译产物。',
              'Bind remote build or relay servers (password, key file, or inline PEM) to bootstrap runners and pull cloud builds.',
            )}
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {supported && (
            <>
              <Button
                type="button"
                variant="secondary"
                size="sm"
                leadingIcon={<Download className="h-3.5 w-3.5" />}
                onClick={() => void handleImportSshConfig()}
              >
                {tx('导入 SSH', 'Import SSH')}
              </Button>
              <Button
                type="button"
                data-testid="remote-server-add-btn"
                variant="primary"
                size="sm"
                leadingIcon={<Plus className="h-3.5 w-3.5" />}
                onClick={() => {
                  if (formOpen && !editingId) {
                    setFormOpen(false);
                  } else {
                    resetForm();
                    setFormOpen(true);
                  }
                }}
              >
                {tx('新增节点', 'Add Node')}
              </Button>
            </>
          )}
        </div>
      </div>

      {!supported && (
        <div className="rounded-xl border border-[#FDE68A] bg-[#FFFBEB] px-3.5 py-2.5 text-[12.5px] text-[#92400E]">
          {tx(
            '当前为纯浏览器会话；SSH 连接与本机 DPAPI 凭据加密仅在 Work Flow 桌面端运行。',
            'Remote SSH control and DPAPI secret encryption are available inside the Work Flow desktop app.',
          )}
        </div>
      )}

      {/* ~/.ssh/config Import Candidates */}
      {sshCandidates.length > 0 && (
        <div className="panel-enter rounded-xl border border-[#DBEAFE] bg-[#F5F9FF] p-3.5 space-y-2">
          <div className="flex items-center justify-between text-[12px] font-semibold text-[#1D4ED8]">
            <span>{tx('~/.ssh/config 候选主机', 'SSH Config Hosts')}</span>
            <button
              type="button"
              onClick={() => setSshCandidates([])}
              className="rounded p-0.5 text-[#64748B] hover:text-[#0F172A]"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
          <div className="flex flex-wrap gap-2">
            {sshCandidates.map((c) => (
              <button
                key={`${c.alias}-${c.host}`}
                type="button"
                onClick={() => {
                  resetForm();
                  setName(c.alias);
                  setHost(c.host);
                  setPort(String(c.port));
                  setUsername(c.username);
                  if (c.keyPath) {
                    setAuthMode('key_file');
                    setKeyPath(c.keyPath);
                  }
                  setFormOpen(true);
                  setSshCandidates([]);
                }}
                className="rounded-lg border border-[#BFDBFE] bg-white px-2.5 py-1 text-[12px] font-medium text-[#0F172A] hover:border-[#2563EB]"
              >
                {c.alias} ({c.username}@{c.host}:{c.port})
              </button>
            ))}
          </div>
        </div>
      )}

      {/* TOFU Host Key Verification Prompt */}
      {pendingTrust && (
        <div className="panel-enter rounded-xl border border-[#FDE68A] bg-[#FFFBEB] p-4 flex flex-wrap items-center justify-between gap-3">
          <div className="space-y-1 min-w-0">
            <div className="flex items-center gap-1.5 text-[13px] font-semibold text-[#92400E]">
              <ShieldAlert className="h-4 w-4 shrink-0 text-[#D97706]" />
              <span>{tx('首次连接 TOFU 指纹确认', 'Confirm SSH Host Key (TOFU)')}</span>
            </div>
            <div className="font-mono text-[12px] text-[#78350F] break-all">
              {pendingTrust.keyType} · {pendingTrust.fingerprint}
            </div>
          </div>
          <div className="flex items-center gap-2 shrink-0">
            <Button
              size="xs"
              variant="primary"
              onClick={() => void handleConfirmTrust()}
            >
              {tx('信任并继续', 'Trust & Continue')}
            </Button>
            <Button
              size="xs"
              variant="ghost"
              onClick={() => setPendingTrust(null)}
            >
              {tx('取消', 'Cancel')}
            </Button>
          </div>
        </div>
      )}

      {lastOpMsg && (
        <div
          className={`rounded-xl border px-3.5 py-2 text-[12.5px] flex items-center gap-2 ${
            lastOpMsg.ok
              ? 'border-[#A7F3D0] bg-[#ECFDF5] text-[#065F46]'
              : 'border-[#FECDD3] bg-[#FFF1F2] text-[#9F1239]'
          }`}
        >
          {lastOpMsg.ok ? (
            <CheckCircle2 className="h-4 w-4 shrink-0 text-[#059669]" />
          ) : (
            <AlertTriangle className="h-4 w-4 shrink-0 text-[#E11D48]" />
          )}
          <span className="truncate">{lastOpMsg.text}</span>
        </div>
      )}

      {/* Add / Edit Server Form */}
      {formOpen && (
        <form
          noValidate
          onSubmit={handleSaveServer}
          className="panel-enter rounded-xl border border-[#DCE4F0] bg-[#FAFBFD] p-4 space-y-3.5"
        >
          <div className="flex items-center justify-between">
            <span className="text-[13.5px] font-semibold text-[#0F172A]">
              {editingId ? tx('编辑服务器节点', 'Edit Server Node') : tx('绑定新服务器', 'Bind Remote Server')}
            </span>
            <button
              type="button"
              onClick={() => {
                setFormOpen(false);
                resetForm();
              }}
              className="rounded p-1 text-[#64748B] hover:text-[#0F172A]"
            >
              <X className="h-4 w-4" />
            </button>
          </div>

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-5">
            <label className="space-y-1">
              <span className="text-[12px] font-semibold text-[#334155]">{tx('节点名称', 'Label')}</span>
              <input
                type="text"
                value={name}
                onChange={(e) => {
                  setName(e.target.value);
                  clearError('name');
                }}
                placeholder={tx('如: 上海 4C8G 编译机', 'Shanghai 4C8G')}
                className={fieldClass(
                  'name',
                  'rubber-input w-full rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 text-[13px] focus:outline-none',
                )}
              />
            </label>
            <label className="space-y-1">
              <span className="text-[12px] font-semibold text-[#334155]">{tx('IP / 主机名', 'Host')}</span>
              <input
                type="text"
                value={host}
                onChange={(e) => {
                  setHost(e.target.value);
                  clearError('host');
                }}
                placeholder="203.0.113.10"
                className={fieldClass(
                  'host',
                  'rubber-input w-full rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 font-mono text-[13px] focus:outline-none',
                )}
              />
            </label>
            <label className="space-y-1">
              <span className="text-[12px] font-semibold text-[#334155]">{tx('SSH 端口', 'Port')}</span>
              <input
                type="number"
                min={1}
                max={65535}
                value={port}
                onChange={(e) => {
                  setPort(e.target.value);
                  clearError('port');
                }}
                className={fieldClass(
                  'port',
                  'rubber-input w-full rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 font-mono text-[13px] focus:outline-none',
                )}
              />
            </label>
            <label className="space-y-1">
              <span className="text-[12px] font-semibold text-[#334155]">{tx('登录账号', 'Username')}</span>
              <input
                type="text"
                value={username}
                onChange={(e) => {
                  setUsername(e.target.value);
                  clearError('username');
                }}
                placeholder="ubuntu"
                className={fieldClass(
                  'username',
                  'rubber-input w-full rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 font-mono text-[13px] focus:outline-none',
                )}
              />
            </label>
            <label className="space-y-1">
              <span className="text-[12px] font-semibold text-[#334155]">{tx('算力角色', 'Role')}</span>
              <select
                value={role}
                onChange={(e) => setRole(e.target.value as RemoteServerRole)}
                className="w-full rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 text-[13px]"
              >
                <option value="builder_heavy">{tx('主力编译机 (Rust/E2E)', 'Heavy Builder')}</option>
                <option value="builder_fast">{tx('并发前端机 (Web/CI)', 'Web Builder')}</option>
                <option value="relay_edge">{tx('Relay 移动边缘机', 'Relay Edge')}</option>
                <option value="lightweight">{tx('轻量通用节点', 'Lightweight')}</option>
              </select>
            </label>
          </div>

          {/* 3 Auth Modes */}
          <div className="space-y-2 border-t border-[#E5E9F0] pt-3">
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-[12px] font-semibold text-[#334155]">{tx('认证方式', 'Auth Mode')}:</span>
              {(
                [
                  ['password', tx('账号密码', 'Password')],
                  ['key_file', tx('本机私钥文件', 'Key File')],
                  ['key_inline', tx('粘贴私钥正文', 'Inline PEM')],
                ] as [RemoteAuthMode, string][]
              ).map(([m, label]) => (
                <button
                  key={m}
                  type="button"
                  onClick={() => {
                    setAuthMode(m);
                    clearError('password');
                    clearError('keyPath');
                    clearError('privateKeyPem');
                  }}
                  className={`rounded-lg border px-2.5 py-1 text-[12px] font-semibold ${
                    authMode === m
                      ? 'border-[#93C5FD] bg-[#EFF6FF] text-[#1D4ED8]'
                      : 'border-[#D8DEE8] bg-white text-[#475569]'
                  }`}
                >
                  {label}
                </button>
              ))}
            </div>

            {authMode === 'password' && (
              <label className="block space-y-1">
                <span className="text-[12px] font-semibold text-[#334155]">
                  {tx('SSH 登录密码', 'SSH Password')}
                </span>
                <input
                  type="password"
                  value={password}
                  onChange={(e) => {
                    setPassword(e.target.value);
                    clearError('password');
                  }}
                  placeholder={
                    activeEditingHasSavedSecret?.hasPassword
                      ? tx('已 DPAPI 加密保存（留空沿用旧密码）', 'Saved encrypted (leave blank to keep)')
                      : tx('输入密码，保存即本机 DPAPI 加密', 'Enter password')
                  }
                  className={fieldClass(
                    'password',
                    'rubber-input w-full rounded-lg border border-[#D8DEE8] bg-white px-3 py-1.5 font-mono text-[13px] focus:outline-none',
                  )}
                />
              </label>
            )}

            {authMode === 'key_file' && (
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div className="space-y-1">
                  <span className="text-[12px] font-semibold text-[#334155]">
                    {tx('私钥文件路径', 'Private Key Path')}
                  </span>
                  <div className="flex items-center gap-1.5">
                    <input
                      type="text"
                      value={keyPath}
                      onChange={(e) => {
                        setKeyPath(e.target.value);
                        clearError('keyPath');
                      }}
                      placeholder="~/.ssh/id_ed25519"
                      className={fieldClass(
                        'keyPath',
                        'rubber-input min-w-0 flex-1 rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 font-mono text-[12.5px] focus:outline-none',
                      )}
                    />
                    <Button
                      type="button"
                      size="xs"
                      variant="secondary"
                      leadingIcon={<FolderOpen className="h-3.5 w-3.5" />}
                      onClick={() =>
                        void remoteServersApi
                          .pickPrivateKeyFile()
                          .then((p) => {
                            if (p) {
                              setKeyPath(p);
                              clearError('keyPath');
                            }
                          })
                          .catch(() => undefined)
                      }
                    >
                      {tx('浏览', 'Browse')}
                    </Button>
                  </div>
                </div>
                <label className="space-y-1">
                  <span className="text-[12px] font-semibold text-[#334155]">
                    {tx('私钥口令（如未加密可留空）', 'Passphrase (optional)')}
                  </span>
                  <input
                    type="password"
                    value={passphrase}
                    onChange={(e) => setPassphrase(e.target.value)}
                    placeholder={
                      activeEditingHasSavedSecret?.hasPassphrase
                        ? tx('已加密保存（留空沿用）', 'Saved encrypted')
                        : ''
                    }
                    className="rubber-input w-full rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 font-mono text-[13px]"
                  />
                </label>
              </div>
            )}

            {authMode === 'key_inline' && (
              <div className="space-y-2">
                <label className="block space-y-1">
                  <span className="text-[12px] font-semibold text-[#334155]">
                    {tx('OpenSSH / PEM 私钥正文', 'Private Key Content')}
                  </span>
                  <textarea
                    rows={3}
                    value={privateKeyPem}
                    onChange={(e) => {
                      setPrivateKeyPem(e.target.value);
                      clearError('privateKeyPem');
                    }}
                    placeholder={
                      activeEditingHasSavedSecret?.hasPrivateKey
                        ? tx('已 DPAPI 加密保存（留空沿用旧私钥）', 'Saved encrypted (leave blank to keep)')
                        : tx('粘贴私钥正文，保存后即本机 DPAPI 加密存储…', 'Paste PEM private key...')
                    }
                    className={fieldClass(
                      'privateKeyPem',
                      'w-full rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 font-mono text-[12px] focus:outline-none',
                    )}
                  />
                </label>
                <label className="block space-y-1">
                  <span className="text-[12px] font-semibold text-[#334155]">
                    {tx('私钥口令（可选）', 'Passphrase (optional)')}
                  </span>
                  <input
                    type="password"
                    value={passphrase}
                    onChange={(e) => setPassphrase(e.target.value)}
                    className="rubber-input w-full rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 font-mono text-[13px]"
                  />
                </label>
              </div>
            )}
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3 pt-1">
            <label className="inline-flex items-center gap-2 text-[12.5px] font-medium text-[#334155] cursor-pointer">
              <input
                type="checkbox"
                checked={isDefaultBuilder}
                onChange={(e) => setIsDefaultBuilder(e.target.checked)}
                className="h-4 w-4 accent-[#2563EB]"
              />
              <span>{tx('设为默认主力编译机', 'Default builder node')}</span>
            </label>

            <div className="flex items-center gap-2">
              <Button
                type="button"
                variant="ghost"
                size="sm"
                onClick={() => {
                  setFormOpen(false);
                  resetForm();
                }}
              >
                {tx('取消', 'Cancel')}
              </Button>
              <Button
                type="submit"
                variant="primary"
                size="sm"
                loading={saving}
              >
                {tx('加密保存', 'Save Encrypted')}
              </Button>
            </div>
          </div>
        </form>
      )}

      {/* Server Nodes Grid */}
      {supported && (
        <div className="space-y-3">
          {loading ? (
            <div
              role="status"
              aria-label={tx('正在读取服务器列表…', 'Loading servers...')}
              className="space-y-3"
            >
              {[0, 1].map((idx) => (
                <SkeletonCard key={idx} lines={2} showHeader showFooter />
              ))}
            </div>
          ) : servers.length === 0 ? (
            <div className="rounded-xl border border-dashed border-[#CBD5E1] bg-[#FAFBFD] px-4 py-5 text-center space-y-1.5">
              <div className="text-[13.5px] font-semibold text-[#334155]">
                {tx('尚未绑定云端构建或边缘服务器', 'No remote servers bound yet')}
              </div>
              <div className="text-[12px] text-[#64748B]">
                {tx(
                  '点击右上角「新增节点」或「导入 SSH」，1 分钟完成上海 4C8G Runner / 硅谷 Relay 绑定。',
                  'Click Add Node or Import SSH to bind your cloud build or relay servers.',
                )}
              </div>
            </div>
          ) : (
            servers.map((srv) => {
              const rMeta = ROLE_META[srv.role] ?? ROLE_META.builder_heavy;
              const isBusy = busyServerId === srv.id;
              const drawerHere = opDrawer?.serverId === srv.id ? opDrawer.kind : null;
              const probe = srv.lastProbe;
              return (
                <div
                  key={srv.id}
                  data-testid={`remote-server-row-${srv.id}`}
                  className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-4 space-y-3"
                >
                  <div className="flex flex-wrap items-start justify-between gap-3">
                    <div className="space-y-1 min-w-0">
                      <div className="flex flex-wrap items-center gap-2">
                        <Server className="h-4 w-4 text-[#2563EB] shrink-0" />
                        <span className="text-[14px] font-semibold text-[#0F172A]">{srv.name}</span>
                        <span className={`rounded-full border px-2 py-0.5 text-[11px] font-semibold ${rMeta.cls}`}>
                          {tx(rMeta.zh, rMeta.en)}
                        </span>
                        {srv.isDefaultBuilder && (
                          <span className="rounded-full bg-[#DBEAFE] px-2 py-0.5 text-[10.5px] font-semibold text-[#1D4ED8]">
                            {tx('默认', 'Default')}
                          </span>
                        )}
                        <span className="rounded bg-white border border-[#E2E8F0] px-1.5 py-0.5 font-mono text-[11px] text-[#475569]">
                          {srv.authMode === 'password'
                            ? tx('密码', 'Password')
                            : srv.authMode === 'key_file'
                              ? tx('私钥文件', 'Key File')
                              : tx('私钥正文', 'Inline Key')}
                        </span>
                        {srv.hostKeyFingerprint && (
                          <span
                            title={srv.hostKeyFingerprint}
                            className="inline-flex items-center gap-1 rounded bg-[#ECFDF5] border border-[#A7F3D0] px-1.5 py-0.5 text-[10.5px] font-medium text-[#047857]"
                          >
                            <ShieldCheck className="h-3 w-3" />
                            <span>TOFU</span>
                          </span>
                        )}
                      </div>

                      <div className="flex flex-wrap items-center gap-2 font-mono text-[12px] text-[#475569]">
                        <span>{srv.username}@{srv.host}:{srv.port}</span>
                        {probe && (
                          <>
                            <span>·</span>
                            <span>{probe.cpuCores}C / {Math.round(probe.memTotalMb / 1024)}GB</span>
                            <span>·</span>
                            <span>{probe.diskAvailGb}GB free</span>
                            <span>·</span>
                            <span>{probe.latencyMs}ms</span>
                            {probe.hasSccache && (
                              <span className="rounded bg-[#EFF6FF] px-1.5 py-0.2 text-[10.5px] font-semibold text-[#1D4ED8]">
                                sccache
                              </span>
                            )}
                            {probe.runnerServiceActive && (
                              <span className="rounded bg-[#ECFDF5] px-1.5 py-0.2 text-[10.5px] font-semibold text-[#047857]">
                                Runner On
                              </span>
                            )}
                            {probe.relayServiceActive && (
                              <span className="rounded bg-[#ECFDF5] px-1.5 py-0.2 text-[10.5px] font-semibold text-[#047857]">
                                Relay On
                              </span>
                            )}
                          </>
                        )}
                      </div>

                      {probe?.capabilityWarning && (
                        <div className="text-[11.5px] text-[#B45309] flex items-center gap-1">
                          <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                          <span>{probe.capabilityWarning}</span>
                        </div>
                      )}
                    </div>

                    <div className="flex flex-wrap items-center gap-1.5 shrink-0">
                      <Button
                        size="xs"
                        variant="secondary"
                        loading={isBusy}
                        leadingIcon={<RefreshCw className="h-3 w-3" />}
                        onClick={() => void runProbe(srv.id)}
                      >
                        {tx('测连', 'Probe')}
                      </Button>
                      <Button
                        size="xs"
                        variant={drawerHere === 'runner' ? 'primary' : 'secondary'}
                        leadingIcon={<Rocket className="h-3 w-3" />}
                        onClick={() =>
                          setOpDrawer(
                            drawerHere === 'runner' ? null : { serverId: srv.id, kind: 'runner' },
                          )
                        }
                      >
                        {tx('部署 Runner', 'Runner')}
                      </Button>
                      <Button
                        size="xs"
                        variant={drawerHere === 'relay' ? 'primary' : 'secondary'}
                        leadingIcon={<Cloud className="h-3 w-3" />}
                        onClick={() =>
                          setOpDrawer(
                            drawerHere === 'relay' ? null : { serverId: srv.id, kind: 'relay' },
                          )
                        }
                      >
                        {tx('部署 Relay', 'Relay')}
                      </Button>
                      <Button
                        size="xs"
                        variant={drawerHere === 'verify' ? 'primary' : 'secondary'}
                        leadingIcon={<Play className="h-3 w-3" />}
                        onClick={() =>
                          setOpDrawer(
                            drawerHere === 'verify' ? null : { serverId: srv.id, kind: 'verify' },
                          )
                        }
                      >
                        {tx('直连校验', 'Verify')}
                      </Button>
                      <Button
                        size="xs"
                        variant="ghost"
                        disabled={isBusy}
                        leadingIcon={<HardDrive className="h-3 w-3" />}
                        onClick={() => void runDiskGc(srv.id)}
                      >
                        {tx('清理', 'GC')}
                      </Button>
                      <Button
                        size="xs"
                        variant="ghost"
                        leadingIcon={<Terminal className="h-3 w-3" />}
                        onClick={() =>
                          void remoteServersApi
                            .openSshTerminal(srv.id)
                            .catch((e) => toast.error(e instanceof Error ? e.message : 'SSH failed'))
                        }
                      >
                        {tx('终端', 'SSH')}
                      </Button>
                      <Button
                        size="xs"
                        variant="ghost"
                        leadingIcon={<KeyRound className="h-3 w-3" />}
                        onClick={() => openEditForm(srv)}
                      >
                        {tx('编辑', 'Edit')}
                      </Button>
                      <Button
                        size="xs"
                        variant="danger"
                        leadingIcon={<Trash2 className="h-3 w-3" />}
                        onClick={() =>
                          void remoteServersApi
                            .deleteServer(srv.id)
                            .then(() => {
                              onNotice(tx('已删除服务器配置', 'Server deleted'));
                              void loadServers();
                            })
                            .catch((e) =>
                              toast.error(e instanceof Error ? e.message : tx('删除失败', 'Delete failed')),
                            )
                        }
                      >
                        {tx('删除', 'Delete')}
                      </Button>
                    </div>
                  </div>

                  {/* Per-server expanded operation strip */}
                  {drawerHere === 'runner' && (
                    <form
                      noValidate
                      onSubmit={(e) => {
                        e.preventDefault();
                        void runBootstrapRunner(srv.id);
                      }}
                      className="panel-enter border-t border-[#E5E9F0] pt-3 space-y-2.5"
                    >
                      <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
                        <label className="space-y-1">
                          <span className="text-[11.5px] font-semibold text-[#334155]">
                            {tx('GitHub 仓库 (owner/repo)', 'GitHub Repo')}
                          </span>
                          <input
                            type="text"
                            value={repoSlugInput}
                            onChange={(e) => {
                              setRepoSlugInput(e.target.value);
                              clearError('repoSlug');
                            }}
                            placeholder="daodeqing/work-flow"
                            className={fieldClass(
                              'repoSlug',
                              'w-full rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 font-mono text-[12.5px] focus:outline-none',
                            )}
                          />
                        </label>
                        <label className="space-y-1">
                          <span className="text-[11.5px] font-semibold text-[#334155]">
                            {tx('Runner 标签组', 'Runner Role')}
                          </span>
                          <select
                            value={runnerRoleInput}
                            onChange={(e) =>
                              setRunnerRoleInput(e.target.value as 'builder_heavy' | 'builder_fast')
                            }
                            className="w-full rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 text-[12.5px]"
                          >
                            <option value="builder_heavy">wp-heavy (Rust/E2E/musl)</option>
                            <option value="builder_fast">wp-web (Frontend/Security)</option>
                          </select>
                        </label>
                        <label className="space-y-1">
                          <span className="text-[11.5px] font-semibold text-[#334155]">
                            {tx('一次性注册令牌（留空自动换取）', 'Runner Token (optional)')}
                          </span>
                          <input
                            type="password"
                            value={manualRegToken}
                            onChange={(e) => setManualRegToken(e.target.value)}
                            placeholder={tx('自动用本机 GitHub 凭据换取', 'Auto-fetched if blank')}
                            className="w-full rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 font-mono text-[12.5px]"
                          />
                        </label>
                      </div>
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <label className="inline-flex items-center gap-2 text-[12px] text-[#334155]">
                          <input
                            type="checkbox"
                            checked={installXwinInput}
                            onChange={(e) => setInstallXwinInput(e.target.checked)}
                            className="h-3.5 w-3.5 accent-[#2563EB]"
                          />
                          <span>{tx('同时安装 cargo-xwin + llvm 实验性跨编工具链', 'Install cargo-xwin toolchain')}</span>
                        </label>
                        <Button
                          type="submit"
                          size="xs"
                          variant="primary"
                          loading={isBusy}
                        >
                          {tx('开始部署 Runner', 'Bootstrap Now')}
                        </Button>
                      </div>
                    </form>
                  )}

                  {drawerHere === 'relay' && (
                    <form
                      noValidate
                      onSubmit={(e) => {
                        e.preventDefault();
                        void runDeployRelay(srv.id);
                      }}
                      className="panel-enter border-t border-[#E5E9F0] pt-3 space-y-2.5"
                    >
                      <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
                        <div className="space-y-1">
                          <span className="text-[11.5px] font-semibold text-[#334155]">
                            {tx('wp-relay Linux musl 文件', 'Relay Binary Path')}
                          </span>
                          <div className="flex items-center gap-1">
                            <input
                              type="text"
                              value={relayBinPath}
                              onChange={(e) => {
                                setRelayBinPath(e.target.value);
                                clearError('relayBinPath');
                              }}
                              className={fieldClass(
                                'relayBinPath',
                                'min-w-0 flex-1 rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 font-mono text-[12px] focus:outline-none',
                              )}
                            />
                            <Button
                              type="button"
                              size="xs"
                              variant="secondary"
                              onClick={() =>
                                void remoteServersApi
                                  .pickBinaryFile()
                                  .then((p) => {
                                    if (p) {
                                      setRelayBinPath(p);
                                      clearError('relayBinPath');
                                    }
                                  })
                                  .catch(() => undefined)
                              }
                            >
                              {tx('选文件', 'Pick')}
                            </Button>
                          </div>
                        </div>
                        <label className="space-y-1">
                          <span className="text-[11.5px] font-semibold text-[#334155]">
                            {tx('监听端口', 'Listen Port')}
                          </span>
                          <input
                            type="number"
                            value={relayPortInput}
                            onChange={(e) => setRelayPortInput(e.target.value)}
                            className="w-full rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 font-mono text-[12.5px]"
                          />
                        </label>
                        <label className="space-y-1">
                          <span className="text-[11.5px] font-semibold text-[#334155]">
                            {tx('WP_RELAY_TOKEN (可选)', 'Relay Token (optional)')}
                          </span>
                          <input
                            type="password"
                            value={relayTokenInput}
                            onChange={(e) => setRelayTokenInput(e.target.value)}
                            className="w-full rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 font-mono text-[12.5px]"
                          />
                        </label>
                      </div>
                      <div className="flex justify-end">
                        <Button
                          type="submit"
                          size="xs"
                          variant="primary"
                          loading={isBusy}
                        >
                          {tx('上传并部署 Relay', 'Deploy Relay')}
                        </Button>
                      </div>
                    </form>
                  )}

                  {drawerHere === 'verify' && (
                    <div className="panel-enter border-t border-[#E5E9F0] pt-3 space-y-2.5">
                      <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                        <div className="space-y-1">
                          <span className="text-[11.5px] font-semibold text-[#334155]">
                            {tx('本地仓库 / Worktree 目录', 'Local Repo / Worktree')}
                          </span>
                          <div className="flex items-center gap-1">
                            <input
                              type="text"
                              value={verifyRepoPath}
                              onChange={(e) => setVerifyRepoPath(e.target.value)}
                              className="min-w-0 flex-1 rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 font-mono text-[12px]"
                            />
                            <Button
                              size="xs"
                              variant="secondary"
                              onClick={() =>
                                void remoteServersApi
                                  .pickRepoDirectory()
                                  .then((p) => {
                                    if (p) setVerifyRepoPath(p);
                                  })
                                  .catch(() => undefined)
                              }
                            >
                              {tx('选目录', 'Dir')}
                            </Button>
                          </div>
                        </div>
                        <label className="space-y-1">
                          <span className="text-[11.5px] font-semibold text-[#334155]">
                            {tx('远端校验挡位', 'Profile')}
                          </span>
                          <select
                            value={verifyProfile}
                            onChange={(e) =>
                              setVerifyProfile(
                                e.target.value as 'rust_check' | 'web_build' | 'full_verify',
                              )
                            }
                            className="w-full rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 text-[12.5px]"
                          >
                            <option value="rust_check">rust_check (Web + Cargo Check + Pipeline)</option>
                            <option value="web_build">web_build (pnpm tsc + build + relay)</option>
                            <option value="full_verify">full_verify (Web + Clippy + Full Rust Tests)</option>
                          </select>
                        </label>
                      </div>
                      <div className="flex justify-end">
                        <Button
                          size="xs"
                          variant="primary"
                          loading={isBusy}
                          onClick={() => void runVerifyBundle(srv.id)}
                        >
                          {tx('打包 git bundle 上云校验', 'Push Bundle & Verify')}
                        </Button>
                      </div>
                    </div>
                  )}
                </div>
              );
            })
          )}
        </div>
      )}

      {/* Streaming SSH Console Log Drawer (only visible when toggled or after jobs run) */}
      {(logOpen || logs.length > 0) && (
        <div className="rounded-xl border border-[#CBD5E1] bg-[#0F172A] text-[#E2E8F0] p-3 space-y-2">
          <div className="flex items-center justify-between gap-2 text-[11.5px]">
            <span className="font-mono font-semibold text-[#93C5FD]">
              {tx('SSH 实时脱敏日志', 'Live Redacted SSH Output')} ({logs.length})
            </span>
            <div className="flex items-center gap-1.5">
              {activeJobId && (
                <Button
                  size="xs"
                  variant="danger"
                  leadingIcon={<Square className="h-3 w-3" />}
                  onClick={() => void remoteServersApi.abortJob(activeJobId)}
                >
                  {tx('中止', 'Abort')}
                </Button>
              )}
              <Button
                size="xs"
                variant="secondary"
                onClick={() => setLogs([])}
              >
                {tx('清空', 'Clear')}
              </Button>
              <button
                type="button"
                onClick={() => setLogOpen((v) => !v)}
                className="rounded px-1.5 py-0.5 text-[11px] text-[#94A3B8] hover:text-white"
              >
                {logOpen ? tx('收起', 'Hide') : tx('展开', 'Show')}
              </button>
            </div>
          </div>
          {logOpen && (
            <div className="max-h-[210px] overflow-y-auto font-mono text-[11px] leading-relaxed space-y-0.5 pr-1">
              {logs.map((item, idx) => (
                <div
                  key={`${item.jobId}-${idx}`}
                  className={item.stream === 'status' ? 'text-[#38BDF8]' : 'text-[#E2E8F0] whitespace-pre-wrap break-all'}
                >
                  {item.line}
                </div>
              ))}
              <div ref={logEndRef} />
            </div>
          )}
        </div>
      )}

      {/* Cloud Build Quick Bar (Zero Background Polling) */}
      <div className="border-t border-[#EEF2F7] pt-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2 text-[13px] font-semibold text-[#0F172A]">
            <Download className="h-4 w-4 text-[#059669]" />
            <span>{tx('GitHub 云端编译与本机一键拉包', 'GitHub Cloud Build & Local Pull')}</span>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <input
              type="text"
              value={cloudRepo}
              onChange={(e) => {
                setCloudRepo(e.target.value);
                clearError('cloudRepo');
              }}
              placeholder="daodeqing/work-flow"
              className={fieldClass(
                'cloudRepo',
                'w-[190px] rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1 font-mono text-[12px] focus:outline-none',
              )}
            />
            <Button
              size="xs"
              variant="secondary"
              loading={loadingRuns}
              leadingIcon={<RefreshCw className="h-3 w-3" />}
              onClick={() => void handleFetchCloudRuns()}
            >
              {tx('查构建', 'Check Runs')}
            </Button>
            <Button
              size="xs"
              variant="primary"
              loading={dispatchingBuild}
              leadingIcon={<Rocket className="h-3 w-3" />}
              onClick={() => void handleDispatchReleaseBuild()}
            >
              {tx('云编 Windows', 'Build Win')}
            </Button>
            <Button
              size="xs"
              variant="secondary"
              leadingIcon={<Copy className="h-3 w-3" />}
              onClick={() =>
                void navigator.clipboard
                  ?.writeText('.\\scripts\\pull_build.ps1')
                  .then(() => onNotice(tx('已复制拉包命令 .\\scripts\\pull_build.ps1', 'Copied pull_build.ps1')))
              }
            >
              {tx('复制拉包', 'Pull Cmd')}
            </Button>
          </div>
        </div>

        {loadingRuns && actionsRuns.length === 0 && (
          <div
            role="status"
            aria-label={tx('正在读取云端构建记录…', 'Loading cloud runs...')}
            className="grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-3"
          >
            {[0, 1, 2].map((idx) => (
              <SkeletonCard key={idx} lines={2} showHeader={false} />
            ))}
          </div>
        )}

        {actionsRuns.length > 0 && (
          <div className="grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-3">
            {actionsRuns.slice(0, 3).map((r) => (
              <div
                key={r.id}
                className="rounded-xl border border-[#E5E9F0] bg-[#FAFBFD] p-3 text-[12px] space-y-1.5"
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="font-semibold text-[#0F172A] truncate">{r.name}</span>
                  <span
                    className={`rounded-full px-2 py-0.5 text-[10.5px] font-semibold ${
                      r.conclusion === 'success'
                        ? 'bg-[#ECFDF5] text-[#047857]'
                        : r.status === 'in_progress' || r.status === 'queued'
                          ? 'bg-[#EFF6FF] text-[#1D4ED8]'
                          : 'bg-[#FFF1F2] text-[#BE123C]'
                    }`}
                  >
                    {r.conclusion || r.status}
                  </span>
                </div>
                <div className="font-mono text-[11px] text-[#64748B] truncate">
                  {r.head_branch || 'main'} · {(r.head_sha || '').slice(0, 7)}
                </div>
                <div className="flex flex-wrap items-center justify-between gap-1.5 pt-1">
                  <span className="text-[11px] text-[#475569]">
                    {r.artifacts.length > 0
                      ? r.artifacts.map((a) => a.name).join(', ')
                      : tx('暂无产物', 'No artifacts')}
                  </span>
                  <a
                    href={r.html_url}
                    target="_blank"
                    rel="noreferrer"
                    onClick={(e) => {
                      e.preventDefault();
                      void openExternalUrl(r.html_url);
                    }}
                    className="inline-flex items-center gap-0.5 text-[11px] font-semibold text-[#2563EB] hover:underline"
                  >
                    <span>Actions</span>
                    <ExternalLink className="h-3 w-3" />
                  </a>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
    </section>
  );
}
