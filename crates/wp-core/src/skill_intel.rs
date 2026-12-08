use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension};

use crate::config::ResolvedClientRoots;
use crate::dto::common::ClientSource;
use crate::dto::intelligence::{
    SimulateSkillTriggerRequest, SimulateSkillTriggerResponse, SkillAuditItemDto,
    SkillAuditOverviewDto, SkillOverlapPairDto, SkillReputationDto, SkillRoutingMode,
    SkillStaticLintDto, SkillTriggerMatchDto, SkillUsageTelemetryDto, SkillUserReviewDto,
    UpsertSkillReviewRequest,
};
use crate::dto::projects::{ListProjectsQuery, ProjectDto};
use crate::error::{WpError, WpResult};
use crate::habits::{load_session_intel_rows, ProjectPathMatcher, SessionIntelRow};
use crate::projects::list_projects_raw;
use crate::skill_routing::{
    collect_routable_skills, load_all_routing_policies, read_routed_skill_audit_meta,
    RoutableSkillCandidate,
};
use crate::skill_workbench::{
    scan_workbench_skills_for_audit, SkillAuditFileMeta, SkillAuditScanResult, PRIMARY_CLIENTS,
};

const ANTIGRAVITY_CAP_BYTES: usize = crate::sync::managed_block::ANTIGRAVITY_MAX_RULE_BYTES;
const STOPWORDS: &[&str] = &[
    "the", "and", "for", "with", "that", "this", "from", "into", "when", "user", "use", "using",
    "any", "all", "are", "not", "can", "will", "should", "must", "need", "help", "make", "work",
    "file", "files", "code", "tool", "tools", "task", "tasks",
];

fn tokenize_keywords(text: &str) -> BTreeSet<String> {
    let stop: HashSet<&str> = STOPWORDS.iter().copied().collect();
    text.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .map(|w| {
            w.trim_matches(|c| c == '-' || c == '_')
                .to_ascii_lowercase()
        })
        .filter(|w| {
            let chars = w.chars().count();
            let len_ok = (w.is_ascii() && chars >= 3) || (!w.is_ascii() && chars >= 2);
            len_ok && !stop.contains(w.as_str())
        })
        .collect()
}

pub fn get_skill_reputation_cache(
    conn: &Connection,
    slug: &str,
) -> WpResult<Option<SkillReputationDto>> {
    let dto = conn
        .query_row(
            "SELECT source_repo, github_stars, github_forks, github_watchers, github_open_issues,
                    github_archived, github_license, github_pushed_at, github_description,
                    github_topics_json, community_issues_json, similar_repos_json,
                    external_reviews_json, fetch_status, fetch_error, fetched_at
             FROM skill_intel_cache WHERE slug = ?1",
            [slug],
            |r| {
                let github_stars: Option<i64> = r.get(1)?;
                let github_forks: Option<i64> = r.get(2)?;
                let github_watchers: Option<i64> = r.get(3)?;
                let github_open_issues: Option<i64> = r.get(4)?;
                let archived_i: i64 = r.get(5)?;
                let topics_json: String = r.get(9)?;
                let issues_json: String = r.get(10)?;
                let similar_json: String = r.get(11)?;
                let reviews_json: String = r.get(12)?;
                Ok(SkillReputationDto {
                    source_repo: r.get(0)?,
                    github_stars: github_stars.and_then(|v| u64::try_from(v).ok()),
                    github_forks: github_forks.and_then(|v| u64::try_from(v).ok()),
                    github_watchers: github_watchers.and_then(|v| u64::try_from(v).ok()),
                    github_open_issues: github_open_issues.and_then(|v| u64::try_from(v).ok()),
                    github_archived: archived_i != 0,
                    github_license: r.get(6)?,
                    github_pushed_at: r.get(7)?,
                    github_description: r.get(8)?,
                    github_topics: serde_json::from_str(&topics_json).unwrap_or_default(),
                    community_issues: serde_json::from_str(&issues_json).unwrap_or_default(),
                    similar_repos: serde_json::from_str(&similar_json).unwrap_or_default(),
                    external_reviews: serde_json::from_str(&reviews_json).unwrap_or_default(),
                    fetch_status: r.get(13)?,
                    fetch_error: r.get(14)?,
                    fetched_at: Some(r.get(15)?),
                })
            },
        )
        .optional()?;
    Ok(dto)
}

