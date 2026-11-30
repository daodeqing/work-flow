use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::config::UsageSourcesConfig;
use crate::dto::usage::{
    CockpitToolsSourceDto, EasyCliProxySourceDto, UsageDailyPointDto, UsageModelBreakdownDto,
    UsageProviderBreakdownDto, UsageQuotaObservationDto, UsageSourcesDto, UsageSummaryDto,
    UsageTotalsDto,
};
use crate::error::WpResult;
use crate::workspace::strip_verbatim_prefix;

#[derive(Debug, Clone, Default)]
struct ModelPrice {
    prompt_per_1m: f64,
    completion_per_1m: f64,
    cache_read_per_1m: f64,
    cache_creation_per_1m: f64,
}

#[derive(Debug, Default)]
struct DailyAgg {
    requests: u64,
    input_tokens: u64,
    output_tokens: u64,
    cache_tokens: u64,
    total_tokens: u64,
}

#[derive(Debug, Default)]
struct ProviderAgg {
    requests: u64,
    total_tokens: u64,
    input_tokens: u64,
    output_tokens: u64,
}

#[derive(Debug, Default)]
struct ModelAgg {
    requests: u64,
    total_tokens: u64,
    input_tokens: u64,
    output_tokens: u64,
    estimated_cost_usd: f64,
}

#[derive(Debug, Default)]
struct UsageAccumulator {
    cpa_available: bool,
    db_events_count: u64,
    agent_usage_available: bool,
    cockpit_available: bool,
    token_cache_entries: u64,
    quota_observations_count: u64,
    totals: UsageTotalsDto,
    daily: HashMap<String, DailyAgg>,
    by_provider: HashMap<String, ProviderAgg>,
    by_model: HashMap<(String, String), ModelAgg>,
    seen_quota_obs: HashMap<QuotaObsKey, Vec<i64>>,
    latest_quotas: HashMap<(String, [u8; 32], String), UsageQuotaObservationDto>,
}

type QuotaObsKey = (String, [u8; 32], String, i64, String);

impl UsageAccumulator {
    #[allow(clippy::too_many_arguments)]
    fn add_usage(
        &mut self,
        day: Option<&str>,
        provider_raw: &str,
        model_raw: &str,
        requests: u64,
        failed: u64,
        canceled: u64,
        input_tokens: u64,
        output_tokens: u64,
        reasoning_tokens: u64,
        cache_read_tokens: u64,
        cache_creation_tokens: u64,
        total_tokens: u64,
        prices: &HashMap<String, ModelPrice>,
    ) {
        let provider = sanitize_non_pii_name(provider_raw, "unknown");
        let model = sanitize_non_pii_name(model_raw, "unknown");

        let cost = estimate_cost_usd(
            &model,
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_creation_tokens,
            prices,
        );

        self.totals.total_requests = self.totals.total_requests.saturating_add(requests);
        self.totals.failed_requests = self.totals.failed_requests.saturating_add(failed);
        self.totals.canceled_requests = self.totals.canceled_requests.saturating_add(canceled);
        self.totals.input_tokens = self.totals.input_tokens.saturating_add(input_tokens);
        self.totals.output_tokens = self.totals.output_tokens.saturating_add(output_tokens);
        self.totals.reasoning_tokens = self
            .totals
            .reasoning_tokens
            .saturating_add(reasoning_tokens);
        self.totals.cache_read_tokens = self
            .totals
            .cache_read_tokens
            .saturating_add(cache_read_tokens);
        self.totals.cache_creation_tokens = self
            .totals
            .cache_creation_tokens
            .saturating_add(cache_creation_tokens);
        self.totals.total_tokens = self.totals.total_tokens.saturating_add(total_tokens);
        self.totals.estimated_cost_usd += cost;

        if let Some(day_key) = extract_day_key(day) {
            let entry = self.daily.entry(day_key).or_default();
            entry.requests = entry.requests.saturating_add(requests);
            entry.input_tokens = entry.input_tokens.saturating_add(input_tokens);
            entry.output_tokens = entry.output_tokens.saturating_add(output_tokens);
            entry.cache_tokens = entry
                .cache_tokens
                .saturating_add(cache_read_tokens.saturating_add(cache_creation_tokens));
            entry.total_tokens = entry.total_tokens.saturating_add(total_tokens);
        }

        let prov = self.by_provider.entry(provider.clone()).or_default();
        prov.requests = prov.requests.saturating_add(requests);
        prov.total_tokens = prov.total_tokens.saturating_add(total_tokens);
        prov.input_tokens = prov.input_tokens.saturating_add(input_tokens);
        prov.output_tokens = prov.output_tokens.saturating_add(output_tokens);

        let mod_entry = self.by_model.entry((model, provider)).or_default();
        mod_entry.requests = mod_entry.requests.saturating_add(requests);
        mod_entry.total_tokens = mod_entry.total_tokens.saturating_add(total_tokens);
        mod_entry.input_tokens = mod_entry.input_tokens.saturating_add(input_tokens);
        mod_entry.output_tokens = mod_entry.output_tokens.saturating_add(output_tokens);
        mod_entry.estimated_cost_usd += cost;
    }

    fn finish(self) -> UsageSummaryDto {
        let mut daily: Vec<UsageDailyPointDto> = self
            .daily
            .into_iter()
            .map(|(day, agg)| UsageDailyPointDto {
                day,
                requests: agg.requests,
                input_tokens: agg.input_tokens,
                output_tokens: agg.output_tokens,
                cache_tokens: agg.cache_tokens,
                total_tokens: agg.total_tokens,
            })
            .collect();
        daily.sort_by(|a, b| a.day.cmp(&b.day));

        let mut by_provider: Vec<UsageProviderBreakdownDto> = self
            .by_provider
            .into_iter()
            .map(|(provider, agg)| UsageProviderBreakdownDto {
                provider,
                requests: agg.requests,
                total_tokens: agg.total_tokens,
                input_tokens: agg.input_tokens,
                output_tokens: agg.output_tokens,
            })
            .collect();
        by_provider.sort_by(|a, b| {
            b.total_tokens
                .cmp(&a.total_tokens)
                .then_with(|| b.requests.cmp(&a.requests))
                .then_with(|| a.provider.cmp(&b.provider))
        });

        let mut by_model: Vec<UsageModelBreakdownDto> = self
            .by_model
            .into_iter()
            .map(|((model, provider), agg)| UsageModelBreakdownDto {
                model,
                provider,
                requests: agg.requests,
                total_tokens: agg.total_tokens,
                input_tokens: agg.input_tokens,
                output_tokens: agg.output_tokens,
                estimated_cost_usd: round_usd(agg.estimated_cost_usd),
            })
            .collect();
        by_model.sort_by(|a, b| {
            b.total_tokens
                .cmp(&a.total_tokens)
                .then_with(|| b.requests.cmp(&a.requests))
                .then_with(|| a.model.cmp(&b.model))
        });

        let mut quotas: Vec<UsageQuotaObservationDto> = self.latest_quotas.into_values().collect();
        quotas.sort_by(|a, b| {
            b.observed_at_ms
                .cmp(&a.observed_at_ms)
                .then_with(|| a.platform.cmp(&b.platform))
                .then_with(|| a.metric.cmp(&b.metric))
                .then_with(|| a.label.cmp(&b.label))
        });

        let mut totals = self.totals;
        totals.estimated_cost_usd = round_usd(totals.estimated_cost_usd);

        UsageSummaryDto {
            sources: UsageSourcesDto {
                easy_cli_proxy: EasyCliProxySourceDto {
                    available: self.cpa_available,
                    db_events_count: self.db_events_count,
                    agent_usage_available: self.agent_usage_available,
                    live_8317_online: false,
                    live_queue_len: None,
                    live_auth_count: None,
                },
                cockpit_tools: CockpitToolsSourceDto {
                    available: self.cockpit_available,
                    token_cache_entries: self.token_cache_entries,
                    quota_observations_count: self.quota_observations_count,
                },
            },
            totals,
            daily,
            by_provider,
            by_model,
            quotas,
        }
    }
}

