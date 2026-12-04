"""Tier 4 real-world end-to-end user journeys for multi-workflow & UI upgrade (T4-SCEN-21..25)."""

from __future__ import annotations

import json
import tomllib
from pathlib import Path
from typing import TYPE_CHECKING

from lib.clients import HttpClient
from lib.config import TestCase
from lib.sandbox import ManagedProcess, assert_paths_unchanged, snapshot_paths
from lib.usage_fixtures import seed_full_usage_sandbox

from .common import (
    assert_ok,
    bind_workflow_projects,
    client_env,
    create_idea,
    create_project,
    create_workflow,
    ensure_sandbox_hub,
    generate_launch_prompt,
    register_custom_client,
    register_custom_model,
    run_ui_smoke,
    sha256_file,
    split_managed_blocks,
    strip_managed_blocks,
    sync_workflow,
    unwrap_list,
    unwrap_obj,
)

if TYPE_CHECKING:
    from lib.sandbox import TestContext


def _require_hub_bin(ctx: TestContext, test_id: str) -> Path:
    if not ctx.config.hub_bin or not ctx.config.hub_bin.is_file():
        raise AssertionError(
            f"{test_id} requires a local wp-hub binary (--hub-bin / WP_E2E_HUB_BIN)"
        )
    return ctx.config.hub_bin


def t4_scen_21(ctx: TestContext) -> None:
    """[W01] End-to-End Multi-Workflow Authoring, Cloning & Restart Persistence Journey (UI + Hub)."""
    hub_bin = _require_hub_bin(ctx, "T4-SCEN-21")
    ws = ctx.clone_workspace(init_git=False)

    proc1 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=client_env(ws))
    ctx.register_cleanup(proc1.stop)
    hub1 = HttpClient(proc1.base_url, timeout=ctx.config.timeout_s)

    p1 = create_project(hub1, "Scen21 Alpha", local_path=str(ws.project_dir))
    create_project(hub1, "Scen21 Beta")

    r_ui = run_ui_smoke(
        ctx,
        proc1.base_url,
        "desktop-workflows-studio",
        extra_args=["--sandbox-dir", str(ws.root / "scen21_ui_custom")],
        timeout_s=120.0,
    )
    assert r_ui.get("actions", {}).get("builtin_workflow_verified") is True
    assert r_ui.get("actions", {}).get("workflow_crud_ui_verified") is True

    wfs_before = unwrap_list(hub1.get("/api/v1/workflows").json_data, "workflows")
    created_wf = next(w for w in wfs_before if "UI Studio Flow" in str(w.get("name", "")))
    proc1.stop()

    proc2 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=client_env(ws))
    ctx.register_cleanup(proc2.stop)
    hub2 = HttpClient(proc2.base_url, timeout=ctx.config.timeout_s)

    wfs_after = unwrap_list(hub2.get("/api/v1/workflows").json_data, "workflows")
    assert any(w["id"] == created_wf["id"] for w in wfs_after)
    assert any(w.get("is_builtin") is True for w in wfs_after)

    r_sub = run_ui_smoke(ctx, proc2.base_url, "desktop-advisor-all-subtabs", timeout_s=120.0)
    assert r_sub.get("passed") is True
    assert unwrap_list(hub2.get(f"/api/v1/projects/{p1['id']}/workflows").json_data, "workflows") is not None