pub fn save_skill_reputation_cache(
    conn: &Connection,
    slug: &str,
    rep: &SkillReputationDto,
) -> WpResult<()> {
    let now = rep
        .fetched_at
        .clone()
        .unwrap_or_else(|| Utc::now().to_rfc3339());
    let topics_json = serde_json::to_string(&rep.github_topics)?;
    let issues_json = serde_json::to_string(&rep.community_issues)?;
    let similar_json = serde_json::to_string(&rep.similar_repos)?;
    let reviews_json = serde_json::to_string(&rep.external_reviews)?;

    conn.execute(
        "INSERT INTO skill_intel_cache (
            slug, source_repo, github_stars, github_forks, github_watchers, github_open_issues,
            github_archived, github_license, github_pushed_at, github_description,
            github_topics_json, community_issues_json, similar_repos_json,
            external_reviews_json, fetch_status, fetch_error, fetched_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
         ON CONFLICT(slug) DO UPDATE SET
            source_repo = excluded.source_repo,
            github_stars = excluded.github_stars,
            github_forks = excluded.github_forks,
            github_watchers = excluded.github_watchers,
            github_open_issues = excluded.github_open_issues,
            github_archived = excluded.github_archived,
            github_license = excluded.github_license,
            github_pushed_at = excluded.github_pushed_at,
            github_description = excluded.github_description,
            github_topics_json = excluded.github_topics_json,
            community_issues_json = excluded.community_issues_json,
            similar_repos_json = excluded.similar_repos_json,
            external_reviews_json = excluded.external_reviews_json,
            fetch_status = excluded.fetch_status,
            fetch_error = excluded.fetch_error,
            fetched_at = excluded.fetched_at",
        params![
            slug,
            rep.source_repo,
            rep.github_stars.map(|v| v as i64),
            rep.github_forks.map(|v| v as i64),
            rep.github_watchers.map(|v| v as i64),
            rep.github_open_issues.map(|v| v as i64),
            i64::from(rep.github_archived),
            rep.github_license,
            rep.github_pushed_at,
            rep.github_description,
            topics_json,
            issues_json,
            similar_json,
            reviews_json,
            rep.fetch_status,
            rep.fetch_error,
            now
        ],
    )?;
    Ok(())
}

pub fn get_skill_user_review(conn: &Connection, slug: &str) -> WpResult<SkillUserReviewDto> {
    let found = conn
        .query_row(
            "SELECT rating, verdict, tags_json, notes, custom_repo_url, custom_review_url, updated_at
             FROM skill_user_reviews WHERE slug = ?1",
            [slug],
            |r| {
                let rating_i: Option<i64> = r.get(0)?;
                let tags_json: String = r.get(2)?;
                Ok(SkillUserReviewDto {
                    slug: slug.to_string(),
                    rating: rating_i.and_then(|v| u8::try_from(v).ok()),
                    verdict: r.get(1)?,
                    tags: serde_json::from_str(&tags_json).unwrap_or_default(),
                    notes: r.get(3)?,
                    custom_repo_url: r.get(4)?,
                    custom_review_url: r.get(5)?,
                    updated_at: Some(r.get(6)?),
                })
            },
        )
        .optional()?;

    Ok(found.unwrap_or_else(|| SkillUserReviewDto {
        slug: slug.to_string(),
        rating: None,
        verdict: "unrated".to_string(),
        tags: Vec::new(),
        notes: String::new(),
        custom_repo_url: None,
        custom_review_url: None,
        updated_at: None,
    }))
}

