import { useEffect, useMemo, useRef, useState, type FormEvent } from 'react';
import { createPortal } from 'react-dom';
import {
  Check,
  CheckCircle2,
  Clock,
  Code2,
  Copy,
  ExternalLink,
  FileCode2,
  GitBranch,
  Lock,
  Plus,
  RefreshCw,
  Save,
  Sparkles,
  Trash2,
  X,
} from '../assets/work-flow-action-icons';
import { AnimatePresence, motion, useReducedMotion } from 'motion/react';
import { toast } from 'sonner';
import { hubApi, openExternalUrl } from '../api/client';
import { useFieldShake } from '../hooks/useFieldShake';
import { useI18n } from '../i18n';
import type {
  ExtraSkillFileInput,
  ManagedSkillItemDto,
  PrimaryClient,
  SkillBackupDiffResponse,
  SkillBackupItemDto,
  SkillDetailDto,
} from '../types/api';
import { PRIMARY_CLIENT_IDS } from '../utils/projects';
import { CLIENT_BRAND_THEMES } from './StatusBadge';
import { Button, IconButton, MorphButton } from './ui/Button';
import { FormField } from './ui/FormField';
import { Skeleton } from './ui/Skeleton';
import { useModalLayer } from './ui/modalStack';
import { FAST_EXIT_TRANSITION, SPRING_MODAL_ENTER } from './ui/motion';

interface SkillTemplatePreset {
  id: string;
  zhLabel: string;
  enLabel: string;
  slug: string;
  descriptionZh: string;
  descriptionEn: string;
  bodyZh: string;
  bodyEn: string;
  extraFile?: ExtraSkillFileInput;
}

const OFFICIAL_SKILL_TEMPLATES: SkillTemplatePreset[] = [
  {
    id: 'standard',
    zhLabel: '标准工作流',
    enLabel: 'Standard Workflow',
    slug: 'project-release-check',
    descriptionZh:
      '当用户要求执行发版前自检、构建验证或上线清单核对时激活此技能。',
    descriptionEn:
      'Use this skill when the user asks to run pre-release checks, build validation, or ship readiness verification.',
    bodyZh: `# 发版前标准检查流程

按顺序执行以下步骤并汇报结果：

## 执行步骤

1. 检查工作区 Git 状态，确认无遗留调试代码与敏感配置。
2. 运行类型检查与核心测试套件，确保零警告、零失败。
3. 核对构建产物完整性并输出精炼的验证摘要。`,
    bodyEn: `# Pre-Release Verification Workflow

Follow these steps in order and report results concisely:

## Steps

1. Inspect git status and confirm no debug artifacts or secrets remain.
2. Run typechecks and test suites with zero errors.
3. Verify build outputs and summarize readiness.`,
  },
  {
    id: 'script',
    zhLabel: '脚本 (scripts/)',
    enLabel: 'Script (scripts/)',
    slug: 'api-smoke-runner',
    descriptionZh:
      '当用户需要对本地接口执行快速冒烟测试或健康探针检查时调用此技能。',
    descriptionEn:
      'Use this skill when the user asks to run local API smoke checks or endpoint health probes.',
    bodyZh: `# 本地接口冒烟测试技能

通过配套脚本对服务健康度进行自动化探针验证：

## 执行步骤

1. 运行配套脚本 [smoke.ps1](./scripts/smoke.ps1) 检查核心端点响应状态。
2. 若返回非 200 状态码，定位对应路由日志并给出修复建议。`,
    bodyEn: `# API Smoke Runner

Run the bundled helper script to verify endpoint health:

## Steps

1. Execute [smoke.ps1](./scripts/smoke.ps1) against the local service.
2. Inspect any non-200 responses and suggest targeted fixes.`,
    extraFile: {
      rel_path: 'scripts/smoke.ps1',
      content: `param([string]$BaseUrl = "http://127.0.0.1:18420")
$res = Invoke-RestMethod -Uri "$BaseUrl/api/v1/health" -Method Get
Write-Host "Health status:" $res.status
`,
    },
  },
  {
    id: 'reference',
    zhLabel: '参考 (references/)',
    enLabel: 'Ref (references/)',
    slug: 'architecture-guardrails',
    descriptionZh:
      '当用户新增模块、重构分层边界或询问项目架构规范时按需加载此技能。',
    descriptionEn:
      'Use this skill when adding new modules, refactoring boundaries, or checking architecture conventions.',
    bodyZh: `# 架构分层与边界守则

保持主指令精炼，详细约定按需查阅参考手册：

## 核心原则

1. 严禁跨层反向依赖，接口契约统一收敛于 DTO 层。
2. 涉及模块拆分或命名约定时，请先阅读 [conventions.md](./references/conventions.md)。`,
    bodyEn: `# Architecture Guardrails

Keep main instructions concise and load detailed references on demand:

## Guidelines

1. Keep module boundaries unidirectional and centralize DTO contracts.
2. Read [conventions.md](./references/conventions.md) before introducing new packages.`,
    extraFile: {
      rel_path: 'references/conventions.md',
      content: `# 模块与命名约定手册

- 领域逻辑保持纯函数与可测试性，避免直接耦合外部传输协议。
- 所有写盘操作前必须确保幂等校验与安全备份。
`,
    },
  },
  {
    id: 'review',
    zhLabel: '代码审查门禁',
    enLabel: 'Code Review Gate',
    slug: 'strict-code-review',
    descriptionZh:
      '当用户请求代码评审、PR 审查或排查潜在边界缺陷与安全隐患时触发。',
    descriptionEn:
      'Use this skill when the user asks for code review, PR audit, or bug and security inspection.',
    bodyZh: `# 深度代码审查清单

聚焦真实缺陷、并发安全与可维护性，不输出空洞套话：

## 审查维度

1. **正确性与边界**：空值、越界、错误传播与异常回滚是否完备。
2. **安全性**：路径穿越、命令注入、敏感凭据泄露风险排查。
3. **性能与体验**：是否存在重复请求、N+1 查询或界面布局抖动。`,
    bodyEn: `# Code Review Checklist

Focus on real defects, edge cases, and security rather than style nitpicks:

## Dimensions

1. **Correctness**: Null safety, error propagation, and rollback handling.
2. **Security**: Path traversal, injection, and credential safety.
3. **Performance**: Avoid N+1 queries and layout thrashing.`,
  },
];

