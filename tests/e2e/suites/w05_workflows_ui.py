"""W05 (F1–F7, F9, F10 UI): Playwright multi-workflow studio UI lifecycle & edge-case tests."""

from __future__ import annotations

from typing import TYPE_CHECKING

from lib.clients import HttpClient
from lib.config import TestCase

from .common import (
    bind_workflow_projects,
    create_project,
    create_workflow,
    ensure_sandbox_hub,
    run_ui_smoke,
    sha256_file,
    strip_managed_blocks,
    sync_workflow,
    unwrap_list,
)

if TYPE_CHECKING:
    from lib.sandbox import TestContext


# ---------------------------------------------------------------------------
# Tier 1 — Happy Path (5 tests)
# ---------------------------------------------------------------------------


def t1_w05_01(ctx: TestContext) -> None:
    """[W05] Workflow Studio UI verifies built-in template, reset-builtin & full CRUD persistence."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    create_project(hub, "W05 UI Proj 1", local_path=str(ws.project_dir))
    create_project(hub, "W05 UI Proj 2")

    sandbox_custom = ws.root / "ui_custom_1"
    report = run_ui_smoke(
        ctx,
        hub_url,
        "desktop-workflows-studio",
        extra_args=["--sandbox-dir", str(sandbox_custom)],
        timeout_s=120.0,
    )
    acts = report.get("actions", {})
    assert acts.get("builtin_workflow_verified") is True
    assert acts.get("builtin_workflow_reset_verified") is True
    assert acts.get("workflow_crud_ui_verified") is True

    wfs = unwrap_list(hub.get("/api/v1/workflows").json_data, "workflows")
    assert any(w.get("is_builtin") is True for w in wfs)
    assert any("UI Studio Flow" in str(w.get("name", "")) for w in wfs)


def t1_w05_02(ctx: TestContext) -> None:
    """[W05] Streamlined one-page UI verifies collapsible subagents/rules, /wf-* slash badges & removed bloat."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    create_project(hub, "W05 OnePage Proj 1", local_path=str(ws.project_dir))
    create_project(hub, "W05 OnePage Proj 2")

    sandbox_custom = ws.root / "ui_custom_onepage"
    report = run_ui_smoke(
        ctx,
        hub_url,
        "desktop-workflows-studio",
        extra_args=["--sandbox-dir", str(sandbox_custom)],
        timeout_s=120.0,
    )
    acts = report.get("actions", {})
    assert acts.get("onepage_collapsible_ui_verified") is True
    assert acts.get("builtin_workflow_verified") is True
    wfs = unwrap_list(hub.get("/api/v1/workflows").json_data, "workflows")
    builtin_wf = next((w for w in wfs if w.get("is_builtin") is True), None)
    assert builtin_wf is not None and builtin_wf.get("command_slug") == "wf-默认模板", (
        f"Expected built-in command_slug 'wf-默认模板', got {builtin_wf!r}"
    )
    created_wf = next((w for w in wfs if "UI Studio Flow" in str(w.get("name", ""))), None)
    assert created_wf is not None and str(created_wf.get("command_slug", "")).startswith("wf-"), (
        f"Expected created workflow command_slug starting with 'wf-', got {created_wf!r}"
    )


