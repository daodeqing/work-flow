"""Requirement-driven Tier 1 & Tier 2 E2E suites for R01 (ECPA & Work Flow Settings UI/Layout)."""

from __future__ import annotations

import re
import subprocess
from pathlib import Path
from typing import TYPE_CHECKING

from lib.clients import HttpClient
from lib.config import TestCase
from lib.usage_fixtures import Mock8317Server, seed_full_usage_sandbox

from .common import create_project, ensure_sandbox_hub, run_ui_smoke

if TYPE_CHECKING:
    from lib.sandbox import TestContext


def _assert_vite_ecpa_css_module_exclusion(repo_root: Path) -> None:
    """Verify Vite createEcpaPostcssScopePlugin strips ?query/#hash before testing *.module.* exclusion."""
    vite_cfg = (repo_root / "web" / "vite.config.ts").read_text(encoding="utf-8")
    assert "split(/[?#]/, 1)[0]" in vite_cfg or "split(/[?#]/)" in vite_cfg, (
        "web/vite.config.ts must strip ?query and #hash before matching ECPA CSS modules"
    )
    match = re.search(
        r"function createEcpaPostcssScopePlugin\(\).*?\n\s*if\s*\(\s*!(\w+)\.includes\('/src/ecpa/'\)\s*\)\s*return;\s*\n\s*if\s*\(\s*(/\\\.module\\\.\(\?:css\|scss\|sass\)\$/i)\.test\(\1\)\s*\)\s*return;",
        vite_cfg,
        re.DOTALL,
    )
    assert match is not None, (
        "web/vite.config.ts createEcpaPostcssScopePlugin must test cleanFile (stripped of ?/#) against /src/ecpa/ and *.module.* regex"
    )
    js_probe = (
        "const shouldScope = (rawFile) => {"
        "  const normalized = String(rawFile).replace(/\\\\/g, '/');"
        "  const cleanFile = normalized.split(/[?#]/, 1)[0];"
        "  if (!cleanFile.includes('/src/ecpa/')) return false;"
        f"  if ({match.group(2)}.test(cleanFile)) return false;"
        "  return true;"
        "};"
        "const checks = ["
        "  ['d:\\\\repo\\\\web\\\\src\\\\ecpa\\\\pages\\\\configManagement\\\\components\\\\SectionCard.module.scss?used', false],"
        "  ['web/src/ecpa/pages/configManagement/components/SectionCard.module.scss?inline', false],"
        "  ['web/src/ecpa/pages/configManagement/components/SectionCard.module.scss?direct#frag', false],"
        "  ['web/src/ecpa/pages/configManagement/components/Blocks.module.css?used', false],"
        "  ['web/src/ecpa/styles.css?used', true],"
        "];"
        "for (const [input, expected] of checks) {"
        "  const actual = shouldScope(input);"
        "  if (actual !== expected) throw new Error(`Vite scope check mismatch for ${input}: ${actual} !== ${expected}`);"
        "}"
    )
    proc = subprocess.run(
        ["node", "-e", js_probe],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    assert proc.returncode == 0, f"Vite CSS module exclusion probe failed: {proc.stderr or proc.stdout}"

    dist_assets = repo_root / "web" / "dist" / "assets"
    if dist_assets.is_dir():
        for css_file in dist_assets.glob("*.css"):
            css_text = css_file.read_text(encoding="utf-8", errors="replace")
            assert ".ecpa-embed-root ._" not in css_text and "._ecpa-embed-root_" not in css_text, (
                f"Built CSS {css_file.name} unexpectedly contains ECPA-scoped CSS module selectors"
            )


def _seed_project_and_usage(ctx: TestContext):
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir, mirrored_dedup=True)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    create_project(hub, "R01 Layout Project", local_path=str(ws.project_dir), next_action="Verify ECPA layout")
    return ws, hub_url


def t1_r01_01(ctx: TestContext) -> None:
    """ECPA 配置面板 7-tab navigation, SectionCard borders/headers, and search icon clearance."""
    _assert_vite_ecpa_css_module_exclusion(ctx.config.repo_root)
    _ws, hub_url = _seed_project_and_usage(ctx)
    rep = run_ui_smoke(ctx, hub_url, "ecpa-config-all-tabs", timeout_s=120.0)
    acts = rep.get("actions", {})
    assert acts.get("ecpa_7tabs_light_verified") is True
    assert acts.get("ecpa_config_search_verified") is True


