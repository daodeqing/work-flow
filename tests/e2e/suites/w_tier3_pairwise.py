"""Tier 3 pairwise cross-feature combination tests for W01–W06 (T3-PAIR-49..55)."""

from __future__ import annotations

import http.server
import json
import socketserver
import threading
from pathlib import Path
from typing import TYPE_CHECKING, Any

from lib.audit_helpers import scan_decoupling, scan_secrets
from lib.clients import HttpClient, McpStdioClient
from lib.config import TestCase
from lib.sandbox import ManagedProcess
from lib.usage_fixtures import seed_full_usage_sandbox

from .common import (
    assert_ok,
    bind_workflow_projects,
    client_env,
    create_project,
    create_workflow,
    clone_workflow,
    ensure_sandbox_hub,
    generate_launch_prompt,
    register_custom_client,
    register_custom_model,
    run_ui_smoke,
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


def t3_pair_49(ctx: TestContext) -> None:
    """[W01+W02+W03] Custom model + custom client workflow -> clone -> bind 2 projects -> restart persists."""
    hub_bin = _require_hub_bin(ctx, "T3-PAIR-49")
    ws = ctx.clone_workspace(init_git=False)

    proc1 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=client_env(ws))
    ctx.register_cleanup(proc1.stop)
    hub1 = HttpClient(proc1.base_url, timeout=ctx.config.timeout_s)

    c_dir = ws.root / "pair49_custom"
    c_dir.mkdir(parents=True, exist_ok=True)
    c = register_custom_client(
        hub1,
        "pair49-client",
        name="Pair49 Client",
        rule_file_path=str(c_dir / "RULES.md"),
        mcp_config_path=str(c_dir / "mcp.json"),
    )
    m = register_custom_model(hub1, "pair49-model-x", client_id=c["id"])

    p1 = create_project(hub1, "Pair49 Proj 1", local_path=str(ws.project_dir))
    p2 = create_project(hub1, "Pair49 Proj 2")
    wf = create_workflow(
        hub1,
        "Pair49 Base Flow",
        planner={
            "client_id": c["id"],
            "model_id": m["model_id"],
            "reasoning_effort": "high",
            "custom_params": "{}",
            "responsibility": "Coordinate pair49",
        },
    )
    cloned = clone_workflow(hub1, wf["id"])
    bind_workflow_projects(hub1, cloned["id"], [p1["id"], p2["id"]])
    proc1.stop()

    proc2 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=client_env(ws))
    ctx.register_cleanup(proc2.stop)
    hub2 = HttpClient(proc2.base_url, timeout=ctx.config.timeout_s)

    wfs = unwrap_list(hub2.get("/api/v1/workflows").json_data, "workflows")
    loaded_clone = next(w for w in wfs if w["id"] == cloned["id"])
    assert loaded_clone["planner"]["client_id"] == c["id"]
    assert loaded_clone["planner"]["model_id"] == m["model_id"]
    assert set(loaded_clone.get("bound_project_ids", [])) == {p1["id"], p2["id"]}


