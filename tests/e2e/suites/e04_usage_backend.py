"""E04 (F4): Read-only external usage & token aggregation + decoupling/PII tests (Tier 1 & Tier 2)."""

from __future__ import annotations

import json
import sqlite3
import subprocess
import sys
import time
from typing import TYPE_CHECKING

from lib.audit_helpers import scan_text_decoupling, scan_text_secrets
from lib.clients import HttpClient
from lib.config import TestCase
from lib.usage_fixtures import (
    Mock8317Server,
    seed_agent_usage_db,
    seed_full_usage_sandbox,
    seed_quota_history_db,
    seed_scan_cache_v3,
    seed_usage_db,
    snapshot_tree_sha256,
)

from .common import assert_ok, ensure_sandbox_hub, unwrap_obj

if TYPE_CHECKING:
    from lib.sandbox import TestContext


# ---------------------------------------------------------------------------
# Tier 1 — Happy Path (5 tests)
# ---------------------------------------------------------------------------


def t1_e04_01(ctx: TestContext) -> None:
    """[F4] Read-only EasyCLIProxyAPI usage.db & agent_usage.db aggregation matches seeded totals."""
    ws = ctx.clone_workspace(init_git=False)
    u_meta = seed_usage_db(ws.cpa_data_dir / "usage-records" / "usage.db")
    a_meta = seed_agent_usage_db(ws.cpa_data_dir / "agent-usage" / "agent_usage.db")

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    resp = hub.get("/api/v1/usage/summary?days=30")
    assert_ok(resp, (200,), "usage summary cpa")
    summary = unwrap_obj(resp.json_data)

    cpa_src = summary.get("sources", {}).get("easy_cli_proxy", {})
    assert cpa_src.get("available") is True, f"Expected easy_cli_proxy available: {summary!r}"
    assert int(cpa_src.get("db_events_count", 0)) == u_meta["events_count"]
    assert cpa_src.get("agent_usage_available") is True

    totals = summary.get("totals", {})
    assert int(totals.get("total_requests", 0)) >= u_meta["events_count"]
    assert int(totals.get("failed_requests", -1)) == u_meta["failed_requests"]
    assert int(totals.get("total_tokens", 0)) >= u_meta["total_tokens"]
    assert float(totals.get("estimated_cost_usd", 0.0)) > 0.0
    assert len(summary.get("daily", [])) >= 1
    assert len(summary.get("by_provider", [])) >= 1
    assert len(summary.get("by_model", [])) >= 2
    assert a_meta["daily_rows"] >= 2


def t1_e04_02(ctx: TestContext) -> None:
    """[F4] Read-only cockpit-tools scan-cache-v3 & platform-quota-history-v1 aggregation."""
    ws = ctx.clone_workspace(init_git=False)
    scan_meta = seed_scan_cache_v3(
        ws.cockpit_tools_dir / "antigravity_token_usage" / "scan-cache-v3-synth.json"
    )
    quota_meta = seed_quota_history_db(
        ws.cockpit_tools_dir / "platform-quota-history-v1.sqlite"
    )

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    resp = hub.get("/api/v1/usage/summary?days=30")
    assert_ok(resp, (200,), "usage summary cockpit")
    summary = unwrap_obj(resp.json_data)

    ct_src = summary.get("sources", {}).get("cockpit_tools", {})
    assert ct_src.get("available") is True, f"Expected cockpit_tools available: {summary!r}"
    assert int(ct_src.get("token_cache_entries", 0)) == scan_meta["entries_count"]
    assert int(ct_src.get("quota_observations_count", 0)) >= quota_meta["observations_count"]
    quotas = summary.get("quotas", [])
    assert len(quotas) >= 2, f"Expected latest quota observations: {quotas!r}"
    assert int(summary.get("totals", {}).get("total_tokens", 0)) >= scan_meta["total_tokens"]


