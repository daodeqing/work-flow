"""W06 (F11, F12): Global plain-language bilingual copy, compact layout & low-overhead UI gates."""

from __future__ import annotations

from typing import TYPE_CHECKING

from lib.audit_helpers import scan_decoupling, scan_secrets
from lib.clients import HttpClient
from lib.config import TestCase
from lib.usage_fixtures import seed_full_usage_sandbox

from .common import create_project, create_workflow, ensure_sandbox_hub, run_ui_smoke

if TYPE_CHECKING:
    from lib.sandbox import TestContext


# ---------------------------------------------------------------------------
# Tier 1 — Happy Path (5 tests)
# ---------------------------------------------------------------------------


def t1_w06_01(ctx: TestContext) -> None:
    """[W06] All 6 topbar views & all AdvisorView sub-tabs pass compact copy budgets in ZH."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-advisor-all-subtabs", timeout_s=120.0)
    acts = report.get("actions", {})
    assert acts.get("advisor_all_subtabs_zh_ok") is True
    assert acts.get("legacy_pipeline_jargon_absent") is True
    assert acts.get("zero_garbled_tokens_verified") is True


def t1_w06_02(ctx: TestContext) -> None:
    """[W06] Bilingual zh <-> en toggle switches AdvisorView & global UI cleanly without garbled tokens."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-advisor-all-subtabs", timeout_s=120.0)
    acts = report.get("actions", {})
    assert acts.get("advisor_all_subtabs_en_ok") is True
    assert acts.get("bilingual_advisor_switch_ok") is True


def t1_w06_03(ctx: TestContext) -> None:
    """[W06] AdvisorDrawer (Ctrl+J), QuickIdeaModal (Ctrl+I), CommandPalette & modals pass copy & Escape."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    r_copy = run_ui_smoke(ctx, hub_url, "desktop-compact-copy-all", timeout_s=120.0)
    acts = r_copy.get("actions", {})
    assert acts.get("modals_concise_copy_verified") is True
    assert acts.get("advisor_drawer_and_hud_verified") is True


def t1_w06_04(ctx: TestContext) -> None:
    """[W06] Low-overhead audit across nav-advisor & advisor-tab-pipeline (0 blur, 0 feDropShadow, 0 polling)."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-low-overhead-audit", timeout_s=120.0)
    acts = report.get("actions", {})
    assert acts.get("advisor_pipeline_low_overhead_verified") is True
    assert acts.get("advisor_pipeline_zero_idle_polling") is True


def t1_w06_05(ctx: TestContext) -> None:
    """[W06] Brand icons, SVGs & motion transitions across nav-advisor, Workflow Studio & ECPA pass."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    create_project(hub, "W06 Icon Motion Proj", local_path=str(ws.project_dir))
    r_icons = run_ui_smoke(ctx, hub_url, "icons-brand-audit", timeout_s=120.0)
    assert r_icons.get("actions", {}).get("zero_broken_images_or_empty_svgs") is True
    assert r_icons.get("actions", {}).get("zero_icon_text_overlap") is True
    r_mot = run_ui_smoke(ctx, hub_url, "motion-visual-effects", timeout_s=120.0)
    assert r_mot.get("actions", {}).get("rapid_tab_transitions_ok") is True


# ---------------------------------------------------------------------------
# Tier 2 — Boundary, Error & Corner Cases (5 tests)
# ---------------------------------------------------------------------------


def t2_w06_01(ctx: TestContext) -> None:
    """[W06] Narrow desktop 960x640 zero horizontal overflow across all views & advisor sub-tabs."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-advisor-all-subtabs", timeout_s=120.0)
    assert report.get("overflow") is False
    assert report.get("actions", {}).get("advisor_pipeline_responsive_960_ok") is True


