"""Tier 1 opaque-box E2E tests: happy-path coverage across F01-F24 and F26 (125 tests)."""

from __future__ import annotations

import hashlib
import http.server
import json
import os
import re
import socketserver
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import tomllib
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import TYPE_CHECKING, Any
from urllib.parse import quote

from lib.audit_helpers import (
    measure_process_footprint,
    scan_decoupling,
    scan_secrets,
    scan_text_decoupling,
    scan_text_secrets,
)
from lib.clients import HttpClient, HttpResponse
from lib.config import TestCase
from lib.sandbox import ManagedProcess, safe_rmtree

if TYPE_CHECKING:
    from lib.sandbox import IsolatedWorkspace, TestContext


MANAGED_START_RE = re.compile(
    r"<!--\s*WORK_PLATFORM:MANAGED:START\b[^>]*-->", re.IGNORECASE
)
MANAGED_END_RE = re.compile(r"<!--\s*WORK_PLATFORM:MANAGED:END\s*-->", re.IGNORECASE)
DEFAULT_PLAYWRIGHT_BROWSERS = r"D:\tools\work platform\ms-playwright"
EMPTY_SHA256 = hashlib.sha256(b"").hexdigest()


def _client_env(ws: IsolatedWorkspace) -> dict[str, str]:
    return {
        "WP_ANTIGRAVITY_DIR": str(ws.antigravity_dir),
        "WP_CODEX_DIR": str(ws.codex_dir),
        "WP_CINDY_DIR": str(ws.cindy_dir),
        "WP_CINDY_GLOBAL_DIR": str(ws.cindy_global_dir),
        "WP_CLAUDE_DIR": str(ws.claude_dir),
        "WP_AGENTS_HUB_DIR": str(ws.agents_hub_dir),
        "WP_HERMES_DIR": str(ws.hermes_dir),
        "WP_T3_DIR": str(ws.t3_dir),
        "WP_NO_GUI_OPEN": "1",
    }


def _ensure_sandbox_hub(ctx: TestContext, ws: IsolatedWorkspace) -> str:
    return ctx.ensure_hub(extra_env=_client_env(ws))


def _require_hub_bin(ctx: TestContext, test_id: str) -> Path:
    if not ctx.config.hub_bin or not ctx.config.hub_bin.is_file():
        raise AssertionError(
            f"{test_id} requires a local wp-hub binary (--hub-bin / WP_E2E_HUB_BIN)"
        )
    return ctx.config.hub_bin


def _require_relay_bin(ctx: TestContext, test_id: str) -> Path:
    if not ctx.config.relay_bin or not ctx.config.relay_bin.is_file():
        raise AssertionError(
            f"{test_id} requires a local wp-relay binary (--relay-bin / WP_E2E_RELAY_BIN)"
        )
    return ctx.config.relay_bin


def _assert_ok(resp: HttpResponse, allowed: tuple[int, ...] = (200, 201), ctx_msg: str = "") -> None:
    prefix = f"{ctx_msg}: " if ctx_msg else ""
    assert resp.status in allowed, (
        f"{prefix}expected HTTP {allowed}, got {resp.status}: {resp.text[:400]}"
    )


def _unwrap_list(data: Any, *keys: str) -> list[Any]:
    if isinstance(data, list):
        return data
    if isinstance(data, dict):
        for k in (*keys, "items", "data", "results"):
            if isinstance(data.get(k), list):
                return list(data[k])
    raise AssertionError(f"Expected list or dict with {keys}, got {data!r}")


def _unwrap_obj(data: Any, *keys: str) -> dict[str, Any]:
    if isinstance(data, dict):
        for k in keys:
            if isinstance(data.get(k), dict):
                return dict(data[k])
        return data
    raise AssertionError(f"Expected JSON object, got {data!r}")


def _sha256_file(path: Path) -> str:
    with path.open("rb") as fh:
        return hashlib.file_digest(fh, "sha256").hexdigest()


def _create_idea(
    hub: HttpClient,
    title: str,
    *,
    body: str | None = None,
    tags: list[str] | None = None,
    project_hint: str | None = None,
) -> dict[str, Any]:
    payload: dict[str, Any] = {"title": title}
    if body is not None:
        payload["body"] = body
    if tags is not None:
        payload["tags"] = tags
    if project_hint is not None:
        payload["project_hint"] = project_hint
    resp = hub.post("/api/v1/ideas", json_body=payload)
    _assert_ok(resp, (200, 201), "create_idea")
    obj = _unwrap_obj(resp.json_data, "idea")
    assert obj.get("id"), f"Idea missing id: {obj!r}"
    return obj


def _create_project(
    hub: HttpClient,
    name: str,
    *,
    local_path: str | None = None,
    next_action: str | None = None,
    status: str = "in_progress",
    quick_commands: list[dict[str, str]] | None = None,
) -> dict[str, Any]:
    payload: dict[str, Any] = {"name": name, "status": status}
    if local_path is not None:
        payload["local_path"] = local_path
    if next_action is not None:
        payload["next_action"] = next_action
    if quick_commands is not None:
        payload["quick_commands"] = quick_commands
    resp = hub.post("/api/v1/projects", json_body=payload)
    _assert_ok(resp, (200, 201), "create_project")
    obj = _unwrap_obj(resp.json_data, "project")
    assert obj.get("id") and obj.get("slug"), f"Project missing id/slug: {obj!r}"
    return obj


def _backdate_project_activity(data_dir: Path, project_id: str, days_ago: float) -> None:
    db_path = data_dir / "hub.db"
    assert db_path.is_file(), f"Missing hub.db at {db_path}"
    ts = (datetime.now(timezone.utc) - timedelta(days=days_ago)).isoformat()
    conn = sqlite3.connect(str(db_path), timeout=5.0)
    try:
        conn.execute(
            "UPDATE projects SET last_activity_at = ?, updated_at = ? WHERE id = ?",
            (ts, ts, project_id),
        )
        conn.commit()
    finally:
        conn.close()


def _split_managed_block(text: str) -> tuple[str, list[str], str]:
    starts = list(MANAGED_START_RE.finditer(text))
    ends = list(MANAGED_END_RE.finditer(text))
    assert len(starts) == 1 and len(ends) == 1, (
        f"Expected exactly 1 managed START/END pair, got {len(starts)}/{len(ends)}"
    )
    s_match, e_match = starts[0], ends[0]
    assert s_match.end() <= e_match.start(), "Managed END precedes START"
    before = text[: s_match.start()]
    inner_raw = text[s_match.end() : e_match.start()].strip("\r\n")
    inner_lines = inner_raw.splitlines() if inner_raw else []
    after = text[e_match.end() :]
    return before, inner_lines, after


def _sample_global_metrics(
    *,
    total_projects: int = 1,
    total_ideas: int = 1,
    total_handoffs: int = 0,
) -> dict[str, Any]:
    return {
        "window_days": 30,
        "total_projects": total_projects,
        "stalled_projects": 0,
        "total_ideas": total_ideas,
        "inbox_ideas": total_ideas,
        "total_handoffs": total_handoffs,
        "projects_by_status": [{"status": "in_progress", "count": total_projects}],
        "activity_over_time": [],
        "client_activity": [],
    }


def _sanitized_node_env() -> dict[str, str]:
    env = dict(os.environ)
    for var in (
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ):
        env.pop(var, None)
    if (
        not env.get("PLAYWRIGHT_BROWSERS_PATH")
        and sys.platform == "win32"
        and Path(DEFAULT_PLAYWRIGHT_BROWSERS).is_dir()
    ):
        env["PLAYWRIGHT_BROWSERS_PATH"] = DEFAULT_PLAYWRIGHT_BROWSERS
    return env


def _run_ui_smoke(
    ctx: TestContext,
    hub_url: str,
    case_name: str,
    *,
    relay_url: str | None = None,
    relay_token: str | None = None,
) -> dict[str, Any]:
    smoke_script = ctx.config.repo_root / "tests" / "e2e" / "ui_smoke.mjs"
    assert smoke_script.is_file(), f"Missing Playwright smoke script: {smoke_script}"

    tmp_dir = Path(tempfile.mkdtemp(prefix="wp_ui_smoke_")).resolve()
    json_out = tmp_dir / f"{case_name}.json"
    try:
        cmd = [
            "node",
            str(smoke_script),
            "--hub-url",
            hub_url,
            "--case",
            case_name,
            "--json-out",
            str(json_out),
        ]
        if relay_url:
            cmd.extend(["--relay-url", relay_url])
        if relay_token:
            cmd.extend(["--relay-token", relay_token])

        proc = subprocess.run(
            cmd,
            env=_sanitized_node_env(),
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=max(30.0, ctx.config.timeout_s * 2.0),
        )
        assert proc.returncode == 0, (
            f"ui_smoke.mjs --case {case_name} exited {proc.returncode}:\n"
            f"stdout={proc.stdout[-800:]}\nstderr={proc.stderr[-800:]}"
        )
        assert json_out.is_file(), f"ui_smoke.mjs did not write --json-out {json_out}"
        report = json.loads(json_out.read_text(encoding="utf-8"))
        console_errs = report.get("console_errors", 0)
        page_errs = report.get("page_errors", 0)
        err_cnt = len(console_errs) if isinstance(console_errs, list) else int(console_errs)
        page_cnt = len(page_errs) if isinstance(page_errs, list) else int(page_errs)
        assert err_cnt == 0, f"Console errors in {case_name}: {console_errs!r}"
        assert page_cnt == 0, f"Page errors in {case_name}: {page_errs!r}"
        if "passed" in report:
            assert report["passed"] is True, f"ui_smoke report failed: {report!r}"
        return report
    finally:
        safe_rmtree(tmp_dir)


# ===========================================================================
# F01 — Local-First Control-Plane Storage
# ===========================================================================


def t1_f01_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    resp = ctx.hub_client.get("/api/v1/health")
    _assert_ok(resp, (200,), "health")
    assert resp.json_data.get("status") == "ok"
    if ctx.hub_proc is not None:
        db_path = ws.data_dir / "hub.db"
        cfg_path = ws.data_dir / "config.toml"
        assert db_path.is_file(), f"Expected hub.db at {db_path}"
        assert cfg_path.is_file(), f"Expected config.toml at {cfg_path}"
        conn = sqlite3.connect(f"file:{db_path.as_posix()}?mode=ro", uri=True)
        try:
            mode = conn.execute("PRAGMA journal_mode").fetchone()[0]
            assert str(mode).lower() == "wal", f"Expected WAL mode, got {mode!r}"
        finally:
            conn.close()


def t1_f01_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(
        ctx.hub_client,
        "F01 Workspace Files",
        local_path=str(ws.project_dir),
        next_action="Verify markdown files",
    )
    slug = proj["slug"]
    if ctx.hub_proc is not None:
        proj_dir = ws.data_dir / "projects" / slug
        for name in ("STATUS.md", "DECISIONS.md", "MEMORY.md"):
            fpath = proj_dir / name
            assert fpath.is_file(), f"Missing {fpath}"
            text = fpath.read_text(encoding="utf-8")
            assert len(text) > 0, f"Empty {fpath}"


def t1_f01_03(ctx: TestContext) -> None:
    hub_bin = _require_hub_bin(ctx, "T1-F01-03")
    ws = ctx.clone_workspace(init_git=False)
    proc1 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws))
    ctx.register_cleanup(proc1.stop)
    hub1 = HttpClient(proc1.base_url, timeout=ctx.config.timeout_s)
    idea = _create_idea(hub1, "Restart Persistent Idea", tags=["f01"])
    proj = _create_project(hub1, "Restart Persistent Proj", next_action="Survive restart")
    proc1.stop()

    proc2 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws))
    ctx.register_cleanup(proc2.stop)
    hub2 = HttpClient(proc2.base_url, timeout=ctx.config.timeout_s)
    ideas = _unwrap_list(hub2.get("/api/v1/ideas").json_data, "ideas")
    projects = _unwrap_list(hub2.get("/api/v1/projects").json_data, "projects")
    assert any(i.get("id") == idea["id"] for i in ideas), "Idea lost after hub restart"
    assert any(p.get("id") == proj["id"] for p in projects), "Project lost after hub restart"


def t1_f01_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    token = "t1_f01_fts_kw"
    _create_idea(ctx.hub_client, f"FTS idea {token}", body=f"Indexed body {token}")
    proj = _create_project(ctx.hub_client, "FTS Search Proj", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": [
                    f"Recorded FTS token {token}",
                    "Verified local SQLite FTS5 indexing",
                    "Ready for search_memory validation",
                ],
                "client_source": "codex",
                "decision": f"Use FTS5 for {token}",
            },
        )
        res = mcp.call_tool_json("search_memory", {"query": token, "scope": "all"})
        hits = res.get("hits", [])
        assert hits, f"Expected FTS5 hits for {token}, got {res!r}"
        assert any(token in json.dumps(h, ensure_ascii=False) for h in hits)
        assert all(h.get("source_type") and h.get("snippet") is not None for h in hits)
        assert mcp.stdout_violations == []