export function formatSkillTimestamp(iso: string | null | undefined): string | null {
  if (!iso) return null;
  const trimmed = iso.trim();
  if (!trimmed) return null;
  const d = new Date(trimmed);
  if (Number.isNaN(d.getTime())) {
    const m = /^(\d{4})-(\d{2})-(\d{2})/.exec(trimmed);
    return m ? `${m[1]}/${m[2]}/${m[3]}` : trimmed.slice(0, 10);
  }
  const ageMs = Date.now() - d.getTime();
  const yyyy = d.getFullYear();
  const mm = String(d.getMonth() + 1).padStart(2, '0');
  const dd = String(d.getDate()).padStart(2, '0');
  if (ageMs >= 0 && ageMs < 7 * 24 * 60 * 60 * 1000) {
    const hh = String(d.getHours()).padStart(2, '0');
    const min = String(d.getMinutes()).padStart(2, '0');
    return `${mm}/${dd} ${hh}:${min}`;
  }
  return `${yyyy}/${mm}/${dd}`;
}

function sanitizeSkillSlug(raw: string): string {
  return raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9-_]+/g, '-')
    .replace(/-{2,}/g, '-')
    .replace(/^-+|-+$/g, '');
}

function renderSkillMdPreview(slug: string, description: string, body: string): string {
  const safeName = slug || 'my-custom-skill';
  const descLines = (description || '说明何时激活该技能以及它解决的核心任务。')
    .trim()
    .split(/\r?\n/)
    .map((line) => `  ${line}`)
    .join('\n');
  return `---\nname: ${safeName}\ndescription: >-\n${descLines}\n---\n\n${body.trim()}\n`;
}

export interface SkillStudioModalProps {
  open: boolean;
  mode: 'create' | 'inspect';
  skill?: ManagedSkillItemDto | null;
  defaultClient?: PrimaryClient | null;
  dark?: boolean;
  onClose: () => void;
  onSaved: () => Promise<void> | void;
  onNotice: (msg: string) => void;
}

export function SkillStudioModal({
  open,
  mode: initialMode,
  skill,
  defaultClient,
  dark = false,
  onClose,
  onSaved,
  onNotice,
}: SkillStudioModalProps) {
  return createPortal(
    <AnimatePresence>
      {open && (
        <SkillStudioDialog
          key={`skill-studio-${initialMode}-${skill?.slug ?? 'new'}`}
          initialMode={initialMode}
          skill={skill ?? null}
          defaultClient={defaultClient ?? null}
          dark={dark}
          onClose={onClose}
          onSaved={onSaved}
          onNotice={onNotice}
        />
      )}
    </AnimatePresence>,
    document.body,
  );
}