pub fn collect_static_usage_summary(
    sources: &UsageSourcesConfig,
    window_days: Option<u32>,
) -> WpResult<UsageSummaryDto> {
    let now = Utc::now();
    let (cutoff_ms, cutoff_day) = match window_days {
        Some(days) => {
            let clamped = days.clamp(1, 3650);
            let cutoff_dt = now - chrono::Duration::days(i64::from(clamped));
            (
                Some(cutoff_dt.timestamp_millis()),
                Some(cutoff_dt.format("%Y-%m-%d").to_string()),
            )
        }
        None => (None, None),
    };

    let mut acc = UsageAccumulator::default();
    let mut prices: HashMap<String, ModelPrice> = HashMap::new();
    let mut seen_db_paths: HashSet<String> = HashSet::new();

    for cpa_dir in &sources.cpa_data_dirs {
        let usage_db = cpa_dir.join("usage-records").join("usage.db");
        if mark_unseen_path(&usage_db, &mut seen_db_paths)
            && read_cpa_usage_db(&usage_db, cutoff_ms, &mut acc, &mut prices)
        {
            acc.cpa_available = true;
        }
    }

    for cpa_dir in &sources.cpa_data_dirs {
        let agent_db = cpa_dir.join("agent-usage").join("agent_usage.db");
        if mark_unseen_path(&agent_db, &mut seen_db_paths)
            && read_cpa_agent_usage_db(&agent_db, cutoff_day.as_deref(), &mut acc, &prices)
        {
            acc.cpa_available = true;
            acc.agent_usage_available = true;
        }
    }

    let mut seen_scan_hashes: HashSet<[u8; 32]> = HashSet::new();
    let mut seen_conv_ids: HashSet<String> = HashSet::new();

    for ct_dir in &sources.cockpit_tools_dirs {
        let scan_dir = ct_dir.join("antigravity_token_usage");
        if scan_dir.is_dir() {
            read_cockpit_scan_caches(
                &scan_dir,
                cutoff_ms,
                &mut seen_scan_hashes,
                &mut seen_conv_ids,
                &mut acc,
                &prices,
            );
        }

        let quota_db = ct_dir.join("platform-quota-history-v1.sqlite");
        if mark_unseen_path(&quota_db, &mut seen_db_paths) {
            read_cockpit_quota_db(&quota_db, &mut acc);
        }
    }

    Ok(acc.finish())
}

pub fn read_cpa_management_key(cpa_dirs: &[PathBuf]) -> Option<String> {
    for dir in cpa_dirs {
        let cfg_path = dir.join("config.toml");
        let Ok(raw) = std::fs::read_to_string(&cfg_path) else {
            continue;
        };
        let Ok(val) = toml::from_str::<toml::Value>(&raw) else {
            continue;
        };
        if let Some(table) = val.as_table() {
            for key_name in ["management-secret-key", "management_secret_key"] {
                if let Some(secret) = table
                    .get(key_name)
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    return Some(secret.to_string());
                }
            }
        }
    }
    None
}

fn mark_unseen_path(path: &Path, seen: &mut HashSet<String>) -> bool {
    if !path.is_file() {
        return false;
    }
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let key = strip_verbatim_prefix(&canon).to_ascii_lowercase();
    seen.insert(key)
}

/// Sidecar-safe SQLite read-only opener:
/// - When no `-wal` (>0 bytes) or `-shm` sidecar exists, opens directly via `?mode=ro&immutable=1`
///   so SQLite creates ZERO `-wal`/`-shm` sidecars in external directories.
/// - When an active WAL sidecar exists, opens via `SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_NO_MUTEX`
///   with `busy_timeout(250ms)` + `PRAGMA query_only = ON` so uncheckpointed WAL rows are read
///   without mutating the database, falling back to `?mode=ro&immutable=1` on error.
pub(crate) fn open_external_sqlite_readonly(db_path: &Path) -> Option<Connection> {
    let meta = std::fs::metadata(db_path).ok()?;
    if !meta.is_file() || meta.len() == 0 {
        return None;
    }

    let wal_path = PathBuf::from(format!("{}-wal", db_path.display()));
    let shm_path = PathBuf::from(format!("{}-shm", db_path.display()));
    let has_active_wal = shm_path.exists()
        || wal_path
            .metadata()
            .map(|m| m.is_file() && m.len() > 0)
            .unwrap_or(false);

    if has_active_wal {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        if let Ok(conn) = Connection::open_with_flags(db_path, flags) {
            let _ = conn.busy_timeout(Duration::from_millis(250));
            let _ = conn.execute_batch(
                "PRAGMA query_only = ON; PRAGMA mmap_size = 0; PRAGMA cache_size = -4096; PRAGMA temp_store = FILE;",
            );
            if probe_sqlite_readable(&conn) {
                return Some(conn);
            }
        }
    }

    let uri = sqlite_immutable_uri(db_path);
    let conn = Connection::open_with_flags(
        uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    let _ = conn.execute_batch(
        "PRAGMA query_only = ON; PRAGMA mmap_size = 0; PRAGMA cache_size = -4096; PRAGMA temp_store = FILE;",
    );
    if probe_sqlite_readable(&conn) {
        Some(conn)
    } else {
        None
    }
}

fn probe_sqlite_readable(conn: &Connection) -> bool {
    conn.query_row("SELECT 1 FROM sqlite_master LIMIT 1", [], |_| Ok(()))
        .optional()
        .is_ok()
}

fn sqlite_has_table(conn: &Connection, table_name: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
        [table_name],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

fn sqlite_immutable_uri(db_path: &Path) -> String {
    let canon = std::fs::canonicalize(db_path).unwrap_or_else(|_| db_path.to_path_buf());
    let clean = strip_verbatim_prefix(&canon).replace('\\', "/");
    let escaped = percent_encode_uri_path(&clean);
    if clean.starts_with('/') {
        format!("file:{escaped}?mode=ro&immutable=1")
    } else {
        format!("file:///{escaped}?mode=ro&immutable=1")
    }
}

fn percent_encode_uri_path(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' | b':' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn load_cpa_model_prices(conn: &Connection, prices: &mut HashMap<String, ModelPrice>) {
    if !sqlite_has_table(conn, "model_prices") {
        return;
    }
    if let Ok(mut stmt) = conn.prepare(
        "SELECT
            COALESCE(model, ''),
            COALESCE(prompt_per_1m, 0.0),
            COALESCE(completion_per_1m, 0.0),
            COALESCE(cache_per_1m, 0.0),
            COALESCE(cache_read_per_1m, 0.0),
            COALESCE(cache_creation_per_1m, 0.0),
            COALESCE(cache_read_configured, 0)
         FROM model_prices",
    ) {
        if let Ok(rows) = stmt.query_map([], |row| {
            let model: String = row.get(0)?;
            let prompt: f64 = row.get(1)?;
            let completion: f64 = row.get(2)?;
            let cache_fallback: f64 = row.get(3)?;
            let cache_read: f64 = row.get(4)?;
            let cache_create: f64 = row.get(5)?;
            let cache_read_cfg: i64 = row.get(6)?;
            Ok((
                model,
                ModelPrice {
                    prompt_per_1m: sanitize_rate(prompt),
                    completion_per_1m: sanitize_rate(completion),
                    cache_read_per_1m: if cache_read_cfg != 0 || cache_read > 0.0 {
                        sanitize_rate(cache_read)
                    } else {
                        sanitize_rate(cache_fallback)
                    },
                    cache_creation_per_1m: sanitize_rate(cache_create),
                },
            ))
        }) {
            for row in rows.flatten() {
                let (model, price) = row;
                let trimmed = model.trim();
                if !trimmed.is_empty() {
                    prices.insert(trimmed.to_ascii_lowercase(), price.clone());
                    prices.insert(trimmed.to_string(), price);
                }
            }
        }
    }
}

fn read_cpa_usage_db(
    db_path: &Path,
    cutoff_ms: Option<i64>,
    acc: &mut UsageAccumulator,
    prices: &mut HashMap<String, ModelPrice>,
) -> bool {
    let Some(conn) = open_external_sqlite_readonly(db_path) else {
        return false;
    };

    load_cpa_model_prices(&conn, prices);

    if !sqlite_has_table(&conn, "usage_events") {
        return false;
    }

    // Explicitly select ONLY non-PII aggregate columns. Never query source, auth_index,
    // api_key_*, client_ip, x_forwarded_for, user_agent, event_key, or failure_body.
    let Ok(mut stmt) = conn.prepare(
        "SELECT
            COALESCE(provider, ''),
            COALESCE(model, ''),
            COALESCE(
                NULLIF(date(CASE WHEN timestamp_ms > 0 THEN timestamp_ms / 1000 ELSE NULL END, 'unixepoch'), ''),
                NULLIF(substr(local_hour, 1, 10), ''),
                ''
            ) AS day_str,
            COUNT(*),
            SUM(CASE WHEN COALESCE(failed, 0) != 0 THEN 1 ELSE 0 END),
            SUM(CASE WHEN COALESCE(canceled, 0) != 0 THEN 1 ELSE 0 END),
            SUM(MAX(0, COALESCE(input_tokens, 0))),
            SUM(MAX(0, COALESCE(output_tokens, 0))),
            SUM(MAX(0, COALESCE(reasoning_tokens, 0))),
            SUM(MAX(0, COALESCE(cache_read_tokens, cached_tokens, 0))),
            SUM(MAX(0, COALESCE(cache_creation_tokens, 0))),
            SUM(MAX(0, COALESCE(total_tokens, 0)))
         FROM usage_events
         WHERE (?1 IS NULL OR COALESCE(timestamp_ms, 0) >= ?1)
         GROUP BY 1, 2, 3",
    ) else {
        return false;
    };

    let Ok(rows) = stmt.query_map([cutoff_ms], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, i64>(5)?,
            row.get::<_, i64>(6)?,
            row.get::<_, i64>(7)?,
            row.get::<_, i64>(8)?,
            row.get::<_, i64>(9)?,
            row.get::<_, i64>(10)?,
            row.get::<_, i64>(11)?,
        ))
    }) else {
        return false;
    };

    for item in rows {
        let Ok((
            provider,
            model,
            day,
            req_cnt,
            failed_cnt,
            canceled_cnt,
            in_tok,
            out_tok,
            reas_tok,
            cr_tok,
            cc_tok,
            tot_tok,
        )) = item
        else {
            return false;
        };
        let reqs = non_neg_u64(req_cnt);
        acc.db_events_count = acc.db_events_count.saturating_add(reqs);
        acc.add_usage(
            Some(&day),
            &provider,
            &model,
            reqs,
            non_neg_u64(failed_cnt),
            non_neg_u64(canceled_cnt),
            non_neg_u64(in_tok),
            non_neg_u64(out_tok),
            non_neg_u64(reas_tok),
            non_neg_u64(cr_tok),
            non_neg_u64(cc_tok),
            non_neg_u64(tot_tok),
            prices,
        );
    }

    true
}

