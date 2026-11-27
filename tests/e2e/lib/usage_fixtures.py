"""Synthetic usage/quota SQLite & JSON fixture builders plus ephemeral Mock8317Server (stdlib only)."""

from __future__ import annotations

import hashlib
import http.server
import json
import os
import socket
import socketserver
import sqlite3
import stat
import threading
import time
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any


def _iso_days_ago(days_ago: int, hour: int = 10) -> tuple[str, int, str]:
    dt = (datetime.now(timezone.utc) - timedelta(days=days_ago)).replace(
        hour=hour, minute=15, second=0, microsecond=0
    )
    ts_iso = dt.isoformat().replace("+00:00", "Z")
    ts_ms = int(dt.timestamp() * 1000)
    day_str = dt.strftime("%Y-%m-%d")
    return ts_iso, ts_ms, day_str


def seed_usage_db(
    db_path: Path,
    events: list[dict[str, Any]] | None = None,
    prices: list[dict[str, Any]] | None = None,
    *,
    readonly: bool = False,
    wal_mode: bool = False,
) -> dict[str, Any]:
    """Create a synthetic EasyCLIProxyAPI usage-records/usage.db and return expected totals."""
    db_path.parent.mkdir(parents=True, exist_ok=True)
    if db_path.exists():
        os.chmod(db_path, stat.S_IWRITE | stat.S_IREAD)
        db_path.unlink()

    if events is None:
        t0_iso, t0_ms, d0 = _iso_days_ago(1, 9)
        t1_iso, t1_ms, d1 = _iso_days_ago(2, 14)
        t2_iso, t2_ms, d2 = _iso_days_ago(5, 16)
        events = [
            {
                "id": 1,
                "timestamp": t0_iso,
                "timestamp_ms": t0_ms,
                "local_hour": f"{d0} 09",
                "latency_ms": 420,
                "ttft_ms": 110,
                "failed": 0,
                "canceled": 0,
                "failure_status": None,
                "failure_body": None,
                "provider": "openai",
                "model": "gpt-5.4",
                "response_model": "gpt-5.4",
                "alias": "codex-main",
                "model_alias": "codex-main",
                "reasoning_effort": "medium",
                "service_tier": "default",
                "response_service_tier": "default",
                "executor_type": "codex",
                "endpoint": "/v1/responses",
                "generate": 1,
                "collector_source": "synthetic-collector",
                "input_tokens": 1200,
                "output_tokens": 400,
                "reasoning_tokens": 100,
                "cached_tokens": 300,
                "cache_read_tokens": 300,
                "cache_creation_tokens": 50,
                "total_tokens": 1950,
                "event_key": "synthetic-evt-1",  # SYNTHETIC_FIXTURE_ONLY
                "source": "synthetic-alice@example.invalid",  # SYNTHETIC_FIXTURE_ONLY
                "auth_index": "auth-idx-synthetic-01",  # SYNTHETIC_FIXTURE_ONLY
                "auth_type": "oauth",
                "api_key_hash": "synthetic-hash-01",  # SYNTHETIC_FIXTURE_ONLY
                "api_key_display": "wp-e2e-synthetic-display-01",  # SYNTHETIC_FIXTURE_ONLY
                "api_key_remark": "synthetic-remark-secret",  # SYNTHETIC_FIXTURE_ONLY
                "api_group_key": "synthetic-group-01",  # SYNTHETIC_FIXTURE_ONLY
                "client_ip": "203.0.113.10",  # SYNTHETIC_FIXTURE_ONLY
                "x_forwarded_for": "203.0.113.11",  # SYNTHETIC_FIXTURE_ONLY
                "user_agent": "synthetic-ua/1.0",
            },
            {
                "id": 2,
                "timestamp": t1_iso,
                "timestamp_ms": t1_ms,
                "local_hour": f"{d1} 14",
                "latency_ms": 610,
                "ttft_ms": 150,
                "failed": 0,
                "canceled": 0,
                "failure_status": None,
                "failure_body": None,
                "provider": "anthropic",
                "model": "claude-sonnet-4-6",
                "response_model": "claude-sonnet-4-6",
                "alias": "claude-main",
                "model_alias": "claude-main",
                "reasoning_effort": "high",
                "service_tier": "default",
                "response_service_tier": "default",
                "executor_type": "claude",
                "endpoint": "/v1/messages",
                "generate": 1,
                "collector_source": "synthetic-collector",
                "input_tokens": 2000,
                "output_tokens": 800,
                "reasoning_tokens": 0,
                "cached_tokens": 500,
                "cache_read_tokens": 500,
                "cache_creation_tokens": 100,
                "total_tokens": 3400,
                "event_key": "synthetic-evt-2",  # SYNTHETIC_FIXTURE_ONLY
                "source": "synthetic-bob@example.invalid",  # SYNTHETIC_FIXTURE_ONLY
                "auth_index": "auth-idx-synthetic-02",  # SYNTHETIC_FIXTURE_ONLY
                "auth_type": "api_key",
                "api_key_hash": "synthetic-hash-02",  # SYNTHETIC_FIXTURE_ONLY
                "api_key_display": "wp-e2e-synthetic-display-02",  # SYNTHETIC_FIXTURE_ONLY
                "api_key_remark": "synthetic-remark-02",  # SYNTHETIC_FIXTURE_ONLY
                "api_group_key": "synthetic-group-02",  # SYNTHETIC_FIXTURE_ONLY
                "client_ip": "203.0.113.20",  # SYNTHETIC_FIXTURE_ONLY
                "x_forwarded_for": "203.0.113.21",  # SYNTHETIC_FIXTURE_ONLY
                "user_agent": "synthetic-ua/1.0",
            },
            {
                "id": 3,
                "timestamp": t2_iso,
                "timestamp_ms": t2_ms,
                "local_hour": f"{d2} 16",
                "latency_ms": 90,
                "ttft_ms": 0,
                "failed": 1,
                "canceled": 0,
                "failure_status": 429,
                "failure_body": "rate limit",
                "provider": "openai",
                "model": "gpt-5.4",
                "response_model": "gpt-5.4",
                "alias": "codex-main",
                "model_alias": "codex-main",
                "reasoning_effort": "low",
                "service_tier": "default",
                "response_service_tier": "default",
                "executor_type": "codex",
                "endpoint": "/v1/responses",
                "generate": 0,
                "collector_source": "synthetic-collector",
                "input_tokens": 100,
                "output_tokens": 0,
                "reasoning_tokens": 0,
                "cached_tokens": 0,
                "cache_read_tokens": 0,
                "cache_creation_tokens": 0,
                "total_tokens": 100,
                "event_key": "synthetic-evt-3",  # SYNTHETIC_FIXTURE_ONLY
                "source": "synthetic-alice@example.invalid",  # SYNTHETIC_FIXTURE_ONLY
                "auth_index": "auth-idx-synthetic-01",  # SYNTHETIC_FIXTURE_ONLY
                "auth_type": "oauth",
                "api_key_hash": "synthetic-hash-01",  # SYNTHETIC_FIXTURE_ONLY
                "api_key_display": "wp-e2e-synthetic-display-01",  # SYNTHETIC_FIXTURE_ONLY
                "api_key_remark": "synthetic-remark-secret",  # SYNTHETIC_FIXTURE_ONLY
                "api_group_key": "synthetic-group-01",  # SYNTHETIC_FIXTURE_ONLY
                "client_ip": "203.0.113.10",  # SYNTHETIC_FIXTURE_ONLY
                "x_forwarded_for": "203.0.113.11",  # SYNTHETIC_FIXTURE_ONLY
                "user_agent": "synthetic-ua/1.0",
            },
        ]

    if prices is None:
        now_ms = int(time.time() * 1000)
        prices = [
            {
                "model": "gpt-5.4",
                "prompt_per_1m": 2.5,
                "completion_per_1m": 10.0,
                "cache_per_1m": 0.25,
                "cache_read_per_1m": 0.25,
                "cache_creation_per_1m": 0.5,
                "prompt_configured": 1,
                "completion_configured": 1,
                "cache_read_configured": 1,
                "cache_creation_configured": 1,
                "source": "synthetic",
                "source_model_id": "gpt-5.4",
                "updated_at_ms": now_ms,
            },
            {
                "model": "claude-sonnet-4-6",
                "prompt_per_1m": 3.0,
                "completion_per_1m": 15.0,
                "cache_per_1m": 0.3,
                "cache_read_per_1m": 0.3,
                "cache_creation_per_1m": 3.75,
                "prompt_configured": 1,
                "completion_configured": 1,
                "cache_read_configured": 1,
                "cache_creation_configured": 1,
                "source": "synthetic",
                "source_model_id": "claude-sonnet-4-6",
                "updated_at_ms": now_ms,
            },
        ]

    conn = sqlite3.connect(str(db_path))
    try:
        if wal_mode:
            conn.execute("PRAGMA journal_mode=WAL")
        conn.execute(
            """
            CREATE TABLE usage_events (
                id INTEGER PRIMARY KEY,
                event_key TEXT,
                timestamp TEXT,
                timestamp_ms INTEGER,
                local_hour TEXT,
                latency_ms INTEGER,
                ttft_ms INTEGER,
                failed INTEGER,
                canceled INTEGER,
                failure_status INTEGER,
                failure_body TEXT,
                source TEXT,
                auth_index TEXT,
                auth_type TEXT,
                api_key_hash TEXT,
                api_key_display TEXT,
                api_key_remark TEXT,
                api_group_key TEXT,
                client_ip TEXT,
                x_forwarded_for TEXT,
                user_agent TEXT,
                provider TEXT,
                model TEXT,
                response_model TEXT,
                alias TEXT,
                model_alias TEXT,
                reasoning_effort TEXT,
                service_tier TEXT,
                response_service_tier TEXT,
                executor_type TEXT,
                endpoint TEXT,
                generate INTEGER,
                collector_source TEXT,
                input_tokens INTEGER,
                output_tokens INTEGER,
                reasoning_tokens INTEGER,
                cached_tokens INTEGER,
                cache_read_tokens INTEGER,
                cache_creation_tokens INTEGER,
                total_tokens INTEGER,
                created_at TEXT
            )
            """
        )
        conn.execute(
            """
            CREATE TABLE model_prices (
                model TEXT PRIMARY KEY,
                prompt_per_1m REAL,
                completion_per_1m REAL,
                cache_per_1m REAL,
                cache_read_per_1m REAL,
                cache_creation_per_1m REAL,
                prompt_configured INTEGER,
                completion_configured INTEGER,
                cache_read_configured INTEGER,
                cache_creation_configured INTEGER,
                source TEXT,
                source_model_id TEXT,
                updated_at_ms INTEGER
            )
            """
        )
        for ev in events:
            conn.execute(
                """
                INSERT INTO usage_events (
                    id, event_key, timestamp, timestamp_ms, local_hour, latency_ms, ttft_ms,
                    failed, canceled, failure_status, failure_body, source, auth_index, auth_type,
                    api_key_hash, api_key_display, api_key_remark, api_group_key, client_ip,
                    x_forwarded_for, user_agent, provider, model, response_model, alias,
                    model_alias, reasoning_effort, service_tier, response_service_tier,
                    executor_type, endpoint, generate, collector_source, input_tokens,
                    output_tokens, reasoning_tokens, cached_tokens, cache_read_tokens,
                    cache_creation_tokens, total_tokens, created_at
                ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
                """,
                (
                    ev.get("id"),
                    ev.get("event_key", "synthetic-evt"),
                    ev.get("timestamp"),
                    ev.get("timestamp_ms"),
                    ev.get("local_hour"),
                    ev.get("latency_ms", 0),
                    ev.get("ttft_ms", 0),
                    ev.get("failed", 0),
                    ev.get("canceled", 0),
                    ev.get("failure_status"),
                    ev.get("failure_body"),
                    ev.get("source", "synthetic-user@example.invalid"),
                    ev.get("auth_index", "synthetic-auth-idx"),
                    ev.get("auth_type", "oauth"),
                    ev.get("api_key_hash", "synthetic-hash"),
                    ev.get("api_key_display", "wp-e2e-synthetic-display"),
                    ev.get("api_key_remark", "synthetic-remark"),
                    ev.get("api_group_key", "synthetic-group"),
                    ev.get("client_ip", "203.0.113.1"),
                    ev.get("x_forwarded_for", "203.0.113.2"),
                    ev.get("user_agent", "synthetic-ua"),
                    ev.get("provider"),
                    ev.get("model"),
                    ev.get("response_model"),
                    ev.get("alias"),
                    ev.get("model_alias"),
                    ev.get("reasoning_effort"),
                    ev.get("service_tier"),
                    ev.get("response_service_tier"),
                    ev.get("executor_type"),
                    ev.get("endpoint"),
                    ev.get("generate", 1),
                    ev.get("collector_source"),
                    ev.get("input_tokens", 0),
                    ev.get("output_tokens", 0),
                    ev.get("reasoning_tokens", 0),
                    ev.get("cached_tokens", 0),
                    ev.get("cache_read_tokens", 0),
                    ev.get("cache_creation_tokens", 0),
                    ev.get("total_tokens", 0),
                    ev.get("created_at", ev.get("timestamp")),
                ),
            )
        for p in prices:
            conn.execute(
                """
                INSERT INTO model_prices (
                    model, prompt_per_1m, completion_per_1m, cache_per_1m,
                    cache_read_per_1m, cache_creation_per_1m, prompt_configured,
                    completion_configured, cache_read_configured, cache_creation_configured,
                    source, source_model_id, updated_at_ms
                ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)
                """,
                (
                    p["model"],
                    p.get("prompt_per_1m", 0.0),
                    p.get("completion_per_1m", 0.0),
                    p.get("cache_per_1m", 0.0),
                    p.get("cache_read_per_1m", 0.0),
                    p.get("cache_creation_per_1m", 0.0),
                    p.get("prompt_configured", 1),
                    p.get("completion_configured", 1),
                    p.get("cache_read_configured", 1),
                    p.get("cache_creation_configured", 1),
                    p.get("source", "synthetic"),
                    p.get("source_model_id", p["model"]),
                    p.get("updated_at_ms", 0),
                ),
            )
        conn.commit()
    finally:
        conn.close()

    if readonly:
        os.chmod(db_path, stat.S_IREAD)

    price_map = {p["model"]: p for p in prices}
    est_cost = 0.0
    for ev in events:
        pm = price_map.get(ev.get("model", ""))
        if pm:
            est_cost += (
                (ev.get("input_tokens", 0) * pm.get("prompt_per_1m", 0.0))
                + (ev.get("output_tokens", 0) * pm.get("completion_per_1m", 0.0))
                + (ev.get("cache_read_tokens", 0) * pm.get("cache_read_per_1m", 0.0))
                + (ev.get("cache_creation_tokens", 0) * pm.get("cache_creation_per_1m", 0.0))
            ) / 1_000_000.0

    return {
        "events_count": len(events),
        "failed_requests": sum(int(ev.get("failed", 0)) for ev in events),
        "canceled_requests": sum(int(ev.get("canceled", 0)) for ev in events),
        "input_tokens": sum(int(ev.get("input_tokens", 0)) for ev in events),
        "output_tokens": sum(int(ev.get("output_tokens", 0)) for ev in events),
        "reasoning_tokens": sum(int(ev.get("reasoning_tokens", 0)) for ev in events),
        "cache_read_tokens": sum(int(ev.get("cache_read_tokens", 0)) for ev in events),
        "cache_creation_tokens": sum(int(ev.get("cache_creation_tokens", 0)) for ev in events),
        "total_tokens": sum(int(ev.get("total_tokens", 0)) for ev in events),
        "estimated_cost_usd": round(est_cost, 6),
    }