pub fn upsert_skill_user_review(
    conn: &Connection,
    slug: &str,
    req: UpsertSkillReviewRequest,
) -> WpResult<SkillUserReviewDto> {
    let clean_slug = slug.trim().to_ascii_lowercase();
    if clean_slug.is_empty() {
        return Err(WpError::Validation(
            "skill slug cannot be empty".to_string(),
        ));
    }
    if let Some(r) = req.rating {
        if !(1..=5).contains(&r) {
            return Err(WpError::Validation("rating must be 1..=5".to_string()));
        }
    }
    let existing = get_skill_user_review(conn, &clean_slug)?;
    let rating = req.rating.or(existing.rating);
    let verdict = req
        .verdict
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or(existing.verdict);
    let tags = req.tags.unwrap_or(existing.tags);
    let notes = req.notes.unwrap_or(existing.notes).trim().to_string();
    let custom_repo_url = req
        .custom_repo_url
        .or(existing.custom_repo_url)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let custom_review_url = req
        .custom_review_url
        .or(existing.custom_review_url)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let tags_json = serde_json::to_string(&tags)?;
    let now = Utc::now().to_rfc3339();

    conn.execute(
        "INSERT INTO skill_user_reviews
         (slug, rating, verdict, tags_json, notes, custom_repo_url, custom_review_url, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(slug) DO UPDATE SET
           rating = excluded.rating,
           verdict = excluded.verdict,
           tags_json = excluded.tags_json,
           notes = excluded.notes,
           custom_repo_url = excluded.custom_repo_url,
           custom_review_url = excluded.custom_review_url,
           updated_at = excluded.updated_at",
        params![
            clean_slug,
            rating.map(i64::from),
            verdict,
            tags_json,
            notes,
            custom_repo_url,
            custom_review_url,
            now
        ],
    )?;

    get_skill_user_review(conn, &clean_slug)
}

fn load_all_skill_reputation_cache(
    conn: &Connection,
) -> WpResult<HashMap<String, SkillReputationDto>> {
    let mut stmt = conn.prepare(
        "SELECT slug, source_repo, github_stars, github_forks, github_watchers, github_open_issues,
                github_archived, github_license, github_pushed_at, github_description,
                github_topics_json, community_issues_json, similar_repos_json,
                external_reviews_json, fetch_status, fetch_error, fetched_at
         FROM skill_intel_cache",
    )?;
    let rows = stmt.query_map([], |r| {
        let slug: String = r.get(0)?;
        let github_stars: Option<i64> = r.get(2)?;
        let github_forks: Option<i64> = r.get(3)?;
        let github_watchers: Option<i64> = r.get(4)?;
        let github_open_issues: Option<i64> = r.get(5)?;
        let archived_i: i64 = r.get(6)?;
        let topics_json: String = r.get(10)?;
        let issues_json: String = r.get(11)?;
        let similar_json: String = r.get(12)?;
        let reviews_json: String = r.get(13)?;
        Ok((
            slug,
            SkillReputationDto {
                source_repo: r.get(1)?,
                github_stars: github_stars.and_then(|v| u64::try_from(v).ok()),
                github_forks: github_forks.and_then(|v| u64::try_from(v).ok()),
                github_watchers: github_watchers.and_then(|v| u64::try_from(v).ok()),
                github_open_issues: github_open_issues.and_then(|v| u64::try_from(v).ok()),
                github_archived: archived_i != 0,
                github_license: r.get(7)?,
                github_pushed_at: r.get(8)?,
                github_description: r.get(9)?,
                github_topics: serde_json::from_str(&topics_json).unwrap_or_default(),
                community_issues: serde_json::from_str(&issues_json).unwrap_or_default(),
                similar_repos: serde_json::from_str(&similar_json).unwrap_or_default(),
                external_reviews: serde_json::from_str(&reviews_json).unwrap_or_default(),
                fetch_status: r.get(14)?,
                fetch_error: r.get(15)?,
                fetched_at: Some(r.get(16)?),
            },
        ))
    })?;
    let mut map = HashMap::new();
    for item in rows {
        let (slug, dto) = item?;
        map.insert(slug, dto);
    }
    Ok(map)
}

fn load_all_skill_user_reviews(conn: &Connection) -> WpResult<HashMap<String, SkillUserReviewDto>> {
    let mut stmt = conn.prepare(
        "SELECT slug, rating, verdict, tags_json, notes, custom_repo_url, custom_review_url, updated_at
         FROM skill_user_reviews",
    )?;
    let rows = stmt.query_map([], |r| {
        let slug: String = r.get(0)?;
        let rating_i: Option<i64> = r.get(1)?;
        let tags_json: String = r.get(3)?;
        Ok((
            slug.clone(),
            SkillUserReviewDto {
                slug,
                rating: rating_i.and_then(|v| u8::try_from(v).ok()),
                verdict: r.get(2)?,
                tags: serde_json::from_str(&tags_json).unwrap_or_default(),
                notes: r.get(4)?,
                custom_repo_url: r.get(5)?,
                custom_review_url: r.get(6)?,
                updated_at: Some(r.get(7)?),
            },
        ))
    })?;
    let mut map = HashMap::new();
    for item in rows {
        let (slug, dto) = item?;
        map.insert(slug, dto);
    }
    Ok(map)
}

pub fn compute_skill_audit_overview(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
) -> WpResult<SkillAuditOverviewDto> {
    compute_skill_audit_overview_inner(conn, data_root, roots, None, None, None)
}

pub(crate) fn compute_skill_audit_overview_with_cache(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    preloaded_projects: &[ProjectDto],
    preloaded_sessions: &[SessionIntelRow],
    preloaded_scan: Option<&SkillAuditScanResult>,
) -> WpResult<SkillAuditOverviewDto> {
    compute_skill_audit_overview_inner(
        conn,
        data_root,
        roots,
        Some(preloaded_projects),
        Some(preloaded_sessions),
        preloaded_scan,
    )
}

fn compute_skill_audit_overview_inner(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    preloaded_projects: Option<&[ProjectDto]>,
    preloaded_sessions: Option<&[SessionIntelRow]>,
    preloaded_scan: Option<&SkillAuditScanResult>,
) -> WpResult<SkillAuditOverviewDto> {
    let owned_scan;
    let scan: &SkillAuditScanResult = match preloaded_scan {
        Some(s) => s,
        None => {
            owned_scan = scan_workbench_skills_for_audit(data_root, roots);
            &owned_scan
        }
    };
    let owned_projects;
    let projects: &[ProjectDto] = match preloaded_projects {
        Some(p) => p,
        None => {
            owned_projects = list_projects_raw(conn, 7, ListProjectsQuery::default())?;
            &owned_projects
        }
    };
    let mut proj_matcher = ProjectPathMatcher::new(projects);
    let owned_sessions;
    let sessions: &[SessionIntelRow] = match preloaded_sessions {
        Some(s) => s,
        None => {
            owned_sessions = load_session_intel_rows(conn)?;
            &owned_sessions
        }
    };

    let now = Utc::now();
    let today_date = now.date_naive();
    let cutoff_30d = now - Duration::days(30);

    #[derive(Default)]
    struct SkillTelemetryAcc {
        mentions_30d: u32,
        mentions_all: u32,
        last_used: Option<String>,
        projects: BTreeSet<String>,
        clients: BTreeSet<ClientSource>,
        sparkline: [u32; 14],
    }
    let mut telemetry_map: HashMap<String, SkillTelemetryAcc> = HashMap::new();

    for s in sessions {
        if s.skills_used.is_empty() {
            continue;
        }
        let dt_utc = s
            .session_updated_at
            .as_deref()
            .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok())
            .map(|d| d.with_timezone(&Utc));
        let proj_name = proj_matcher
            .match_workspace(s.workspace_path.as_deref())
            .map(|p| p.name.clone());

        for slug in &s.skills_used {
            let acc = telemetry_map.entry(slug.to_ascii_lowercase()).or_default();
            acc.mentions_all += 1;
            acc.clients.insert(s.client);
            if let Some(ref pn) = proj_name {
                acc.projects.insert(pn.clone());
            }
            if let Some(ref ts) = s.session_updated_at {
                if acc.last_used.as_deref().is_none_or(|cur| ts.as_str() > cur) {
                    acc.last_used = Some(ts.clone());
                }
            }
            if let Some(dt) = dt_utc {
                if dt >= cutoff_30d {
                    acc.mentions_30d += 1;
                }
                let days_ago = (today_date - dt.date_naive()).num_days();
                if (0..14).contains(&days_ago) {
                    let idx = 13usize - (days_ago as usize);
                    acc.sparkline[idx] += 1;
                }
            }
        }
    }

    let mut installed_primary_clients: Vec<ClientSource> = Vec::new();
    for cs in PRIMARY_CLIENTS {
        if *scan.client_counts.get(cs.as_str()).unwrap_or(&0) > 0 {
            installed_primary_clients.push(cs);
        }
    }

    let mut reputation_map = load_all_skill_reputation_cache(conn)?;
    let mut review_map = load_all_skill_user_reviews(conn)?;
    let routing_policies = load_all_routing_policies(conn)?;

    let mut combined_metas: Vec<SkillAuditFileMeta> = scan.skills.clone();
    let scanned_slugs: HashSet<String> = scan.skills.iter().map(|s| s.dto.slug.clone()).collect();
    for (slug, pol) in &routing_policies {
        if pol.mode != SkillRoutingMode::Pinned && !scanned_slugs.contains(slug) {
            if let Some((meta, _)) = read_routed_skill_audit_meta(pol) {
                combined_metas.push(meta);
            }
        }
    }

    let mut items: Vec<SkillAuditItemDto> = Vec::with_capacity(combined_metas.len());
    let mut kw_sets: Vec<(String, BTreeSet<String>)> = Vec::with_capacity(combined_metas.len());
    let mut total_desc_tokens = 0u64;
    let mut routed_skills = 0usize;
    let mut disabled_skills = 0usize;
    let mut saved_description_tokens = 0u64;
    let mut drift_count = 0usize;
    let mut core_skills = 0usize;
    let mut unused_skills = 0usize;

    for sk_meta in &combined_metas {
        let sk = &sk_meta.dto;
        let routing_mode = routing_policies
            .get(&sk.slug)
            .map(|p| p.mode)
            .unwrap_or(SkillRoutingMode::Pinned);
        let total_chars = sk_meta.total_chars;
        let frontmatter_valid = sk_meta.frontmatter_valid;
        let desc_chars = sk.description.chars().count();
        let desc_tokens = (sk.description.len() as u64).div_ceil(4);
        let est_tokens = (sk_meta.raw_bytes as u64).div_ceil(4).max(desc_tokens);
        match routing_mode {
            SkillRoutingMode::Pinned => {
                total_desc_tokens = total_desc_tokens.saturating_add(desc_tokens);
            }
            SkillRoutingMode::Routed => {
                routed_skills += 1;
                saved_description_tokens = saved_description_tokens.saturating_add(desc_tokens);
            }
            SkillRoutingMode::Disabled => {
                disabled_skills += 1;
                saved_description_tokens = saved_description_tokens.saturating_add(desc_tokens);
            }
        }

        let exceeds_antigravity_cap = sk_meta.raw_bytes > ANTIGRAVITY_CAP_BYTES;
        let has_progressive_disclosure = !sk.subfiles.is_empty() || total_chars <= 3_500;

        let is_pinned = routing_mode == SkillRoutingMode::Pinned;
        let missing_clients: Vec<ClientSource> = if sk.readonly || !is_pinned {
            Vec::new()
        } else {
            installed_primary_clients
                .iter()
                .copied()
                .filter(|c| !sk.installed_clients.contains(c))
                .collect()
        };
        let cross_client_drift = is_pinned && !sk.readonly && !missing_clients.is_empty();
        if cross_client_drift {
            drift_count += 1;
        }

        let mut warnings = Vec::new();
        let mut lint_score = 100i32;
        if !frontmatter_valid {
            warnings.push("Invalid or missing SKILL.md YAML frontmatter".to_string());
            lint_score -= 25;
        }
        if desc_chars < 20 {
            warnings.push("Description too short (<20 chars) for reliable triggering".to_string());
            lint_score -= 15;
        } else if desc_chars > 320 {
            warnings.push("Description exceeds 320 chars (high boot token tax)".to_string());
            lint_score -= 10;
        }
        if exceeds_antigravity_cap {
            warnings.push("Exceeds Antigravity 24KB instruction cap".to_string());
            lint_score -= 25;
        }
        if !has_progressive_disclosure {
            warnings.push(
                "Long single-file skill (>3.5K chars); split details into references/".to_string(),
            );
            lint_score -= 10;
        }
        if cross_client_drift {
            warnings.push(format!("Missing on {} client(s)", missing_clients.len()));
            lint_score -= 8;
        }
        let lint = SkillStaticLintDto {
            frontmatter_valid,
            description_chars: desc_chars,
            total_chars,
            estimated_tokens: est_tokens,
            description_tokens: desc_tokens,
            exceeds_antigravity_cap,
            has_progressive_disclosure,
            cross_client_drift,
            missing_clients,
            warnings,
            lint_score: lint_score.clamp(10, 100) as u8,
        };

        let acc = telemetry_map
            .remove(&sk.slug.to_ascii_lowercase())
            .unwrap_or_default();
        let prev7: u32 = acc.sparkline[..7].iter().sum();
        let last7: u32 = acc.sparkline[7..].iter().sum();
        let trend = if acc.mentions_all == 0 && acc.mentions_30d == 0 {
            "unused"
        } else if last7 > prev7 {
            "rising"
        } else if last7 < prev7 {
            "cooling"
        } else {
            "steady"
        };
        let usage_tier = if acc.mentions_30d >= 5 {
            core_skills += 1;
            "core"
        } else if acc.mentions_30d >= 1 {
            "active"
        } else if acc.mentions_all > 0 {
            "dormant"
        } else {
            unused_skills += 1;
            "unused"
        };

        let usage = SkillUsageTelemetryDto {
            mentions_30d: acc.mentions_30d,
            mentions_all_time: acc.mentions_all,
            last_used_at: acc.last_used,
            projects_used: acc.projects.into_iter().collect(),
            clients_used: acc.clients.into_iter().collect(),
            sparkline_14d: acc.sparkline.to_vec(),
            trend: trend.to_string(),
            usage_tier: usage_tier.to_string(),
        };

        let reputation = reputation_map.remove(&sk.slug);
        let user_review = review_map
            .remove(&sk.slug)
            .unwrap_or_else(|| SkillUserReviewDto {
                slug: sk.slug.clone(),
                rating: None,
                verdict: "unrated".to_string(),
                tags: Vec::new(),
                notes: String::new(),
                custom_repo_url: None,
                custom_review_url: None,
                updated_at: None,
            });

        let usage_bonus = (acc.mentions_30d.min(10) * 2) as i32;
        let rep_bonus = reputation
            .as_ref()
            .and_then(|r| r.github_stars)
            .map(|st| {
                if st >= 500 {
                    10
                } else if st >= 50 {
                    5
                } else {
                    2
                }
            })
            .unwrap_or(0);
        let review_bonus = user_review
            .rating
            .map(|r| (i32::from(r) - 3) * 4)
            .unwrap_or(0);
        let composite_score =
            ((i32::from(lint.lint_score) * 70) / 100 + 15 + usage_bonus + rep_bonus + review_bonus)
                .clamp(0, 100) as u8;
        let grade = match composite_score {
            90..=100 => "S",
            80..=89 => "A",
            65..=79 => "B",
            50..=64 => "C",
            _ => "D",
        }
        .to_string();

        let kw = tokenize_keywords(&format!("{} {}", sk.name, sk.description));
        kw_sets.push((sk.slug.clone(), kw));

        items.push(SkillAuditItemDto {
            slug: sk.slug.clone(),
            name: sk.name.clone(),
            description: sk.description.clone(),
            installed_clients: sk.installed_clients.clone(),
            readonly: sk.readonly,
            source_url: sk.source_url.clone(),
            source_repo: sk.source_repo.clone(),
            routing_mode: routing_mode.as_str().to_string(),
            grade,
            composite_score,
            lint,
            usage,
            reputation,
            user_review,
        });
    }

    let mut overlap_pairs = Vec::new();
    for i in 0..kw_sets.len() {
        for j in (i + 1)..kw_sets.len() {
            let (ref slug_a, ref set_a) = kw_sets[i];
            let (ref slug_b, ref set_b) = kw_sets[j];
            if set_a.is_empty() || set_b.is_empty() {
                continue;
            }
            let shared: Vec<String> = set_a.intersection(set_b).cloned().collect();
            if shared.len() < 2 {
                continue;
            }
            let union_len = set_a.union(set_b).count();
            let sim = shared.len() as f64 / union_len.max(1) as f64;
            if sim >= 0.25 {
                overlap_pairs.push(SkillOverlapPairDto {
                    skill_a: slug_a.clone(),
                    skill_b: slug_b.clone(),
                    similarity: (sim * 100.0).round() / 100.0,
                    shared_keywords: shared.into_iter().take(6).collect(),
                });
            }
        }
    }
    overlap_pairs.sort_by(|a, b| b.similarity.total_cmp(&a.similarity));
    overlap_pairs.truncate(15);

    Ok(SkillAuditOverviewDto {
        generated_at: now.to_rfc3339(),
        total_skills: items.len(),
        core_skills,
        unused_skills,
        total_description_tokens: total_desc_tokens,
        routed_skills,
        disabled_skills,
        saved_description_tokens,
        drift_count,
        overlap_pairs,
        skills: items,
    })
}