fn read_cpa_agent_usage_db(
    db_path: &Path,
    cutoff_day: Option<&str>,
    acc: &mut UsageAccumulator,
    prices: &HashMap<String, ModelPrice>,
) -> bool {
    let Some(conn) = open_external_sqlite_readonly(db_path) else {
        return false;
    };
    if !sqlite_has_table(&conn, "agent_usage_daily") {
        return false;
    }

    let Ok(mut stmt) = conn.prepare(
        "SELECT
            COALESCE(day, ''),
            COALESCE(source, ''),
            COALESCE(model, ''),
            SUM(MAX(0, COALESCE(samples, 0))),
            SUM(MAX(0, COALESCE(input_tokens, 0))),
            SUM(MAX(0, COALESCE(output_tokens, 0))),
            SUM(MAX(0, COALESCE(reasoning_tokens, 0))),
            SUM(MAX(0, COALESCE(cache_read_tokens, 0))),
            SUM(MAX(0, COALESCE(cache_creation_tokens, 0))),
            SUM(MAX(0, COALESCE(total_tokens, 0)))
         FROM agent_usage_daily
         WHERE (?1 IS NULL OR day >= ?1)
         GROUP BY 1, 2, 3",
    ) else {
        return false;
    };

    let Ok(rows) = stmt.query_map([cutoff_day], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, i64>(5)?,
            row.get::<_, i64>(6)?,
            row.get::<_, i64>(7)?,
            row.get::<_, i64>(8)?,
            row.get::<_, i64>(9)?,
        ))
    }) else {
        return false;
    };

    for item in rows {
        let Ok((day, source, model, samples, in_tok, out_tok, reas_tok, cr_tok, cc_tok, tot_tok)) =
            item
        else {
            return false;
        };
        acc.add_usage(
            Some(&day),
            &source,
            &model,
            non_neg_u64(samples),
            0,
            0,
            non_neg_u64(in_tok),
            non_neg_u64(out_tok),
            non_neg_u64(reas_tok),
            non_neg_u64(cr_tok),
            non_neg_u64(cc_tok),
            non_neg_u64(tot_tok),
            prices,
        );
    }

    true
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScanCacheV3File {
    schema_version: u32,
    #[serde(default)]
    string_pool: Vec<String>,
    #[serde(default)]
    entries: HashMap<String, ScanCacheV3Entry>,
}

#[derive(Debug, Deserialize)]
struct ScanCacheV3Entry {
    #[serde(default)]
    cat: Option<i64>,
    #[serde(default)]
    g: Vec<Vec<i64>>,
}

fn read_cockpit_scan_caches(
    scan_dir: &Path,
    cutoff_ms: Option<i64>,
    seen_file_hashes: &mut HashSet<[u8; 32]>,
    seen_conv_ids: &mut HashSet<String>,
    acc: &mut UsageAccumulator,
    prices: &HashMap<String, ModelPrice>,
) {
    let Ok(rd) = std::fs::read_dir(scan_dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("scan-cache-v3-") && n.ends_with(".json"))
        })
        .collect();
    files.sort();

    for fpath in files {
        let Ok(bytes) = std::fs::read(&fpath) else {
            continue;
        };
        if bytes.is_empty() {
            continue;
        }
        let hash = sha256_bytes(&bytes);
        if !seen_file_hashes.insert(hash) {
            continue;
        }
        let Ok(parsed) = serde_json::from_slice::<ScanCacheV3File>(&bytes) else {
            continue;
        };
        if parsed.schema_version != 3 {
            continue;
        }

        acc.cockpit_available = true;

        let mut conv_ids: Vec<String> = parsed.entries.keys().cloned().collect();
        conv_ids.sort();

        for conv_id in conv_ids {
            if !seen_conv_ids.insert(conv_id.clone()) {
                continue;
            }
            let Some(entry) = parsed.entries.get(&conv_id) else {
                continue;
            };
            acc.token_cache_entries = acc.token_cache_entries.saturating_add(1);

            for g in &entry.g {
                if g.len() < 12 {
                    continue;
                }
                let ts_ms = if g[0] > 0 {
                    g[0]
                } else {
                    entry.cat.unwrap_or(0)
                };
                if let Some(c) = cutoff_ms {
                    if ts_ms > 0 && ts_ms < c {
                        continue;
                    }
                }

                let model = resolve_pool_string(&parsed.string_pool, g[3])
                    .or_else(|| resolve_pool_string(&parsed.string_pool, g[2]))
                    .or_else(|| resolve_pool_string(&parsed.string_pool, g[1]))
                    .unwrap_or("unknown");
                let provider =
                    resolve_pool_string(&parsed.string_pool, g[4]).unwrap_or("antigravity");

                let raw_in = non_neg_u64(g[7]);
                let raw_out = non_neg_u64(g[8]);
                let est_in = non_neg_u64(g.get(12).copied().unwrap_or(0));
                let est_out = non_neg_u64(g.get(13).copied().unwrap_or(0));
                let (input_tokens, output_tokens) = if raw_in == 0 && raw_out == 0 {
                    (est_in, est_out)
                } else {
                    (raw_in, raw_out)
                };
                let reasoning_tokens = non_neg_u64(g[9]);
                let cache_read_tokens = non_neg_u64(g[10]);
                let cache_creation_tokens = non_neg_u64(g[11]);
                let total_tokens = input_tokens
                    .saturating_add(output_tokens)
                    .saturating_add(reasoning_tokens)
                    .saturating_add(cache_read_tokens)
                    .saturating_add(cache_creation_tokens);

                let turns = non_neg_u64(g[5]).saturating_add(non_neg_u64(g[6]));
                let requests = if turns > 0 {
                    turns
                } else if total_tokens > 0 {
                    1
                } else {
                    0
                };

                let day_opt = if ts_ms > 0 {
                    DateTime::<Utc>::from_timestamp_millis(ts_ms)
                        .map(|dt| dt.format("%Y-%m-%d").to_string())
                } else {
                    None
                };

                acc.add_usage(
                    day_opt.as_deref(),
                    provider,
                    model,
                    requests,
                    0,
                    0,
                    input_tokens,
                    output_tokens,
                    reasoning_tokens,
                    cache_read_tokens,
                    cache_creation_tokens,
                    total_tokens,
                    prices,
                );
            }
        }
    }
}