def seed_agent_usage_db(
    db_path: Path,
    daily_rows: list[dict[str, Any]] | None = None,
    *,
    readonly: bool = False,
) -> dict[str, Any]:
    """Create a synthetic EasyCLIProxyAPI agent-usage/agent_usage.db."""
    db_path.parent.mkdir(parents=True, exist_ok=True)
    if db_path.exists():
        os.chmod(db_path, stat.S_IWRITE | stat.S_IREAD)
        db_path.unlink()

    if daily_rows is None:
        _, _, d0 = _iso_days_ago(1, 10)
        _, _, d1 = _iso_days_ago(3, 12)
        daily_rows = [
            {
                "file_key": "synthetic-codex-session-1",
                "source": "codex",
                "day": d0,
                "model": "gpt-5.4",
                "input_tokens": 500,
                "output_tokens": 250,
                "cache_read_tokens": 100,
                "cache_creation_tokens": 0,
                "reasoning_tokens": 50,
                "total_tokens": 900,
                "samples": 2,
            },
            {
                "file_key": "synthetic-claude-session-1",
                "source": "claude",
                "day": d1,
                "model": "claude-sonnet-4-6",
                "input_tokens": 800,
                "output_tokens": 300,
                "cache_read_tokens": 200,
                "cache_creation_tokens": 40,
                "reasoning_tokens": 0,
                "total_tokens": 1340,
                "samples": 3,
            },
        ]

    now_ms = int(time.time() * 1000)
    conn = sqlite3.connect(str(db_path))
    try:
        conn.execute("CREATE TABLE agent_usage_meta (key TEXT PRIMARY KEY, value TEXT)")
        conn.execute(
            """
            CREATE TABLE agent_usage_sources (
                source TEXT PRIMARY KEY,
                last_present_at INTEGER,
                last_scan_at INTEGER,
                status TEXT,
                error TEXT
            )
            """
        )
        conn.execute(
            """
            CREATE TABLE agent_usage_daily (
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
            ) WITHOUT ROWID
            """
        )
        conn.execute(
            """
            CREATE TABLE agent_usage_hourly (
                file_key TEXT,
                source TEXT,
                day TEXT,
                hour INTEGER,
                model TEXT,
                input_tokens INTEGER,
                output_tokens INTEGER,
                cache_read_tokens INTEGER,
                cache_creation_tokens INTEGER,
                reasoning_tokens INTEGER,
                total_tokens INTEGER,
                samples INTEGER,
                PRIMARY KEY (file_key, day, hour, model)
            ) WITHOUT ROWID
            """
        )
        conn.execute(
            """
            CREATE TABLE agent_usage_files (
                file_key TEXT PRIMARY KEY,
                source TEXT,
                path TEXT,
                size INTEGER,
                mtime_ns INTEGER,
                scanned_at INTEGER,
                present INTEGER
            )
            """
        )
        conn.execute("INSERT INTO agent_usage_meta VALUES ('schema_version', '1')")
        for src in sorted({r["source"] for r in daily_rows}):
            conn.execute(
                "INSERT INTO agent_usage_sources VALUES (?,?,?,?,?)",
                (src, now_ms, now_ms, "ok", None),
            )
        for r in daily_rows:
            conn.execute(
                "INSERT INTO agent_usage_daily VALUES (?,?,?,?,?,?,?,?,?,?,?)",
                (
                    r["file_key"],
                    r["source"],
                    r["day"],
                    r["model"],
                    r.get("input_tokens", 0),
                    r.get("output_tokens", 0),
                    r.get("cache_read_tokens", 0),
                    r.get("cache_creation_tokens", 0),
                    r.get("reasoning_tokens", 0),
                    r.get("total_tokens", 0),
                    r.get("samples", 1),
                ),
            )
            conn.execute(
                "INSERT INTO agent_usage_hourly VALUES (?,?,?,?,?,?,?,?,?,?,?,?)",
                (
                    r["file_key"],
                    r["source"],
                    r["day"],
                    10,
                    r["model"],
                    r.get("input_tokens", 0),
                    r.get("output_tokens", 0),
                    r.get("cache_read_tokens", 0),
                    r.get("cache_creation_tokens", 0),
                    r.get("reasoning_tokens", 0),
                    r.get("total_tokens", 0),
                    r.get("samples", 1),
                ),
            )
            conn.execute(
                "INSERT OR IGNORE INTO agent_usage_files VALUES (?,?,?,?,?,?,?)",
                (r["file_key"], r["source"], f"/synthetic/{r['file_key']}.jsonl", 1024, now_ms * 1_000_000, now_ms, 1),
            )
        conn.commit()
    finally:
        conn.close()

    if readonly:
        os.chmod(db_path, stat.S_IREAD)

    return {
        "daily_rows": len(daily_rows),
        "input_tokens": sum(int(r.get("input_tokens", 0)) for r in daily_rows),
        "output_tokens": sum(int(r.get("output_tokens", 0)) for r in daily_rows),
        "total_tokens": sum(int(r.get("total_tokens", 0)) for r in daily_rows),
    }