def t1_e04_03(ctx: TestContext) -> None:
    """[F4] Live Mock8317Server HTTP probe reports live_8317_online, queue length & auth count."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)

    with Mock8317Server(mode="online") as mock8317:
        hub = HttpClient(
            ensure_sandbox_hub(ctx, ws, cpa_usage_url=mock8317.base_url),
            timeout=ctx.config.timeout_s,
        )
        resp = hub.get("/api/v1/usage/summary?days=30")
        assert_ok(resp, (200,), "usage summary live 8317")
        summary = unwrap_obj(resp.json_data)
        cpa_src = summary.get("sources", {}).get("easy_cli_proxy", {})
        assert cpa_src.get("live_8317_online") is True, f"Expected live_8317_online=True: {cpa_src!r}"
        assert int(cpa_src.get("live_queue_len", -1)) == len(mock8317.queue_items)
        assert int(cpa_src.get("live_auth_count", -1)) == len(mock8317.auth_files)


def t1_e04_04(ctx: TestContext) -> None:
    """[F4] Zero writes and zero WAL/SHM sidecars created on external DBs and JSON files."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir, readonly_dbs=True)

    cpa_before = snapshot_tree_sha256(ws.cpa_data_dir)
    ct_before = snapshot_tree_sha256(ws.cockpit_tools_dir)

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    for _ in range(3):
        assert_ok(hub.get("/api/v1/usage/summary?days=30"), (200,), "repeated usage summary")

    cpa_after = snapshot_tree_sha256(ws.cpa_data_dir)
    ct_after = snapshot_tree_sha256(ws.cockpit_tools_dir)
    assert cpa_before == cpa_after, f"CPA dir mutated or sidecar created: {cpa_before} vs {cpa_after}"
    assert ct_before == ct_after, f"Cockpit dir mutated or sidecar created: {ct_before} vs {ct_after}"