fn read_cockpit_quota_db(db_path: &Path, acc: &mut UsageAccumulator) {
    let Some(conn) = open_external_sqlite_readonly(db_path) else {
        return;
    };
    if !sqlite_has_table(&conn, "quota_observations") {
        return;
    }

    // Read account_id ONLY to hash it into an opaque deduplication key in memory; never store or return it.
    let Ok(mut stmt) = conn.prepare(
        "SELECT
            COALESCE(platform, ''),
            COALESCE(account_id, ''),
            COALESCE(account_created_at, 0),
            COALESCE(metric, ''),
            COALESCE(label, ''),
            COALESCE(observed_at, 0),
            COALESCE(remaining, 0),
            reset_at
         FROM quota_observations",
    ) else {
        return;
    };

    let Ok(rows) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, i64>(5)?,
            row.get::<_, i64>(6)?,
            row.get::<_, Option<i64>>(7)?,
        ))
    }) else {
        return;
    };

    for item in rows {
        let Ok((
            platform_raw,
            account_id,
            account_created_at,
            metric_raw,
            label_raw,
            observed_at,
            remaining,
            reset_at,
        )) = item
        else {
            return;
        };

        let platform = sanitize_non_pii_name(&platform_raw, "unknown");
        let metric = sanitize_non_pii_name(&metric_raw, "quota");
        let label = sanitize_non_pii_name(&label_raw, &metric);
        let acct_hash = hash_account_identity(&platform, &account_id, account_created_at);

        let dedup_key = (
            platform.clone(),
            acct_hash,
            metric.clone(),
            remaining,
            label.clone(),
        );
        let timestamps = acc.seen_quota_obs.entry(dedup_key).or_default();
        if timestamps
            .iter()
            .any(|&prev_ts| (observed_at - prev_ts).abs() <= 5_000)
        {
            continue;
        }
        timestamps.push(observed_at);
        acc.cockpit_available = true;
        acc.quota_observations_count = acc.quota_observations_count.saturating_add(1);

        let group_key = (platform.clone(), acct_hash, metric.clone());
        let replace = acc
            .latest_quotas
            .get(&group_key)
            .map(|existing| observed_at >= existing.observed_at_ms)
            .unwrap_or(true);
        if replace {
            acc.latest_quotas.insert(
                group_key,
                UsageQuotaObservationDto {
                    platform,
                    metric,
                    label,
                    remaining,
                    reset_at_ms: reset_at.filter(|&v| v > 0),
                    observed_at_ms: observed_at,
                },
            );
        }
    }
}

fn resolve_pool_string(pool: &[String], raw_idx: i64) -> Option<&str> {
    if raw_idx < 0 {
        return None;
    }
    let idx = usize::try_from(raw_idx).ok()?;
    pool.get(idx)
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn hash_account_identity(platform: &str, account_id: &str, created_at: i64) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(platform.as_bytes());
    hasher.update(b"\x00");
    hasher.update(account_id.as_bytes());
    hasher.update(b"\x00");
    hasher.update(created_at.to_le_bytes());
    hasher.finalize().into()
}

fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize().into()
}

fn extract_day_key(day: Option<&str>) -> Option<String> {
    let trimmed = day?.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 10
        && trimmed.is_char_boundary(10)
        && bytes[..10].iter().enumerate().all(|(i, &b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
    {
        return Some(trimmed[..10].to_string());
    }
    None
}

fn is_secret_token(tok: &str, lower: &str) -> bool {
    if lower.starts_with("ghp_")
        || lower.starts_with("gho_")
        || lower.starts_with("ghu_")
        || lower.starts_with("ghs_")
        || lower.starts_with("ghr_")
        || lower.starts_with("github_pat_")
    {
        return tok.len() >= 10;
    }
    if lower.starts_with("sk-") {
        return lower.starts_with("sk-ant-")
            || lower.starts_with("sk-proj-")
            || lower.starts_with("sk-svcacct-")
            || lower.starts_with("sk-live-")
            || lower.starts_with("sk-test-")
            || lower.starts_with("sk-or-")
            || tok.len() >= 12;
    }
    if lower.starts_with("xoxb-")
        || lower.starts_with("xoxp-")
        || lower.starts_with("xoxa-")
        || lower.starts_with("xoxr-")
        || lower.starts_with("xoxs-")
    {
        return tok.len() >= 10;
    }
    if (tok.starts_with("AKIA") || tok.starts_with("ASIA"))
        && tok.len() >= 16
        && tok[4..].bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return true;
    }
    if tok.starts_with("AIza") && tok.len() >= 20 {
        return true;
    }
    if tok.starts_with("eyJ") && tok.matches('.').count() >= 2 {
        let mut parts = tok.split('.');
        let p0 = parts.next().unwrap_or("");
        let p1 = parts.next().unwrap_or("");
        if p0.len() >= 6
            && p1.len() >= 4
            && p0
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            && p1
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return true;
        }
    }
    false
}

fn sanitize_non_pii_name(raw: &str, fallback: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return fallback.to_string();
    }
    let lower = trimmed.to_ascii_lowercase();
    if trimmed.contains('@')
        || lower.contains("example.invalid")
        || lower.contains("wp-e2e-synthetic")
        || lower.contains("203.0.113.")
        || lower.starts_with("bearer ")
        || lower.contains(" bearer ")
        || lower.contains("-----begin ")
        || lower.contains("private key")
        || lower.contains("api_key=")
        || lower.contains("secret_key=")
        || lower.contains("auth_token=")
        || lower.contains("access_token=")
        || lower.contains("password=")
    {
        return fallback.to_string();
    }
    for tok in trimmed.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '=' | ':' | ';' | ',' | '"' | '\'' | '(' | ')' | '[' | ']' | '{' | '}' | '/'
            )
    }) {
        if tok.is_empty() {
            continue;
        }
        let tok_lower = tok.to_ascii_lowercase();
        if is_secret_token(tok, &tok_lower) {
            return fallback.to_string();
        }
    }
    trimmed.to_string()
}

fn non_neg_u64(val: i64) -> u64 {
    if val <= 0 {
        0
    } else {
        val as u64
    }
}

fn sanitize_rate(val: f64) -> f64 {
    if val.is_finite() && val > 0.0 {
        val
    } else {
        0.0
    }
}

fn round_usd(val: f64) -> f64 {
    if !val.is_finite() || val <= 0.0 {
        0.0
    } else {
        (val * 1_000_000.0).round() / 1_000_000.0
    }
}