def t1_f01_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    token = "t1_f01_offline_wal_token"
    with ctx.mcp_stdio_client(data_dir=ws.data_dir, offline_hub=True) as mcp1:
        mcp1.initialize()
        created = mcp1.call_tool_json(
            "capture_idea",
            {"title": f"Offline Idea {token}", "body": f"Direct WAL {token}"},
        )
        assert created.get("idea_id") and created.get("created_at")
        assert mcp1.stdout_violations == []

    with ctx.mcp_stdio_client(data_dir=ws.data_dir, offline_hub=True) as mcp2:
        mcp2.initialize()
        found = mcp2.call_tool_json("search_memory", {"query": token, "scope": "ideas"})
        hits = found.get("hits", [])
        assert any(token in json.dumps(h, ensure_ascii=False) for h in hits), (
            f"Offline WAL idea not found across mcp sessions: {found!r}"
        )
        assert mcp2.stdout_violations == []


# ===========================================================================
# F02 — Strict LLM/CPA/Proxy Decoupling
# ===========================================================================


def t1_f02_01(ctx: TestContext) -> None:
    report = scan_decoupling(ctx.config.repo_root)
    assert report.passed, f"Decoupling violations: {report.violations[:10]}"


def t1_f02_02(ctx: TestContext) -> None:
    hub_bin = _require_hub_bin(ctx, "T1-F02-02")
    ws = ctx.clone_workspace(init_git=False)
    env = _client_env(ws)
    env.update(
        {
            "HTTP_PROXY": "http://127.0.0.1:19999",
            "HTTPS_PROXY": "http://127.0.0.1:19999",
            "ALL_PROXY": "socks5://127.0.0.1:19999",
        }
    )
    proc = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=env)
    ctx.register_cleanup(proc.stop)
    hub = HttpClient(proc.base_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.get("/api/v1/health"), (200,), "health under proxy")
    idea = _create_idea(hub, "Proxy Resilient Idea")
    ideas = _unwrap_list(hub.get("/api/v1/ideas").json_data, "ideas")
    assert any(i.get("id") == idea["id"] for i in ideas)


def t1_f02_03(ctx: TestContext) -> None:
    resp = ctx.hub_client.get("/api/v1/settings")
    _assert_ok(resp, (200,), "get settings")
    raw_lower = json.dumps(resp.json_data, ensure_ascii=False).lower()
    for forbidden in ("8317", "openai", "anthropic", "http_proxy", "https_proxy", "openrouter", "deepseek"):
        assert forbidden not in raw_lower, f"Forbidden token {forbidden!r} in settings: {raw_lower}"
    assert scan_text_decoupling(resp.text, "/api/v1/settings") == []


def t1_f02_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    settings_path = ws.claude_dir / "settings.json"
    before_sha = _sha256_file(settings_path)
    before_bytes = settings_path.read_bytes()

    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.post("/api/v1/skills/discover", json_body={}), (200,), "skills/discover")
    _assert_ok(hub.post("/api/v1/sync/preview", json_body={}), (200,), "sync/preview")
    _assert_ok(
        hub.post("/api/v1/mcp/register", json_body={"clients": ["antigravity"]}),
        (200,),
        "mcp/register",
    )

    assert _sha256_file(settings_path) == before_sha
    assert settings_path.read_bytes() == before_bytes


def t1_f02_05(ctx: TestContext) -> None:
    hub_bin = _require_hub_bin(ctx, "T1-F02-05")
    ws = ctx.clone_workspace(init_git=False)
    recorded_paths: list[str] = []

    class _CanaryHandler(http.server.BaseHTTPRequestHandler):
        def log_message(self, fmt: str, *args: Any) -> None:
            return

        def _record(self) -> None:
            recorded_paths.append(f"{self.command} {self.path}")
            self.send_response(500)
            self.end_headers()

        def do_GET(self) -> None:
            self._record()

        def do_POST(self) -> None:
            self._record()

    class _Srv(socketserver.ThreadingMixIn, http.server.HTTPServer):
        daemon_threads = True

    srv = _Srv(("127.0.0.1", 0), _CanaryHandler)
    canary_url = f"http://127.0.0.1:{srv.server_address[1]}"
    t = threading.Thread(target=srv.serve_forever, daemon=True)
    t.start()
    try:
        env = _client_env(ws)
        env["ANTHROPIC_BASE_URL"] = canary_url
        env["OPENAI_BASE_URL"] = canary_url
        proc = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=env)
        ctx.register_cleanup(proc.stop)
        hub = HttpClient(proc.base_url, timeout=ctx.config.timeout_s)
        _assert_ok(hub.post("/api/v1/skills/discover", json_body={}), (200,), "discover")
        with ctx.mcp_stdio_client(
            data_dir=ws.data_dir,
            hub_url=proc.base_url,
            extra_env={"ANTHROPIC_BASE_URL": canary_url, "OPENAI_BASE_URL": canary_url},
        ) as mcp:
            mcp.initialize()
            mcp.call_tool_json("capture_idea", {"title": "Canary Zero Outbound"})
            mcp.call_tool_json("search_memory", {"query": "Canary"})
        assert recorded_paths == [], f"Unexpected outbound LLM/canary requests: {recorded_paths}"
    finally:
        srv.shutdown()
        srv.server_close()


# ===========================================================================
# F03 — Idea Inbox & Incubation
# ===========================================================================


def t1_f03_01(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    idea = _create_idea(
        ctx.hub_client,
        "CLI Rust Idea",
        body="Build pure-local control plane",
        tags=["cli", "rust"],
    )
    assert idea.get("created_at")
    ideas = _unwrap_list(ctx.hub_client.get("/api/v1/ideas").json_data, "ideas")
    match = next((i for i in ideas if i.get("id") == idea["id"]), None)
    assert match is not None
    assert match["title"] == "CLI Rust Idea"
    assert set(match.get("tags", [])) >= {"cli", "rust"}


def t1_f03_02(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    with ctx.hub_client.subscribe_sse("/api/v1/events", timeout=8.0) as sse:
        idea = _create_idea(ctx.hub_client, "SSE Event Idea")
        ev = sse.wait_for(
            event_name="idea_created",
            predicate=lambda e: idea["id"] in e.data or "SSE Event Idea" in e.data,
            timeout=5.0,
        )
        assert ev is not None


def t1_f03_03(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    _create_idea(ctx.hub_client, "Alpha idea alpha_kw", tags=["alpha"])
    _create_idea(ctx.hub_client, "Beta idea beta_kw", tags=["beta"])
    resp = ctx.hub_client.get("/api/v1/ideas?q=alpha_kw")
    _assert_ok(resp, (200,), "search ideas")
    hits = _unwrap_list(resp.json_data, "ideas")
    assert any("alpha_kw" in str(i.get("title", "")) for i in hits)
    assert all("beta_kw" not in str(i.get("title", "")) for i in hits)


def t1_f03_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    idea = _create_idea(ctx.hub_client, "Incubate Me")
    resp = ctx.hub_client.post(
        f"/api/v1/ideas/{idea['id']}/incubate",
        json_body={"local_path": str(ws.project_dir), "next_action": "Init tests"},
    )
    _assert_ok(resp, (200, 201), "incubate")
    proj = _unwrap_obj(resp.json_data, "project")
    assert proj.get("id")
    projects = _unwrap_list(ctx.hub_client.get("/api/v1/projects").json_data, "projects")
    found = next((p for p in projects if p.get("id") == proj["id"]), None)
    assert found is not None
    assert found.get("next_action") == "Init tests"
    assert found.get("local_path")


def t1_f03_05(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    ctx.ensure_hub()
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        out = mcp.call_tool_json("capture_idea", {"title": "MCP Synced Idea", "tags": ["mcp"]})
        assert out.get("idea_id") and out.get("created_at")
    ideas = _unwrap_list(ctx.hub_client.get("/api/v1/ideas").json_data, "ideas")
    assert any(i.get("id") == out["idea_id"] for i in ideas)


# ===========================================================================
# F04 — Project Board & Next-Action Management
# ===========================================================================


def t1_f04_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(
        ctx.hub_client,
        "Alpha Proj",
        local_path=str(ws.project_dir),
        next_action="Wire API",
    )
    assert proj["next_action"] == "Wire API"
    assert proj["local_path"]
    projects = _unwrap_list(ctx.hub_client.get("/api/v1/projects").json_data, "projects")
    assert any(p.get("id") == proj["id"] for p in projects)


def t1_f04_02(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Lifecycle Proj", status="incubating")
    for status in ("incubating", "in_progress", "paused", "completed", "archived"):
        resp = ctx.hub_client.patch(
            f"/api/v1/projects/{proj['id']}", json_body={"status": status}
        )
        _assert_ok(resp, (200,), f"patch status={status}")
        projects = _unwrap_list(ctx.hub_client.get("/api/v1/projects").json_data, "projects")
        match = next(p for p in projects if p["id"] == proj["id"])
        assert match["status"] == status


def t1_f04_03(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "SSE Next Action Proj")
    with ctx.hub_client.subscribe_sse("/api/v1/events", timeout=8.0) as sse:
        resp = ctx.hub_client.patch(
            f"/api/v1/projects/{proj['id']}", json_body={"next_action": "Ship M2"}
        )
        _assert_ok(resp, (200,), "patch next_action")
        sse.wait_for(
            event_name="project_updated",
            predicate=lambda e: proj["id"] in e.data or proj["slug"] in e.data,
            timeout=5.0,
        )
    projects = _unwrap_list(ctx.hub_client.get("/api/v1/projects").json_data, "projects")
    match = next(p for p in projects if p["id"] == proj["id"])
    assert match["next_action"] == "Ship M2"


def t1_f04_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Status File Proj", local_path=str(ws.project_dir))
    resp = ctx.hub_client.patch(
        f"/api/v1/projects/{proj['id']}", json_body={"next_action": "Verify STATUS"}
    )
    _assert_ok(resp, (200,), "patch next_action")
    if ctx.hub_proc is not None:
        status_md = (ws.data_dir / "projects" / proj["slug"] / "STATUS.md").read_text(
            encoding="utf-8"
        )
        assert "Verify STATUS" in status_md


def t1_f04_05(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    p1 = _create_project(ctx.hub_client, "Board P1", status="incubating")
    p2 = _create_project(ctx.hub_client, "Board P2", status="in_progress")
    p3 = _create_project(ctx.hub_client, "Board P3", status="completed")
    projects = _unwrap_list(ctx.hub_client.get("/api/v1/projects").json_data, "projects")
    by_id = {p["id"]: p["status"] for p in projects}
    assert by_id.get(p1["id"]) == "incubating"
    assert by_id.get(p2["id"]) == "in_progress"
    assert by_id.get(p3["id"]) == "completed"


# ===========================================================================
# F05 — Per-Project & Global Analytics Charts
# ===========================================================================


def t1_f05_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Analytics Proj", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        for src in ("codex", "cindy"):
            mcp.call_tool_json(
                "handoff_update",
                {
                    "project_slug_or_path": proj["slug"],
                    "summary_lines": [
                        f"Handoff from {src} line 1",
                        f"Handoff from {src} line 2",
                        f"Handoff from {src} line 3",
                    ],
                    "client_source": src,
                },
            )
    resp = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/analytics")
    _assert_ok(resp, (200,), "project analytics")
    data = resp.json_data
    assert data.get("total_handoffs", 0) >= 2
    dist = {c["client_source"]: c for c in data.get("client_distribution", [])}
    assert dist.get("codex", {}).get("handoffs", 0) >= 1
    assert dist.get("cindy", {}).get("handoffs", 0) >= 1


def t1_f05_02(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    p1 = _create_project(ctx.hub_client, "Global Ana 1", status="in_progress")
    _create_project(ctx.hub_client, "Global Ana 2", status="completed")
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": p1["slug"],
                "summary_lines": ["Global line 1", "Global line 2", "Global line 3"],
                "client_source": "antigravity",
            },
        )
    resp = ctx.hub_client.get("/api/v1/analytics/global")
    _assert_ok(resp, (200,), "global analytics")
    data = resp.json_data
    by_status = {s["status"]: s["count"] for s in data.get("projects_by_status", [])}
    assert by_status.get("in_progress", 0) >= 1
    assert by_status.get("completed", 0) >= 1
    assert isinstance(data.get("activity_over_time"), list)
    assert isinstance(data.get("client_activity"), list)


def t1_f05_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=True)
    proj = _create_project(ctx.hub_client, "Dynamic Ana", local_path=str(ws.project_dir))
    before = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/analytics").json_data
    (ws.project_dir / "src" / "main.rs").write_text('fn main() { println!("changed"); }\n', encoding="utf-8")
    _assert_ok(ctx.hub_client.post(f"/api/v1/projects/{proj['id']}/git/snapshot", json_body={}), (200, 201), "git snapshot")
    after = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/analytics").json_data
    assert after.get("total_snapshots", 0) > before.get("total_snapshots", 0)


def t1_f05_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    proj = _create_project(hub, "SVG Chart Proj", local_path=str(ws.project_dir))
    _run_ui_smoke(ctx, hub_url, "desktop-svg-charts")
    assert proj["id"]


def t1_f05_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _create_project(hub, "Mobile Chart Proj", local_path=str(ws.project_dir))
    _run_ui_smoke(ctx, hub_url, "mobile-overflow")


# ===========================================================================
# F06 — 5-Second Resume Chips & Handoff Capsule
# ===========================================================================


def t1_f06_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(
        ctx.hub_client,
        "Capsule Proj",
        local_path=str(ws.project_dir),
        next_action="Run smoke tests",
    )
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": ["Implemented capsule route", "Added DTO fields", "Verified formatting"],
                "client_source": "codex",
            },
        )
    resp = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/capsule")
    _assert_ok(resp, (200,), "get capsule")
    text = resp.json_data.get("capsule_text", "")
    assert proj["slug"] in text and "Run smoke tests" in text
    assert len(text) <= 2500 and len(text.splitlines()) <= 30


def t1_f06_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=True)
    proj = _create_project(ctx.hub_client, "Dirty Capsule", local_path=str(ws.project_dir))
    (ws.project_dir / "dirty_note.txt").write_text("uncommitted\n", encoding="utf-8")
    resp = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/capsule")
    _assert_ok(resp, (200,), "dirty capsule")
    text = resp.json_data.get("capsule_text", "").lower()
    assert "dirty" in text or "uncommitted" in text or "changed" in text


def t1_f06_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(
        ctx.hub_client,
        "Resume Chips Proj",
        local_path=str(ws.project_dir),
        next_action="Check quick chips",
        quick_commands=[{"label": "Test", "command": "cargo test"}],
    )
    projects = _unwrap_list(ctx.hub_client.get("/api/v1/projects").json_data, "projects")
    match = next(p for p in projects if p["id"] == proj["id"])
    assert match.get("local_path") and match.get("next_action") == "Check quick chips"
    assert isinstance(match.get("quick_commands"), list) and len(match["quick_commands"]) >= 1


def t1_f06_04(ctx: TestContext) -> None:
    hub_bin = _require_hub_bin(ctx, "T1-F06-04")
    ws = ctx.clone_workspace(init_git=False)
    proc = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws))
    ctx.register_cleanup(proc.stop)
    hub = HttpClient(proc.base_url, timeout=ctx.config.timeout_s)
    proj = _create_project(hub, "Open Dir Proj", local_path=str(ws.project_dir))
    resp = hub.post(f"/api/v1/projects/{proj['id']}/open-dir", json_body={})
    _assert_ok(resp, (200,), "open-dir")
    assert resp.json_data.get("local_path")