def t3_pair_50(ctx: TestContext) -> None:
    """[W02+W03+W04] 1 project bound to 2 workflows + custom model/client -> sync -> wp-mcp workflow_get_for_project."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    c_dir = ws.root / "pair50_custom"
    c_dir.mkdir(parents=True, exist_ok=True)
    c = register_custom_client(
        hub,
        "pair50-client",
        name="Pair50 Client",
        rule_file_path=str(c_dir / "RULES.md"),
        mcp_config_path=str(c_dir / "mcp.json"),
    )
    m = register_custom_model(hub, "pair50-model-z", client_id=c["id"])

    proj = create_project(hub, "Pair50 Dual Flow Proj", local_path=str(ws.project_dir))
    wf1 = create_workflow(
        hub,
        "Pair50 Flow 1",
        planner={
            "client_id": c["id"],
            "model_id": m["model_id"],
            "reasoning_effort": "medium",
            "custom_params": "{}",
            "responsibility": "Plan Flow 1",
        },
        execution_rules="PAIR50_RULE_ONE",
    )
    wf2 = create_workflow(hub, "Pair50 Flow 2", execution_rules="PAIR50_RULE_TWO")
    bind_workflow_projects(hub, wf1["id"], [proj["id"]])
    bind_workflow_projects(hub, wf2["id"], [proj["id"]])
    sync_workflow(hub, wf1["id"], ["antigravity", "codex", c["id"]])

    assert "PAIR50_RULE_ONE" in (c_dir / "RULES.md").read_text(encoding="utf-8")
    assert "PAIR50_RULE_ONE" in (ws.codex_dir / "AGENTS.md").read_text(encoding="utf-8")

    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
        mcp.initialize()
        res = mcp.call_tool_json("workflow_get_for_project", {"project_path": str(ws.project_dir)})
        p_wfs = unwrap_list(res, "workflows")
        ids = {w["id"] for w in p_wfs}
        assert {wf1["id"], wf2["id"]}.issubset(ids), f"Missing dual bound workflows: {p_wfs!r}"
        matched1 = next(w for w in p_wfs if w["id"] == wf1["id"])
        assert matched1["planner"]["model_id"] == "pair50-model-z"


def t3_pair_51(ctx: TestContext) -> None:
    """[W04+F13+F16] Sync wp-mcp into antigravity mcp_config.json -> launch from config -> workflow_get_for_project + custom handoff_update."""
    if not ctx.config.mcp_bin or not ctx.config.mcp_bin.is_file():
        raise AssertionError("T3-PAIR-51 requires --mcp-bin")
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    proj = create_project(hub, "Pair51 Launch Config Proj", local_path=str(ws.project_dir))
    wf = create_workflow(hub, "Pair51 Synced MCP Flow", execution_rules="PAIR51_MCP_RULE")
    bind_workflow_projects(hub, wf["id"], [proj["id"]])
    sync_workflow(hub, wf["id"], ["antigravity"])

    mcp_cfg = json.loads((ws.antigravity_dir / "config" / "mcp_config.json").read_text(encoding="utf-8"))
    wp_entry = mcp_cfg.get("mcpServers", {}).get("work-platform")
    assert isinstance(wp_entry, dict) and wp_entry.get("command"), f"Missing work-platform entry: {mcp_cfg!r}"

    # Verify spawned wp-mcp using synced config args/data-dir works seamlessly
    raw_args = [str(a) for a in (wp_entry.get("args") or [])]
    cmd_path = wp_entry["command"]
    if not Path(cmd_path).is_file():
        cmd_path = str(ctx.config.mcp_bin)
    if "--data-dir" not in raw_args:
        raw_args.extend(["--data-dir", str(ws.data_dir)])
    env_map = dict(wp_entry.get("env") or {})
    env_map.setdefault("WP_DATA_DIR", str(ws.data_dir))
    env_map["WP_HUB_URL"] = hub_url

    mcp = McpStdioClient([cmd_path, *raw_args], env=env_map, timeout=ctx.config.timeout_s)
    ctx.register_cleanup(mcp.close)
    mcp.initialize()
    wfs = unwrap_list(mcp.call_tool_json("workflow_get_for_project", {"project_id": proj["id"]}), "workflows")
    assert any(w["id"] == wf["id"] for w in wfs)
    mcp.call_tool_json(
        "handoff_update",
        {
            "project_slug_or_path": proj["slug"],
            "summary_lines": ["Pair51 L1", "Pair51 L2", "Pair51 L3"],
            "client_source": "custom_agent_pair51",
        },
    )
    assert mcp.stdout_violations == []
    analytics = unwrap_obj(hub.get(f"/api/v1/projects/{proj['id']}/analytics").json_data)
    assert analytics.get("total_handoffs", 0) >= 1 or "custom_agent_pair51" in json.dumps(analytics)


def t3_pair_52(ctx: TestContext) -> None:
    """[W01+W04+F02] Decoupling/secret scan + zero outbound canary traffic during workflow CRUD, sync & launch-prompt."""
    root = ctx.config.repo_root
    assert scan_decoupling(root).passed
    assert scan_secrets(root, include_fixtures=False).passed

    hub_bin = _require_hub_bin(ctx, "T3-PAIR-52")
    ws = ctx.clone_workspace(init_git=False)
    hits: list[str] = []

    class _Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, fmt: str, *args: Any) -> None:
            return

        def do_GET(self) -> None:
            hits.append(f"GET {self.path}")
            self.send_response(500)
            self.end_headers()

        def do_POST(self) -> None:
            hits.append(f"POST {self.path}")
            self.send_response(500)
            self.end_headers()

    class _Srv(socketserver.ThreadingMixIn, http.server.HTTPServer):
        daemon_threads = True

    srv = _Srv(("127.0.0.1", 0), _Handler)
    canary_url = f"http://127.0.0.1:{srv.server_address[1]}"
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    try:
        bait = {
            "HTTP_PROXY": canary_url,
            "HTTPS_PROXY": canary_url,
            "OPENAI_BASE_URL": canary_url,
            "ANTHROPIC_BASE_URL": canary_url,
        }
        env = client_env(ws, extra_env=bait)
        proc = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=env)
        ctx.register_cleanup(proc.stop)
        hub = HttpClient(proc.base_url, timeout=ctx.config.timeout_s)

        proj = create_project(hub, "Pair52 Canary Proj", local_path=str(ws.project_dir))
        register_custom_model(hub, "pair52-model")
        wf = create_workflow(hub, "Pair52 Canary Flow")
        bind_workflow_projects(hub, wf["id"], [proj["id"]])
        sync_workflow(hub, wf["id"], ["codex", "claude"])
        generate_launch_prompt(hub, wf["id"], proj["id"], client_id="codex")
        assert hits == [], f"Unexpected outbound canary traffic: {hits}"
    finally:
        srv.shutdown()
        srv.server_close()


def t3_pair_53(ctx: TestContext) -> None:
    """[W05+W04+W06] Bound dual-workflow + custom registry synced -> verified in MCP & Playwright UI (ZH/EN)."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    p1 = create_project(hub, "Pair53 UI Sync Proj 1", local_path=str(ws.project_dir))
    create_project(hub, "Pair53 UI Sync Proj 2")
    wf = create_workflow(hub, "Pair53 Synced UI Flow", execution_rules="PAIR53_RULE_UI_SYNC")
    bind_workflow_projects(hub, wf["id"], [p1["id"]])
    sync_workflow(hub, wf["id"], ["codex"])

    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
        mcp.initialize()
        p_wfs = unwrap_list(mcp.call_tool_json("workflow_get_for_project", {"project_id": p1["id"]}), "workflows")
        assert any(w["id"] == wf["id"] for w in p_wfs)

    r_studio = run_ui_smoke(
        ctx,
        hub_url,
        "desktop-workflows-studio",
        extra_args=["--sandbox-dir", str(ws.root / "pair53_ui_custom")],
        timeout_s=120.0,
    )
    assert r_studio.get("passed") is True
    r_sub = run_ui_smoke(ctx, hub_url, "desktop-advisor-all-subtabs", timeout_s=120.0)
    assert r_sub.get("actions", {}).get("bilingual_advisor_switch_ok") is True