fn estimate_cost_usd(
    model: &str,
    input_tokens: u64,
    output_tokens: u64,
    cache_read_tokens: u64,
    cache_creation_tokens: u64,
    prices: &HashMap<String, ModelPrice>,
) -> f64 {
    let Some(pm) = prices
        .get(model)
        .or_else(|| prices.get(&model.to_ascii_lowercase()))
    else {
        return 0.0;
    };
    let raw = (input_tokens as f64 * pm.prompt_per_1m
        + output_tokens as f64 * pm.completion_per_1m
        + cache_read_tokens as f64 * pm.cache_read_per_1m
        + cache_creation_tokens as f64 * pm.cache_creation_per_1m)
        / 1_000_000.0;
    if raw.is_finite() && raw > 0.0 {
        raw
    } else {
        0.0
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct UsageModelRoiAgg {
    pub model: String,
    pub provider: String,
    pub requests: u64,
    pub failed: u64,
    pub avg_latency_ms: u64,
    pub avg_ttft_ms: u64,
    pub input_tokens: u64,
    pub cache_read_tokens: u64,
    pub total_tokens: u64,
    pub estimated_cost_usd: f64,
}

/// Read-only map of Antigravity `conversation_id -> (model -> turn_count, total_tokens)`
/// extracted from Cockpit Tools `antigravity_token_usage/scan-cache-v3-*.json`.
#[allow(dead_code)]
pub(crate) fn collect_antigravity_conv_models(
    sources: &UsageSourcesConfig,
) -> HashMap<String, (BTreeMap<String, u64>, u64)> {
    let mut out: HashMap<String, (BTreeMap<String, u64>, u64)> = HashMap::new();
    let mut seen_hashes: HashSet<[u8; 32]> = HashSet::new();

    for ct_dir in &sources.cockpit_tools_dirs {
        let scan_dir = ct_dir.join("antigravity_token_usage");
        let Ok(rd) = std::fs::read_dir(&scan_dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("scan-cache-v3-") && n.ends_with(".json"))
            })
            .collect();
        files.sort();

        for fpath in files {
            let Ok(bytes) = std::fs::read(&fpath) else {
                continue;
            };
            if bytes.is_empty() || !seen_hashes.insert(sha256_bytes(&bytes)) {
                continue;
            }
            let Ok(parsed) = serde_json::from_slice::<ScanCacheV3File>(&bytes) else {
                continue;
            };
            if parsed.schema_version != 3 {
                continue;
            }
            for (conv_id, entry) in parsed.entries {
                let target = out.entry(conv_id).or_default();
                for g in &entry.g {
                    if g.len() < 12 {
                        continue;
                    }
                    let model_raw = resolve_pool_string(&parsed.string_pool, g[3])
                        .or_else(|| resolve_pool_string(&parsed.string_pool, g[2]))
                        .or_else(|| resolve_pool_string(&parsed.string_pool, g[1]))
                        .unwrap_or("unknown");
                    let model = sanitize_non_pii_name(model_raw, "unknown");
                    let raw_in = non_neg_u64(g[7]);
                    let raw_out = non_neg_u64(g[8]);
                    let est_in = non_neg_u64(g.get(12).copied().unwrap_or(0));
                    let est_out = non_neg_u64(g.get(13).copied().unwrap_or(0));
                    let (inp, out_t) = if raw_in == 0 && raw_out == 0 {
                        (est_in, est_out)
                    } else {
                        (raw_in, raw_out)
                    };
                    let total = inp
                        .saturating_add(out_t)
                        .saturating_add(non_neg_u64(g[9]))
                        .saturating_add(non_neg_u64(g[10]))
                        .saturating_add(non_neg_u64(g[11]));
                    let turns = non_neg_u64(g[5]).saturating_add(non_neg_u64(g[6])).max(1);
                    if model != "unknown" {
                        *target.0.entry(model).or_insert(0) += turns;
                    }
                    target.1 = target.1.saturating_add(total);
                }
            }
        }
    }
    out
}

fn sqlite_table_columns(conn: &Connection, table_name: &str) -> HashSet<String> {
    let mut cols = HashSet::new();
    let sql = format!("PRAGMA table_info({table_name})");
    if let Ok(mut stmt) = conn.prepare(&sql) {
        if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(1)) {
            for col in rows.flatten() {
                cols.insert(col.to_ascii_lowercase());
            }
        }
    }
    cols
}