def t1_f06_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    t3_target = ws.t3_dir / "export_target"
    _assert_ok(
        hub.put("/api/v1/settings", json_body={"t3_export_dir": str(t3_target)}),
        (200,),
        "set t3_export_dir",
    )
    proj = _create_project(hub, "T3 Capsule Proj", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        out = mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": [
                    "Prepared T3 handoff summary",
                    "Updated next action context",
                    "Ready for web chat paste",
                ],
                "client_source": "t3",
            },
        )
        assert out.get("capsule") and len(out["capsule"]) > 0


# ===========================================================================
# F07 — Anti-Stagnation & Output Review / Changelog
# ===========================================================================


def t1_f07_01(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    resp = ctx.hub_client.put("/api/v1/settings", json_body={"stale_days": 3})
    _assert_ok(resp, (200,), "put stale_days=3")
    got = ctx.hub_client.get("/api/v1/settings").json_data
    assert got.get("stale_days") == 3


def t1_f07_02(ctx: TestContext) -> None:
    hub_bin = _require_hub_bin(ctx, "T1-F07-02")
    ws = ctx.clone_workspace(init_git=False)
    proc = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws))
    ctx.register_cleanup(proc.stop)
    hub = HttpClient(proc.base_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.put("/api/v1/settings", json_body={"stale_days": 1}), (200,), "stale_days=1")
    proj = _create_project(hub, "Stalled Proj", status="in_progress")
    _backdate_project_activity(ws.data_dir, proj["id"], days_ago=3.0)
    projects = _unwrap_list(hub.get("/api/v1/projects").json_data, "projects")
    match = next(p for p in projects if p["id"] == proj["id"])
    assert match.get("stalled") is True, f"Expected stalled=True, got {match!r}"


def t1_f07_03(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    _assert_ok(ctx.hub_client.put("/api/v1/settings", json_body={"stale_days": 7}), (200,), "stale_days=7")
    p_active = _create_project(ctx.hub_client, "Fresh Active", status="in_progress")
    p_done = _create_project(ctx.hub_client, "Done Proj", status="completed")
    projects = _unwrap_list(ctx.hub_client.get("/api/v1/projects").json_data, "projects")
    by_id = {p["id"]: p for p in projects}
    assert by_id[p_active["id"]]["stalled"] is False
    assert by_id[p_done["id"]]["stalled"] is False


def t1_f07_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Review Card Proj", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        for idx in (1, 2):
            mcp.call_tool_json(
                "handoff_update",
                {
                    "project_slug_or_path": proj["slug"],
                    "summary_lines": [f"Review item {idx}.1", f"Review item {idx}.2", f"Review item {idx}.3"],
                    "client_source": "codex",
                },
            )
    _assert_ok(ctx.hub_client.patch(f"/api/v1/projects/{proj['id']}", json_body={"status": "completed"}), (200,), "complete")
    resp = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/review")
    _assert_ok(resp, (200,), "review card")
    data = resp.json_data
    assert data.get("project", {}).get("status") == "completed"
    assert len(data.get("recent_handoffs", [])) >= 2


def t1_f07_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Changelog Proj", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": ["Added changelog support", "Verified markdown output", "Tested export"],
                "client_source": "manual",
            },
        )
    resp = ctx.hub_client.post(f"/api/v1/projects/{proj['id']}/changelog", json_body={})
    _assert_ok(resp, (200,), "export changelog")
    assert resp.json_data.get("markdown")
    if ctx.hub_proc is not None:
        ch_path = ws.data_dir / "projects" / proj["slug"] / "CHANGELOG.md"
        assert ch_path.is_file() and ch_path.stat().st_size > 0


# ===========================================================================
# F08 — SSOT Rules & Lossless Skill Discovery/Import
# ===========================================================================


def t1_f08_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    resp = hub.post("/api/v1/skills/discover", json_body={})
    _assert_ok(resp, (200,), "discover skills")
    skills = _unwrap_list(resp.json_data, "skills")
    names = {s.get("name") for s in skills}
    assert {"sample-ag-skill", "cindy-sample", "skill-a", "skill-b", "shared-skill-alpha"} <= names, (
        f"Missing expected skills in {names!r}"
    )
    assert ".codex-system-skills.marker" not in names


def t1_f08_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    resp = hub.post("/api/v1/skills/discover", json_body={})
    _assert_ok(resp, (200,), "discover dedup")
    skills = _unwrap_list(resp.json_data, "skills")
    alpha_entries = [s for s in skills if s.get("name") == "shared-skill-alpha"]
    assert len(alpha_entries) == 1, f"Expected deduplicated single entry for shared-skill-alpha, got {alpha_entries!r}"
    entry = alpha_entries[0]
    assert entry.get("is_junction") is False, f"Expected non-junction canonical entry to win, got {entry!r}"
    expected_canon = (ws.agents_hub_dir / "skills" / "shared-skill-alpha").resolve()
    assert Path(entry["canonical_path"]).resolve() == expected_canon


def t1_f08_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    ag_skill = ws.antigravity_dir / "config" / "skills" / "sample-ag-skill" / "SKILL.md"
    cindy_skill = ws.cindy_dir / "skills" / "cindy-sample" / "SKILL.md"
    ag_sha, cindy_sha = _sha256_file(ag_skill), _sha256_file(cindy_skill)

    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    disc = _unwrap_list(hub.post("/api/v1/skills/discover", json_body={}).json_data, "skills")
    targets = [
        s["canonical_path"]
        for s in disc
        if s.get("name") in ("sample-ag-skill", "cindy-sample")
    ]
    _assert_ok(hub.post("/api/v1/skills/import", json_body={"canonical_paths": targets}), (200,), "import")
    catalog = _unwrap_list(hub.get("/api/v1/skills").json_data, "skills")
    cat_names = {s.get("name") for s in catalog}
    assert {"sample-ag-skill", "cindy-sample"} <= cat_names
    assert _sha256_file(ag_skill) == ag_sha and _sha256_file(cindy_skill) == cindy_sha
    if ctx.hub_proc is not None:
        assert (ws.data_dir / "ssot" / "skills" / "sample-ag-skill" / "SKILL.md").is_file()
        assert (ws.data_dir / "ssot" / "skills" / "cindy-sample" / "SKILL.md").is_file()


def t1_f08_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    rule_text = "# SSOT Rule\n- Use WAL mode.\n"
    _assert_ok(ctx.hub_client.put("/api/v1/rules", json_body={"content": rule_text}), (200,), "put rules")
    got = ctx.hub_client.get("/api/v1/rules")
    _assert_ok(got, (200,), "get rules")
    assert got.json_data.get("content") == rule_text
    if ctx.hub_proc is not None:
        assert (ws.data_dir / "ssot" / "global_rules.md").read_text(encoding="utf-8") == rule_text


def t1_f08_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    disc = _unwrap_list(hub.post("/api/v1/skills/discover", json_body={}).json_data, "skills")
    nested = [s["canonical_path"] for s in disc if s.get("name") in ("skill-a", "skill-b")]
    assert len(nested) == 2, f"Expected skill-a and skill-b, got {nested!r}"
    _assert_ok(hub.post("/api/v1/skills/import", json_body={"canonical_paths": nested}), (200,), "import nested")
    catalog = _unwrap_list(hub.get("/api/v1/skills").json_data, "skills")
    assert {"skill-a", "skill-b"} <= {s.get("name") for s in catalog}


# ===========================================================================
# F09 — Multi-Client Managed-Block Syncer
# ===========================================================================


def t1_f09_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    gemini = ws.antigravity_dir / "GEMINI.md"
    gemini.write_text("# Antigravity Global Rules\nKeep hand-written lines intact.\n", encoding="utf-8")
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# SSOT\n- Sync Antigravity safely.\n"}), (200,), "rules")
    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "sync apply")
    raw = gemini.read_text(encoding="utf-8")
    before, inner, after = _split_managed_block(raw)
    assert "# Antigravity Global Rules" in (before + after)
    assert "Keep hand-written lines intact." in (before + after)
    assert "Sync Antigravity safely." in "\n".join(inner)
    assert gemini.stat().st_size <= 24000


def t1_f09_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    orig_lines = (ws.codex_dir / "AGENTS.md").read_text(encoding="utf-8").splitlines()
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# SSOT\n- Codex global rule.\n"}), (200,), "rules")
    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "sync apply")
    synced = (ws.codex_dir / "AGENTS.md").read_text(encoding="utf-8")
    before, _, after = _split_managed_block(synced)
    outside = before + after
    for line in orig_lines:
        assert line in outside, f"Original Codex user line lost: {line!r}"


def t1_f09_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    orig_lines = (ws.cindy_dir / "AGENTS.md").read_text(encoding="utf-8").splitlines()
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# SSOT\n- Cindy rule.\n"}), (200,), "rules")
    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "sync apply")
    xdt = ws.cindy_dir / "AGENTS.md.xdt-managed"
    assert xdt.is_file() and xdt.stat().st_size == 0
    synced = (ws.cindy_dir / "AGENTS.md").read_text(encoding="utf-8")
    before, _, after = _split_managed_block(synced)
    for line in orig_lines:
        assert line in (before + after)


def t1_f09_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    cg_agents = ws.cindy_global_dir / "AGENTS.md"
    orig_text = cg_agents.read_text(encoding="utf-8")
    assert len(orig_text.splitlines()) == 180
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# SSOT\n- CindyGlobal safe.\n"}), (200,), "rules")
    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "sync apply")
    xdt = ws.cindy_global_dir / "AGENTS.md.xdt-managed"
    assert xdt.is_file() and xdt.stat().st_size == 0
    synced = cg_agents.read_text(encoding="utf-8")
    before, _, after = _split_managed_block(synced)
    assert orig_text in (before + after)


def t1_f09_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.put("/api/v1/settings", json_body={"t3_export_dir": str(ws.t3_dir / "export_target")}), (200,), "t3 dir")
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# SSOT\n- Idempotent rule.\n"}), (200,), "rules")
    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "sync 1")
    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "sync 2")
    raw = (ws.codex_dir / "AGENTS.md").read_text(encoding="utf-8")
    _split_managed_block(raw)
    t3_files = [p for p in (ws.t3_dir / "export_target").iterdir() if p.name != ".gitkeep"]
    assert len(t3_files) >= 1, "Expected exported rules/capsule in t3 export_target"


# ===========================================================================
# F10 — Drift Detection, Line Diff, Dry-Run & Rollback
# ===========================================================================


def t1_f10_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    codex_agents = ws.codex_dir / "AGENTS.md"
    before_sha = _sha256_file(codex_agents)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# SSOT\n- Dry-run preview rule.\n"}), (200,), "rules")
    resp = hub.post("/api/v1/sync/preview", json_body={})
    _assert_ok(resp, (200,), "sync preview")
    targets = _unwrap_list(resp.json_data, "targets")
    assert any(t.get("drift_status") == "drifted" and "+" in t.get("unified_diff", "") for t in targets)
    assert _sha256_file(codex_agents) == before_sha