def seed_scan_cache_v3(
    json_path: Path,
    entries: dict[str, Any] | None = None,
    *,
    string_pool: list[str] | None = None,
) -> dict[str, Any]:
    """Create a synthetic cockpit-tools antigravity_token_usage/scan-cache-v3-*.json."""
    json_path.parent.mkdir(parents=True, exist_ok=True)
    if string_pool is None:
        string_pool = [
            "Gemini 2.5 Pro",     # 0
            "gemini-2.5-pro",     # 1
            "google",             # 2
            "Claude 4.5 Sonnet",  # 3
            "claude-sonnet-4-5",  # 4
            "anthropic",          # 5
        ]

    if entries is None:
        _, ts0_ms, _ = _iso_days_ago(1, 11)
        _, ts1_ms, _ = _iso_days_ago(2, 15)
        entries = {
            "synth-conv-001": {
                "fp": {
                    "dbSize": 4096,
                    "dbMtimeMs": ts0_ms,
                    "walSize": 0,
                    "walMtimeMs": 0,
                    "rpcSize": 1024,
                    "rpcMtimeMs": ts0_ms,
                    "transcriptSize": 0,
                    "transcriptMtimeMs": 0,
                },
                "src": "sqlite_db",
                "steps": 6,
                "cat": None,
                "sw": False,
                "g": [
                    [ts0_ms, 0, 1, 4294967295, 2, 3, 0, 1500, 600, 200, 400, 50, 0, 0],
                ],
            },
            "synth-conv-002": {
                "fp": {
                    "dbSize": 8192,
                    "dbMtimeMs": ts1_ms,
                    "walSize": 0,
                    "walMtimeMs": 0,
                    "rpcSize": 0,
                    "rpcMtimeMs": 0,
                    "transcriptSize": 2048,
                    "transcriptMtimeMs": ts1_ms,
                },
                "src": "transcript_jsonl",
                "steps": 4,
                "cat": None,
                "sw": False,
                "g": [
                    [ts1_ms, 3, 4, 4, 5, 2, 0, 1000, 500, 0, 100, 0, 0, 0],
                ],
            },
        }

    payload = {
        "schemaVersion": 3,
        "stringPool": string_pool,
        "entries": entries,
    }
    json_path.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")

    in_sum = 0
    out_sum = 0
    cache_read_sum = 0
    cache_write_sum = 0
    thinking_sum = 0
    for ent in entries.values():
        for g in ent.get("g", []):
            in_sum += int(g[7])
            out_sum += int(g[8])
            thinking_sum += int(g[9])
            cache_read_sum += int(g[10])
            cache_write_sum += int(g[11])

    return {
        "entries_count": len(entries),
        "input_tokens": in_sum,
        "output_tokens": out_sum,
        "reasoning_tokens": thinking_sum,
        "cache_read_tokens": cache_read_sum,
        "cache_creation_tokens": cache_write_sum,
        "total_tokens": in_sum + out_sum + thinking_sum + cache_read_sum + cache_write_sum,
    }


