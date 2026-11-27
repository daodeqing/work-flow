"""E05 (F5): Topbar standalone Usage tab & charts UI tests (Tier 1 & Tier 2)."""

from __future__ import annotations

import time
from typing import TYPE_CHECKING

from lib.config import TestCase
from lib.usage_fixtures import (
    Mock8317Server,
    seed_full_usage_sandbox,
    seed_quota_history_db,
    seed_usage_db,
)

from .common import ensure_sandbox_hub, run_ui_smoke

if TYPE_CHECKING:
    from lib.sandbox import TestContext


# ---------------------------------------------------------------------------
# Tier 1 — Happy Path (5 tests)
# ---------------------------------------------------------------------------


def t1_e05_01(ctx: TestContext) -> None:
    """[F5] Topbar nav-usage tab renders UsageView without adding any account."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)

    with Mock8317Server(mode="online") as mock8317:
        hub_url = ensure_sandbox_hub(ctx, ws, cpa_usage_url=mock8317.base_url)
        report = run_ui_smoke(ctx, hub_url, "desktop-usage-tab")
        assert report.get("actions", {}).get("usage_tab_mounted") is True


def t1_e05_02(ctx: TestContext) -> None:
    """[F5] UsageView renders summary KPIs and >= 1 meaningful SVG chart with numeric fidelity."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)

    with Mock8317Server(mode="online") as mock8317:
        hub_url = ensure_sandbox_hub(ctx, ws, cpa_usage_url=mock8317.base_url)
        report = run_ui_smoke(ctx, hub_url, "desktop-usage-tab")
        assert report.get("svg_count", 0) >= 1, f"Expected >= 1 SVG chart in UsageView: {report!r}"
        assert report.get("actions", {}).get("usage_kpis_verified") is True


def t1_e05_03(ctx: TestContext) -> None:
    """[F5] UsageView renders provider/model breakdown & quota progress bars matching API."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)

    with Mock8317Server(mode="online") as mock8317:
        hub_url = ensure_sandbox_hub(ctx, ws, cpa_usage_url=mock8317.base_url)
        report = run_ui_smoke(ctx, hub_url, "desktop-usage-tab")
        acts = report.get("actions", {})
        assert acts.get("usage_models_rendered") is True
        assert acts.get("usage_quotas_rendered") is True
        assert acts.get("zero_pii_in_usage_dom") is True


def t1_e05_04(ctx: TestContext) -> None:
    """[F5] UsageView degrades gracefully without errors when Mock8317Server is offline/closed."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)

    with Mock8317Server(mode="closed") as mock8317:
        hub_url = ensure_sandbox_hub(ctx, ws, cpa_usage_url=mock8317.base_url)
        report = run_ui_smoke(ctx, hub_url, "desktop-usage-tab")
        assert report.get("actions", {}).get("usage_tab_mounted") is True
        assert report.get("actions", {}).get("usage_kpis_verified") is True


def t1_e05_05(ctx: TestContext) -> None:
    """[F5] UsageView window selector (7d/30d) and bilingual toggle update cleanly without overflow."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)

    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-usage-tab")
    acts = report.get("actions", {})
    assert acts.get("usage_window_toggle_verified") is True
    assert acts.get("usage_bilingual_verified") is True
    assert report.get("overflow") is False


# ---------------------------------------------------------------------------
# Tier 2 — Boundary, Error & Corner Cases (5 tests)
# ---------------------------------------------------------------------------


def t2_e05_01(ctx: TestContext) -> None:
    """[F5] Zero-data empty state on UsageView renders cleanly with zero NaN/undefined/4xx/5xx."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(
        ctx,
        hub_url,
        "desktop-usage-tab",
        extra_args=["--allow-empty-usage"],
    )
    assert report.get("actions", {}).get("usage_tab_mounted") is True
    assert report.get("failed_requests", []) == []


