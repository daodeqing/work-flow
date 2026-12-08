import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ComponentType,
  type JSX,
} from 'react';
import { toast } from 'sonner';
import {
  AlertTriangle,
  ArrowRightLeft,
  Check,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  Copy,
  Edit3,
  Eye,
  FileCode2,
  FileDiff,
  FilePlus2,
  FileText,
  FolderGit2,
  Plus,
  RotateCcw,
  Save,
  Search,
  ShieldCheck,
  Sparkles,
  Trash2,
  X,
} from '../../assets/work-flow-action-icons';
import { hubApi } from '../../api/client';
import { intelligenceApi } from '../../api/intelligence';
import { ClientSourceBadge } from '../../components/StatusBadge';
import { Button, IconButton } from '../../components/ui/Button';
import { EmptyState } from '../../components/ui/EmptyState';
import { Skeleton } from '../../components/ui/Skeleton';
import { useI18n } from '../../i18n';
import { formatShortPath } from '../../utils/path';
import type {
  ClientInstructionDto,
  ClientSource,
  ExtraClientInstructionDto,
  GuardrailClient,
  InstructionAuditOverviewDto,
  ProjectAgentFileDto,
  ProjectAgentGroupDto,
  ProjectAgentsOverviewResponse,
} from '../../types/api';

export interface AgentsWorkbenchPanelProps {
  instructions: ClientInstructionDto[];
  extraInstructions?: ExtraClientInstructionDto[];
  instructionAudit: InstructionAuditOverviewDto | null;
  projectAgents: ProjectAgentsOverviewResponse | null;
  loading: boolean;
  onRefresh: () => void;
}

type SelectedAgentTarget =
  | { scope: 'global'; client: ClientSource }
  | { scope: 'extra'; client: string }
  | { scope: 'project'; projectId: string; relativePath: string };

type EditorViewMode = 'edit' | 'preview' | 'diff';
type AllowedProjectAgentName = 'AGENTS.md' | 'AGENTS.override.md' | 'CLAUDE.md' | 'GEMINI.md';

const ALLOWED_PROJECT_FILENAMES: AllowedProjectAgentName[] = [
  'AGENTS.md',
  'AGENTS.override.md',
  'CLAUDE.md',
  'GEMINI.md',
];

const SYNC_CLIENTS: ClientSource[] = ['codex', 'claude', 'antigravity', 't3'];

interface DiffChangeChunk {
  added?: boolean;
  removed?: boolean;
  value: string;
}

function targetKey(target: SelectedAgentTarget | null): string {
  if (!target) return '';
  if (target.scope === 'global') return `global:${target.client}`;
  if (target.scope === 'extra') return `extra:${target.client}`;
  return `project:${target.projectId}:${target.relativePath}`;
}

function estimateTokensFromText(text: string): number {
  const bytes = new TextEncoder().encode(text).length;
  return Math.ceil(bytes / 4);
}

function formatCompactTokens(tokens: number): string {
  if (tokens >= 1000) return `${(tokens / 1000).toFixed(1)}k`;
  return String(Math.max(0, Math.round(tokens)));
}

function localizeAgentWarning(
  raw: string,
  tx: (zh: string, en: string) => string,
): string {
  if (raw === 'File is empty') {
    return tx('文件为空', raw);
  }
  const largeMatch = raw.match(/^Large instruction file \(([^)]+)\)/);
  if (largeMatch) {
    return tx(`指令文件较大 (${largeMatch[1]})，建议精简`, raw);
  }
  if (/exceeds 24KB cap|24KB cap exceeded/i.test(raw)) {
    const kbMatch = raw.match(/\(([^)]+)\)/);
    return tx(kbMatch ? `超出 24KB 上限 (${kbMatch[1]})` : '超出 24KB 上限', raw);
  }
  if (/Possible credential/i.test(raw)) {
    return tx('疑似包含密钥或令牌', raw);
  }
  return raw;
}

function starterTemplateForProject(projectName: string, fileName: AllowedProjectAgentName): string {
  if (fileName === 'CLAUDE.md') {
    return `# ${projectName} — Claude Guidelines\n\n## Architecture & Conventions\n- Keep changes focused and preserve existing API contracts.\n\n## Verification\n- Run the project build and unit tests before completing tasks.\n`;
  }
  if (fileName === 'GEMINI.md') {
    return `# ${projectName} — Gemini / Antigravity Rules\n\n- Keep instructions concise (stay well under the 24KB preload limit).\n- Verify code changes with automated tests before handoff.\n`;
  }
  return `# ${projectName} — Agent Guidelines\n\n## Scope & Rules\n- Follow repository coding conventions and keep edits minimal and verified.\n\n## Build & Test Commands\n- Document key build, lint, and test commands here.\n`;
}

function isGuardrailClient(client: ClientSource): client is GuardrailClient {
  return client === 'antigravity' || client === 'codex' || client === 'claude';
}