def t1_r01_02(ctx: TestContext) -> None:
    """ConfigManagement 2-col SettingList grid, Switch toggle/footer, API Keys modal, streaming adornment, cloud-rules gap."""
    _ws, hub_url = _seed_project_and_usage(ctx)
    rep = run_ui_smoke(ctx, hub_url, "ecpa-config-all-tabs", timeout_s=120.0)
    acts = rep.get("actions", {})
    assert acts.get("ecpa_2col_grid_verified") is True
    assert acts.get("ecpa_switch_footer_verified") is True
    assert acts.get("ecpa_apikeys_modal_verified") is True
    assert acts.get("ecpa_streaming_adornment_verified") is True
    assert acts.get("ecpa_cloud_rules_gap_verified") is True


def t1_r01_03(ctx: TestContext) -> None:
    """ECPA dark theme isolation (.ecpa-embed-root[data-theme='dark']) & PayloadReplaceRulesEditor thumb contrast."""
    _ws, hub_url = _seed_project_and_usage(ctx)
    rep = run_ui_smoke(ctx, hub_url, "ecpa-config-all-tabs", timeout_s=120.0)
    acts = rep.get("actions", {})
    assert acts.get("ecpa_dark_isolation_verified") is True
    assert acts.get("ecpa_payload_dark_thumb_verified") is True


def t1_r01_04(ctx: TestContext) -> None:
    """All other ECPA panels (Kernel, ConfigPanel, Agents, MCP与Skills, Usage, Versions, Quota, API, Plugins, EasyMode) & Work Flow SettingsView."""
    _ws, hub_url = _seed_project_and_usage(ctx)
    rep = run_ui_smoke(ctx, hub_url, "ecpa-other-panels", timeout_s=120.0)
    acts = rep.get("actions", {})
    assert acts.get("ecpa_other_panels_verified") is True
    assert acts.get("ecpa_dark_syncview_verified") is True
    assert acts.get("ecpa_easy_mode_verified") is True
    assert acts.get("workflow_settings_verified") is True


def t1_r01_05(ctx: TestContext) -> None:
    """Zero duplicate 会话统计 in ECPA sidebar & CommandPalette nav-usage/nav-sessions deep-links."""
    _ws, hub_url = _seed_project_and_usage(ctx)
    rep_cfg = run_ui_smoke(ctx, hub_url, "ecpa-config-all-tabs", timeout_s=120.0)
    assert rep_cfg.get("actions", {}).get("ecpa_no_duplicate_sessions_verified") is True
    rep_other = run_ui_smoke(ctx, hub_url, "ecpa-other-panels", timeout_s=120.0)
    assert rep_other.get("actions", {}).get("command_palette_ecpa_deeplinks_verified") is True


def t2_r01_01(ctx: TestContext) -> None:
    """Responsive zero horizontal overflow across 1440x900, 960x640, and 390x844 on ConfigManagement 7 tabs & SettingsView."""
    _ws, hub_url = _seed_project_and_usage(ctx)
    rep_cfg = run_ui_smoke(ctx, hub_url, "ecpa-config-all-tabs", timeout_s=120.0)
    assert rep_cfg.get("actions", {}).get("ecpa_config_responsive_verified") is True
    assert rep_cfg.get("overflow") is False
    rep_other = run_ui_smoke(ctx, hub_url, "ecpa-other-panels", timeout_s=120.0)
    assert rep_other.get("actions", {}).get("workflow_settings_verified") is True
    assert rep_other.get("overflow") is False


def t2_r01_02(ctx: TestContext) -> None:
    """ConfigSearch boundary queries (empty, nonexistent, 'port' jump, long query) & Visual/Source mode toggle round-trip."""
    _ws, hub_url = _seed_project_and_usage(ctx)
    rep = run_ui_smoke(ctx, hub_url, "ecpa-config-all-tabs", timeout_s=120.0)
    acts = rep.get("actions", {})
    assert acts.get("ecpa_config_search_verified") is True
    assert acts.get("ecpa_mode_toggle_verified") is True


