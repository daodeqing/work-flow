import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { toast } from 'sonner';
import {
  Check,
  ChevronDown,
  CircleAlert,
  Cloud,
  Copy,
  ExternalLink,
  GitBranch,
  GitFork,
  Lock,
  Pin,
  RefreshCw,
  Search,
  Star,
  X,
} from '../assets/work-flow-action-icons';
import { hubApi, openExternalUrl } from '../api/client';
import { Button } from './ui/Button';
import { useI18n } from '../i18n';
import { formatSyncAgo } from '../lib/uiPrefs';
import { createSeqGuard, getSwr, setSwr } from '../lib/uxRuntime';
import type {
  GitHubAccountStatusDto,
  GitHubRepoItemDto,
  ProjectDto,
} from '../types/api';
import './RemoteGitHubReposSection.css';

export interface RemoteGitHubReposSectionProps {
  projects: ProjectDto[];
  forceRefreshKey: number;
  onProjectImported: (imported: ProjectDto[]) => Promise<void> | void;
}

type RemoteRepoFilter = 'featured' | 'recent' | 'issues' | 'all';

const SWR_GH_STATUS_KEY = 'overview:github-status';
const SWR_GH_REPOS_KEY = 'overview:github-repos';
const RECENT_DAYS_WINDOW = 45;
const MS_PER_DAY = 86_400_000;

const LANG_COLORS: Record<string, string> = {
  Rust: '#DEA584',
  TypeScript: '#3178C6',
  JavaScript: '#F1E05A',
  Python: '#3572A5',
  Kotlin: '#A97BFF',
  Go: '#00ADD8',
  'C++': '#F34B7D',
  'C#': '#178600',
  Java: '#B07219',
  QML: '#41CD52',
  Shell: '#89E051',
};

function normalizeRepoSlug(raw: string | null | undefined): string {
  if (!raw) return '';
  return raw
    .trim()
    .replace(/^https?:\/\/github\.com\//i, '')
    .replace(/\.git$/i, '')
    .replace(/\/+$/, '')
    .toLowerCase();
}

function getStarTier(starsCount: number): 0 | 1 | 2 | 3 {
  if (starsCount >= 50) return 3;
  if (starsCount >= 5) return 2;
  if (starsCount >= 1) return 1;
  return 0;
}

function parseTimestampMs(iso: string | null | undefined): number | null {
  if (!iso) return null;
  const ts = Date.parse(iso);
  return Number.isNaN(ts) ? null : ts;
}

function isRecentlyActive(
  pushedAt: string | null | undefined,
  days = RECENT_DAYS_WINDOW,
  nowMs = Date.now(),
): boolean {
  const ts = parseTimestampMs(pushedAt);
  if (ts === null) return false;
  return nowMs - ts <= days * MS_PER_DAY;
}

function formatPushAge(pushedAt: string | null | undefined, lang: 'zh' | 'en'): string {
  const ts = parseTimestampMs(pushedAt);
  if (ts === null) {
    return lang === 'zh' ? '无推送记录' : 'No push date';
  }
  const diffDays = Math.max(0, Math.floor((Date.now() - ts) / MS_PER_DAY));
  if (diffDays === 0) return lang === 'zh' ? '今天推送' : 'Pushed today';
  if (diffDays === 1) return lang === 'zh' ? '昨天推送' : 'Yesterday';
  if (diffDays < 30) return lang === 'zh' ? `${diffDays} 天前` : `${diffDays}d ago`;
  const d = new Date(ts);
  const yyyy = d.getFullYear();
  const mm = String(d.getMonth() + 1).padStart(2, '0');
  const dd = String(d.getDate()).padStart(2, '0');
  return `${yyyy}-${mm}-${dd}`;
}

function formatExactDateTime(iso: string | null | undefined): string {
  const ts = parseTimestampMs(iso);
  if (ts === null) return '-';
  const d = new Date(ts);
  const yyyy = d.getFullYear();
  const mm = String(d.getMonth() + 1).padStart(2, '0');
  const dd = String(d.getDate()).padStart(2, '0');
  const hh = String(d.getHours()).padStart(2, '0');
  const mi = String(d.getMinutes()).padStart(2, '0');
  return `${yyyy}-${mm}-${dd} ${hh}:${mi}`;
}

async function copyTextSafe(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // Fallback below for non-secure or restricted contexts
  }
  try {
    const el = document.createElement('textarea');
    el.value = text;
    el.setAttribute('readonly', '');
    el.style.position = 'fixed';
    el.style.opacity = '0';
    document.body.appendChild(el);
    el.select();
    const ok = document.execCommand('copy');
    document.body.removeChild(el);
    return ok;
  } catch {
    return false;
  }
}

