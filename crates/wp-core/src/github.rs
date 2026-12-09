use std::collections::{HashMap, HashSet};
use std::path::Path;

use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};

use crate::dto::common::ProjectStatus;
use crate::dto::github::{
    GitHubAccountStatusDto, GitHubAutoMatchItemDto, GitHubAutoMatchResponse, GitHubRepoItemDto,
    GitHubRepoSnapshotDto, ImportGitHubRepoErrorDto, ImportGitHubReposRequest,
    ImportGitHubReposResponse,
};
use crate::dto::projects::CreateProjectRequest;
use crate::error::{WpError, WpResult};
use crate::git::configure_background_command;
use crate::projects::{create_project, get_project_by_id, list_projects};

pub fn validate_github_repo_slug(raw: &str) -> WpResult<String> {
    let trimmed = raw.trim().trim_end_matches(".git").trim_matches('/');
    let mut parts = trimmed.split('/');
    let Some(owner) = parts.next() else {
        return Err(WpError::Validation(
            "github_repo must be formatted as owner/repo".to_string(),
        ));
    };
    let Some(repo) = parts.next() else {
        return Err(WpError::Validation(
            "github_repo must be formatted as owner/repo".to_string(),
        ));
    };
    if parts.next().is_some() {
        return Err(WpError::Validation(
            "github_repo must be formatted as owner/repo".to_string(),
        ));
    }
    let valid_part = |p: &str| {
        !p.is_empty()
            && p.len() <= 100
            && !p.contains("..")
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
    };
    if !valid_part(owner) || !valid_part(repo) {
        return Err(WpError::Validation(
            "github_repo contains invalid characters".to_string(),
        ));
    }
    Ok(format!("{owner}/{repo}"))
}

fn mask_token(token: &str) -> Option<String> {
    let t = token.trim();
    if t.is_empty() {
        return None;
    }
    let chars: Vec<char> = t.chars().collect();
    if chars.len() <= 8 {
        return Some("••••••••".to_string());
    }
    let prefix: String = chars.iter().take(4).collect();
    let suffix: String = chars.iter().skip(chars.len() - 4).collect();
    Some(format!("{prefix}••••{suffix}"))
}

pub fn get_github_account_status(conn: &Connection) -> WpResult<GitHubAccountStatusDto> {
    let row: Option<(String, Option<String>, String, Option<String>)> = conn
        .query_row(
            "SELECT token, username, repos_json, repos_fetched_at
             FROM github_account WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;

    let Some((token, username, repos_json, repos_fetched_at)) = row else {
        return Ok(GitHubAccountStatusDto {
            connected: false,
            username: None,
            token_masked: None,
            cached_repos_count: 0,
            repos_fetched_at: None,
        });
    };

    let connected = !token.trim().is_empty();
    let repos: Vec<GitHubRepoItemDto> = serde_json::from_str(&repos_json).unwrap_or_default();
    Ok(GitHubAccountStatusDto {
        connected,
        username: if connected { username } else { None },
        token_masked: if connected { mask_token(&token) } else { None },
        cached_repos_count: repos.len(),
        repos_fetched_at,
    })
}

pub fn get_github_token_internal(conn: &Connection) -> WpResult<Option<String>> {
    let token: Option<String> = conn
        .query_row("SELECT token FROM github_account WHERE id = 1", [], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(token
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty()))
}

pub fn save_github_account(
    conn: &Connection,
    token: &str,
    username: &str,
) -> WpResult<GitHubAccountStatusDto> {
    let clean_token = token.trim();
    if clean_token.is_empty() {
        return Err(WpError::Validation(
            "GitHub token cannot be empty".to_string(),
        ));
    }
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO github_account (id, token, username, repos_json, repos_fetched_at, updated_at)
         VALUES (1, ?1, ?2, '[]', NULL, ?3)
         ON CONFLICT(id) DO UPDATE SET
           token = excluded.token,
           username = excluded.username,
           updated_at = excluded.updated_at",
        params![clean_token, username.trim(), now],
    )?;
    get_github_account_status(conn)
}

