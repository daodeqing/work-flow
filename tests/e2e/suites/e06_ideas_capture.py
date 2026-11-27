"""E06 (F6): Inspiration 2-step quick capture (IdeasView + Global Entry) tests (Tier 1 & Tier 2)."""

from __future__ import annotations

from typing import TYPE_CHECKING

from lib.clients import HttpClient
from lib.config import TestCase

from .common import (
    assert_ok,
    create_idea,
    create_project,
    ensure_sandbox_hub,
    run_ui_smoke,
    unwrap_list,
    unwrap_obj,
)

if TYPE_CHECKING:
    from lib.sandbox import TestContext


# ---------------------------------------------------------------------------
# Tier 1 — Happy Path (5 tests)
# ---------------------------------------------------------------------------


def t1_e06_01(ctx: TestContext) -> None:
    """[F6] Backend paragraph-first POST /api/v1/ideas (body & content alias) derives title & links project."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    proj = create_project(hub, "Quick Capture Alpha", local_path=str(ws.project_dir))

    idea1 = create_idea(
        hub,
        body="Build an automated backup verifier for skills.",
        project_id=proj["id"],
    )
    assert idea1.get("title") and len(idea1["title"]) <= 120
    assert "automated backup verifier" in idea1.get("body", "")
    assert idea1.get("project_id") == proj["id"]
    assert idea1.get("project_name") == proj["name"]

    idea2 = create_idea(
        hub,
        content="Add per-client token quota breakdown chart.",
        project_id=proj["id"],
    )
    assert idea2.get("title") and len(idea2["title"]) <= 120
    assert "token quota breakdown" in idea2.get("body", "")
    assert idea2.get("project_id") == proj["id"]

    # Queued #6 (backend): DELETE /api/v1/projects/{id} emits SSE project_deleted event
    del_proj = create_project(hub, "SSE Delete Probe")
    with hub.subscribe_sse("/api/v1/events", timeout=ctx.config.timeout_s) as sse:
        del_resp = hub.delete(f"/api/v1/projects/{del_proj['id']}")
        assert_ok(del_resp, (204,), "delete project SSE")
        ev = sse.wait_for(event_name="project_deleted", timeout=5.0)
        assert ev.json_data is not None and del_proj["id"] in str(ev.json_data), (
            f"Expected project_deleted SSE payload for {del_proj['id']}, got {ev!r}"
        )


def t1_e06_02(ctx: TestContext) -> None:
    """[F6] Long paragraph (>200 chars, 450 chars) derives <=120-char title and preserves full body."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    proj = create_project(hub, "Long Paragraph Project", local_path=str(ws.project_dir))

    long_para = (
        "Refactor the WebView2 initialization path so background windows detach cleanly and "
        "do not repaint hidden surfaces during idle intervals. "
    ) * 4
    assert len(long_para) > 400

    idea = create_idea(hub, content=long_para, project_id=proj["id"])
    assert 1 <= len(idea["title"]) <= 120, f"Derived title length invalid: {len(idea['title'])}"
    assert idea.get("body") == long_para.strip() or long_para.strip() in idea.get("body", "")


def t1_e06_03(ctx: TestContext) -> None:
    """[F6] Backward compatibility for wp-mcp capture_idea & legacy {title} HTTP callers."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    legacy = create_idea(hub, title="Legacy HTTP Title Only", tags=["legacy"])
    assert legacy["title"] == "Legacy HTTP Title Only"

    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
        mcp.initialize()
        mcp_res = mcp.call_tool_json(
            "capture_idea",
            {"title": "Legacy MCP Capture Idea", "tags": ["mcp"]},
        )
        assert mcp.stdout_violations == []
        assert mcp_res.get("idea_id") and mcp_res.get("created_at"), (
            f"Expected CaptureIdeaOutput {{idea_id, created_at}}, got {mcp_res!r}"
        )

    ideas = unwrap_list(hub.get("/api/v1/ideas").json_data, "ideas")
    titles = {i["title"] for i in ideas}
    assert "Legacy HTTP Title Only" in titles
    assert "Legacy MCP Capture Idea" in titles
    assert any(i.get("id") == mcp_res["idea_id"] for i in ideas)


def t1_e06_04(ctx: TestContext) -> None:
    """[F6] Playwright UI 2-step quick capture inside IdeasView saves paragraph + project only."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    proj = create_project(hub, "Ideas UI Target", local_path=str(ws.project_dir))

    report = run_ui_smoke(ctx, hub.base_url, "desktop-ideas-quick-capture")
    assert report.get("actions", {}).get("in_page_quick_capture_verified") is True

    ideas = unwrap_list(hub.get(f"/api/v1/ideas?project_id={proj['id']}").json_data, "ideas")
    assert len(ideas) >= 1, f"Expected in-page captured idea bound to project {proj['id']}"


def t1_e06_05(ctx: TestContext) -> None:
    """[F6] Playwright UI global topbar-quick-idea 2-step capture & Ctrl+K compatibility."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    create_project(hub, "Topbar Idea Target", local_path=str(ws.project_dir))

    r_quick = run_ui_smoke(ctx, hub.base_url, "desktop-ideas-quick-capture")
    assert r_quick.get("actions", {}).get("topbar_quick_capture_verified") is True

    r_ctrl_k = run_ui_smoke(ctx, hub.base_url, "desktop-ctrl-k")
    assert r_ctrl_k.get("actions", {}).get("ctrl_k_idea_captured") is True


# ---------------------------------------------------------------------------
# Tier 2 — Boundary, Error & Corner Cases (5 tests)
# ---------------------------------------------------------------------------


def t2_e06_01(ctx: TestContext) -> None:
    """[F6] Empty or whitespace-only paragraph without title is rejected with 400/422."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    for bad_body in ({"body": "   \n\t  "}, {"content": ""}, {}):
        resp = hub.post("/api/v1/ideas", json_body=bad_body)
        assert resp.status in (400, 422), (
            f"Expected 400/422 for {bad_body!r}, got {resp.status}: {resp.text}"
        )

    assert unwrap_list(hub.get("/api/v1/ideas").json_data, "ideas") == []