def t2_r01_03(ctx: TestContext) -> None:
    """ConfigManagement light/dark/midnight/sakura theme switching + PayloadReplaceRulesEditor rule add & collapsible expand."""
    _ws, hub_url = _seed_project_and_usage(ctx)
    rep = run_ui_smoke(ctx, hub_url, "ecpa-config-all-tabs", timeout_s=120.0)
    acts = rep.get("actions", {})
    assert acts.get("ecpa_custom_themes_verified") is True
    assert acts.get("ecpa_payload_dark_thumb_verified") is True


def t2_r01_04(ctx: TestContext) -> None:
    """McpSkillsPage ECPA<->Work Flow SyncView dark switching & UsageRecordsPage rapid 7-subtab cycling."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir, mirrored_dedup=True)
    with Mock8317Server(mode="online") as mock8317:
        hub_url = ensure_sandbox_hub(ctx, ws, cpa_usage_url=mock8317.base_url)
        rep = run_ui_smoke(ctx, hub_url, "ecpa-other-panels", timeout_s=120.0)
        acts = rep.get("actions", {})
        assert acts.get("ecpa_dark_syncview_verified") is True
        assert acts.get("ecpa_usage_7subtabs_verified") is True


def t2_r01_05(ctx: TestContext) -> None:
    """Negative/empty-state ECPA resilience: empty usage/routing & empty API key form validation without errors."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    rep_cfg = run_ui_smoke(ctx, hub_url, "ecpa-config-all-tabs", timeout_s=120.0)
    assert rep_cfg.get("actions", {}).get("ecpa_apikeys_modal_verified") is True
    rep_other = run_ui_smoke(ctx, hub_url, "ecpa-other-panels", timeout_s=120.0)
    assert rep_other.get("actions", {}).get("ecpa_usage_7subtabs_verified") is True


def get_tier1_tests() -> list[TestCase]:
    return [
        TestCase("T1-R01-01", 1, "R01", "ECPA 配置面板 7-tab navigation, SectionCard borders/headers & search clearance", ["hub", "ui", "playwright", "workspace"], t1_r01_01),
        TestCase("T1-R01-02", 1, "R01", "ConfigManagement 2-col SettingList grid, switches, API Keys modal, streaming & cloud-rules spacing", ["hub", "ui", "playwright", "workspace"], t1_r01_02),
        TestCase("T1-R01-03", 1, "R01", "ECPA dark mode scoping isolation & PayloadReplaceRulesEditor dark thumb contrast", ["hub", "ui", "playwright", "workspace"], t1_r01_03),
        TestCase("T1-R01-04", 1, "R01", "Other ECPA panels, dark SyncView, EasyModePage & Work Flow SettingsView layout", ["hub", "ui", "playwright", "workspace"], t1_r01_04),
        TestCase("T1-R01-05", 1, "R01", "Zero duplicate 会话统计 & CommandPalette nav-usage/nav-sessions deep-links", ["hub", "ui", "playwright", "workspace"], t1_r01_05),
    ]


def get_tier2_tests() -> list[TestCase]:
    return [
        TestCase("T2-R01-01", 2, "R01", "Responsive 1440x900/960x640/390x844 zero overflow across 7 config tabs & SettingsView", ["hub", "ui", "playwright", "workspace"], t2_r01_01),
        TestCase("T2-R01-02", 2, "R01", "ConfigSearch boundary queries (empty, nonexistent, 'port', long) & Visual/Source toggle", ["hub", "ui", "playwright", "workspace"], t2_r01_02),
        TestCase("T2-R01-03", 2, "R01", "ConfigManagement light/dark/midnight/sakura theme switches & Payload rule editor", ["hub", "ui", "playwright", "workspace"], t2_r01_03),
        TestCase("T2-R01-04", 2, "R01", "McpSkillsPage dark SyncView & UsageRecordsPage 7-subtab cycling under live mock", ["hub", "ui", "playwright", "workspace"], t2_r01_04),
        TestCase("T2-R01-05", 2, "R01", "Empty-state ECPA usage/routing & invalid empty API key submit resilience", ["hub", "ui", "playwright", "workspace"], t2_r01_05),
    ]
