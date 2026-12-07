import { useEffect, useMemo, useState, type JSX } from 'react';
import { toast } from 'sonner';
import {
  Check,
  Download,
  ExternalLink,
  FolderGit2,
  Loader2,
  Search,
  Sparkles,
  X,
} from '../../assets/work-flow-action-icons';
import { hubApi } from '../../api/client';
import { workflowsApi } from '../../api/workflows';
import { Button } from '../../components/ui/Button';
import { useI18n } from '../../i18n';
import type {
  InstallSkillBundleResponse,
  PreviewSkillInstallResponse,
  ProjectDto,
  SkillSearchItemDto,
  WorkflowDiscoveredClientDto,
} from '../../types/api';

export interface SkillInstallModalProps {
  open: boolean;
  onClose: () => void;
  onInstalled: () => void;
}

type InstallTab = 'search' | 'source';

export function SkillInstallModal({
  open,
  onClose,
  onInstalled,
}: SkillInstallModalProps): JSX.Element | null {
  const { tx } = useI18n();
  const [tab, setTab] = useState<InstallTab>('search');

  const [query, setQuery] = useState('');
  const [searching, setSearching] = useState(false);
  const [searchResults, setSearchResults] = useState<SkillSearchItemDto[]>([]);
  const [sourceInput, setSourceInput] = useState('');

  const [previewing, setPreviewing] = useState(false);
  const [preview, setPreview] = useState<PreviewSkillInstallResponse | null>(null);
  const [selectedSlug, setSelectedSlug] = useState<string>('');

  const [clients, setClients] = useState<WorkflowDiscoveredClientDto[]>([]);
  const [projects, setProjects] = useState<ProjectDto[]>([]);
  const [selectedClientIds, setSelectedClientIds] = useState<string[]>([]);
  const [selectedProjectIds, setSelectedProjectIds] = useState<string[]>([]);

  const [installing, setInstalling] = useState(false);
  const [installResult, setInstallResult] = useState<InstallSkillBundleResponse | null>(null);

  useEffect(() => {
    if (!open) return;
    setInstallResult(null);
    let cancelled = false;
    void (async () => {
      try {
        const [searchRes, projRes, clientRes] = await Promise.all([
          hubApi.searchSkills('').catch(() => null),
          hubApi.listProjects().catch(() => [] as ProjectDto[]),
          workflowsApi.list().then(() => null).catch(() => null),
        ]);
        if (cancelled) return;
        if (searchRes) {
          setSearchResults(searchRes.items);
        }
        setProjects(projRes.filter((p) => p.status !== 'archived' && Boolean(p.local_path)));
        void clientRes;
      } catch {
        // non-blocking
      }
      try {
        const { advisorApi } = await import('../../api/advisor');
        const disc = await advisorApi.discoverWorkflowClients();
        if (!cancelled) {
          setClients(disc);
        }
      } catch {
        // non-blocking
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [open]);

  const handleSearch = async () => {
    setSearching(true);
    try {
      const res = await hubApi.searchSkills(query.trim());
      setSearchResults(res.items);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('搜索失败', 'Search failed'));
    } finally {
      setSearching(false);
    }
  };

  const handlePreviewSource = async (src: string) => {
    const clean = src.trim();
    if (!clean) {
      toast.error(tx('请输入仓库、链接、npx 命令或本地路径', 'Enter a skill source first'));
      return;
    }
    setSourceInput(clean);
    setTab('source');
    setPreviewing(true);
    setInstallResult(null);
    try {
      const res = await hubApi.previewSkillInstall(clean);
      setPreview(res);
      setSelectedSlug(res.recommended_slug || res.skills[0]?.slug || '');
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('解析 Skill 失败', 'Preview failed'));
    } finally {
      setPreviewing(false);
    }
  };

  const handleToggleClient = (cid: string) => {
    setSelectedClientIds((prev) =>
      prev.includes(cid) ? prev.filter((x) => x !== cid) : [...prev, cid],
    );
  };

  const handleToggleProject = (pid: string) => {
    setSelectedProjectIds((prev) =>
      prev.includes(pid) ? prev.filter((x) => x !== pid) : [...prev, pid],
    );
  };

  const availableClients = useMemo(
    () =>
      clients.filter((c) => c.detected || c.isCustom || Boolean(c.skillsDir)),
    [clients],
  );

  const selectedCandidate = useMemo(
    () =>
      preview?.skills.find((s) => s.slug === selectedSlug) ??
      preview?.skills[0] ??
      null,
    [preview, selectedSlug],
  );

  const scopeHint = useMemo(() => {
    if (selectedProjectIds.length === 0 && selectedClientIds.length === 0) {
      return tx(
        '未选择客户端与项目 → 默认安装到全局共享目录 (~/.agents/skills) 及所有已检测与自定义客户端。',
        'No client/project selected -> Installs globally to ~/.agents/skills and all detected/custom clients.',
      );
    }
    if (selectedProjectIds.length === 0) {
      return tx(
        `将全局安装到选中的 ${selectedClientIds.length} 个客户端全局 Skills 目录。`,
        `Installs globally into ${selectedClientIds.length} selected client(s).`,
      );
    }
    if (selectedClientIds.length === 0) {
      return tx(
        `将安装到选中的 ${selectedProjectIds.length} 个项目的 .agents/skills 目录。`,
        `Installs into .agents/skills of ${selectedProjectIds.length} selected project(s).`,
      );
    }
    return tx(
      `将安装到选中的 ${selectedProjectIds.length} 个项目的 .agents/skills 及选中客户端的项目级目录。`,
      `Installs into ${selectedProjectIds.length} project(s) (.agents/skills + selected client subdirs).`,
    );
  }, [selectedClientIds.length, selectedProjectIds.length, tx]);

  const handleInstall = async () => {
    if (!preview || !selectedCandidate) {
      await handlePreviewSource(sourceInput);
      return;
    }
    setInstalling(true);
    try {
      const res = await hubApi.executeSkillInstall({
        source: sourceInput.trim(),
        skill_slug: selectedCandidate.slug,
        target_clients: selectedClientIds,
        target_project_ids: selectedProjectIds,
      });
      setInstallResult(res);
      toast.success(
        tx(
          `已安装 ${res.slug} 到 ${res.written_paths.length} 个目标路径`,
          `Installed ${res.slug} to ${res.written_paths.length} path(s)`,
        ),
      );
      onInstalled();
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('安装失败', 'Install failed'));
    } finally {
      setInstalling(false);
    }
  };

  if (!open) return null;

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 backdrop-blur-xs p-4"
      role="dialog"
      aria-modal="true"
      aria-label={tx('下载并安装 Skill', 'Download & Install Skill')}
      data-testid="skill-install-modal"
    >
      <div className="surface-card w-full max-w-3xl max-h-[88vh] flex flex-col rounded-2xl border border-[#DCE4F0] shadow-xl overflow-hidden">
        <header className="flex items-center justify-between gap-3 border-b border-[#E5E9F0] px-5 py-3.5">
          <div className="flex items-center gap-2 min-w-0">
            <Download className="h-4.5 w-4.5 text-[#2563EB] shrink-0" />
            <h2 className="text-[15px] font-semibold text-[#0F172A] truncate">
              {tx('下载并安装 Skill', 'Download & Install Skill')}
            </h2>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label={tx('关闭弹窗', 'Close')}
            className="cursor-pointer rounded-lg p-1.5 text-[#64748B] hover:bg-[#F1F5F9] hover:text-[#0F172A]"
          >
            <X className="h-4 w-4" />
          </button>
        </header>

        <div className="flex-1 overflow-y-auto px-5 py-4 space-y-4">
          {/* Source mode tabs */}
          <div className="inline-flex items-center rounded-xl border border-[#DCE4F0] bg-[#F1F5F9] p-0.5 text-[12px]">
            <button
              type="button"
              onClick={() => setTab('search')}
              className={`cursor-pointer rounded-lg px-3 py-1 font-semibold transition-colors ${
                tab === 'search' ? 'bg-white text-[#0F172A] shadow-xs' : 'text-[#64748B] hover:text-[#0F172A]'
              }`}
            >
              {tx('在线搜索 / 精选库', 'Search / Curated')}
            </button>
            <button
              type="button"
              onClick={() => setTab('source')}
              className={`cursor-pointer rounded-lg px-3 py-1 font-semibold transition-colors ${
                tab === 'source' ? 'bg-white text-[#0F172A] shadow-xs' : 'text-[#64748B] hover:text-[#0F172A]'
              }`}
            >
              {tx('链接 / npx 命令 / 本地目录', 'URL / npx Command / Local Dir')}
            </button>
          </div>

          {tab === 'search' ? (
            <div className="space-y-3">
              <div className="flex items-center gap-2">
                <div className="relative flex-1 min-w-0">
                  <Search className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 h-3.5 w-3.5 text-[#94A3B8]" />
                  <input
                    type="text"
                    value={query}
                    onChange={(e) => setQuery(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter') void handleSearch();
                    }}
                    placeholder={tx('输入关键词搜索 GitHub Skill 仓库（如 react, tdd, playwright）', 'Search GitHub skill repositories...')}
                    className="wf-input !pl-8 text-[12.5px]"
                    data-testid="skill-search-input"
                  />
                </div>
                <Button
                  size="sm"
                  variant="secondary"
                  loading={searching}
                  onClick={() => void handleSearch()}
                >
                  {tx('搜索', 'Search')}
                </Button>
              </div>

              <div className="grid grid-cols-1 gap-2 max-h-56 overflow-y-auto pr-0.5">
                {searchResults.map((item) => (
                  <div
                    key={item.id}
                    className="flex items-start justify-between gap-3 rounded-xl border border-[#E5E9F0] bg-[#FAFBFD] px-3 py-2.5"
                  >
                    <div className="min-w-0 space-y-0.5">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="text-[12.5px] font-semibold text-[#0F172A]">
                          {item.name}
                        </span>
                        {item.curated && (
                          <span className="rounded-full bg-[#EFF6FF] border border-[#BFDBFE] px-1.5 py-0 text-[10px] font-medium text-[#1D4ED8]">
                            {tx('官方精选', 'Curated')}
                          </span>
                        )}
                        {typeof item.stars === 'number' && item.stars > 0 && (
                          <span className="text-[11px] text-[#64748B] tabular-nums">
                            ★ {item.stars.toLocaleString()}
                          </span>
                        )}
                        {item.url && (
                          <a
                            href={item.url}
                            target="_blank"
                            rel="noreferrer"
                            className="inline-flex items-center gap-0.5 text-[11px] text-[#64748B] hover:text-[#2563EB]"
                          >
                            <ExternalLink className="h-3 w-3" />
                          </a>
                        )}
                      </div>
                      {item.description && (
                        <p className="text-[11.5px] text-[#64748B] line-clamp-2">
                          {item.description}
                        </p>
                      )}
                    </div>
                    <Button
                      size="xs"
                      variant="primary"
                      loading={previewing && sourceInput === item.install_source}
                      onClick={() => void handlePreviewSource(item.install_source)}
                    >
                      {tx('解析', 'Inspect')}
                    </Button>
                  </div>
                ))}
              </div>
            </div>
          ) : (
            <div className="space-y-2">
              <label className="block text-[12px] font-medium text-[#334155]">
                {tx(
                  '支持 owner/repo、GitHub URL、raw SKILL.md 链接、npx skills add 命令、或本地文件夹路径',
                  'Supports owner/repo, GitHub URL, raw SKILL.md URL, npx skills add command, or local path',
                )}
              </label>
              <div className="flex items-center gap-2">
                <input
                  type="text"
                  value={sourceInput}
                  onChange={(e) => setSourceInput(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') void handlePreviewSource(sourceInput);
                  }}
                  placeholder="anthropics/skills  |  npx skills add vercel-labs/agent-skills --skill web-design-guidelines"
                  className="wf-input font-mono text-[12px]"
                  data-testid="skill-source-input"
                />
                <Button
                  size="sm"
                  variant="secondary"
                  loading={previewing}
                  onClick={() => void handlePreviewSource(sourceInput)}
                >
                  {tx('解析包', 'Preview')}
                </Button>
              </div>
            </div>
          )}

          {previewing && (
            <div className="flex items-center gap-2 rounded-xl border border-[#DCE4F0] bg-[#F8FAFC] px-3 py-2.5 text-[12px] text-[#475569]">
              <Loader2 className="h-4 w-4 animate-spin text-[#2563EB]" />
              <span>{tx('正在安全下载并扫描 SKILL.md 清单…', 'Downloading and scanning SKILL.md manifest...')}</span>
            </div>
          )}

          {preview && (
            <div className="space-y-3 rounded-xl border border-[#DCE4F0] bg-[#FAFBFD] p-3.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2 text-[12.5px] font-semibold text-[#0F172A]">
                  <Sparkles className="h-4 w-4 text-[#7C3AED]" />
                  <span>
                    {tx(
                      `解析到 ${preview.skills.length} 个 Skill（${preview.source_label}）`,
                      `Found ${preview.skills.length} skill(s) in ${preview.source_label}`,
                    )}
                  </span>
                </div>
                {preview.source_url && (
                  <a
                    href={preview.source_url}
                    target="_blank"
                    rel="noreferrer"
                    className="inline-flex items-center gap-1 text-[11.5px] text-[#2563EB] hover:underline"
                  >
                    <span>{tx('查看来源', 'View source')}</span>
                    <ExternalLink className="h-3 w-3" />
                  </a>
                )}
              </div>

              {preview.skills.length > 1 && (
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-1.5 max-h-40 overflow-y-auto">
                  {preview.skills.map((cand) => {
                    const active = selectedCandidate?.slug === cand.slug;
                    return (
                      <button
                        key={cand.slug}
                        type="button"
                        onClick={() => setSelectedSlug(cand.slug)}
                        className={`cursor-pointer text-left rounded-lg border px-2.5 py-2 transition-colors ${
                          active
                            ? 'border-[#2563EB] bg-[#EFF6FF]'
                            : 'border-[#E2E8F0] bg-white hover:border-[#93C5FD]'
                        }`}
                      >
                        <div className="flex items-center justify-between gap-1">
                          <span className="text-[12px] font-semibold text-[#0F172A] truncate">
                            {cand.name || cand.slug}
                          </span>
                          <span className="text-[10.5px] text-[#64748B] tabular-nums">
                            {cand.file_count} files
                          </span>
                        </div>
                        {cand.description && (
                          <p className="mt-0.5 text-[11px] text-[#64748B] line-clamp-2">
                            {cand.description}
                          </p>
                        )}
                      </button>
                    );
                  })}
                </div>
              )}

              {selectedCandidate && (
                <div className="rounded-lg border border-[#E2E8F0] bg-white p-2.5 space-y-1.5">
                  <div className="flex items-center justify-between text-[11.5px]">
                    <span className="font-mono font-semibold text-[#0F172A]">
                      {selectedCandidate.slug}
                    </span>
                    <span className="text-[#64748B] tabular-nums">
                      {selectedCandidate.file_count} {tx('个文件', 'files')} ·{' '}
                      {(selectedCandidate.total_bytes / 1024).toFixed(1)} KB
                    </span>
                  </div>
                  <p className="text-[11.5px] text-[#475569]">{selectedCandidate.description}</p>
                  <div className="text-[10.5px] font-mono text-[#64748B] truncate">
                    {selectedCandidate.file_paths.join(', ')}
                  </div>
                </div>
              )}

              {/* Target Clients selector */}
              <div className="space-y-1.5">
                <div className="flex items-center justify-between">
                  <span className="text-[12px] font-medium text-[#334155]">
                    {tx('目标客户端（可多选，留空则默认安装到全局客户端）', 'Target Clients (optional; empty = global detected + custom)')}
                  </span>
                  {selectedClientIds.length > 0 && (
                    <button
                      type="button"
                      onClick={() => setSelectedClientIds([])}
                      className="cursor-pointer text-[11px] text-[#2563EB] hover:underline"
                    >
                      {tx('清空选择', 'Clear')}
                    </button>
                  )}
                </div>
                <div className="flex flex-wrap gap-1.5">
                  {availableClients.map((c) => {
                    const checked = selectedClientIds.includes(c.clientId);
                    return (
                      <button
                        key={c.clientId}
                        type="button"
                        onClick={() => handleToggleClient(c.clientId)}
                        className={`cursor-pointer inline-flex items-center gap-1 rounded-full border px-2.5 py-1 text-[11.5px] font-medium transition-colors ${
                          checked
                            ? 'border-[#2563EB] bg-[#EFF6FF] text-[#1D4ED8]'
                            : 'border-[#DCE4F0] bg-white text-[#334155] hover:border-[#94A3B8]'
                        }`}
                      >
                        {checked && <Check className="h-3 w-3" />}
                        <span>{c.name}</span>
                      </button>
                    );
                  })}
                </div>
              </div>

              {/* Target Projects selector */}
              {projects.length > 0 && (
                <div className="space-y-1.5">
                  <div className="flex items-center justify-between">
                    <span className="text-[12px] font-medium text-[#334155]">
                      {tx('目标项目（可多选，留空则安装为全局 Skill）', 'Target Projects (optional; empty = global)')}
                    </span>
                    {selectedProjectIds.length > 0 && (
                      <button
                        type="button"
                        onClick={() => setSelectedProjectIds([])}
                        className="cursor-pointer text-[11px] text-[#2563EB] hover:underline"
                      >
                        {tx('清空项目（改为全局）', 'Clear (Global)')}
                      </button>
                    )}
                  </div>
                  <div className="flex flex-wrap gap-1.5 max-h-28 overflow-y-auto">
                    {projects.map((p) => {
                      const checked = selectedProjectIds.includes(p.id);
                      return (
                        <button
                          key={p.id}
                          type="button"
                          onClick={() => handleToggleProject(p.id)}
                          className={`cursor-pointer inline-flex items-center gap-1 rounded-full border px-2.5 py-1 text-[11.5px] font-medium transition-colors ${
                            checked
                              ? 'border-[#7C3AED] bg-[#F5F3FF] text-[#6D28D9]'
                              : 'border-[#DCE4F0] bg-white text-[#334155] hover:border-[#94A3B8]'
                          }`}
                        >
                          <FolderGit2 className="h-3 w-3" />
                          <span>{p.name}</span>
                        </button>
                      );
                    })}
                  </div>
                </div>
              )}

              <div className="rounded-lg border border-[#BFDBFE] bg-[#EFF6FF] px-3 py-2 text-[11.5px] text-[#1D4ED8]">
                {scopeHint}
              </div>
            </div>
          )}

          {installResult && (
            <div className="rounded-xl border border-[#A7F3D0] bg-[#ECFDF5] p-3 space-y-1 text-[12px] text-[#047857]">
              <div className="font-semibold">
                {tx(`安装成功：${installResult.slug}`, `Installed: ${installResult.slug}`)}
              </div>
              <ul className="space-y-0.5 font-mono text-[11px]">
                {installResult.written_paths.map((wp) => (
                  <li key={wp} className="truncate" title={wp}>
                    ✓ {wp}
                  </li>
                ))}
              </ul>
              {installResult.backup_path && (
                <div className="text-[11px] opacity-80">
                  {tx('覆盖前已备份至：', 'Previous version backed up at: ')}
                  <span className="font-mono">{installResult.backup_path}</span>
                </div>
              )}
            </div>
          )}
        </div>

        <footer className="flex items-center justify-end gap-2 border-t border-[#E5E9F0] px-5 py-3">
          <Button size="sm" variant="ghost" onClick={onClose}>
            {tx('关闭', 'Close')}
          </Button>
          <Button
            size="sm"
            variant="primary"
            disabled={!preview || !selectedCandidate}
            loading={installing}
            leadingIcon={<Download className="h-3.5 w-3.5" />}
            onClick={() => void handleInstall()}
            data-testid="skill-install-confirm-btn"
          >
            {tx('确认安装 Skill', 'Install Skill')}
          </Button>
        </footer>
      </div>
    </div>
  );
}