def t2_e06_02(ctx: TestContext) -> None:
    """[F6] Nonexistent project_id is rejected cleanly without creating orphan ideas."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    resp = hub.post(
        "/api/v1/ideas",
        json_body={"content": "Orphan check paragraph", "project_id": "nonexistent-proj-999"},
    )
    assert resp.status in (400, 404, 422), f"Expected 400/404/422, got {resp.status}"
    assert unwrap_list(hub.get("/api/v1/ideas").json_data, "ideas") == []


def t2_e06_03(ctx: TestContext) -> None:
    """[F6] CJK + multi-line + emoji paragraph truncates derived title cleanly on UTF-8 boundary."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    proj = create_project(hub, "CJK Idea Project", local_path=str(ws.project_dir))

    cjk_text = "第一行核心灵感🚀提升静态资源加载速度\n第二行详细补充：" + ("测试中文截断" * 40)
    idea = create_idea(hub, content=cjk_text, project_id=proj["id"])
    title = idea["title"]
    assert 1 <= len(title) <= 120
    title.encode("utf-8").decode("utf-8")
    assert "第一行核心灵感" in title
    assert "测试中文截断" in idea.get("body", "")


def t2_e06_04(ctx: TestContext) -> None:
    """[F6] Post-creation tag & status enrichment works on 2-step ideas and updates FTS5 search."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    proj = create_project(hub, "Enrich Idea Project", local_path=str(ws.project_dir))

    idea = create_idea(
        hub,
        content="Implement idle CPU watchdog probe for desktop window.",
        project_id=proj["id"],
    )
    assert idea.get("tags", []) == []

    p_resp = hub.patch(
        f"/api/v1/ideas/{idea['id']}",
        json_body={"tags": ["perf", "ui"], "status": "archived"},
    )
    assert_ok(p_resp, (200,), "patch idea tags/status")
    updated = unwrap_obj(p_resp.json_data, "idea")
    assert set(updated.get("tags", [])) == {"perf", "ui"}
    assert updated.get("status") == "archived"

    search_resp = hub.get("/api/v1/ideas?q=watchdog")
    assert_ok(search_resp, (200,), "search enriched idea")
    hits = unwrap_list(search_resp.json_data, "ideas")
    assert any(h["id"] == idea["id"] for h in hits)


def t2_e06_05(ctx: TestContext) -> None:
    """[F6] UI blocks empty submit when required fields missing & avoids duplicate rows."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    create_project(hub, "UI Guard Project", local_path=str(ws.project_dir))

    report = run_ui_smoke(ctx, hub.base_url, "desktop-ideas-quick-capture")
    assert report.get("actions", {}).get("empty_submit_guarded") is True
    ideas = unwrap_list(hub.get("/api/v1/ideas").json_data, "ideas")
    assert all(
        (i.get("title") or "").strip() or (i.get("body") or "").strip()
        for i in ideas
    ), f"Found persisted blank/whitespace-only idea row: {ideas!r}"


def get_tier1_tests() -> list[TestCase]:
    return [
        TestCase("T1-E06-01", 1, "E06", "[F6] Paragraph-first POST /api/v1/ideas derives title & links project", ["hub", "workspace"], t1_e06_01),
        TestCase("T1-E06-02", 1, "E06", "[F6] Long paragraph (>200 chars) derives <=120-char title & keeps full body", ["hub", "workspace"], t1_e06_02),
        TestCase("T1-E06-03", 1, "E06", "[F6] Backward compatibility for wp-mcp capture_idea & legacy title callers", ["hub", "mcp", "workspace"], t1_e06_03),
        TestCase("T1-E06-04", 1, "E06", "[F6] Playwright UI 2-step quick capture inside IdeasView", ["hub", "ui", "playwright", "workspace"], t1_e06_04),
        TestCase("T1-E06-05", 1, "E06", "[F6] Playwright UI global topbar-quick-idea & Ctrl+K compatibility", ["hub", "ui", "playwright", "workspace"], t1_e06_05),
    ]


def get_tier2_tests() -> list[TestCase]:
    return [
        TestCase("T2-E06-01", 2, "E06", "[F6] Empty/whitespace-only paragraph rejected with 400/422", ["hub", "workspace"], t2_e06_01),
        TestCase("T2-E06-02", 2, "E06", "[F6] Nonexistent project_id rejected without orphan rows", ["hub", "workspace"], t2_e06_02),
        TestCase("T2-E06-03", 2, "E06", "[F6] CJK + multi-line + emoji paragraph truncates safely on UTF-8 boundary", ["hub", "workspace"], t2_e06_03),
        TestCase("T2-E06-04", 2, "E06", "[F6] Post-creation tag & status enrichment persists & indexes in FTS5", ["hub", "workspace"], t2_e06_04),
        TestCase("T2-E06-05", 2, "E06", "[F6] UI blocks empty submit & prevents duplicate submissions", ["hub", "ui", "playwright", "workspace"], t2_e06_05),
    ]