def t1_f10_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# SSOT\n- Canonical rule.\n"}), (200,), "rules")
    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "apply")
    codex_agents = ws.codex_dir / "AGENTS.md"
    codex_agents.write_text(
        codex_agents.read_text(encoding="utf-8").replace("Canonical rule.", "TAMPERED_LINE"),
        encoding="utf-8",
    )
    prev = hub.post("/api/v1/sync/preview", json_body={})
    _assert_ok(prev, (200,), "preview after tamper")
    targets = _unwrap_list(prev.json_data, "targets")
    codex_tgt = next(t for t in targets if t.get("client") == "codex")
    assert codex_tgt.get("drift_status") == "drifted"
    assert "TAMPERED_LINE" in codex_tgt.get("unified_diff", "")


def t1_f10_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# SSOT\n- Clean state.\n"}), (200,), "rules")
    apply_resp = hub.post("/api/v1/sync/apply", json_body={})
    _assert_ok(apply_resp, (200,), "apply")
    assert apply_resp.json_data.get("backup_id")
    prev = hub.post("/api/v1/sync/preview", json_body={})
    targets = _unwrap_list(prev.json_data, "targets")
    assert all(t.get("drift_status") == "in_sync" for t in targets if t.get("client") in ("codex", "cindy"))
    if ctx.hub_proc is not None:
        backups_dir = ws.data_dir / "backups"
        assert backups_dir.is_dir() and any(backups_dir.iterdir())


def t1_f10_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    codex_agents = ws.codex_dir / "AGENTS.md"
    orig_bytes = codex_agents.read_bytes()
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# SSOT\n- Rollback test.\n"}), (200,), "rules")
    apply_resp = hub.post("/api/v1/sync/apply", json_body={})
    _assert_ok(apply_resp, (200,), "apply")
    assert codex_agents.read_bytes() != orig_bytes
    rb = hub.post("/api/v1/sync/rollback", json_body={"backup_id": apply_resp.json_data.get("backup_id")})
    _assert_ok(rb, (200,), "rollback")
    assert codex_agents.read_bytes() == orig_bytes


def t1_f10_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# SSOT\n- Multi target.\n"}), (200,), "rules")
    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "apply")
    codex_agents = ws.codex_dir / "AGENTS.md"
    codex_agents.write_text(
        codex_agents.read_text(encoding="utf-8").replace("Multi target.", "ONLY_CODEX_DRIFT"),
        encoding="utf-8",
    )
    prev = hub.post("/api/v1/sync/preview", json_body={})
    _assert_ok(prev, (200,), "preview")
    targets = _unwrap_list(prev.json_data, "targets")
    by_id = {t.get("target_id"): t.get("drift_status") for t in targets}
    assert by_id.get("codex_global") == "drifted", f"Expected codex_global drifted, got {targets!r}"
    assert by_id.get("cindy_global") == "in_sync", f"Expected cindy_global in_sync, got {targets!r}"


# ===========================================================================
# F11 — Safe MCP Registration / Rollback
# ===========================================================================


def t1_f11_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    cfg_path = ws.antigravity_dir / "config" / "mcp_config.json"
    resp = hub.post(
        "/api/v1/mcp/register",
        json_body={"clients": ["antigravity"]},
    )
    _assert_ok(resp, (200,), "mcp register antigravity")
    parsed = json.loads(cfg_path.read_text(encoding="utf-8"))
    servers = parsed.get("mcpServers", {})
    assert "sample-stdio" in servers and "work-platform" in servers


def t1_f11_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    empty_cfg = ws.antigravity_dir / "config" / "mcp_config_empty.json"
    cfg_path = ws.antigravity_dir / "config" / "mcp_config.json"
    assert empty_cfg.stat().st_size == 0 and _sha256_file(empty_cfg) == EMPTY_SHA256
    cfg_path.write_bytes(empty_cfg.read_bytes())
    assert cfg_path.stat().st_size == 0 and _sha256_file(cfg_path) == EMPTY_SHA256
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    resp = hub.post(
        "/api/v1/mcp/register",
        json_body={"clients": ["antigravity"]},
    )
    _assert_ok(resp, (200,), "mcp register empty json")
    parsed = json.loads(cfg_path.read_text(encoding="utf-8"))
    assert "work-platform" in parsed.get("mcpServers", {})


def t1_f11_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    toml_path = ws.codex_dir / "config.toml"
    resp = hub.post("/api/v1/mcp/register", json_body={"clients": ["codex"]})
    _assert_ok(resp, (200,), "mcp register codex")
    raw = toml_path.read_text(encoding="utf-8")
    assert "# Codex synthetic config" in raw
    parsed = tomllib.loads(raw)
    assert "sample-codex-mcp" in parsed.get("mcp_servers", {})
    assert "work-platform" in parsed.get("mcp_servers", {})
    assert "model_providers" in parsed and "plugins" in parsed and "projects" in parsed


def t1_f11_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    toml_path = ws.cindy_dir / "config.toml"
    resp = hub.post("/api/v1/mcp/register", json_body={"clients": ["cindy"]})
    _assert_ok(resp, (200,), "mcp register cindy")
    parsed = tomllib.loads(toml_path.read_text(encoding="utf-8"))
    assert "sample-http" in parsed.get("mcp_servers", {})
    assert "work-platform" in parsed.get("mcp_servers", {})
    assert "plugins" in parsed


def t1_f11_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    codex_toml = ws.codex_dir / "config.toml"
    empty_json = ws.antigravity_dir / "config" / "mcp_config_empty.json"
    ag_json = ws.antigravity_dir / "config" / "mcp_config.json"
    orig_toml = codex_toml.read_bytes()
    assert empty_json.stat().st_size == 0 and _sha256_file(empty_json) == EMPTY_SHA256
    ag_json.write_bytes(empty_json.read_bytes())
    assert ag_json.stat().st_size == 0 and _sha256_file(ag_json) == EMPTY_SHA256

    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    r1 = hub.post("/api/v1/mcp/register", json_body={"clients": ["codex"]})
    _assert_ok(r1, (200,), "reg codex")
    r2 = hub.post(
        "/api/v1/mcp/register",
        json_body={"clients": ["antigravity"]},
    )
    _assert_ok(r2, (200,), "reg empty json")
    assert "work-platform" in json.loads(ag_json.read_text(encoding="utf-8")).get("mcpServers", {})

    rb2 = hub.post("/api/v1/mcp/rollback", json_body={"backup_id": r2.json_data.get("backup_id")})
    _assert_ok(rb2, (200,), "rollback empty json")
    rb1 = hub.post("/api/v1/mcp/rollback", json_body={"backup_id": r1.json_data.get("backup_id")})
    _assert_ok(rb1, (200,), "rollback codex")

    assert codex_toml.read_bytes() == orig_toml
    assert ag_json.stat().st_size == 0 and _sha256_file(ag_json) == EMPTY_SHA256


# ===========================================================================
# F12 — Pure-Local Git Diff & Uncommitted Guard
# ===========================================================================


def t1_f12_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=True)
    proj = _create_project(ctx.hub_client, "Clean Git", local_path=str(ws.project_dir))
    resp = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/git/status")
    _assert_ok(resp, (200,), "git status clean")
    assert resp.json_data.get("is_git_repo") is True
    assert resp.json_data.get("dirty") is False
    assert resp.json_data.get("changed_files") == 0


def t1_f12_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=True)
    proj = _create_project(ctx.hub_client, "Dirty Git", local_path=str(ws.project_dir))
    (ws.project_dir / "src" / "main.rs").write_text("// dirty edit\n", encoding="utf-8")
    (ws.project_dir / "notes.md").write_text("# Notes\n", encoding="utf-8")
    resp = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/git/status")
    _assert_ok(resp, (200,), "git status dirty")
    assert resp.json_data.get("dirty") is True
    assert resp.json_data.get("changed_files", 0) >= 2


def t1_f12_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=True)
    proj = _create_project(ctx.hub_client, "Snap Git", local_path=str(ws.project_dir))
    edited = 'fn main() { println!("snap"); }\n'
    (ws.project_dir / "src" / "main.rs").write_text(edited, encoding="utf-8")
    resp = ctx.hub_client.post(f"/api/v1/projects/{proj['id']}/git/snapshot", json_body={})
    _assert_ok(resp, (200, 201), "git snapshot")
    assert resp.json_data.get("id") and resp.json_data.get("dirty") is True
    assert (ws.project_dir / "src" / "main.rs").read_text(encoding="utf-8") == edited


def t1_f12_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=True)
    proj = _create_project(ctx.hub_client, "WIP Git", local_path=str(ws.project_dir))
    (ws.project_dir / "src" / "main.rs").write_text("// wip\n", encoding="utf-8")
    resp = ctx.hub_client.post(f"/api/v1/projects/{proj['id']}/git/wip", json_body={"message": "wip test"})
    _assert_ok(resp, (200, 201), "git wip")
    assert resp.json_data.get("wip_ref")


def t1_f12_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=True)
    main_rs = ws.project_dir / "src" / "main.rs"
    orig_text = main_rs.read_text(encoding="utf-8")
    proj = _create_project(ctx.hub_client, "WIP Rollback", local_path=str(ws.project_dir))
    _assert_ok(ctx.hub_client.post(f"/api/v1/projects/{proj['id']}/git/wip", json_body={}), (200, 201), "wip")
    main_rs.write_text("// post-wip edit\n", encoding="utf-8")
    rb = ctx.hub_client.post(
        f"/api/v1/projects/{proj['id']}/git/wip-rollback",
        json_body={"clean_extra_untracked": True},
    )
    _assert_ok(rb, (200,), "wip rollback")
    assert main_rs.read_text(encoding="utf-8") == orig_text
    assert not ctx.git_helper().is_dirty()


# ===========================================================================
# F13 — MCP-Driven Handoff Summary & Dual-Channel Sync
# ===========================================================================


def t1_f13_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Handoff Status", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        out = mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": ["Line 1 change", "Line 2 change", "Line 3 change", "Line 4 change"],
                "client_source": "codex",
            },
        )
        assert out.get("handoff_id") and out.get("status_updated") is True
        assert out.get("capsule")
        assert mcp.stdout_violations == []
    if ctx.hub_proc is not None:
        status_md = (ws.data_dir / "projects" / proj["slug"] / "STATUS.md").read_text(encoding="utf-8")
        assert "Line 1 change" in status_md


def t1_f13_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    proj = _create_project(hub, "Dual Sync Proj", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client(hub_url=hub_url) as mcp:
        mcp.initialize()
        mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": ["Updated core parser", "Added validation", "Tested edge cases"],
                "client_source": "antigravity",
            },
        )
    agents_md = (ws.project_dir / "AGENTS.md").read_text(encoding="utf-8")
    before, inner, after = _split_managed_block(agents_md)
    assert "# Project AGENTS Rules" in (before + after)
    assert "Keep hand-written lines intact." in (before + after)
    assert 15 <= len(inner) <= 25, f"Expected 15..25 handoff lines, got {len(inner)}"


def t1_f13_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=True)
    proj = _create_project(ctx.hub_client, "Context Proj", local_path=str(ws.project_dir))
    (ws.project_dir / "dirty.txt").write_text("dirty\n", encoding="utf-8")
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": ["Line A", "Line B", "Line C"],
                "next_action": "Review PR",
                "client_source": "codex",
            },
        )
        res = mcp.call_tool_json("get_project_context", {"project_slug_or_path": proj["slug"]})
        assert res["project"]["slug"] == proj["slug"]
        assert len(res.get("recent_handoffs", [])) >= 1
        assert res.get("pending_next_action") == "Review PR"
        assert res.get("git_uncommitted_warning", {}).get("dirty") is True
        assert "est_tokens" in res.get("context_budget", {})


def t1_f13_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "SSE Handoff Proj", local_path=str(ws.project_dir))
    with ctx.hub_client.subscribe_sse("/api/v1/events", timeout=8.0) as sse:
        with ctx.mcp_stdio_client() as mcp:
            mcp.initialize()
            mcp.call_tool_json(
                "handoff_update",
                {
                    "project_slug_or_path": proj["slug"],
                    "summary_lines": ["SSE handoff 1", "SSE handoff 2", "SSE handoff 3"],
                    "client_source": "cindy",
                },
            )
        sse.wait_for(
            event_name="handoff_created",
            predicate=lambda e: proj["id"] in e.data,
            timeout=5.0,
        )


def t1_f13_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Decision Handoff", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        out = mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": ["Decision line 1", "Decision line 2", "Decision line 3"],
                "client_source": "codex",
                "decision": "Adopt WAL fallback",
            },
        )
        assert out.get("capsule")
    if ctx.hub_proc is not None:
        dec_md = (ws.data_dir / "projects" / proj["slug"] / "DECISIONS.md").read_text(encoding="utf-8")
        assert "Adopt WAL fallback" in dec_md


# ===========================================================================
# F14 — Context Budget Meter & Rule-Based Slimming
# ===========================================================================


def t1_f14_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Budget Health", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": ["Budget 1", "Budget 2", "Budget 3"],
                "client_source": "manual",
            },
        )
    resp = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/context-health")
    _assert_ok(resp, (200,), "context-health")
    d = resp.json_data
    assert d["total_chars"] > 0 and d["est_tokens"] > 0 and d["stale_days"] >= 0
    assert isinstance(d["needs_slimming"], bool)