def seed_quota_history_db(
    db_path: Path,
    rows: list[dict[str, Any]] | None = None,
    *,
    readonly: bool = False,
) -> dict[str, Any]:
    """Create a synthetic cockpit-tools platform-quota-history-v1.sqlite."""
    db_path.parent.mkdir(parents=True, exist_ok=True)
    if db_path.exists():
        os.chmod(db_path, stat.S_IWRITE | stat.S_IREAD)
        db_path.unlink()

    if rows is None:
        now_ms = int(time.time() * 1000)
        reset_ms = now_ms + 3 * 3600 * 1000
        rows = [
            {
                "platform": "antigravity",
                "account_id": "synthetic-acct-bait-1@example.invalid",  # SYNTHETIC_FIXTURE_ONLY
                "account_created_at": 1700000000000,
                "metric": "claude_quota",
                "label": "Claude 4.5",
                "observed_at": now_ms - 60_000,
                "remaining": 70,
                "reset_at": reset_ms,
            },
            {
                "platform": "antigravity",
                "account_id": "synthetic-acct-bait-1@example.invalid",  # SYNTHETIC_FIXTURE_ONLY
                "account_created_at": 1700000000000,
                "metric": "claude_quota",
                "label": "Claude 4.5",
                "observed_at": now_ms,
                "remaining": 82,
                "reset_at": reset_ms,
            },
            {
                "platform": "codex",
                "account_id": "synthetic-acct-bait-2@example.invalid",  # SYNTHETIC_FIXTURE_ONLY
                "account_created_at": 1700000001000,
                "metric": "weekly_window",
                "label": "Codex 5h",
                "observed_at": now_ms,
                "remaining": 64,
                "reset_at": reset_ms,
            },
        ]

    conn = sqlite3.connect(str(db_path))
    try:
        conn.execute(
            """
            CREATE TABLE quota_observations (
                platform TEXT,
                account_id TEXT,
                account_created_at INTEGER,
                metric TEXT,
                label TEXT,
                observed_at INTEGER,
                remaining INTEGER,
                reset_at INTEGER,
                PRIMARY KEY (platform, account_id, account_created_at, metric, observed_at)
            ) WITHOUT ROWID
            """
        )
        for r in rows:
            conn.execute(
                "INSERT INTO quota_observations VALUES (?,?,?,?,?,?,?,?)",
                (
                    r["platform"],
                    r["account_id"],
                    r["account_created_at"],
                    r["metric"],
                    r["label"],
                    r["observed_at"],
                    r["remaining"],
                    r.get("reset_at"),
                ),
            )
        conn.commit()
    finally:
        conn.close()

    if readonly:
        os.chmod(db_path, stat.S_IREAD)

    return {"observations_count": len(rows)}


