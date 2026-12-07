use std::collections::BTreeMap;

use chrono::{Duration, Local, NaiveDate, Utc};
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::dto::relay::{
    DecisionsCallRecordInput, DecisionsFeatureUsageDto, DecisionsUsageSummaryDto,
};
use crate::error::WpResult;

pub const DEFAULT_DECISIONS_DAILY_LIMIT: u64 = 10_000;

/// Produces a non-reversible truncated SHA-256 fingerprint for isolating usage telemetry per API key.
pub fn hash_api_key(raw_key: &str) -> String {
    let trimmed = raw_key.trim();
    if trimmed.is_empty() {
        return "unconfigured".to_string();
    }
    let digest = Sha256::digest(trimmed.as_bytes());
    let hex_full = hex::encode(digest);
    hex_full[..16].to_string()
}

pub fn record_decisions_usage(conn: &Connection, input: DecisionsCallRecordInput) -> WpResult<()> {
    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let key_hash = if input.key_hash.trim().is_empty() {
        "unconfigured".to_string()
    } else {
        input.key_hash.trim().to_string()
    };
    let feature = if input.feature.trim().is_empty() {
        "unknown".to_string()
    } else {
        input.feature.trim().to_string()
    };
    conn.execute(
        "INSERT INTO decisions_usage_logs (
            id, key_hash, feature, model, endpoint, status_code, ok, rate_limited,
            latency_ms, prompt_tokens, total_tokens,
            upstream_limit, upstream_remaining, upstream_reset, created_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            id,
            key_hash,
            feature,
            input.model.trim(),
            input.endpoint.trim(),
            input.status_code as i64,
            if input.ok { 1i64 } else { 0i64 },
            if input.rate_limited { 1i64 } else { 0i64 },
            input.latency_ms.min(i64::MAX as u64) as i64,
            input.prompt_tokens.min(i64::MAX as u64) as i64,
            input.total_tokens.min(i64::MAX as u64) as i64,
            input.upstream_limit.map(|v| v.min(i64::MAX as u64) as i64),
            input
                .upstream_remaining
                .map(|v| v.min(i64::MAX as u64) as i64),
            input.upstream_reset.map(|s| s.trim().to_string()),
            now,
        ],
    )?;
    Ok(())
}

pub fn reset_decisions_usage(conn: &Connection, key_hash: Option<&str>) -> WpResult<usize> {
    let deleted = match key_hash.map(str::trim).filter(|s| !s.is_empty()) {
        Some(kh) => conn.execute("DELETE FROM decisions_usage_logs WHERE key_hash = ?1", [kh])?,
        None => conn.execute("DELETE FROM decisions_usage_logs", [])?,
    };
    Ok(deleted)
}