pub fn clear_github_account(conn: &Connection) -> WpResult<GitHubAccountStatusDto> {
    conn.execute("DELETE FROM github_account WHERE id = 1", [])?;
    get_github_account_status(conn)
}

pub fn save_github_repos_catalog(
    conn: &Connection,
    repos: &[GitHubRepoItemDto],
) -> WpResult<GitHubAccountStatusDto> {
    let now = Utc::now().to_rfc3339();
    let json = serde_json::to_string(repos)?;
    let updated = conn.execute(
        "UPDATE github_account SET repos_json = ?1, repos_fetched_at = ?2, updated_at = ?2 WHERE id = 1",
        params![json, now],
    )?;
    if updated == 0 {
        conn.execute(
            "INSERT INTO github_account (id, token, username, repos_json, repos_fetched_at, updated_at)
             VALUES (1, '', NULL, ?1, ?2, ?2)",
            params![json, now],
        )?;
    }
    get_github_account_status(conn)
}

pub fn list_cached_github_repos(conn: &Connection) -> WpResult<Vec<GitHubRepoItemDto>> {
    let json: Option<String> = conn
        .query_row(
            "SELECT repos_json FROM github_account WHERE id = 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(json
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default())
}

pub fn save_github_repo_snapshot(
    conn: &Connection,
    snapshot: &GitHubRepoSnapshotDto,
) -> WpResult<()> {
    let key = snapshot.repo.full_name.trim().to_ascii_lowercase();
    let json = serde_json::to_string(snapshot)?;
    conn.execute(
        "INSERT INTO github_repo_cache (repo_full_name, snapshot_json, fetched_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(repo_full_name) DO UPDATE SET
           snapshot_json = excluded.snapshot_json,
           fetched_at = excluded.fetched_at",
        params![key, json, snapshot.fetched_at],
    )?;
    let _ = crate::verifications::ingest_github_ci_runs_for_repo(
        conn,
        &snapshot.repo.full_name,
        &snapshot.ci_runs,
    );
    Ok(())
}