def t2_e05_02(ctx: TestContext) -> None:
    """[F5] Mock8317Server 401 unauthorized shows static stats cleanly without UI crash/error toast."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)

    with Mock8317Server(mode="unauthorized") as mock8317:
        hub_url = ensure_sandbox_hub(ctx, ws, cpa_usage_url=mock8317.base_url)
        report = run_ui_smoke(ctx, hub_url, "desktop-usage-tab")
        assert report.get("actions", {}).get("usage_kpis_verified") is True
        assert report.get("failed_requests", []) == []


def t2_e05_03(ctx: TestContext) -> None:
    """[F5] Extreme token magnitudes (9,999,999,999) and long model names render without overflow."""
    ws = ctx.clone_workspace(init_git=False)
    now_ms = int(time.time() * 1000)
    seed_usage_db(
        ws.cpa_data_dir / "usage-records" / "usage.db",
        events=[
            {
                "id": 1,
                "timestamp": "2026-11-26T10:00:00Z",
                "timestamp_ms": now_ms - 3600_000,
                "local_hour": "2026-11-26 10",
                "provider": "openai",
                "model": "very-long-unspaced-synthetic-model-identifier-" + ("x" * 64),
                "input_tokens": 5_000_000_000,
                "output_tokens": 4_999_999_999,
                "total_tokens": 9_999_999_999,
            }
        ],
    )
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-usage-tab")
    assert report.get("overflow") is False


def t2_e05_04(ctx: TestContext) -> None:
    """[F5] Boundary quotas (remaining=0, remaining=100, reset_at=null) render without Invalid Date."""
    ws = ctx.clone_workspace(init_git=False)
    now_ms = int(time.time() * 1000)
    seed_quota_history_db(
        ws.cockpit_tools_dir / "platform-quota-history-v1.sqlite",
        rows=[
            {
                "platform": "antigravity",
                "account_id": "synthetic-zero@example.invalid",  # SYNTHETIC_FIXTURE_ONLY
                "account_created_at": 1700000000000,
                "metric": "exhausted_bucket",
                "label": "Zero Quota",
                "observed_at": now_ms,
                "remaining": 0,
                "reset_at": None,
            },
            {
                "platform": "codex",
                "account_id": "synthetic-full@example.invalid",  # SYNTHETIC_FIXTURE_ONLY
                "account_created_at": 1700000001000,
                "metric": "full_bucket",
                "label": "Full Quota",
                "observed_at": now_ms,
                "remaining": 100,
                "reset_at": now_ms + 3600_000,
            },
        ],
    )
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(
        ctx,
        hub_url,
        "desktop-usage-tab",
        extra_args=["--allow-empty-usage"],
    )
    assert report.get("actions", {}).get("usage_tab_mounted") is True
    assert report.get("actions", {}).get("usage_quotas_rendered") is True
    assert report.get("overflow") is False


def t2_e05_05(ctx: TestContext) -> None:
    """[F5] Rapid switching between nav-usage and nav-analytics triggers zero console/page errors."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)

    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-usage-tab")
    assert report.get("actions", {}).get("usage_rapid_switch_verified") is True


def get_tier1_tests() -> list[TestCase]:
    return [
        TestCase("T1-E05-01", 1, "E05", "[F5] Topbar nav-usage tab renders UsageView with zero accounts", ["hub", "ui", "playwright", "workspace"], t1_e05_01),
        TestCase("T1-E05-02", 1, "E05", "[F5] UsageView KPI cards and SVG charts render cleanly", ["hub", "ui", "playwright", "workspace"], t1_e05_02),
        TestCase("T1-E05-03", 1, "E05", "[F5] UsageView provider/model breakdown & quota progress bars render", ["hub", "ui", "playwright", "workspace"], t1_e05_03),
        TestCase("T1-E05-04", 1, "E05", "[F5] UsageView renders gracefully when Mock8317Server is offline", ["hub", "ui", "playwright", "workspace"], t1_e05_04),
        TestCase("T1-E05-05", 1, "E05", "[F5] UsageView window selector & bilingual toggle without overflow", ["hub", "ui", "playwright", "workspace"], t1_e05_05),
    ]


def get_tier2_tests() -> list[TestCase]:
    return [
        TestCase("T2-E05-01", 2, "E05", "[F5] Zero-data empty state on UsageView renders cleanly", ["hub", "ui", "playwright", "workspace"], t2_e05_01),
        TestCase("T2-E05-02", 2, "E05", "[F5] Mock8317Server 401 unauthorized shows static stats cleanly in UI", ["hub", "ui", "playwright", "workspace"], t2_e05_02),
        TestCase("T2-E05-03", 2, "E05", "[F5] Extreme token magnitudes & long model names avoid UI overflow", ["hub", "ui", "playwright", "workspace"], t2_e05_03),
        TestCase("T2-E05-04", 2, "E05", "[F5] Quota 0%/100% and null reset_at render cleanly", ["hub", "ui", "playwright", "workspace"], t2_e05_04),
        TestCase("T2-E05-05", 2, "E05", "[F5] Rapid switching in/out of nav-usage triggers zero errors", ["hub", "ui", "playwright", "workspace"], t2_e05_05),
    ]