def seed_full_usage_sandbox(
    cpa_data_dir: Path,
    cockpit_tools_dir: Path,
    *,
    mirrored_dedup: bool = False,
    readonly_dbs: bool = False,
) -> dict[str, Any]:
    """Seed both EasyCLIProxyAPI and cockpit-tools synthetic usage stores inside sandbox."""
    usage_db_path = cpa_data_dir / "usage-records" / "usage.db"
    agent_db_path = cpa_data_dir / "agent-usage" / "agent_usage.db"
    usage_meta = seed_usage_db(usage_db_path, readonly=readonly_dbs)
    agent_meta = seed_agent_usage_db(agent_db_path, readonly=readonly_dbs)

    if mirrored_dedup:
        # Mirror identical scan-cache and quota DB under both .antigravity_cockpit and .cockpit_tools
        ag_dir = cockpit_tools_dir / ".antigravity_cockpit"
        ct_dir = cockpit_tools_dir / ".cockpit_tools"
        scan_meta = seed_scan_cache_v3(ag_dir / "antigravity_token_usage" / "scan-cache-v3-synth.json")
        seed_scan_cache_v3(ct_dir / "antigravity_token_usage" / "scan-cache-v3-synth.json")
        quota_meta = seed_quota_history_db(ag_dir / "platform-quota-history-v1.sqlite", readonly=readonly_dbs)
        seed_quota_history_db(ct_dir / "platform-quota-history-v1.sqlite", readonly=readonly_dbs)
    else:
        scan_meta = seed_scan_cache_v3(
            cockpit_tools_dir / "antigravity_token_usage" / "scan-cache-v3-synth.json"
        )
        quota_meta = seed_quota_history_db(
            cockpit_tools_dir / "platform-quota-history-v1.sqlite",
            readonly=readonly_dbs,
        )

    return {
        "usage_db": usage_meta,
        "agent_db": agent_meta,
        "scan_cache": scan_meta,
        "quota_db": quota_meta,
        "files": [
            p
            for p in [
                usage_db_path,
                agent_db_path,
                *sorted(cockpit_tools_dir.rglob("*.json")),
                *sorted(cockpit_tools_dir.rglob("*.sqlite")),
            ]
            if p.is_file()
        ],
    }


