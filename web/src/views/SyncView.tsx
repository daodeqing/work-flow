import {
  useCallback,
  useEffect,
  useMemo,
  useState,
  type FormEvent,
} from 'react';
import {
  ArrowRight,
  ArrowRightLeft,
  Check,
  Clock,
  Copy,
  Edit3,
  ExternalLink,
  FileCode2,
  FileText,
  FolderTree,
  GitBranch,
  Globe2,
  Layers,
  Loader2,
  Lock,
  Plus,
  RefreshCw,
  Save,
  Search,
  Sparkles,
  Trash2,
  Wand2,
} from 'lucide-react';
import { motion } from 'motion/react';
import { hubApi, openExternalUrl } from '../api/client';
import { InstructionSyncModal } from '../components/InstructionSyncModal';
import {
  SkillStudioModal,
  formatSkillTimestamp,
} from '../components/SkillStudioModal';
import { CLIENT_BRAND_THEMES } from '../components/StatusBadge';
import { Button, MorphButton, StretchToggle } from '../components/ui/Button';
import { LottieEmptyOrbit } from '../components/ui/LottieMicro';
import { SPRING_PILL_TRANSITION } from '../components/ui/motion';
import { useI18n } from '../i18n';
import type {
  BatchDeleteSkillItem,
  ClientInstructionDto,
  ClientSource,
  InstructionsOverviewResponse,
  ManagedSkillItemDto,
  PrimaryClient,
  PromptPresetDto,
  SkillWorkbenchResponse,
} from '../types/api';
import { PRIMARY_CLIENT_IDS } from '../utils/projects';

export type SyncScope = 'unified' | PrimaryClient;

export interface SyncNavigationIntent {
  id: number;
  scope?: SyncScope;
  openCreator?: boolean;
  inspectSlug?: string;
}

interface ClientMeta {
  id: PrimaryClient;
  name: string;
  shortName: string;
  fileBadge: string;
  zhDesc: string;
  enDesc: string;
  accentBar: string;
  softBg: string;
}

const CLIENT_METAS: ClientMeta[] = [
  {
    id: 'antigravity',
    name: 'Antigravity',
    shortName: 'Antigravity',
    fileBadge: 'GEMINI.md',
    zhDesc: '~/.gemini/GEMINI.md',
    enDesc: '~/.gemini/GEMINI.md',
    accentBar: 'from-[#2563EB] to-[#38BDF8]',
    softBg: 'radial-gradient(14rem 8rem at 100% 0%, rgb(37 99 235 / 0.11), transparent 70%)',
  },
  {
    id: 'codex',
    name: 'ChatGPT (Codex)',
    shortName: 'ChatGPT',
    fileBadge: 'AGENTS.md',
    zhDesc: '~/.codex/AGENTS.md',
    enDesc: '~/.codex/AGENTS.md',
    accentBar: 'from-[#059669] to-[#10B981]',
    softBg: 'radial-gradient(14rem 8rem at 100% 0%, rgb(5 150 105 / 0.11), transparent 70%)',
  },
  {
    id: 'claude',
    name: 'Claude',
    shortName: 'Claude',
    fileBadge: 'CLAUDE.md',
    zhDesc: '~/.claude/CLAUDE.md',
    enDesc: '~/.claude/CLAUDE.md',
    accentBar: 'from-[#EA580C] to-[#FB923C]',
    softBg: 'radial-gradient(14rem 8rem at 100% 0%, rgb(234 88 12 / 0.11), transparent 70%)',
  },
  {
    id: 't3',
    name: 'T3',
    shortName: 'T3',
    fileBadge: 'T3_INSTRUCTIONS.md',
    zhDesc: 'T3 指令与技能包',
    enDesc: 'T3 bundle',
    accentBar: 'from-[#7C3AED] to-[#A78BFA]',
    softBg: 'radial-gradient(14rem 8rem at 100% 0%, rgb(124 58 237 / 0.11), transparent 70%)',
  },
];

const PROMPT_CATEGORIES: { id: string; zh: string; en: string }[] = [
  { id: 'general', zh: '通用风格', en: 'General' },
  { id: 'coding', zh: '编码规范', en: 'Coding' },
  { id: 'review', zh: '评审把关', en: 'Review' },
  { id: 'writing', zh: '写作表达', en: 'Writing' },
];

function extractSubfileFolders(subfiles: string[]): string[] {
  const dirs = new Set<string>();
  for (const rel of subfiles) {
    const clean = rel.replace(/\\/g, '/');
    const slashIdx = clean.indexOf('/');
    if (slashIdx > 0) {
      dirs.add(`${clean.slice(0, slashIdx)}/`);
    }
  }
  return Array.from(dirs).slice(0, 4);
}

function formatCharBadge(chars: number, lang: 'zh' | 'en'): string {
  const formatted = chars.toLocaleString();
  return lang === 'zh' ? `${formatted} 字` : `${formatted} chars`;
}

function isClientSkillReadonly(
  skill: ManagedSkillItemDto,
  client: ClientSource,
): boolean {
  const clientLocs = skill.locations.filter((l) => l.client === client);
  if (clientLocs.length === 0) return Boolean(skill.readonly);
  return !clientLocs.some((l) => !l.readonly);
}

export interface SyncViewProps {
  embeddedInEcpa?: boolean;
  embeddedDark?: boolean;
  workbench?: SkillWorkbenchResponse | null;
  instructions?: InstructionsOverviewResponse | null;
  intent?: SyncNavigationIntent | null;
  onConsumeIntent?: () => void;
  onRefreshWorkbench?: () => Promise<void>;
  onDataUpdated?: (
    workbench: SkillWorkbenchResponse,
    instructions: InstructionsOverviewResponse,
  ) => void;
  onNotice: (msg: string) => void;
}