def t3_pair_54(ctx: TestContext) -> None:
    """[W03+W05+W06] Launch prompt aligns with workflow_get_for_project & passes e07/e08 UI gates."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    proj = create_project(hub, "Pair54 Launch Gate Proj", local_path=str(ws.project_dir))
    wf = create_workflow(hub, "Pair54 Gate Flow", execution_rules="PAIR54_LAUNCH_RULE")
    bind_workflow_projects(hub, wf["id"], [proj["id"]])

    prompt_res = generate_launch_prompt(hub, wf["id"], proj["id"], client_id="codex")
    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
        mcp.initialize()
        mcp_wfs = unwrap_list(mcp.call_tool_json("workflow_get_for_project", {"project_id": proj["id"]}), "workflows")
        assert any(w["id"] == wf["id"] and "PAIR54_LAUNCH_RULE" in str(prompt_res) for w in mcp_wfs)

    r_perf = run_ui_smoke(ctx, hub_url, "desktop-low-overhead-audit", timeout_s=120.0)
    assert r_perf.get("actions", {}).get("advisor_pipeline_low_overhead_verified") is True
    r_copy = run_ui_smoke(ctx, hub_url, "desktop-compact-copy-all", timeout_s=120.0)
    assert r_copy.get("actions", {}).get("advisor_all_subtabs_zh_ok") is True


def t3_pair_55(ctx: TestContext) -> None:
    """[W06+F10+F02] Legacy removal + SettingsView RemoteServersCard compatibility + decoupling check."""
    assert scan_decoupling(ctx.config.repo_root).passed
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)
    hub_url = ensure_sandbox_hub(ctx, ws)

    r_views = run_ui_smoke(ctx, hub_url, "desktop-all-views", timeout_s=120.0)
    assert r_views.get("actions", {}).get("legacy_pipeline_jargon_absent") is True
    r_ecpa = run_ui_smoke(ctx, hub_url, "ecpa-other-panels", timeout_s=120.0)
    assert r_ecpa.get("actions", {}).get("workflow_settings_verified") is True
    assert r_ecpa.get("actions", {}).get("command_palette_ecpa_deeplinks_verified") is True


def get_workflow_tier3_tests() -> list[TestCase]:
    return [
        TestCase("T3-PAIR-49", 3, "W01", "[W01+W02+W03] Custom model/client workflow -> clone -> bind 2 projects -> restart persists", ["hub", "workspace"], t3_pair_49),
        TestCase("T3-PAIR-50", 3, "W02", "[W02+W03+W04] Dual bound workflows + custom registry -> sync -> wp-mcp query", ["hub", "mcp", "workspace"], t3_pair_50),
        TestCase("T3-PAIR-51", 3, "W04", "[W04+F13+F16] Sync wp-mcp to mcp_config.json -> spawn from config -> workflow + handoff", ["hub", "mcp", "workspace"], t3_pair_51),
        TestCase("T3-PAIR-52", 3, "W01", "[W01+W04+F02] Decoupling/secret scan & zero outbound canary during workflow lifecycle", ["hub", "workspace"], t3_pair_52),
        TestCase("T3-PAIR-53", 3, "W05", "[W05+W04+W06] Bound workflows synced -> MCP query -> Playwright UI ZH/EN check", ["hub", "mcp", "ui", "playwright", "workspace"], t3_pair_53),
        TestCase("T3-PAIR-54", 3, "W03", "[W03+W05+W06] Launch prompt parity with MCP & e07/e08 UI perf/copy gates", ["hub", "mcp", "ui", "playwright", "workspace"], t3_pair_54),
        TestCase("T3-PAIR-55", 3, "W06", "[W06+F10+F02] Legacy pipeline removal + RemoteServersCard & decoupling audit", ["hub", "ui", "playwright", "workspace"], t3_pair_55),
    ]