def snapshot_tree_sha256(root: Path) -> dict[str, dict[str, Any]]:
    snap: dict[str, dict[str, Any]] = {}
    if not root.exists():
        return snap
    for p in sorted(root.rglob("*")):
        rel = p.relative_to(root).as_posix()
        if p.is_file():
            with p.open("rb") as fh:
                digest = hashlib.file_digest(fh, "sha256").hexdigest()
            st = p.stat()
            snap[rel] = {"size": st.st_size, "mtime_ns": st.st_mtime_ns, "sha256": digest}
        elif p.is_dir():
            snap[rel] = {"dir": True}
    return snap


class _ThreadedHTTPServer(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def handle_error(self, request: Any, client_address: Any) -> None:
        _, exc, _ = sys.exc_info()
        if isinstance(exc, (ConnectionAbortedError, ConnectionResetError, BrokenPipeError, OSError)):
            return
        super().handle_error(request, client_address)


class Mock8317Server:
    """Ephemeral stdlib mock of CLIProxyAPI 127.0.0.1:8317 bound to 127.0.0.1:0."""

    VALID_MODES = frozenset(
        {"online", "unauthorized", "not_found", "malformed", "error_500", "slow", "closed"}
    )

    def __init__(self, mode: str = "online", *, slow_delay_s: float = 3.0) -> None:
        if mode not in self.VALID_MODES:
            raise ValueError(f"Unsupported Mock8317Server mode: {mode!r}")
        self.mode = mode
        self.slow_delay_s = slow_delay_s
        self.request_log: list[str] = []
        self._lock = threading.Lock()
        self._active: bool = False
        self._srv: _ThreadedHTTPServer | None = None
        self._thread: threading.Thread | None = None
        self.port: int = 0
        self.queue_items: list[dict[str, Any]] = [
            {"id": "synth-q-1", "model": "gpt-5.4", "tokens": 120},
            {"id": "synth-q-2", "model": "claude-sonnet-4-6", "tokens": 80},
        ]
        self.auth_files: list[dict[str, Any]] = [
            {
                "name": "synthetic-bait-acct@example.invalid.json",  # SYNTHETIC_FIXTURE_ONLY
                "provider": "codex",
                "type": "oauth",
                "status": "active",
                "disabled": False,
                "api_key": "wp-e2e-synthetic-api-key-001",  # SYNTHETIC_FIXTURE_ONLY
                "success": 12,
                "failed": 1,
                "recent_requests": [{"time": "2026-11-26T10:00:00Z", "success": 1, "failed": 0}],
                "quota": {"signals": {}},
            },
            {
                "name": "synthetic-claude-acct@example.invalid.json",  # SYNTHETIC_FIXTURE_ONLY
                "provider": "claude",
                "type": "oauth",
                "status": "active",
                "disabled": False,
                "success": 5,
                "failed": 0,
                "recent_requests": [],
                "quota": {"signals": {}},
            },
        ]

    @property
    def base_url(self) -> str:
        return f"http://127.0.0.1:{self.port}"

    def set_mode(self, mode: str) -> None:
        if mode not in self.VALID_MODES:
            raise ValueError(f"Unsupported Mock8317Server mode: {mode!r}")
        if mode == "closed":
            with self._lock:
                self.mode = mode
            self._stop_http_server()
            return
        with self._lock:
            self.mode = mode
        if self._active and self._srv is None:
            self._start_http_server(self.port)

    def start(self) -> "Mock8317Server":
        self._active = True
        if self.mode == "closed":
            if self.port == 0:
                # Reserve an ephemeral port and close it immediately so connection is refused.
                with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
                    s.bind(("127.0.0.1", 0))
                    self.port = int(s.getsockname()[1])
            return self
        if self._srv is None:
            self._start_http_server(self.port)
        return self

    def _start_http_server(self, bind_port: int) -> None:
        parent = self

        class _Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, fmt: str, *args: Any) -> None:
                return

            def _send(self, status: int, body: bytes, ctype: str = "application/json") -> None:
                try:
                    self.send_response(status)
                    self.send_header("Content-Type", ctype)
                    self.send_header("Content-Length", str(len(body)))
                    self.end_headers()
                    self.wfile.write(body)
                except (ConnectionAbortedError, ConnectionResetError, BrokenPipeError):
                    return

            def do_GET(self) -> None:
                path = self.path.split("?", 1)[0]
                with parent._lock:
                    parent.request_log.append(path)
                    mode = parent.mode
                    delay = parent.slow_delay_s
                    q_items = list(parent.queue_items)
                    a_files = list(parent.auth_files)

                if mode == "slow":
                    time.sleep(delay)
                elif mode == "unauthorized" and path != "/healthz":
                    self._send(401, json.dumps({"error": "unauthorized"}).encode("utf-8"))
                    return
                elif mode == "not_found":
                    self._send(404, json.dumps({"error": "not found"}).encode("utf-8"))
                    return
                elif mode == "error_500":
                    self._send(500, json.dumps({"error": "internal error"}).encode("utf-8"))
                    return
                elif mode == "malformed":
                    self._send(200, b"{not-valid-json!!!")
                    return

                if path == "/healthz":
                    self._send(200, json.dumps({"status": "ok"}).encode("utf-8"))
                elif path == "/":
                    self._send(
                        200,
                        json.dumps({"endpoints": ["/healthz"], "message": "CLI Proxy API Server"}).encode("utf-8"),
                    )
                elif path == "/v0/management/usage-statistics-enabled":
                    self._send(200, json.dumps({"usage-statistics-enabled": True}).encode("utf-8"))
                elif path == "/v0/management/usage-queue":
                    self._send(200, json.dumps(q_items).encode("utf-8"))
                elif path == "/v0/management/auth-files":
                    self._send(
                        200,
                        json.dumps({"files": a_files, "observed_at": "2026-11-26T12:00:00Z"}).encode("utf-8"),
                    )
                else:
                    # /v0/management/usage was removed in v6.10.0+ -> 404
                    self._send(404, json.dumps({"error": "endpoint removed"}).encode("utf-8"))

        self._srv = _ThreadedHTTPServer(("127.0.0.1", bind_port), _Handler)
        self.port = int(self._srv.server_address[1])
        self._thread = threading.Thread(target=self._srv.serve_forever, daemon=True)
        self._thread.start()

    def _stop_http_server(self) -> None:
        if self._srv is not None:
            try:
                self._srv.shutdown()
            except Exception:
                pass
            try:
                self._srv.server_close()
            except Exception:
                pass
            self._srv = None
        if self._thread is not None:
            self._thread.join(timeout=2.0)
            self._thread = None

    def stop(self) -> None:
        self._active = False
        self._stop_http_server()

    def __enter__(self) -> "Mock8317Server":
        return self.start()

    def __exit__(self, exc_type: Any, exc: Any, tb: Any) -> None:
        self.stop()