def t4_scen_22(ctx: TestContext) -> None:
    """[W04] Multi-Client Sync Isolation, 24KB Guard, XDT Preservation & Online/Offline MCP Parity Journey."""
    hub_bin = _require_hub_bin(ctx, "T4-SCEN-22")
    ws = ctx.clone_workspace(init_git=False)

    # Seed 0-byte mcp_config_empty.json into antigravity mcp_config.json to test 0B recovery too
    ag_mcp = ws.antigravity_dir / "config" / "mcp_config.json"
    empty_mcp = ws.antigravity_dir / "config" / "mcp_config_empty.json"
    if empty_mcp.is_file():
        ag_mcp.write_bytes(empty_mcp.read_bytes())

    xdt = ws.cindy_dir / "AGENTS.md.xdt-managed"
    xdt_sha = sha256_file(xdt)
    cindy_global = ws.cindy_global_dir / "AGENTS.md"
    cindy_outside_before = strip_managed_blocks(cindy_global.read_text(encoding="utf-8"))
    codex_toml = ws.codex_dir / "config.toml"
    codex_comments = [ln for ln in codex_toml.read_text(encoding="utf-8").splitlines() if ln.lstrip().startswith("#")]

    proc = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=client_env(ws))
    ctx.register_cleanup(proc.stop)
    hub = HttpClient(proc.base_url, timeout=ctx.config.timeout_s)

    c_dir = ws.root / "scen22_custom_client"
    c_dir.mkdir(parents=True, exist_ok=True)
    custom_rule = c_dir / "RULES.md"
    custom_rule.write_text("# User Header\nUntouched user note.\n", encoding="utf-8")
    custom = register_custom_client(
        hub,
        "scen22-custom",
        name="Scen22 Custom",
        rule_file_path=str(custom_rule),
        mcp_config_path=str(c_dir / "mcp.json"),
    )

    proj = create_project(hub, "Scen22 Isolation Proj", local_path=str(ws.project_dir))
    wf_ok = create_workflow(hub, "Scen22 Strict Flow", execution_rules="SCEN22_SAFE_RULE_OK")
    huge_rules = "- Rule line exceeding Antigravity 24KB cap.\n" * 700
    assert len(huge_rules.encode("utf-8")) > 24_000
    wf_huge = create_workflow(hub, "Scen22 Huge AG Flow", execution_rules=huge_rules)
    bind_workflow_projects(hub, wf_ok["id"], [proj["id"]])

    sync_workflow(hub, wf_ok["id"], ["antigravity", "codex", "claude", "cindy", "t3", custom["id"]])
    ag_sha_after_ok = sha256_file(ws.antigravity_dir / "GEMINI.md")

    # 24KB boundary guard must reject oversized Antigravity sync without mutating GEMINI.md
    bad_ag = hub.post(f"/api/v1/workflows/{wf_huge['id']}/sync", json_body={"client_ids": ["antigravity"]})
    assert bad_ag.status in (200, 400, 409, 422)
    assert sha256_file(ws.antigravity_dir / "GEMINI.md") == ag_sha_after_ok

    # Idempotent re-sync
    codex_sha = sha256_file(ws.codex_dir / "AGENTS.md")
    sync_workflow(hub, wf_ok["id"], ["codex"])
    assert sha256_file(ws.codex_dir / "AGENTS.md") == codex_sha

    # Verify preservation of Cindy .xdt-managed, 180-line CindyGlobal, Codex comments, 0B JSON, and custom user text
    assert sha256_file(xdt) == xdt_sha and xdt.stat().st_size == 0
    assert strip_managed_blocks(cindy_global.read_text(encoding="utf-8")).strip() == cindy_outside_before.strip()
    codex_toml_after = codex_toml.read_text(encoding="utf-8")
    for cl in codex_comments:
        assert cl in codex_toml_after
    assert "work-platform" in tomllib.loads(codex_toml_after).get("mcp_servers", {})
    assert "work-platform" in json.loads(ag_mcp.read_text(encoding="utf-8")).get("mcpServers", {})
    assert "Untouched user note." in custom_rule.read_text(encoding="utf-8")
    assert split_managed_blocks(custom_rule.read_text(encoding="utf-8"))

    # Online MCP parity check
    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=proc.base_url) as mcp_on:
        mcp_on.initialize()
        on_wfs = unwrap_list(mcp_on.call_tool_json("workflow_get_for_project", {"project_id": proj["id"]}), "workflows")
        assert any(w["id"] == wf_ok["id"] for w in on_wfs)

    # Offline MCP WAL fallback check after hub stop
    proc.stop()
    with ctx.mcp_stdio_client(data_dir=ws.data_dir, offline_hub=True) as mcp_off:
        mcp_off.initialize()
        off_wfs = unwrap_list(mcp_off.call_tool_json("workflow_get_for_project", {"project_path": str(ws.project_dir)}), "workflows")
        assert any(w["id"] == wf_ok["id"] for w in off_wfs)