pub fn get_cached_github_repo_snapshot(
    conn: &Connection,
    owner_repo: &str,
) -> WpResult<Option<GitHubRepoSnapshotDto>> {
    let key = owner_repo.trim().to_ascii_lowercase();
    if key.is_empty() {
        return Ok(None);
    }
    let json: Option<String> = conn
        .query_row(
            "SELECT snapshot_json FROM github_repo_cache WHERE repo_full_name = ?1",
            [&key],
            |r| r.get(0),
        )
        .optional()?;
    Ok(json.and_then(|s| serde_json::from_str(&s).ok()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedGitHubProjectSyncTarget {
    pub project_id: String,
    pub slug: String,
    pub status: ProjectStatus,
    pub github_repo: String,
    pub cached_fetched_at: Option<String>,
}

pub fn list_linked_github_project_sync_targets(
    conn: &Connection,
) -> WpResult<Vec<LinkedGitHubProjectSyncTarget>> {
    let mut stmt = conn.prepare(
        "SELECT p.id, p.slug, p.status, p.github_repo, c.fetched_at
         FROM projects p
         LEFT JOIN github_repo_cache c
           ON c.repo_full_name = lower(trim(p.github_repo))
         WHERE p.github_repo IS NOT NULL AND trim(p.github_repo) != ''
         ORDER BY p.updated_at DESC",
    )?;
    let rows = stmt.query_map([], |row| {
        let status_str: String = row.get(2)?;
        let raw_repo: String = row.get(3)?;
        Ok(LinkedGitHubProjectSyncTarget {
            project_id: row.get(0)?,
            slug: row.get(1)?,
            status: ProjectStatus::from_db_str(&status_str).unwrap_or(ProjectStatus::InProgress),
            github_repo: raw_repo.trim().to_string(),
            cached_fetched_at: row.get(4)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn normalize_match_key(raw: &str) -> String {
    let mut s = raw.trim().to_ascii_lowercase();
    for suffix in ["-main", "-master", "_main", "_master"] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            if !stripped.is_empty() {
                s = stripped.to_string();
                break;
            }
        }
    }
    s.chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

pub(crate) fn inspect_local_github_origin(local_path: &str) -> Option<String> {
    let dir = Path::new(local_path.trim());
    if !dir.is_dir() {
        return None;
    }
    let mut cmd = std::process::Command::new("git");
    configure_background_command(&mut cmd);
    cmd.arg("-C")
        .arg(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["remote", "get-url", "origin"]);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let url = String::from_utf8_lossy(&out.stdout);
    crate::progress::parse_github_owner_repo(&url)
}

pub fn auto_match_projects_to_github(
    conn: &Connection,
    stale_threshold_days: u32,
    repos: &[GitHubRepoItemDto],
) -> WpResult<GitHubAutoMatchResponse> {
    let projects = list_projects(conn, stale_threshold_days, Default::default())?;

    let mut by_full_lower: HashMap<String, &GitHubRepoItemDto> = HashMap::new();
    let mut by_exact_name: HashMap<String, Vec<&GitHubRepoItemDto>> = HashMap::new();
    let mut by_norm_key: HashMap<String, Vec<&GitHubRepoItemDto>> = HashMap::new();

    for r in repos {
        by_full_lower.insert(r.full_name.to_ascii_lowercase(), r);
        by_exact_name
            .entry(r.name.to_ascii_lowercase())
            .or_default()
            .push(r);
        let nk = normalize_match_key(&r.name);
        if !nk.is_empty() {
            by_norm_key.entry(nk).or_default().push(r);
        }
    }

    let mut used_repos: HashSet<String> = HashSet::new();
    let mut already_linked = 0usize;
    for p in &projects {
        if p.status == ProjectStatus::Archived {
            continue;
        }
        if let Some(ref bound) = p.github_repo {
            already_linked += 1;
            used_repos.insert(bound.to_ascii_lowercase());
        }
    }

    let pick_unique =
        |cands: Option<&Vec<&GitHubRepoItemDto>>, used: &HashSet<String>| -> Option<String> {
            let list = cands?;
            let available: Vec<&&GitHubRepoItemDto> = list
                .iter()
                .filter(|r| !used.contains(&r.full_name.to_ascii_lowercase()))
                .collect();
            if available.len() == 1 {
                Some(available[0].full_name.clone())
            } else {
                None
            }
        };

    let now = Utc::now().to_rfc3339();
    let mut matched = Vec::new();
    let mut unmatched = 0usize;

    for p in &projects {
        if p.status == ProjectStatus::Archived || p.github_repo.is_some() {
            continue;
        }

        let mut candidate: Option<(String, &'static str)> = None;

        // 1. Local .git origin remote match
        if let Some(ref lp) = p.local_path {
            if let Some(remote_slug) = inspect_local_github_origin(lp) {
                if let Some(repo) = by_full_lower.get(&remote_slug.to_ascii_lowercase()) {
                    candidate = Some((repo.full_name.clone(), "git_remote"));
                } else {
                    candidate = Some((remote_slug, "git_remote"));
                }
            }
        }

        // 2. Case-insensitive exact repo name match
        if candidate.is_none() {
            if let Some(full) =
                pick_unique(by_exact_name.get(&p.name.to_ascii_lowercase()), &used_repos)
            {
                candidate = Some((full, "exact_name"));
            }
        }

        // 3. Normalized project name (strips -main/-master, spaces, hyphens, underscores)
        if candidate.is_none() {
            let nk = normalize_match_key(&p.name);
            if !nk.is_empty() {
                if let Some(full) = pick_unique(by_norm_key.get(&nk), &used_repos) {
                    candidate = Some((full, "normalized_name"));
                }
            }
        }

        if let Some((repo_full, reason)) = candidate {
            used_repos.insert(repo_full.to_ascii_lowercase());
            conn.execute(
                "UPDATE projects SET github_repo = ?1, updated_at = ?2 WHERE id = ?3",
                params![repo_full, now, p.id],
            )?;
            matched.push(GitHubAutoMatchItemDto {
                project_id: p.id.clone(),
                project_name: p.name.clone(),
                github_repo: repo_full,
                reason: reason.to_string(),
            });
        } else {
            unmatched += 1;
        }
    }

    Ok(GitHubAutoMatchResponse {
        matched,
        already_linked,
        unmatched,
        total_repos: repos.len(),
    })
}

pub fn import_github_repos(
    conn: &Connection,
    data_root: &Path,
    stale_threshold_days: u32,
    req: ImportGitHubReposRequest,
) -> WpResult<ImportGitHubReposResponse> {
    if req.items.is_empty() {
        return Ok(ImportGitHubReposResponse {
            imported: Vec::new(),
            skipped: Vec::new(),
            errors: Vec::new(),
        });
    }

    let cached_repos = list_cached_github_repos(conn)?;
    let cached_by_lower: HashMap<String, GitHubRepoItemDto> = cached_repos
        .into_iter()
        .map(|r| (r.full_name.trim().to_ascii_lowercase(), r))
        .collect();

    let existing_projects = list_projects(conn, stale_threshold_days, Default::default())?;
    let mut tracked_repos_lower: HashSet<String> = HashSet::new();
    for p in &existing_projects {
        if p.status == ProjectStatus::Archived {
            continue;
        }
        if let Some(ref gh) = p.github_repo {
            tracked_repos_lower.insert(gh.trim().to_ascii_lowercase());
        }
    }

    let mut imported = Vec::new();
    let mut skipped = Vec::new();
    let mut errors = Vec::new();
    let mut seen_req: HashSet<String> = HashSet::new();
    let now = Utc::now().to_rfc3339();

    for item in req.items {
        let slug = match validate_github_repo_slug(&item.full_name) {
            Ok(s) => s,
            Err(err) => {
                errors.push(ImportGitHubRepoErrorDto {
                    full_name: item.full_name,
                    message: err.to_string(),
                });
                continue;
            }
        };
        let key = slug.to_ascii_lowercase();
        if !seen_req.insert(key.clone()) || tracked_repos_lower.contains(&key) {
            skipped.push(slug);
            continue;
        }

        let cached = cached_by_lower.get(&key);
        let canonical_full_name = cached
            .map(|r| r.full_name.clone())
            .unwrap_or_else(|| slug.clone());
        let repo_short_name = canonical_full_name
            .split('/')
            .nth(1)
            .unwrap_or(&canonical_full_name)
            .to_string();

        let project_name = item
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| cached.map(|r| r.name.clone()))
            .unwrap_or(repo_short_name);

        let description = item
            .description
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| {
                cached
                    .and_then(|r| r.description.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
            });

        let status = item.status.unwrap_or(ProjectStatus::Incubating);
        let create_req = CreateProjectRequest {
            name: project_name,
            slug: None,
            description,
            status: Some(status),
            next_action: None,
            local_path: None,
            quick_commands: Vec::new(),
        };

        match create_project(conn, data_root, stale_threshold_days, create_req) {
            Ok(created) => {
                let valid_pushed_at = cached
                    .and_then(|r| r.pushed_at.as_deref())
                    .map(str::trim)
                    .filter(|ts| DateTime::parse_from_rfc3339(ts).is_ok());

                conn.execute(
                    "UPDATE projects
                     SET github_repo = ?1,
                         last_activity_at = COALESCE(?2, last_activity_at),
                         updated_at = ?3
                     WHERE id = ?4",
                    params![canonical_full_name, valid_pushed_at, now, created.id],
                )?;
                let _ = conn.execute(
                    "UPDATE project_status_events
                     SET note = 'Imported from GitHub'
                     WHERE project_id = ?1 AND from_status IS NULL",
                    params![created.id],
                );

                tracked_repos_lower.insert(key);
                let enriched =
                    get_project_by_id(conn, stale_threshold_days, &created.id).unwrap_or(created);
                imported.push(enriched);
            }
            Err(err) => {
                errors.push(ImportGitHubRepoErrorDto {
                    full_name: canonical_full_name,
                    message: err.to_string(),
                });
            }
        }
    }

    Ok(ImportGitHubReposResponse {
        imported,
        skipped,
        errors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_connection;
    use crate::dto::projects::CreateProjectRequest;
    use crate::projects::create_project;
    use tempfile::TempDir;

    fn sample_repo(full_name: &str) -> GitHubRepoItemDto {
        let (owner, name) = full_name.split_once('/').unwrap();
        GitHubRepoItemDto {
            full_name: full_name.to_string(),
            name: name.to_string(),
            owner: owner.to_string(),
            html_url: format!("https://github.com/{full_name}"),
            description: None,
            default_branch: "main".to_string(),
            private: false,
            stargazers_count: 10,
            forks_count: 2,
            open_issues_count: 3,
            language: Some("Rust".to_string()),
            pushed_at: None,
        }
    }

    #[test]
    fn normalize_match_key_handles_spaces_hyphens_and_main_suffix() {
        assert_eq!(
            normalize_match_key("work platform"),
            normalize_match_key("work-platform")
        );
        assert_eq!(
            normalize_match_key("EasyCLIProxyAPI-main"),
            normalize_match_key("EasyCLIProxyAPI")
        );
        assert_eq!(
            normalize_match_key("Arong-Study-IME-main"),
            normalize_match_key("arong_study_ime")
        );
    }

    #[test]
    fn auto_match_links_exact_normalized_and_git_remote_repos() {
        let tmp = TempDir::new().unwrap();
        let data_root = tmp.path().join("data");
        let conn = open_connection(&data_root.join("hub.db")).unwrap();

        let p1 = create_project(
            &conn,
            &data_root,
            7,
            CreateProjectRequest {
                name: "work platform".to_string(),
                slug: None,
                description: None,
                status: Some(ProjectStatus::InProgress),
                next_action: None,
                local_path: None,
                quick_commands: vec![],
            },
        )
        .unwrap();
        let p2 = create_project(
            &conn,
            &data_root,
            7,
            CreateProjectRequest {
                name: "EasyCLIProxyAPI-main".to_string(),
                slug: None,
                description: None,
                status: Some(ProjectStatus::InProgress),
                next_action: None,
                local_path: None,
                quick_commands: vec![],
            },
        )
        .unwrap();
        let _p3 = create_project(
            &conn,
            &data_root,
            7,
            CreateProjectRequest {
                name: "unrelated-note".to_string(),
                slug: None,
                description: None,
                status: Some(ProjectStatus::Incubating),
                next_action: None,
                local_path: None,
                quick_commands: vec![],
            },
        )
        .unwrap();

        let repos = vec![
            sample_repo("alice/work-platform"),
            sample_repo("router-for-me/EasyCLIProxyAPI"),
        ];
        let res = auto_match_projects_to_github(&conn, 7, &repos).unwrap();
        assert_eq!(res.matched.len(), 2);
        assert_eq!(res.unmatched, 1);

        let updated = list_projects(&conn, 7, Default::default()).unwrap();
        let u1 = updated.iter().find(|p| p.id == p1.id).unwrap();
        let u2 = updated.iter().find(|p| p.id == p2.id).unwrap();
        assert_eq!(u1.github_repo.as_deref(), Some("alice/work-platform"));
        assert_eq!(
            u2.github_repo.as_deref(),
            Some("router-for-me/EasyCLIProxyAPI")
        );
    }

    #[test]
    fn import_github_repos_creates_remote_projects_dedupes_and_preserves_pushed_at() {
        use crate::dto::github::ImportGitHubRepoItem;

        let tmp = TempDir::new().unwrap();
        let data_root = tmp.path().join("data");
        let conn = open_connection(&data_root.join("hub.db")).unwrap();

        let mut r1 = sample_repo("daodeqing/cpa-plugin-GFlow");
        r1.stargazers_count = 7;
        r1.description = Some("GFlow plugin".to_string());
        r1.pushed_at = Some("2026-11-07T01:02:52Z".to_string());
        let r2 = sample_repo("daodeqing/codex-keyport");
        save_github_repos_catalog(&conn, &[r1, r2]).unwrap();

        let resp = import_github_repos(
            &conn,
            &data_root,
            7,
            ImportGitHubReposRequest {
                items: vec![
                    ImportGitHubRepoItem {
                        full_name: "daodeqing/cpa-plugin-GFlow".to_string(),
                        name: None,
                        status: None,
                        description: None,
                    },
                    ImportGitHubRepoItem {
                        full_name: "daodeqing/cpa-plugin-GFlow".to_string(),
                        name: None,
                        status: None,
                        description: None,
                    },
                    ImportGitHubRepoItem {
                        full_name: "invalid-slug".to_string(),
                        name: None,
                        status: None,
                        description: None,
                    },
                ],
            },
        )
        .unwrap();

        assert_eq!(resp.imported.len(), 1);
        assert_eq!(resp.skipped.len(), 1);
        assert_eq!(resp.errors.len(), 1);
        let p = &resp.imported[0];
        assert_eq!(p.name, "cpa-plugin-GFlow");
        assert_eq!(p.local_path, None);
        assert_eq!(p.github_repo.as_deref(), Some("daodeqing/cpa-plugin-GFlow"));
        assert_eq!(p.status, ProjectStatus::Incubating);
        assert_eq!(p.description.as_deref(), Some("GFlow plugin"));
        assert_eq!(p.last_activity_at, "2026-11-07T01:02:52Z");

        // Second import skips already tracked repo
        let resp2 = import_github_repos(
            &conn,
            &data_root,
            7,
            ImportGitHubReposRequest {
                items: vec![ImportGitHubRepoItem {
                    full_name: "DAODEQING/cpa-plugin-GFlow".to_string(),
                    name: None,
                    status: None,
                    description: None,
                }],
            },
        )
        .unwrap();
        assert!(resp2.imported.is_empty());
        assert_eq!(resp2.skipped.len(), 1);
    }

    #[test]
    fn list_linked_github_project_sync_targets_returns_linked_with_cache_timestamp() {
        use crate::dto::github::ImportGitHubRepoItem;

        let tmp = TempDir::new().unwrap();
        let data_root = tmp.path().join("data");
        let conn = open_connection(&data_root.join("hub.db")).unwrap();

        let r1 = sample_repo("daodeqing/repo-a");
        let r2 = sample_repo("daodeqing/repo-b");
        save_github_repos_catalog(&conn, &[r1.clone(), r2]).unwrap();

        let imported = import_github_repos(
            &conn,
            &data_root,
            7,
            ImportGitHubReposRequest {
                items: vec![
                    ImportGitHubRepoItem {
                        full_name: "daodeqing/repo-a".to_string(),
                        name: None,
                        status: None,
                        description: None,
                    },
                    ImportGitHubRepoItem {
                        full_name: "daodeqing/repo-b".to_string(),
                        name: None,
                        status: None,
                        description: None,
                    },
                ],
            },
        )
        .unwrap();
        assert_eq!(imported.imported.len(), 2);

        // Unlinked local project should not appear in sync targets
        create_project(
            &conn,
            &data_root,
            7,
            CreateProjectRequest {
                name: "unlinked-local".to_string(),
                slug: None,
                description: None,
                status: None,
                next_action: None,
                local_path: None,
                quick_commands: vec![],
            },
        )
        .unwrap();

        // Seed cached snapshot only for repo-a
        save_github_repo_snapshot(
            &conn,
            &GitHubRepoSnapshotDto {
                repo: r1,
                branches_count: 1,
                prs: vec![],
                open_prs_count: 0,
                merged_prs_count: 0,
                issues: vec![],
                open_issues_count: 0,
                closed_issues_count: 0,
                milestones: vec![],
                ci_runs: vec![],
                releases: vec![],
                fetched_at: "2026-12-09T01:00:00Z".to_string(),
            },
        )
        .unwrap();

        let targets = list_linked_github_project_sync_targets(&conn).unwrap();
        assert_eq!(targets.len(), 2);
        let a = targets
            .iter()
            .find(|t| t.github_repo == "daodeqing/repo-a")
            .unwrap();
        let b = targets
            .iter()
            .find(|t| t.github_repo == "daodeqing/repo-b")
            .unwrap();
        assert_eq!(a.cached_fetched_at.as_deref(), Some("2026-12-09T01:00:00Z"));
        assert_eq!(b.cached_fetched_at, None);
    }
}