export function AgentsWorkbenchPanel({
  instructions,
  extraInstructions = [],
  instructionAudit,
  projectAgents,
  loading,
  onRefresh,
}: AgentsWorkbenchPanelProps): JSX.Element {
  const { tx, clientLabel } = useI18n();

  const [searchQ, setSearchQ] = useState('');
  const [selected, setSelected] = useState<SelectedAgentTarget | null>(null);
  const [pendingSwitch, setPendingSwitch] = useState<SelectedAgentTarget | null>(null);
  const [viewMode, setViewMode] = useState<EditorViewMode>('edit');

  const [draftContent, setDraftContent] = useState('');
  const [baselineContent, setBaselineContent] = useState('');
  const [globalWriteMode, setGlobalWriteMode] = useState<'user_preserve_managed' | 'full'>(
    'user_preserve_managed',
  );
  const [saving, setSaving] = useState(false);

  // Sync panel state (global instructions only)
  const [syncOpen, setSyncOpen] = useState(false);
  const [syncTargets, setSyncTargets] = useState<ClientSource[]>([]);
  const [extraSyncTargets, setExtraSyncTargets] = useState<string[]>([]);
  const [syncStrategy, setSyncStrategy] = useState<
    'replace_user_section' | 'append' | 'overwrite_full'
  >('replace_user_section');
  const [syncing, setSyncing] = useState(false);
  const [loadingTemplate, setLoadingTemplate] = useState(false);

  // Project file creation & deletion state
  const [creatingProjectId, setCreatingProjectId] = useState<string | null>(null);
  const [newSubdir, setNewSubdir] = useState('');
  const [newFileName, setNewFileName] = useState<AllowedProjectAgentName>('AGENTS.md');
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [deleting, setDeleting] = useState(false);

  // Project group collapse + unified add/remove project state (all collapsed by default)
  const [expandedProjectIds, setExpandedProjectIds] = useState<Set<string>>(() => new Set());
  const [addProjectOpen, setAddProjectOpen] = useState(false);
  const [newProjectName, setNewProjectName] = useState('');
  const [newProjectPath, setNewProjectPath] = useState('');
  const [addingProject, setAddingProject] = useState(false);
  const [confirmRemoveProjectId, setConfirmRemoveProjectId] = useState<string | null>(null);
  const [removingProject, setRemovingProject] = useState(false);

  // Collapsible audit details
  const [auditExpanded, setAuditExpanded] = useState(false);

  // Lazy-loaded heavy modules (react-markdown + diff) — zero upfront bundle cost
  const [MarkdownComp, setMarkdownComp] = useState<ComponentType<{ children: string }> | null>(
    null,
  );
  const [diffLinesFn, setDiffLinesFn] = useState<
    ((oldStr: string, newStr: string) => DiffChangeChunk[]) | null
  >(null);

  const textareaRef = useRef<HTMLTextAreaElement | null>(null);

  // Lazy-load react-markdown only when Preview tab is opened
  useEffect(() => {
    if (viewMode !== 'preview' || MarkdownComp) return;
    let active = true;
    void import('react-markdown').then((mod) => {
      if (active) {
        setMarkdownComp(() => mod.default as ComponentType<{ children: string }>);
      }
    });
    return () => {
      active = false;
    };
  }, [MarkdownComp, viewMode]);

  // Lazy-load diff only when Diff tab is opened
  useEffect(() => {
    if (viewMode !== 'diff' || diffLinesFn) return;
    let active = true;
    void import('diff').then((mod) => {
      if (active) {
        setDiffLinesFn(() => mod.diffLines);
      }
    });
    return () => {
      active = false;
    };
  }, [diffLinesFn, viewMode]);

  // Build fast lookup maps
  const instructionByClient = useMemo(() => {
    const map = new Map<ClientSource, ClientInstructionDto>();
    for (const c of instructions) {
      map.set(c.client, c);
    }
    return map;
  }, [instructions]);

  const extraByClient = useMemo(() => {
    const map = new Map<string, ExtraClientInstructionDto>();
    for (const c of extraInstructions) {
      map.set(c.client, c);
    }
    return map;
  }, [extraInstructions]);

  const healthByClient = useMemo(() => {
    const map = new Map<ClientSource, NonNullable<InstructionAuditOverviewDto['clients']>[number]>();
    for (const c of instructionAudit?.clients ?? []) {
      map.set(c.client, c);
    }
    return map;
  }, [instructionAudit?.clients]);

  const projectFileMap = useMemo(() => {
    const map = new Map<string, ProjectAgentFileDto>();
    for (const g of projectAgents?.projects ?? []) {
      for (const f of g.files) {
        map.set(`${g.project_id}:${f.relative_path}`, f);
      }
    }
    return map;
  }, [projectAgents?.projects]);

  const projectGroupMap = useMemo(() => {
    const map = new Map<string, ProjectAgentGroupDto>();
    for (const g of projectAgents?.projects ?? []) {
      map.set(g.project_id, g);
    }
    return map;
  }, [projectAgents?.projects]);

  // Auto-select initial item on first load (prefer existing Codex AGENTS.md or first project AGENTS.md)
  useEffect(() => {
    if (selected) return;
    if (instructions.length === 0 && (projectAgents?.projects.length ?? 0) === 0) return;

    const firstProjectWithFile = projectAgents?.projects.find((g) => g.files.length > 0);
    const codexGlobal = instructions.find((c) => c.client === 'codex' && c.exists);
    const anyExistingGlobal = instructions.find((c) => c.exists);

    if (codexGlobal && codexGlobal.char_count > 0) {
      setSelected({ scope: 'global', client: codexGlobal.client });
    } else if (firstProjectWithFile && firstProjectWithFile.files[0]) {
      setSelected({
        scope: 'project',
        projectId: firstProjectWithFile.project_id,
        relativePath: firstProjectWithFile.files[0].relative_path,
      });
    } else if (anyExistingGlobal) {
      setSelected({ scope: 'global', client: anyExistingGlobal.client });
    } else if (instructions[0]) {
      setSelected({ scope: 'global', client: instructions[0].client });
    }
  }, [instructions, projectAgents?.projects, selected]);

  const activeGlobal =
    selected?.scope === 'global'
      ? instructionByClient.get(selected.client) ?? null
      : selected?.scope === 'extra'
        ? extraByClient.get(selected.client) ?? null
        : null;
  const activeGlobalHealth =
    selected?.scope === 'global' ? healthByClient.get(selected.client) ?? null : null;
  const activeProjectFile =
    selected?.scope === 'project'
      ? projectFileMap.get(`${selected.projectId}:${selected.relativePath}`) ?? null
      : null;
  const activeProjectGroup =
    selected?.scope === 'project' ? projectGroupMap.get(selected.projectId) ?? null : null;

  // Sync draft when selection or backing file changes (only when not dirty)
  const selectedKey = targetKey(selected);
  const lastLoadedKeyRef = useRef<string>('');
  const isDirty = draftContent !== baselineContent;

  useEffect(() => {
    if (!selected) return;
    let nextBase = '';
    if (selected.scope === 'global' || selected.scope === 'extra') {
      const dto =
        selected.scope === 'global'
          ? instructionByClient.get(selected.client)
          : extraByClient.get(selected.client);
      if (dto) {
        nextBase =
          globalWriteMode === 'full' || !dto.managed_content
            ? dto.raw_content
            : dto.user_content;
      }
    } else {
      const f = projectFileMap.get(`${selected.projectId}:${selected.relativePath}`);
      if (f) {
        nextBase = f.content;
      } else if (lastLoadedKeyRef.current !== selectedKey) {
        // Newly created unsaved file draft
        const grp = projectGroupMap.get(selected.projectId);
        const fname = (selected.relativePath.split('/').pop() || 'AGENTS.md') as AllowedProjectAgentName;
        const starter = starterTemplateForProject(grp?.project_name || 'Project', fname);
        lastLoadedKeyRef.current = selectedKey;
        setBaselineContent('');
        setDraftContent(starter);
        setConfirmDelete(false);
        setSyncOpen(false);
        return;
      } else {
        return;
      }
    }

    const keyChanged = lastLoadedKeyRef.current !== selectedKey;
    if (keyChanged || !isDirty) {
      lastLoadedKeyRef.current = selectedKey;
      setBaselineContent(nextBase);
      setDraftContent(nextBase);
      if (keyChanged) {
        setConfirmDelete(false);
        setSyncOpen(false);
        setPendingSwitch(null);
      }
    }
  }, [
    extraByClient,
    globalWriteMode,
    instructionByClient,
    isDirty,
    projectFileMap,
    projectGroupMap,
    selected,
    selectedKey,
  ]);

  const requestSelectTarget = useCallback(
    (next: SelectedAgentTarget) => {
      if (targetKey(next) === selectedKey) return;
      if (isDirty) {
        setPendingSwitch(next);
        return;
      }
      setSelected(next);
    },
    [isDirty, selectedKey],
  );

  const handleDiscardAndSwitch = () => {
    if (!pendingSwitch) return;
    const next = pendingSwitch;
    setPendingSwitch(null);
    lastLoadedKeyRef.current = '';
    setBaselineContent('');
    setDraftContent('');
    setSelected(next);
  };

  const handleSave = useCallback(async () => {
    if (!selected || saving) return;
    setSaving(true);
    try {
      if (selected.scope === 'global' || selected.scope === 'extra') {
        const updated =
          selected.scope === 'global'
            ? await hubApi.updateClientInstruction(selected.client, {
                content: draftContent,
                mode: globalWriteMode,
              })
            : await hubApi.updateExtraClientInstruction(selected.client, {
                content: draftContent,
                mode: globalWriteMode,
              });
        const nextBase =
          globalWriteMode === 'full' || !updated.managed_content
            ? updated.raw_content
            : updated.user_content;
        setBaselineContent(nextBase);
        setDraftContent(nextBase);
        toast.success(
          tx(`已保存 ${updated.label}（已自动备份）`, `Saved ${updated.label} (backed up)`),
        );
      } else {
        const updated = await hubApi.updateProjectAgentFile({
          project_id: selected.projectId,
          relative_path: selected.relativePath,
          content: draftContent,
        });
        setBaselineContent(updated.content);
        setDraftContent(updated.content);
        toast.success(
          tx(
            `已保存 ${updated.project_name}/${updated.relative_path}（已自动备份）`,
            `Saved ${updated.project_name}/${updated.relative_path} (backed up)`,
          ),
        );
      }
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('保存失败', 'Failed to save'));
    } finally {
      setSaving(false);
    }
  }, [draftContent, globalWriteMode, onRefresh, saving, selected, tx]);

  // Ctrl+S / Cmd+S shortcut inside editor
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') {
        if (!selected) return;
        e.preventDefault();
        if (isDirty || (selected.scope === 'project' && !activeProjectFile)) {
          void handleSave();
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [activeProjectFile, handleSave, isDirty, selected]);

  const handleInsertGuardrailTemplate = async () => {
    if (selected?.scope !== 'global' || !isGuardrailClient(selected.client)) return;
    setLoadingTemplate(true);
    try {
      const tpl = await intelligenceApi.getGuardrailTemplate(selected.client);
      setDraftContent((prev) =>
        prev.trim() ? `${prev.trimEnd()}\n\n${tpl.markdown.trim()}\n` : `${tpl.markdown.trim()}\n`,
      );
      setViewMode('edit');
      toast.success(tx('已插入模板', 'Inserted template'));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('获取模板失败', 'Failed to load template'));
    } finally {
      setLoadingTemplate(false);
    }
  };

  const handleSyncGlobal = async () => {
    const totalTargets = syncTargets.length + extraSyncTargets.length;
    if (!selected || (selected.scope !== 'global' && selected.scope !== 'extra') || totalTargets === 0) {
      return;
    }
    setSyncing(true);
    try {
      const res = await hubApi.syncInstructions({
        ...(selected.scope === 'global'
          ? { source_client: selected.client }
          : { source_extra_client: selected.client }),
        content: isDirty ? draftContent : undefined,
        target_clients: syncTargets,
        extra_target_clients: extraSyncTargets,
        strategy: syncStrategy,
      });
      const updatedCount = res.updated.length + (res.extra_updated?.length ?? 0);
      toast.success(
        tx(`已同步 ${updatedCount} 端`, `Synced ${updatedCount} client(s)`),
      );
      setSyncOpen(false);
      setSyncTargets([]);
      setExtraSyncTargets([]);
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('跨端同步失败', 'Sync failed'));
    } finally {
      setSyncing(false);
    }
  };

  const handleStartCreateProjectFile = (projectId: string) => {
    const cleanDir = newSubdir
      .trim()
      .replace(/\\/g, '/')
      .replace(/^\/+|\/+$/g, '');
    if (cleanDir.includes('..')) {
      toast.error(tx('子目录路径不能包含 ..', 'Subdirectory path cannot contain ..'));
      return;
    }
    const relPath = cleanDir ? `${cleanDir}/${newFileName}` : newFileName;
    setCreatingProjectId(null);
    setNewSubdir('');
    setViewMode('edit');
    requestSelectTarget({ scope: 'project', projectId, relativePath: relPath });
  };

  const handleDeleteProjectFile = async () => {
    if (selected?.scope !== 'project' || deleting) return;
    setDeleting(true);
    try {
      const res = await hubApi.deleteProjectAgentFile({
        project_id: selected.projectId,
        relative_path: selected.relativePath,
      });
      toast.success(
        res.backup_path
          ? tx(`已删除 ${res.relative_path}（已自动备份）`, `Deleted ${res.relative_path} (backed up)`)
          : tx(`已删除 ${res.relative_path}`, `Deleted ${res.relative_path}`),
      );
      setConfirmDelete(false);
      lastLoadedKeyRef.current = '';
      setBaselineContent('');
      setDraftContent('');
      setSelected(instructions[0] ? { scope: 'global', client: instructions[0].client } : null);
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('删除失败', 'Delete failed'));
    } finally {
      setDeleting(false);
    }
  };

  const toggleProjectExpanded = (projectId: string) => {
    setExpandedProjectIds((prev) => {
      const next = new Set(prev);
      if (next.has(projectId)) next.delete(projectId);
      else next.add(projectId);
      return next;
    });
  };

  const ensureProjectExpanded = (projectId: string) => {
    setExpandedProjectIds((prev) => {
      if (prev.has(projectId)) return prev;
      const next = new Set(prev);
      next.add(projectId);
      return next;
    });
  };

  const handleAddProject = async () => {
    const cleanPath = newProjectPath.trim();
    const derivedName =
      newProjectName.trim() ||
      cleanPath.replace(/\\/g, '/').split('/').filter(Boolean).pop() ||
      '';
    if (!derivedName) {
      toast.error(tx('请输入名称或路径', 'Enter a name or path'));
      return;
    }
    setAddingProject(true);
    try {
      const created = await hubApi.createProject({
        name: derivedName,
        local_path: cleanPath || undefined,
      });
      toast.success(tx(`已添加项目「${created.name}」`, `Added project '${created.name}'`));
      setAddProjectOpen(false);
      setNewProjectName('');
      setNewProjectPath('');
      ensureProjectExpanded(created.id);
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('添加项目失败', 'Failed to add project'));
    } finally {
      setAddingProject(false);
    }
  };

  const handleRemoveProject = async (grp: ProjectAgentGroupDto) => {
    if (removingProject) return;
    setRemovingProject(true);
    try {
      await hubApi.deleteProject(grp.project_id);
      toast.success(
        tx(
          `已从 Work Flow 移除「${grp.project_name}」（本地磁盘文件未受影响）`,
          `Removed '${grp.project_name}' from Work Flow (local disk files untouched)`,
        ),
      );
      setConfirmRemoveProjectId(null);
      if (selected?.scope === 'project' && selected.projectId === grp.project_id) {
        lastLoadedKeyRef.current = '';
        setBaselineContent('');
        setDraftContent('');
        setSelected(instructions[0] ? { scope: 'global', client: instructions[0].client } : null);
      }
      onRefresh();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('移除项目失败', 'Failed to remove project'));
    } finally {
      setRemovingProject(false);
    }
  };

  // Filtered sidebar items
  const normalizedQ = searchQ.trim().toLowerCase();
  const unifiedGlobals = useMemo(
    () => [
      ...instructions.map((dto) => ({ kind: 'global' as const, dto })),
      ...extraInstructions.map((dto) => ({ kind: 'extra' as const, dto })),
    ],
    [extraInstructions, instructions],
  );
  const filteredGlobals = useMemo(() => {
    if (!normalizedQ) return unifiedGlobals;
    return unifiedGlobals.filter(
      ({ dto }) =>
        dto.label.toLowerCase().includes(normalizedQ) ||
        dto.client.toLowerCase().includes(normalizedQ) ||
        dto.file_path.toLowerCase().includes(normalizedQ),
    );
  }, [normalizedQ, unifiedGlobals]);

  const filteredProjectGroups = useMemo(() => {
    const list = projectAgents?.projects ?? [];
    if (!normalizedQ) return list;
    return list
      .map((g) => {
        const groupMatches =
          g.project_name.toLowerCase().includes(normalizedQ) ||
          g.project_slug.toLowerCase().includes(normalizedQ);
        if (groupMatches) return g;
        const matchingFiles = g.files.filter(
          (f) =>
            f.relative_path.toLowerCase().includes(normalizedQ) ||
            f.file_name.toLowerCase().includes(normalizedQ),
        );
        if (matchingFiles.length === 0) return null;
        return { ...g, files: matchingFiles };
      })
      .filter((g): g is ProjectAgentGroupDto => g !== null);
  }, [normalizedQ, projectAgents?.projects]);

  const globalTotalTokens = useMemo(() => {
    const base = (instructionAudit?.clients ?? []).reduce(
      (acc, c) => acc + (c.exists ? c.estimated_tokens : 0),
      0,
    );
    const extra = extraInstructions.reduce(
      (acc, c) => acc + (c.exists ? estimateTokensFromText(c.raw_content) : 0),
      0,
    );
    return base + extra;
  }, [extraInstructions, instructionAudit?.clients]);

  const draftTokens = useMemo(() => estimateTokensFromText(draftContent), [draftContent]);
  const draftBytes = useMemo(() => new TextEncoder().encode(draftContent).length, [draftContent]);
  const draftLines = useMemo(
    () => (draftContent.length === 0 ? 0 : draftContent.split(/\r?\n/).length),
    [draftContent],
  );

  const diffChunks = useMemo(() => {
    if (viewMode !== 'diff' || !diffLinesFn) return [];
    return diffLinesFn(baselineContent, draftContent);
  }, [baselineContent, diffLinesFn, draftContent, viewMode]);

  if (loading && instructions.length === 0 && !projectAgents) {
    return (
      <div className="space-y-4" role="status" aria-busy="true" data-testid="agents-workbench-skeleton">
        <div className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5">
          <Skeleton className="h-4 w-44" rounded="md" />
          <Skeleton className="h-8 w-full" rounded="lg" />
        </div>
        <div className="grid grid-cols-1 gap-4 lg:grid-cols-[290px_minmax(0,1fr)]">
          <div className="surface-card rounded-2xl border border-[#E3E8F0] p-3 space-y-2">
            {[0, 1, 2, 3, 4].map((i) => (
              <Skeleton key={i} className="h-10 w-full" rounded="lg" />
            ))}
          </div>
          <div className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
            <Skeleton className="h-5 w-64" rounded="md" />
            <Skeleton className="h-64 w-full" rounded="xl" />
          </div>
        </div>
      </div>
    );
  }

  const activeFilePath =
    selected?.scope === 'global' || selected?.scope === 'extra'
      ? activeGlobal?.file_path ?? ''
      : activeProjectFile?.file_path ??
        (activeProjectGroup?.local_path
          ? `${activeProjectGroup.local_path.replace(/\/+$/, '')}/${selected?.relativePath ?? ''}`
          : '');

  const activeWarnings =
    selected?.scope === 'global'
      ? activeGlobalHealth?.warnings ?? []
      : selected?.scope === 'extra'
        ? []
        : activeProjectFile?.warnings ?? [];

  const isAntigravityFile =
    (selected?.scope === 'global' && selected.client === 'antigravity') ||
    (selected?.scope === 'project' && selected.relativePath.toLowerCase().endsWith('gemini.md'));
  const antigravityCapBytes = 24 * 1024;
  const antigravityPct = Math.min(200, Math.round((draftBytes / antigravityCapBytes) * 100));

  const findingsCount = instructionAudit?.findings.length ?? 0;
  const driftCount = instructionAudit?.drift_rows.length ?? 0;
  const totalTokensCombined = globalTotalTokens + (projectAgents?.total_tokens ?? 0);

  return (
    <div data-testid="agents-workbench-panel" className="space-y-4 min-w-0">
      {/* 1. Compact Health & Preload Strip */}
      <section className="surface-card rounded-xl border border-[#E3E8F0] px-3 py-2 space-y-2">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2 text-[12px] font-medium text-[#475569] tabular-nums">
            <ShieldCheck className="h-3.5 w-3.5 text-[#2563EB]" />
            {instructionAudit && (
              <span className="font-semibold text-[#1D4ED8]">
                {tx(`健康 ${instructionAudit.overall_score}`, `Health ${instructionAudit.overall_score}`)}
              </span>
            )}
            <span className="text-[#94A3B8]">·</span>
            <span className="font-mono">~{formatCompactTokens(totalTokensCombined)} tok</span>
          </div>

          {(findingsCount > 0 || driftCount > 0) && (
            <Button
              size="xs"
              variant="ghost"
              className="text-[#92400E]"
              leadingIcon={
                auditExpanded ? <ChevronUp className="h-3 w-3" /> : <ChevronDown className="h-3 w-3" />
              }
              onClick={() => setAuditExpanded((v) => !v)}
            >
              {tx(
                `提醒 (${findingsCount + driftCount})`,
                `Alerts (${findingsCount + driftCount})`,
              )}
            </Button>
          )}
        </div>

        {auditExpanded && (findingsCount > 0 || driftCount > 0) && (
          <div className="space-y-2 border-t border-[#EEF2F7] pt-2 text-[12px]">
            {(instructionAudit?.findings ?? []).map((f, idx) => (
              <div
                key={`finding-${idx}`}
                className={`flex flex-wrap items-center justify-between gap-2 rounded-xl border px-3 py-2 ${
                  f.severity === 'error'
                    ? 'border-[#FECDD3] bg-[#FFF1F2] text-[#9F1239]'
                    : 'border-[#FCD34D] bg-[#FFFBEB] text-[#92400E]'
                }`}
              >
                <div className="min-w-0 flex-1">
                  <span className="font-semibold">{localizeAgentWarning(f.title, tx)}</span>
                  <span className="ml-2 opacity-85">{localizeAgentWarning(f.detail, tx)}</span>
                </div>
                {f.client && (
                  <Button
                    size="xs"
                    variant="secondary"
                    onClick={() => requestSelectTarget({ scope: 'global', client: f.client! })}
                  >
                    {tx('查看', 'Inspect')}
                  </Button>
                )}
              </div>
            ))}
            {(instructionAudit?.drift_rows ?? []).slice(0, 5).map((row, idx) => (
              <div
                key={`drift-${idx}`}
                className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[#E2E8F0] bg-[#F8FAFC] px-3 py-1.5 text-[11.5px] text-[#334155]"
              >
                <span className="truncate font-mono">{row.rule_excerpt}</span>
                <span className="shrink-0 text-[#64748B]">
                  {tx('缺失: ', 'Missing: ')}
                  {row.missing_in.map((c) => clientLabel(c)).join(', ')}
                </span>
              </div>
            ))}
          </div>
        )}
      </section>

      {/* 2. Two-Pane Workbench: Left Tree Sidebar + Right Editor/Preview/Diff */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-[300px_minmax(0,1fr)] items-start">
        {/* Left Navigation Sidebar */}
        <aside className="wf-agents-sidebar surface-card rounded-2xl border border-[#E3E8F0] p-3 space-y-3 min-w-0">
          <div className="wf-field-icon">
            <Search aria-hidden="true" />
            <input
              type="search"
              data-testid="agents-search-input"
              aria-label={tx('搜索指令', 'Search instructions')}
              value={searchQ}
              onChange={(e) => setSearchQ(e.target.value)}
              placeholder={tx('搜索…', 'Search…')}
              className="wf-input"
            />
          </div>

          {/* Group 1: Global Client Instructions */}
          <div className="space-y-1">
            <div className="px-1.5 text-[11px] font-semibold uppercase tracking-wider text-[#64748B]">
              {tx('全局指令', 'Global')}
            </div>
            <div className="space-y-1">
              {filteredGlobals.map(({ kind, dto: item }) => {
                const isActive =
                  selected?.scope === kind && selected.client === item.client;
                const health =
                  kind === 'global' ? healthByClient.get(item.client as ClientSource) : null;
                const tokEst =
                  health?.estimated_tokens ??
                  (item.exists ? estimateTokensFromText(item.raw_content) : 0);
                return (
                  <button
                    key={`${kind}:${item.client}`}
                    type="button"
                    data-testid={`agent-global-item-${item.client}`}
                    data-active={isActive || undefined}
                    onClick={() =>
                      requestSelectTarget(
                        kind === 'global'
                          ? { scope: 'global', client: item.client as ClientSource }
                          : { scope: 'extra', client: item.client },
                      )
                    }
                    className={`wf-agents-nav-item flex w-full cursor-pointer items-center justify-between gap-2 rounded-xl border px-2.5 py-2 text-left transition-colors ${
                      isActive
                        ? 'border-[#93C5FD] bg-[#EFF6FF] text-[#0F172A]'
                        : 'border-transparent hover:border-[#E2E8F0] hover:bg-[#F8FAFC] text-[#334155]'
                    }`}
                  >
                    <div className="min-w-0 flex-1 space-y-0.5">
                      <div className="flex items-center gap-1.5 min-w-0">
                        <span
                          aria-hidden="true"
                          className={`h-2 w-2 rounded-full shrink-0 ${
                            item.exists && item.char_count > 0
                              ? 'bg-[#10B981]'
                              : item.exists
                                ? 'bg-[#F59E0B]'
                                : 'bg-[#CBD5E1]'
                          }`}
                        />
                        <span className="truncate text-[12.5px] font-semibold">
                          {item.label}
                        </span>
                      </div>
                      <div className="flex items-center gap-1.5 text-[10.5px] text-[#64748B] tabular-nums">
                        <span>
                          {item.exists
                            ? tx(`${item.line_count} 行 · ~${tokEst} tok`, `${item.line_count}L · ~${tokEst} tok`)
                            : tx('未创建', 'Missing')}
                        </span>
                      </div>
                    </div>
                    {isActive && isDirty && (
                      <span
                        title={tx('未保存', 'Unsaved')}
                        className="h-2 w-2 rounded-full bg-[#2563EB] shrink-0"
                      />
                    )}
                  </button>
                );
              })}
            </div>
          </div>

          {/* Group 2: Project-Level Agent Files */}
          <div className="space-y-1.5 border-t border-[#EEF2F7] pt-2.5">
            <div className="flex items-center justify-between gap-1.5 px-1.5">
              <div className="flex items-center gap-1.5">
                <span className="text-[11px] font-semibold uppercase tracking-wider text-[#64748B]">
                  {tx('项目级 Agents', 'Project-Level Agents')}
                </span>
                <span className="text-[11px] text-[#64748B] tabular-nums">
                  ({filteredProjectGroups.length} · {projectAgents?.total_files ?? 0})
                </span>
              </div>
              <button
                type="button"
                data-testid="agent-add-project-btn"
                onClick={() => setAddProjectOpen((v) => !v)}
                className="inline-flex cursor-pointer items-center gap-0.5 rounded-md border border-[#CBD5E1] bg-white px-1.5 py-0.5 text-[10.5px] font-medium text-[#334155] hover:border-[#2563EB] hover:text-[#2563EB]"
              >
                <Plus className="h-2.5 w-2.5" />
                <span>{tx('添加项目', 'Add Project')}</span>
              </button>
            </div>

            {addProjectOpen && (
              <div
                data-testid="agent-add-project-form"
                className="rounded-xl border border-[#BFDBFE] bg-[#F8FAFC] p-2.5 space-y-2 text-[11.5px]"
              >
                <input
                  type="text"
                  value={newProjectName}
                  onChange={(e) => setNewProjectName(e.target.value)}
                  placeholder={tx('名称（选填）', 'Name (optional)')}
                  className="wf-input !py-1 text-[11.5px]"
                  data-testid="agent-add-project-name"
                />
                <input
                  type="text"
                  value={newProjectPath}
                  onChange={(e) => setNewProjectPath(e.target.value)}
                  placeholder={tx('~/Projects/my-app', '/path/to/repo')}
                  className="wf-input !py-1 text-[11.5px] font-mono"
                  data-testid="agent-add-project-path"
                />
                <div className="flex items-center justify-end gap-1.5">
                  <Button
                    size="xs"
                    variant="ghost"
                    onClick={() => {
                      setAddProjectOpen(false);
                      setNewProjectName('');
                      setNewProjectPath('');
                    }}
                  >
                    {tx('取消', 'Cancel')}
                  </Button>
                  <Button
                    size="xs"
                    variant="primary"
                    loading={addingProject}
                    onClick={() => void handleAddProject()}
                    data-testid="agent-add-project-submit"
                  >
                    {tx('确认添加', 'Add')}
                  </Button>
                </div>
              </div>
            )}

            {filteredProjectGroups.length === 0 ? (
              <p className="px-2 py-2 text-[11.5px] text-[#64748B]">
                {tx('暂无匹配的项目。', 'No matching projects.')}
              </p>
            ) : (
              <div className="space-y-2 max-h-[460px] overflow-y-auto pr-0.5">
                {filteredProjectGroups.map((grp) => {
                  const isCreatingHere = creatingProjectId === grp.project_id;
                  const isConfirmingRemove = confirmRemoveProjectId === grp.project_id;
                  const isExpanded =
                    Boolean(normalizedQ) ||
                    isCreatingHere ||
                    isConfirmingRemove ||
                    expandedProjectIds.has(grp.project_id);
                  return (
                    <div
                      key={grp.project_id}
                      data-testid={`agent-project-group-${grp.project_slug}`}
                      className="rounded-xl border border-[#E5E9F0] bg-[#FAFBFD] p-2 space-y-1.5"
                    >
                      <div className="flex items-center justify-between gap-1.5 min-w-0">
                        <button
                          type="button"
                          onClick={() => toggleProjectExpanded(grp.project_id)}
                          aria-expanded={isExpanded}
                          data-testid={`agent-project-toggle-${grp.project_slug}`}
                          className="flex flex-1 cursor-pointer items-center gap-1.5 min-w-0 text-left rounded-md py-0.5 hover:text-[#2563EB]"
                        >
                          {isExpanded ? (
                            <ChevronDown className="h-3.5 w-3.5 text-[#64748B] shrink-0" />
                          ) : (
                            <ChevronRight className="h-3.5 w-3.5 text-[#64748B] shrink-0" />
                          )}
                          <FolderGit2 className="h-3.5 w-3.5 text-[#64748B] shrink-0" />
                          <span className="truncate text-[12px] font-semibold text-[#0F172A]">
                            {grp.project_name}
                          </span>
                          <span className="shrink-0 text-[10.5px] text-[#64748B] tabular-nums">
                            ({grp.files.length})
                          </span>
                        </button>
                        <div className="flex items-center gap-1 shrink-0">
                          {grp.exists_on_disk ? (
                            <button
                              type="button"
                              data-testid={`agent-project-new-${grp.project_slug}`}
                              onClick={(e) => {
                                e.stopPropagation();
                                ensureProjectExpanded(grp.project_id);
                                setCreatingProjectId(isCreatingHere ? null : grp.project_id);
                                setNewSubdir('');
                                setNewFileName('AGENTS.md');
                              }}
                              title={tx('新建指令', 'New instruction')}
                              className="inline-flex cursor-pointer items-center gap-0.5 rounded-md border border-[#CBD5E1] bg-white px-1.5 py-0.5 text-[10.5px] font-medium text-[#334155] hover:border-[#2563EB] hover:text-[#2563EB]"
                            >
                              <Plus className="h-2.5 w-2.5" />
                              <span>{tx('新建', 'New')}</span>
                            </button>
                          ) : (
                            <span className="shrink-0 rounded bg-[#F1F5F9] px-1.5 py-0.5 text-[10px] text-[#64748B]">
                              {grp.local_path ? tx('目录缺失', 'Missing') : tx('仅远程', 'Remote')}
                            </span>
                          )}
                          <button
                            type="button"
                            data-testid={`agent-project-remove-${grp.project_slug}`}
                            onClick={(e) => {
                              e.stopPropagation();
                              ensureProjectExpanded(grp.project_id);
                              setConfirmRemoveProjectId(
                                isConfirmingRemove ? null : grp.project_id,
                              );
                            }}
                            title={tx('移除项目（仅移除追踪，不删除本地磁盘文件）', 'Remove project (keeps local files)')}
                            aria-label={tx(`移除项目 ${grp.project_name}`, `Remove ${grp.project_name}`)}
                            className="inline-flex cursor-pointer items-center justify-center rounded-md border border-transparent p-1 text-[#94A3B8] hover:border-[#FECACA] hover:bg-[#FEF2F2] hover:text-[#DC2626]"
                          >
                            <Trash2 className="h-3 w-3" />
                          </button>
                        </div>
                      </div>

                      {isConfirmingRemove && (
                        <div
                          data-testid={`agent-project-remove-confirm-${grp.project_slug}`}
                          className="rounded-lg border border-[#FECACA] bg-[#FEF2F2] p-2 space-y-1.5 text-[11px] text-[#991B1B]"
                        >
                          <div>
                            {tx(
                              `确认从 Work Flow 移除「${grp.project_name}」吗？仅取消追踪，绝不会删除本地磁盘文件。`,
                              `Remove '${grp.project_name}' from Work Flow? Local files on disk will NOT be deleted.`,
                            )}
                          </div>
                          <div className="flex items-center justify-end gap-1.5">
                            <Button
                              size="xs"
                              variant="ghost"
                              onClick={() => setConfirmRemoveProjectId(null)}
                            >
                              {tx('取消', 'Cancel')}
                            </Button>
                            <Button
                              size="xs"
                              variant="danger"
                              loading={removingProject}
                              onClick={() => void handleRemoveProject(grp)}
                              data-testid={`agent-project-remove-confirm-btn-${grp.project_slug}`}
                            >
                              {tx('确认移除', 'Remove')}
                            </Button>
                          </div>
                        </div>
                      )}

                      {isExpanded && isCreatingHere && (
                        <div
                          data-testid={`agent-project-create-form-${grp.project_slug}`}
                          className="rounded-lg border border-[#BFDBFE] bg-white p-2 space-y-1.5 text-[11.5px]"
                        >
                          <div className="flex items-center gap-1.5">
                            <select
                              aria-label={tx('文件名', 'Filename')}
                              value={newFileName}
                              onChange={(e) =>
                                setNewFileName(e.target.value as AllowedProjectAgentName)
                              }
                              className="wf-input !py-1 text-[11.5px] font-mono w-auto"
                            >
                              {ALLOWED_PROJECT_FILENAMES.map((fn) => (
                                <option key={fn} value={fn}>
                                  {fn}
                                </option>
                              ))}
                            </select>
                            <input
                              type="text"
                              aria-label={tx('子目录（留空为根目录）', 'Subdirectory (optional)')}
                              value={newSubdir}
                              onChange={(e) => setNewSubdir(e.target.value)}
                              placeholder={tx('子目录（选填，如 engine）', 'Subdir (optional)')}
                              className="wf-input !py-1 text-[11.5px] font-mono min-w-0 flex-1"
                            />
                          </div>
                          <div className="flex items-center justify-end gap-1.5">
                            <Button
                              size="xs"
                              variant="ghost"
                              onClick={() => setCreatingProjectId(null)}
                            >
                              {tx('取消', 'Cancel')}
                            </Button>
                            <Button
                              size="xs"
                              variant="primary"
                              leadingIcon={<FilePlus2 className="h-3 w-3" />}
                              onClick={() => handleStartCreateProjectFile(grp.project_id)}
                            >
                              {tx('创建并编辑', 'Create')}
                            </Button>
                          </div>
                        </div>
                      )}

                      {isExpanded &&
                        (grp.files.length > 0 ? (
                          <div className="space-y-0.5 pl-1">
                            {grp.files.map((f) => {
                              const isActive =
                                selected?.scope === 'project' &&
                                selected.projectId === grp.project_id &&
                                selected.relativePath === f.relative_path;
                              return (
                                <button
                                  key={f.relative_path}
                                  type="button"
                                  data-testid={`agent-project-file-${grp.project_slug}-${f.relative_path}`}
                                  data-active={isActive || undefined}
                                  onClick={() =>
                                    requestSelectTarget({
                                      scope: 'project',
                                      projectId: grp.project_id,
                                      relativePath: f.relative_path,
                                    })
                                  }
                                  className={`wf-agents-nav-item flex w-full cursor-pointer items-center justify-between gap-1.5 rounded-lg border px-2 py-1.5 text-left transition-colors ${
                                    isActive
                                      ? 'border-[#93C5FD] bg-[#EFF6FF] text-[#0F172A]'
                                      : 'border-transparent hover:border-[#E2E8F0] hover:bg-white text-[#334155]'
                                  }`}
                                >
                                  <span className="inline-flex items-center gap-1.5 min-w-0">
                                    <FileCode2 className="h-3 w-3 shrink-0 text-[#64748B]" />
                                    <span className="truncate font-mono text-[11.5px] font-medium">
                                      {f.relative_path}
                                    </span>
                                  </span>
                                  <span className="inline-flex items-center gap-1 shrink-0 text-[10px] text-[#64748B] tabular-nums">
                                    {f.warnings.length > 0 && (
                                      <AlertTriangle className="h-3 w-3 text-[#D97706]" />
                                    )}
                                    <span>~{f.estimated_tokens}</span>
                                  </span>
                                </button>
                              );
                            })}
                          </div>
                        ) : (
                          <div className="px-1 text-[11px] text-[#94A3B8]">
                            {grp.exists_on_disk
                              ? tx('无指令文件', 'No files')
                              : tx('未克隆', 'Not cloned')}
                          </div>
                        ))}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        </aside>

        {/* Right Editor / Preview / Diff Pane */}
        <section className="wf-agents-editor surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3 min-w-0">
          {!selected ? (
            <EmptyState
              icon={<FileText size={18} />}
              title={tx('选择文件', 'Select a file')}
            />
          ) : (
            <>
              {/* Unsaved switch guard banner */}
              {pendingSwitch && (
                <div
                  role="alert"
                  className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[#FCD34D] bg-[#FFFBEB] px-3 py-2 text-[12px] text-[#92400E]"
                >
                  <span>
                    {tx(
                      '当前文件有未保存修改，确定放弃并切换吗？',
                      'You have unsaved changes. Discard and switch files?',
                    )}
                  </span>
                  <div className="flex items-center gap-1.5">
                    <Button size="xs" variant="danger" onClick={handleDiscardAndSwitch}>
                      {tx('放弃并切换', 'Discard & switch')}
                    </Button>
                    <Button size="xs" variant="secondary" onClick={() => setPendingSwitch(null)}>
                      {tx('留在这里', 'Stay')}
                    </Button>
                  </div>
                </div>
              )}

              {/* Editor Header */}
              <div className="flex flex-wrap items-start justify-between gap-3 border-b border-[#EEF2F7] pb-3">
                <div className="min-w-0 flex-1 space-y-1">
                  <div className="flex flex-wrap items-center gap-2">
                    {selected.scope === 'global' ? (
                      <>
                        <ClientSourceBadge source={selected.client} />
                        <h3 className="text-[15px] font-semibold text-[#0F172A]">
                          {activeGlobal?.label ?? clientLabel(selected.client)}
                        </h3>
                      </>
                    ) : selected.scope === 'extra' ? (
                      <>
                        <span className="rounded-full border border-[#C7D2FE] bg-[#EEF2FF] px-2 py-0.5 text-[10.5px] font-semibold text-[#4338CA]">
                          {activeGlobal?.label ?? selected.client}
                        </span>
                        <h3 className="text-[15px] font-semibold text-[#0F172A]">
                          {activeGlobal?.label ?? selected.client}
                        </h3>
                      </>
                    ) : (
                      <>
                        <span className="rounded-full border border-[#DBEAFE] bg-[#EFF6FF] px-2 py-0.5 text-[10.5px] font-semibold text-[#1D4ED8]">
                          {tx('项目级', 'Project')}
                        </span>
                        <h3 className="text-[15px] font-semibold text-[#0F172A] truncate">
                          {activeProjectGroup?.project_name} /{' '}
                          <span className="font-mono">{selected.relativePath}</span>
                        </h3>
                      </>
                    )}
                    {isDirty && (
                      <span
                        data-testid="agents-dirty-badge"
                        className="rounded-full border border-[#FCD34D] bg-[#FEF3C7] px-2 py-0.5 text-[10.5px] font-semibold text-[#92400E]"
                      >
                        {tx('未保存', 'Unsaved')}
                      </span>
                    )}
                    {selected.scope === 'project' && !activeProjectFile && (
                      <span className="rounded-full border border-[#A7F3D0] bg-[#ECFDF5] px-2 py-0.5 text-[10.5px] font-semibold text-[#047857]">
                        {tx('新建草稿', 'New draft')}
                      </span>
                    )}
                  </div>

                  {activeFilePath && (
                    <div className="flex items-center gap-1.5 text-[11.5px] text-[#64748B] min-w-0">
                      <span className="truncate font-mono" title={activeFilePath}>
                        {formatShortPath(activeFilePath)}
                      </span>
                      <IconButton
                        size="xs"
                        label={tx('复制路径', 'Copy path')}
                        icon={<Copy />}
                        onClick={() =>
                          void navigator.clipboard
                            ?.writeText(activeFilePath)
                            .then(() => toast.success(tx('已复制路径', 'Copied path')))
                        }
                      />
                    </div>
                  )}

                  <div className="flex flex-wrap items-center gap-3 text-[11.5px] text-[#64748B] tabular-nums">
                    <span>{tx(`${draftLines} 行`, `${draftLines} lines`)}</span>
                    <span>{tx(`${draftContent.length} 字符`, `${draftContent.length} chars`)}</span>
                    <span>{(draftBytes / 1024).toFixed(1)} KB</span>
                    <span className="font-mono">~{draftTokens} tok</span>
                    {isAntigravityFile && (
                      <span
                        className={`font-semibold ${
                          antigravityPct > 100
                            ? 'text-[#BE123C]'
                            : antigravityPct >= 75
                              ? 'text-[#D97706]'
                              : 'text-[#059669]'
                        }`}
                      >
                        {tx(`24KB 上限占比 ${antigravityPct}%`, `${antigravityPct}% of 24KB cap`)}
                      </span>
                    )}
                  </div>
                </div>

                {/* Mode switcher: Edit / Preview / Diff */}
                <div
                  role="tablist"
                  aria-label={tx('编辑器视图模式', 'Editor view mode')}
                  className="inline-flex items-center rounded-xl border border-[#DCE4F0] bg-[#F1F5F9] p-0.5 text-[12px] shrink-0"
                >
                  {(
                    [
                      ['edit', tx('编辑', 'Edit'), <Edit3 key="e" className="h-3.5 w-3.5" />],
                      ['preview', tx('预览', 'Preview'), <Eye key="p" className="h-3.5 w-3.5" />],
                      ['diff', tx('改动对比', 'Diff'), <FileDiff key="d" className="h-3.5 w-3.5" />],
                    ] as [EditorViewMode, string, JSX.Element][]
                  ).map(([modeKey, label, icon]) => (
                    <button
                      key={modeKey}
                      type="button"
                      role="tab"
                      data-testid={`agents-mode-${modeKey}`}
                      aria-selected={viewMode === modeKey}
                      onClick={() => setViewMode(modeKey)}
                      className={`cursor-pointer inline-flex items-center gap-1 rounded-lg px-2.5 py-1 font-semibold transition-colors ${
                        viewMode === modeKey
                          ? 'bg-white text-[#0F172A] shadow-xs'
                          : 'text-[#64748B] hover:text-[#0F172A]'
                      }`}
                    >
                      {icon}
                      <span>{label}</span>
                    </button>
                  ))}
                </div>
              </div>

              {/* Warnings Strip */}
              {activeWarnings.length > 0 && (
                <div className="rounded-xl border border-[#FCD34D] bg-[#FFFBEB] px-3 py-2 text-[11.5px] text-[#92400E] flex flex-wrap items-center gap-2">
                  <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                  <span>
                    {activeWarnings.map((w) => localizeAgentWarning(w, tx)).join(' · ')}
                  </span>
                </div>
              )}

              {/* Global Managed-Block Mode Notice */}
              {(selected.scope === 'global' || selected.scope === 'extra') && activeGlobal?.managed_content && (
                <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[#E2E8F0] bg-[#F8FAFC] px-3 py-1.5 text-[11.5px] text-[#475569]">
                  <span
                    title={tx(
                      '默认仅编辑个人指令区并保留 Work Flow 托管块',
                      'Editing user section preserves managed blocks by default',
                    )}
                    className="rounded-full border border-[#BFDBFE] bg-[#EFF6FF] px-2 py-0.5 text-[11px] font-medium text-[#1D4ED8]"
                  >
                    {tx('含托管块', 'Managed block')}
                  </span>
                  <select
                    aria-label={tx('写入模式', 'Write mode')}
                    value={globalWriteMode}
                    onChange={(e) =>
                      setGlobalWriteMode(e.target.value as 'user_preserve_managed' | 'full')
                    }
                    className="wf-input !py-1 text-[11.5px] w-auto"
                  >
                    <option value="user_preserve_managed">
                      {tx('保留托管块', 'Preserve managed')}
                    </option>
                    <option value="full">{tx('全文编辑', 'Full file')}</option>
                  </select>
                </div>
              )}

              {/* Editor / Preview / Diff Body */}
              {viewMode === 'edit' ? (
                <textarea
                  ref={textareaRef}
                  data-testid="agents-editor-textarea"
                  aria-label={tx('Agents 指令内容编辑器', 'Agent instruction editor')}
                  value={draftContent}
                  onChange={(e) => setDraftContent(e.target.value)}
                  spellCheck={false}
                  rows={18}
                  placeholder={tx('Markdown…', 'Markdown…')}
                  className="wf-input wf-agents-textarea w-full min-h-[380px] resize-y font-mono text-[12.5px] leading-relaxed"
                />
              ) : viewMode === 'preview' ? (
                <div
                  data-testid="agents-preview-pane"
                  className="wf-agents-preview min-h-[380px] max-h-[540px] overflow-y-auto rounded-xl border border-[#E2E8F0] bg-[#FAFBFD] p-4 text-[13px] leading-relaxed text-[#0F172A] space-y-2"
                >
                  {!draftContent.trim() ? (
                    <p className="text-[#94A3B8] italic">
                      {tx('文件为空', 'Empty')}
                    </p>
                  ) : MarkdownComp ? (
                    <MarkdownComp>{draftContent}</MarkdownComp>
                  ) : (
                    <div className="space-y-2">
                      <Skeleton className="h-4 w-48" rounded="md" />
                      <Skeleton className="h-4 w-full" rounded="sm" />
                      <Skeleton className="h-4 w-3/4" rounded="sm" />
                    </div>
                  )}
                </div>
              ) : (
                <div
                  data-testid="agents-diff-pane"
                  className="wf-agents-diff min-h-[380px] max-h-[540px] overflow-auto rounded-xl border border-[#E2E8F0] bg-[#FAFBFD] p-3 font-mono text-[12px] leading-relaxed"
                >
                  {!isDirty ? (
                    <div className="flex items-center gap-2 text-[#059669] p-2">
                      <Check className="h-4 w-4" />
                      <span>{tx('无改动', 'No changes')}</span>
                    </div>
                  ) : !diffLinesFn ? (
                    <Skeleton className="h-32 w-full" rounded="lg" />
                  ) : (
                    <pre className="m-0 whitespace-pre-wrap break-words">
                      {diffChunks.map((part, idx) => {
                        const prefix = part.added ? '+' : part.removed ? '-' : ' ';
                        const cls = part.added
                          ? 'bg-[#DCFCE7] text-[#166534]'
                          : part.removed
                            ? 'bg-[#FFE4E6] text-[#9F1239]'
                            : 'text-[#475569]';
                        const lines = part.value.replace(/\n$/, '').split('\n');
                        return (
                          <div key={idx} className={`${cls} px-2 rounded-xs`}>
                            {lines.map((line, lIdx) => (
                              <div key={lIdx}>
                                <span className="select-none opacity-65 mr-2">{prefix}</span>
                                {line}
                              </div>
                            ))}
                          </div>
                        );
                      })}
                    </pre>
                  )}
                </div>
              )}

              {/* Global Cross-Client Sync Popover Panel */}
              {(selected.scope === 'global' || selected.scope === 'extra') && syncOpen && (
                <div
                  data-testid="agents-global-sync-panel"
                  className="rounded-xl border border-[#BFDBFE] bg-[#F5F9FF] p-3 space-y-2.5 text-[12px]"
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="font-semibold text-[#0F172A]">
                      {tx('同步到其他端', 'Sync to other clients')}
                    </span>
                    <IconButton
                      size="xs"
                      label={tx('关闭', 'Close')}
                      icon={<X />}
                      onClick={() => setSyncOpen(false)}
                    />
                  </div>
                  <div className="flex flex-wrap items-center gap-2">
                    {SYNC_CLIENTS.filter(
                      (c) => !(selected.scope === 'global' && c === selected.client),
                    ).map((targetClient) => {
                      const checked = syncTargets.includes(targetClient);
                      return (
                        <label
                          key={targetClient}
                          className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-[#CBD5E1] bg-white px-2.5 py-1 font-medium text-[#0F172A]"
                        >
                          <input
                            type="checkbox"
                            checked={checked}
                            onChange={() =>
                              setSyncTargets((prev) =>
                                prev.includes(targetClient)
                                  ? prev.filter((x) => x !== targetClient)
                                  : [...prev, targetClient],
                              )
                            }
                            className="accent-[#2563EB]"
                          />
                          <span>{clientLabel(targetClient)}</span>
                        </label>
                      );
                    })}
                    {extraInstructions
                      .filter((ec) => !(selected.scope === 'extra' && ec.client === selected.client))
                      .map((ec) => {
                        const checked = extraSyncTargets.includes(ec.client);
                        return (
                          <label
                            key={ec.client}
                            className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-[#CBD5E1] bg-white px-2.5 py-1 font-medium text-[#0F172A]"
                          >
                            <input
                              type="checkbox"
                              checked={checked}
                              onChange={() =>
                                setExtraSyncTargets((prev) =>
                                  prev.includes(ec.client)
                                    ? prev.filter((x) => x !== ec.client)
                                    : [...prev, ec.client],
                                )
                              }
                              className="accent-[#2563EB]"
                            />
                            <span>{ec.label}</span>
                          </label>
                        );
                      })}
                  </div>
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <select
                      aria-label={tx('同步策略', 'Sync strategy')}
                      value={syncStrategy}
                      onChange={(e) =>
                        setSyncStrategy(
                          e.target.value as 'replace_user_section' | 'append' | 'overwrite_full',
                        )
                      }
                      className="wf-input !py-1 w-auto text-[12px]"
                    >
                      <option value="replace_user_section">
                        {tx('仅替换用户区', 'Replace user section only')}
                      </option>
                      <option value="append">{tx('追加', 'Append')}</option>
                      <option value="overwrite_full">{tx('全文覆盖', 'Overwrite full')}</option>
                    </select>
                    <Button
                      size="xs"
                      variant="primary"
                      loading={syncing}
                      disabled={syncTargets.length + extraSyncTargets.length === 0}
                      leadingIcon={<ArrowRightLeft className="h-3 w-3" />}
                      onClick={() => void handleSyncGlobal()}
                    >
                      {tx('确认同步', 'Sync Now')}
                    </Button>
                  </div>
                </div>
              )}

              {/* Project Delete Confirmation */}
              {selected.scope === 'project' && activeProjectFile && confirmDelete && (
                <div
                  role="alert"
                  className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[#FECDD3] bg-[#FFF1F2] px-3 py-2 text-[12px] text-[#9F1239]"
                >
                  <span>
                    {tx(
                      `删除 ${selected.relativePath}？（自动备份）`,
                      `Delete ${selected.relativePath}? (Auto-backed up)`,
                    )}
                  </span>
                  <div className="flex items-center gap-1.5">
                    <Button
                      size="xs"
                      variant="danger"
                      data-testid="agents-delete-confirm-btn"
                      loading={deleting}
                      onClick={() => void handleDeleteProjectFile()}
                    >
                      {tx('确认删除', 'Confirm delete')}
                    </Button>
                    <Button
                      size="xs"
                      variant="secondary"
                      disabled={deleting}
                      onClick={() => setConfirmDelete(false)}
                    >
                      {tx('取消', 'Cancel')}
                    </Button>
                  </div>
                </div>
              )}

              {/* Footer Action Bar */}
              <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[#EEF2F7] pt-3">
                <div className="flex flex-wrap items-center gap-1.5">
                  {selected.scope === 'global' && isGuardrailClient(selected.client) && (
                    <Button
                      size="xs"
                      variant="secondary"
                      loading={loadingTemplate}
                      leadingIcon={<Sparkles className="h-3 w-3" />}
                      onClick={() => void handleInsertGuardrailTemplate()}
                    >
                      {tx('插入护栏模板', 'Guardrail Template')}
                    </Button>
                  )}
                  {(selected.scope === 'global' || selected.scope === 'extra') && (
                    <Button
                      size="xs"
                      variant="secondary"
                      data-testid="agents-sync-open-btn"
                      leadingIcon={<ArrowRightLeft className="h-3 w-3" />}
                      onClick={() => setSyncOpen((v) => !v)}
                    >
                      {tx('同步到其他端', 'Sync to Clients')}
                    </Button>
                  )}
                  {selected.scope === 'project' && activeProjectFile && !confirmDelete && (
                    <Button
                      size="xs"
                      variant="ghost"
                      data-testid="agents-delete-btn"
                      className="text-[#BE123C]"
                      leadingIcon={<Trash2 className="h-3 w-3" />}
                      onClick={() => setConfirmDelete(true)}
                    >
                      {tx('删除文件', 'Delete File')}
                    </Button>
                  )}
                </div>

                <div className="flex items-center gap-2">
                  {isDirty && (
                    <Button
                      size="sm"
                      variant="ghost"
                      leadingIcon={<RotateCcw className="h-3.5 w-3.5" />}
                      onClick={() => setDraftContent(baselineContent)}
                    >
                      {tx('还原', 'Revert')}
                    </Button>
                  )}
                  <Button
                    size="sm"
                    variant="primary"
                    data-testid="agents-save-btn"
                    loading={saving}
                    disabled={!isDirty && !(selected.scope === 'project' && !activeProjectFile)}
                    leadingIcon={<Save className="h-3.5 w-3.5" />}
                    onClick={() => void handleSave()}
                  >
                    {selected.scope === 'project' && !activeProjectFile
                      ? tx('创建并保存', 'Create & Save')
                      : tx('保存', 'Save')}
                  </Button>
                </div>
              </div>
            </>
          )}
        </section>
      </div>
    </div>
  );
}

export default AgentsWorkbenchPanel;