export function RemoteGitHubReposSection({
  projects,
  forceRefreshKey,
  onProjectImported,
}: RemoteGitHubReposSectionProps) {
  const { tx, lang } = useI18n();
  const [ghStatus, setGhStatus] = useState<GitHubAccountStatusDto | null>(
    () => getSwr<GitHubAccountStatusDto>(SWR_GH_STATUS_KEY, 5 * 60_000)?.data ?? null,
  );
  const [repos, setRepos] = useState<GitHubRepoItemDto[]>(
    () => getSwr<GitHubRepoItemDto[]>(SWR_GH_REPOS_KEY, 5 * 60_000)?.data ?? [],
  );
  const [refreshing, setRefreshing] = useState(false);
  const [selectedTab, setSelectedTab] = useState<RemoteRepoFilter | null>(null);
  const [search, setSearch] = useState('');
  const [expandedRepo, setExpandedRepo] = useState<string | null>(null);
  const [pinningSlug, setPinningSlug] = useState<string | null>(null);
  const [copiedSlug, setCopiedSlug] = useState<string | null>(null);

  const seqGuardRef = useRef(createSeqGuard());
  const copyTimerRef = useRef<number | null>(null);
  const lastForceKeyRef = useRef(forceRefreshKey);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const loadRepos = useCallback(
    async (refreshRemote: boolean, showFeedback: boolean) => {
      const seq = seqGuardRef.current.next();
      if (refreshRemote) {
        setRefreshing(true);
      }
      try {
        const status = await hubApi.getGitHubStatus().catch(() => null);
        if (!seqGuardRef.current.isLatest(seq)) return;
        if (status) {
          setSwr(SWR_GH_STATUS_KEY, status);
          setGhStatus(status);
        }

        const effectiveConnected = status?.connected ?? ghStatus?.connected ?? false;
        if (!effectiveConnected) {
          if (status && !status.connected) {
            setRepos([]);
            setSwr(SWR_GH_REPOS_KEY, []);
          }
          return;
        }

        const list = await hubApi.listGitHubRepos(refreshRemote);
        if (!seqGuardRef.current.isLatest(seq)) return;
        setSwr(SWR_GH_REPOS_KEY, list);
        setRepos(list);
        if (refreshRemote) {
          const freshStatus = await hubApi.getGitHubStatus().catch(() => null);
          if (seqGuardRef.current.isLatest(seq) && freshStatus) {
            setSwr(SWR_GH_STATUS_KEY, freshStatus);
            setGhStatus(freshStatus);
          }
          if (showFeedback) {
            toast.success(
              tx(
                `已从 GitHub 同步 ${list.length} 个仓库状态`,
                `Synced ${list.length} GitHub repositories`,
              ),
            );
          }
        }
      } catch (err) {
        if (showFeedback && seqGuardRef.current.isLatest(seq)) {
          toast.error(
            err instanceof Error
              ? err.message
              : tx('刷新 GitHub 仓库失败', 'Failed to refresh GitHub repositories'),
          );
        }
      } finally {
        if (refreshRemote) {
          setRefreshing(false);
        }
      }
    },
    [ghStatus?.connected, tx],
  );

  // Initial mount: read local SQLite cache only (zero GitHub API calls).
  useEffect(() => {
    void loadRepos(false, false);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Re-sync from GitHub when Overview's manual refresh triggers.
  useEffect(() => {
    if (forceRefreshKey > 0 && forceRefreshKey !== lastForceKeyRef.current) {
      lastForceKeyRef.current = forceRefreshKey;
      void loadRepos(true, false);
    }
  }, [forceRefreshKey, loadRepos]);

  const trackedSlugs = useMemo(() => {
    const set = new Set<string>();
    for (const p of projects) {
      const slug = normalizeRepoSlug(p.github_repo);
      if (slug) set.add(slug);
    }
    return set;
  }, [projects]);

  const untrackedRepos = useMemo(() => {
    const filtered = repos.filter(
      (r) => !trackedSlugs.has(normalizeRepoSlug(r.full_name)),
    );
    return filtered.sort((a, b) => {
      const tsB = parseTimestampMs(b.pushed_at) ?? -1;
      const tsA = parseTimestampMs(a.pushed_at) ?? -1;
      if (tsB !== tsA) return tsB - tsA;
      const starDiff = (b.stargazers_count ?? 0) - (a.stargazers_count ?? 0);
      if (starDiff !== 0) return starDiff;
      const issueDiff = (b.open_issues_count ?? 0) - (a.open_issues_count ?? 0);
      if (issueDiff !== 0) return issueDiff;
      return a.name.localeCompare(b.name);
    });
  }, [repos, trackedSlugs]);

  const counts = useMemo(() => {
    const nowMs = Date.now();
    let featured = 0;
    let recent = 0;
    let issues = 0;
    for (const r of untrackedRepos) {
      const isRec = isRecentlyActive(r.pushed_at, RECENT_DAYS_WINDOW, nowMs);
      const hasStars = (r.stargazers_count ?? 0) >= 1;
      if (isRec) recent += 1;
      if (isRec || hasStars) featured += 1;
      if ((r.open_issues_count ?? 0) > 0) issues += 1;
    }
    return {
      featured,
      recent,
      issues,
      all: untrackedRepos.length,
    };
  }, [untrackedRepos]);

  const activeTab: RemoteRepoFilter =
    selectedTab ?? (counts.featured > 0 ? 'featured' : 'all');

  const visibleRepos = useMemo(() => {
    const nowMs = Date.now();
    const query = search.trim().toLowerCase();
    return untrackedRepos.filter((r) => {
      if (activeTab === 'featured') {
        const isRec = isRecentlyActive(r.pushed_at, RECENT_DAYS_WINDOW, nowMs);
        if (!isRec && (r.stargazers_count ?? 0) < 1) return false;
      } else if (activeTab === 'recent') {
        if (!isRecentlyActive(r.pushed_at, RECENT_DAYS_WINDOW, nowMs)) return false;
      } else if (activeTab === 'issues') {
        if ((r.open_issues_count ?? 0) <= 0) return false;
      }
      if (!query) return true;
      return (
        r.name.toLowerCase().includes(query) ||
        r.full_name.toLowerCase().includes(query) ||
        (r.description ?? '').toLowerCase().includes(query) ||
        (r.language ?? '').toLowerCase().includes(query)
      );
    });
  }, [activeTab, search, untrackedRepos]);

  const handlePinRepo = async (repo: GitHubRepoItemDto) => {
    if (pinningSlug) return;
    setPinningSlug(repo.full_name);
    try {
      const inferredStatus = isRecentlyActive(repo.pushed_at, RECENT_DAYS_WINDOW)
        ? 'in_progress'
        : 'incubating';
      const res = await hubApi.importGitHubRepos({
        items: [
          {
            full_name: repo.full_name,
            name: repo.name,
            status: inferredStatus,
            description: repo.description ?? undefined,
          },
        ],
      });
      await onProjectImported(res.imported);
      if (res.imported.length > 0) {
        toast.success(
          tx(
            `已将「${repo.name}」置入上方协作总览图`,
            `Pinned "${repo.name}" to Overview map`,
          ),
        );
      } else if (res.skipped.length > 0) {
        toast.info(tx('该仓库已在协作总览图中', 'Repository is already tracked'));
      } else if (res.errors.length > 0) {
        toast.error(res.errors[0].message);
      }
    } catch (err) {
      toast.error(
        err instanceof Error
          ? err.message
          : tx('置入协作图失败', 'Failed to pin repository'),
      );
    } finally {
      setPinningSlug(null);
    }
  };

  const handleCopyClone = async (repo: GitHubRepoItemDto) => {
    const cmd = `git clone https://github.com/${repo.full_name}.git`;
    const ok = await copyTextSafe(cmd);
    if (ok) {
      setCopiedSlug(repo.full_name);
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
      copyTimerRef.current = window.setTimeout(() => {
        setCopiedSlug((prev) => (prev === repo.full_name ? null : prev));
      }, 1800);
      toast.success(tx(`已复制 Clone 命令`, `Copied clone command`));
    } else {
      toast.error(tx('复制失败，请手动复制', 'Clipboard unavailable'));
    }
  };

  if (!ghStatus?.connected || untrackedRepos.length === 0) {
    return null;
  }

  const tabs: { id: RemoteRepoFilter; label: string; count: number }[] = [
    {
      id: 'featured',
      label: tx('活跃与高星', 'Active & Starred'),
      count: counts.featured,
    },
    {
      id: 'recent',
      label: tx('近期活跃', 'Recent'),
      count: counts.recent,
    },
    {
      id: 'issues',
      label: tx('有 Issue', 'With Issues'),
      count: counts.issues,
    },
    {
      id: 'all',
      label: tx('全部', 'All'),
      count: counts.all,
    },
  ];

  const syncLabel = formatSyncAgo(ghStatus.repos_fetched_at, lang);

  return (
    <section
      data-testid="overview-remote-github-repos"
      className="wf-remote-repos"
      aria-label={tx('云端与跨设备 GitHub 仓库', 'Cloud & Remote GitHub Repositories')}
    >
      <header className="wf-remote-repos__header">
        <div className="wf-remote-repos__title-wrap">
          <span className="wf-remote-repos__title-icon" aria-hidden="true">
            <Cloud size={17} />
          </span>
          <div className="wf-remote-repos__title-group">
            <div className="wf-remote-repos__title-row">
              <h2>{tx('云端 / 其他设备仓库', 'Cloud & Other-Device Repos')}</h2>
              {ghStatus.username && (
                <span className="wf-remote-repos__user-pill">
                  @{ghStatus.username}
                </span>
              )}
              <span className="wf-remote-repos__count-pill">
                {untrackedRepos.length}
              </span>
            </div>
            <p className="wf-remote-repos__subtitle">
              {tx(
                '显示本机尚未导入的 GitHub 仓库，可直接一键置入上方协作总览图继续追踪。',
                'GitHub repositories not yet on this machine — pin any to track in the map above.',
              )}
            </p>
          </div>
        </div>

        <div className="wf-remote-repos__header-actions">
          <span className="wf-remote-repos__sync-text">{syncLabel}</span>
          <Button
            data-testid="remote-repos-refresh-btn"
            variant="secondary"
            size="sm"
            loading={refreshing}
            leadingIcon={<RefreshCw size={14} />}
            onClick={() => void loadRepos(true, true)}
          >
            {tx('刷新云端', 'Sync GitHub')}
          </Button>
        </div>
      </header>

      <div className="wf-remote-repos__controls">
        <div
          className="wf-remote-repos__tabs"
          role="group"
          aria-label={tx('仓库筛选', 'Repository filter')}
        >
          {tabs.map((tab) => (
            <button
              key={tab.id}
              type="button"
              data-testid={`remote-repos-tab-${tab.id}`}
              aria-pressed={activeTab === tab.id}
              className="wf-remote-repos__tab"
              onClick={() => setSelectedTab(tab.id)}
            >
              <span>{tab.label}</span>
              <span className="wf-remote-repos__tab-count">{tab.count}</span>
            </button>
          ))}
        </div>

        <div className="wf-remote-repos__search">
          <Search size={14} className="wf-remote-repos__search-icon" />
          <input
            type="search"
            data-testid="remote-repos-search"
            className="wf-remote-repos__search-input"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder={tx('搜索仓库名、语言或简介…', 'Search repo, language, or topic...')}
            aria-label={tx('搜索远程仓库', 'Search remote repositories')}
          />
          {search && (
            <button
              type="button"
              className="wf-remote-repos__search-clear"
              aria-label={tx('清空搜索', 'Clear search')}
              onClick={() => setSearch('')}
            >
              <X size={13} />
            </button>
          )}
        </div>
      </div>

      {visibleRepos.length === 0 ? (
        <div className="wf-remote-repos__empty">
          <span>
            {tx(
              '当前筛选条件下没有匹配的远程仓库。',
              'No remote repositories match the current filter.',
            )}
          </span>
          {(activeTab !== 'all' || search.trim() !== '') && (
            <Button
              variant="secondary"
              size="xs"
              onClick={() => {
                setSelectedTab('all');
                setSearch('');
              }}
            >
              {tx(`查看全部 (${counts.all})`, `Show all (${counts.all})`)}
            </Button>
          )}
        </div>
      ) : (
        <div className="wf-remote-repos__grid">
          {visibleRepos.map((repo) => {
            const stars = Math.max(0, repo.stargazers_count ?? 0);
            const starTier = getStarTier(stars);
            const issuesCount = Math.max(0, repo.open_issues_count ?? 0);
            const forksCount = Math.max(0, repo.forks_count ?? 0);
            const isRecent = isRecentlyActive(repo.pushed_at, RECENT_DAYS_WINDOW);
            const isExpanded = expandedRepo === repo.full_name;
            const isPinning = pinningSlug === repo.full_name;
            const isCopied = copiedSlug === repo.full_name;
            const langColor = repo.language ? LANG_COLORS[repo.language] ?? '#94A3B8' : null;
            const cloneCmd = `git clone https://github.com/${repo.full_name}.git`;

            return (
              <article
                key={repo.full_name}
                data-testid={`remote-repo-card-${repo.name}`}
                data-star-tier={starTier > 0 ? String(starTier) : undefined}
                className="wf-remote-repos__card"
              >
                <div className="space-y-2">
                  <button
                    type="button"
                    aria-expanded={isExpanded}
                    className="wf-remote-repos__trigger"
                    onClick={() =>
                      setExpandedRepo((prev) =>
                        prev === repo.full_name ? null : repo.full_name,
                      )
                    }
                  >
                    <div className="wf-remote-repos__card-top">
                      <div className="wf-remote-repos__name-wrap">
                        <span className="wf-remote-repos__repo-name" title={repo.full_name}>
                          {repo.name}
                        </span>
                        {repo.private && (
                          <span className="wf-remote-repos__private-pill">
                            <Lock size={10} />
                            <span>{tx('私有', 'Private')}</span>
                          </span>
                        )}
                      </div>
                      <div className="wf-remote-repos__badges">
                        {starTier > 0 && (
                          <span className={`wf-star-badge wf-star-badge--tier${starTier}`}>
                            <Star className="h-2.5 w-2.5 fill-current shrink-0" />
                            <span>{stars.toLocaleString()}</span>
                          </span>
                        )}
                        <ChevronDown
                          size={14}
                          data-expanded={isExpanded}
                          className="wf-remote-repos__chevron"
                        />
                      </div>
                    </div>

                    {repo.description && (
                      <p className="wf-remote-repos__desc">{repo.description}</p>
                    )}
                  </button>

                  <div className="wf-remote-repos__meta">
                    {repo.language && langColor && (
                      <span className="wf-remote-repos__meta-item">
                        <span
                          className="wf-remote-repos__lang-dot"
                          style={{ backgroundColor: langColor }}
                          aria-hidden="true"
                        />
                        <span>{repo.language}</span>
                      </span>
                    )}
                    <span className="wf-remote-repos__meta-item" title={formatExactDateTime(repo.pushed_at)}>
                      {isRecent && (
                        <span className="wf-remote-repos__fresh-dot" aria-hidden="true" />
                      )}
                      <span>{formatPushAge(repo.pushed_at, lang)}</span>
                    </span>
                    {issuesCount > 0 && (
                      <button
                        type="button"
                        className="wf-remote-repos__issue-pill"
                        onClick={() => void openExternalUrl(`${repo.html_url}/issues`)}
                      >
                        <CircleAlert size={11} />
                        <span>{issuesCount} {tx('Issues', 'Issues')}</span>
                      </button>
                    )}
                  </div>

                  {isExpanded && (
                    <div className="wf-remote-repos__details">
                      <p className="wf-remote-repos__details-desc">
                        {repo.description?.trim()
                          ? repo.description
                          : tx('暂无仓库简介', 'No repository description')}
                      </p>
                      <div className="wf-remote-repos__details-grid">
                        <span className="wf-remote-repos__meta-item">
                          <GitBranch size={12} />
                          <span>{repo.default_branch || 'main'}</span>
                        </span>
                        <span className="wf-remote-repos__meta-item">
                          <GitFork size={12} />
                          <span>{forksCount.toLocaleString()}</span>
                        </span>
                        <span className="wf-remote-repos__meta-item">
                          <span>
                            {tx('最近推送：', 'Last push: ')}
                            {formatExactDateTime(repo.pushed_at)}
                          </span>
                        </span>
                      </div>
                      <div className="wf-remote-repos__clone-box">{cloneCmd}</div>
                    </div>
                  )}
                </div>

                <div className="wf-remote-repos__actions">
                  <Button
                    data-testid={`remote-repo-pin-${repo.name}`}
                    variant="primary"
                    size="xs"
                    loading={isPinning}
                    disabled={pinningSlug !== null && !isPinning}
                    leadingIcon={<Pin size={12} />}
                    onClick={() => void handlePinRepo(repo)}
                  >
                    {tx('置入协作图', 'Pin to map')}
                  </Button>
                  <Button
                    data-testid={`remote-repo-copy-${repo.name}`}
                    variant="secondary"
                    size="xs"
                    leadingIcon={isCopied ? <Check size={12} /> : <Copy size={12} />}
                    onClick={() => void handleCopyClone(repo)}
                  >
                    {isCopied ? tx('已复制', 'Copied') : tx('复制 Clone', 'Clone')}
                  </Button>
                  <Button
                    variant="ghost"
                    size="xs"
                    leadingIcon={<ExternalLink size={12} />}
                    onClick={() => void openExternalUrl(repo.html_url)}
                  >
                    GitHub
                  </Button>
                  {issuesCount > 0 && (
                    <Button
                      variant="ghost"
                      size="xs"
                      onClick={() => void openExternalUrl(`${repo.html_url}/issues`)}
                    >
                      Issues ({issuesCount})
                    </Button>
                  )}
                </div>
              </article>
            );
          })}
        </div>
      )}
    </section>
  );
}