pub fn get_decisions_usage_summary(
    conn: &Connection,
    key_hash: Option<&str>,
    configured_daily_limit: Option<u64>,
) -> WpResult<DecisionsUsageSummaryDto> {
    let effective_hash = key_hash
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    // `Some(0)` explicitly means unlimited; `None` defaults to Google Free Tier (10,000 RPD).
    let effective_daily_limit = match configured_daily_limit {
        Some(0) => None,
        Some(v) => Some(v),
        None => Some(DEFAULT_DECISIONS_DAILY_LIMIT),
    };

    let today_local: NaiveDate = Local::now().date_naive();
    let cutoff_7d = (Utc::now() - Duration::days(7)).to_rfc3339();
    let cutoff_30d = (Utc::now() - Duration::days(30)).to_rfc3339();

    let mut stmt = if effective_hash.is_some() {
        conn.prepare(
            "SELECT feature, status_code, ok, rate_limited, prompt_tokens, total_tokens,
                    upstream_limit, upstream_remaining, upstream_reset, created_at
             FROM decisions_usage_logs
             WHERE key_hash = ?1
             ORDER BY created_at DESC",
        )?
    } else {
        conn.prepare(
            "SELECT feature, status_code, ok, rate_limited, prompt_tokens, total_tokens,
                    upstream_limit, upstream_remaining, upstream_reset, created_at
             FROM decisions_usage_logs
             ORDER BY created_at DESC",
        )?
    };

    let mut rows = if let Some(ref kh) = effective_hash {
        stmt.query([kh.as_str()])?
    } else {
        stmt.query([])?
    };

    let mut today_requests: u64 = 0;
    let mut today_tokens: u64 = 0;
    let mut today_rate_limited: u64 = 0;
    let mut last_7d_requests: u64 = 0;
    let mut last_30d_requests: u64 = 0;
    let mut total_requests: u64 = 0;
    let mut total_tokens: u64 = 0;
    let mut last_call_at: Option<String> = None;
    let mut last_status_code: Option<u16> = None;
    let mut upstream_limit: Option<u64> = None;
    let mut upstream_remaining: Option<u64> = None;
    let mut upstream_reset: Option<String> = None;

    let mut feature_map: BTreeMap<String, (u64, u64, u64)> = BTreeMap::new();

    while let Some(row) = rows.next()? {
        let feature: String = row.get(0)?;
        let status_code: i64 = row.get(1)?;
        let ok: i64 = row.get(2)?;
        let rate_limited: i64 = row.get(3)?;
        let prompt_tokens: i64 = row.get(4)?;
        let total_tok: i64 = row.get(5)?;
        let up_lim: Option<i64> = row.get(6)?;
        let up_rem: Option<i64> = row.get(7)?;
        let up_rst: Option<String> = row.get(8)?;
        let created_at: String = row.get(9)?;

        let tok_val = (total_tok.max(prompt_tokens)).max(0) as u64;

        if last_call_at.is_none() {
            last_call_at = Some(created_at.clone());
            last_status_code = u16::try_from(status_code).ok();
        }
        if upstream_remaining.is_none() && up_rem.is_some() {
            upstream_remaining = up_rem.and_then(|v| u64::try_from(v).ok());
            upstream_limit = up_lim.and_then(|v| u64::try_from(v).ok());
            upstream_reset = up_rst;
        }

        total_requests += 1;
        total_tokens = total_tokens.saturating_add(tok_val);

        if created_at >= cutoff_30d {
            last_30d_requests += 1;
        }
        if created_at >= cutoff_7d {
            last_7d_requests += 1;
        }

        let is_today = chrono::DateTime::parse_from_rfc3339(&created_at)
            .map(|dt| dt.with_timezone(&Local).date_naive() == today_local)
            .unwrap_or(false);
        if is_today {
            today_requests += 1;
            today_tokens = today_tokens.saturating_add(tok_val);
            if rate_limited != 0 {
                today_rate_limited += 1;
            }
        }

        let entry = feature_map.entry(feature).or_insert((0, 0, 0));
        entry.0 += 1;
        if ok != 0 {
            entry.1 += 1;
        }
        entry.2 = entry.2.saturating_add(tok_val);
    }

    let by_feature = feature_map
        .into_iter()
        .map(
            |(feature, (requests, success_requests, tokens))| DecisionsFeatureUsageDto {
                feature,
                requests,
                success_requests,
                tokens,
            },
        )
        .collect();

    let estimated_remaining_today =
        effective_daily_limit.map(|lim| lim.saturating_sub(today_requests));

    Ok(DecisionsUsageSummaryDto {
        key_configured: effective_hash
            .as_deref()
            .is_some_and(|h| h != "unconfigured"),
        key_fingerprint: effective_hash.unwrap_or_else(|| "unconfigured".to_string()),
        daily_limit: effective_daily_limit,
        today_requests,
        today_tokens,
        today_rate_limited,
        last_7d_requests,
        last_30d_requests,
        total_requests,
        total_tokens,
        estimated_remaining_today,
        upstream_limit,
        upstream_remaining,
        upstream_reset,
        last_call_at,
        last_status_code,
        by_feature,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_connection;
    use tempfile::TempDir;

    #[test]
    fn decisions_usage_isolates_keys_calculates_remaining_and_resets() {
        let tmp = TempDir::new().unwrap();
        let conn = open_connection(&tmp.path().join("hub.db")).unwrap();

        assert_eq!(hash_api_key("   "), "unconfigured");
        let h_a = hash_api_key("test-key-alpha");
        let h_b = hash_api_key("test-key-beta");
        assert_ne!(h_a, h_b);

        record_decisions_usage(
            &conn,
            DecisionsCallRecordInput {
                key_hash: h_a.clone(),
                feature: "skill_match".to_string(),
                model: "gemini-decision-1".to_string(),
                endpoint: "https://example.invalid/v1beta/decisions".to_string(),
                status_code: 200,
                ok: true,
                rate_limited: false,
                latency_ms: 42,
                prompt_tokens: 50,
                total_tokens: 150,
                upstream_limit: Some(100),
                upstream_remaining: Some(98),
                upstream_reset: Some("12s".to_string()),
            },
        )
        .unwrap();

        record_decisions_usage(
            &conn,
            DecisionsCallRecordInput {
                key_hash: h_a.clone(),
                feature: "idea_match".to_string(),
                model: "gemini-decision-1".to_string(),
                endpoint: "https://example.invalid/v1beta/decisions".to_string(),
                status_code: 429,
                ok: false,
                rate_limited: true,
                latency_ms: 19,
                prompt_tokens: 0,
                total_tokens: 0,
                upstream_limit: None,
                upstream_remaining: None,
                upstream_reset: None,
            },
        )
        .unwrap();

        record_decisions_usage(
            &conn,
            DecisionsCallRecordInput {
                key_hash: h_b.clone(),
                feature: "skill_match".to_string(),
                model: "gemini-decision-1".to_string(),
                endpoint: "https://example.invalid/v1beta/decisions".to_string(),
                status_code: 200,
                ok: true,
                rate_limited: false,
                latency_ms: 33,
                prompt_tokens: 10,
                total_tokens: 25,
                upstream_limit: None,
                upstream_remaining: None,
                upstream_reset: None,
            },
        )
        .unwrap();

        let sum_a = get_decisions_usage_summary(&conn, Some(&h_a), None).unwrap();
        assert!(sum_a.key_configured);
        assert_eq!(sum_a.daily_limit, Some(DEFAULT_DECISIONS_DAILY_LIMIT));
        assert_eq!(sum_a.today_requests, 2);
        assert_eq!(sum_a.today_tokens, 150);
        assert_eq!(sum_a.today_rate_limited, 1);
        assert_eq!(
            sum_a.estimated_remaining_today,
            Some(DEFAULT_DECISIONS_DAILY_LIMIT - 2)
        );
        assert_eq!(sum_a.upstream_remaining, Some(98));
        assert_eq!(sum_a.by_feature.len(), 2);

        let unlimited = get_decisions_usage_summary(&conn, Some(&h_a), Some(0)).unwrap();
        assert_eq!(unlimited.daily_limit, None);
        assert_eq!(unlimited.estimated_remaining_today, None);

        let paid = get_decisions_usage_summary(&conn, Some(&h_a), Some(50_000)).unwrap();
        assert_eq!(paid.estimated_remaining_today, Some(49_998));

        let deleted = reset_decisions_usage(&conn, Some(&h_a)).unwrap();
        assert_eq!(deleted, 2);

        let sum_a_after = get_decisions_usage_summary(&conn, Some(&h_a), None).unwrap();
        assert_eq!(sum_a_after.total_requests, 0);
        let sum_b_after = get_decisions_usage_summary(&conn, Some(&h_b), None).unwrap();
        assert_eq!(sum_b_after.total_requests, 1);
    }
}