export function SyncView({
  embeddedInEcpa = false,
  embeddedDark = false,
  workbench: externalWorkbench,
  instructions: externalInstructions,
  intent,
  onConsumeIntent,
  onRefreshWorkbench,
  onDataUpdated,
  onNotice,
}: SyncViewProps) {
  const { tx, lang, clientLabel } = useI18n();

  const [workbench, setWorkbench] = useState<SkillWorkbenchResponse | null>(
    externalWorkbench ?? null,
  );
  const [instructions, setInstructions] =
    useState<InstructionsOverviewResponse | null>(externalInstructions ?? null);
  const [refreshing, setRefreshing] = useState(false);

  const [scope, setScope] = useState<SyncScope>('unified');
  const [skillSearch, setSkillSearch] = useState('');
  const [unifiedFilter, setUnifiedFilter] = useState<'all' | 'multi' | 'single' | 'rich'>('all');
  const [instructionsTab, setInstructionsTab] = useState<'files' | 'snippets'>('files');

  // Per-client instruction editor state
  const [draftByClient, setDraftByClient] = useState<Record<string, string>>({});
  const [dirtyByClient, setDirtyByClient] = useState<Record<string, boolean>>({});

  // Quick 1-click skill sync busy map (`${slug}:${client}`)
  const [syncingPills, setSyncingPills] = useState<Record<string, boolean>>({});
  // Per-client inline uninstall confirmation (`slug`)
  const [confirmUninstallSlug, setConfirmUninstallSlug] = useState<string | null>(null);
  const [uninstallingSlug, setUninstallingSlug] = useState<string | null>(null);
  // Multi-select batch delete state (unified & per-client)
  const [selectedUnifiedSlugs, setSelectedUnifiedSlugs] = useState<string[]>([]);
  const [confirmBatchUnified, setConfirmBatchUnified] = useState(false);
  const [batchDeletingUnified, setBatchDeletingUnified] = useState(false);
  const [selectedClientSlugs, setSelectedClientSlugs] = useState<string[]>([]);
  const [confirmBatchClient, setConfirmBatchClient] = useState(false);
  const [batchDeletingClient, setBatchDeletingClient] = useState(false);

  // Modals
  const [skillModal, setSkillModal] = useState<{
    open: boolean;
    mode: 'create' | 'inspect';
    skill?: ManagedSkillItemDto | null;
    defaultClient?: PrimaryClient | null;
  }>({ open: false, mode: 'create' });

  const [syncInstrModal, setSyncInstrModal] = useState<{
    open: boolean;
    source: PrimaryClient;
    draft?: string;
  }>({ open: false, source: 'codex' });

  // Modular Prompt Snippets CRUD state
  const [showPromptForm, setShowPromptForm] = useState(false);
  const [editingPromptId, setEditingPromptId] = useState<string | null>(null);
  const [promptName, setPromptName] = useState('');
  const [promptCategory, setPromptCategory] = useState('general');
  const [promptContent, setPromptContent] = useState('');
  const [promptClients, setPromptClients] = useState<ClientSource[]>(PRIMARY_CLIENT_IDS);
  const [savingPrompt, setSavingPrompt] = useState(false);

  useEffect(() => {
    if (externalWorkbench) {
      setWorkbench(externalWorkbench);
    }
  }, [externalWorkbench]);

  useEffect(() => {
    if (externalInstructions) {
      setInstructions(externalInstructions);
    }
  }, [externalInstructions]);

  const reloadStudioData = useCallback(async () => {
    setRefreshing(true);
    try {
      const [wb, ins] = await Promise.all([
        hubApi.getSkillsWorkbench(),
        hubApi.getInstructions(),
      ]);
      setWorkbench(wb);
      setInstructions(ins);
      if (onDataUpdated) {
        onDataUpdated(wb, ins);
      } else if (onRefreshWorkbench) {
        void onRefreshWorkbench();
      }
    } catch {
      // keep cached data cleanly
    } finally {
      setRefreshing(false);
    }
  }, [onDataUpdated, onRefreshWorkbench]);

  useEffect(() => {
    if (!externalWorkbench || !externalInstructions) {
      void reloadStudioData();
    }
  }, [externalInstructions, externalWorkbench, reloadStudioData]);

  const applySkillMutationLocally = useCallback(
    (slug: string, updatedSkill: ManagedSkillItemDto | null) => {
      setWorkbench((prev) => {
        if (!prev) return prev;
        const exists = prev.skills.some((s) => s.slug === slug);
        const nextSkills = updatedSkill
          ? exists
            ? prev.skills.map((s) => (s.slug === slug ? updatedSkill : s))
            : [updatedSkill, ...prev.skills]
          : prev.skills.filter((s) => s.slug !== slug);
        const nextCounts: Record<string, number> = {};
        for (const c of PRIMARY_CLIENT_IDS) {
          nextCounts[c] = nextSkills.filter((s) => s.installed_clients.includes(c)).length;
        }
        return { skills: nextSkills, client_counts: nextCounts };
      });
    },
    [],
  );

  const allSkills = useMemo(() => workbench?.skills ?? [], [workbench]);
  const clientInstructions = useMemo(() => instructions?.clients ?? [], [instructions]);
  const sharedPrompts = useMemo(() => instructions?.shared_prompts ?? [], [instructions]);

  // Populate clean personal instruction drafts whenever backend instructions arrive (without clobbering dirty edits)
  useEffect(() => {
    if (clientInstructions.length === 0) return;
    setDraftByClient((prev) => {
      const next = { ...prev };
      for (const item of clientInstructions) {
        if (!dirtyByClient[item.client]) {
          next[item.client] = item.user_content ?? '';
        }
      }
      return next;
    });
  }, [clientInstructions, dirtyByClient]);

  // Handle deep-link intent from Ctrl+K Command Palette
  useEffect(() => {
    if (!intent) return;
    if (intent.scope) {
      setScope(intent.scope);
    }
    if (intent.openCreator) {
      setSkillModal({
        open: true,
        mode: 'create',
        defaultClient:
          intent.scope && intent.scope !== 'unified' ? intent.scope : null,
      });
    } else if (intent.inspectSlug) {
      const match = allSkills.find((s) => s.slug === intent.inspectSlug);
      if (match) {
        setSkillModal({
          open: true,
          mode: 'inspect',
          skill: match,
          defaultClient: null,
        });
      }
    }
    onConsumeIntent?.();
  }, [allSkills, intent, onConsumeIntent]);

  const instructionByClient = useMemo(() => {
    const map = new Map<PrimaryClient, ClientInstructionDto>();
    for (const c of clientInstructions) {
      if (PRIMARY_CLIENT_IDS.includes(c.client as PrimaryClient)) {
        map.set(c.client as PrimaryClient, c);
      }
    }
    return map;
  }, [clientInstructions]);

  const skillCountByClient = useMemo(() => {
    const counts: Record<PrimaryClient, number> = {
      antigravity: 0,
      codex: 0,
      claude: 0,
      t3: 0,
    };
    for (const c of PRIMARY_CLIENT_IDS) {
      const fromBackend = workbench?.client_counts?.[c];
      if (typeof fromBackend === 'number' && Number.isFinite(fromBackend)) {
        counts[c] = fromBackend;
      } else {
        counts[c] = allSkills.filter((s) => s.installed_clients.includes(c)).length;
      }
    }
    return counts;
  }, [allSkills, workbench?.client_counts]);

  const filteredUnifiedSkills = useMemo(() => {
    const q = skillSearch.trim().toLowerCase();
    return allSkills.filter((sk) => {
      const primaryInstalled = sk.installed_clients.filter((c) =>
        PRIMARY_CLIENT_IDS.includes(c as PrimaryClient),
      );
      if (unifiedFilter === 'multi' && primaryInstalled.length < 2) return false;
      if (unifiedFilter === 'single' && primaryInstalled.length !== 1) return false;
      if (unifiedFilter === 'rich' && sk.subfiles.length === 0) return false;
      if (!q) return true;
      return (
        sk.name.toLowerCase().includes(q) ||
        sk.slug.toLowerCase().includes(q) ||
        sk.description.toLowerCase().includes(q) ||
        sk.subfiles.some((f) => f.toLowerCase().includes(q))
      );
    });
  }, [allSkills, skillSearch, unifiedFilter]);

  const activeClientMeta = useMemo(
    () =>
      scope === 'unified'
        ? null
        : CLIENT_METAS.find((m) => m.id === scope) ?? CLIENT_METAS[0],
    [scope],
  );

  const clientScopedSkills = useMemo(() => {
    if (scope === 'unified') return [];
    const q = skillSearch.trim().toLowerCase();
    return allSkills.filter((sk) => {
      if (!sk.installed_clients.includes(scope)) return false;
      if (!q) return true;
      return (
        sk.name.toLowerCase().includes(q) ||
        sk.slug.toLowerCase().includes(q) ||
        sk.description.toLowerCase().includes(q)
      );
    });
  }, [allSkills, scope, skillSearch]);

  const selectableUnifiedSlugs = useMemo(
    () => filteredUnifiedSkills.filter((sk) => !sk.readonly).map((sk) => sk.slug),
    [filteredUnifiedSkills],
  );

  const selectableClientSlugs = useMemo(() => {
    if (scope === 'unified') return [];
    return clientScopedSkills
      .filter((sk) => !isClientSkillReadonly(sk, scope))
      .map((sk) => sk.slug);
  }, [clientScopedSkills, scope]);

  // Reset selections & inline confirmations whenever active scope changes
  useEffect(() => {
    setSelectedUnifiedSlugs([]);
    setSelectedClientSlugs([]);
    setConfirmBatchUnified(false);
    setConfirmBatchClient(false);
    setConfirmUninstallSlug(null);
  }, [scope]);

  // Reset inline batch confirmations whenever search or unified filter changes
  useEffect(() => {
    setConfirmBatchUnified(false);
    setConfirmBatchClient(false);
  }, [skillSearch, unifiedFilter]);

  // Prune selections against currently visible selectable skills after filter/search/SSE changes
  useEffect(() => {
    const validUnified = new Set(selectableUnifiedSlugs);
    const nextUnified = selectedUnifiedSlugs.filter((slug) => validUnified.has(slug));
    if (nextUnified.length !== selectedUnifiedSlugs.length) {
      setSelectedUnifiedSlugs(nextUnified);
      setConfirmBatchUnified(false);
    } else if (selectedUnifiedSlugs.length === 0 && confirmBatchUnified) {
      setConfirmBatchUnified(false);
    }

    if (scope === 'unified') {
      if (selectedClientSlugs.length > 0) {
        setSelectedClientSlugs([]);
        setConfirmBatchClient(false);
      }
      return;
    }

    const validClient = new Set(selectableClientSlugs);
    const nextClient = selectedClientSlugs.filter((slug) => validClient.has(slug));
    if (nextClient.length !== selectedClientSlugs.length) {
      setSelectedClientSlugs(nextClient);
      setConfirmBatchClient(false);
    } else if (selectedClientSlugs.length === 0 && confirmBatchClient) {
      setConfirmBatchClient(false);
    }
  }, [
    scope,
    selectableUnifiedSlugs,
    selectableClientSlugs,
    selectedUnifiedSlugs,
    selectedClientSlugs,
    confirmBatchUnified,
    confirmBatchClient,
  ]);

  const handleQuickInstallSkill = async (
    skill: ManagedSkillItemDto,
    targetClient: PrimaryClient,
  ) => {
    const pillKey = `${skill.slug}:${targetClient}`;
    if (syncingPills[pillKey]) return;
    setSyncingPills((prev) => ({ ...prev, [pillKey]: true }));
    try {
      const sourceClient = skill.installed_clients[0];
      const res = await hubApi.syncSkill(skill.slug, {
        source_client: sourceClient,
        target_clients: [targetClient],
      });
      applySkillMutationLocally(skill.slug, res.skill);
      onNotice(
        tx(
          `已将「${skill.name}」安装同步到 ${clientLabel(targetClient)}`,
          `Installed "${skill.name}" to ${clientLabel(targetClient)}`,
        ),
      );
      await reloadStudioData();
    } catch (err) {
      onNotice(
        err instanceof Error ? err.message : tx('同步技能失败', 'Failed to sync skill'),
      );
    } finally {
      setSyncingPills((prev) => ({ ...prev, [pillKey]: false }));
    }
  };

  const handleSyncSkillToAllMissing = async (
    skill: ManagedSkillItemDto,
  ): Promise<boolean> => {
    const missing = PRIMARY_CLIENT_IDS.filter(
      (c) => !skill.installed_clients.includes(c),
    );
    if (missing.length === 0) return true;
    try {
      const res = await hubApi.syncSkill(skill.slug, {
        source_client: skill.installed_clients[0],
        target_clients: missing,
      });
      applySkillMutationLocally(skill.slug, res.skill);
      onNotice(
        tx(
          `已将「${skill.name}」同步至全部四端`,
          `Synced "${skill.name}" across all 4 clients`,
        ),
      );
      await reloadStudioData();
      return true;
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('全端同步失败', 'Sync failed'));
      return false;
    }
  };

  const handleUninstallFromClient = async (
    skill: ManagedSkillItemDto,
    client: PrimaryClient,
  ) => {
    setUninstallingSlug(skill.slug);
    try {
      const res = await hubApi.deleteSkill(skill.slug, { clients: [client] });
      applySkillMutationLocally(skill.slug, res.skill);
      setConfirmUninstallSlug(null);
      setSelectedClientSlugs((prev) => prev.filter((s) => s !== skill.slug));
      setConfirmBatchClient(false);
      onNotice(
        tx(
          `已卸载「${skill.name}」（已备份）`,
          `Removed "${skill.name}" (backed up)`,
        ),
      );
      await reloadStudioData();
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('卸载失败', 'Uninstall failed'));
    } finally {
      setUninstallingSlug(null);
    }
  };

  const toggleUnifiedSelect = (slug: string) => {
    setConfirmBatchUnified(false);
    setSelectedUnifiedSlugs((prev) =>
      prev.includes(slug) ? prev.filter((s) => s !== slug) : [...prev, slug],
    );
  };

  const handleSelectAllUnified = () => {
    setConfirmBatchUnified(false);
    setSelectedUnifiedSlugs(selectableUnifiedSlugs);
  };

  const handleClearUnified = () => {
    setConfirmBatchUnified(false);
    setSelectedUnifiedSlugs([]);
  };

  const handleBatchDeleteUnified = async () => {
    const visibleSelectable = new Set(selectableUnifiedSlugs);
    const items: BatchDeleteSkillItem[] = [];
    for (const slug of selectedUnifiedSlugs) {
      if (!visibleSelectable.has(slug)) continue;
      const sk = allSkills.find((s) => s.slug === slug);
      if (!sk || sk.readonly) continue;
      if (sk.locations.some((l) => l.readonly)) {
        const editableClients = sk.installed_clients.filter(
          (c) => !isClientSkillReadonly(sk, c),
        );
        if (editableClients.length > 0) {
          items.push({ slug: sk.slug, clients: editableClients });
        }
      } else {
        items.push({ slug: sk.slug, all: true });
      }
    }
    if (items.length === 0) return;

    setBatchDeletingUnified(true);
    try {
      const res = await hubApi.batchDeleteSkills({ items });
      setSelectedUnifiedSlugs([]);
      setConfirmBatchUnified(false);
      await reloadStudioData();

      if (res.failed.length > 0) {
        onNotice(
          tx(
            `已删除 ${res.deleted.length} 项，${res.failed.length} 项失败`,
            `Deleted ${res.deleted.length}, ${res.failed.length} failed`,
          ),
        );
      } else if (res.deleted.length > 0 && res.skipped_readonly.length > 0) {
        onNotice(
          tx(
            `已删除 ${res.deleted.length} 项，跳过 ${res.skipped_readonly.length} 项只读（已备份）`,
            `Deleted ${res.deleted.length}, skipped ${res.skipped_readonly.length} read-only (backed up)`,
          ),
        );
      } else if (res.deleted.length > 0) {
        onNotice(
          tx(
            `已批量删除 ${res.deleted.length} 项技能（已备份）`,
            `Deleted ${res.deleted.length} skills (backed up)`,
          ),
        );
      } else if (res.skipped_readonly.length > 0) {
        onNotice(
          tx(
            `已跳过 ${res.skipped_readonly.length} 项只读技能`,
            `Skipped ${res.skipped_readonly.length} read-only skills`,
          ),
        );
      }
    } catch (err) {
      onNotice(
        err instanceof Error ? err.message : tx('批量删除失败', 'Batch delete failed'),
      );
    } finally {
      setBatchDeletingUnified(false);
    }
  };

  const toggleClientSelect = (slug: string) => {
    setConfirmBatchClient(false);
    setSelectedClientSlugs((prev) =>
      prev.includes(slug) ? prev.filter((s) => s !== slug) : [...prev, slug],
    );
  };

  const handleSelectAllClient = () => {
    setConfirmBatchClient(false);
    setSelectedClientSlugs(selectableClientSlugs);
  };

  const handleClearClient = () => {
    setConfirmBatchClient(false);
    setSelectedClientSlugs([]);
  };

  const handleBatchUninstallClient = async (client: PrimaryClient) => {
    const visibleSelectable = new Set(selectableClientSlugs);
    const items: BatchDeleteSkillItem[] = selectedClientSlugs
      .filter((slug) => visibleSelectable.has(slug))
      .map((slug) => ({
        slug,
        clients: [client],
      }));
    if (items.length === 0) return;

    setBatchDeletingClient(true);
    try {
      const res = await hubApi.batchDeleteSkills({ items });
      setSelectedClientSlugs([]);
      setConfirmBatchClient(false);
      await reloadStudioData();

      if (res.failed.length > 0) {
        onNotice(
          tx(
            `已卸载 ${res.deleted.length} 项，${res.failed.length} 项失败`,
            `Removed ${res.deleted.length}, ${res.failed.length} failed`,
          ),
        );
      } else if (res.deleted.length > 0 && res.skipped_readonly.length > 0) {
        onNotice(
          tx(
            `已从 ${clientLabel(client)} 卸载 ${res.deleted.length} 项，跳过 ${res.skipped_readonly.length} 项只读（已备份）`,
            `Removed ${res.deleted.length} from ${clientLabel(client)}, skipped ${res.skipped_readonly.length} read-only (backed up)`,
          ),
        );
      } else if (res.deleted.length > 0) {
        onNotice(
          tx(
            `已从 ${clientLabel(client)} 卸载 ${res.deleted.length} 项技能（已备份）`,
            `Removed ${res.deleted.length} from ${clientLabel(client)} (backed up)`,
          ),
        );
      } else if (res.skipped_readonly.length > 0) {
        onNotice(
          tx(
            `已跳过 ${res.skipped_readonly.length} 项只读技能`,
            `Skipped ${res.skipped_readonly.length} read-only skills`,
          ),
        );
      }
    } catch (err) {
      onNotice(
        err instanceof Error ? err.message : tx('批量卸载失败', 'Batch uninstall failed'),
      );
    } finally {
      setBatchDeletingClient(false);
    }
  };

  const handleSaveClientInstruction = async (
    client: PrimaryClient,
  ): Promise<boolean> => {
    const content = draftByClient[client] ?? '';
    try {
      const saved = await hubApi.updateClientInstruction(client, {
        content,
        mode: 'user_preserve_managed',
      });
      setInstructions((prev) =>
        prev
          ? {
              ...prev,
              clients: prev.clients.map((c) => (c.client === client ? saved : c)),
            }
          : prev,
      );
      setDirtyByClient((prev) => ({ ...prev, [client]: false }));
      onNotice(
        tx(
          `${clientLabel(client)} 个人指令已保存（原文件已自动备份）`,
          `Saved ${clientLabel(client)} personal instructions`,
        ),
      );
      await reloadStudioData();
      return true;
    } catch (err) {
      onNotice(
        err instanceof Error ? err.message : tx('保存个人指令失败', 'Failed to save instructions'),
      );
      return false;
    }
  };

  const handleCopyT3FullBundle = async (): Promise<boolean> => {
    const t3Instr = (draftByClient.t3 ?? '').trim();
    const t3Skills = allSkills.filter((s) => s.installed_clients.includes('t3'));
    const parts: string[] = [];
    if (t3Instr) {
      parts.push(`# T3 Personal Instructions\n\n${t3Instr}`);
    }
    if (t3Skills.length > 0) {
      parts.push(
        `# T3 Installed Skills (${t3Skills.length})\n\n${t3Skills
          .map((s) => `- **${s.name}** (\`${s.slug}\`): ${s.description}`)
          .join('\n')}`,
      );
    }
    const text =
      parts.join('\n\n---\n\n') ||
      tx('# T3 指令与技能包\n\n当前暂无内容。', '# T3 Bundle\n\nEmpty.');
    await navigator.clipboard?.writeText(text).catch(() => undefined);
    onNotice(tx('已复制 T3 完整指令与技能包', 'Copied T3 full bundle'));
    return true;
  };

  // Modular prompt snippet helpers
  const resetPromptForm = () => {
    setEditingPromptId(null);
    setPromptName('');
    setPromptCategory('general');
    setPromptContent('');
    setPromptClients(PRIMARY_CLIENT_IDS);
    setShowPromptForm(false);
  };

  const startEditPrompt = (preset: PromptPresetDto) => {
    setEditingPromptId(preset.id);
    setPromptName(preset.name);
    setPromptCategory(preset.category || 'general');
    setPromptContent(preset.content);
    const cleaned = preset.target_clients.filter((c) =>
      PRIMARY_CLIENT_IDS.includes(c as PrimaryClient),
    );
    setPromptClients(cleaned.length > 0 ? cleaned : PRIMARY_CLIENT_IDS);
    setShowPromptForm(true);
  };

  const handleSavePrompt = async (e: FormEvent) => {
    e.preventDefault();
    if (!promptName.trim() || !promptContent.trim()) return;
    setSavingPrompt(true);
    try {
      const target_clients =
        promptClients.length > 0 ? promptClients : PRIMARY_CLIENT_IDS;
      if (editingPromptId) {
        await hubApi.updatePrompt(editingPromptId, {
          name: promptName.trim(),
          category: promptCategory,
          content: promptContent.trim(),
          target_clients,
        });
        onNotice(tx('模块化提示词已更新', 'Snippet updated'));
      } else {
        await hubApi.createPrompt({
          name: promptName.trim(),
          category: promptCategory,
          content: promptContent.trim(),
          enabled: true,
          target_clients,
        });
        onNotice(tx('模块化提示词已创建', 'Snippet created'));
      }
      resetPromptForm();
      await reloadStudioData();
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('保存失败', 'Save failed'));
    } finally {
      setSavingPrompt(false);
    }
  };

  const handleTogglePromptEnabled = async (preset: PromptPresetDto) => {
    const nextEnabled = !preset.enabled;
    setInstructions((prev) =>
      prev
        ? {
            ...prev,
            shared_prompts: prev.shared_prompts.map((p) =>
              p.id === preset.id ? { ...p, enabled: nextEnabled } : p,
            ),
          }
        : prev,
    );
    try {
      await hubApi.updatePrompt(preset.id, { enabled: nextEnabled });
      await reloadStudioData();
    } catch (err) {
      await reloadStudioData();
      onNotice(err instanceof Error ? err.message : tx('切换失败', 'Toggle failed'));
    }
  };

  const handleDeletePrompt = async (preset: PromptPresetDto) => {
    try {
      await hubApi.deletePrompt(preset.id);
      setInstructions((prev) =>
        prev
          ? {
              ...prev,
              shared_prompts: prev.shared_prompts.filter((p) => p.id !== preset.id),
            }
          : prev,
      );
      onNotice(tx(`已删除「${preset.name}」`, `Deleted "${preset.name}"`));
      await reloadStudioData();
    } catch (err) {
      onNotice(err instanceof Error ? err.message : tx('删除失败', 'Delete failed'));
    }
  };

  const categoryLabel = (cat: string) => {
    const found = PROMPT_CATEGORIES.find((c) => c.id === cat);
    if (!found) return cat;
    return lang === 'zh' ? found.zh : found.en;
  };

  const renderSkillProvenance = (sk: ManagedSkillItemDto) => {
    const installedLabel = formatSkillTimestamp(sk.installed_at);
    const updatedLabel = formatSkillTimestamp(sk.updated_at);
    if (!installedLabel && !updatedLabel && !sk.source_url) {
      return null;
    }
    return (
      <div
        data-testid={`skill-meta-${sk.slug}`}
        className="flex flex-wrap items-center gap-x-2.5 gap-y-1 text-[11px] text-[#64748B] tabular-nums"
      >
        {installedLabel && (
          <span
            title={sk.installed_at ?? undefined}
            className="inline-flex items-center gap-1"
          >
            <Clock className="h-3 w-3 shrink-0 opacity-75" />
            <span>
              {tx('安装', 'Installed')} {installedLabel}
            </span>
          </span>
        )}
        {updatedLabel && (
          <span
            title={sk.updated_at ?? undefined}
            className="inline-flex items-center gap-1"
          >
            <RefreshCw className="h-2.5 w-2.5 shrink-0 opacity-75" />
            <span>
              {tx('更新', 'Updated')} {updatedLabel}
            </span>
          </span>
        )}
        {sk.source_url && (
          <a
            href={sk.source_url}
            target="_blank"
            rel="noreferrer"
            title={sk.source_url}
            onClick={(e) => {
              e.preventDefault();
              e.stopPropagation();
              if (sk.source_url) {
                void openExternalUrl(sk.source_url);
              }
            }}
            className="inline-flex items-center gap-1 rounded-full border border-[#E2E8F0] bg-[#F8FAFC] px-2 py-0.5 text-[11px] font-medium text-[#334155] hover:border-[#2563EB] hover:bg-[#EFF6FF] hover:text-[#1D4ED8] transition-colors max-w-[200px]"
          >
            <GitBranch className="h-2.5 w-2.5 shrink-0" />
            <span className="truncate">
              {sk.source_repo ? `GitHub · ${sk.source_repo}` : tx('GitHub 源', 'GitHub')}
            </span>
            <ExternalLink className="h-2.5 w-2.5 shrink-0 opacity-70" />
          </a>
        )}
      </div>
    );
  };

  return (
    <div
      className={
        embeddedInEcpa
          ? embeddedDark
            ? 'wf-embedded-dark space-y-6'
            : 'wf-embedded-light space-y-6'
          : 'space-y-6'
      }
    >
      {/* Unified Single-Row Masthead */}
      <div className="flex min-h-[40px] flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3 min-w-0">
          <h1 className="text-[22px] font-semibold leading-tight tracking-[-0.025em] text-[#0F172A]">
            {tx('技能与指令', 'Skills & Instructions')}
          </h1>
          <span className="rounded-full border border-[#E3E8F0] bg-white px-2.5 py-0.5 text-[12px] font-medium text-[#475569] tabular-nums">
            {tx(`${allSkills.length} 项`, `${allSkills.length}`)}
          </span>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Button
            data-testid="open-instruction-sync-btn"
            variant="secondary"
            size="sm"
            leadingIcon={<ArrowRightLeft className="h-3.5 w-3.5 text-[#059669]" />}
            onClick={() =>
              setSyncInstrModal({
                open: true,
                source: scope === 'unified' ? 'codex' : scope,
                draft: scope === 'unified' ? undefined : draftByClient[scope],
              })
            }
          >
            {tx('跨端同步指令', 'Sync Rules')}
          </Button>

          <Button
            data-testid="open-skill-creator-btn"
            variant="primary"
            size="sm"
            leadingIcon={<Plus className="h-3.5 w-3.5" />}
            onClick={() =>
              setSkillModal({
                open: true,
                mode: 'create',
                defaultClient: scope === 'unified' ? null : scope,
              })
            }
          >
            {tx('新建技能', 'New Skill')}
          </Button>

          <Button
            data-testid="refresh-skills-workbench-btn"
            variant="subtle"
            size="sm"
            loading={refreshing}
            leadingIcon={<RefreshCw className="h-3.5 w-3.5" />}
            onClick={() => void reloadStudioData()}
          >
            {tx('刷新', 'Refresh')}
          </Button>
        </div>
      </div>

      {/* Calm Segmented Scope Switcher (Motion Spring Pill) */}
      <div className="flex flex-wrap items-center justify-between gap-2.5">
        <div
          data-testid="skills-scope-switcher"
          role="tablist"
          aria-label={tx('管理模式切换', 'Management scope switcher')}
          className="relative flex flex-wrap items-center gap-0.5 rounded-xl border border-[#E3E8F0] bg-[#F1F4F9] p-1"
        >
          <button
            type="button"
            role="tab"
            aria-selected={scope === 'unified'}
            data-testid="scope-tab-unified"
            onClick={() => {
              setScope('unified');
              setConfirmUninstallSlug(null);
            }}
            className={`tactile-press relative inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-[13px] font-semibold ${
              scope === 'unified'
                ? 'text-[#0F172A]'
                : 'text-[#475569] hover:text-[#0F172A]'
            }`}
          >
            {scope === 'unified' && (
              <motion.span
                layoutId="sync-scope-pill"
                aria-hidden="true"
                transition={SPRING_PILL_TRANSITION}
                className="pointer-events-none absolute inset-0 rounded-lg border border-[#E2E8F0] bg-white shadow-[0_1px_2px_rgb(15_23_42/0.07)]"
              />
            )}
            <span className="relative z-10 inline-flex items-center gap-1.5">
              <Globe2 className="h-3.5 w-3.5 text-[#2563EB]" />
              <span>{tx('统一管理', 'Unified')}</span>
              <span className="rounded-full bg-[#EFF6FF] px-2 py-0.2 text-[11.5px] font-semibold text-[#1D4ED8] tabular-nums">
                {allSkills.length}
              </span>
            </span>
          </button>

          {CLIENT_METAS.map((client) => {
            const active = scope === client.id;
            const brand = CLIENT_BRAND_THEMES[client.id];
            const count = skillCountByClient[client.id];
            return (
              <button
                key={client.id}
                type="button"
                role="tab"
                aria-selected={active}
                data-testid={`scope-tab-${client.id}`}
                onClick={() => {
                  setScope(client.id);
                  setConfirmUninstallSlug(null);
                }}
                className={`tactile-press relative inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-[13px] font-semibold ${
                  active
                    ? 'text-[#0F172A]'
                    : 'text-[#475569] hover:text-[#0F172A]'
                }`}
              >
                {active && (
                  <motion.span
                    layoutId="sync-scope-pill"
                    aria-hidden="true"
                    transition={SPRING_PILL_TRANSITION}
                    className="pointer-events-none absolute inset-0 rounded-lg border border-[#E2E8F0] bg-white shadow-[0_1px_2px_rgb(15_23_42/0.07)]"
                  />
                )}
                <span className="relative z-10 inline-flex items-center gap-1.5">
                  <span className={`h-2 w-2 rounded-full shrink-0 ${brand.dotCls}`} />
                  <span>{client.name}</span>
                  <span className="text-[11.5px] text-[#526074] tabular-nums">{count}</span>
                </span>
              </button>
            );
          })}
        </div>
      </div>

      {/* =====================================================================
          MODE A: UNIFIED CROSS-CLIENT STUDIO (`统一管理`)
         ===================================================================== */}
      {scope === 'unified' ? (
        <div className="space-y-6">
          {/* 4 Live Client Status & Instruction Quick-Jump Cards */}
          <div
            data-testid="sync-client-cards"
            className="grid grid-cols-1 gap-4 sm:grid-cols-2 xl:grid-cols-4"
          >
            {CLIENT_METAS.map((client) => {
              const ins = instructionByClient.get(client.id);
              const skillCount = skillCountByClient[client.id];
              const brand = CLIENT_BRAND_THEMES[client.id];
              const cleanSnippet = (ins?.user_content ?? '')
                .replace(/\s+/g, ' ')
                .trim();

              return (
                <div
                  key={client.id}
                  data-testid={`sync-client-card-${client.id}`}
                  onClick={() => setScope(client.id)}
                  className="surface-card tactile-card-press relative cursor-pointer overflow-hidden rounded-2xl p-5 space-y-3"
                >
                  <div
                    aria-hidden="true"
                    className={`absolute inset-x-0 top-0 h-[2px] opacity-75 bg-gradient-to-r ${client.accentBar}`}
                  />
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0">
                      <div className="flex items-center gap-2">
                        <span className={`h-2.5 w-2.5 rounded-full shrink-0 ${brand.dotCls}`} />
                        <h2 className="text-[15px] font-semibold text-[#0F172A] truncate">
                          {client.name}
                        </h2>
                      </div>
                      <div className="mt-1 text-[12px] font-mono text-[#526074] truncate">
                        {client.fileBadge}
                      </div>
                    </div>
                    <span className="shrink-0 whitespace-nowrap rounded-full border border-[#E3E8F0] bg-[#F8FAFC] px-2.5 py-0.5 text-[11.5px] font-medium text-[#334155] tabular-nums">
                      {ins && ins.char_count > 0
                        ? formatCharBadge(ins.char_count, lang)
                        : tx('待编写', 'Empty')}
                    </span>
                  </div>

                  <p className="text-[12.5px] leading-relaxed text-[#475569] truncate">
                    {cleanSnippet
                      ? cleanSnippet.slice(0, 72)
                      : tx('暂无个人指令', 'Empty')}
                  </p>

                  <div className="flex items-center justify-between border-t border-[#EEF2F7] pt-3 text-[12.5px]">
                    <span className="text-[#475569] tabular-nums">
                      {tx('已装技能', 'Skills')}{' '}
                      <strong className="font-semibold text-[#0F172A]">{skillCount}</strong>
                    </span>
                    <span className="inline-flex items-center gap-1 font-semibold text-[#2563EB]">
                      <span>{tx('独立管理', 'Manage')}</span>
                      <ArrowRight className="h-3 w-3" />
                    </span>
                  </div>
                </div>
              );
            })}
          </div>

          {/* SECTION 1: Unified Skills Matrix (`技能矩阵`) */}
          <section
            data-testid="skills-registry-section"
            className="surface-card relative overflow-hidden rounded-2xl p-5 space-y-4"
          >
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="flex flex-wrap items-center gap-2.5">
                <Layers className="h-4.5 w-4.5 text-[#2563EB]" />
                <h2 className="text-[16px] font-semibold text-[#0F172A]">
                  {tx('技能矩阵', 'Skills Matrix')}
                </h2>
                <span className="rounded-full border border-[#E3E8F0] bg-[#F8FAFC] px-2.5 py-0.5 text-[12px] font-medium text-[#475569] tabular-nums">
                  {filteredUnifiedSkills.length} / {allSkills.length}
                </span>
              </div>

              <div className="flex flex-wrap items-center gap-2.5">
                <div className="rubber-search-wrap w-52 sm:w-64">
                  <Search className="rubber-search-icon pointer-events-none absolute left-3 top-2.5 h-3.5 w-3.5 text-[#526074]" />
                  <input
                    type="text"
                    data-testid="skills-search-input"
                    value={skillSearch}
                    onChange={(e) => setSkillSearch(e.target.value)}
                    placeholder={tx('搜索技能…', 'Search skills...')}
                    className="rubber-input w-full rounded-xl border border-[#D6DCE6] bg-white pl-8.5 pr-3 py-1.5 text-[13px] text-[#0F172A] focus:outline-none"
                  />
                </div>

                <div
                  role="group"
                  aria-label={tx('筛选技能同步状态', 'Filter skills')}
                  className="relative inline-flex flex-wrap items-center gap-0.5 rounded-xl border border-[#E3E8F0] bg-[#F1F4F9] p-1"
                >
                  {(
                    [
                      { id: 'all', zh: '全部', en: 'All' },
                      { id: 'multi', zh: '多端共有', en: 'Multi-Client' },
                      { id: 'single', zh: '仅单端', en: 'Single-Client' },
                      { id: 'rich', zh: '含子文件', en: 'Subfiles' },
                    ] as const
                  ).map((f) => {
                    const active = unifiedFilter === f.id;
                    return (
                      <button
                        key={f.id}
                        type="button"
                        aria-pressed={active}
                        onClick={() => setUnifiedFilter(f.id)}
                        className={`tactile-press relative rounded-lg px-2.5 py-1 text-[12px] font-semibold ${
                          active
                            ? 'text-[#0F172A]'
                            : 'text-[#475569] hover:text-[#0F172A]'
                        }`}
                      >
                        {active && (
                          <motion.span
                            layoutId="sync-unified-filter-pill"
                            aria-hidden="true"
                            transition={SPRING_PILL_TRANSITION}
                            className="pointer-events-none absolute inset-0 rounded-lg border border-[#E2E8F0] bg-white shadow-[0_1px_2px_rgb(15_23_42/0.07)]"
                          />
                        )}
                        <span className="relative z-10">{tx(f.zh, f.en)}</span>
                      </button>
                    );
                  })}
                </div>
              </div>
            </div>

            {(selectableUnifiedSlugs.length > 0 || selectedUnifiedSlugs.length > 0) && (
              <div
                data-testid="unified-batch-bar"
                className="flex flex-wrap items-center justify-between gap-2 border-b border-[#EEF2F7] pb-3"
              >
                <div className="flex flex-wrap items-center gap-2">
                  <Button
                    data-testid="unified-select-all-btn"
                    variant="secondary"
                    size="xs"
                    onClick={handleSelectAllUnified}
                  >
                    {tx('全选', 'Select All')}
                  </Button>
                  {selectedUnifiedSlugs.length > 0 && (
                    <>
                      <span className="rounded-full border border-[#BFDBFE] bg-[#EFF6FF] px-2.5 py-0.5 text-[11.5px] font-semibold text-[#1D4ED8] tabular-nums">
                        {tx(`已选 ${selectedUnifiedSlugs.length}`, `${selectedUnifiedSlugs.length} selected`)}
                      </span>
                      <Button
                        data-testid="unified-clear-selection-btn"
                        variant="ghost"
                        size="xs"
                        onClick={handleClearUnified}
                      >
                        {tx('清空', 'Clear')}
                      </Button>
                    </>
                  )}
                </div>

                {selectedUnifiedSlugs.length > 0 && (
                  <div className="flex flex-wrap items-center gap-1.5">
                    {!confirmBatchUnified ? (
                      <Button
                        data-testid="unified-batch-delete-btn"
                        variant="danger"
                        size="xs"
                        leadingIcon={<Trash2 className="h-3 w-3" />}
                        onClick={() => setConfirmBatchUnified(true)}
                      >
                        {tx(
                          `批量删除 (${selectedUnifiedSlugs.length})`,
                          `Delete (${selectedUnifiedSlugs.length})`,
                        )}
                      </Button>
                    ) : (
                      <div
                        data-testid="unified-batch-confirm-bar"
                        className="flex flex-wrap items-center gap-1.5"
                      >
                        <span className="text-[12px] font-medium text-[#BE123C]">
                          {tx(
                            `删除 ${selectedUnifiedSlugs.length} 项？（自动备份）`,
                            `Delete ${selectedUnifiedSlugs.length}?`,
                          )}
                        </span>
                        <Button
                          data-testid="unified-batch-confirm-btn"
                          variant="danger"
                          size="xs"
                          loading={batchDeletingUnified}
                          onClick={() => void handleBatchDeleteUnified()}
                        >
                          {tx('确认删除', 'Confirm')}
                        </Button>
                        <Button
                          data-testid="unified-batch-cancel-btn"
                          variant="ghost"
                          size="xs"
                          disabled={batchDeletingUnified}
                          onClick={() => setConfirmBatchUnified(false)}
                        >
                          {tx('取消', 'Cancel')}
                        </Button>
                      </div>
                    )}
                  </div>
                )}
              </div>
            )}

            {filteredUnifiedSkills.length === 0 ? (
              <div className="rounded-xl border border-[#EEF2F7] bg-[#F8FAFC] p-10 text-center space-y-3">
                <LottieEmptyOrbit tone="blue" size={48} />
                <div className="text-[14.5px] font-semibold text-[#0F172A]">
                  {allSkills.length === 0
                    ? tx('暂无技能', 'No skills')
                    : tx('无匹配技能', 'No matches')}
                </div>
                <Button
                  variant="primary"
                  size="sm"
                  leadingIcon={<Plus className="h-3.5 w-3.5" />}
                  onClick={() =>
                    setSkillModal({ open: true, mode: 'create', defaultClient: null })
                  }
                >
                  {tx('新建技能', 'New Skill')}
                </Button>
              </div>
            ) : (
              <div className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3">
                {filteredUnifiedSkills.map((sk) => {
                  const folders = extractSubfileFolders(sk.subfiles);
                  const missingCount = PRIMARY_CLIENT_IDS.filter(
                    (c) => !sk.installed_clients.includes(c),
                  ).length;
                  const shortDesc =
                    sk.description.length > 180
                      ? `${sk.description.slice(0, 180)}…`
                      : sk.description || tx('查看 SKILL.md', 'View SKILL.md');
                  const isSelected = !sk.readonly && selectedUnifiedSlugs.includes(sk.slug);

                  return (
                    <article
                      key={sk.slug}
                      data-testid={`skill-card-${sk.slug}`}
                      onClick={() =>
                        setSkillModal({
                          open: true,
                          mode: 'inspect',
                          skill: sk,
                          defaultClient: null,
                        })
                      }
                      className={`tactile-card-press cursor-pointer rounded-2xl border bg-white p-4 flex flex-col justify-between gap-3.5 ${
                        isSelected
                          ? 'border-[#2563EB] ring-1 ring-[#BFDBFE]'
                          : 'border-[#E3E8F0] hover:border-[#CBD5E1]'
                      }`}
                    >
                      <div className="space-y-2 min-w-0">
                        <div className="flex items-start justify-between gap-2.5">
                          <label
                            onClick={(e) => e.stopPropagation()}
                            className={`mt-1 inline-flex shrink-0 items-center ${
                              sk.readonly ? 'cursor-not-allowed' : 'cursor-pointer'
                            }`}
                          >
                            <input
                              type="checkbox"
                              data-testid={`select-skill-${sk.slug}`}
                              aria-label={tx(`选择 ${sk.name}`, `Select ${sk.name}`)}
                              disabled={sk.readonly}
                              checked={isSelected}
                              onChange={() => toggleUnifiedSelect(sk.slug)}
                              className="h-3.5 w-3.5 rounded border-[#CBD5E1] text-[#2563EB] accent-[#2563EB] disabled:cursor-not-allowed disabled:opacity-45"
                            />
                          </label>
                          <div className="min-w-0 flex-1">
                            <div className="flex items-center gap-1.5">
                              <h3 className="text-[14.5px] font-semibold text-[#0F172A] truncate">
                                {sk.name}
                              </h3>
                              {sk.readonly && (
                                <span
                                  title={tx('内置只读技能', 'Built-in read-only')}
                                  className="inline-flex items-center gap-0.5 rounded-md border border-[#E3E8F0] bg-[#F8FAFC] px-1.5 py-0.2 text-[11px] font-semibold text-[#475569] shrink-0"
                                >
                                  <Lock className="h-2.5 w-2.5" />
                                  <span>{tx('内置', 'Built-in')}</span>
                                </span>
                              )}
                            </div>
                            {sk.slug !== sk.name && (
                              <div className="font-mono text-[11.5px] text-[#526074] truncate">
                                {sk.slug}
                              </div>
                            )}
                          </div>

                          {folders.length > 0 && (
                            <div className="flex flex-wrap items-center justify-end gap-1 shrink-0">
                              {folders.map((dir) => (
                                <span
                                  key={dir}
                                  className="rounded-md border border-[#E3E8F0] bg-[#F8FAFC] px-1.5 py-0.2 font-mono text-[11px] font-medium text-[#475569]"
                                >
                                  {dir}
                                </span>
                              ))}
                            </div>
                          )}
                        </div>

                        <div className="text-[13px] text-[#475569] line-clamp-2 break-words leading-[1.55]">
                          {shortDesc}
                        </div>

                        {renderSkillProvenance(sk)}
                      </div>

                      {/* 4 Interactive Client Presence Pills + Quick Actions */}
                      <div
                        className="space-y-2.5 border-t border-[#EEF2F7] pt-3"
                        onClick={(e) => e.stopPropagation()}
                      >
                        <div className="flex flex-wrap items-center gap-1.5">
                          {CLIENT_METAS.map((cm) => {
                            const installed = sk.installed_clients.includes(cm.id);
                            const brand = CLIENT_BRAND_THEMES[cm.id];
                            const pillKey = `${sk.slug}:${cm.id}`;
                            const busy = Boolean(syncingPills[pillKey]);

                            if (installed) {
                              return (
                                <button
                                  key={cm.id}
                                  type="button"
                                  title={tx(
                                    `${cm.shortName} 已安装`,
                                    `In ${cm.shortName}`,
                                  )}
                                  onClick={() =>
                                    setSkillModal({
                                      open: true,
                                      mode: 'inspect',
                                      skill: sk,
                                      defaultClient: cm.id,
                                    })
                                  }
                                  className={`tactile-press inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[11.5px] font-semibold ${brand.pillCls}`}
                                >
                                  <Check className="h-3 w-3 shrink-0" />
                                  <span>{cm.shortName}</span>
                                </button>
                              );
                            }

                            return (
                              <button
                                key={cm.id}
                                type="button"
                                data-testid={`quick-sync-${sk.slug}-${cm.id}`}
                                disabled={busy}
                                title={tx(
                                  `同步到 ${cm.shortName}`,
                                  `Add to ${cm.shortName}`,
                                )}
                                onClick={() => void handleQuickInstallSkill(sk, cm.id)}
                                className="tactile-press inline-flex items-center gap-0.5 rounded-full border border-dashed border-[#CBD5E1] bg-[#F8FAFC] px-2 py-0.5 text-[11.5px] font-medium text-[#475569] hover:border-[#2563EB] hover:bg-[#EFF6FF] hover:text-[#1D4ED8]"
                              >
                                {busy ? (
                                  <Loader2 className="h-2.5 w-2.5 animate-spin" />
                                ) : (
                                  <Plus className="h-2.5 w-2.5" />
                                )}
                                <span>{cm.shortName}</span>
                              </button>
                            );
                          })}
                        </div>

                        <div className="flex items-center justify-between gap-2">
                          <button
                            type="button"
                            data-testid={`inspect-skill-${sk.slug}`}
                            onClick={() =>
                              setSkillModal({
                                open: true,
                                mode: 'inspect',
                                skill: sk,
                                defaultClient: null,
                              })
                            }
                            className="tactile-press inline-flex items-center gap-1 text-[12.5px] font-semibold text-[#2563EB] hover:underline"
                          >
                            <FileText className="h-3.5 w-3.5" />
                            <span>
                              {sk.readonly
                                ? tx('查看 SKILL.md', 'Inspect')
                                : tx('编辑', 'Edit')}
                            </span>
                          </button>

                          {missingCount > 0 && (
                            <MorphButton
                              variant="subtle"
                              size="xs"
                              idleLabel={tx('同步四端', 'Sync All')}
                              loadingLabel={tx('同步中', 'Sync...')}
                              successLabel={tx('已同步', 'Synced')}
                              onAction={() => handleSyncSkillToAllMissing(sk)}
                            />
                          )}
                        </div>
                      </div>
                    </article>
                  );
                })}
              </div>
            )}
          </section>

          {/* SECTION 2: Cross-Client Personal Instructions Overview & Modular Snippets */}
          <section
            data-testid="prompts-center-section"
            className="surface-card relative overflow-hidden rounded-2xl p-5 space-y-4"
          >
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="flex items-center gap-2">
                <Wand2 className="h-4.5 w-4.5 text-[#059669]" />
                <h2 className="text-[16px] font-semibold text-[#0F172A]">
                  {tx('个人指令与片段', 'Instructions & Snippets')}
                </h2>
              </div>

              <div className="flex flex-wrap items-center gap-2">
                <div className="relative inline-flex items-center gap-0.5 rounded-xl border border-[#E3E8F0] bg-[#F1F4F9] p-1">
                  {(
                    [
                      { id: 'files', label: tx('指令文件', 'Files') },
                      {
                        id: 'snippets',
                        label: tx(`片段 (${sharedPrompts.length})`, `Snippets (${sharedPrompts.length})`),
                      },
                    ] as const
                  ).map((item) => {
                    const active = instructionsTab === item.id;
                    return (
                      <button
                        key={item.id}
                        type="button"
                        aria-pressed={active}
                        onClick={() => setInstructionsTab(item.id)}
                        className={`tactile-press relative rounded-lg px-2.5 py-1 text-[12px] font-semibold ${
                          active
                            ? 'text-[#0F172A]'
                            : 'text-[#475569] hover:text-[#0F172A]'
                        }`}
                      >
                        {active && (
                          <motion.span
                            layoutId="sync-instructions-tab-pill"
                            aria-hidden="true"
                            transition={SPRING_PILL_TRANSITION}
                            className="pointer-events-none absolute inset-0 rounded-lg border border-[#E2E8F0] bg-white shadow-[0_1px_2px_rgb(15_23_42/0.07)]"
                          />
                        )}
                        <span className="relative z-10">{item.label}</span>
                      </button>
                    );
                  })}
                </div>

                {instructionsTab === 'snippets' && (
                  <Button
                    data-testid="new-prompt-btn"
                    variant="accent"
                    size="xs"
                    leadingIcon={<Plus className="h-3 w-3" />}
                    onClick={() => {
                      if (showPromptForm && !editingPromptId) {
                        resetPromptForm();
                      } else {
                        resetPromptForm();
                        setShowPromptForm(true);
                      }
                    }}
                  >
                    {tx('新建片段', 'New Snippet')}
                  </Button>
                )}
              </div>
            </div>

            {instructionsTab === 'files' ? (
              <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
                {CLIENT_METAS.map((cm) => {
                  const ins = instructionByClient.get(cm.id);
                  const text = (ins?.user_content ?? '').trim();
                  const brand = CLIENT_BRAND_THEMES[cm.id];

                  return (
                    <div
                      key={cm.id}
                      className="rounded-2xl border border-[#E3E8F0] bg-[#FAFBFD] p-4 space-y-2.5"
                    >
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="flex items-center gap-2 min-w-0">
                          <span className={`h-2.5 w-2.5 rounded-full shrink-0 ${brand.dotCls}`} />
                          <span className="text-[14.5px] font-semibold text-[#0F172A]">
                            {cm.name}
                          </span>
                          <span className="rounded-md bg-white border border-[#E3E8F0] px-2 py-0.5 font-mono text-[11.5px] text-[#475569]">
                            {cm.fileBadge}
                          </span>
                        </div>
                        <span className="text-[12px] text-[#526074] tabular-nums">
                          {ins
                            ? `${ins.char_count.toLocaleString()} ${tx('字', 'chars')} · ${ins.line_count} ${tx('行', 'lines')}`
                            : '0'}
                        </span>
                      </div>

                      {ins?.file_path && (
                        <div className="font-mono text-[11.5px] text-[#526074] truncate" title={ins.file_path}>
                          {ins.file_path}
                        </div>
                      )}

                      <div className="editorial-prose h-28 overflow-y-auto rounded-xl border border-[#E3E8F0] bg-white p-3 text-[13px] text-[#334155] whitespace-pre-wrap break-words">
                        {text || tx('暂无个人指令', '(Empty)')}
                      </div>

                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <Button
                          variant="secondary"
                          size="xs"
                          leadingIcon={<Edit3 className="h-3 w-3 text-[#2563EB]" />}
                          onClick={() => setScope(cm.id)}
                        >
                          {tx('编辑', 'Edit')}
                        </Button>

                        {text.length > 0 && (
                          <Button
                            variant="subtle"
                            size="xs"
                            leadingIcon={<ArrowRightLeft className="h-3 w-3 text-[#059669]" />}
                            onClick={() =>
                              setSyncInstrModal({ open: true, source: cm.id })
                            }
                          >
                            {tx('同步', 'Sync')}
                          </Button>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            ) : (
              <div className="space-y-3">
                {showPromptForm && (
                  <form
                    data-testid="prompt-editor-form"
                    onSubmit={handleSavePrompt}
                    className="panel-enter rounded-xl border border-[#C4B5FD] bg-[#FAF8FF] p-3.5 space-y-3"
                  >
                    <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-12">
                      <input
                        type="text"
                        data-testid="prompt-name-input"
                        value={promptName}
                        onChange={(e) => setPromptName(e.target.value)}
                        placeholder={tx('片段名称', 'Snippet name')}
                        className="rubber-input sm:col-span-8 rounded-lg border border-[#CBD5E1] bg-white px-3 py-1.5 text-[13px] focus:outline-none"
                      />
                      <select
                        aria-label={tx('分类', 'Category')}
                        value={promptCategory}
                        onChange={(e) => setPromptCategory(e.target.value)}
                        className="sm:col-span-4 rounded-lg border border-[#CBD5E1] bg-white px-3 py-1.5 text-[13px] font-medium text-[#0F172A] focus:outline-none"
                      >
                        {PROMPT_CATEGORIES.map((c) => (
                          <option key={c.id} value={c.id}>
                            {lang === 'zh' ? c.zh : c.en}
                          </option>
                        ))}
                      </select>
                    </div>

                    <textarea
                      rows={3}
                      data-testid="prompt-content-input"
                      value={promptContent}
                      onChange={(e) => setPromptContent(e.target.value)}
                      placeholder={tx('规则片段内容…', 'Snippet content...')}
                      className="rubber-input w-full rounded-lg border border-[#CBD5E1] bg-white px-3 py-2 text-[13px] text-[#0F172A] focus:outline-none"
                    />

                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex flex-wrap items-center gap-1.5">
                        {CLIENT_METAS.map((c) => {
                          const active = promptClients.includes(c.id);
                          const brand = CLIENT_BRAND_THEMES[c.id];
                          return (
                            <button
                              key={c.id}
                              type="button"
                              onClick={() =>
                                setPromptClients((prev) =>
                                  prev.includes(c.id)
                                    ? prev.filter((x) => x !== c.id)
                                    : [...prev, c.id],
                                )
                              }
                              className={`tactile-press inline-flex items-center gap-1 rounded-full border px-2.5 py-0.5 text-[11.5px] font-semibold ${
                                active
                                  ? brand.pillCls
                                  : 'border-[#DCE4F0] bg-white text-[#94A3B8]'
                              }`}
                            >
                              <span>{c.shortName}</span>
                            </button>
                          );
                        })}
                      </div>

                      <div className="flex items-center gap-2">
                        <Button
                          type="submit"
                          data-testid="prompt-save-btn"
                          variant="primary"
                          size="xs"
                          loading={savingPrompt}
                          disabled={!promptName.trim() || !promptContent.trim()}
                        >
                          {editingPromptId ? tx('保存修改', 'Update') : tx('创建片段', 'Create')}
                        </Button>
                        <Button variant="secondary" size="xs" onClick={resetPromptForm}>
                          {tx('取消', 'Cancel')}
                        </Button>
                      </div>
                    </div>
                  </form>
                )}

                {sharedPrompts.length === 0 ? (
                  <div className="rounded-xl border border-dashed border-[#CBD5E1] bg-[#F8FAFD] p-6 text-center space-y-1.5">
                    <Sparkles className="mx-auto h-5 w-5 text-[#7C3AED]" />
                    <div className="text-[13px] font-semibold text-[#0F172A]">
                      {tx('暂无片段', 'No snippets')}
                    </div>
                  </div>
                ) : (
                  <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
                    {sharedPrompts.map((preset) => (
                      <article
                        key={preset.id}
                        data-testid={`prompt-card-${preset.id}`}
                        className="rounded-2xl border border-[#DCE4F0] bg-white p-3.5 space-y-2"
                      >
                        <div className="flex items-center justify-between gap-2">
                          <div className="flex items-center gap-1.5 min-w-0">
                            <h3 className="text-[13.5px] font-bold text-[#0F172A] truncate">
                              {preset.name}
                            </h3>
                            <span className="rounded-full bg-[#F5F3FF] border border-[#DDD6FE] px-2 py-0.2 text-[10.5px] font-semibold text-[#6D28D9]">
                              {categoryLabel(preset.category)}
                            </span>
                          </div>
                          <StretchToggle
                            checked={preset.enabled}
                            label={preset.enabled ? tx('启用', 'On') : tx('停用', 'Off')}
                            onChange={() => void handleTogglePromptEnabled(preset)}
                            className="!py-0.5 !px-2 !text-[11px]"
                          />
                        </div>

                        <div className="rounded-lg border border-[#EEF3FA] bg-[#F8FAFD] px-2.5 py-1.5 text-[12px] text-[#475569] line-clamp-3 break-words">
                          {preset.content.slice(0, 220)}
                        </div>

                        <div className="flex items-center justify-end gap-1.5">
                          <Button
                            variant="ghost"
                            size="xs"
                            leadingIcon={<Edit3 className="h-3 w-3" />}
                            onClick={() => startEditPrompt(preset)}
                          >
                            {tx('编辑', 'Edit')}
                          </Button>
                          <Button
                            variant="danger"
                            size="xs"
                            leadingIcon={<Trash2 className="h-3 w-3" />}
                            onClick={() => void handleDeletePrompt(preset)}
                          >
                            {tx('删除', 'Delete')}
                          </Button>
                        </div>
                      </article>
                    ))}
                  </div>
                )}
              </div>
            )}
          </section>
        </div>
      ) : (
        /* ===================================================================
           MODE B: PER-CLIENT DEDICATED STUDIO (`Antigravity` | `ChatGPT` | `Claude` | `T3`)
           =================================================================== */
        activeClientMeta && (
          <div className="grid grid-cols-1 gap-5 lg:grid-cols-12 lg:items-stretch">
            {/* Left Pane: Live Personal Instructions Editor for THIS Client */}
            <section
              data-testid="client-instruction-panel"
              className="surface-card relative flex flex-col overflow-hidden rounded-2xl p-5 space-y-3.5 lg:col-span-6 lg:h-[640px]"
            >
              <div
                aria-hidden="true"
                className={`absolute inset-x-0 top-0 h-[2px] opacity-80 bg-gradient-to-r ${activeClientMeta.accentBar}`}
              />

              <div className="shrink-0 flex flex-wrap items-start justify-between gap-2">
                <div className="min-w-0">
                  <div className="flex flex-wrap items-center gap-2">
                    <h2 className="text-[16px] font-semibold text-[#0F172A]">
                      {`${activeClientMeta.name} · ${tx('个人指令', 'Personal Instructions')}`}
                    </h2>
                    <span className="rounded-md border border-[#E3E8F0] bg-[#F8FAFC] px-2 py-0.5 font-mono text-[11.5px] font-semibold text-[#334155]">
                      {activeClientMeta.fileBadge}
                    </span>
                    {dirtyByClient[activeClientMeta.id] && (
                      <span className="rounded-full bg-[#FEF3C7] border border-[#FCD34D] px-2 py-0.5 text-[11px] font-semibold text-[#92400E]">
                        {tx('未保存', 'Unsaved')}
                      </span>
                    )}
                  </div>
                  <div className="mt-1 font-mono text-[12px] text-[#526074] break-all">
                    {instructionByClient.get(activeClientMeta.id)?.file_path ||
                      (lang === 'zh' ? activeClientMeta.zhDesc : activeClientMeta.enDesc)}
                  </div>
                </div>

                <span className="text-[12px] font-medium text-[#526074] tabular-nums shrink-0">
                  {formatCharBadge((draftByClient[activeClientMeta.id] ?? '').length, lang)}
                </span>
              </div>

              <textarea
                rows={16}
                data-testid="client-instruction-editor"
                value={draftByClient[activeClientMeta.id] ?? ''}
                onChange={(e) => {
                  const val = e.target.value;
                  setDraftByClient((prev) => ({ ...prev, [activeClientMeta.id]: val }));
                  setDirtyByClient((prev) => ({ ...prev, [activeClientMeta.id]: true }));
                }}
                placeholder={tx(
                  `编写 ${activeClientMeta.shortName} 指令（${activeClientMeta.fileBadge}）…`,
                  `Edit ${activeClientMeta.shortName} (${activeClientMeta.fileBadge})...`,
                )}
                className="editorial-prose rubber-input min-h-[260px] flex-1 w-full resize-none rounded-xl border border-[#D6DCE6] bg-[#FAFBFD] px-4 py-3 text-[13.5px] text-[#0F172A] focus:bg-white focus:outline-none"
              />

              <div className="shrink-0 flex flex-wrap items-center justify-between gap-2 pt-0.5">
                <div className="flex flex-wrap items-center gap-2">
                  <MorphButton
                    data-testid="save-client-instruction-btn"
                    variant="primary"
                    size="sm"
                    idleLabel={tx('保存指令', 'Save')}
                    loadingLabel={tx('保存中…', 'Saving...')}
                    successLabel={tx('已保存', 'Saved')}
                    idleIcon={<Save className="h-3.5 w-3.5" />}
                    onAction={() => handleSaveClientInstruction(activeClientMeta.id)}
                  />

                  <Button
                    variant="secondary"
                    size="sm"
                    leadingIcon={<Copy className="h-3.5 w-3.5" />}
                    onClick={() => {
                      const txt = draftByClient[activeClientMeta.id] ?? '';
                      void navigator.clipboard?.writeText(txt);
                      onNotice(tx('已复制当前指令全文', 'Copied instructions'));
                    }}
                  >
                    {tx('复制', 'Copy')}
                  </Button>

                  {activeClientMeta.id === 't3' && (
                    <MorphButton
                      variant="accent"
                      size="sm"
                      idleLabel={tx('复制汇总包', 'Copy Bundle')}
                      loadingLabel={tx('复制中', 'Copy...')}
                      successLabel={tx('已复制', 'Copied')}
                      idleIcon={<Copy className="h-3.5 w-3.5" />}
                      onAction={handleCopyT3FullBundle}
                    />
                  )}
                </div>

                <Button
                  data-testid="sync-client-instruction-btn"
                  variant="subtle"
                  size="sm"
                  leadingIcon={<ArrowRightLeft className="h-3.5 w-3.5 text-[#059669]" />}
                  onClick={() =>
                    setSyncInstrModal({
                      open: true,
                      source: activeClientMeta.id,
                      draft: draftByClient[activeClientMeta.id] ?? '',
                    })
                  }
                >
                  {tx('同步', 'Sync')}
                </Button>
              </div>
            </section>

            {/* Right Pane: Installed Skills Dedicated to THIS Client */}
            <section
              data-testid="client-skills-panel"
              className="surface-card relative flex flex-col overflow-hidden rounded-2xl p-5 space-y-3.5 lg:col-span-6 lg:h-[640px]"
            >
              <div
                aria-hidden="true"
                className={`absolute inset-x-0 top-0 h-[2px] opacity-80 bg-gradient-to-r ${activeClientMeta.accentBar}`}
              />

              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <FolderTree className="h-4 w-4 text-[#2563EB]" />
                  <h2 className="text-[16px] font-semibold text-[#0F172A]">
                    {`${activeClientMeta.shortName} ${tx('已装技能', 'Skills')}`}
                  </h2>
                  <span className="rounded-full border border-[#E3E8F0] bg-[#F8FAFC] px-2.5 py-0.5 text-[12px] font-medium text-[#475569] tabular-nums">
                    {clientScopedSkills.length}
                  </span>
                </div>

                <Button
                  data-testid="create-client-skill-btn"
                  variant="primary"
                  size="xs"
                  leadingIcon={<Plus className="h-3.5 w-3.5" />}
                  onClick={() =>
                    setSkillModal({
                      open: true,
                      mode: 'create',
                      defaultClient: activeClientMeta.id,
                    })
                  }
                >
                  {tx('新建技能', 'New Skill')}
                </Button>
              </div>

              <div className="rubber-search-wrap">
                <Search className="rubber-search-icon pointer-events-none absolute left-3 top-2.5 h-3.5 w-3.5 text-[#526074]" />
                <input
                  type="text"
                  value={skillSearch}
                  onChange={(e) => setSkillSearch(e.target.value)}
                  placeholder={tx(
                    `筛选 ${activeClientMeta.shortName} 技能…`,
                    `Filter ${activeClientMeta.shortName}...`,
                  )}
                  className="rubber-input w-full rounded-xl border border-[#D6DCE6] bg-white pl-8.5 pr-3 py-1.5 text-[13px] text-[#0F172A] focus:outline-none"
                />
              </div>

              {clientScopedSkills.length > 0 &&
                (selectableClientSlugs.length > 0 || selectedClientSlugs.length > 0) && (
                  <div
                    data-testid="client-batch-bar"
                    className="flex flex-wrap items-center justify-between gap-2 border-y border-[#EEF2F7] py-2"
                  >
                    <div className="flex flex-wrap items-center gap-2">
                      <Button
                        data-testid="client-select-all-btn"
                        variant="secondary"
                        size="xs"
                        onClick={handleSelectAllClient}
                      >
                        {tx('全选', 'Select All')}
                      </Button>
                      {selectedClientSlugs.length > 0 && (
                        <>
                          <span className="rounded-full border border-[#BFDBFE] bg-[#EFF6FF] px-2.5 py-0.5 text-[11.5px] font-semibold text-[#1D4ED8] tabular-nums">
                            {tx(
                              `已选 ${selectedClientSlugs.length}`,
                              `${selectedClientSlugs.length} selected`,
                            )}
                          </span>
                          <Button
                            data-testid="client-clear-selection-btn"
                            variant="ghost"
                            size="xs"
                            onClick={handleClearClient}
                          >
                            {tx('清空', 'Clear')}
                          </Button>
                        </>
                      )}
                    </div>

                    {selectedClientSlugs.length > 0 && (
                      <div className="flex flex-wrap items-center gap-1.5">
                        {!confirmBatchClient ? (
                          <Button
                            data-testid="client-batch-uninstall-btn"
                            variant="danger"
                            size="xs"
                            leadingIcon={<Trash2 className="h-3 w-3" />}
                            onClick={() => setConfirmBatchClient(true)}
                          >
                            {tx(
                              `批量卸载 (${selectedClientSlugs.length})`,
                              `Remove (${selectedClientSlugs.length})`,
                            )}
                          </Button>
                        ) : (
                          <div
                            data-testid="client-batch-confirm-bar"
                            className="flex flex-wrap items-center gap-1.5"
                          >
                            <span className="text-[12px] font-medium text-[#BE123C]">
                              {tx(
                                `卸载 ${selectedClientSlugs.length} 项？`,
                                `Remove ${selectedClientSlugs.length}?`,
                              )}
                            </span>
                            <Button
                              data-testid="client-batch-confirm-btn"
                              variant="danger"
                              size="xs"
                              loading={batchDeletingClient}
                              onClick={() => void handleBatchUninstallClient(activeClientMeta.id)}
                            >
                              {tx('确认卸载', 'Confirm')}
                            </Button>
                            <Button
                              data-testid="client-batch-cancel-btn"
                              variant="ghost"
                              size="xs"
                              disabled={batchDeletingClient}
                              onClick={() => setConfirmBatchClient(false)}
                            >
                              {tx('取消', 'Cancel')}
                            </Button>
                          </div>
                        )}
                      </div>
                    )}
                  </div>
                )}

              {clientScopedSkills.length === 0 ? (
                <div className="rounded-xl border border-[#EEF2F7] bg-[#F8FAFC] p-8 text-center space-y-3">
                  <FileCode2 className="mx-auto h-6 w-6 text-[#526074]" />
                  <div className="text-[14px] font-semibold text-[#0F172A]">
                    {tx('暂无技能', 'No skills')}
                  </div>
                  <div className="flex flex-wrap items-center justify-center gap-2">
                    <Button
                      variant="primary"
                      size="xs"
                      leadingIcon={<Plus className="h-3 w-3" />}
                      onClick={() =>
                        setSkillModal({
                          open: true,
                          mode: 'create',
                          defaultClient: activeClientMeta.id,
                        })
                      }
                    >
                      {tx('新建技能', 'New Skill')}
                    </Button>
                    <Button
                      variant="secondary"
                      size="xs"
                      onClick={() => setScope('unified')}
                    >
                      {tx('从统一库同步', 'From Unified')}
                    </Button>
                  </div>
                </div>
              ) : (
                <div className="flex-1 min-h-0 divide-y divide-[#EEF2F7] overflow-y-auto pr-1">
                  {clientScopedSkills.map((sk) => {
                    const locReadonly = isClientSkillReadonly(sk, activeClientMeta.id);
                    const otherClients = PRIMARY_CLIENT_IDS.filter(
                      (c) => c !== activeClientMeta.id && !sk.installed_clients.includes(c),
                    );
                    const folders = extractSubfileFolders(sk.subfiles);
                    const isConfirming = confirmUninstallSlug === sk.slug;
                    const shortDesc =
                      sk.description.length > 160
                        ? `${sk.description.slice(0, 160)}…`
                        : sk.description;
                    const isClientSelected = !locReadonly && selectedClientSlugs.includes(sk.slug);

                    return (
                      <div
                        key={sk.slug}
                        data-testid={`client-skill-row-${sk.slug}`}
                        className={`py-3.5 px-1 space-y-2.5 transition-colors ${
                          isClientSelected ? 'bg-[#EFF6FF]/60 rounded-lg px-2.5' : ''
                        }`}
                      >
                        <div className="flex items-start justify-between gap-2.5">
                          <input
                            type="checkbox"
                            data-testid={`select-client-skill-${sk.slug}`}
                            aria-label={tx(`选择 ${sk.name}`, `Select ${sk.name}`)}
                            disabled={locReadonly}
                            checked={isClientSelected}
                            onChange={() => toggleClientSelect(sk.slug)}
                            className="mt-1 h-3.5 w-3.5 shrink-0 rounded border-[#CBD5E1] text-[#2563EB] accent-[#2563EB] disabled:cursor-not-allowed disabled:opacity-45"
                          />
                          <div className="min-w-0 flex-1">
                            <div className="flex flex-wrap items-center gap-1.5">
                              <span className="text-[14px] font-semibold text-[#0F172A] truncate">
                                {sk.name}
                              </span>
                              {folders.map((dir) => (
                                <span
                                  key={dir}
                                  className="rounded border border-[#E3E8F0] bg-[#F8FAFC] px-1.5 py-0.2 font-mono text-[10.5px] text-[#475569]"
                                >
                                  {dir}
                                </span>
                              ))}
                              {locReadonly && (
                                <span className="inline-flex items-center gap-0.5 rounded bg-[#F1F4F9] px-1.5 py-0.2 text-[11px] font-semibold text-[#475569]">
                                  <Lock className="h-2.5 w-2.5" />
                                  <span>{tx('内置', 'Built-in')}</span>
                                </span>
                              )}
                            </div>
                            <div className="mt-1 text-[13px] leading-[1.55] text-[#475569] line-clamp-2 break-words">
                              {shortDesc}
                            </div>
                            <div className="mt-1.5">{renderSkillProvenance(sk)}</div>
                          </div>
                        </div>

                        <div className="flex flex-wrap items-center justify-between gap-2 pl-6">
                          <div className="flex flex-wrap items-center gap-1.5">
                            {otherClients.slice(0, 3).map((oc) => {
                              const pillKey = `${sk.slug}:${oc}`;
                              const busy = Boolean(syncingPills[pillKey]);
                              return (
                                <button
                                  key={oc}
                                  type="button"
                                  disabled={busy}
                                  onClick={() => void handleQuickInstallSkill(sk, oc)}
                                  className="tactile-press inline-flex items-center gap-0.5 rounded-full border border-dashed border-[#CBD5E1] bg-[#F8FAFC] px-2 py-0.5 text-[11.5px] font-medium text-[#475569] hover:border-[#2563EB] hover:text-[#1D4ED8]"
                                >
                                  {busy ? (
                                    <Loader2 className="h-2.5 w-2.5 animate-spin" />
                                  ) : (
                                    <Plus className="h-2.5 w-2.5" />
                                  )}
                                  <span>{clientLabel(oc)}</span>
                                </button>
                              );
                            })}
                            {otherClients.length === 0 && (
                              <span className="text-[11.5px] font-medium text-[#059669]">
                                {tx('四端已同步', 'All synced')}
                              </span>
                            )}
                          </div>

                          <div className="flex items-center gap-1.5">
                            <Button
                              variant="secondary"
                              size="xs"
                              onClick={() =>
                                setSkillModal({
                                  open: true,
                                  mode: 'inspect',
                                  skill: sk,
                                  defaultClient: activeClientMeta.id,
                                })
                              }
                            >
                              {locReadonly ? tx('查看', 'Inspect') : tx('编辑', 'Edit')}
                            </Button>

                            {locReadonly ? (
                              <span
                                title={tx('内置只读技能', 'Read-only')}
                                className="rounded-lg border border-[#E3E8F0] bg-[#F8FAFC] px-2 py-0.5 text-[11.5px] text-[#526074] cursor-not-allowed"
                              >
                                {tx('只读', 'Locked')}
                              </span>
                            ) : isConfirming ? (
                              <div className="inline-flex items-center gap-1">
                                <Button
                                  data-testid={`confirm-uninstall-${sk.slug}`}
                                  variant="danger"
                                  size="xs"
                                  loading={uninstallingSlug === sk.slug}
                                  onClick={() =>
                                    void handleUninstallFromClient(sk, activeClientMeta.id)
                                  }
                                >
                                  {tx('确认卸载', 'Confirm')}
                                </Button>
                                <Button
                                  variant="ghost"
                                  size="xs"
                                  onClick={() => setConfirmUninstallSlug(null)}
                                >
                                  {tx('取消', 'Cancel')}
                                </Button>
                              </div>
                            ) : (
                              <Button
                                data-testid={`uninstall-client-skill-${sk.slug}`}
                                variant="danger"
                                size="xs"
                                onClick={() => setConfirmUninstallSlug(sk.slug)}
                              >
                                {tx('卸载', 'Remove')}
                              </Button>
                            )}
                          </div>
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}
            </section>
          </div>
        )
      )}

      {/* Official SKILL.md Creator & Inspector Modal */}
      <SkillStudioModal
        open={skillModal.open}
        mode={skillModal.mode}
        skill={skillModal.skill}
        defaultClient={skillModal.defaultClient}
        dark={embeddedDark}
        onClose={() => setSkillModal((prev) => ({ ...prev, open: false }))}
        onSaved={reloadStudioData}
        onNotice={onNotice}
      />

      {/* Cross-Client Personal Instructions Sync Modal */}
      <InstructionSyncModal
        open={syncInstrModal.open}
        clients={clientInstructions}
        initialSource={syncInstrModal.source}
        customDraftContent={syncInstrModal.draft}
        dark={embeddedDark}
        onClose={() => setSyncInstrModal((prev) => ({ ...prev, open: false }))}
        onSynced={reloadStudioData}
        onNotice={onNotice}
      />
    </div>
  );
}