pub fn simulate_skill_trigger(
    conn: &Connection,
    data_root: &Path,
    roots: &ResolvedClientRoots,
    req: SimulateSkillTriggerRequest,
) -> WpResult<SimulateSkillTriggerResponse> {
    let prompt = req.prompt.trim().to_string();
    if prompt.is_empty() {
        return Err(WpError::Validation("prompt cannot be empty".to_string()));
    }
    let candidates = collect_routable_skills(conn, data_root, roots, true)?;
    Ok(rank_skill_candidates_local(
        &prompt,
        &candidates,
        req.client,
    ))
}

pub fn rank_skill_candidates_local(
    prompt: &str,
    candidates: &[RoutableSkillCandidate],
    client_filter: Option<ClientSource>,
) -> SimulateSkillTriggerResponse {
    let prompt = prompt.trim().to_string();
    let prompt_lower = prompt.to_ascii_lowercase();
    let prompt_terms = tokenize_keywords(&prompt);

    let mut matches = Vec::new();
    for sk in candidates {
        let slug_lower = sk.slug.to_ascii_lowercase();
        let name_lower = sk.name.to_ascii_lowercase();
        let desc_terms = tokenize_keywords(&format!("{} {} {}", sk.slug, sk.name, sk.description));
        let mut matched_terms = Vec::new();
        let mut score = 0.0f64;

        if prompt_lower.contains(&slug_lower) {
            score += 0.65;
            matched_terms.push(sk.slug.clone());
        } else if prompt_lower.contains(&name_lower) && name_lower.len() >= 3 {
            score += 0.55;
            matched_terms.push(sk.name.clone());
        }

        for t in &prompt_terms {
            if desc_terms.contains(t) && !matched_terms.contains(t) {
                matched_terms.push(t.clone());
                score += 0.18;
            }
        }
        // Handle spaceless CJK prompts matching skill description terms (ASCII >= 4 or CJK >= 2)
        for dt in &desc_terms {
            let dt_chars = dt.chars().count();
            let sub_ok = (dt.is_ascii() && dt_chars >= 4) || (!dt.is_ascii() && dt_chars >= 2);
            if sub_ok
                && prompt_lower.contains(dt.as_str())
                && !matched_terms.iter().any(|m| m.eq_ignore_ascii_case(dt))
            {
                matched_terms.push(dt.clone());
                score += 0.16;
            }
        }
        // Lightweight substring match for CJK or short keywords
        let desc_lower = sk.description.to_ascii_lowercase();
        for word in prompt_lower.split_whitespace() {
            if word.chars().count() >= 2
                && desc_lower.contains(word)
                && !matched_terms.iter().any(|m| m.eq_ignore_ascii_case(word))
            {
                matched_terms.push(word.to_string());
                score += 0.2;
            }
        }

        if score > 0.0 {
            let clamped = score.min(1.0);
            let confidence = if clamped >= 0.65 {
                "high"
            } else if clamped >= 0.35 {
                "medium"
            } else {
                "low"
            };
            let installed_on_client = client_filter
                .map(|c| sk.installed_clients.contains(&c))
                .unwrap_or(true);
            matches.push(SkillTriggerMatchDto {
                slug: sk.slug.clone(),
                name: sk.name.clone(),
                score: (clamped * 100.0).round() / 100.0,
                confidence: confidence.to_string(),
                matched_terms: matched_terms.into_iter().take(6).collect(),
                installed_on_client,
            });
        }
    }

    matches.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.slug.cmp(&b.slug))
    });
    matches.truncate(8);

    let ambiguity_warning = if matches.len() >= 2
        && matches[0].score >= 0.35
        && (matches[0].score - matches[1].score).abs() <= 0.12
    {
        Some(format!(
            "Close scores between '{}' and '{}'; consider tightening trigger keywords.",
            matches[0].slug, matches[1].slug
        ))
    } else {
        None
    };

    SimulateSkillTriggerResponse {
        prompt,
        matches,
        ambiguity_warning,
        engine: Some("local".to_string()),
        fallback_error: None,
    }
}