def t1_e04_05(ctx: TestContext) -> None:
    """[F4] scripts/check_decoupling.py --json passes while retaining LLM/proxy/secret rules."""
    proc = subprocess.run(
        [sys.executable, str(ctx.config.repo_root / "scripts" / "check_decoupling.py"), "--json"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    assert proc.returncode == 0, f"check_decoupling.py failed: {proc.stdout}\n{proc.stderr}"
    payload = json.loads(proc.stdout)
    assert payload.get("passed") is True and payload.get("violations") == [], f"Unexpected violations: {payload!r}"

    # Ensure core decoupling & secret rules remain active
    bad_llm = "https://api." + "openai.com/v1"
    assert len(scan_text_decoupling(f'let u = "{bad_llm}";\n', "probe.rs")) == 1
    assert len(scan_text_decoupling('let p = "HTTP_PROXY";\n', "probe.rs")) == 1
    fake_pat = "ghp_" + "Z" * 24
    assert len(scan_text_secrets(f"tok={fake_pat}\n", "probe.txt")) == 1


# ---------------------------------------------------------------------------
# Tier 2 — Boundary, Error & Security Cases (5 tests)
# ---------------------------------------------------------------------------


def t2_e04_01(ctx: TestContext) -> None:
    """[F4] Strict zero PII/credential leakage from usage.db, quota DB, and Mock8317Server."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)

    # Inject secret-shaped tokens into non-credential columns to verify sanitize_non_pii_name (Queued #3)
    gh_tok = "ghp_" + "1234567890abcdef1234567890abcdef"
    sk_tok = "sk-ant-" + "api03-SECRET_MODEL_KEY_999"
    aws_tok = "AKIA" + "IOSFODNN7EXAMPLE"
    jwt_tok = "eyJ" + "hbGciOiJIUzI1NiJ9." + "eyJzdWIiOiIxIn0.sig12345"
    bearer_tok = "Bearer " + jwt_tok
    now_ms = int(time.time() * 1000)

    u_conn = sqlite3.connect(str(ws.cpa_data_dir / "usage-records" / "usage.db"))
    try:
        u_conn.execute(
            "INSERT INTO usage_events (id, timestamp_ms, local_hour, failed, canceled, provider, model, input_tokens, output_tokens, total_tokens) VALUES (901, ?, '2026-11-26 10', 0, 0, ?, ?, 10, 10, 20)",
            (now_ms, aws_tok, gh_tok),
        )
        u_conn.commit()
    finally:
        u_conn.close()

    a_conn = sqlite3.connect(str(ws.cpa_data_dir / "agent-usage" / "agent_usage.db"))
    try:
        a_conn.execute(
            "INSERT INTO agent_usage_daily (file_key, source, day, model, input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens, reasoning_tokens, total_tokens, samples) VALUES ('k-secret', ?, '2026-11-26', ?, 10, 10, 0, 0, 0, 20, 1)",
            (bearer_tok, sk_tok),
        )
        a_conn.commit()
    finally:
        a_conn.close()

    with Mock8317Server(mode="online") as mock8317:
        hub = HttpClient(
            ensure_sandbox_hub(ctx, ws, cpa_usage_url=mock8317.base_url),
            timeout=ctx.config.timeout_s,
        )
        resp = hub.get("/api/v1/usage/summary?days=30")
        assert_ok(resp, (200,), "usage PII scrub check")
        logs = ctx.hub_proc.read_logs(tail_chars=8000) if ctx.hub_proc else ""
        combined = f"{resp.text}\n{logs}"
        forbidden_tokens = [
            "example.invalid",
            "synthetic-alice",
            "synthetic-bob",
            "synthetic-acct-bait",
            "synthetic-bait-acct",
            "wp-e2e-synthetic-display",
            "wp-e2e-synthetic-api-key",
            "203.0.113.",
            "auth-idx-synthetic",
            "management-secret-key",
            "api_key_hash",
            "api_key_display",
            "client_ip",
            gh_tok,
            sk_tok,
            aws_tok,
            jwt_tok,
        ]
        for tok in forbidden_tokens:
            assert tok not in combined, f"PII/credential leak token {tok!r} found in response/logs!"


def t2_e04_02(ctx: TestContext) -> None:
    """[F4] Mirrored .antigravity_cockpit & .cockpit_tools trees are deduplicated (1x not 2x)."""
    ws = ctx.clone_workspace(init_git=False)
    ag_dir = ws.cockpit_tools_dir / ".antigravity_cockpit"
    ct_dir = ws.cockpit_tools_dir / ".cockpit_tools"
    scan_meta = seed_scan_cache_v3(ag_dir / "antigravity_token_usage" / "scan-cache-v3-synth.json")
    seed_scan_cache_v3(ct_dir / "antigravity_token_usage" / "scan-cache-v3-synth.json")
    quota_meta = seed_quota_history_db(ag_dir / "platform-quota-history-v1.sqlite")
    seed_quota_history_db(ct_dir / "platform-quota-history-v1.sqlite")

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    resp = hub.get("/api/v1/usage/summary?days=30")
    assert_ok(resp, (200,), "mirrored cockpit dedup")
    summary = unwrap_obj(resp.json_data)

    ct_src = summary.get("sources", {}).get("cockpit_tools", {})
    assert int(ct_src.get("token_cache_entries", 0)) == scan_meta["entries_count"], (
        f"Mirrored scan-cache was double-counted: {ct_src!r}"
    )
    assert int(summary.get("totals", {}).get("total_tokens", 0)) == scan_meta["total_tokens"], (
        f"Mirrored scan-cache tokens doubled: expected {scan_meta['total_tokens']}, got {summary['totals']!r}"
    )
    assert int(ct_src.get("quota_observations_count", 0)) == quota_meta["observations_count"], (
        f"Mirrored quota observations doubled: {ct_src!r}"
    )


def t2_e04_03(ctx: TestContext) -> None:
    """[F4] Missing, 0-byte, corrupt JSON, and incomplete SQLite tables return 200 without crashing."""
    ws = ctx.clone_workspace(init_git=False)
    # 1) All empty
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    r_empty = hub.get("/api/v1/usage/summary?days=30")
    assert_ok(r_empty, (200,), "empty external usage dirs")
    s_empty = unwrap_obj(r_empty.json_data)
    assert s_empty["sources"]["easy_cli_proxy"]["available"] is False
    assert s_empty["sources"]["cockpit_tools"]["available"] is False

    # 2) Corrupt 0-byte usage.db + invalid JSON + incomplete agent_usage.db
    u_path = ws.cpa_data_dir / "usage-records" / "usage.db"
    u_path.parent.mkdir(parents=True, exist_ok=True)
    u_path.write_bytes(b"")
    a_path = ws.cpa_data_dir / "agent-usage" / "agent_usage.db"
    a_path.parent.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(str(a_path))
    conn.execute("CREATE TABLE unrelated (k TEXT)")
    conn.close()
    bad_json = ws.cockpit_tools_dir / "antigravity_token_usage" / "scan-cache-v3-bad.json"
    bad_json.parent.mkdir(parents=True, exist_ok=True)
    bad_json.write_text("{corrupt-json", encoding="utf-8")

    r_corrupt = hub.get("/api/v1/usage/summary?days=30")
    assert_ok(r_corrupt, (200,), "corrupt external usage files")

    # N1: Multi-byte localized date strings ('2026年11月26日') must NEVER trigger UTF-8 slice panic
    seed_usage_db(
        u_path,
        events=[
            {
                "id": 1,
                "timestamp": None,
                "timestamp_ms": None,
                "local_hour": "2026年11月26日 10时",
                "provider": "openai",
                "model": "gpt-4o",
                "input_tokens": 100,
                "output_tokens": 50,
                "total_tokens": 150,
            }
        ],
    )
    seed_agent_usage_db(
        a_path,
        daily_rows=[
            {
                "file_key": "k-mb-date",
                "source": "codex",
                "day": "2026年11月26日",
                "model": "gpt-4o",
                "input_tokens": 200,
                "output_tokens": 100,
                "cache_read_tokens": 0,
                "cache_creation_tokens": 0,
                "reasoning_tokens": 0,
                "total_tokens": 300,
                "samples": 1,
            }
        ],
    )
    for q in ("days=30", "days=all"):
        r_mb = hub.get(f"/api/v1/usage/summary?{q}")
        assert_ok(r_mb, (200,), f"multibyte localized date ({q})")


def t2_e04_04(ctx: TestContext) -> None:
    """[F4] Mock8317Server 401, 404, 500, slow timeout, and closed port never fail /api/v1/usage/summary."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)

    with Mock8317Server(mode="unauthorized", slow_delay_s=4.0) as mock8317:
        hub = HttpClient(
            ensure_sandbox_hub(ctx, ws, cpa_usage_url=mock8317.base_url),
            timeout=ctx.config.timeout_s,
        )
        for mode in ("unauthorized", "not_found", "error_500", "malformed", "slow", "closed"):
            mock8317.set_mode(mode)
            t0 = time.perf_counter()
            resp = hub.get("/api/v1/usage/summary?days=30")
            elapsed = time.perf_counter() - t0
            assert_ok(resp, (200,), f"mock8317 mode={mode}")
            assert elapsed < 3.5, f"mode={mode} blocked too long ({elapsed:.2f}s)"
            summary = unwrap_obj(resp.json_data)
            assert summary["sources"]["easy_cli_proxy"]["available"] is True
            assert summary["sources"]["easy_cli_proxy"]["live_8317_online"] is False


def t2_e04_05(ctx: TestContext) -> None:
    """[F4] Boundary days params (0/1/365/9999/abc) and active SQLite WAL write lock tolerance."""
    ws = ctx.clone_workspace(init_git=False)
    u_path = ws.cpa_data_dir / "usage-records" / "usage.db"
    seed_usage_db(u_path, wal_mode=True)

    # Hold an open read/write transaction while wp-hub reads ?mode=ro
    lock_conn = sqlite3.connect(str(u_path), timeout=5.0)
    try:
        lock_conn.execute("BEGIN IMMEDIATE")
        lock_conn.execute("UPDATE usage_events SET latency_ms = latency_ms WHERE id = 1")

        hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
        for q in ("days=1", "days=365", "days=0", "days=9999", "days=abc"):
            resp = hub.get(f"/api/v1/usage/summary?{q}")
            assert resp.status in (200, 400, 422), (
                f"Unexpected status for {q}: {resp.status} {resp.text}"
            )
        lock_conn.rollback()
    finally:
        lock_conn.close()


def get_tier1_tests() -> list[TestCase]:
    return [
        TestCase("T1-E04-01", 1, "E04", "[F4] Read-only EasyCLIProxyAPI usage.db & agent_usage.db aggregation", ["hub", "workspace"], t1_e04_01),
        TestCase("T1-E04-02", 1, "E04", "[F4] Read-only cockpit-tools scan-cache-v3 & quota-history aggregation", ["hub", "workspace"], t1_e04_02),
        TestCase("T1-E04-03", 1, "E04", "[F4] Live Mock8317Server online probe populates queue & auth counts", ["hub", "workspace"], t1_e04_03),
        TestCase("T1-E04-04", 1, "E04", "[F4] Zero writes and zero WAL/SHM sidecar mutation on external DBs", ["hub", "workspace"], t1_e04_04),
        TestCase("T1-E04-05", 1, "E04", "[F4] scripts/check_decoupling.py compliance with secret/LLM/proxy rules", [], t1_e04_05),
    ]


def get_tier2_tests() -> list[TestCase]:
    return [
        TestCase("T2-E04-01", 2, "E04", "[F4] Strict zero PII/credential leakage across DB, JSON & Mock8317", ["hub", "workspace"], t2_e04_01),
        TestCase("T2-E04-02", 2, "E04", "[F4] Deduplication of mirrored .antigravity_cockpit & .cockpit_tools stores", ["hub", "workspace"], t2_e04_02),
        TestCase("T2-E04-03", 2, "E04", "[F4] Missing, 0-byte, and corrupt external DB/JSON resilience", ["hub", "workspace"], t2_e04_03),
        TestCase("T2-E04-04", 2, "E04", "[F4] Mock8317Server 401/404/500/slow/closed non-blocking degradation", ["hub", "workspace"], t2_e04_04),
        TestCase("T2-E04-05", 2, "E04", "[F4] Boundary days params & active SQLite WAL write lock tolerance", ["hub", "workspace"], t2_e04_05),
    ]