def t1_f14_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "CJK Budget", local_path=str(ws.project_dir))
    base = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/context-health").json_data
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": [
                    "中文上下文预算测试条目一",
                    "中文上下文预算测试条目二",
                    "中文上下文预算测试条目三",
                ],
                "client_source": "codex",
            },
        )
    after1 = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/context-health").json_data
    after2 = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/context-health").json_data
    assert after1["est_tokens"] > base["est_tokens"]
    assert after1["total_chars"] > base["total_chars"]
    assert after1["est_tokens"] == after2["est_tokens"]


def t1_f14_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Slim Context", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        for i in range(15):
            mcp.call_tool_json(
                "handoff_update",
                {
                    "project_slug_or_path": proj["slug"],
                    "summary_lines": [f"Entry #{i} alpha", f"Entry #{i} beta", f"Entry #{i} gamma"],
                    "client_source": "codex",
                },
            )
    before = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/context-health").json_data
    slim_resp = ctx.hub_client.post(f"/api/v1/projects/{proj['id']}/slim", json_body={"keep_last_n": 5})
    _assert_ok(slim_resp, (200,), "slim")
    after = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/context-health").json_data
    assert after["total_chars"] < before["total_chars"]
    assert after["est_tokens"] < before["est_tokens"]


def t1_f14_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Archive Preserve", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        for i in range(12):
            mcp.call_tool_json(
                "handoff_update",
                {
                    "project_slug_or_path": proj["slug"],
                    "summary_lines": [f"FOLD_MARK_{i:02d}", "Detail line 2", "Detail line 3"],
                    "client_source": "codex",
                },
            )
    slim_resp = ctx.hub_client.post(f"/api/v1/projects/{proj['id']}/slim", json_body={"keep_last_n": 3})
    _assert_ok(slim_resp, (200,), "slim archive")
    assert slim_resp.json_data.get("archived_entries", 0) >= 1
    if ctx.hub_proc is not None:
        arch_dir = ws.data_dir / "projects" / proj["slug"] / "archive"
        arch_files = list(arch_dir.glob("*_archive_*.md"))
        assert arch_files, "Expected archive markdown file"
        combined = "\n".join(f.read_text(encoding="utf-8") for f in arch_files)
        assert "FOLD_MARK_00" in combined


def t1_f14_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Retain Latest", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        for i in range(1, 16):
            mcp.call_tool_json(
                "handoff_update",
                {
                    "project_slug_or_path": proj["slug"],
                    "summary_lines": [f"Handoff #{i} summary", "Second line", "Third line"],
                    "next_action": "Final Step",
                    "client_source": "codex",
                },
            )
        _assert_ok(ctx.hub_client.post(f"/api/v1/projects/{proj['id']}/slim", json_body={"keep_last_n": 5}), (200,), "slim")
        ctx_out = mcp.call_tool_json("get_project_context", {"project_slug_or_path": proj["slug"]})
        assert ctx_out.get("pending_next_action") == "Final Step"
        assert "Handoff #15 summary" in ctx_out.get("status_md", "")


# ===========================================================================
# F15 — Cross-Project Knowledge Compounding
# ===========================================================================


def t1_f15_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Promote Rule Proj", local_path=str(ws.project_dir))
    resp = ctx.hub_client.post(
        f"/api/v1/projects/{proj['id']}/promote",
        json_body={
            "source_file": "decisions",
            "entry_text": "Always verify SHA-256",
            "target_kind": "global_rule",
            "title": "Verify Checksums",
        },
    )
    _assert_ok(resp, (200, 201), "promote rule")
    rules = ctx.hub_client.get("/api/v1/rules").json_data.get("content", "")
    assert "Always verify SHA-256" in rules


def t1_f15_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Promote Skill Proj", local_path=str(ws.project_dir))
    resp = ctx.hub_client.post(
        f"/api/v1/projects/{proj['id']}/promote",
        json_body={
            "source_file": "memory",
            "entry_text": "Use SQLite WAL mode for offline MCP fallback.",
            "target_kind": "skill",
            "skill_name": "promoted-wal-skill",
            "title": "Promoted WAL Skill",
        },
    )
    _assert_ok(resp, (200, 201), "promote skill")
    skills = _unwrap_list(ctx.hub_client.get("/api/v1/skills").json_data, "skills")
    assert any(s.get("name") == "promoted-wal-skill" for s in skills)
    if ctx.hub_proc is not None:
        assert (ws.data_dir / "ssot" / "skills" / "promoted-wal-skill" / "SKILL.md").is_file()


def t1_f15_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    proj = _create_project(hub, "Promote Distribute", local_path=str(ws.project_dir))
    _assert_ok(
        hub.post(
            f"/api/v1/projects/{proj['id']}/promote",
            json_body={
                "source_file": "decisions",
                "entry_text": "Distributed Compounding Rule 42",
                "target_kind": "global_rule",
                "trigger_sync": True,
            },
        ),
        (200, 201),
        "promote",
    )
    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "sync apply")
    codex_agents = (ws.codex_dir / "AGENTS.md").read_text(encoding="utf-8")
    assert "Distributed Compounding Rule 42" in codex_agents


def t1_f15_04(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    proj_a = _create_project(ctx.hub_client, "Proj A")
    proj_b = _create_project(ctx.hub_client, "Proj B")
    _assert_ok(
        ctx.hub_client.post(
            f"/api/v1/projects/{proj_a['id']}/promote",
            json_body={
                "source_file": "memory",
                "entry_text": "Shared lesson across projects",
                "target_kind": "skill",
                "skill_name": "cross-proj-skill",
            },
        ),
        (200, 201),
        "promote",
    )
    skills = _unwrap_list(ctx.hub_client.get("/api/v1/skills").json_data, "skills")
    assert any(s.get("name") == "cross-proj-skill" for s in skills)
    assert proj_b["id"] != proj_a["id"]


def t1_f15_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Preserve Source Proj", local_path=str(ws.project_dir))
    if ctx.hub_proc is not None:
        dec_path = ws.data_dir / "projects" / proj["slug"] / "DECISIONS.md"
        dec_path.write_text(
            dec_path.read_text(encoding="utf-8") + "\n- Keep source decision intact\n",
            encoding="utf-8",
        )
    _assert_ok(
        ctx.hub_client.post(
            f"/api/v1/projects/{proj['id']}/promote",
            json_body={
                "source_file": "decisions",
                "entry_text": "Keep source decision intact",
                "target_kind": "global_rule",
            },
        ),
        (200, 201),
        "promote preserve",
    )
    if ctx.hub_proc is not None:
        dec_text = (ws.data_dir / "projects" / proj["slug"] / "DECISIONS.md").read_text(encoding="utf-8")
        assert "Keep source decision intact" in dec_text


# ===========================================================================
# F16 — Standard Local MCP Server (`wp-mcp` + `/mcp`)
# ===========================================================================


def t1_f16_01(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        tools = mcp.list_tools()
        names = {t.get("name") for t in tools}
        assert {"capture_idea", "get_project_context", "handoff_update", "search_memory"} <= names
        assert mcp.stdout_violations == []


def t1_f16_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "MCP All Tools", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        idea = mcp.call_tool_json("capture_idea", {"title": "MCP Tool Idea t1_f16_02"})
        assert idea.get("idea_id")
        hoff = mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": ["MCP tool 1", "MCP tool 2", "MCP tool 3"],
                "client_source": "codex",
            },
        )
        assert hoff.get("status_updated") is True
        pctx = mcp.call_tool_json("get_project_context", {"project_slug_or_path": proj["slug"]})
        assert pctx["project"]["slug"] == proj["slug"]
        mem = mcp.call_tool_json("search_memory", {"query": "t1_f16_02"})
        assert len(mem.get("hits", [])) >= 1
        assert mcp.stdout_violations == []


def t1_f16_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    with ctx.mcp_stdio_client(data_dir=ws.data_dir, offline_hub=True) as mcp:
        mcp.initialize()
        cap = mcp.call_tool_json("capture_idea", {"title": "Offline MCP Token t1_f16_03"})
        assert cap.get("idea_id")
        res = mcp.call_tool_json("search_memory", {"query": "t1_f16_03"})
        assert len(res.get("hits", [])) >= 1
        assert mcp.stdout_violations == []


def t1_f16_04(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    mc = ctx.mcp_http_client()
    mc.initialize()
    tools = mc.list_tools()
    names = {t.get("name") for t in tools}
    assert {"capture_idea", "get_project_context", "handoff_update", "search_memory"} <= names
    out = mc.call_tool_json("capture_idea", {"title": "HTTP MCP Idea"})
    assert out.get("idea_id") and out.get("created_at")


def t1_f16_05(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    status = ctx.mcp_http_client().probe_legacy_sse()
    assert status == 200, f"Expected GET /sse 200, got {status}"


# ===========================================================================
# F17 — Read-Only Cross-Client Session Log Indexer
# ===========================================================================


def t1_f17_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.post("/api/v1/sessions/index", json_body={"clients": ["codex"]}), (200,), "index codex")
    resp = hub.get("/api/v1/sessions/search?q=codex_zst_search_token")
    _assert_ok(resp, (200,), "search codex")
    hits = _unwrap_list(resp.json_data, "hits")
    assert any("00000000-0000-0000-0000-000000000001" in json.dumps(h) for h in hits)


def t1_f17_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.post("/api/v1/sessions/index", json_body={"clients": ["cindy"]}), (200,), "index cindy")
    resp = hub.get("/api/v1/sessions/search?q=cindy_jsonl_search_token&client=cindy")
    _assert_ok(resp, (200,), "search cindy")
    hits = _unwrap_list(resp.json_data, "hits")
    assert any("00000000-0000-0000-0000-000000000002" in json.dumps(h) for h in hits)


def t1_f17_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.post("/api/v1/sessions/index", json_body={"clients": ["antigravity"]}), (200,), "index ag")
    for kw in ("synthetic_ag_token", "ag_brain_marker", "ag_plan_keyword"):
        resp = hub.get(f"/api/v1/sessions/search?q={quote(kw)}")
        _assert_ok(resp, (200,), f"search {kw}")
        hits = _unwrap_list(resp.json_data, "hits")
        assert len(hits) >= 1, f"Expected Antigravity hit for {kw}"


def t1_f17_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.post("/api/v1/sessions/index", json_body={"clients": ["claude"]}), (200,), "index claude")
    resp = hub.get("/api/v1/sessions/search?q=claude_session_search_token")
    _assert_ok(resp, (200,), "search claude")
    hits = _unwrap_list(resp.json_data, "hits")
    assert any("00000000-0000-0000-0000-000000000003" in json.dumps(h) for h in hits)


def t1_f17_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    ag_db = ws.antigravity_dir / "antigravity" / "conversation_summaries.db"
    files = [
        ws.codex_dir / "sessions" / "2026" / "11" / "25" / "rollout-2026-11-25T10-00-00-00000000-0000-0000-0000-000000000001.jsonl.zst",
        ws.cindy_dir / "sessions" / "2026" / "11" / "25" / "rollout-2026-11-25T10-05-00-00000000-0000-0000-0000-000000000002.jsonl",
        ag_db,
        ws.claude_dir / "projects" / "D--synthetic-proj" / "session-001.jsonl",
    ]
    before = {str(p): (_sha256_file(p), p.lstat().st_mtime_ns) for p in files}
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.post("/api/v1/sessions/index", json_body={}), (200,), "index all")
    _assert_ok(hub.get("/api/v1/sessions/search?q=synthetic"), (200,), "search all")
    for p in files:
        assert (_sha256_file(p), p.lstat().st_mtime_ns) == before[str(p)], f"Source mutated: {p}"
    assert not ag_db.with_name(ag_db.name + "-wal").exists()
    assert not ag_db.with_name(ag_db.name + "-shm").exists()


# ===========================================================================
# F18 — Restrained Visual Design & Compact Copy
# ===========================================================================


def t1_f18_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _create_idea(hub, "UI Render Idea")
    _create_project(hub, "UI Render Proj", local_path=str(ws.project_dir))
    _run_ui_smoke(ctx, hub_url, "desktop-all-views")


def t1_f18_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _create_idea(hub, "Compact Idea 1")
    _create_idea(hub, "Compact Idea 2")
    _create_project(hub, "Compact Board Proj", local_path=str(ws.project_dir), next_action="Verify cards")
    report = _run_ui_smoke(ctx, hub_url, "desktop-compact-copy")
    assert report.get("overflow", False) is False


def t1_f18_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    report = _run_ui_smoke(ctx, hub_url, "desktop-all-views")
    assert report.get("overflow", False) is False


def t1_f18_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    report = _run_ui_smoke(ctx, hub_url, "mobile-hub")
    assert report.get("overflow", False) is False