function SkillStudioDialog({
  initialMode,
  skill,
  defaultClient,
  dark,
  onClose,
  onSaved,
  onNotice,
}: {
  initialMode: 'create' | 'inspect';
  skill: ManagedSkillItemDto | null;
  defaultClient: PrimaryClient | null;
  dark: boolean;
  onClose: () => void;
  onSaved: () => Promise<void> | void;
  onNotice: (msg: string) => void;
}) {
  const { tx, lang, clientLabel } = useI18n();
  const reduceMotion = useReducedMotion();

  const [mode, setMode] = useState<'create' | 'inspect'>(initialMode);
  const [loadingDetail, setLoadingDetail] = useState(initialMode === 'inspect' && Boolean(skill));
  const [detail, setDetail] = useState<SkillDetailDto | null>(null);

  const [slug, setSlug] = useState(() => (initialMode === 'inspect' && skill ? skill.slug : ''));
  const [description, setDescription] = useState(() =>
    initialMode === 'inspect' && skill ? skill.description : '',
  );
  const [bodyMarkdown, setBodyMarkdown] = useState('');
  const [targetClients, setTargetClients] = useState<PrimaryClient[]>(() => {
    if (initialMode === 'inspect' && skill) {
      const valid = skill.installed_clients.filter((c): c is PrimaryClient =>
        PRIMARY_CLIENT_IDS.includes(c as PrimaryClient),
      );
      return valid.length > 0 ? valid : ['antigravity', 'codex', 'claude'];
    }
    if (defaultClient) return [defaultClient];
    return ['antigravity', 'codex', 'claude'];
  });

  const [includeExtraFile, setIncludeExtraFile] = useState(false);
  const [extraRelPath, setExtraRelPath] = useState('scripts/helper.ps1');
  const [extraContent, setExtraContent] = useState('');
  const [previewRaw, setPreviewRaw] = useState(false);
  const [saving, setSaving] = useState(false);

  const dialogRef = useRef<HTMLDivElement>(null);
  const slugInputRef = useRef<HTMLInputElement>(null);
  const descInputRef = useRef<HTMLTextAreaElement>(null);
  const targetRef = useRef<HTMLButtonElement>(null);
  const validationFocus = useRef<'slug' | 'description' | 'targets' | null>(null);
  const { triggerError, clearError, clearAll, fieldClass, errorMessage } = useFieldShake<
    'slug' | 'description' | 'targets'
  >();

  // Delete confirmation state
  const [showDeleteConfirm, setShowDeleteConfirm] = useState(false);
  const [deleteClients, setDeleteClients] = useState<PrimaryClient[]>([]);
  const [deleting, setDeleting] = useState(false);

  // Version history / backup restore state (Dev #3A)
  const [historyOpen, setHistoryOpen] = useState(false);
  const [backups, setBackups] = useState<SkillBackupItemDto[]>([]);
  const [loadingBackups, setLoadingBackups] = useState(false);
  const [selectedBackupId, setSelectedBackupId] = useState<string | null>(null);
  const [backupDiff, setBackupDiff] = useState<SkillBackupDiffResponse | null>(null);
  const [loadingDiff, setLoadingDiff] = useState(false);
  const [restoringBackupId, setRestoringBackupId] = useState<string | null>(null);

  useModalLayer('skill-studio-modal', onClose, { dialogRef });

  useEffect(() => {
    if (previewRaw || !validationFocus.current) return;
    const field = validationFocus.current;
    validationFocus.current = null;
    if (field === 'slug') slugInputRef.current?.focus();
    else if (field === 'description') descInputRef.current?.focus();
    else targetRef.current?.focus();
  }, [previewRaw, fieldClass]);

  useEffect(() => {
    if (mode !== 'inspect' || !skill) return;
    let active = true;
    setLoadingDetail(true);
    setHistoryOpen(false);
    setBackupDiff(null);
    setSelectedBackupId(null);
    clearAll();
    hubApi
      .getSkillDetail(skill.slug, defaultClient ?? undefined)
      .then((d) => {
        if (!active) return;
        setDetail(d);
        setSlug(d.slug);
        setDescription(d.description);
        setBodyMarkdown(d.body_markdown || d.raw_skill_md);
        const installed = d.installed_clients.filter((c): c is PrimaryClient =>
          PRIMARY_CLIENT_IDS.includes(c as PrimaryClient),
        );
        if (installed.length > 0) {
          setTargetClients(installed);
        }
        const editableClients = installed.filter((c) => {
          const loc = d.locations.find((l) => l.client === c);
          return !loc?.readonly;
        });
        setDeleteClients(
          defaultClient && editableClients.includes(defaultClient)
            ? [defaultClient]
            : editableClients,
        );
      })
      .catch((err) => {
        if (!active) return;
        toast.error(
          err instanceof Error ? err.message : tx('读取技能详情失败', 'Failed to load skill detail'),
        );
      })
      .finally(() => {
        if (active) setLoadingDetail(false);
      });

    setLoadingBackups(true);
    hubApi
      .listSkillBackups(skill.slug)
      .then((list) => {
        if (active) setBackups(list);
      })
      .catch(() => {
        if (active) setBackups([]);
      })
      .finally(() => {
        if (active) setLoadingBackups(false);
      });

    return () => {
      active = false;
    };
  }, [clearAll, defaultClient, mode, skill, tx]);

  const handleLoadBackupDiff = async (bk: SkillBackupItemDto) => {
    if (!skill) return;
    setSelectedBackupId(bk.backup_id);
    setLoadingDiff(true);
    try {
      const diff = await hubApi.diffSkillBackup(
        skill.slug,
        bk.backup_id,
        bk.clients[0],
      );
      setBackupDiff(diff);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('加载版本对比失败', 'Failed to load diff'));
    } finally {
      setLoadingDiff(false);
    }
  };

  const handleRestoreBackup = async (bk: SkillBackupItemDto) => {
    if (!skill || restoringBackupId) return;
    setRestoringBackupId(bk.backup_id);
    try {
      const res = await hubApi.restoreSkillBackup(skill.slug, {
        backup_id: bk.backup_id,
      });
      const refreshed = await hubApi.getSkillDetail(skill.slug, defaultClient ?? undefined);
      setDetail(refreshed);
      setDescription(refreshed.description);
      setBodyMarkdown(refreshed.body_markdown || refreshed.raw_skill_md);
      const nextBackups = await hubApi.listSkillBackups(skill.slug).catch(() => []);
      setBackups(nextBackups);
      setBackupDiff(null);
      setSelectedBackupId(null);
      await onSaved();
      onNotice(
        tx(
          `已恢复技能到备份 ${res.backup_id.slice(0, 16)}（覆盖前已自动留档）`,
          `Restored backup ${res.backup_id.slice(0, 16)}`,
        ),
      );
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('恢复备份失败', 'Failed to restore backup'));
    } finally {
      setRestoringBackupId(null);
    }
  };

  const applyTemplate = (tpl: SkillTemplatePreset) => {
    setSlug(tpl.slug);
    setDescription(lang === 'zh' ? tpl.descriptionZh : tpl.descriptionEn);
    setBodyMarkdown(lang === 'zh' ? tpl.bodyZh : tpl.bodyEn);
    if (tpl.extraFile) {
      setIncludeExtraFile(true);
      setExtraRelPath(tpl.extraFile.rel_path);
      setExtraContent(tpl.extraFile.content);
    } else {
      setIncludeExtraFile(false);
      setExtraContent('');
    }
    clearAll();
  };

  const toggleTargetClient = (client: PrimaryClient) => {
    clearError('targets');
    setTargetClients((prev) =>
      prev.includes(client) ? prev.filter((c) => c !== client) : [...prev, client],
    );
  };

  const isReadonlyInspect = mode === 'inspect' && Boolean(detail?.readonly ?? skill?.readonly);

  const editableInstalledClients = useMemo<PrimaryClient[]>(() => {
    const locs = detail?.locations ?? skill?.locations ?? [];
    const out: PrimaryClient[] = [];
    for (const c of PRIMARY_CLIENT_IDS) {
      const installed = (detail?.installed_clients ?? skill?.installed_clients ?? []).includes(c);
      if (!installed) continue;
      const loc = locs.find((l) => l.client === c);
      if (!loc?.readonly) {
        out.push(c);
      }
    }
    return out;
  }, [detail, skill]);

  const missingClients = useMemo<PrimaryClient[]>(() => {
    const installed = detail?.installed_clients ?? skill?.installed_clients ?? [];
    return PRIMARY_CLIENT_IDS.filter((c) => !installed.includes(c));
  }, [detail, skill]);

  const livePreviewSource = useMemo(() => {
    if (isReadonlyInspect && detail?.raw_skill_md) {
      return detail.raw_skill_md;
    }
    return renderSkillMdPreview(sanitizeSkillSlug(slug) || slug, description, bodyMarkdown);
  }, [bodyMarkdown, description, detail?.raw_skill_md, isReadonlyInspect, slug]);

  const handleSave = async (e: FormEvent) => {
    e.preventDefault();
    if (saving) return;
    const cleanSlug = mode === 'inspect' ? slug.trim() : sanitizeSkillSlug(slug);
    const missingSlug = !cleanSlug;
    const missingDesc = !description.trim();
    const missingTargets = targetClients.length === 0;

    if (missingSlug || missingDesc || missingTargets) {
      if (previewRaw) setPreviewRaw(false);
      validationFocus.current = missingSlug ? 'slug' : missingDesc ? 'description' : 'targets';
      if (missingSlug) {
        const msg = tx(
          '请填写有效的英文短横线技能标识（如 api-test-runner）',
          'Enter a valid lowercase hyphenated skill slug',
        );
        triggerError('slug', msg);
      }
      if (missingDesc) {
        const msg = tx('请填写触发条件与功能描述（description）', 'Skill description is required');
        triggerError('description', msg);
      }
      if (missingTargets) {
        const msg = tx('请至少选择一个目标客户端', 'Select at least one target client');
        triggerError('targets', msg);
      }
      return;
    }

    setSaving(true);
    clearAll();
    try {
      const extra_files: ExtraSkillFileInput[] =
        includeExtraFile && extraRelPath.trim() && extraContent.trim()
          ? [{ rel_path: extraRelPath.trim(), content: extraContent }]
          : [];

      await hubApi.upsertSkill({
        slug: cleanSlug,
        name: cleanSlug,
        description: description.trim(),
        body_markdown: bodyMarkdown.trim(),
        target_clients: targetClients,
        ...(extra_files.length > 0 ? { extra_files } : {}),
      });
      onNotice(
        tx(
          `技能「${cleanSlug}」已写入 ${targetClients.length} 个客户端`,
          `Saved "${cleanSlug}" to ${targetClients.length} client(s)`,
        ),
      );
      await onSaved();
      onClose();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('保存技能失败', 'Failed to save skill'));
    } finally {
      setSaving(false);
    }
  };

  const handleQuickSyncTo = async (targets: PrimaryClient[]): Promise<boolean> => {
    const activeSlug = detail?.slug ?? skill?.slug;
    if (!activeSlug || targets.length === 0) return false;
    try {
      const sourceClient = (detail?.installed_clients ?? skill?.installed_clients ?? [])[0];
      await hubApi.syncSkill(activeSlug, {
        source_client: sourceClient,
        target_clients: targets,
      });
      onNotice(
        tx(
          `已将「${activeSlug}」同步至 ${targets.map((c) => clientLabel(c)).join(' / ')}`,
          `Synced "${activeSlug}" to ${targets.length} client(s)`,
        ),
      );
      await onSaved();
      const refreshed = await hubApi.getSkillDetail(activeSlug, defaultClient ?? undefined);
      setDetail(refreshed);
      const nextInstalled = refreshed.installed_clients.filter((c): c is PrimaryClient =>
        PRIMARY_CLIENT_IDS.includes(c as PrimaryClient),
      );
      setTargetClients(nextInstalled);
      return true;
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('同步技能失败', 'Failed to sync skill'));
      return false;
    }
  };

  const handleConfirmDelete = async (deleteAll: boolean) => {
    const activeSlug = detail?.slug ?? skill?.slug;
    if (!activeSlug) return;
    const targets = deleteAll ? editableInstalledClients : deleteClients;
    if (targets.length === 0) {
      toast.error(tx('请选择要移除的可编辑客户端', 'Select at least one removable client'));
      return;
    }
    setDeleting(true);
    try {
      await hubApi.deleteSkill(
        activeSlug,
        deleteAll && editableInstalledClients.length === (detail?.installed_clients.length ?? 0)
          ? { all: true }
          : { clients: targets },
      );
      onNotice(
        tx(
          `已从 ${targets.map((c) => clientLabel(c)).join(' / ')} 移除技能「${activeSlug}」（已自动备份）`,
          `Removed "${activeSlug}" from ${targets.length} client(s) (backed up)`,
        ),
      );
      await onSaved();
      onClose();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('删除技能失败', 'Failed to delete skill'));
    } finally {
      setDeleting(false);
    }
  };

  const handleCloneEditable = () => {
    const base = sanitizeSkillSlug(detail?.slug ?? skill?.slug ?? 'skill');
    setMode('create');
    setSlug(`${base}-custom`);
    setDescription(detail?.description ?? skill?.description ?? '');
    setBodyMarkdown(detail?.body_markdown ?? '');
    setTargetClients(defaultClient ? [defaultClient] : ['antigravity', 'codex', 'claude']);
    setPreviewRaw(false);
    setShowDeleteConfirm(false);
    clearAll();
  };

  return (
    <motion.div
      initial={reduceMotion ? false : { opacity: 0 }}
      animate={{ opacity: 1, transition: { duration: 0.14 } }}
      exit={{ opacity: 0, transition: FAST_EXIT_TRANSITION }}
      className={`wf-dialog-overlay wf-dialog-overlay--centered fixed inset-0 z-[1050] flex items-center justify-center px-3 sm:px-6 ${dark ? 'wf-embedded-dark' : ''}`}
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <motion.div
        ref={dialogRef}
        data-testid="skill-studio-modal"
        role="dialog"
        aria-modal="true"
        tabIndex={-1}
        aria-label={
          mode === 'create'
            ? tx('新建技能', 'New Skill')
            : tx('技能详情', 'Skill Details')
        }
        initial={reduceMotion ? false : { opacity: 0, scale: 0.96, y: 10 }}
        animate={{ opacity: 1, scale: 1, y: 0, transition: SPRING_MODAL_ENTER }}
        exit={
          reduceMotion
            ? { opacity: 0, transition: FAST_EXIT_TRANSITION }
            : { opacity: 0, scale: 0.97, y: 4, transition: FAST_EXIT_TRANSITION }
        }
        className="wf-dialog wf-dialog--wide relative"
      >
        {/* Pinned Header */}
        <div className="wf-dialog__header flex flex-wrap items-center justify-between gap-2.5">
          <div className="flex items-center gap-3 min-w-0">
            <div className="wf-dialog__mark">
              <FileCode2 className="h-4 w-4" />
            </div>
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2 min-w-0">
                <h2 className="min-w-0 max-w-full text-[16px] font-semibold text-[#0F172A] truncate">
                  {mode === 'create'
                    ? tx('新建技能 (SKILL.md)', 'New Skill')
                    : detail?.name || skill?.name || slug}
                </h2>
                {mode === 'inspect' && detail?.frontmatter_valid && (
                  <span className="shrink-0 inline-flex items-center gap-1 rounded-full border border-[#A7F3D0] bg-[#ECFDF5] px-2 py-0.5 text-[11.5px] font-semibold text-[#047857]">
                    <CheckCircle2 className="h-3 w-3" />
                    <span>{tx('规范有效', 'Valid')}</span>
                  </span>
                )}
                {isReadonlyInspect && (
                  <span className="shrink-0 inline-flex items-center gap-1 rounded-full border border-[#CBD5E1] bg-[#F1F4F9] px-2 py-0.5 text-[11.5px] font-semibold text-[#475569]">
                    <Lock className="h-3 w-3" />
                    <span>{tx('内置只读', 'Read-Only')}</span>
                  </span>
                )}
              </div>
              <div className="text-[12px] font-mono text-[#526074] truncate">
                {`skills/${sanitizeSkillSlug(slug) || slug || 'my-skill'}/SKILL.md`}
              </div>
              {mode === 'create' && (
                <div className="text-[11px] text-[#64748B]">
                  {tx('写好技能说明与规则后，可一键安装到选中的 AI 客户端里直接使用', 'Write skill instructions and sync directly to selected AI clients')}
                </div>
              )}
            </div>
          </div>

          <div className="shrink-0 flex items-center gap-1.5">
            <Button
              data-testid="skill-preview-toggle"
              aria-pressed={previewRaw}
              leadingIcon={<Code2 />}
              variant="secondary"
              size="xs"
              onClick={() => setPreviewRaw((v) => !v)}
            >
              {previewRaw ? tx('返回表单', 'Form') : tx('预览源码', 'SKILL.md')}
            </Button>
            <IconButton onClick={onClose} label={tx('关闭', 'Close')} icon={<X />} />
          </div>
        </div>

        {/* Flex Form: Scrollable Body + Pinned Footer */}
        <form noValidate onSubmit={handleSave} className="flex flex-1 min-h-0 flex-col overflow-hidden">
          <div className="wf-dialog__body flex-1 px-4 py-4 space-y-3.5">
            {/* Starter Templates (Create Mode - single compact row) */}
            {mode === 'create' && (
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="text-[12px] font-semibold text-[#334155] mr-1">
                  {tx('模板：', 'Templates:')}
                </span>
                {OFFICIAL_SKILL_TEMPLATES.map((tpl) => (
                  <Button
                    key={tpl.id}
                    data-testid={`skill-template-${tpl.id}`}
                    onClick={() => applyTemplate(tpl)}
                    variant="secondary"
                    size="xs"
                    leadingIcon={<Sparkles className="text-[#2563EB]" />}
                  >
                    {lang === 'zh' ? tpl.zhLabel : tpl.enLabel}
                  </Button>
                ))}
              </div>
            )}

            {/* Provenance metadata strip (Inspect Mode: installed_at, updated_at, GitHub source) */}
            {mode === 'inspect' && (() => {
              const installedIso = detail?.installed_at ?? skill?.installed_at ?? null;
              const updatedIso = detail?.updated_at ?? skill?.updated_at ?? null;
              const sourceUrl = detail?.source_url ?? skill?.source_url ?? null;
              const sourceRepo = detail?.source_repo ?? skill?.source_repo ?? null;
              const installedLabel = formatSkillTimestamp(installedIso);
              const updatedLabel = formatSkillTimestamp(updatedIso);
              if (!installedLabel && !updatedLabel && !sourceUrl) return null;

              return (
                <div
                  data-testid="skill-modal-provenance"
                  className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[#E6EDF7] bg-[#F8FAFD] px-3.5 py-2 text-[12px] text-[#475569]"
                >
                  <div className="flex flex-wrap items-center gap-3 tabular-nums">
                    {installedLabel && (
                      <span
                        title={installedIso ?? undefined}
                        className="inline-flex items-center gap-1"
                      >
                        <Clock className="h-3 w-3 text-[#64748B]" />
                        <span className="text-[#64748B]">{tx('安装', 'Installed')}</span>
                        <span className="font-medium text-[#0F172A]">{installedLabel}</span>
                      </span>
                    )}
                    {updatedLabel && (
                      <span
                        title={updatedIso ?? undefined}
                        className="inline-flex items-center gap-1"
                      >
                        <RefreshCw className="h-3 w-3 text-[#64748B]" />
                        <span className="text-[#64748B]">{tx('更新', 'Updated')}</span>
                        <span className="font-medium text-[#0F172A]">{updatedLabel}</span>
                      </span>
                    )}
                  </div>
                  {sourceUrl && (
                    <a
                      href={sourceUrl}
                      target="_blank"
                      rel="noreferrer"
                      title={sourceUrl}
                      onClick={(e) => {
                        e.preventDefault();
                        void openExternalUrl(sourceUrl);
                      }}
                      className="inline-flex items-center gap-1 rounded-full border border-[#CBD5E1] bg-white px-2.5 py-0.5 text-[11.5px] font-semibold text-[#1E293B] hover:border-[#2563EB] hover:bg-[#EFF6FF] hover:text-[#1D4ED8] transition-colors max-w-full"
                    >
                      <GitBranch className="h-3 w-3 shrink-0" />
                      <span className="truncate">
                        {sourceRepo ? `GitHub · ${sourceRepo}` : tx('GitHub 源', 'GitHub')}
                      </span>
                      <ExternalLink className="h-3 w-3 shrink-0 opacity-75" />
                    </a>
                  )}
                </div>
              );
            })()}

          {loadingDetail ? (
            <div
              role="status"
              aria-live="polite"
              aria-busy="true"
              aria-label={tx('正在加载技能详情…', 'Loading skill details...')}
              data-testid="skill-detail-skeleton"
              className="space-y-3.5 py-1"
            >
              <span className="sr-only">{tx('正在加载技能详情…', 'Loading skill details...')}</span>
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-12">
                <div className="sm:col-span-5 space-y-1.5">
                  <Skeleton className="h-3.5 w-20" rounded="sm" />
                  <Skeleton className="h-9 w-full" rounded="lg" />
                </div>
                <div className="sm:col-span-7 space-y-1.5">
                  <Skeleton className="h-3.5 w-24" rounded="sm" />
                  <div className="flex flex-wrap gap-1.5 pt-0.5">
                    <Skeleton className="h-7 w-24" rounded="lg" />
                    <Skeleton className="h-7 w-20" rounded="lg" />
                    <Skeleton className="h-7 w-20" rounded="lg" />
                    <Skeleton className="h-7 w-16" rounded="lg" />
                  </div>
                </div>
              </div>
              <div className="space-y-1.5">
                <Skeleton className="h-3.5 w-28" rounded="sm" />
                <Skeleton className="h-16 w-full" rounded="lg" />
              </div>
              <div className="space-y-1.5">
                <Skeleton className="h-3.5 w-28" rounded="sm" />
                <Skeleton className="h-32 w-full" rounded="xl" />
              </div>
            </div>
          ) : previewRaw ? (
            <div className="space-y-2">
              <div className="flex items-center justify-between">
                <span className="text-[12.5px] font-semibold text-[#334155]">
                  {tx('SKILL.md 源码', 'SKILL.md')}
                </span>
                <Button
                  variant="ghost"
                  size="xs"
                  leadingIcon={<Copy />}
                  onClick={() => {
                    void navigator.clipboard?.writeText(livePreviewSource);
                    onNotice(tx('已复制 SKILL.md 源码', 'Copied SKILL.md source'));
                  }}
                >
                  {tx('复制源码', 'Copy')}
                </Button>
              </div>
              <pre className="max-h-[380px] overflow-auto rounded-xl border border-[#CBD5E1] bg-[#0F172A] p-4 text-[12.5px] leading-relaxed text-[#E2E8F0] whitespace-pre-wrap break-words">
                {livePreviewSource}
              </pre>
            </div>
          ) : (
            <>
              {/* Slug + Description Frontmatter Fields */}
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-12">
                <div className="sm:col-span-5">
                  <FormField
                    label={tx('技能代号 (英文短横线)', 'Slug')}
                    error={errorMessage('slug')}
                  >
                    {(attrs) => (
                      <input
                        {...attrs}
                        ref={slugInputRef}
                        type="text"
                        data-testid="skill-slug-input"
                        value={slug}
                        disabled={mode === 'inspect'}
                        onChange={(e) => {
                          setSlug(e.target.value);
                          clearError('slug');
                        }}
                        onBlur={() => {
                          if (mode === 'create' && slug) {
                            setSlug(sanitizeSkillSlug(slug));
                          }
                        }}
                        placeholder="api-test-runner"
                        className={fieldClass('slug', 'wf-input font-mono text-[13px]')}
                      />
                    )}
                  </FormField>
                </div>

                <div className="sm:col-span-7 space-y-1">
                  <span className="text-[12.5px] font-semibold text-[#0F172A] block">
                    {tx('目标客户端', 'Targets')}
                  </span>
                  <div
                    role="group"
                    aria-label={tx('目标客户端', 'Targets')}
                    aria-describedby={errorMessage('targets') ? 'skill-studio-target-error' : undefined}
                    className={fieldClass(
                      'targets',
                      'flex flex-wrap items-center gap-1.5 rounded-lg border border-transparent p-1 -m-1 pt-0.5',
                    )}
                  >
                    {PRIMARY_CLIENT_IDS.map((client, index) => {
                      const checked = targetClients.includes(client);
                      const brand = CLIENT_BRAND_THEMES[client];
                      return (
                        <button
                          key={client}
                          type="button"
                          data-testid={`skill-target-${client}`}
                          ref={index === 0 ? targetRef : undefined}
                          disabled={isReadonlyInspect}
                          aria-pressed={checked}
                          onClick={() => toggleTargetClient(client)}
                          className={`tactile-press inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1 text-[12px] font-semibold ${
                            checked
                              ? brand.pillCls
                              : 'border-[#DCE4F0] bg-white text-[#94A3B8] hover:border-[#94A3B8] hover:text-[#475569]'
                          } disabled:opacity-75`}
                        >
                          {checked ? (
                            <Check className="h-3 w-3 shrink-0" />
                          ) : (
                            <Plus className="h-3 w-3 shrink-0" />
                          )}
                          <span>{clientLabel(client)}</span>
                        </button>
                      );
                    })}
                  </div>
                  {errorMessage('targets') && (
                    <p id="skill-studio-target-error" role="alert" className="wf-field__detail">
                      {errorMessage('targets')}
                    </p>
                  )}
                </div>
              </div>

              <FormField
                label={tx('何时触发与用途说明', 'Description')}
                error={errorMessage('description')}
                accessory={
                  <span className="text-[11px] text-[#64748B] tabular-nums">
                    {description.length} {tx('字符', 'chars')}
                  </span>
                }
              >
                {(attrs) => (
                  <textarea
                    {...attrs}
                    ref={descInputRef}
                    rows={2}
                    data-testid="skill-desc-input"
                    value={description}
                    readOnly={isReadonlyInspect}
                    onChange={(e) => {
                      setDescription(e.target.value);
                      clearError('description');
                    }}
                    placeholder={tx('触发条件与用途…', 'When to use this skill...')}
                    className={fieldClass('description', 'wf-input text-[13px] read-only:bg-[#F8FAFC]')}
                  />
                )}
              </FormField>

              <label className="space-y-1 block">
                <span className="text-[12.5px] font-semibold text-[#0F172A]">
                  {tx('正文 (Markdown)', 'Body (Markdown)')}
                </span>
                <textarea
                  rows={5}
                  data-testid="skill-body-input"
                  value={bodyMarkdown}
                  readOnly={isReadonlyInspect}
                  onChange={(e) => setBodyMarkdown(e.target.value)}
                  placeholder={tx('# 执行步骤\n1. ...', '# Steps\n1. ...')}
                  className="wf-input font-mono text-[12.5px] leading-relaxed read-only:bg-[#F8FAFC]"
                />
              </label>

              {/* Companion Subfiles Section */}
              {mode === 'create' ? (
                <div className="rounded-xl border border-[#E6EDF7] bg-[#F8FAFD] p-2.5 space-y-2">
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[12px] font-semibold text-[#334155]">
                      {tx('配套文件（可选）', 'Companion File')}
                    </span>
                    <Button
                      variant="subtle"
                      size="xs"
                      aria-expanded={includeExtraFile}
                      leadingIcon={includeExtraFile ? <X /> : <Plus />}
                      onClick={() => setIncludeExtraFile((v) => !v)}
                    >
                      {includeExtraFile ? tx('移除', 'Remove') : tx('添加', 'Add')}
                    </Button>
                  </div>
                  {includeExtraFile && (
                    <div className="space-y-1.5">
                      <input
                        type="text"
                        aria-label={tx('配套文件路径', 'Companion file path')}
                        value={extraRelPath}
                        onChange={(e) => setExtraRelPath(e.target.value)}
                        placeholder="scripts/run.ps1 / references/spec.md"
                        className="wf-input font-mono text-[12px]"
                      />
                      <textarea
                        rows={3}
                        aria-label={tx('配套文件内容', 'Companion file content')}
                        value={extraContent}
                        onChange={(e) => setExtraContent(e.target.value)}
                        placeholder={tx('文件内容…', 'Content...')}
                        className="wf-input font-mono text-[12px]"
                      />
                    </div>
                  )}
                </div>
              ) : (
                detail &&
                (detail.subfiles.length > 0 || detail.locations.length > 0) && (
                  <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                    <div className="min-w-0 rounded-xl border border-[#E6EDF7] bg-[#F8FAFD] p-3 space-y-1.5">
                      <div className="text-[12px] font-semibold text-[#334155]">
                        {tx(`已安装目录 (${detail.locations.length})`, `Locations (${detail.locations.length})`)}
                      </div>
                      <div className="space-y-1 max-h-28 overflow-y-auto">
                        {detail.locations.map((loc, idx) => (
                          <div
                            key={`${loc.client}-${idx}`}
                            className="text-[11.5px] text-[#475569] flex items-start gap-1.5 min-w-0"
                          >
                            <span className="font-semibold text-[#0F172A] shrink-0 whitespace-nowrap">
                              {clientLabel(loc.client)}:
                            </span>
                            <span className="min-w-0 font-mono break-all text-[#64748B]" title={loc.path}>
                              {loc.path}
                            </span>
                          </div>
                        ))}
                      </div>
                    </div>

                    <div className="min-w-0 rounded-xl border border-[#E6EDF7] bg-[#F8FAFD] p-3 space-y-1.5">
                      <div className="text-[12px] font-semibold text-[#334155]">
                        {tx(`配套子文件 (${detail.subfiles.length})`, `Companion Files (${detail.subfiles.length})`)}
                      </div>
                      {detail.subfiles.length === 0 ? (
                        <div className="text-[11.5px] text-[#64748B]">
                          {tx('无子文件', 'None')}
                        </div>
                      ) : (
                        <div className="flex flex-wrap gap-1.5 max-h-28 overflow-y-auto">
                          {detail.subfiles.map((sf) => (
                            <span
                              key={sf.rel_path}
                              title={sf.rel_path}
                              className="inline-flex max-w-full items-center gap-1 rounded-md border border-[#CBD5E1] bg-white px-2 py-0.5 font-mono text-[11px] text-[#334155]"
                            >
                              <span className="min-w-0 truncate">{sf.rel_path}</span>
                              {sf.size_bytes > 0 && (
                                <span className="shrink-0 text-[#94A3B8] tabular-nums">
                                  ({sf.size_bytes}B)
                                </span>
                              )}
                            </span>
                          ))}
                        </div>
                      )}
                    </div>
                  </div>
                )
              )}

              {/* Quick Sync Bar in Inspect Mode when missing on some clients */}
              {mode === 'inspect' && missingClients.length > 0 && (
                <div className="rounded-xl border border-[#BFDBFE] bg-[#EFF6FF]/75 px-3.5 py-2.5 flex flex-wrap items-center justify-between gap-2">
                  <span className="text-[12.5px] font-medium text-[#1E3A8A]">
                    {tx(
                      `未安装：${missingClients.map((c) => clientLabel(c)).join(' · ')}`,
                      `Missing: ${missingClients.map((c) => clientLabel(c)).join(', ')}`,
                    )}
                  </span>
                  <div className="flex flex-wrap items-center gap-1.5">
                    {missingClients.map((mc) => (
                      <MorphButton
                        key={mc}
                        variant="secondary"
                        size="xs"
                        idleLabel={`+ ${clientLabel(mc)}`}
                        loadingLabel={tx('同步中', 'Sync...')}
                        successLabel={tx('已安装', 'Synced')}
                        onAction={() => handleQuickSyncTo([mc])}
                      />
                    ))}
                    {missingClients.length > 1 && (
                      <MorphButton
                        data-testid="skill-sync-all-btn"
                        variant="primary"
                        size="xs"
                        idleLabel={tx('同步到全部四端', 'Sync All 4')}
                        loadingLabel={tx('同步中…', 'Syncing...')}
                        successLabel={tx('全部已同步', 'All Synced')}
                        idleIcon={<RefreshCw className="h-3 w-3" />}
                        onAction={() => handleQuickSyncTo(missingClients)}
                      />
                    )}
                  </div>
                </div>
              )}

              {/* Version History / Restore Section (Dev #3A) */}
              {mode === 'inspect' && (
                <div className="rounded-xl border border-[#E2E8F0] bg-[#FAFBFD] p-3 space-y-2">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2 text-[12.5px] font-semibold text-[#0F172A]">
                      <Clock className="h-3.5 w-3.5 text-[#2563EB]" />
                      <span>{tx('历史版本与回滚', 'Version History')}</span>
                      <span className="rounded-full bg-[#EFF6FF] px-2 py-0.5 text-[11px] font-semibold text-[#1D4ED8] tabular-nums">
                        {backups.length}
                      </span>
                    </div>
                    <Button
                      type="button"
                      size="xs"
                      variant="ghost"
                      onClick={() => setHistoryOpen((v) => !v)}
                    >
                      {historyOpen ? tx('收起历史', 'Hide') : tx('查看历史版本', 'History')}
                    </Button>
                  </div>

                  {historyOpen && (
                    <div className="space-y-2 pt-1">
                      {loadingBackups ? (
                        <div className="text-[12px] text-[#64748B]">
                          {tx('正在读取本地备份…', 'Loading backups...')}
                        </div>
                      ) : backups.length === 0 ? (
                        <div className="text-[12px] text-[#64748B]">
                          {tx('暂无历史备份（编辑或同步后会自动创建快照）。', 'No backups yet; snapshots are saved on edits and syncs.')}
                        </div>
                      ) : (
                        <div className="space-y-1.5 max-h-48 overflow-y-auto pr-1">
                          {backups.map((bk) => (
                            <div
                              key={bk.backup_id}
                              className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[#E2E8F0] bg-white px-2.5 py-2 text-[11.5px]"
                            >
                              <div className="min-w-0 space-y-0.5">
                                <div className="flex flex-wrap items-center gap-1.5">
                                  <span className="rounded bg-[#F1F5F9] px-1.5 py-0.5 font-mono text-[10.5px] font-semibold text-[#334155]">
                                    {bk.operation}
                                  </span>
                                  <span className="text-[#0F172A] font-medium tabular-nums">
                                    {formatSkillTimestamp(bk.created_at) ?? bk.created_at}
                                  </span>
                                  <span className="text-[#64748B]">
                                    {bk.clients.map((c) => clientLabel(c)).join(' · ')}
                                  </span>
                                </div>
                              </div>
                              <div className="flex items-center gap-1.5 shrink-0">
                                <Button
                                  type="button"
                                  size="xs"
                                  variant="secondary"
                                  loading={loadingDiff && selectedBackupId === bk.backup_id}
                                  onClick={() => void handleLoadBackupDiff(bk)}
                                >
                                  {tx('对比', 'Diff')}
                                </Button>
                                {!isReadonlyInspect && (
                                  <Button
                                    type="button"
                                    size="xs"
                                    variant="primary"
                                    loading={restoringBackupId === bk.backup_id}
                                    onClick={() => void handleRestoreBackup(bk)}
                                  >
                                    {tx('恢复', 'Restore')}
                                  </Button>
                                )}
                              </div>
                            </div>
                          ))}
                        </div>
                      )}

                      {backupDiff && (
                        <div className="space-y-1">
                          <div className="flex items-center justify-between text-[11px] font-semibold text-[#334155]">
                            <span>
                              {tx(
                                `差异预览 (${clientLabel(backupDiff.client)} · ${backupDiff.changed_files.length} 文件)`,
                                `Diff (${clientLabel(backupDiff.client)} · ${backupDiff.changed_files.length} files)`,
                              )}
                            </span>
                            <IconButton
                              variant="ghost"
                              size="xs"
                              label={tx('关闭差异预览', 'Close diff preview')}
                              icon={<X />}
                              onClick={() => setBackupDiff(null)}
                            />
                          </div>
                          <pre className="max-h-40 overflow-auto rounded-lg bg-[#0F172A] p-2.5 font-mono text-[11px] text-[#E2E8F0] whitespace-pre-wrap break-all">
                            {backupDiff.unified_diff || tx('SKILL.md 无文本差异', 'No SKILL.md diff')}
                          </pre>
                        </div>
                      )}
                    </div>
                  )}
                </div>
              )}

              {/* Inline Delete Confirmation Panel */}
              {mode === 'inspect' && showDeleteConfirm && (
                <div
                  data-testid="skill-delete-section"
                  className="panel-enter rounded-xl border border-[#FECDD3] bg-[#FFF1F2] p-3.5 space-y-2.5"
                >
                  <div className="text-[12.5px] font-bold text-[#BE123C]">
                    {tx('选择卸载端（自动备份）', 'Remove from (auto-backup)')}
                  </div>
                  <div className="flex flex-wrap items-center gap-1.5">
                    {editableInstalledClients.map((c) => {
                      const active = deleteClients.includes(c);
                      return (
                        <button
                          key={c}
                          type="button"
                          aria-pressed={active}
                          onClick={() =>
                            setDeleteClients((prev) =>
                              prev.includes(c) ? prev.filter((x) => x !== c) : [...prev, c],
                            )
                          }
                          className={`tactile-press inline-flex items-center gap-1 rounded-lg border px-2.5 py-1 text-[12px] font-semibold ${
                            active
                              ? 'border-[#F43F5E] bg-white text-[#BE123C]'
                              : 'border-[#FECDD3] bg-white/60 text-[#94A3B8]'
                          }`}
                        >
                          {active && <Check className="h-3 w-3" />}
                          <span>{clientLabel(c)}</span>
                        </button>
                      );
                    })}
                  </div>
                  <div className="flex flex-wrap items-center gap-2">
                    <Button
                      data-testid="confirm-delete-selected-btn"
                      variant="danger"
                      size="xs"
                      loading={deleting}
                      disabled={deleteClients.length === 0}
                      onClick={() => void handleConfirmDelete(false)}
                    >
                      {tx(`卸载所选 (${deleteClients.length})`, `Remove (${deleteClients.length})`)}
                    </Button>
                    {editableInstalledClients.length > 1 && (
                      <Button
                        data-testid="confirm-delete-skill-btn"
                        variant="danger"
                        size="xs"
                        loading={deleting}
                        onClick={() => void handleConfirmDelete(true)}
                      >
                        {tx('全部删除', 'Delete All')}
                      </Button>
                    )}
                    <Button
                      variant="secondary"
                      size="xs"
                      onClick={() => setShowDeleteConfirm(false)}
                    >
                      {tx('取消', 'Cancel')}
                    </Button>
                  </div>
                </div>
              )}
            </>
          )}
          </div>

          {/* Pinned Footer Action Bar */}
          <div className="wf-dialog__footer flex flex-wrap items-center justify-between gap-2">
            <div>
              {mode === 'inspect' && editableInstalledClients.length > 0 && !showDeleteConfirm && (
                <Button
                  data-testid="open-delete-skill-btn"
                  variant="danger"
                  size="sm"
                  leadingIcon={<Trash2 className="h-3.5 w-3.5" />}
                  onClick={() => setShowDeleteConfirm(true)}
                >
                  {tx('删除', 'Delete')}
                </Button>
              )}
              {isReadonlyInspect && (
                <Button
                  variant="secondary"
                  size="sm"
                  leadingIcon={<Copy className="h-3.5 w-3.5" />}
                  onClick={handleCloneEditable}
                >
                  {tx('克隆', 'Clone')}
                </Button>
              )}
            </div>

            <div className="flex items-center gap-2">
              <Button variant="secondary" size="sm" onClick={onClose}>
                {tx('关闭', 'Close')}
              </Button>
              {!isReadonlyInspect && (
                <Button
                  type="submit"
                  data-testid="skill-save-submit-btn"
                  variant="primary"
                  size="sm"
                  loading={saving}
                  leadingIcon={<Save className="h-3.5 w-3.5" />}
                >
                  {mode === 'create'
                    ? tx('创建', 'Create')
                    : tx('保存', 'Save')}
                </Button>
              )}
            </div>
          </div>
        </form>
      </motion.div>
    </motion.div>
  );
}