def t2_w06_02(ctx: TestContext) -> None:
    """[W06] Mobile 390x844 zero horizontal overflow across all hub views, advisor sub-tabs & /m."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "mobile-overflow", timeout_s=120.0)
    assert report.get("overflow") is False
    assert report.get("actions", {}).get("advisor_pipeline_responsive_390_ok") is True


def t2_w06_03(ctx: TestContext) -> None:
    """[W06] Long 80-char workflow/project names satisfy compact copy limits & zero overflow in ZH & EN."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    create_project(hub, "LongCopyProj-" + ("P" * 64), local_path=str(ws.project_dir))
    create_workflow(hub, "LongCopyFlow-" + ("F" * 60))
    report = run_ui_smoke(ctx, hub_url, "desktop-compact-copy-all", timeout_s=120.0)
    assert report.get("overflow") is False
    assert report.get("actions", {}).get("advisor_all_subtabs_zh_ok") is True
    assert report.get("actions", {}).get("advisor_all_subtabs_en_ok") is True


def t2_w06_04(ctx: TestContext) -> None:
    """[W06] CommandPalette deep-links & SettingsView RemoteServersCard compatibility survive copy updates."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "ecpa-other-panels", timeout_s=120.0)
    acts = report.get("actions", {})
    assert acts.get("workflow_settings_verified") is True
    assert acts.get("command_palette_ecpa_deeplinks_verified") is True


def t2_w06_05(ctx: TestContext) -> None:
    """[W06] Static decoupling & secret scan pass alongside legacy jargon absence across UI."""
    root = ctx.config.repo_root
    dec = scan_decoupling(root)
    sec = scan_secrets(root, include_fixtures=False)
    assert dec.passed, f"Decoupling violations: {dec.violations[:5]}"
    assert sec.passed, f"Secret violations: {sec.violations[:5]}"

    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    r_views = run_ui_smoke(ctx, hub_url, "desktop-all-views")
    assert r_views.get("actions", {}).get("legacy_pipeline_jargon_absent") is True


def get_tier1_tests() -> list[TestCase]:
    return [
        TestCase("T1-W06-01", 1, "W06", "[W06] All 6 topbar views & all AdvisorView sub-tabs pass compact copy in ZH", ["hub", "ui", "playwright", "workspace"], t1_w06_01),
        TestCase("T1-W06-02", 1, "W06", "[W06] Bilingual zh <-> en toggle switches AdvisorView & global UI cleanly", ["hub", "ui", "playwright", "workspace"], t1_w06_02),
        TestCase("T1-W06-03", 1, "W06", "[W06] AdvisorDrawer, QuickIdeaModal, CommandPalette & modals pass copy & Escape", ["hub", "ui", "playwright", "workspace"], t1_w06_03),
        TestCase("T1-W06-04", 1, "W06", "[W06] Low-overhead audit passes across nav-advisor & advisor-tab-pipeline", ["hub", "ui", "playwright", "workspace"], t1_w06_04),
        TestCase("T1-W06-05", 1, "W06", "[W06] Brand icons, SVGs & motion transitions across Workflow Studio & ECPA pass", ["hub", "ui", "playwright", "workspace"], t1_w06_05),
    ]


def get_tier2_tests() -> list[TestCase]:
    return [
        TestCase("T2-W06-01", 2, "W06", "[W06] Narrow desktop 960x640 zero overflow across all views & advisor sub-tabs", ["hub", "ui", "playwright", "workspace"], t2_w06_01),
        TestCase("T2-W06-02", 2, "W06", "[W06] Mobile 390x844 zero overflow across hub views, advisor sub-tabs & /m", ["hub", "ui", "playwright", "workspace"], t2_w06_02),
        TestCase("T2-W06-03", 2, "W06", "[W06] Long 80-char names satisfy compact copy limits & zero overflow in ZH/EN", ["hub", "ui", "playwright", "workspace"], t2_w06_03),
        TestCase("T2-W06-04", 2, "W06", "[W06] CommandPalette deep-links & SettingsView RemoteServersCard survive copy updates", ["hub", "ui", "playwright", "workspace"], t2_w06_04),
        TestCase("T2-W06-05", 2, "W06", "[W06] Static decoupling & secret scan pass alongside legacy UI jargon absence", ["hub", "ui", "playwright", "workspace"], t2_w06_05),
    ]