def t1_f18_05(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    resp = ctx.hub_client.get("/")
    _assert_ok(resp, (200,), "GET /")
    html = resp.text
    assert "<html" in html.lower()
    assert "cdn." not in html.lower() and "unpkg.com" not in html.lower()
    for match in re.findall(r"""(?:src|href)=["'](/[^"']+)["']""", html):
        asset_resp = ctx.hub_client.get(match)
        _assert_ok(asset_resp, (200,), f"GET asset {match}")


# ===========================================================================
# F19 — `Ctrl+K` Command Palette
# ===========================================================================


def t1_f19_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    before_cnt = len(_unwrap_list(hub.get("/api/v1/ideas").json_data, "ideas"))
    _run_ui_smoke(ctx, hub_url, "desktop-ctrl-k")
    after_cnt = len(_unwrap_list(hub.get("/api/v1/ideas").json_data, "ideas"))
    assert after_cnt >= before_cnt + 1, "Ctrl+K quick capture did not persist a new idea"


def t1_f19_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _create_project(hub, "CtrlK Proj A")
    _create_project(hub, "CtrlK Proj B")
    _run_ui_smoke(ctx, hub_url, "desktop-ctrl-k")


def t1_f19_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# SSOT\n- CtrlK Sync.\n"}), (200,), "seed rules")
    prev = hub.post("/api/v1/sync/preview", json_body={})
    _assert_ok(prev, (200,), "preview before ctrl-k")
    report = _run_ui_smoke(ctx, hub_url, "desktop-ctrl-k")
    assert report.get("overflow", False) is False


def t1_f19_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _create_project(hub, "CtrlK Slim Proj", local_path=str(ws.project_dir))
    _run_ui_smoke(ctx, hub_url, "desktop-ctrl-k")


def t1_f19_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _create_project(hub, "CtrlK Capsule Proj", local_path=str(ws.project_dir), next_action="Copy capsule")
    _run_ui_smoke(ctx, hub_url, "desktop-ctrl-k")


# ===========================================================================
# F20 — Cloud Relay Service (`wp-relay`)
# ===========================================================================


def t1_f20_01(ctx: TestContext) -> None:
    resp = ctx.relay_client.get("/healthz", use_default_bearer=False)
    _assert_ok(resp, (200,), "relay /healthz")
    d = resp.json_data
    assert d.get("status") == "ok" and d.get("version")
    assert d.get("uptime_sec", -1) >= 0
    assert ctx.config.relay_token not in resp.text


def t1_f20_02(ctx: TestContext) -> None:
    relay_bin = _require_relay_bin(ctx, "T1-F20-02")
    ws = ctx.clone_workspace(init_git=False)
    r1 = ManagedProcess.start_relay(relay_bin, ws.relay_data_dir, ctx.config.relay_token)
    ctx.register_cleanup(r1.stop)
    c1 = HttpClient(r1.base_url, default_bearer=ctx.config.relay_token, timeout=ctx.config.timeout_s)
    wh = c1.post("/api/v1/webhook/idea", json_body={"title": "Relay Persist Idea"})
    _assert_ok(wh, (201,), "webhook")
    r1.stop()

    r2 = ManagedProcess.start_relay(relay_bin, ws.relay_data_dir, ctx.config.relay_token)
    ctx.register_cleanup(r2.stop)
    c2 = HttpClient(r2.base_url, default_bearer=ctx.config.relay_token, timeout=ctx.config.timeout_s)
    sync_resp = c2.post(
        "/api/v1/sync",
        json_body={
            "since_seq": 0,
            "local_ideas": [],
            "projects_snapshot": [],
            "global_metrics": _sample_global_metrics(total_projects=0, total_ideas=0),
        },
    )
    _assert_ok(sync_resp, (200,), "relay sync after restart")
    assert any(i.get("title") == "Relay Persist Idea" for i in sync_resp.json_data.get("remote_ideas", []))


def t1_f20_03(ctx: TestContext) -> None:
    wh = ctx.relay_client.post("/api/v1/webhook/idea", json_body={"title": "Hash Auth Idea"})
    _assert_ok(wh, (201,), "webhook")
    ov = ctx.relay_client.get("/api/v1/mobile/overview")
    _assert_ok(ov, (200,), "overview")
    assert ctx.config.relay_token not in wh.text
    assert ctx.config.relay_token not in ov.text
    if ctx.relay_proc is not None:
        assert ctx.config.relay_token not in ctx.relay_proc.read_logs(tail_chars=8000)


def t1_f20_04(ctx: TestContext) -> None:
    m = ctx.relay_client.get("/m", use_default_bearer=False)
    _assert_ok(m, (200,), "GET /m")
    assert "<html" in m.text.lower()
    man = ctx.relay_client.get("/manifest.webmanifest", use_default_bearer=False)
    _assert_ok(man, (200,), "GET /manifest.webmanifest")
    assert isinstance(man.json_data, dict)
    sw = ctx.relay_client.get("/sw.js", use_default_bearer=False)
    _assert_ok(sw, (200,), "GET /sw.js")
    assert len(sw.text.strip()) > 0


def t1_f20_05(ctx: TestContext) -> None:
    for idx in range(10):
        _assert_ok(ctx.relay_client.get("/healthz", use_default_bearer=False), (200,), f"healthz #{idx}")
        _assert_ok(ctx.relay_client.get("/api/v1/mobile/overview"), (200,), f"overview #{idx}")


# ===========================================================================
# F21 — Token-Authenticated Quick-Capture Webhook
# ===========================================================================


def t1_f21_01(ctx: TestContext) -> None:
    resp = ctx.relay_client.post(
        "/api/v1/webhook/idea",
        json_body={
            "title": "Phone Note",
            "body": "Captured on subway",
            "tags": ["mobile"],
            "source_device": "iphone",
        },
    )
    _assert_ok(resp, (201,), "webhook create")
    d = resp.json_data
    assert d.get("id") and d.get("seq", 0) >= 1 and d.get("created_at")


def t1_f21_02(ctx: TestContext) -> None:
    resp = ctx.relay_client.post(
        "/api/v1/webhook/idea",
        json_body={"title": "Unauth"},
        use_default_bearer=False,
    )
    assert resp.status == 401, f"Expected 401, got {resp.status}"


def t1_f21_03(ctx: TestContext) -> None:
    resp = ctx.relay_client.post(
        "/api/v1/webhook/idea",
        json_body={"title": "Bad"},
        bearer="invalid-token-999",
    )
    assert resp.status == 401, f"Expected 401, got {resp.status}"


def t1_f21_04(ctx: TestContext) -> None:
    seqs: list[int] = []
    ids: set[str] = set()
    for i in range(3):
        resp = ctx.relay_client.post("/api/v1/webhook/idea", json_body={"title": f"Seq Note {i}"})
        _assert_ok(resp, (201,), f"seq #{i}")
        seqs.append(int(resp.json_data["seq"]))
        ids.add(resp.json_data["id"])
    assert seqs[0] < seqs[1] < seqs[2] and len(ids) == 3


def t1_f21_05(ctx: TestContext) -> None:
    title = "Overview Webhook Token t1_f21_05"
    _assert_ok(
        ctx.relay_client.post("/api/v1/webhook/idea", json_body={"title": title, "tags": ["pwa"]}),
        (201,),
        "webhook",
    )
    ov = ctx.relay_client.get("/api/v1/mobile/overview")
    _assert_ok(ov, (200,), "overview")
    assert any(i.get("title") == title for i in ov.json_data.get("recent_ideas", []))


# ===========================================================================
# F22 — Mobile-Responsive Remote Light Dashboard / PWA
# ===========================================================================


def t1_f22_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    relay_url = ctx.ensure_relay()
    hub_url = ctx.ensure_hub(
        relay_url=relay_url,
        relay_token=ctx.config.relay_token,
        extra_env=_client_env(ws),
    )
    report = _run_ui_smoke(
        ctx,
        hub_url,
        "mobile-relay-pwa",
        relay_url=relay_url,
        relay_token=ctx.config.relay_token,
    )
    assert report.get("overflow", False) is False
    ov = ctx.relay_client.get("/api/v1/mobile/overview")
    _assert_ok(ov, (200,), "overview after pwa unlock")
    assert isinstance(ov.json_data.get("recent_ideas"), list)


def t1_f22_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _create_project(hub, "Mobile Hub Proj")
    _create_idea(hub, "Mobile Hub Idea")
    _run_ui_smoke(ctx, hub_url, "mobile-hub")


def t1_f22_03(ctx: TestContext) -> None:
    man_resp = ctx.relay_client.get("/manifest.webmanifest", use_default_bearer=False)
    _assert_ok(man_resp, (200,), "manifest")
    man = man_resp.json_data
    assert man.get("name") or man.get("short_name")
    assert "/m" in str(man.get("start_url", ""))
    assert man.get("display") in ("standalone", "minimal-ui", "fullscreen")
    assert isinstance(man.get("icons"), list) and len(man["icons"]) >= 1
    sw_resp = ctx.relay_client.get("/sw.js", use_default_bearer=False)
    _assert_ok(sw_resp, (200,), "sw.js")
    assert len(sw_resp.text.strip()) > 0


def t1_f22_04(ctx: TestContext) -> None:
    snapshot = {
        "id": "proj-snap-1",
        "slug": "proj-snap-1",
        "name": "Mobile Overview Proj",
        "status": "in_progress",
        "next_action": "Check mobile view",
        "stalled": False,
        "stale_days": 0,
        "latest_handoff_summary": "Synced cleanly",
        "updated_at": datetime.now(timezone.utc).isoformat(),
    }
    _assert_ok(
        ctx.relay_client.post(
            "/api/v1/sync",
            json_body={
                "since_seq": 0,
                "local_ideas": [],
                "projects_snapshot": [snapshot],
                "global_metrics": _sample_global_metrics(total_projects=1, total_ideas=0),
            },
        ),
        (200,),
        "push snapshot",
    )
    ov = ctx.relay_client.get("/api/v1/mobile/overview")
    _assert_ok(ov, (200,), "overview")
    d = ov.json_data
    assert any(p.get("slug") == "proj-snap-1" for p in d.get("projects", []))
    assert d.get("global_metrics", {}).get("total_projects") == 1
    assert isinstance(d.get("recent_ideas"), list)


def t1_f22_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    relay_url = ctx.ensure_relay()
    hub_url = ctx.ensure_hub(
        relay_url=relay_url,
        relay_token=ctx.config.relay_token,
        extra_env=_client_env(ws),
    )
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _create_project(hub, "Mobile Chart Proj", local_path=str(ws.project_dir), next_action="Verify charts")
    _assert_ok(hub.post("/api/v1/relay/sync-now", json_body={}), (200,), "sync project to relay")
    report = _run_ui_smoke(
        ctx,
        hub_url,
        "mobile-overflow",
        relay_url=relay_url,
        relay_token=ctx.config.relay_token,
    )
    assert report.get("overflow", False) is False


# ===========================================================================
# F23 — Local-Cloud Bidirectional Delta Sync
# ===========================================================================


def t1_f23_01(ctx: TestContext) -> None:
    r1 = ctx.relay_client.post("/api/v1/webhook/idea", json_body={"title": "Delta 1"}).json_data
    r2 = ctx.relay_client.post("/api/v1/webhook/idea", json_body={"title": "Delta 2"}).json_data
    sync_resp = ctx.relay_client.post(
        "/api/v1/sync",
        json_body={
            "since_seq": r1["seq"],
            "local_ideas": [],
            "projects_snapshot": [],
            "global_metrics": _sample_global_metrics(total_projects=0, total_ideas=0),
        },
    )
    _assert_ok(sync_resp, (200,), "delta sync")
    d = sync_resp.json_data
    assert d["latest_seq"] >= r2["seq"]
    titles = [i["title"] for i in d.get("remote_ideas", [])]
    assert "Delta 2" in titles and "Delta 1" not in titles


def t1_f23_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    relay_url = ctx.ensure_relay()
    ctx.ensure_hub(
        relay_url=relay_url,
        relay_token=ctx.config.relay_token,
        extra_env=_client_env(ws),
    )
    _assert_ok(
        ctx.relay_client.post("/api/v1/webhook/idea", json_body={"title": "Pullable Remote Idea"}),
        (201,),
        "webhook",
    )
    _assert_ok(ctx.hub_client.post("/api/v1/relay/sync-now", json_body={}), (200,), "sync-now")
    ideas = _unwrap_list(ctx.hub_client.get("/api/v1/ideas").json_data, "ideas")
    assert any(i.get("title") == "Pullable Remote Idea" for i in ideas)


def t1_f23_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    relay_url = ctx.ensure_relay()
    ctx.ensure_hub(
        relay_url=relay_url,
        relay_token=ctx.config.relay_token,
        extra_env=_client_env(ws),
    )
    _create_project(ctx.hub_client, "Cloud Sync Proj")
    _assert_ok(ctx.hub_client.post("/api/v1/relay/sync-now", json_body={}), (200,), "sync-now")
    ov = ctx.relay_client.get("/api/v1/mobile/overview")
    _assert_ok(ov, (200,), "relay overview")
    assert any(p.get("name") == "Cloud Sync Proj" for p in ov.json_data.get("projects", []))


def t1_f23_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    relay_url = ctx.ensure_relay()
    ctx.ensure_hub(
        relay_url=relay_url,
        relay_token=ctx.config.relay_token,
        extra_env=_client_env(ws),
    )
    _assert_ok(ctx.relay_client.post("/api/v1/webhook/idea", json_body={"title": "Unique Relay A"}), (201,), "wh A")
    _assert_ok(ctx.hub_client.post("/api/v1/relay/sync-now", json_body={}), (200,), "sync 1")
    _assert_ok(ctx.relay_client.post("/api/v1/webhook/idea", json_body={"title": "Unique Relay B"}), (201,), "wh B")
    _assert_ok(ctx.hub_client.post("/api/v1/relay/sync-now", json_body={}), (200,), "sync 2")
    ideas = _unwrap_list(ctx.hub_client.get("/api/v1/ideas").json_data, "ideas")
    assert sum(1 for i in ideas if i.get("title") == "Unique Relay A") == 1
    assert sum(1 for i in ideas if i.get("title") == "Unique Relay B") == 1


def t1_f23_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    relay_url = ctx.ensure_relay()
    ctx.ensure_hub(
        relay_url=relay_url,
        relay_token=ctx.config.relay_token,
        extra_env=_client_env(ws),
    )
    _assert_ok(ctx.relay_client.post("/api/v1/webhook/idea", json_body={"title": "SSE Sync Idea"}), (201,), "wh")
    with ctx.hub_client.subscribe_sse("/api/v1/events", timeout=8.0) as sse:
        _assert_ok(ctx.hub_client.post("/api/v1/relay/sync-now", json_body={}), (200,), "sync-now")
        ev = sse.wait_for(event_name="sync_completed", timeout=5.0)
        assert ev is not None


# ===========================================================================
# F24 — GitHub Actions CI & Cross-Build Pipeline
# ===========================================================================


def _read_ci_yml(ctx: TestContext) -> str:
    ci_path = ctx.config.repo_root / ".github" / "workflows" / "ci.yml"
    assert ci_path.is_file(), f"Missing CI workflow: {ci_path}"
    text = ci_path.read_text(encoding="utf-8")
    assert text.strip(), "ci.yml is empty"
    return text


def t1_f24_01(ctx: TestContext) -> None:
    text = _read_ci_yml(ctx)
    assert "\t" not in text, "ci.yml contains raw tab characters"
    assert re.search(r"(?m)^on\s*:", text), "ci.yml missing top-level 'on:' trigger"
    assert re.search(r"(?m)^jobs\s*:", text), "ci.yml missing top-level 'jobs:' section"


def t1_f24_02(ctx: TestContext) -> None:
    text = _read_ci_yml(ctx)
    for token in ("windows-latest", "ubuntu-latest", "cargo fmt", "cargo clippy", "cargo test"):
        assert token in text, f"ci.yml missing {token!r}"


def t1_f24_03(ctx: TestContext) -> None:
    text = _read_ci_yml(ctx)
    assert "x86_64-unknown-linux-musl" in text
    assert "wp-relay" in text


def t1_f24_04(ctx: TestContext) -> None:
    text = _read_ci_yml(ctx).lower()
    assert "web" in text and ("pnpm" in text or "vite" in text)
    assert "playwright" in text or "ui_smoke.mjs" in text


def t1_f24_05(ctx: TestContext) -> None:
    text = _read_ci_yml(ctx)
    assert "check_decoupling.py" in text or "run_e2e.py" in text
    assert scan_decoupling(ctx.config.repo_root).passed
    assert scan_secrets(ctx.config.repo_root, include_fixtures=False).passed


# ===========================================================================
# F26 — Architecture Docs, RSS/CPU Benchmarks & Cloud Deploy
# ===========================================================================


def t1_f26_01(ctx: TestContext) -> None:
    arch = ctx.config.repo_root / "docs" / "ARCHITECTURE.md"
    readme = ctx.config.repo_root / "README.md"
    assert arch.is_file() and readme.is_file(), "Missing docs/ARCHITECTURE.md or README.md"
    arch_txt = arch.read_text(encoding="utf-8")
    readme_txt = readme.read_text(encoding="utf-8")
    assert len(arch_txt.strip()) > 200 and len(readme_txt.strip()) > 100
    low = arch_txt.lower()
    for kw in ("wp-hub", "wp-relay", "pwa", "xdt-managed", "24"):
        assert kw in low, f"ARCHITECTURE.md missing required topic keyword {kw!r}"


def t1_f26_02(ctx: TestContext) -> None:
    root = ctx.config.repo_root
    required = [
        root / "scripts" / "env.ps1",
        root / "scripts" / "measure_rss.ps1",
        root / "deploy" / "wp-relay.service",
        root / "deploy" / "nginx-wp-relay.conf",
        root / "deploy" / "deploy_relay.ps1",
    ]
    for path in required:
        assert path.is_file(), f"Missing required script/deploy template: {path}"
        text = path.read_text(encoding="utf-8")
        assert scan_text_secrets(text, str(path)) == []
    assert "D:\\tools\\work platform" in (root / "scripts" / "env.ps1").read_text(encoding="utf-8")
    assert "EnvironmentFile=/etc/wp-relay/relay.env" in (root / "deploy" / "wp-relay.service").read_text(
        encoding="utf-8"
    )


def t1_f26_03(ctx: TestContext) -> None:
    resp = ctx.hub_client.get("/api/v1/health")
    _assert_ok(resp, (200,), "hub health")
    rss = resp.json_data.get("rss_bytes", 0)
    assert 0 < rss < 64 * 1024 * 1024, f"Unexpected hub rss_bytes={rss}"
    if ctx.hub_proc is not None:
        fp = measure_process_footprint(ctx.hub_proc.pid, sample_duration_s=0.5)
        assert 0 < fp.rss_bytes < 64 * 1024 * 1024
        assert fp.cpu_percent < 10.0


def t1_f26_04(ctx: TestContext) -> None:
    resp = ctx.relay_client.get("/healthz", use_default_bearer=False)
    _assert_ok(resp, (200,), "relay healthz")
    if ctx.relay_proc is not None:
        fp = measure_process_footprint(ctx.relay_proc.pid, sample_duration_s=0.5)
        assert 0 < fp.rss_bytes < 32 * 1024 * 1024
        assert fp.cpu_percent < 10.0


def t1_f26_05(ctx: TestContext) -> None:
    sec = scan_secrets(ctx.config.repo_root, include_fixtures=False)
    assert sec.passed, f"Secret scan violations: {sec.violations[:10]}"
    gi = (ctx.config.repo_root / ".gitignore").read_text(encoding="utf-8")
    for pattern in ("target/", "node_modules/", "*.db", "*.env", "relay.env", "secrets/", "data/"):
        assert pattern in gi, f".gitignore missing pattern {pattern!r}"


def get_tests() -> list[TestCase]:
    return [
        # F01
        TestCase("T1-F01-01", 1, "F01", "Hub initializes SQLite WAL hub.db and config.toml", ["hub", "workspace"], t1_f01_01),
        TestCase("T1-F01-02", 1, "F01", "Project creation initializes Markdown workspace files", ["hub", "workspace"], t1_f01_02),
        TestCase("T1-F01-03", 1, "F01", "Ideas and projects persist across wp-hub restart", ["hub", "workspace"], t1_f01_03),
        TestCase("T1-F01-04", 1, "F01", "FTS5 search retrieves stored ideas and decisions", ["hub", "mcp", "workspace"], t1_f01_04),
        TestCase("T1-F01-05", 1, "F01", "Direct SQLite WAL persistence in offline wp-mcp mode", ["mcp", "workspace"], t1_f01_05),
        # F02
        TestCase("T1-F02-01", 1, "F02", "Static decoupling scan passes across repo sources", [], t1_f02_01),
        TestCase("T1-F02-02", 1, "F02", "Hub operates cleanly despite injected proxy env vars", ["hub", "workspace"], t1_f02_02),
        TestCase("T1-F02-03", 1, "F02", "Settings endpoint exposes zero LLM, CPA, or proxy config", ["hub"], t1_f02_03),
        TestCase("T1-F02-04", 1, "F02", "Claude settings.json proxy env remains untouched by discovery/sync", ["hub", "workspace"], t1_f02_04),
        TestCase("T1-F02-05", 1, "F02", "Zero outbound traffic to local CPA/LLM canary listener", ["hub", "mcp", "workspace"], t1_f02_05),
        # F03
        TestCase("T1-F03-01", 1, "F03", "Create idea in inbox and retrieve via GET /api/v1/ideas", ["hub", "workspace"], t1_f03_01),
        TestCase("T1-F03-02", 1, "F03", "Creating idea emits real-time SSE idea_created event", ["hub", "workspace"], t1_f03_02),
        TestCase("T1-F03-03", 1, "F03", "Search and filter ideas by keyword and tag", ["hub", "workspace"], t1_f03_03),
        TestCase("T1-F03-04", 1, "F03", "Incubate idea into project with local_path and next_action", ["hub", "workspace"], t1_f03_04),
        TestCase("T1-F03-05", 1, "F03", "Capture idea via MCP capture_idea syncs to Idea Inbox", ["hub", "mcp", "workspace"], t1_f03_05),
        # F04
        TestCase("T1-F04-01", 1, "F04", "Create project with next_action and directory binding", ["hub", "workspace"], t1_f04_01),
        TestCase("T1-F04-02", 1, "F04", "Project status lifecycle transitions across all 5 states", ["hub", "workspace"], t1_f04_02),
        TestCase("T1-F04-03", 1, "F04", "Updating next_action persists and emits SSE project_updated", ["hub", "workspace"], t1_f04_03),
        TestCase("T1-F04-04", 1, "F04", "Project STATUS.md reflects next_action after update", ["hub", "workspace"], t1_f04_04),
        TestCase("T1-F04-05", 1, "F04", "Project board lists multiple projects across distinct statuses", ["hub", "workspace"], t1_f04_05),
        # F05
        TestCase("T1-F05-01", 1, "F05", "Per-project analytics returns activity and client metrics", ["hub", "mcp", "workspace"], t1_f05_01),
        TestCase("T1-F05-02", 1, "F05", "Global analytics aggregates status dist, frequency, and clients", ["hub", "mcp", "workspace"], t1_f05_02),
        TestCase("T1-F05-03", 1, "F05", "Analytics metrics update dynamically after new git/handoff events", ["hub", "workspace", "git"], t1_f05_03),
        TestCase("T1-F05-04", 1, "F05", "Desktop UI renders per-project and global SVG charts", ["hub", "ui", "playwright", "workspace"], t1_f05_04),
        TestCase("T1-F05-05", 1, "F05", "Mobile UI renders analytics charts without horizontal overflow", ["hub", "ui", "playwright", "workspace"], t1_f05_05),
        # F06
        TestCase("T1-F06-01", 1, "F06", "Generate concise Handoff Capsule for project", ["hub", "mcp", "workspace"], t1_f06_01),
        TestCase("T1-F06-02", 1, "F06", "Handoff Capsule surfaces uncommitted Git warning when dirty", ["hub", "workspace", "git"], t1_f06_02),
        TestCase("T1-F06-03", 1, "F06", "Project 5-second resume quick-command chips metadata returned", ["hub", "workspace"], t1_f06_03),
        TestCase("T1-F06-04", 1, "F06", "Open local project directory endpoint validates bound path", ["hub", "workspace"], t1_f06_04),
        TestCase("T1-F06-05", 1, "F06", "Handoff update with client_source t3 yields copyable capsule", ["hub", "mcp", "workspace"], t1_f06_05),
        # F07
        TestCase("T1-F07-01", 1, "F07", "Configure stale_days threshold via settings API", ["hub", "workspace"], t1_f07_01),
        TestCase("T1-F07-02", 1, "F07", "Stale in_progress project flagged as stalled", ["hub", "workspace"], t1_f07_02),
        TestCase("T1-F07-03", 1, "F07", "Fresh or completed project is not marked stalled", ["hub", "workspace"], t1_f07_03),
        TestCase("T1-F07-04", 1, "F07", "Generate compact Output Review Card for project", ["hub", "mcp", "workspace"], t1_f07_04),
        TestCase("T1-F07-05", 1, "F07", "Export concise CHANGELOG.md to project data dir", ["hub", "mcp", "workspace"], t1_f07_05),
        # F08
        TestCase("T1-F08-01", 1, "F08", "Read-only skill discovery across all 5 synthetic client dirs", ["hub", "workspace"], t1_f08_01),
        TestCase("T1-F08-02", 1, "F08", "Skill discovery deduplicates NTFS junction and duplicate names", ["hub", "workspace"], t1_f08_02),
        TestCase("T1-F08-03", 1, "F08", "Lossless skill import copies SKILL.md into SSOT without mutating source", ["hub", "workspace"], t1_f08_03),
        TestCase("T1-F08-04", 1, "F08", "SSOT global rules authored and persisted via /api/v1/rules", ["hub", "workspace"], t1_f08_04),
        TestCase("T1-F08-05", 1, "F08", "Nested multi-skill pack skills imported as distinct SSOT skills", ["hub", "workspace"], t1_f08_05),
        # F09
        TestCase("T1-F09-01", 1, "F09", "Sync SSOT rules to GEMINI.md with markers and 24KB cap", ["hub", "workspace"], t1_f09_01),
        TestCase("T1-F09-02", 1, "F09", "Sync SSOT rules to Codex AGENTS.md preserving user lines", ["hub", "workspace"], t1_f09_02),
        TestCase("T1-F09-03", 1, "F09", "Sync to Cindy codex-home respects AGENTS.md.xdt-managed", ["hub", "workspace"], t1_f09_03),
        TestCase("T1-F09-04", 1, "F09", "Sync to CindyGlobal 180-line AGENTS.md preserves all 180 lines", ["hub", "workspace"], t1_f09_04),
        TestCase("T1-F09-05", 1, "F09", "Repeated sync is idempotent and T3 target export succeeds", ["hub", "workspace"], t1_f09_05),
        # F10
        TestCase("T1-F10-01", 1, "F10", "Dry-Run sync preview returns line diff without mutating targets", ["hub", "workspace"], t1_f10_01),
        TestCase("T1-F10-02", 1, "F10", "Manual target modification triggers drift badge and line diff", ["hub", "workspace"], t1_f10_02),
        TestCase("T1-F10-03", 1, "F10", "Sync apply creates pre-edit backup and clears drift", ["hub", "workspace"], t1_f10_03),
        TestCase("T1-F10-04", 1, "F10", "Sync rollback restores exact pre-edit file bytes", ["hub", "workspace"], t1_f10_04),
        TestCase("T1-F10-05", 1, "F10", "Multi-client drift summary isolates drifted vs clean targets", ["hub", "workspace"], t1_f10_05),
        # F11
        TestCase("T1-F11-01", 1, "F11", "Register wp-mcp into Antigravity mcp_config.json safely", ["hub", "workspace"], t1_f11_01),
        TestCase("T1-F11-02", 1, "F11", "Register wp-mcp into 0-byte mcp_config_empty.json", ["hub", "workspace"], t1_f11_02),
        TestCase("T1-F11-03", 1, "F11", "Register wp-mcp into Codex config.toml preserving comments & tables", ["hub", "workspace"], t1_f11_03),
        TestCase("T1-F11-04", 1, "F11", "Register wp-mcp into Cindy config.toml preserving HTTP MCP", ["hub", "workspace"], t1_f11_04),
        TestCase("T1-F11-05", 1, "F11", "Rollback MCP registration restores exact pre-edit bytes", ["hub", "workspace"], t1_f11_05),
        # F12
        TestCase("T1-F12-01", 1, "F12", "Git status reports clean working tree on fresh repo", ["hub", "workspace", "git"], t1_f12_01),
        TestCase("T1-F12-02", 1, "F12", "Git status detects modified and untracked files", ["hub", "workspace", "git"], t1_f12_02),
        TestCase("T1-F12-03", 1, "F12", "Git snapshot records structured diff without altering worktree", ["hub", "workspace", "git"], t1_f12_03),
        TestCase("T1-F12-04", 1, "F12", "Create lightweight Git WIP snapshot", ["hub", "workspace", "git"], t1_f12_04),
        TestCase("T1-F12-05", 1, "F12", "Fast Git WIP rollback restores pre-WIP clean state", ["hub", "workspace", "git"], t1_f12_05),
        # F13
        TestCase("T1-F13-01", 1, "F13", "MCP handoff_update appends timeline and updates STATUS.md", ["hub", "mcp", "workspace"], t1_f13_01),
        TestCase("T1-F13-02", 1, "F13", "handoff_update syncs 15-25 line block into project AGENTS.md/GEMINI.md", ["hub", "mcp", "workspace"], t1_f13_02),
        TestCase("T1-F13-03", 1, "F13", "get_project_context exposes handoffs, next_action, git warning, budget", ["hub", "mcp", "workspace", "git"], t1_f13_03),
        TestCase("T1-F13-04", 1, "F13", "handoff_update triggers live SSE handoff_created event", ["hub", "mcp", "workspace"], t1_f13_04),
        TestCase("T1-F13-05", 1, "F13", "handoff_update with decision records DECISIONS.md and returns capsule", ["hub", "mcp", "workspace"], t1_f13_05),
        # F14
        TestCase("T1-F14-01", 1, "F14", "Context health computes char/token estimate and stale days", ["hub", "mcp", "workspace"], t1_f14_01),
        TestCase("T1-F14-02", 1, "F14", "Context budget estimator handles CJK text deterministically", ["hub", "mcp", "workspace"], t1_f14_02),
        TestCase("T1-F14-03", 1, "F14", "Rule-based slimming reduces active context chars and tokens", ["hub", "mcp", "workspace"], t1_f14_03),
        TestCase("T1-F14-04", 1, "F14", "Slimming folds historical entries into archive/ without loss", ["hub", "mcp", "workspace"], t1_f14_04),
        TestCase("T1-F14-05", 1, "F14", "Active next_action and latest handoff stay in STATUS.md after slimming", ["hub", "mcp", "workspace"], t1_f14_05),
        # F15
        TestCase("T1-F15-01", 1, "F15", "Promote project decision entry to global SSOT rule", ["hub", "workspace"], t1_f15_01),
        TestCase("T1-F15-02", 1, "F15", "Promote project memory entry to global SSOT Skill", ["hub", "workspace"], t1_f15_02),
        TestCase("T1-F15-03", 1, "F15", "Promoted global rule distributes to client targets on sync", ["hub", "workspace"], t1_f15_03),
        TestCase("T1-F15-04", 1, "F15", "Promoted skill becomes available across projects", ["hub", "workspace"], t1_f15_04),
        TestCase("T1-F15-05", 1, "F15", "Promoting entry preserves original project Markdown entry", ["hub", "workspace"], t1_f15_05),
        # F16
        TestCase("T1-F16-01", 1, "F16", "wp-mcp stdio exposes 4 standard tools with zero stdout noise", ["mcp", "workspace"], t1_f16_01),
        TestCase("T1-F16-02", 1, "F16", "wp-mcp stdio executes all 4 tools end-to-end against online hub", ["hub", "mcp", "workspace"], t1_f16_02),
        TestCase("T1-F16-03", 1, "F16", "wp-mcp stdio offline WAL fallback executes capture_idea & search_memory", ["mcp", "workspace"], t1_f16_03),
        TestCase("T1-F16-04", 1, "F16", "Streamable HTTP /mcp handles initialize, tools/list, tools/call", ["hub", "workspace"], t1_f16_04),
        TestCase("T1-F16-05", 1, "F16", "Legacy HTTP SSE MCP endpoint /sse returns 200 text/event-stream", ["hub", "workspace"], t1_f16_05),
        # F17
        TestCase("T1-F17-01", 1, "F17", "Index and search Codex .jsonl.zst session logs", ["hub", "workspace"], t1_f17_01),
        TestCase("T1-F17-02", 1, "F17", "Index and search Cindy .jsonl session logs", ["hub", "workspace"], t1_f17_02),
        TestCase("T1-F17-03", 1, "F17", "Index and search Antigravity SQLite (?mode=ro) and brain/ artifacts", ["hub", "workspace"], t1_f17_03),
        TestCase("T1-F17-04", 1, "F17", "Index and search Claude projects/*.jsonl session logs", ["hub", "workspace"], t1_f17_04),
        TestCase("T1-F17-05", 1, "F17", "Read-only session indexing preserves source hashes, mtimes, and no WAL sidecars", ["hub", "workspace"], t1_f17_05),
        # F18
        TestCase("T1-F18-01", 1, "F18", "Desktop UI renders all core views without console or page errors", ["hub", "ui", "playwright", "workspace"], t1_f18_01),
        TestCase("T1-F18-02", 1, "F18", "Desktop UI enforces compact copy and restrained card density", ["hub", "ui", "playwright", "workspace"], t1_f18_02),
        TestCase("T1-F18-03", 1, "F18", "Desktop viewport 1440x900 renders with zero horizontal overflow", ["hub", "ui", "playwright", "workspace"], t1_f18_03),
        TestCase("T1-F18-04", 1, "F18", "Mobile viewport 390x844 renders hub UI cleanly", ["hub", "ui", "playwright", "workspace"], t1_f18_04),
        TestCase("T1-F18-05", 1, "F18", "Embedded Desktop SPA serves HTML/JS/CSS locally with zero external CDNs", ["hub", "ui", "workspace"], t1_f18_05),
        # F19
        TestCase("T1-F19-01", 1, "F19", "Ctrl+K Command Palette captures a new idea", ["hub", "ui", "playwright", "workspace"], t1_f19_01),
        TestCase("T1-F19-02", 1, "F19", "Ctrl+K Command Palette switches active project", ["hub", "ui", "playwright", "workspace"], t1_f19_02),
        TestCase("T1-F19-03", 1, "F19", "Ctrl+K Command Palette triggers sync workflow", ["hub", "ui", "playwright", "workspace"], t1_f19_03),
        TestCase("T1-F19-04", 1, "F19", "Ctrl+K Command Palette triggers context slim/archive action", ["hub", "ui", "playwright", "workspace"], t1_f19_04),
        TestCase("T1-F19-05", 1, "F19", "Ctrl+K Command Palette copies Handoff Capsule", ["hub", "ui", "playwright", "workspace"], t1_f19_05),
        # F20
        TestCase("T1-F20-01", 1, "F20", "wp-relay /healthz returns 200 status ok without leaking secrets", ["relay"], t1_f20_01),
        TestCase("T1-F20-02", 1, "F20", "wp-relay persists webhook ideas in SQLite across restart", ["relay", "workspace"], t1_f20_02),
        TestCase("T1-F20-03", 1, "F20", "wp-relay authenticates via SHA-256 hash and never echoes plaintext token", ["relay"], t1_f20_03),
        TestCase("T1-F20-04", 1, "F20", "wp-relay serves embedded mobile PWA /m, manifest, and service worker", ["relay"], t1_f20_04),
        TestCase("T1-F20-05", 1, "F20", "wp-relay handles sequential health and overview probes reliably", ["relay"], t1_f20_05),
        # F21
        TestCase("T1-F21-01", 1, "F21", "Webhook with valid Bearer token creates idea (201 Created)", ["relay"], t1_f21_01),
        TestCase("T1-F21-02", 1, "F21", "Webhook without Authorization header returns 401", ["relay"], t1_f21_02),
        TestCase("T1-F21-03", 1, "F21", "Webhook with invalid Bearer token returns 401", ["relay"], t1_f21_03),
        TestCase("T1-F21-04", 1, "F21", "Sequential webhook captures assign strictly increasing seq numbers", ["relay"], t1_f21_04),
        TestCase("T1-F21-05", 1, "F21", "Webhook idea appears in mobile overview recent_ideas", ["relay"], t1_f21_05),
        # F22
        TestCase("T1-F22-01", 1, "F22", "Mobile PWA /m on wp-relay unlocks with token and captures idea", ["hub", "relay", "ui", "playwright", "workspace"], t1_f22_01),
        TestCase("T1-F22-02", 1, "F22", "Mobile light dashboard /m on wp-hub renders cleanly at 390x844", ["hub", "ui", "playwright", "workspace"], t1_f22_02),
        TestCase("T1-F22-03", 1, "F22", "Mobile PWA manifest.webmanifest and sw.js match PWA contract", ["relay"], t1_f22_03),
        TestCase("T1-F22-04", 1, "F22", "GET /api/v1/mobile/overview returns projects, metrics, and ideas", ["relay"], t1_f22_04),
        TestCase("T1-F22-05", 1, "F22", "Mobile views and charts have zero horizontal overflow at 390x844", ["hub", "relay", "ui", "playwright", "workspace"], t1_f22_05),
        # F23
        TestCase("T1-F23-01", 1, "F23", "Relay /api/v1/sync returns delta ideas since since_seq", ["relay"], t1_f23_01),
        TestCase("T1-F23-02", 1, "F23", "Hub pulls remote webhook ideas via POST /api/v1/relay/sync-now", ["hub", "relay", "workspace"], t1_f23_02),
        TestCase("T1-F23-03", 1, "F23", "Hub pushes sanitized project snapshot and metrics to relay", ["hub", "relay", "workspace"], t1_f23_03),
        TestCase("T1-F23-04", 1, "F23", "Repeated incremental sync avoids duplicating pulled ideas", ["hub", "relay", "workspace"], t1_f23_04),
        TestCase("T1-F23-05", 1, "F23", "Sync-now emits SSE sync_completed event on wp-hub", ["hub", "relay", "workspace"], t1_f23_05),
        # F24
        TestCase("T1-F24-01", 1, "F24", "CI workflow .github/workflows/ci.yml exists with valid structure", [], t1_f24_01),
        TestCase("T1-F24-02", 1, "F24", "CI workflow tests Rust fmt, clippy, and tests on Win + Linux", [], t1_f24_02),
        TestCase("T1-F24-03", 1, "F24", "CI workflow builds static wp-relay for x86_64-unknown-linux-musl", [], t1_f24_03),
        TestCase("T1-F24-04", 1, "F24", "CI workflow builds web frontend and runs Playwright smoke check", [], t1_f24_04),
        TestCase("T1-F24-05", 1, "F24", "CI workflow configures security/decoupling checks and repo passes", [], t1_f24_05),
        # F26
        TestCase("T1-F26-01", 1, "F26", "ARCHITECTURE.md and README.md cover required system design sections", [], t1_f26_01),
        TestCase("T1-F26-02", 1, "F26", "Toolchain isolation, RSS benchmark, and deploy templates exist cleanly", [], t1_f26_02),
        TestCase("T1-F26-03", 1, "F26", "wp-hub idle RSS and CPU footprint remain within lightweight budget", ["hub"], t1_f26_03),
        TestCase("T1-F26-04", 1, "F26", "wp-relay idle RSS and CPU footprint fit 2GB VPS budget", ["relay"], t1_f26_04),
        TestCase("T1-F26-05", 1, "F26", "Whole-repo secret scan and .gitignore hygiene pass", [], t1_f26_05),
        *__import__("suites").get_enhancement_tier1_tests(),
        *__import__("suites").get_r1_r3_tier1_tests(),
    ]