def t1_w05_03(ctx: TestContext) -> None:
    """[W05] M:N project binding/unbinding via inline Planner dropdown reflects in backend project workflows."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    p1 = create_project(hub, "W05 Bind P1", local_path=str(ws.project_dir))
    p2 = create_project(hub, "W05 Bind P2")

    report = run_ui_smoke(
        ctx,
        hub_url,
        "desktop-workflows-studio",
        extra_args=["--sandbox-dir", str(ws.root / "ui_custom_bind")],
        timeout_s=120.0,
    )
    assert report.get("actions", {}).get("workflow_project_binding_ui_verified") is True
    p1_wfs = unwrap_list(hub.get(f"/api/v1/projects/{p1['id']}/workflows").json_data, "workflows")
    p2_wfs = unwrap_list(hub.get(f"/api/v1/projects/{p2['id']}/workflows").json_data, "workflows")
    # Exactly one project retains its binding after toggling P1 on, P2 on, P2 off
    assert len(p1_wfs) + len(p2_wfs) == 1, (
        f"Expected exactly 1 remaining project binding after P1 on / P2 on / P2 off, "
        f"got p1={p1_wfs!r}, p2={p2_wfs!r}"
    )


def t1_w05_04(ctx: TestContext) -> None:
    """[W05] Compact client sync panel writes sandboxed rules & Option B /workflow + /wf-* slash commands cleanly."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    create_project(hub, "W05 Sync P1", local_path=str(ws.project_dir))
    create_project(hub, "W05 Sync P2")

    report = run_ui_smoke(
        ctx,
        hub_url,
        "desktop-workflows-studio",
        extra_args=["--sandbox-dir", str(ws.root / "ui_custom_sync")],
        timeout_s=120.0,
    )
    assert report.get("actions", {}).get("workflow_sync_slash_ui_verified") is True
    codex_agents = ws.codex_dir / "AGENTS.md"
    assert codex_agents.is_file()
    assert "UI_E2E_RULE" in codex_agents.read_text(encoding="utf-8")

    wfs = unwrap_list(hub.get("/api/v1/workflows").json_data, "workflows")
    created_wf = next((w for w in wfs if "UI Studio Flow" in str(w.get("name", ""))), None)
    assert created_wf is not None
    cmd_slug = str(created_wf.get("command_slug", ""))
    assert cmd_slug.startswith("wf-")

    # Verify Option B /workflow + /wf-* slash skill/command files written on disk for default synced clients
    for skill_path in (
        ws.codex_dir / "skills" / "workflow" / "SKILL.md",
        ws.codex_dir / "skills" / "wf-默认模板" / "SKILL.md",
        ws.codex_dir / "skills" / cmd_slug / "SKILL.md",
        ws.antigravity_dir / "config" / "skills" / "workflow" / "SKILL.md",
        ws.antigravity_dir / "config" / "skills" / cmd_slug / "SKILL.md",
    ):
        assert skill_path.is_file(), f"Missing UI-synced Option B SKILL.md: {skill_path}"
        assert skill_path.read_text(encoding="utf-8").startswith("---\nname: ")

    claude_unified = ws.claude_dir / "commands" / "workflow.md"
    claude_single = ws.claude_dir / "commands" / f"{cmd_slug}.md"
    assert claude_unified.is_file() and "$ARGUMENTS" in claude_unified.read_text(encoding="utf-8")
    assert claude_single.is_file() and "UI_E2E_RULE" in claude_single.read_text(encoding="utf-8")


def t1_w05_05(ctx: TestContext) -> None:
    """[W05] Legacy pipeline jargon (切片 DAG, 周期体检, 查云编译, 规划树路径, 体检周期) is absent."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    r_views = run_ui_smoke(ctx, hub_url, "desktop-all-views")
    assert r_views.get("actions", {}).get("legacy_pipeline_jargon_absent") is True
    r_wf = run_ui_smoke(
        ctx,
        hub_url,
        "desktop-workflows-studio",
        extra_args=["--sandbox-dir", str(ws.root / "ui_custom_legacy")],
        timeout_s=120.0,
    )
    assert r_wf.get("actions", {}).get("legacy_pipeline_jargon_absent") is True


# ---------------------------------------------------------------------------
# Tier 2 — Boundary, Error & Corner Cases (5 tests)
# ---------------------------------------------------------------------------


def t2_w05_01(ctx: TestContext) -> None:
    """[W05] Empty workflow name UI guard blocks invalid save without 500 or console/page errors."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(
        ctx,
        hub_url,
        "desktop-workflows-studio",
        extra_args=["--sandbox-dir", str(ws.root / "ui_custom_empty")],
        timeout_s=120.0,
    )
    assert report.get("passed") is True
    assert report.get("console_errors") == []
    assert report.get("page_errors") == []


def t2_w05_02(ctx: TestContext) -> None:
    """[W05] Antigravity 24,000-byte ceiling preserves GEMINI.md & Workflow Studio stays healthy."""
    ws = ctx.clone_workspace(init_git=False)
    ag_rule = ws.antigravity_dir / "GEMINI.md"
    ag_rule.write_text("# AG User Rule\nKeep safe.\n", encoding="utf-8")
    before_sha = sha256_file(ag_rule)

    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    oversized = create_workflow(
        hub,
        "Oversized AG UI Flow",
        execution_rules="- Oversized Antigravity rule line.\n" * 700,
    )
    resp = hub.post(f"/api/v1/workflows/{oversized['id']}/sync", json_body={"client_ids": ["antigravity"]})
    assert resp.status in (200, 400, 409, 422)
    assert sha256_file(ag_rule) == before_sha

    report = run_ui_smoke(ctx, hub_url, "desktop-all-views")
    assert report.get("passed") is True


