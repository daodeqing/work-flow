import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent, type ReactElement } from 'react';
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
} from '../../assets/work-flow-action-icons';
import { toast } from 'sonner';
import { openExternalUrl } from '../../api/client';
import { remoteServersApi } from '../../api/remoteServers';
import { Button, IconButton } from '../ui/Button';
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

export interface RemoteServersCardProps {
  defaultRepoSlug?: string;
  onNotice?: (msg: string) => void;
}

const PROBE_TIMEOUT_MS = 25_000;
const UNDO_DELETE_DELAY_MS = 5_000;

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

function withTimeout<T>(promise: Promise<T>, ms: number, timeoutMessage: string): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const timer = window.setTimeout(() => {
      reject(new Error(timeoutMessage));
    }, ms);
    promise.then(
      (val) => {
        window.clearTimeout(timer);
        resolve(val);
      },
      (err) => {
        window.clearTimeout(timer);
        reject(err);
      },
    );
  });
}

export function RemoteServersCard({
  defaultRepoSlug = '',
  onNotice,
}: RemoteServersCardProps): ReactElement {
  const { tx } = useI18n();
  const supported = remoteServersApi.isSupported();
  const [servers, setServers] = useState<RemoteServerSummaryDto[]>([]);
  const [loading, setLoading] = useState(false);

  const notifySuccess = useCallback(
    (msg: string) => {
      if (onNotice) onNotice(msg);
      else toast.success(msg);
    },
    [onNotice],
  );

  // Add / Edit server form state
  const [formOpen, setFormOpen] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [name, setName] = useState('');
  const [host, setHost] = useState('');
  const [port, setPort] = useState('22');
  const [username, setUsername] = useState('ubuntu');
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
  const [cloudBranch, setCloudBranch] = useState('main');
  const [actionsRuns, setActionsRuns] = useState<GitHubActionsRunItemDto[]>([]);
  const [loadingRuns, setLoadingRuns] = useState(false);
  const [dispatchingBuild, setDispatchingBuild] = useState(false);

  // Pending undoable server deletions (serverId -> { timerId, server })
  const pendingDeletesRef = useRef<
    Map<string, { timerId: number; server: RemoteServerSummaryDto }>
  >(new Map());
  const mountedRef = useRef(true);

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
    | 'cloudBranch'
  >();

  const loadServers = useCallback(async () => {
    if (!supported) return;
    setLoading(true);
    try {
      const items = await remoteServersApi.listServers();
      if (!mountedRef.current) return;
      const pending = pendingDeletesRef.current;
      setServers(
        pending.size > 0 ? items.filter((item) => !pending.has(item.id)) : items,
      );
    } catch (err) {
      if (!mountedRef.current) return;
      toast.error(
        err instanceof Error ? err.message : tx('读取服务器失败', 'Failed loading servers'),
      );
    } finally {
      if (mountedRef.current) setLoading(false);
    }
  }, [supported, tx]);

  useEffect(() => {
    mountedRef.current = true;
    void loadServers();
    return () => {
      mountedRef.current = false;
      // Flush any pending server deletes on unmount
      if (pendingDeletesRef.current.size > 0) {
        const entries = Array.from(pendingDeletesRef.current.entries());
        pendingDeletesRef.current.clear();
        for (const [serverId, entry] of entries) {
          window.clearTimeout(entry.timerId);
          void remoteServersApi.deleteServer(serverId).catch(() => undefined);
        }
      }
    };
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
    if (
      !rawPort ||
      !/^\d+$/.test(rawPort) ||
      !Number.isFinite(parsedPort) ||
      parsedPort < 1 ||
      parsedPort > 65535
    ) {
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
    } else if (
      authMode === 'key_inline' &&
      !privateKeyPem.trim() &&
      !editingTarget?.hasPrivateKey
    ) {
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
      notifySuccess(tx('已加密保存服务器凭据', 'Saved server profile'));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('保存失败', 'Save failed'));
    } finally {
      setSaving(false);
    }
  };

  const handleDeleteServerUndoable = (srv: RemoteServerSummaryDto) => {
    const originalIndex = servers.findIndex((item) => item.id === srv.id);
    if (originalIndex === -1) return;

    if (opDrawer?.serverId === srv.id) setOpDrawer(null);
    if (editingId === srv.id) {
      setFormOpen(false);
      resetForm();
    }

    // Optimistic remove
    setServers((prev) => prev.filter((item) => item.id !== srv.id));

    const existing = pendingDeletesRef.current.get(srv.id);
    if (existing) {
      window.clearTimeout(existing.timerId);
    }

    const timerId = window.setTimeout(() => {
      pendingDeletesRef.current.delete(srv.id);
      void remoteServersApi.deleteServer(srv.id).catch((err) => {
        if (!mountedRef.current) return;
        setServers((prev) => {
          if (prev.some((item) => item.id === srv.id)) return prev;
          const next = [...prev];
          next.splice(Math.min(originalIndex, next.length), 0, srv);
          return next;
        });
        toast.error(
          err instanceof Error
            ? err.message
            : tx('删除服务器失败，已恢复', 'Delete failed; restored'),
        );
      });
    }, UNDO_DELETE_DELAY_MS);

    pendingDeletesRef.current.set(srv.id, { timerId, server: srv });

    toast(tx(`已移除「${srv.name}」`, `Removed "${srv.name}"`), {
      duration: UNDO_DELETE_DELAY_MS,
      action: {
        label: tx('撤销', 'Undo'),
        onClick: () => {
          const entry = pendingDeletesRef.current.get(srv.id);
          if (!entry) return;
          window.clearTimeout(entry.timerId);
          pendingDeletesRef.current.delete(srv.id);
          setServers((prev) => {
            if (prev.some((item) => item.id === srv.id)) return prev;
            const next = [...prev];
            next.splice(Math.min(originalIndex, next.length), 0, entry.server);
            return next;
          });
          toast.success(tx('已撤销删除', 'Restored'));
        },
      },
    });
  };

  const handleImportSshConfig = async () => {
    try {
      const list = await remoteServersApi.importSshConfig();
      if (list.length === 0) {
        notifySuccess(tx('未在 ~/.ssh/config 发现可导入主机', 'No hosts found in ~/.ssh/config'));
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
      const res = await withTimeout(
        remoteServersApi.probeServer(serverId, trustHostKey),
        PROBE_TIMEOUT_MS,
        tx('连接测试超时（25s），请检查主机网络与 SSH 端口', 'Connection probe timed out (25s)'),
      );
      await handleOpOutcome(serverId, 'probe', res);
    } catch (err) {
      const msg = err instanceof Error ? err.message : tx('连接测试失败', 'Probe failed');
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
      const msg = err instanceof Error ? err.message : tx('安装 Runner 失败', 'Install failed');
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
    const repo = cloudRepo.trim();
    if (!repo.includes('/')) {
      const msg = tx('请输入 owner/repo 格式仓库名', 'Enter owner/repo');
      triggerError('cloudRepo', msg);
      toast.error(msg);
      return;
    }
    setLoadingRuns(true);
    try {
      const branch = cloudBranch.trim() || undefined;
      const runs = await remoteServersApi.listActionsRuns(repo, branch, 6);
      setActionsRuns(runs);
      clearError('cloudRepo');
    } catch (err) {
      toast.error(
        err instanceof Error ? err.message : tx('查询云端构建失败', 'Failed loading runs'),
      );
    } finally {
      setLoadingRuns(false);
    }
  };

  const handleDispatchReleaseBuild = async () => {
    const repo = cloudRepo.trim();
    const branch = cloudBranch.trim();
    if (!repo.includes('/')) {
      const msg = tx('请输入 owner/repo 格式仓库名', 'Enter owner/repo');
      triggerError('cloudRepo', msg);
      toast.error(msg);
      return;
    }
    if (!branch) {
      const msg = tx('请输入目标分支名', 'Enter target branch');
      triggerError('cloudBranch', msg);
      toast.error(msg);
      return;
    }
    setDispatchingBuild(true);
    try {
      const res = await remoteServersApi.dispatchWorkflow(repo, {
        workflow_file: 'release-build.yml',
        git_ref: branch,
        try_xwin: true,
        build_relay: true,
      });
      clearError('cloudRepo');
      clearError('cloudBranch');
      notifySuccess(res.message);
      await handleFetchCloudRuns();
    } catch (err) {
      toast.error(
        err instanceof Error ? err.message : tx('触发云端构建失败', 'Dispatch failed'),
      );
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
      data-testid="remote-servers-card"
      className="stagger-card surface-card space-y-5 rounded-2xl p-4 sm:p-6"
    >
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0 space-y-1">
          <div className="flex flex-wrap items-center gap-2">
            <Cloud className="h-4.5 w-4.5 shrink-0 text-[#2563EB]" />
            <h2 className="text-[16px] font-semibold text-[#0F172A]">
              {tx('服务器连接', 'Remote Servers')}
            </h2>
            {supported && (
              <span className="inline-flex items-center gap-1 rounded-full border border-[#A7F3D0] bg-[#ECFDF5] px-2.5 py-0.5 text-[11px] font-semibold text-[#047857]">
                <Lock className="h-3 w-3" />
                <span>{tx('本机加密保存', 'OS-Encrypted')}</span>
              </span>
            )}
            {supported && servers.length > 0 && (
              <span className="rounded-full border border-[#E3E8F0] bg-[#F8FAFC] px-2 py-0.5 text-[11.5px] font-medium text-[#475569] tabular-nums">
                {servers.length}
              </span>
            )}
          </div>
          <p className="text-[12.5px] text-[#64748B]">
            {tx(
              '绑定远程编译机或边缘节点，支持 SSH 探活、一键安装 Runner 与云端构建。',
              'Bind remote build or relay servers for SSH probing, Runner setup, and cloud builds.',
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

      {/* Browser preview graceful degradation banner */}
      {!supported && (
        <div
          data-testid="remote-servers-browser-banner"
          className="flex items-start gap-2.5 rounded-xl border border-[#FDE68A] bg-[#FFFBEB] px-3.5 py-3 text-[12.5px] text-[#92400E]"
        >
          <Server className="mt-0.5 h-4 w-4 shrink-0 text-[#D97706]" />
          <div className="min-w-0 space-y-0.5">
            <div className="font-semibold">
              {tx('仅桌面端支持 SSH 与远程 Runner 编排', 'Desktop app required for SSH & remote Runner orchestration')}
            </div>
            <div className="text-[#92400E]/85">
              {tx(
                '当前为浏览器预览模式，凭据加密与 SSH 连接仅在 Work Flow 桌面端可用；下方仍可按需触发 GitHub 云端构建。',
                'Browser preview cannot access local DPAPI secrets or SSH sockets. GitHub cloud builds remain available below.',
              )}
            </div>
          </div>
        </div>
      )}

      {/* ~/.ssh/config Import Candidates */}
      {supported && sshCandidates.length > 0 && (
        <div className="panel-enter space-y-2 rounded-xl border border-[#DBEAFE] bg-[#F5F9FF] p-3.5">
          <div className="flex items-center justify-between text-[12px] font-semibold text-[#1D4ED8]">
            <span>{tx('~/.ssh/config 候选主机', 'SSH Config Hosts')}</span>
            <IconButton
              label={tx('关闭候选主机', 'Dismiss host candidates')}
              icon={<X />}
              size="xs"
              onClick={() => setSshCandidates([])}
            />
          </div>
          <div className="flex flex-wrap gap-2">
            {sshCandidates.map((c) => (
              <Button
                key={`${c.alias}-${c.host}`}
                size="xs"
                className="max-w-full whitespace-normal break-all text-left"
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
              >
                {c.alias} ({c.host})
              </Button>
            ))}
          </div>
        </div>
      )}

      {/* TOFU Host Key Verification Prompt */}
      {supported && pendingTrust && (
        <div className="panel-enter flex flex-wrap items-center justify-between gap-3 rounded-xl border border-[#FDE68A] bg-[#FFFBEB] p-4">
          <div className="min-w-0 space-y-1">
            <div className="flex items-center gap-1.5 text-[13px] font-semibold text-[#92400E]">
              <ShieldAlert className="h-4 w-4 shrink-0 text-[#D97706]" />
              <span>{tx('首次连接：确认服务器指纹', 'Confirm SSH Host Key (TOFU)')}</span>
            </div>
            <div className="break-all font-mono text-[12px] text-[#78350F]">
              {pendingTrust.keyType} · {pendingTrust.fingerprint}
            </div>
          </div>
          <div className="flex shrink-0 items-center gap-2">
            <Button size="xs" variant="primary" onClick={() => void handleConfirmTrust()}>
              {tx('信任并继续', 'Trust')}
            </Button>
            <Button size="xs" variant="ghost" onClick={() => setPendingTrust(null)}>
              {tx('取消', 'Cancel')}
            </Button>
          </div>
        </div>
      )}

      {supported && lastOpMsg && (
        <div
          className={`flex items-center gap-2 rounded-xl border px-3.5 py-2 text-[12.5px] ${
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
      {supported && formOpen && (
        <form
          noValidate
          onSubmit={handleSaveServer}
          className="panel-enter space-y-3.5 rounded-xl border border-[#DCE4F0] bg-[#FAFBFD] p-4"
        >
          <div className="flex items-center justify-between">
            <span className="text-[13.5px] font-semibold text-[#0F172A]">
              {editingId ? tx('编辑服务器节点', 'Edit Server') : tx('绑定新服务器', 'Add Server')}
            </span>
            <IconButton
              label={tx('关闭服务器表单', 'Close server form')}
              icon={<X />}
              onClick={() => {
                setFormOpen(false);
                resetForm();
              }}
            />
          </div>

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-5">
            <label className="space-y-1">
              <span className="text-[12px] font-semibold text-[#334155]">
                {tx('节点名称', 'Label')}
              </span>
              <input
                type="text"
                value={name}
                onChange={(e) => {
                  setName(e.target.value);
                  clearError('name');
                }}
                placeholder={tx('如: 上海 4C8G', 'Shanghai 4C8G')}
                className={fieldClass(
                  'name',
                  'rubber-input w-full rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 text-[13px] focus:outline-none',
                )}
              />
            </label>
            <label className="space-y-1">
              <span className="text-[12px] font-semibold text-[#334155]">
                {tx('IP / 主机名', 'Host')}
              </span>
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
              <span className="text-[12px] font-semibold text-[#334155]">
                {tx('SSH 端口', 'Port')}
              </span>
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
                  'rubber-input w-full rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 font-mono text-[13px] tabular-nums focus:outline-none',
                )}
              />
            </label>
            <label className="space-y-1">
              <span className="text-[12px] font-semibold text-[#334155]">
                {tx('登录账号', 'Username')}
              </span>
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
              <span className="text-[12px] font-semibold text-[#334155]">
                {tx('算力角色', 'Role')}
              </span>
              <select
                value={role}
                onChange={(e) => setRole(e.target.value as RemoteServerRole)}
                className="w-full rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 text-[13px]"
              >
                <option value="builder_heavy">{tx('主力编译机', 'Heavy Builder')}</option>
                <option value="builder_fast">{tx('并发前端机', 'Web Builder')}</option>
                <option value="relay_edge">{tx('Relay 边缘机', 'Relay Edge')}</option>
                <option value="lightweight">{tx('轻量节点', 'Lightweight')}</option>
              </select>
            </label>
          </div>

          {/* 3 Auth Modes */}
          <div className="space-y-2 border-t border-[#E5E9F0] pt-3">
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-[12px] font-semibold text-[#334155]">
                {tx('认证方式', 'Auth')}:
              </span>
              {(
                [
                  ['password', tx('密码', 'Password')],
                  ['key_file', tx('私钥文件', 'Key File')],
                  ['key_inline', tx('私钥正文', 'Inline PEM')],
                ] as [RemoteAuthMode, string][]
              ).map(([m, label]) => (
                <Button
                  key={m}
                  type="button"
                  variant="secondary"
                  size="xs"
                  aria-pressed={authMode === m}
                  onClick={() => {
                    setAuthMode(m);
                    clearError('password');
                    clearError('keyPath');
                    clearError('privateKeyPem');
                  }}
                >
                  {label}
                </Button>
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
                      ? tx('已加密保存（留空沿用）', 'Saved encrypted (leave blank to keep)')
                      : tx('输入密码，保存即本机加密', 'Enter password')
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
                    {tx('私钥口令（可选）', 'Passphrase (optional)')}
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
                        ? tx('已加密保存（留空沿用）', 'Saved encrypted (leave blank to keep)')
                        : tx('粘贴私钥正文…', 'Paste PEM private key...')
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
            <label className="inline-flex cursor-pointer items-center gap-2 text-[12.5px] font-medium text-[#334155]">
              <input
                type="checkbox"
                checked={isDefaultBuilder}
                onChange={(e) => setIsDefaultBuilder(e.target.checked)}
                className="h-4 w-4 accent-[#2563EB]"
              />
              <span>{tx('设为默认编译机', 'Default builder')}</span>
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
              <Button type="submit" variant="primary" size="sm" loading={saving}>
                {tx('保存', 'Save')}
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
            <div className="space-y-2 rounded-xl border border-dashed border-[#CBD5E1] bg-[#FAFBFD] px-4 py-5 text-center">
              <div className="text-[13.5px] font-semibold text-[#334155]">
                {tx('尚未绑定远程服务器', 'No remote servers yet')}
              </div>
              <div className="text-[12px] text-[#64748B]">
                {tx(
                  '点击右上角「新增节点」或「导入 SSH」，即可配置远程编译机与边缘节点。',
                  'Click Add Node or Import SSH above to connect your build or relay servers.',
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
                  className="space-y-3 rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-4"
                >
                  <div className="flex flex-wrap items-start justify-between gap-3">
                    <div className="min-w-0 space-y-1">
                      <div className="flex flex-wrap items-center gap-2">
                        <Server className="h-4 w-4 shrink-0 text-[#2563EB]" />
                        <span className="text-[14px] font-semibold text-[#0F172A]">{srv.name}</span>
                        <span
                          className={`rounded-full border px-2 py-0.5 text-[11px] font-semibold ${rMeta.cls}`}
                        >
                          {tx(rMeta.zh, rMeta.en)}
                        </span>
                        {srv.isDefaultBuilder && (
                          <span className="rounded-full bg-[#DBEAFE] px-2 py-0.5 text-[10.5px] font-semibold text-[#1D4ED8]">
                            {tx('默认', 'Default')}
                          </span>
                        )}
                        <span className="rounded-md border border-[#E2E8F0] bg-white px-1.5 py-0.5 font-mono text-[11px] text-[#475569]">
                          {srv.authMode === 'password'
                            ? tx('密码', 'Password')
                            : srv.authMode === 'key_file'
                              ? tx('私钥文件', 'Key File')
                              : tx('私钥正文', 'Inline Key')}
                        </span>
                        {srv.hostKeyFingerprint && (
                          <span
                            title={srv.hostKeyFingerprint}
                            className="inline-flex items-center gap-1 rounded-md border border-[#A7F3D0] bg-[#ECFDF5] px-1.5 py-0.5 text-[10.5px] font-medium text-[#047857]"
                          >
                            <ShieldCheck className="h-3 w-3" />
                            <span>{tx('已校验', 'Verified')}</span>
                          </span>
                        )}
                      </div>

                      <div className="flex flex-wrap items-center gap-2 font-mono text-[12px] text-[#475569] tabular-nums">
                        <span className="break-all">
                          {srv.username}@{srv.host}:{srv.port}
                        </span>
                        {probe && (
                          <>
                            <span>·</span>
                            <span>
                              {probe.cpuCores}C / {Math.round(probe.memTotalMb / 1024)}GB
                            </span>
                            <span>·</span>
                            <span>{probe.diskAvailGb}GB free</span>
                            <span>·</span>
                            <span>{probe.latencyMs}ms</span>
                            {probe.hasSccache && (
                              <span className="rounded bg-[#EFF6FF] px-1.5 py-0.5 text-[10.5px] font-semibold text-[#1D4ED8]">
                                sccache
                              </span>
                            )}
                            {probe.runnerServiceActive && (
                              <span className="rounded bg-[#ECFDF5] px-1.5 py-0.5 text-[10.5px] font-semibold text-[#047857]">
                                Runner On
                              </span>
                            )}
                            {probe.relayServiceActive && (
                              <span className="rounded bg-[#ECFDF5] px-1.5 py-0.5 text-[10.5px] font-semibold text-[#047857]">
                                Relay On
                              </span>
                            )}
                          </>
                        )}
                      </div>

                      {probe?.capabilityWarning && (
                        <div className="flex items-center gap-1 text-[11.5px] text-[#B45309]">
                          <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                          <span>{probe.capabilityWarning}</span>
                        </div>
                      )}
                    </div>

                    <div className="flex flex-wrap items-center gap-1.5">
                      <Button
                        size="xs"
                        variant="secondary"
                        loading={isBusy}
                        leadingIcon={<RefreshCw className="h-3 w-3" />}
                        onClick={() => void runProbe(srv.id)}
                      >
                        {tx('测试连接', 'Probe')}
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
                        {tx('一键安装', 'Install')}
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
                        {tx('远程校验', 'Verify')}
                      </Button>
                      <Button
                        size="xs"
                        variant="ghost"
                        disabled={isBusy}
                        leadingIcon={<HardDrive className="h-3 w-3" />}
                        onClick={() => void runDiskGc(srv.id)}
                      >
                        {tx('清理磁盘', 'GC')}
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
                        onClick={() => handleDeleteServerUndoable(srv)}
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
                      className="panel-enter space-y-2.5 border-t border-[#E5E9F0] pt-3"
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
                            placeholder="owner/repo"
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
                              setRunnerRoleInput(
                                e.target.value as 'builder_heavy' | 'builder_fast',
                              )
                            }
                            className="w-full rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 text-[12.5px]"
                          >
                            <option value="builder_heavy">wp-heavy (Rust/E2E/musl)</option>
                            <option value="builder_fast">wp-web (Frontend/Security)</option>
                          </select>
                        </label>
                        <label className="space-y-1">
                          <span className="text-[11.5px] font-semibold text-[#334155]">
                            {tx('注册令牌（留空自动换取）', 'Runner Token (optional)')}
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
                          <span>{tx('同时安装 cargo-xwin 跨编工具链', 'Install cargo-xwin toolchain')}</span>
                        </label>
                        <Button type="submit" size="xs" variant="primary" loading={isBusy}>
                          {tx('开始安装', 'Install Runner')}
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
                      className="panel-enter space-y-2.5 border-t border-[#E5E9F0] pt-3"
                    >
                      <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
                        <div className="space-y-1">
                          <span className="text-[11.5px] font-semibold text-[#334155]">
                            {tx('wp-relay Linux 二进制', 'Relay Binary Path')}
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
                            className="w-full rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1.5 font-mono text-[12.5px] tabular-nums"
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
                        <Button type="submit" size="xs" variant="primary" loading={isBusy}>
                          {tx('部署 Relay', 'Deploy Relay')}
                        </Button>
                      </div>
                    </form>
                  )}

                  {drawerHere === 'verify' && (
                    <div className="panel-enter space-y-2.5 border-t border-[#E5E9F0] pt-3">
                      <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                        <div className="space-y-1">
                          <span className="text-[11.5px] font-semibold text-[#334155]">
                            {tx('本地仓库目录', 'Local Repo')}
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
                            {tx('校验挡位', 'Profile')}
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
                            <option value="rust_check">rust_check</option>
                            <option value="web_build">web_build</option>
                            <option value="full_verify">full_verify</option>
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
                          {tx('运行校验', 'Run Verify')}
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
      {supported && (logOpen || logs.length > 0) && (
        <div className="space-y-2 rounded-xl border border-[#CBD5E1] bg-[#0F172A] p-3 text-[#E2E8F0]">
          <div className="flex flex-wrap items-center justify-between gap-2 text-[11.5px]">
            <span className="font-mono font-semibold text-[#93C5FD] tabular-nums">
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
              <Button size="xs" variant="secondary" onClick={() => setLogs([])}>
                {tx('清空', 'Clear')}
              </Button>
              <Button
                size="xs"
                variant="ghost"
                aria-expanded={logOpen}
                onClick={() => setLogOpen((v) => !v)}
                className="border-[#475569] text-[#e2e8f0] hover:bg-[#26364e] hover:text-white"
              >
                {logOpen ? tx('收起', 'Hide') : tx('展开', 'Show')}
              </Button>
            </div>
          </div>
          {logOpen && (
            <div className="max-h-[210px] space-y-0.5 overflow-y-auto pr-1 font-mono text-[11px] leading-relaxed">
              {logs.map((item, idx) => (
                <div
                  key={`${item.jobId}-${idx}`}
                  className={
                    item.stream === 'status'
                      ? 'text-[#38BDF8]'
                      : 'whitespace-pre-wrap break-all text-[#E2E8F0]'
                  }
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
      <div className="space-y-3 border-t border-[#EEF2F7] pt-4">
        <div className="flex flex-wrap items-center justify-between gap-2.5">
          <div className="flex items-center gap-2 text-[13px] font-semibold text-[#0F172A]">
            <Download className="h-4 w-4 shrink-0 text-[#059669]" />
            <span>{tx('云端构建与拉包', 'Cloud Build')}</span>
          </div>
          <div className="flex min-w-0 flex-wrap items-center gap-2">
            <input
              type="text"
              aria-label={tx('GitHub 仓库', 'GitHub repo')}
              data-testid="cloud-repo-input"
              value={cloudRepo}
              onChange={(e) => {
                setCloudRepo(e.target.value);
                clearError('cloudRepo');
              }}
              placeholder="owner/repo"
              className={fieldClass(
                'cloudRepo',
                'w-full max-w-[190px] rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1 font-mono text-[12px] focus:outline-none',
              )}
            />
            <input
              type="text"
              aria-label={tx('构建分支', 'Build branch')}
              data-testid="cloud-branch-input"
              value={cloudBranch}
              onChange={(e) => {
                setCloudBranch(e.target.value);
                clearError('cloudBranch');
              }}
              placeholder="main"
              className={fieldClass(
                'cloudBranch',
                'w-[120px] rounded-lg border border-[#D8DEE8] bg-white px-2.5 py-1 font-mono text-[12px] focus:outline-none',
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
              {tx('云端构建', 'Build')}
            </Button>
            <Button
              size="xs"
              variant="secondary"
              leadingIcon={<Copy className="h-3 w-3" />}
              onClick={() =>
                void navigator.clipboard
                  ?.writeText('.\\scripts\\pull_build.ps1')
                  .then(() =>
                    notifySuccess(tx('已复制拉包命令', 'Copied pull_build.ps1')),
                  )
              }
            >
              {tx('复制命令', 'Copy Cmd')}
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
                className="space-y-1.5 rounded-xl border border-[#E5E9F0] bg-[#FAFBFD] p-3 text-[12px]"
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="truncate font-semibold text-[#0F172A]">{r.name}</span>
                  <span
                    className={`shrink-0 rounded-full px-2 py-0.5 text-[10.5px] font-semibold ${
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
                <div className="truncate font-mono text-[11px] text-[#64748B] tabular-nums">
                  {r.head_branch || 'main'} · {(r.head_sha || '').slice(0, 7)}
                </div>
                <div className="flex flex-wrap items-center justify-between gap-1.5 pt-1">
                  <span className="truncate text-[11px] text-[#475569]">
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
                    className="inline-flex shrink-0 items-center gap-0.5 text-[11px] font-semibold text-[#2563EB] hover:underline"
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

export default RemoteServersCard;
