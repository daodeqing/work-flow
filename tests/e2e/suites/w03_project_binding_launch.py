"""W03 (F6, F9): M:N workflow-project binding & contextual launch prompt generation."""

from __future__ import annotations

from pathlib import Path
from typing import TYPE_CHECKING, Any

from lib.audit_helpers import scan_text_secrets
from lib.clients import HttpClient
from lib.config import TestCase
from lib.sandbox import ManagedProcess

from .common import (
    assert_ok,
    bind_workflow_projects,
    client_env,
    create_project,
    create_workflow,
    ensure_sandbox_hub,
    generate_launch_prompt,
    register_custom_client,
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


def _list_project_workflows(hub: HttpClient, project_id: str) -> list[dict[str, Any]]:
    resp = hub.get(f"/api/v1/projects/{project_id}/workflows")
    assert_ok(resp, (200,), f"GET /api/v1/projects/{project_id}/workflows")
    return unwrap_list(resp.json_data, "workflows")


def _extract_prompt_text(launch_obj: dict[str, Any]) -> str:
    for key in ("prompt_text", "prompt", "launch_prompt", "text", "content"):
        val = launch_obj.get(key)
        if isinstance(val, str) and val.strip():
            return val
    raise AssertionError(f"Launch response missing non-empty prompt text: {launch_obj!r}")


# ---------------------------------------------------------------------------
# Tier 1 — Happy Path (5 tests)
# ---------------------------------------------------------------------------


def t1_w03_01(ctx: TestContext) -> None:
    """[W03] Bind multiple projects to one workflow & query reverse mapping."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    p1 = create_project(hub, "Bind Alpha", local_path=str(ws.project_dir))
    p2 = create_project(hub, "Bind Beta")
    wf = create_workflow(hub, "Multi Project Flow")

    bound = bind_workflow_projects(hub, wf["id"], [p1["id"], p2["id"]])
    assert set(bound.get("bound_project_ids", [])) == {p1["id"], p2["id"]}

    for pid in (p1["id"], p2["id"]):
        pwfs = _list_project_workflows(hub, pid)
        assert any(w["id"] == wf["id"] for w in pwfs), (
            f"Project {pid} missing bound workflow {wf['id']}: {pwfs!r}"
        )


def t1_w03_02(ctx: TestContext) -> None:
    """[W03] Bind single project to multiple workflows (M:N) and persist across restart."""
    hub_bin = _require_hub_bin(ctx, "T1-W03-02")
    ws = ctx.clone_workspace(init_git=False)

    proc1 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=client_env(ws))
    ctx.register_cleanup(proc1.stop)
    hub1 = HttpClient(proc1.base_url, timeout=ctx.config.timeout_s)

    proj = create_project(hub1, "Shared Multi-Workflow Project", local_path=str(ws.project_dir))
    wf_a = create_workflow(hub1, "Fast Prototype Flow")
    wf_b = create_workflow(hub1, "Strict Review Flow")

    bind_workflow_projects(hub1, wf_a["id"], [proj["id"]])
    bind_workflow_projects(hub1, wf_b["id"], [proj["id"]])

    before_ids = {w["id"] for w in _list_project_workflows(hub1, proj["id"])}
    assert {wf_a["id"], wf_b["id"]}.issubset(before_ids)
    proc1.stop()

    proc2 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=client_env(ws))
    ctx.register_cleanup(proc2.stop)
    hub2 = HttpClient(proc2.base_url, timeout=ctx.config.timeout_s)

    after_ids = {w["id"] for w in _list_project_workflows(hub2, proj["id"])}
    assert {wf_a["id"], wf_b["id"]}.issubset(after_ids), (
        f"M:N project bindings lost across restart: {after_ids!r}"
    )


def t1_w03_03(ctx: TestContext) -> None:
    """[W03] Unbind project cleanly via PUT /workflows/{id}/projects without affecting siblings."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    p1 = create_project(hub, "Unbind P1")
    p2 = create_project(hub, "Keep P2")
    wf_a = create_workflow(hub, "Flow A")
    wf_b = create_workflow(hub, "Flow B")

    bind_workflow_projects(hub, wf_a["id"], [p1["id"], p2["id"]])
    bind_workflow_projects(hub, wf_b["id"], [p1["id"]])

    # Unbind p1 from wf_a while keeping p2 on wf_a and p1 on wf_b
    updated = bind_workflow_projects(hub, wf_a["id"], [p2["id"]])
    assert updated.get("bound_project_ids") == [p2["id"]]

    p1_wfs = {w["id"] for w in _list_project_workflows(hub, p1["id"])}
    p2_wfs = {w["id"] for w in _list_project_workflows(hub, p2["id"])}
    assert wf_a["id"] not in p1_wfs and wf_b["id"] in p1_wfs
    assert wf_a["id"] in p2_wfs


def t1_w03_04(ctx: TestContext) -> None:
    """[W03] Generate contextual launch prompt (POST /api/v1/workflows/{id}/launch-prompt)."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    proj = create_project(
        hub,
        "Launch Prompt Project",
        local_path=str(ws.project_dir),
        next_action="Run E2E verification",
    )
    wf = create_workflow(
        hub,
        "Context Launch Flow",
        planner={
            "client_id": "codex",
            "model_id": "planner-launch-x1",
            "reasoning_effort": "high",
            "custom_params": "{}",
            "responsibility": "Lead task breakdown",
        },
        subagents=[
            {
                "sort_order": 0,
                "name": "Reviewer-BE",
                "responsibility": "Audit Rust routes read-only",
                "is_readonly": True,
                "client_id": "claude",
                "model_id": "reviewer-be-m2",
                "reasoning_effort": "high",
                "custom_params": "{}",
            }
        ],
        execution_rules="Rule-Alpha: Attach real test commands and outputs.",
    )
    bind_workflow_projects(hub, wf["id"], [proj["id"]])

    launch = generate_launch_prompt(hub, wf["id"], proj["id"])
    prompt = _extract_prompt_text(launch)
    assert "Launch Prompt Project" in prompt
    assert "Context Launch Flow" in prompt
    assert "planner-launch-x1" in prompt
    assert "Reviewer-BE" in prompt
    assert "Rule-Alpha" in prompt
    assert "workflow_get" in prompt or "MCP" in prompt or "work-platform" in prompt.lower()


def t1_w03_05(ctx: TestContext) -> None:
    """[W03] Launch prompt varies cleanly by target client_id (codex, antigravity, custom client)."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    c_dir = ws.root / "launch_custom_cli"
    c_dir.mkdir(parents=True, exist_ok=True)
    custom = register_custom_client(
        hub,
        "custom-launch-cli",
        name="Custom Launch CLI",
        cli_command="my-agent-cli",
        launch_args_template="--cwd {project_path} --prompt {prompt}",
        rule_file_path=str(c_dir / "RULES.md"),
    )
    proj = create_project(hub, "Client Specific Launch", local_path=str(ws.project_dir))
    wf = create_workflow(hub, "Client Targeted Flow")
    bind_workflow_projects(hub, wf["id"], [proj["id"]])

    l_codex = generate_launch_prompt(hub, wf["id"], proj["id"], client_id="codex")
    l_ag = generate_launch_prompt(hub, wf["id"], proj["id"], client_id="antigravity")
    l_custom = generate_launch_prompt(hub, wf["id"], proj["id"], client_id=custom["id"])

    for label, obj in (("codex", l_codex), ("antigravity", l_ag), ("custom", l_custom)):
        txt = _extract_prompt_text(obj)
        assert "Client Targeted Flow" in txt, f"Prompt missing workflow name for {label}: {txt!r}"
        assert scan_text_secrets(txt, f"launch_{label}") == []
    assert "custom" in str(l_custom).lower() or "my-agent-cli" in str(l_custom).lower()


# ---------------------------------------------------------------------------
# Tier 2 — Boundary, Error & Corner Cases (5 tests)
# ---------------------------------------------------------------------------


def t2_w03_01(ctx: TestContext) -> None:
    """[W03] Binding nonexistent project ID or workflow ID returns 4xx without orphaned join rows."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    proj = create_project(hub, "Valid Proj Only")
    wf = create_workflow(hub, "Valid Flow Only")

    bad_proj = hub.put(
        f"/api/v1/workflows/{wf['id']}/projects",
        json_body={"project_ids": ["nonexistent-project-id-001"]},
    )
    assert 400 <= bad_proj.status < 500, f"Expected 4xx for nonexistent project, got {bad_proj.status}"

    bad_wf = hub.put(
        "/api/v1/workflows/nonexistent-workflow-id-001/projects",
        json_body={"project_ids": [proj["id"]]},
    )
    assert 400 <= bad_wf.status < 500, f"Expected 4xx for nonexistent workflow, got {bad_wf.status}"

    wfs = unwrap_list(hub.get("/api/v1/workflows").json_data, "workflows")
    loaded = next(w for w in wfs if w["id"] == wf["id"])
    assert loaded.get("bound_project_ids", []) == []


def t2_w03_02(ctx: TestContext) -> None:
    """[W03] Duplicate project IDs in PUT /workflows/{id}/projects deduplicated idempotently."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    p1 = create_project(hub, "Dedup P1")
    p2 = create_project(hub, "Dedup P2")
    wf = create_workflow(hub, "Dedup Bind Flow")

    res = bind_workflow_projects(hub, wf["id"], [p1["id"], p1["id"], p2["id"], p1["id"]])
    ids = res.get("bound_project_ids", [])
    assert len(ids) == 2 and set(ids) == {p1["id"], p2["id"]}, f"Expected deduplicated [p1, p2], got {ids!r}"


def t2_w03_03(ctx: TestContext) -> None:
    """[W03] Deleting a bound workflow or bound project cascades bindings cleanly."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    p1 = create_project(hub, "Cascade P1")
    p2 = create_project(hub, "Cascade P2")
    wf_a = create_workflow(hub, "Cascade Flow A")
    wf_b = create_workflow(hub, "Cascade Flow B")

    bind_workflow_projects(hub, wf_a["id"], [p1["id"], p2["id"]])
    bind_workflow_projects(hub, wf_b["id"], [p1["id"], p2["id"]])

    assert_ok(hub.delete(f"/api/v1/workflows/{wf_a['id']}"), (200, 204), "delete bound wf_a")
    p1_wfs = _list_project_workflows(hub, p1["id"])
    assert [w["id"] for w in p1_wfs] == [wf_b["id"]]

    assert_ok(hub.delete(f"/api/v1/projects/{p2['id']}"), (200, 204), "delete bound p2")
    wf_b_after = next(
        w for w in unwrap_list(hub.get("/api/v1/workflows").json_data, "workflows") if w["id"] == wf_b["id"]
    )
    assert wf_b_after.get("bound_project_ids", []) == [p1["id"]]


def t2_w03_04(ctx: TestContext) -> None:
    """[W03] Launch prompt on missing project/workflow returns 4xx; CJK path renders safely without secrets."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    wf = create_workflow(hub, "CJK Launch Guard")
    missing_p = hub.post(
        f"/api/v1/workflows/{wf['id']}/launch-prompt",
        json_body={"project_id": "no-such-proj-99"},
    )
    assert 400 <= missing_p.status < 500, f"Expected 4xx for missing project_id, got {missing_p.status}"

    cjk_dir = ws.root / "中文项目目录 (v1)"
    cjk_dir.mkdir(parents=True, exist_ok=True)
    p_cjk = create_project(hub, "中文项目 🚀", local_path=str(cjk_dir))
    missing_wf = hub.post(
        "/api/v1/workflows/no-such-wf-99/launch-prompt",
        json_body={"project_id": p_cjk["id"]},
    )
    assert 400 <= missing_wf.status < 500, f"Expected 4xx for missing wf_id, got {missing_wf.status}"

    # Unbound valid project should still generate cleanly or return clear 4xx without 500
    unbound_resp = hub.post(
        f"/api/v1/workflows/{wf['id']}/launch-prompt",
        json_body={"project_id": p_cjk["id"]},
    )
    assert unbound_resp.status in (200, 400, 404, 422), (
        f"Unexpected status for unbound launch-prompt: {unbound_resp.status}"
    )
    if unbound_resp.status == 200:
        txt = _extract_prompt_text(unwrap_obj(unbound_resp.json_data, "launch"))
        assert "中文项目" in txt
        assert scan_text_secrets(txt, "cjk_launch") == []


def t2_w03_05(ctx: TestContext) -> None:
    """[W03] Unbound project returns empty list on GET /api/v1/projects/{id}/workflows."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    proj = create_project(hub, "Fresh Unbound Project")
    assert _list_project_workflows(hub, proj["id"]) == []


def get_tier1_tests() -> list[TestCase]:
    return [
        TestCase("T1-W03-01", 1, "W03", "[W03] Bind multiple projects to one workflow & query reverse mapping", ["hub", "workspace"], t1_w03_01),
        TestCase("T1-W03-02", 1, "W03", "[W03] Bind single project to multiple workflows (M:N) & persist across restart", ["hub", "workspace"], t1_w03_02),
        TestCase("T1-W03-03", 1, "W03", "[W03] Unbind project cleanly without affecting sibling bindings", ["hub", "workspace"], t1_w03_03),
        TestCase("T1-W03-04", 1, "W03", "[W03] Generate contextual launch prompt for bound project & workflow", ["hub", "workspace"], t1_w03_04),
        TestCase("T1-W03-05", 1, "W03", "[W03] Launch prompt varies cleanly by target client_id incl. custom client", ["hub", "workspace"], t1_w03_05),
    ]


def get_tier2_tests() -> list[TestCase]:
    return [
        TestCase("T2-W03-01", 2, "W03", "[W03] Binding nonexistent project or workflow returns 4xx without orphan rows", ["hub", "workspace"], t2_w03_01),
        TestCase("T2-W03-02", 2, "W03", "[W03] Duplicate project IDs in workflow binding deduplicated idempotently", ["hub", "workspace"], t2_w03_02),
        TestCase("T2-W03-03", 2, "W03", "[W03] Deleting bound workflow or project cascades bindings cleanly", ["hub", "workspace"], t2_w03_03),
        TestCase("T2-W03-04", 2, "W03", "[W03] Launch prompt handles missing IDs & CJK paths safely", ["hub", "workspace"], t2_w03_04),
        TestCase("T2-W03-05", 2, "W03", "[W03] Unbound project returns empty list on GET /api/v1/projects/{id}/workflows", ["hub", "workspace"], t2_w03_05),
    ]