def t2_w05_03(ctx: TestContext) -> None:
    """[W05] Non-managed lines & Cindy .xdt-managed preserved after UI-triggered workflow sync."""
    ws = ctx.clone_workspace(init_git=False)
    xdt = ws.cindy_dir / "AGENTS.md.xdt-managed"
    xdt_sha = sha256_file(xdt)
    codex_agents = ws.codex_dir / "AGENTS.md"
    codex_outside_before = strip_managed_blocks(codex_agents.read_text(encoding="utf-8"))

    hub_url = ensure_sandbox_hub(ctx, ws)
    run_ui_smoke(
        ctx,
        hub_url,
        "desktop-workflows-studio",
        extra_args=["--sandbox-dir", str(ws.root / "ui_custom_preserve")],
        timeout_s=120.0,
    )
    assert sha256_file(xdt) == xdt_sha
    assert strip_managed_blocks(codex_agents.read_text(encoding="utf-8")).strip() == codex_outside_before.strip()


def t2_w05_04(ctx: TestContext) -> None:
    """[W05] Deleting a bound workflow leaves zero orphan UI state across advisor views."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    proj = create_project(hub, "Orphan Guard Proj", local_path=str(ws.project_dir))
    wf = create_workflow(hub, "To Be Deleted Bound Flow")
    bind_workflow_projects(hub, wf["id"], [proj["id"]])
    sync_workflow(hub, wf["id"], ["codex"])

    del_resp = hub.delete(f"/api/v1/workflows/{wf['id']}")
    assert del_resp.status in (200, 204)
    report = run_ui_smoke(ctx, hub_url, "desktop-advisor-all-subtabs", timeout_s=120.0)
    assert report.get("passed") is True
    assert report.get("overflow") is False


def t2_w05_05(ctx: TestContext) -> None:
    """[W05] Workflow Studio zero overflow at 1440x900, 960x640, 390x844 under long names."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    create_project(hub, "LongProject-" + ("X" * 65), local_path=str(ws.project_dir))
    create_workflow(
        hub,
        "LongWorkflowName-" + ("W" * 55),
        description="Long workflow description for responsive stress check",
    )
    report = run_ui_smoke(
        ctx,
        hub_url,
        "desktop-workflows-studio",
        extra_args=["--sandbox-dir", str(ws.root / "ui_custom_stress")],
        timeout_s=120.0,
    )
    assert report.get("overflow") is False
    assert report.get("actions", {}).get("advisor_pipeline_responsive_960_ok") is True
    assert report.get("actions", {}).get("advisor_pipeline_responsive_390_ok") is True


def get_tier1_tests() -> list[TestCase]:
    return [
        TestCase("T1-W05-01", 1, "W05", "[W05] Workflow Studio UI verifies built-in template, reset & CRUD persistence", ["hub", "ui", "playwright", "workspace"], t1_w05_01),
        TestCase("T1-W05-02", 1, "W05", "[W05] Streamlined one-page UI verifies collapsible controls, /wf-* badges & removed bloat", ["hub", "ui", "playwright", "workspace"], t1_w05_02),
        TestCase("T1-W05-03", 1, "W05", "[W05] M:N project binding/unbinding via inline Planner dropdown persists", ["hub", "ui", "playwright", "workspace"], t1_w05_03),
        TestCase("T1-W05-04", 1, "W05", "[W05] Compact client sync panel writes sandboxed rules & Option B /workflow + /wf-* commands", ["hub", "ui", "playwright", "workspace"], t1_w05_04),
        TestCase("T1-W05-05", 1, "W05", "[W05] Legacy pipeline jargon (切片 DAG/周期体检/查云编译) completely removed", ["hub", "ui", "playwright", "workspace"], t1_w05_05),
    ]


def get_tier2_tests() -> list[TestCase]:
    return [
        TestCase("T2-W05-01", 2, "W05", "[W05] Empty workflow name UI guard blocks invalid save without 500", ["hub", "ui", "playwright", "workspace"], t2_w05_01),
        TestCase("T2-W05-02", 2, "W05", "[W05] Antigravity 24KB cap preserves GEMINI.md & UI stays clean", ["hub", "ui", "playwright", "workspace"], t2_w05_02),
        TestCase("T2-W05-03", 2, "W05", "[W05] Non-managed lines & Cindy .xdt-managed preserved after UI sync", ["hub", "ui", "playwright", "workspace"], t2_w05_03),
        TestCase("T2-W05-04", 2, "W05", "[W05] Deleting bound workflow leaves zero orphan UI state", ["hub", "ui", "playwright", "workspace"], t2_w05_04),
        TestCase("T2-W05-05", 2, "W05", "[W05] Workflow Studio zero overflow at 1440/960/390 under long names", ["hub", "ui", "playwright", "workspace"], t2_w05_05),
    ]