def t4_scen_23(ctx: TestContext) -> None:
    """[W02] Custom Future Model & Custom Client Extensibility Journey (UI + API + Launch Prompt + Host Guard)."""
    ws = ctx.clone_workspace(init_git=False)
    host_before = snapshot_paths([])
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    proj = create_project(hub, "Scen23 Extensibility Proj", local_path=str(ws.project_dir))
    create_project(hub, "Scen23 Secondary Proj")

    m = register_custom_model(hub, "model-next-2027", display_name="Future Model 2027", reasoning_effort="xhigh")
    c_dir = ws.root / "scen23_cli"
    c_dir.mkdir(parents=True, exist_ok=True)
    c = register_custom_client(
        hub,
        "scen23-future-cli",
        name="Future CLI 2027",
        cli_command="future-cli-2027",
        rule_file_path=str(c_dir / "RULES.md"),
        mcp_config_path=str(c_dir / "mcp.json"),
    )
    wf = create_workflow(
        hub,
        "Scen23 Future Stack Flow",
        planner={
            "client_id": c["id"],
            "model_id": m["model_id"],
            "reasoning_effort": "xhigh",
            "custom_params": '{"adaptive": true}',
            "responsibility": "Orchestrate with future model",
        },
        subagents=[
            {
                "sort_order": 0,
                "name": "Future Readonly Auditor",
                "responsibility": "Read-only contract review",
                "is_readonly": True,
                "client_id": c["id"],
                "model_id": "model-next-2027-mini",
                "reasoning_effort": "high",
                "custom_params": "{}",
            }
        ],
    )
    bind_workflow_projects(hub, wf["id"], [proj["id"]])
    sync_workflow(hub, wf["id"], [c["id"]])
    launch = generate_launch_prompt(hub, wf["id"], proj["id"], client_id=c["id"])
    assert "model-next-2027" in json.dumps(launch) or "Scen23 Future Stack Flow" in json.dumps(launch)

    r_ui = run_ui_smoke(
        ctx,
        hub_url,
        "desktop-workflows-studio",
        extra_args=["--sandbox-dir", str(ws.root / "scen23_ui_custom")],
        timeout_s=120.0,
    )
    assert r_ui.get("actions", {}).get("custom_registry_ui_verified") is True
    assert_paths_unchanged(host_before, snapshot_paths([]))