/// Read-only per-model ROI & reliability breakdown across ECPA `usage.db` and `agent_usage.db`.
pub(crate) fn collect_model_roi_metrics(
    sources: &UsageSourcesConfig,
    window_days: Option<u32>,
) -> Vec<UsageModelRoiAgg> {
    let now = Utc::now();
    let (cutoff_ms, cutoff_day) = match window_days {
        Some(days) => {
            let clamped = days.clamp(1, 3650);
            let cutoff_dt = now - chrono::Duration::days(i64::from(clamped));
            (
                Some(cutoff_dt.timestamp_millis()),
                Some(cutoff_dt.format("%Y-%m-%d").to_string()),
            )
        }
        None => (None, None),
    };

    let mut seen_db_paths: HashSet<String> = HashSet::new();
    let mut prices: HashMap<String, ModelPrice> = HashMap::new();
    #[derive(Default)]
    struct RoiAcc {
        requests: u64,
        failed: u64,
        latency_sum: u64,
        latency_cnt: u64,
        ttft_sum: u64,
        ttft_cnt: u64,
        input_tokens: u64,
        cache_read_tokens: u64,
        total_tokens: u64,
        cost_usd: f64,
    }
    let mut map: HashMap<(String, String), RoiAcc> = HashMap::new();

    for cpa_dir in &sources.cpa_data_dirs {
        let usage_db = cpa_dir.join("usage-records").join("usage.db");
        if !mark_unseen_path(&usage_db, &mut seen_db_paths) {
            continue;
        }
        let Some(conn) = open_external_sqlite_readonly(&usage_db) else {
            continue;
        };
        load_cpa_model_prices(&conn, &mut prices);
        if !sqlite_has_table(&conn, "usage_events") {
            continue;
        }
        let cols = sqlite_table_columns(&conn, "usage_events");
        let lat_expr = if cols.contains("latency_ms") {
            "SUM(CASE WHEN COALESCE(latency_ms, 0) > 0 THEN latency_ms ELSE 0 END), SUM(CASE WHEN COALESCE(latency_ms, 0) > 0 THEN 1 ELSE 0 END)"
        } else {
            "0, 0"
        };
        let ttft_expr = if cols.contains("ttft_ms") {
            "SUM(CASE WHEN COALESCE(ttft_ms, 0) > 0 THEN ttft_ms ELSE 0 END), SUM(CASE WHEN COALESCE(ttft_ms, 0) > 0 THEN 1 ELSE 0 END)"
        } else {
            "0, 0"
        };
        let sql = format!(
            "SELECT
                COALESCE(model, ''),
                COALESCE(provider, ''),
                COUNT(*),
                SUM(CASE WHEN COALESCE(failed, 0) != 0 THEN 1 ELSE 0 END),
                {lat_expr},
                {ttft_expr},
                SUM(MAX(0, COALESCE(input_tokens, 0))),
                SUM(MAX(0, COALESCE(output_tokens, 0))),
                SUM(MAX(0, COALESCE(cache_read_tokens, cached_tokens, 0))),
                SUM(MAX(0, COALESCE(cache_creation_tokens, 0))),
                SUM(MAX(0, COALESCE(total_tokens, 0)))
             FROM usage_events
             WHERE (?1 IS NULL OR COALESCE(timestamp_ms, 0) >= ?1)
             GROUP BY 1, 2"
        );
        if let Ok(mut stmt) = conn.prepare(&sql) {
            if let Ok(rows) = stmt.query_map([cutoff_ms], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, i64>(7)?,
                    row.get::<_, i64>(8)?,
                    row.get::<_, i64>(9)?,
                    row.get::<_, i64>(10)?,
                    row.get::<_, i64>(11)?,
                    row.get::<_, i64>(12)?,
                ))
            }) {
                for r in rows.flatten() {
                    let model = sanitize_non_pii_name(&r.0, "unknown");
                    let provider = sanitize_non_pii_name(&r.1, "unknown");
                    let inp = non_neg_u64(r.8);
                    let out_t = non_neg_u64(r.9);
                    let cr = non_neg_u64(r.10);
                    let cc = non_neg_u64(r.11);
                    let tot = non_neg_u64(r.12);
                    let cost = estimate_cost_usd(&model, inp, out_t, cr, cc, &prices);
                    let entry = map.entry((model, provider)).or_default();
                    entry.requests = entry.requests.saturating_add(non_neg_u64(r.2));
                    entry.failed = entry.failed.saturating_add(non_neg_u64(r.3));
                    entry.latency_sum = entry.latency_sum.saturating_add(non_neg_u64(r.4));
                    entry.latency_cnt = entry.latency_cnt.saturating_add(non_neg_u64(r.5));
                    entry.ttft_sum = entry.ttft_sum.saturating_add(non_neg_u64(r.6));
                    entry.ttft_cnt = entry.ttft_cnt.saturating_add(non_neg_u64(r.7));
                    entry.input_tokens = entry.input_tokens.saturating_add(inp);
                    entry.cache_read_tokens = entry.cache_read_tokens.saturating_add(cr);
                    entry.total_tokens = entry.total_tokens.saturating_add(tot);
                    entry.cost_usd += cost;
                }
            }
        };
    }

    for cpa_dir in &sources.cpa_data_dirs {
        let agent_db = cpa_dir.join("agent-usage").join("agent_usage.db");
        if !mark_unseen_path(&agent_db, &mut seen_db_paths) {
            continue;
        }
        let Some(conn) = open_external_sqlite_readonly(&agent_db) else {
            continue;
        };
        if !sqlite_has_table(&conn, "agent_usage_daily") {
            continue;
        }
        if let Ok(mut stmt) = conn.prepare(
            "SELECT
                COALESCE(model, ''),
                COALESCE(source, ''),
                SUM(MAX(0, COALESCE(samples, 0))),
                SUM(MAX(0, COALESCE(input_tokens, 0))),
                SUM(MAX(0, COALESCE(output_tokens, 0))),
                SUM(MAX(0, COALESCE(cache_read_tokens, 0))),
                SUM(MAX(0, COALESCE(cache_creation_tokens, 0))),
                SUM(MAX(0, COALESCE(total_tokens, 0)))
             FROM agent_usage_daily
             WHERE (?1 IS NULL OR day >= ?1)
             GROUP BY 1, 2",
        ) {
            if let Ok(rows) = stmt.query_map([cutoff_day.as_deref()], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, i64>(7)?,
                ))
            }) {
                for r in rows.flatten() {
                    let model = sanitize_non_pii_name(&r.0, "unknown");
                    let provider = sanitize_non_pii_name(&r.1, "unknown");
                    if model == "unknown" {
                        continue;
                    }
                    let inp = non_neg_u64(r.3);
                    let out_t = non_neg_u64(r.4);
                    let cr = non_neg_u64(r.5);
                    let cc = non_neg_u64(r.6);
                    let tot = non_neg_u64(r.7);
                    let cost = estimate_cost_usd(&model, inp, out_t, cr, cc, &prices);
                    let entry = map.entry((model, provider)).or_default();
                    entry.requests = entry.requests.saturating_add(non_neg_u64(r.2));
                    entry.input_tokens = entry.input_tokens.saturating_add(inp);
                    entry.cache_read_tokens = entry.cache_read_tokens.saturating_add(cr);
                    entry.total_tokens = entry.total_tokens.saturating_add(tot);
                    entry.cost_usd += cost;
                }
            }
        };
    }

    let mut out: Vec<UsageModelRoiAgg> = map
        .into_iter()
        .map(|((model, provider), acc)| UsageModelRoiAgg {
            model,
            provider,
            requests: acc.requests,
            failed: acc.failed,
            avg_latency_ms: acc.latency_sum.checked_div(acc.latency_cnt).unwrap_or(0),
            avg_ttft_ms: acc.ttft_sum.checked_div(acc.ttft_cnt).unwrap_or(0),
            input_tokens: acc.input_tokens,
            cache_read_tokens: acc.cache_read_tokens,
            total_tokens: acc.total_tokens,
            estimated_cost_usd: round_usd(acc.cost_usd),
        })
        .collect();
    out.sort_by(|a, b| {
        b.total_tokens
            .cmp(&a.total_tokens)
            .then_with(|| b.requests.cmp(&a.requests))
            .then_with(|| a.model.cmp(&b.model))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, OnceLock};
    use tempfile::TempDir;

    fn env_lock() -> &'static Mutex<()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
    }

    fn create_synthetic_usage_db(path: &Path, wal_mode: bool) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let conn = Connection::open(path).unwrap();
        if wal_mode {
            let _: String = conn
                .query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))
                .unwrap();
        }
        conn.execute_batch(
            "CREATE TABLE usage_events (
                id INTEGER PRIMARY KEY,
                timestamp_ms INTEGER,
                local_hour TEXT,
                failed INTEGER,
                canceled INTEGER,
                source TEXT,
                auth_index TEXT,
                api_key_display TEXT,
                client_ip TEXT,
                provider TEXT,
                model TEXT,
                input_tokens INTEGER,
                output_tokens INTEGER,
                reasoning_tokens INTEGER,
                cached_tokens INTEGER,
                cache_read_tokens INTEGER,
                cache_creation_tokens INTEGER,
                total_tokens INTEGER
            );
            CREATE TABLE model_prices (
                model TEXT PRIMARY KEY,
                prompt_per_1m REAL,
                completion_per_1m REAL,
                cache_per_1m REAL,
                cache_read_per_1m REAL,
                cache_creation_per_1m REAL,
                cache_read_configured INTEGER
            );",
        )
        .unwrap();

        let now_ms = Utc::now().timestamp_millis() - 3_600_000;
        let old_ms = Utc::now().timestamp_millis() - 40 * 86_400_000;
        conn.execute(
            "INSERT INTO model_prices VALUES ('gpt-5.4', 2.0, 8.0, 0.2, 0.2, 0.4, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO usage_events VALUES (1, ?1, '2026-11-26 10', 0, 0, 'synthetic-alice@example.invalid', 'auth-idx-synthetic', 'wp-e2e-synthetic-display', '203.0.113.10', 'openai', 'gpt-5.4', 1000, 500, 100, 200, 200, 50, 1850)",
            [now_ms],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO usage_events VALUES (2, ?1, '2026-10-01 10', 1, 0, 'synthetic-bob@example.invalid', 'auth-idx-synthetic', 'wp-e2e-synthetic-display', '203.0.113.11', 'openai', 'gpt-5.4', 100, 0, 0, 0, 0, 0, 100)",
            [old_ms],
        )
        .unwrap();
    }

    fn create_synthetic_agent_db(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let conn = Connection::open(path).unwrap();
        let today = Utc::now().format("%Y-%m-%d").to_string();
        conn.execute_batch(
            "CREATE TABLE agent_usage_daily (
                file_key TEXT,
                source TEXT,
                day TEXT,
                model TEXT,
                input_tokens INTEGER,
                output_tokens INTEGER,
                cache_read_tokens INTEGER,
                cache_creation_tokens INTEGER,
                reasoning_tokens INTEGER,
                total_tokens INTEGER,
                samples INTEGER,
                PRIMARY KEY (file_key, day, model)
            ) WITHOUT ROWID;",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO agent_usage_daily VALUES ('k1', 'claude', ?1, 'claude-sonnet-4-6', 400, 200, 50, 0, 0, 650, 2)",
            [today],
        )
        .unwrap();
    }

    fn create_synthetic_scan_cache(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let now_ms = Utc::now().timestamp_millis() - 7_200_000;
        let payload = serde_json::json!({
            "schemaVersion": 3,
            "stringPool": ["gemini-2.5-pro", "google"],
            "entries": {
                "conv-1": {
                    "cat": now_ms,
                    "g": [[now_ms, 0, 0, 4294967295u32, 1, 2, 0, 1000, 300, 100, 200, 25, 0, 0]]
                }
            }
        });
        std::fs::write(path, serde_json::to_vec_pretty(&payload).unwrap()).unwrap();
    }

    fn create_synthetic_quota_db(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let conn = Connection::open(path).unwrap();
        let now_ms = Utc::now().timestamp_millis();
        conn.execute_batch(
            "CREATE TABLE quota_observations (
                platform TEXT,
                account_id TEXT,
                account_created_at INTEGER,
                metric TEXT,
                label TEXT,
                observed_at INTEGER,
                remaining INTEGER,
                reset_at INTEGER,
                PRIMARY KEY (platform, account_id, account_created_at, metric, observed_at)
            ) WITHOUT ROWID;",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO quota_observations VALUES ('antigravity', 'synthetic-acct@example.invalid', 1700000000000, 'claude_quota', 'Claude 4.5', ?1, 60, NULL)",
            [now_ms - 5000],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO quota_observations VALUES ('antigravity', 'synthetic-acct@example.invalid', 1700000000000, 'claude_quota', 'Claude 4.5', ?1, 88, ?2)",
            [now_ms, now_ms + 3_600_000],
        )
        .unwrap();
    }

    #[test]
    fn wal_clean_db_creates_zero_sidecars() {
        let tmp = TempDir::new().unwrap();
        let cpa_dir = tmp.path().join("cpa");
        let usage_db = cpa_dir.join("usage-records").join("usage.db");
        create_synthetic_usage_db(&usage_db, true);

        // Remove any WAL/SHM created during setup to simulate checkpointed host DB.
        let wal = PathBuf::from(format!("{}-wal", usage_db.display()));
        let shm = PathBuf::from(format!("{}-shm", usage_db.display()));
        let _ = std::fs::remove_file(&wal);
        let _ = std::fs::remove_file(&shm);
        assert!(!wal.exists());
        assert!(!shm.exists());

        let sources = UsageSourcesConfig {
            isolated: true,
            cpa_data_dirs: vec![cpa_dir],
            cockpit_tools_dirs: vec![],
            cpa_usage_url: None,
        };
        let summary = collect_static_usage_summary(&sources, Some(30)).unwrap();
        assert!(summary.sources.easy_cli_proxy.available);
        assert_eq!(summary.sources.easy_cli_proxy.db_events_count, 1);
        assert_eq!(summary.totals.total_tokens, 1850);
        assert!(!wal.exists(), "-wal sidecar must not be created");
        assert!(!shm.exists(), "-shm sidecar must not be created");
    }

    #[test]
    fn active_wal_write_lock_reads_cleanly() {
        let tmp = TempDir::new().unwrap();
        let cpa_dir = tmp.path().join("cpa");
        let usage_db = cpa_dir.join("usage-records").join("usage.db");
        create_synthetic_usage_db(&usage_db, true);

        let writer = Connection::open(&usage_db).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE; UPDATE usage_events SET input_tokens = input_tokens WHERE id = 1;").unwrap();

        let sources = UsageSourcesConfig {
            isolated: true,
            cpa_data_dirs: vec![cpa_dir],
            cockpit_tools_dirs: vec![],
            cpa_usage_url: None,
        };
        let summary = collect_static_usage_summary(&sources, Some(30)).unwrap();
        assert!(summary.sources.easy_cli_proxy.available);
        assert_eq!(summary.totals.total_tokens, 1850);

        writer.execute_batch("ROLLBACK;").unwrap();
    }

    #[test]
    fn mirrored_cockpit_trees_are_deduped_and_pii_stripped() {
        let tmp = TempDir::new().unwrap();
        let ct_root = tmp.path().join("cockpit");
        let ag = ct_root.join(".antigravity_cockpit");
        let ct = ct_root.join(".cockpit_tools");

        create_synthetic_scan_cache(
            &ag.join("antigravity_token_usage")
                .join("scan-cache-v3-a.json"),
        );
        create_synthetic_scan_cache(
            &ct.join("antigravity_token_usage")
                .join("scan-cache-v3-a.json"),
        );
        create_synthetic_quota_db(&ag.join("platform-quota-history-v1.sqlite"));
        create_synthetic_quota_db(&ct.join("platform-quota-history-v1.sqlite"));

        let cpa_dir = tmp.path().join("cpa");
        create_synthetic_usage_db(&cpa_dir.join("usage-records").join("usage.db"), false);
        create_synthetic_agent_db(&cpa_dir.join("agent-usage").join("agent_usage.db"));
        std::fs::write(
            cpa_dir.join("config.toml"),
            "management-secret-key = \"wp-e2e-synthetic-key\"\n",
        )
        .unwrap();

        let sources = UsageSourcesConfig {
            isolated: true,
            cpa_data_dirs: vec![cpa_dir.clone()],
            cockpit_tools_dirs: vec![ag, ct],
            cpa_usage_url: None,
        };
        let summary = collect_static_usage_summary(&sources, Some(30)).unwrap();
        assert_eq!(summary.sources.cockpit_tools.token_cache_entries, 1);
        assert_eq!(summary.sources.cockpit_tools.quota_observations_count, 2);
        assert_eq!(summary.quotas.len(), 1);
        assert_eq!(summary.quotas[0].remaining, 88);
        assert_eq!(summary.totals.total_tokens, 1850 + 650 + 1625);
        assert!(summary.sources.easy_cli_proxy.agent_usage_available);

        let json = serde_json::to_string(&summary).unwrap();
        for forbidden in [
            "example.invalid",
            "synthetic-alice",
            "auth-idx-synthetic",
            "wp-e2e-synthetic",
            "203.0.113.",
            "management-secret-key",
        ] {
            assert!(
                !json.contains(forbidden),
                "forbidden token leaked: {forbidden}"
            );
        }

        let all_summary = collect_static_usage_summary(&sources, None).unwrap();
        assert_eq!(all_summary.sources.easy_cli_proxy.db_events_count, 2);

        let key = read_cpa_management_key(&[cpa_dir]);
        assert_eq!(key.as_deref(), Some("wp-e2e-synthetic-key"));
    }

    #[test]
    fn corrupt_and_empty_files_degrade_gracefully() {
        let tmp = TempDir::new().unwrap();
        let cpa_dir = tmp.path().join("cpa");
        let ct_dir = tmp.path().join("ct");
        std::fs::create_dir_all(cpa_dir.join("usage-records")).unwrap();
        std::fs::create_dir_all(cpa_dir.join("agent-usage")).unwrap();
        std::fs::create_dir_all(ct_dir.join("antigravity_token_usage")).unwrap();

        std::fs::write(cpa_dir.join("usage-records").join("usage.db"), b"").unwrap();
        std::fs::write(
            cpa_dir.join("agent-usage").join("agent_usage.db"),
            b"not sqlite",
        )
        .unwrap();
        std::fs::write(
            ct_dir
                .join("antigravity_token_usage")
                .join("scan-cache-v3-bad.json"),
            b"{corrupt",
        )
        .unwrap();

        let sources = UsageSourcesConfig {
            isolated: true,
            cpa_data_dirs: vec![cpa_dir],
            cockpit_tools_dirs: vec![ct_dir],
            cpa_usage_url: None,
        };
        let summary = collect_static_usage_summary(&sources, Some(30)).unwrap();
        assert!(!summary.sources.easy_cli_proxy.available);
        assert!(!summary.sources.cockpit_tools.available);
        assert_eq!(summary.totals.total_tokens, 0);
    }

    #[test]
    fn isolated_config_skips_host_paths_and_probe_url() {
        let _guard = env_lock().lock().unwrap();
        let prev_iso = std::env::var_os("WP_ISOLATED_CLIENTS");
        let prev_cpa = std::env::var_os("WP_CPA_DATA_DIR");
        let prev_ct = std::env::var_os("WP_COCKPIT_TOOLS_DIR");
        let prev_url = std::env::var_os("WP_CPA_USAGE_URL");

        std::env::set_var("WP_ISOLATED_CLIENTS", "1");
        std::env::remove_var("WP_CPA_DATA_DIR");
        std::env::remove_var("WP_COCKPIT_TOOLS_DIR");
        std::env::remove_var("WP_CPA_USAGE_URL");

        let cfg = crate::config::resolve_usage_sources();
        assert!(cfg.isolated);
        assert!(cfg.cpa_data_dirs.is_empty());
        assert!(cfg.cockpit_tools_dirs.is_empty());
        assert!(cfg.cpa_usage_url.is_none());

        // Restore env
        match prev_iso {
            Some(v) => std::env::set_var("WP_ISOLATED_CLIENTS", v),
            None => std::env::remove_var("WP_ISOLATED_CLIENTS"),
        }
        match prev_cpa {
            Some(v) => std::env::set_var("WP_CPA_DATA_DIR", v),
            None => std::env::remove_var("WP_CPA_DATA_DIR"),
        }
        match prev_ct {
            Some(v) => std::env::set_var("WP_COCKPIT_TOOLS_DIR", v),
            None => std::env::remove_var("WP_COCKPIT_TOOLS_DIR"),
        }
        match prev_url {
            Some(v) => std::env::set_var("WP_CPA_USAGE_URL", v),
            None => std::env::remove_var("WP_CPA_USAGE_URL"),
        }
    }

    #[test]
    fn multibyte_localized_dates_never_panic_and_ascii_dates_aggregate() {
        let tmp = TempDir::new().unwrap();
        let cpa_dir = tmp.path().join("cpa");
        let usage_db = cpa_dir.join("usage-records").join("usage.db");
        create_synthetic_usage_db(&usage_db, false);
        let agent_db = cpa_dir.join("agent-usage").join("agent_usage.db");
        create_synthetic_agent_db(&agent_db);

        {
            let conn = Connection::open(&usage_db).unwrap();
            conn.execute(
                "INSERT INTO usage_events VALUES (99, NULL, '2026年11月26日 10时', 0, 0, 'synth', 'idx', 'disp', '127.0.0.1', 'openai', 'gpt-4o', 100, 50, 0, 0, 0, 0, 150)",
                [],
            )
            .unwrap();
        }
        {
            let conn = Connection::open(&agent_db).unwrap();
            conn.execute(
                "INSERT INTO agent_usage_daily VALUES ('k-mb', 'codex', '2026年11月26日', 'gpt-4o', 200, 100, 0, 0, 0, 300, 1)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO agent_usage_daily VALUES ('k-short', 'codex', '短', 'gpt-4o', 10, 5, 0, 0, 0, 15, 1)",
                [],
            )
            .unwrap();
        }

        let sources = UsageSourcesConfig {
            isolated: true,
            cpa_data_dirs: vec![cpa_dir],
            cockpit_tools_dirs: vec![],
            cpa_usage_url: None,
        };
        let summary = collect_static_usage_summary(&sources, Some(30)).unwrap();
        assert!(summary.totals.total_tokens >= 1850 + 650 + 300);
        assert!(summary
            .daily
            .iter()
            .all(|d| d.day.len() == 10 && d.day.is_ascii()));

        let summary_all = collect_static_usage_summary(&sources, None).unwrap();
        assert!(summary_all.totals.total_tokens >= 1850 + 100 + 650 + 150 + 300 + 15);
        assert!(summary_all
            .daily
            .iter()
            .all(|d| d.day.len() == 10 && d.day.is_ascii()));
    }

    #[test]
    fn sanitize_non_pii_name_redacts_secrets_and_preserves_legit_models() {
        let sk_ant = format!("{}{}", "sk-ant-", "api03-SECRET_KEY_VALUE_123456");
        let sk_proj = format!("{}{}", "sk-proj-", "ABCDEFGH1234567890");
        let gh_pat = format!("{}{}", "ghp_", "1234567890abcdef1234567890abcdef");
        let gh_oauth = format!("{}{}", "gho_", "abcdef1234567890abcdef");
        let aws_key = format!("{}{}", "AKIA", "IOSFODNN7EXAMPLE");
        let slack_tok = format!("{}{}", "xoxb-", "1234567890-abcdef");
        let jwt_tok = format!(
            "{}.{}.{}",
            "eyJhbGciOiJIUzI1NiJ9", "eyJzdWIiOiIxIn0", "sig1234567890"
        );
        let bearer_jwt = format!("Bearer {jwt_tok}");

        for secret in [
            sk_ant.as_str(),
            sk_proj.as_str(),
            gh_pat.as_str(),
            gh_oauth.as_str(),
            aws_key.as_str(),
            slack_tok.as_str(),
            jwt_tok.as_str(),
            bearer_jwt.as_str(),
            "user@example.com",
        ] {
            assert_eq!(
                sanitize_non_pii_name(secret, "redacted"),
                "redacted",
                "expected secret/PII to be redacted"
            );
        }

        for legit in [
            "gpt-4o",
            "gpt-5.4",
            "claude-3-7-sonnet",
            "claude-sonnet-4-6",
            "gemini-2.5-pro",
            "deepseek-r1",
            "openai",
            "anthropic",
            "antigravity",
            "codex",
        ] {
            assert_eq!(
                sanitize_non_pii_name(legit, "redacted"),
                legit,
                "legitimate name {legit} should not be redacted"
            );
        }

        let tmp = TempDir::new().unwrap();
        let cpa_dir = tmp.path().join("cpa");
        let ct_dir = tmp.path().join("ct");
        let usage_db = cpa_dir.join("usage-records").join("usage.db");
        create_synthetic_usage_db(&usage_db, false);
        let agent_db = cpa_dir.join("agent-usage").join("agent_usage.db");
        create_synthetic_agent_db(&agent_db);
        let quota_db = ct_dir.join("platform-quota-history-v1.sqlite");
        create_synthetic_quota_db(&quota_db);

        {
            let conn = Connection::open(&usage_db).unwrap();
            conn.execute(
                "INSERT INTO usage_events VALUES (55, ?1, '2026-11-26 10', 0, 0, 's', 'a', 'd', '127.0.0.1', ?2, ?3, 10, 10, 0, 0, 0, 0, 20)",
                rusqlite::params![Utc::now().timestamp_millis(), aws_key, gh_pat],
            )
            .unwrap();
        }
        {
            let conn = Connection::open(&agent_db).unwrap();
            conn.execute(
                "INSERT INTO agent_usage_daily VALUES ('k-sec', ?1, ?2, ?3, 10, 10, 0, 0, 0, 20, 1)",
                rusqlite::params![bearer_jwt, Utc::now().format("%Y-%m-%d").to_string(), sk_ant],
            )
            .unwrap();
        }
        {
            let conn = Connection::open(&quota_db).unwrap();
            conn.execute(
                "INSERT INTO quota_observations VALUES (?1, 'acct-1', 1700000001000, 'tok_quota', ?2, ?3, 50, NULL)",
                rusqlite::params![sk_proj, slack_tok, Utc::now().timestamp_millis()],
            )
            .unwrap();
        }

        let sources = UsageSourcesConfig {
            isolated: true,
            cpa_data_dirs: vec![cpa_dir],
            cockpit_tools_dirs: vec![ct_dir],
            cpa_usage_url: None,
        };
        let summary = collect_static_usage_summary(&sources, Some(30)).unwrap();
        let json = serde_json::to_string(&summary).unwrap();
        for needle in [&sk_ant, &sk_proj, &gh_pat, &aws_key, &slack_tok, &jwt_tok] {
            assert!(
                !json.contains(needle),
                "secret leaked into usage summary JSON"
            );
        }
    }
}
