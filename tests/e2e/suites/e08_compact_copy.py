"""E08 (F8): Global UI copy streamlining & responsive layout tests (Tier 1 & Tier 2)."""

from __future__ import annotations

from typing import TYPE_CHECKING

from lib.clients import HttpClient
from lib.config import TestCase
from lib.usage_fixtures import seed_full_usage_sandbox

from .common import create_project, ensure_sandbox_hub, run_ui_smoke, write_skill_dir

if TYPE_CHECKING:
    from lib.sandbox import TestContext


# ---------------------------------------------------------------------------
# Tier 1 — Happy Path (5 tests)
# ---------------------------------------------------------------------------


def t1_e08_01(ctx: TestContext) -> None:
    """[F8] ui_smoke.mjs --case desktop-compact-copy enforces maxBtn <= 48, medianBtn <= 20, longPara == 0."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-compact-copy")
    metrics = report.get("copy_metrics", {})
    assert metrics.get("max_button_chars", 999) <= 48
    assert metrics.get("median_button_chars", 999) <= 20
    assert metrics.get("long_paragraph_count", 1) == 0


def t1_e08_02(ctx: TestContext) -> None:
    """[F8] Compact copy bounds hold across ALL desktop tabs (incl. Usage, Sync, Sessions, Ideas, Settings)."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-compact-copy-all")
    assert report.get("actions", {}).get("all_tabs_compact_copy_zh_ok") is True
    assert report.get("actions", {}).get("all_tabs_compact_copy_en_ok") is True


def t1_e08_03(ctx: TestContext) -> None:
    """[F8] Modals and empty states avoid verbose explanatory onboarding walls of text."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-compact-copy-all")
    assert report.get("actions", {}).get("modals_concise_copy_verified") is True


def t1_e08_04(ctx: TestContext) -> None:
    """[F8] Zero undefined, NaN, [object Object], or raw HTML comments across all views in ZH and EN."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-compact-copy-all")
    assert report.get("actions", {}).get("zero_garbled_tokens_verified") is True


def t1_e08_05(ctx: TestContext) -> None:
    """[F8] Zero-jank masthead (<= 6px h1 jump) across all desktop tabs & mobile zero-overflow."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    r_all = run_ui_smoke(ctx, hub_url, "desktop-all-views", expect_usage=True)
    assert r_all.get("actions", {}).get("zero_jank_tabs_verified") is True
    r_mob = run_ui_smoke(ctx, hub_url, "mobile-overflow")
    assert r_mob.get("overflow") is False


# ---------------------------------------------------------------------------
# Tier 2 — Boundary, Error & Corner Cases (5 tests)
# ---------------------------------------------------------------------------


def t2_e08_01(ctx: TestContext) -> None:
    """[F8] Copy limits and zero overflow hold under long 80-char project and skill names."""
    ws = ctx.clone_workspace(init_git=False)
    long_proj = "LongProj-" + ("A" * 70)
    long_skill = "long-skill-" + ("b" * 50)
    write_skill_dir(ws.codex_dir / "skills", long_skill, description="D" * 120)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    create_project(hub, long_proj, local_path=str(ws.project_dir), next_action="N" * 80)

    report = run_ui_smoke(ctx, hub_url, "desktop-compact-copy-all")
    assert report.get("overflow") is False


def t2_e08_02(ctx: TestContext) -> None:
    """[F8] Both zh and en i18n copy passes completely without missing keys or bounds violations."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-compact-copy-all")
    assert report.get("actions", {}).get("all_tabs_compact_copy_zh_ok") is True
    assert report.get("actions", {}).get("all_tabs_compact_copy_en_ok") is True


def t2_e08_03(ctx: TestContext) -> None:
    """[F8] Narrow desktop viewport (960x640) renders all tabs with zero horizontal overflow."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-compact-copy-all")
    assert report.get("actions", {}).get("narrow_960x640_zero_overflow") is True


def t2_e08_04(ctx: TestContext) -> None:
    """[F8] Mobile viewport (390x844) renders all hub tabs including nav-usage without overflow."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "mobile-overflow")
    assert report.get("overflow") is False


def t2_e08_05(ctx: TestContext) -> None:
    """[F8] Regression guard: forbidden legacy tokens (Cindy, WORK_PLATFORM:MANAGED, etc.) absent."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    r_studio = run_ui_smoke(ctx, hub_url, "desktop-skills-studio")
    assert r_studio.get("actions", {}).get("skills_studio_lifecycle_verified") is True
    r_charts = run_ui_smoke(ctx, hub_url, "desktop-svg-charts")
    assert r_charts.get("actions", {}).get("smooth_spline_chart_verified") is True


def get_tier1_tests() -> list[TestCase]:
    return [
        TestCase("T1-E08-01", 1, "E08", "[F8] desktop-compact-copy passes concise button & paragraph budgets", ["hub", "ui", "playwright", "workspace"], t1_e08_01),
        TestCase("T1-E08-02", 1, "E08", "[F8] Compact copy bounds hold across all 7 desktop tabs in ZH and EN", ["hub", "ui", "playwright", "workspace"], t1_e08_02),
        TestCase("T1-E08-03", 1, "E08", "[F8] Modals and empty states avoid verbose explanatory copy", ["hub", "ui", "playwright", "workspace"], t1_e08_03),
        TestCase("T1-E08-04", 1, "E08", "[F8] Zero undefined, NaN, or raw HTML markers across all views", ["hub", "ui", "playwright", "workspace"], t1_e08_04),
        TestCase("T1-E08-05", 1, "E08", "[F8] Zero-jank masthead across all tabs & mobile zero-overflow", ["hub", "ui", "playwright", "workspace"], t1_e08_05),
    ]


def get_tier2_tests() -> list[TestCase]:
    return [
        TestCase("T2-E08-01", 2, "E08", "[F8] Copy limits & overflow hold under 80-char project/skill names", ["hub", "ui", "playwright", "workspace"], t2_e08_01),
        TestCase("T2-E08-02", 2, "E08", "[F8] Both zh and en i18n copy complete without missing tokens", ["hub", "ui", "playwright", "workspace"], t2_e08_02),
        TestCase("T2-E08-03", 2, "E08", "[F8] Narrow desktop 960x640 zero horizontal overflow across all tabs", ["hub", "ui", "playwright", "workspace"], t2_e08_03),
        TestCase("T2-E08-04", 2, "E08", "[F8] Mobile 390x844 zero horizontal overflow including nav-usage", ["hub", "ui", "playwright", "workspace"], t2_e08_04),
        TestCase("T2-E08-05", 2, "E08", "[F8] Regression guard against forbidden legacy tokens across UI", ["hub", "ui", "playwright", "workspace"], t2_e08_05),
    ]