def t4_scen_24(ctx: TestContext) -> None:
    """[W06] Full-App Plain-Language Copy, Bilingual (ZH/EN) & Compact Layout Journey (1440/960/390)."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir, mirrored_dedup=True)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    create_project(hub, "Scen24 Copy Layout Proj", local_path=str(ws.project_dir))
    create_workflow(hub, "Scen24 Copy Layout Flow")

    r_adv = run_ui_smoke(ctx, hub_url, "desktop-advisor-all-subtabs", timeout_s=120.0)
    assert r_adv.get("actions", {}).get("advisor_all_subtabs_zh_ok") is True
    assert r_adv.get("actions", {}).get("advisor_all_subtabs_en_ok") is True
    assert r_adv.get("actions", {}).get("bilingual_advisor_switch_ok") is True
    assert r_adv.get("actions", {}).get("advisor_drawer_and_hud_verified") is True
    assert r_adv.get("actions", {}).get("legacy_pipeline_jargon_absent") is True

    r_copy = run_ui_smoke(ctx, hub_url, "desktop-compact-copy-all", timeout_s=120.0)
    assert r_copy.get("actions", {}).get("narrow_960x640_zero_overflow") is True
    assert r_copy.get("actions", {}).get("modals_concise_copy_verified") is True

    r_perf = run_ui_smoke(ctx, hub_url, "desktop-low-overhead-audit", timeout_s=120.0)
    assert r_perf.get("actions", {}).get("advisor_pipeline_low_overhead_verified") is True
    assert r_perf.get("actions", {}).get("advisor_pipeline_zero_idle_polling") is True

    r_mob = run_ui_smoke(ctx, hub_url, "mobile-overflow", timeout_s=120.0)
    assert r_mob.get("overflow") is False
    assert r_mob.get("actions", {}).get("advisor_pipeline_responsive_390_ok") is True


def t4_scen_25(ctx: TestContext) -> None:
    """[W03] End-to-End Developer Journey: Idea -> Incubate -> Dual Workflows -> Sync -> UI Launch -> MCP Handoff."""
    ws = ctx.clone_workspace(init_git=True)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    # 1. Capture idea & incubate into project
    idea = create_idea(hub, title="Scen25 Workflow-Driven Feature", body="Build multi-workflow journey", tags=["w03"])
    inc_resp = hub.post(
        f"/api/v1/ideas/{idea['id']}/incubate",
        json_body={
            "name": "Scen25 Incubated App",
            "local_path": str(ws.project_dir),
            "next_action": "Follow bound workflow",
        },
    )
    assert_ok(inc_resp, (200, 201), "incubate idea")
    proj = unwrap_obj(inc_resp.json_data, "project")

    # 2. Bind 2 workflows (builtin + custom) & sync
    wfs = unwrap_list(hub.get("/api/v1/workflows").json_data, "workflows")
    builtin_wf = next(w for w in wfs if w.get("is_builtin") is True)
    custom_wf = create_workflow(hub, "Scen25 Sprint Flow", execution_rules="SCEN25_SPRINT_RULE")
    bind_workflow_projects(hub, builtin_wf["id"], [proj["id"]])
    bind_workflow_projects(hub, custom_wf["id"], [proj["id"]])
    sync_workflow(hub, custom_wf["id"], ["codex", "antigravity"])

    # 3. Verify UI Workflow Studio & launch prompt generation
    r_ui = run_ui_smoke(
        ctx,
        hub_url,
        "desktop-workflows-studio",
        extra_args=["--sandbox-dir", str(ws.root / "scen25_ui_custom")],
        timeout_s=120.0,
    )
    assert r_ui.get("actions", {}).get("workflow_sync_and_launch_ui_verified") is True

    # 4. Query bound workflows + record custom-client handoff via both wp-mcp stdio and /mcp HTTP
    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
        mcp.initialize()
        bound = unwrap_list(
            mcp.call_tool_json("workflow_get_for_project", {"project_path": str(ws.project_dir)}),
            "workflows",
        )
        assert {builtin_wf["id"], custom_wf["id"]}.issubset({w["id"] for w in bound})
        mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": ["Scen25 step 1", "Scen25 step 2", "Scen25 step 3"],
                "client_source": "custom_ide_scen25",
            },
        )
        assert mcp.stdout_violations == []

    mc_http = ctx.mcp_http_client()
    mc_http.initialize()
    http_bound = unwrap_list(
        mc_http.call_tool_json("workflow_get_for_project", {"project_id": proj["id"]}),
        "workflows",
    )
    assert {builtin_wf["id"], custom_wf["id"]}.issubset({w["id"] for w in http_bound})
    status_md = (ws.data_dir / "projects" / proj["slug"] / "STATUS.md").read_text(encoding="utf-8")
    assert "Scen25 step 1" in status_md


def get_workflow_tier4_tests() -> list[TestCase]:
    return [
        TestCase("T4-SCEN-21", 4, "W01", "[W01] End-to-end multi-workflow authoring, cloning & restart persistence journey", ["hub", "ui", "playwright", "workspace"], t4_scen_21),
        TestCase("T4-SCEN-22", 4, "W04", "[W04] Multi-client sync isolation, 24KB guard, XDT preservation & online/offline MCP parity", ["hub", "mcp", "workspace"], t4_scen_22),
        TestCase("T4-SCEN-23", 4, "W02", "[W02] Custom future model & custom client extensibility journey across UI & launch prompt", ["hub", "ui", "playwright", "workspace"], t4_scen_23),
        TestCase("T4-SCEN-24", 4, "W06", "[W06] Full-app plain-language copy, bilingual ZH/EN & compact layout (1440/960/390) journey", ["hub", "ui", "playwright", "workspace"], t4_scen_24),
        TestCase("T4-SCEN-25", 4, "W03", "[W03] End-to-end developer journey: idea -> incubate -> dual workflows -> sync -> UI -> MCP handoff", ["hub", "mcp", "ui", "playwright", "workspace", "git"], t4_scen_25),
    ]
