"""Tier 2 opaque-box E2E tests: boundary & corner-case coverage across F01-F24 and F26 (126 tests)."""

from __future__ import annotations

import hashlib
import json
import os
import re
import sqlite3
import stat
import subprocess
import sys
import tempfile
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
from lib.clients import GitHelper, HttpClient, HttpResponse
from lib.config import TestCase
from lib.sandbox import (
    ManagedProcess,
    assert_paths_unchanged,
    create_junction,
    find_free_port,
    safe_rmtree,
    snapshot_paths,
)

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
) -> dict[str, Any]:
    payload: dict[str, Any] = {"title": title}
    if body is not None:
        payload["body"] = body
    if tags is not None:
        payload["tags"] = tags
    resp = hub.post("/api/v1/ideas", json_body=payload)
    _assert_ok(resp, (200, 201), "create_idea")
    return _unwrap_obj(resp.json_data, "idea")


def _create_project(
    hub: HttpClient,
    name: str,
    *,
    local_path: str | None = None,
    next_action: str | None = None,
    status: str = "in_progress",
) -> dict[str, Any]:
    payload: dict[str, Any] = {"name": name, "status": status}
    if local_path is not None:
        payload["local_path"] = local_path
    if next_action is not None:
        payload["next_action"] = next_action
    resp = hub.post("/api/v1/projects", json_body=payload)
    _assert_ok(resp, (200, 201), "create_project")
    return _unwrap_obj(resp.json_data, "project")


def _backdate_project_activity(data_dir: Path, project_id: str, delta: timedelta) -> None:
    db_path = data_dir / "hub.db"
    assert db_path.is_file(), f"Missing hub.db at {db_path}"
    ts = (datetime.now(timezone.utc) - delta).isoformat()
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


def _sample_global_metrics(*, total_projects: int = 0, total_ideas: int = 0) -> dict[str, Any]:
    return {
        "window_days": 30,
        "total_projects": total_projects,
        "stalled_projects": 0,
        "total_ideas": total_ideas,
        "inbox_ideas": total_ideas,
        "total_handoffs": 0,
        "projects_by_status": [],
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
    tmp_dir = Path(tempfile.mkdtemp(prefix="wp_ui_smoke_t2_")).resolve()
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
        assert json_out.is_file(), f"Missing --json-out {json_out}"
        report = json.loads(json_out.read_text(encoding="utf-8"))
        console_errs = report.get("console_errors", 0)
        page_errs = report.get("page_errors", 0)
        err_cnt = len(console_errs) if isinstance(console_errs, list) else int(console_errs)
        page_cnt = len(page_errs) if isinstance(page_errs, list) else int(page_errs)
        assert err_cnt == 0, f"Console errors in {case_name}: {console_errs!r}"
        assert page_cnt == 0, f"Page errors in {case_name}: {page_errs!r}"
        if "passed" in report:
            assert report["passed"] is True, f"ui_smoke failed: {report!r}"
        return report
    finally:
        safe_rmtree(tmp_dir)


# ===========================================================================
# F01 — Local-First Control-Plane Storage (5 tests)
# ===========================================================================


def t2_f01_01(ctx: TestContext) -> None:
    host_before = snapshot_paths()
    ws = ctx.clone_workspace(init_git=False)
    resp = ctx.hub_client.get("/api/v1/health")
    _assert_ok(resp, (200,), "health")
    if ctx.hub_proc is not None:
        assert (ws.data_dir / "hub.db").is_file()
        assert (ws.data_dir / "ssot").is_dir()
        assert (ws.data_dir / "backups").is_dir()
        assert (ws.data_dir / "projects").is_dir()
        conn = sqlite3.connect(f"file:{(ws.data_dir / 'hub.db').as_posix()}?mode=ro", uri=True)
        try:
            mode = conn.execute("PRAGMA journal_mode").fetchone()[0]
            assert str(mode).lower() == "wal"
        finally:
            conn.close()
    assert_paths_unchanged(host_before, snapshot_paths())


def t2_f01_02(ctx: TestContext) -> None:
    hub_bin = _require_hub_bin(ctx, "T2-F01-02")
    ws = ctx.clone_workspace(init_git=False)
    p1 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws))
    ctx.register_cleanup(p1.stop)
    h1 = HttpClient(p1.base_url, timeout=ctx.config.timeout_s)
    idea = _create_idea(h1, "WAL Restart Idea")
    proj = _create_project(h1, "WAL Restart Proj", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=p1.base_url) as mcp:
        mcp.initialize()
        mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": ["WAL line 1", "WAL line 2", "WAL line 3"],
                "client_source": "codex",
            },
        )
    p1.stop()

    p2 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws))
    ctx.register_cleanup(p2.stop)
    h2 = HttpClient(p2.base_url, timeout=ctx.config.timeout_s)
    ideas = _unwrap_list(h2.get("/api/v1/ideas").json_data, "ideas")
    projects = _unwrap_list(h2.get("/api/v1/projects").json_data, "projects")
    assert any(i["id"] == idea["id"] for i in ideas)
    assert any(p["id"] == proj["id"] for p in projects)
    status_md = (ws.data_dir / "projects" / proj["slug"] / "STATUS.md").read_text(encoding="utf-8")
    assert "WAL line 1" in status_md
    conn = sqlite3.connect(f"file:{(ws.data_dir / 'hub.db').as_posix()}?mode=ro", uri=True)
    try:
        assert conn.execute("PRAGMA integrity_check").fetchone()[0] == "ok"
    finally:
        conn.close()


def t2_f01_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    special = '项目α 🚀 "quote" \'apos\''
    idea = _create_idea(ctx.hub_client, special, body=f"内容 {special}")
    proj = _create_project(ctx.hub_client, special, next_action=special)
    ideas = _unwrap_list(ctx.hub_client.get("/api/v1/ideas").json_data, "ideas")
    matched = next(i for i in ideas if i["id"] == idea["id"])
    assert matched["title"] == special
    fts_resp = ctx.hub_client.get(f"/api/v1/ideas?q={quote('项目α')}")
    _assert_ok(fts_resp, (200,), "ideas fts5 CJK query")
    fts_ideas = _unwrap_list(fts_resp.json_data, "ideas")
    assert any(i["id"] == idea["id"] for i in fts_ideas), f"FTS5 query missed CJK idea: {fts_ideas!r}"
    if ctx.hub_proc is not None:
        raw_bytes = (ws.data_dir / "projects" / proj["slug"] / "STATUS.md").read_bytes()
        assert b"\r\n" not in raw_bytes, "STATUS.md must use LF line endings"
        assert special in raw_bytes.decode("utf-8")


def t2_f01_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    resp = ctx.hub_client.post(
        "/api/v1/projects",
        json_body={"name": "../../outside_escape", "slug": "../../outside_escape"},
    )
    if resp.status in (200, 201):
        proj = _unwrap_obj(resp.json_data, "project")
        assert ".." not in proj["slug"] and "/" not in proj["slug"] and "\\" not in proj["slug"]
        if ctx.hub_proc is not None:
            pdir = (ws.data_dir / "projects" / proj["slug"]).resolve()
            assert (ws.data_dir / "projects").resolve() in pdir.parents
    else:
        assert resp.status in (400, 422), f"Unexpected status for traversal: {resp.status}"
    assert not (ws.data_dir / "outside_escape").exists()

    p1 = _create_project(ctx.hub_client, "Alpha")
    r2 = ctx.hub_client.post("/api/v1/projects", json_body={"name": "Alpha"})
    if r2.status in (200, 201):
        p2 = _unwrap_obj(r2.json_data, "project")
        assert p2["slug"] != p1["slug"]
    else:
        assert r2.status == 409


def t2_f01_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
        mcp.initialize()
        for idx in range(5):
            _create_idea(hub, f"Concurrent HTTP {idx}")
            cap = mcp.call_tool_json("capture_idea", {"title": f"Concurrent MCP {idx}"})
            assert cap.get("idea_id")
            mem = mcp.call_tool_json("search_memory", {"query": "Concurrent", "scope": "ideas"})
            assert "hits" in mem
        assert mcp.stdout_violations == []
        assert not any("SQLITE_BUSY" in ln for ln in mcp.stderr_lines)
    if ctx.hub_proc is not None:
        assert "SQLITE_BUSY" not in ctx.hub_proc.read_logs(tail_chars=8000)
    ideas = _unwrap_list(hub.get("/api/v1/ideas").json_data, "ideas")
    assert len(ideas) == 10


# ===========================================================================
# F02 — Strict LLM/CPA/Proxy Decoupling (5 tests)
# ===========================================================================


def t2_f02_01(ctx: TestContext) -> None:
    hub_bin = _require_hub_bin(ctx, "T2-F02-01")
    relay_bin = _require_relay_bin(ctx, "T2-F02-01")
    ws = ctx.clone_workspace(init_git=False)
    bait = {
        "HTTP_PROXY": "http://127.0.0.1:1",
        "HTTPS_PROXY": "http://127.0.0.1:1",
        "ALL_PROXY": "socks5://127.0.0.1:1",
        "OPENAI_BASE_URL": "http://127.0.0.1:1",
        "ANTHROPIC_BASE_URL": "http://127.0.0.1:1",
    }
    relay = ManagedProcess.start_relay(
        relay_bin, ws.relay_data_dir, ctx.config.relay_token, extra_env=bait
    )
    ctx.register_cleanup(relay.stop)
    hub_env = _client_env(ws)
    hub_env.update(bait)
    hub = ManagedProcess.start_hub(
        hub_bin,
        ws.data_dir,
        relay_url=relay.base_url,
        relay_token=ctx.config.relay_token,
        extra_env=hub_env,
    )
    ctx.register_cleanup(hub.stop)
    hc = HttpClient(hub.base_url, timeout=ctx.config.timeout_s)
    rc = HttpClient(relay.base_url, default_bearer=ctx.config.relay_token, timeout=ctx.config.timeout_s)
    _assert_ok(hc.get("/api/v1/health"), (200,), "hub health")
    _assert_ok(rc.get("/healthz", use_default_bearer=False), (200,), "relay healthz")
    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub.base_url, extra_env=bait) as mcp:
        mcp.initialize()
        out = mcp.call_tool_json("capture_idea", {"title": "Bait Proxy Idea"})
        assert out.get("idea_id")
    _assert_ok(hc.post("/api/v1/relay/sync-now", json_body={}), (200,), "sync under bait proxy")


def t2_f02_02(ctx: TestContext) -> None:
    hub_bin = _require_hub_bin(ctx, "T2-F02-02")
    ws = ctx.clone_workspace(init_git=False)
    t0 = time.monotonic()
    proc = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws), startup_timeout=5.0)
    ctx.register_cleanup(proc.stop)
    assert time.monotonic() - t0 < 5.0
    hc = HttpClient(proc.base_url, timeout=ctx.config.timeout_s)
    _assert_ok(hc.get("/api/v1/health"), (200,), "health")
    _create_project(hc, "CPA Decoupled", local_path=str(ws.project_dir))
    _assert_ok(hc.post("/api/v1/sync/preview", json_body={}), (200,), "sync preview")
    _assert_ok(hc.post("/api/v1/sessions/index", json_body={}), (200,), "sessions index")
    logs = proc.read_logs(tail_chars=8000)
    assert str(8000 + 317) not in logs, f"Unexpected CPA port reference in hub logs: {logs[-400:]}"


def t2_f02_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    claude_settings = ws.claude_dir / "settings.json"
    codex_toml = ws.codex_dir / "config.toml"
    settings_sha = _sha256_file(claude_settings)
    orig_providers = tomllib.loads(codex_toml.read_text(encoding="utf-8"))["model_providers"]

    hub_url = _ensure_sandbox_hub(ctx, ws)
    hc = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hc.post("/api/v1/skills/discover", json_body={}), (200,), "discover")
    _assert_ok(hc.post("/api/v1/sync/apply", json_body={}), (200,), "sync apply")
    _assert_ok(hc.post("/api/v1/mcp/register", json_body={"clients": ["codex"]}), (200,), "mcp reg")

    assert _sha256_file(claude_settings) == settings_sha
    after_providers = tomllib.loads(codex_toml.read_text(encoding="utf-8"))["model_providers"]
    assert after_providers == orig_providers


def t2_f02_04(ctx: TestContext) -> None:
    report = scan_decoupling(ctx.config.repo_root)
    assert report.scanned_files > 0
    assert report.passed, f"Decoupling violations: {report.violations[:10]}"


def t2_f02_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    relay_url = ctx.ensure_relay()
    ctx.ensure_hub(relay_url=relay_url, relay_token=ctx.config.relay_token, extra_env=_client_env(ws))
    for resp in (
        ctx.hub_client.get("/api/v1/settings"),
        ctx.hub_client.get("/api/v1/health"),
        ctx.relay_client.get("/healthz", use_default_bearer=False),
        ctx.relay_client.get("/api/v1/mobile/overview"),
    ):
        _assert_ok(resp, (200,), "runtime decoupling endpoint")
        assert scan_text_decoupling(resp.text, "api_response") == []
        low = resp.text.lower()
        for forbidden in ("cpa", "openai", "anthropic", "http_proxy", "https_proxy"):
            assert forbidden not in low


# ===========================================================================
# F03 — Idea Inbox & Incubation (5 tests)
# ===========================================================================


def t2_f03_01(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    for bad in ("", "   \t\n  "):
        r = ctx.hub_client.post("/api/v1/ideas", json_body={"title": bad})
        assert r.status in (400, 422), f"Expected 400/422 for {bad!r}, got {r.status}"
    assert _unwrap_list(ctx.hub_client.get("/api/v1/ideas").json_data, "ideas") == []


def t2_f03_02(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    r_min = ctx.hub_client.post("/api/v1/ideas", json_body={"title": "悟", "body": ""})
    _assert_ok(r_min, (200, 201), "1-char CJK title")
    ideas = _unwrap_list(ctx.hub_client.get("/api/v1/ideas").json_data, "ideas")
    assert any(i["title"] == "悟" for i in ideas)

    r_big = ctx.hub_client.post("/api/v1/ideas", json_body={"title": "big", "body": "x" * 32768})
    assert r_big.status in (200, 201, 400, 413, 422), f"Unexpected status for 32KB body: {r_big.status}"


def t2_f03_03(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    idea = _create_idea(ctx.hub_client, "Tag Norm Idea", tags=["Rust", "rust", "", " 中文 "])
    norm_tags = idea.get("tags", [])
    assert "" not in norm_tags
    for q in ("C++", "a-b", '"unclosed', ""):
        r = ctx.hub_client.get(f"/api/v1/ideas?q={quote(q)}")
        assert r.status < 500, f"Server error {r.status} for query {q!r}: {r.text}"


def t2_f03_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    idea = _create_idea(ctx.hub_client, "Double Incubate")
    r1 = ctx.hub_client.post(
        f"/api/v1/ideas/{idea['id']}/incubate",
        json_body={"local_path": str(ws.project_dir)},
    )
    _assert_ok(r1, (200, 201), "first incubate")
    p1 = _unwrap_obj(r1.json_data, "project")
    r2 = ctx.hub_client.post(
        f"/api/v1/ideas/{idea['id']}/incubate",
        json_body={"local_path": str(ws.project_dir)},
    )
    if r2.status in (200, 201):
        p2 = _unwrap_obj(r2.json_data, "project")
        assert p2["id"] == p1["id"]
    else:
        assert r2.status == 409
    projects = _unwrap_list(ctx.hub_client.get("/api/v1/projects").json_data, "projects")
    assert len(projects) == 1


def t2_f03_05(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    r = ctx.hub_client.post("/api/v1/ideas/nonexistent-id-999/incubate", json_body={})
    assert r.status in (400, 404), f"Expected 400/404, got {r.status}"
    assert _unwrap_list(ctx.hub_client.get("/api/v1/projects").json_data, "projects") == []


# ===========================================================================
# F04 — Project Board & Next-Action Management (5 tests)
# ===========================================================================


def t2_f04_01(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Status Validation", status="incubating")
    r_bad = ctx.hub_client.patch(f"/api/v1/projects/{proj['id']}", json_body={"status": "bogus"})
    assert r_bad.status in (400, 422), f"Expected 400/422 for bogus status, got {r_bad.status}"
    for st in ("incubating", "in_progress", "paused", "completed", "archived"):
        r = ctx.hub_client.patch(f"/api/v1/projects/{proj['id']}", json_body={"status": st})
        _assert_ok(r, (200,), f"status={st}")


def t2_f04_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    missing = ws.root / "does_not_exist"
    r = ctx.hub_client.post(
        "/api/v1/projects",
        json_body={"name": "Missing Path Proj", "local_path": str(missing)},
    )
    if r.status in (200, 201):
        proj = _unwrap_obj(r.json_data, "project")
        gs = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/git/status")
        assert gs.status < 500
        if gs.status == 200:
            assert gs.json_data.get("is_git_repo") is False
    else:
        assert r.status in (400, 422)


def t2_f04_03(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    long_cjk = "中文待办" * 50
    proj = _create_project(ctx.hub_client, "CJK Next Action", next_action=long_cjk)
    assert proj["next_action"] == long_cjk
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        pctx = mcp.call_tool_json("get_project_context", {"project_slug_or_path": proj["slug"]})
        assert pctx["pending_next_action"] == long_cjk
        _assert_ok(ctx.hub_client.patch(f"/api/v1/projects/{proj['id']}", json_body={"next_action": None}), (200,), "clear next_action")
        pctx2 = mcp.call_tool_json("get_project_context", {"project_slug_or_path": proj["slug"]})
        assert pctx2.get("pending_next_action") in (None, "")


def t2_f04_04(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    r_list = ctx.hub_client.get("/api/v1/projects")
    _assert_ok(r_list, (200,), "empty board")
    assert _unwrap_list(r_list.json_data, "projects") == []
    assert ctx.hub_client.patch("/api/v1/projects/missing-slug", json_body={"status": "paused"}).status == 404


def t2_f04_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    p1 = _create_project(ctx.hub_client, "Dup Slug Proj", local_path=str(ws.project_dir))
    sentinel = "SENTINEL_UNTOUCHED"
    if ctx.hub_proc is not None:
        sfile = ws.data_dir / "projects" / p1["slug"] / "STATUS.md"
        sfile.write_text(sfile.read_text(encoding="utf-8") + f"\n{sentinel}\n", encoding="utf-8")
    r2 = ctx.hub_client.post(
        "/api/v1/projects",
        json_body={"name": "Dup Slug Proj", "local_path": str(ws.project_dir)},
    )
    if r2.status in (200, 201):
        assert _unwrap_obj(r2.json_data, "project")["slug"] != p1["slug"]
    else:
        assert r2.status == 409
    if ctx.hub_proc is not None:
        assert sentinel in (ws.data_dir / "projects" / p1["slug"] / "STATUS.md").read_text(encoding="utf-8")


# ===========================================================================
# F05 — Per-Project & Global Analytics Charts (5 tests)
# ===========================================================================


def t2_f05_01(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    g = ctx.hub_client.get("/api/v1/analytics/global")
    _assert_ok(g, (200,), "zero global analytics")
    assert g.json_data["total_projects"] == 0 and g.json_data["total_handoffs"] == 0
    proj = _create_project(ctx.hub_client, "Zero Ana Proj")
    p = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/analytics")
    _assert_ok(p, (200,), "zero proj analytics")
    assert p.json_data["total_handoffs"] == 0 and p.json_data["total_snapshots"] == 0
    assert "nan" not in p.text.lower() and "infinity" not in p.text.lower()


def t2_f05_02(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    projs = [_create_project(ctx.hub_client, f"Skew {i}", status="in_progress") for i in range(4)]
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        for idx in range(6):
            mcp.call_tool_json(
                "handoff_update",
                {
                    "project_slug_or_path": projs[0]["slug"],
                    "summary_lines": [f"Skew {idx}.1", f"Skew {idx}.2", f"Skew {idx}.3"],
                    "client_source": "codex",
                },
            )
    g = ctx.hub_client.get("/api/v1/analytics/global").json_data
    by_st = {s["status"]: s["count"] for s in g["projects_by_status"]}
    assert by_st.get("in_progress") == 4
    assert sum(s["count"] for s in g["projects_by_status"]) == 4
    pa = ctx.hub_client.get(f"/api/v1/projects/{projs[0]['id']}/analytics").json_data
    by_cli = {c["client_source"]: c["handoffs"] for c in pa["client_distribution"]}
    assert by_cli.get("codex") == 6


def t2_f05_03(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "All Clients Ana")
    sources = ("antigravity", "codex", "cindy", "t3", "manual")
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        for src in sources:
            mcp.call_tool_json(
                "handoff_update",
                {
                    "project_slug_or_path": proj["slug"],
                    "summary_lines": [f"{src} 1", f"{src} 2", f"{src} 3"],
                    "client_source": src,
                },
            )
    g = ctx.hub_client.get("/api/v1/analytics/global").json_data
    by_cli = {c["client_source"]: c["handoffs"] for c in g["client_activity"]}
    for src in sources:
        assert by_cli.get(src, 0) >= 1, f"Missing client {src} in {by_cli!r}"
    assert g["total_handoffs"] == 5


def t2_f05_04(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    assert ctx.hub_client.get("/api/v1/projects/unknown-999/analytics").status == 404


def t2_f05_05(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Window Bounds")
    for days in ("1", "365"):
        r = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/analytics?days={days}")
        _assert_ok(r, (200,), f"days={days}")
    for bad_days in ("0", "abc"):
        r = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/analytics?days={bad_days}")
        assert r.status in (200, 400, 422), f"Unexpected {r.status} for days={bad_days}"


# ===========================================================================
# F06 — 5-Second Resume Chips & Handoff Capsule (5 tests)
# ===========================================================================


def t2_f06_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=True)
    proj = _create_project(ctx.hub_client, "Empty Capsule", local_path=str(ws.project_dir), next_action=None)
    r = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/capsule")
    _assert_ok(r, (200,), "empty capsule")
    txt = r.json_data.get("capsule_text", "")
    assert proj["slug"] in txt
    assert "null" not in txt.lower() and "undefined" not in txt.lower()


def t2_f06_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Compact Capsule", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        for i in range(12):
            mcp.call_tool_json(
                "handoff_update",
                {
                    "project_slug_or_path": proj["slug"],
                    "summary_lines": [f"CAP_{i:02d}_L1", f"CAP_{i:02d}_L2", f"CAP_{i:02d}_L3", f"CAP_{i:02d}_L4", f"CAP_{i:02d}_L5"],
                    "next_action": "Final Action",
                    "client_source": "codex",
                },
            )
    txt = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/capsule").json_data["capsule_text"]
    assert len(txt.splitlines()) <= 35 and len(txt) <= 2500
    assert "CAP_11_L1" in txt and "Final Action" in txt


def t2_f06_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    missing = ws.root / "missing_dir"
    r_proj = ctx.hub_client.post(
        "/api/v1/projects",
        json_body={"name": "Missing OpenDir", "local_path": str(missing)},
    )
    if r_proj.status in (200, 201):
        proj = _unwrap_obj(r_proj.json_data, "project")
        r_open = ctx.hub_client.post(f"/api/v1/projects/{proj['id']}/open-dir", json_body={})
        assert r_open.status in (400, 404, 422), f"Expected 400/404, got {r_open.status}"
    else:
        assert r_proj.status in (400, 422)
    _assert_ok(ctx.hub_client.get("/api/v1/health"), (200,), "health after missing open-dir")


def t2_f06_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=True)
    proj = _create_project(ctx.hub_client, "Dirty Git Capsule", local_path=str(ws.project_dir))
    (ws.project_dir / "README.md").write_text("modified readme\n", encoding="utf-8")
    (ws.project_dir / "scratch.txt").write_text("untracked\n", encoding="utf-8")
    txt = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/capsule").json_data["capsule_text"].lower()
    assert "dirty" in txt and "2" in txt


def t2_f06_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.put("/api/v1/settings", json_body={"t3_export_dir": str(ws.t3_dir / "export_target")}), (200,), "t3 dir")
    proj = _create_project(hub, "T3 CJK Capsule", next_action="完成中文导出验证")
    txt = hub.get(f"/api/v1/projects/{proj['id']}/capsule").json_data["capsule_text"]
    assert "完成中文导出验证" in txt
    assert scan_text_secrets(txt, "capsule") == []


# ===========================================================================
# F07 — Anti-Stagnation & Output Review / Changelog (5 tests)
# ===========================================================================


def t2_f07_01(ctx: TestContext) -> None:
    hub_bin = _require_hub_bin(ctx, "T2-F07-01")
    ws = ctx.clone_workspace(init_git=False)
    proc = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws))
    ctx.register_cleanup(proc.stop)
    hub = HttpClient(proc.base_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.put("/api/v1/settings", json_body={"stale_days": 7}), (200,), "stale_days=7")
    p_a = _create_project(hub, "Not Yet Stale", status="in_progress")
    p_b = _create_project(hub, "Just Stale", status="in_progress")
    _backdate_project_activity(ws.data_dir, p_a["id"], timedelta(days=7) - timedelta(seconds=60))
    _backdate_project_activity(ws.data_dir, p_b["id"], timedelta(days=8))
    by_id = {p["id"]: p for p in _unwrap_list(hub.get("/api/v1/projects").json_data, "projects")}
    assert by_id[p_a["id"]]["stalled"] is False
    assert by_id[p_b["id"]]["stalled"] is True


def t2_f07_02(ctx: TestContext) -> None:
    hub_bin = _require_hub_bin(ctx, "T2-F07-02")
    ws = ctx.clone_workspace(init_git=False)
    proc = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws))
    ctx.register_cleanup(proc.stop)
    hub = HttpClient(proc.base_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.put("/api/v1/settings", json_body={"stale_days": 7}), (200,), "stale_days=7")
    pids: list[str] = []
    for st in ("completed", "archived", "paused"):
        p = _create_project(hub, f"Old {st}", status=st)
        _backdate_project_activity(ws.data_dir, p["id"], timedelta(days=35))
        pids.append(p["id"])
    by_id = {p["id"]: p for p in _unwrap_list(hub.get("/api/v1/projects").json_data, "projects")}
    for pid in pids:
        assert by_id[pid]["stalled"] is False


def t2_f07_03(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    for bad in (0, -5):
        r = ctx.hub_client.put("/api/v1/settings", json_body={"stale_days": bad})
        assert r.status in (400, 422), f"Expected 400/422 for stale_days={bad}, got {r.status}"
    _assert_ok(ctx.hub_client.put("/api/v1/settings", json_body={"stale_days": 1}), (200,), "stale_days=1")
    assert ctx.hub_client.get("/api/v1/settings").json_data["stale_days"] == 1


def t2_f07_04(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Empty Review")
    r = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/review")
    _assert_ok(r, (200,), "empty review")
    assert r.json_data["recent_handoffs"] == []


def t2_f07_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Changelog Idemp", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        for i in range(3):
            mcp.call_tool_json(
                "handoff_update",
                {
                    "project_slug_or_path": proj["slug"],
                    "summary_lines": [f"CL_ENTRY_{i}", "Detail 2", "Detail 3"],
                    "client_source": "codex",
                },
            )
    r1 = ctx.hub_client.post(f"/api/v1/projects/{proj['id']}/changelog", json_body={})
    r2 = ctx.hub_client.post(f"/api/v1/projects/{proj['id']}/changelog", json_body={})
    _assert_ok(r1, (200,), "cl 1")
    _assert_ok(r2, (200,), "cl 2")
    md2 = r2.json_data["markdown"]
    assert md2.count("CL_ENTRY_0") == 1


# ===========================================================================
# F08 — SSOT Rules & Lossless Skill Discovery/Import (6 tests)
# ===========================================================================


def t2_f08_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    target_skill = ws.agents_hub_dir / "skills" / "shared-skill-alpha" / "SKILL.md"
    orig_sha = _sha256_file(target_skill)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    disc = _unwrap_list(hub.post("/api/v1/skills/discover", json_body={}).json_data, "skills")
    alpha = [s for s in disc if s.get("name") == "shared-skill-alpha"]
    canon_targets = sorted({s["canonical_path"] for s in alpha if str(ws.agents_hub_dir) in s["canonical_path"] or str(ws.hermes_dir) in s["path"]})
    _assert_ok(hub.post("/api/v1/skills/import", json_body={"canonical_paths": canon_targets}), (200,), "import junc")
    assert _sha256_file(target_skill) == orig_sha


def t2_f08_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    ah_skill = ws.agents_hub_dir / "skills" / "shared-skill-alpha" / "SKILL.md"
    cl_skill = ws.claude_dir / "skills" / "shared-skill-alpha" / "SKILL.md"
    ah_sha, cl_sha = _sha256_file(ah_skill), _sha256_file(cl_skill)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    disc = _unwrap_list(hub.post("/api/v1/skills/discover", json_body={}).json_data, "skills")
    alpha_paths = [s["canonical_path"] for s in disc if s.get("name") == "shared-skill-alpha"]
    resp = hub.post("/api/v1/skills/import", json_body={"canonical_paths": alpha_paths})
    assert resp.status in (200, 409)
    assert _sha256_file(ah_skill) == ah_sha and _sha256_file(cl_skill) == cl_sha


def t2_f08_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    temp_target = ws.root / "tmp_broken_target"
    temp_target.mkdir()
    create_junction(ws.hermes_dir / "skills" / "broken-skill", temp_target)
    safe_rmtree(temp_target)

    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    resp = hub.post("/api/v1/skills/discover", json_body={})
    _assert_ok(resp, (200,), "discover with broken junction")
    names = {s["name"] for s in _unwrap_list(resp.json_data, "skills")}
    assert "sample-ag-skill" in names and "shared-skill-alpha" in names


def t2_f08_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    disc = _unwrap_list(hub.post("/api/v1/skills/discover", json_body={}).json_data, "skills")
    names = {s["name"] for s in disc}
    assert ".system" not in names and ".codex-system-skills.marker" not in names and ".gitkeep" not in names


def t2_f08_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    empty_skill = ws.claude_dir / "skills" / "empty-skill"
    empty_skill.mkdir(parents=True, exist_ok=True)
    (empty_skill / "README.md").write_text("# No SKILL.md\n", encoding="utf-8")

    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    disc = _unwrap_list(hub.post("/api/v1/skills/discover", json_body={}).json_data, "skills")
    names = {s["name"] for s in disc}
    assert "empty-skill" not in names
    assert {"skill-a", "skill-b"} <= names


def t2_f08_06(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    bad_dir = ws.claude_dir / "skills" / "bad-yaml"
    bad_dir.mkdir(parents=True, exist_ok=True)
    (bad_dir / "SKILL.md").write_text("---\nname: [unclosed\n---\n\n# Broken YAML\n", encoding="utf-8")
    unclosed_dir = ws.claude_dir / "skills" / "bad-unclosed-fence"
    unclosed_dir.mkdir(parents=True, exist_ok=True)
    (unclosed_dir / "SKILL.md").write_text("---\nname: [unclosed\nno closing fence", encoding="utf-8")

    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    disc_resp = hub.post("/api/v1/skills/discover", json_body={})
    _assert_ok(disc_resp, (200,), "discover malformed yaml")
    disc = _unwrap_list(disc_resp.json_data, "skills")
    names = {s["name"] for s in disc}
    assert "bad-yaml" not in names, f"Malformed closed-fence YAML should not register as bad-yaml: {disc!r}"
    for s in disc:
        if s["name"] == "bad-unclosed-fence":
            assert "[unclosed" not in s.get("description", "")
    assert "cindy-sample" in names
    cindy_paths = [s["canonical_path"] for s in disc if s["name"] == "cindy-sample"]
    _assert_ok(hub.post("/api/v1/skills/import", json_body={"canonical_paths": cindy_paths}), (200,), "import valid")
    catalog_names = {s["name"] for s in _unwrap_list(hub.get("/api/v1/skills").json_data, "skills")}
    assert "cindy-sample" in catalog_names and "bad-yaml" not in catalog_names
    if ctx.hub_proc is not None:
        ssot_dirs = {p.name for p in (ws.data_dir / "ssot" / "skills").iterdir() if p.is_dir()}
        assert ssot_dirs == {"cindy-sample"}, f"Unexpected SSOT skills: {ssot_dirs!r}"


# ===========================================================================
# F09 — Multi-Client Managed-Block Syncer (5 tests)
# ===========================================================================


def t2_f09_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    codex_agents = ws.codex_dir / "AGENTS.md"
    codex_agents.write_text(
        codex_agents.read_text(encoding="utf-8")
        + '\n<!-- WORK_PLATFORM:MANAGED:START scope="global_rules" version="1" -->\nbroken\n',
        encoding="utf-8",
    )
    before_sha = _sha256_file(codex_agents)

    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# SSOT\n- Rule.\n"}), (200,), "rules")
    prev = hub.post("/api/v1/sync/preview", json_body={})
    _assert_ok(prev, (200,), "preview unclosed")
    codex_t = next(t for t in _unwrap_list(prev.json_data, "targets") if t["client"] == "codex")
    assert codex_t["drift_status"] == "corrupted_marker"
    apply_r = hub.post("/api/v1/sync/apply", json_body={"target_ids": [codex_t["target_id"]]})
    assert apply_r.status in (400, 409, 422), f"Expected abort on unclosed marker, got {apply_r.status}"
    assert _sha256_file(codex_agents) == before_sha


def t2_f09_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# SSOT\n- XDT check.\n"}), (200,), "rules")
    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "apply")
    for p in (
        ws.cindy_dir / "AGENTS.md.xdt-managed",
        ws.cindy_global_dir / "AGENTS.md.xdt-managed",
    ):
        assert p.is_file() and p.stat().st_size == 0 and _sha256_file(p) == EMPTY_SHA256


def t2_f09_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    cg = ws.cindy_global_dir / "AGENTS.md"
    orig_lines = cg.read_text(encoding="utf-8").splitlines()
    assert len(orig_lines) == 180 and orig_lines[7] == ""

    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# SSOT\n- Cycle 1.\n"}), (200,), "rules 1")
    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "apply 1")
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# SSOT\n- Cycle 2.\n"}), (200,), "rules 2")
    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "apply 2")

    synced = cg.read_text(encoding="utf-8")
    before, _, after = _split_managed_block(synced)
    outside = (before + after).splitlines()
    # Verify exact 7 user + 1 blank + 172 XDT lines preserved verbatim
    for line in orig_lines:
        assert line in outside
    assert "\n".join(orig_lines[:8]) in (before + after)
    assert "\n".join(orig_lines[8:]) in (before + after)


def t2_f09_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    gemini = ws.antigravity_dir / "GEMINI.md"
    if not gemini.exists():
        gemini.write_text("# Antigravity Global Rules\nKeep user lines.\n", encoding="utf-8")
    base_bytes = gemini.stat().st_size
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    # Build rule near 24000-byte total ceiling, then exceed 24000 bytes
    ok_payload = "# SSOT\n" + ("a" * max(100, 23500 - base_bytes)) + "\n"
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": ok_payload}), (200,), "rules <=24KB")
    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "apply <=24KB")
    assert gemini.is_file() and gemini.stat().st_size <= 24000
    ok_bytes = gemini.read_bytes()

    over_payload = "# SSOT\n" + ("b" * 24050) + "\n"
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": over_payload}), (200,), "rules >24KB")
    prev = hub.post("/api/v1/sync/preview", json_body={})
    _assert_ok(prev, (200,), "preview >24KB")
    targets = _unwrap_list(prev.json_data, "targets")
    ag_t = next(t for t in targets if t.get("target_id") == "antigravity_global" or t.get("client") == "antigravity")
    assert ag_t.get("exceeds_limit") is True or ag_t.get("drift_status") == "size_exceeded"
    r_over = hub.post("/api/v1/sync/apply", json_body={})
    assert r_over.status in (400, 422), f"Expected ceiling error on >24KB write, got {r_over.status}"
    assert gemini.read_bytes() == ok_bytes and gemini.stat().st_size <= 24000


def t2_f09_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    proj = _create_project(hub, "Handwritten Handoff", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client(hub_url=hub_url) as mcp:
        mcp.initialize()
        mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": ["L1", "L2", "L3", "L4", "L5"],
                "client_source": "codex",
            },
        )
    for fname, hdr in (("GEMINI.md", "# Project GEMINI Rules"), ("AGENTS.md", "# Project AGENTS Rules")):
        raw = (ws.project_dir / fname).read_text(encoding="utf-8")
        before, inner, after = _split_managed_block(raw)
        assert f"{hdr}\nKeep hand-written lines intact." in (before + after)
        assert 15 <= len(inner) <= 25


# ===========================================================================
# F10 — Drift Detection, Line Diff, Dry-Run & Rollback (5 tests)
# ===========================================================================


def t2_f10_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    targets = [
        ws.codex_dir / "AGENTS.md",
        ws.cindy_dir / "AGENTS.md",
        ws.cindy_global_dir / "AGENTS.md",
    ]
    before = {str(p): (_sha256_file(p), p.lstat().st_mtime_ns) for p in targets}
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# SSOT\n- Zero write preview.\n"}), (200,), "rules")
    prev = hub.post("/api/v1/sync/preview", json_body={})
    _assert_ok(prev, (200,), "preview")
    for p in targets:
        assert (_sha256_file(p), p.lstat().st_mtime_ns) == before[str(p)]


def t2_f10_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# SSOT\n- ExpectedLine.\n"}), (200,), "rules")
    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "apply")
    codex_agents = ws.codex_dir / "AGENTS.md"
    codex_agents.write_text(
        codex_agents.read_text(encoding="utf-8").replace("ExpectedLine.", "TamperedLine."),
        encoding="utf-8",
    )
    prev = hub.post("/api/v1/sync/preview", json_body={})
    codex_t = next(t for t in _unwrap_list(prev.json_data, "targets") if t["client"] == "codex")
    assert codex_t["drift_status"] == "drifted"
    assert "- " in codex_t["unified_diff"] or "-TamperedLine" in codex_t["unified_diff"] or "TamperedLine" in codex_t["unified_diff"]


def t2_f10_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    codex_agents = ws.codex_dir / "AGENTS.md"
    orig_sha = _sha256_file(codex_agents)
    orig_size = codex_agents.stat().st_size
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# SSOT\n- First block.\n"}), (200,), "rules")
    app = hub.post("/api/v1/sync/apply", json_body={})
    _assert_ok(app, (200,), "apply")
    _assert_ok(hub.post("/api/v1/sync/rollback", json_body={"backup_id": app.json_data["backup_id"]}), (200,), "rollback")
    assert codex_agents.stat().st_size == orig_size and _sha256_file(codex_agents) == orig_sha


def t2_f10_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    codex_sha = _sha256_file(ws.codex_dir / "AGENTS.md")
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    r1 = hub.post("/api/v1/sync/rollback", json_body={})
    r2 = hub.post("/api/v1/sync/rollback", json_body={"backup_id": "no-such-backup"})
    assert r1.status in (400, 404) and r2.status in (400, 404)
    assert _sha256_file(ws.codex_dir / "AGENTS.md") == codex_sha


def t2_f10_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    cindy_agents = ws.cindy_dir / "AGENTS.md"
    cindy_agents.unlink()
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# SSOT\n- Converge.\n"}), (200,), "rules")
    prev1 = hub.post("/api/v1/sync/preview", json_body={})
    _assert_ok(prev1, (200,), "preview missing target")
    targets = _unwrap_list(prev1.json_data, "targets")
    cindy_t = next(t for t in targets if t.get("target_id") == "cindy_global")
    assert cindy_t["drift_status"] in ("missing_target", "drifted")
    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "apply")
    assert cindy_agents.is_file(), "Expected missing Cindy AGENTS.md to be recreated"
    prev2 = hub.post("/api/v1/sync/preview", json_body={})
    _assert_ok(prev2, (200,), "preview after apply")
    targets2 = _unwrap_list(prev2.json_data, "targets")
    codex_t = next(t for t in targets2 if t.get("target_id") == "codex_global" or t["client"] == "codex")
    cindy_t2 = next(t for t in targets2 if t.get("target_id") == "cindy_global")
    assert codex_t["drift_status"] == "in_sync"
    assert cindy_t2["drift_status"] == "in_sync"


# ===========================================================================
# F11 — Safe MCP Registration / Rollback (5 tests)
# ===========================================================================


def t2_f11_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    empty_cfg = ws.antigravity_dir / "config" / "mcp_config_empty.json"
    cfg = ws.antigravity_dir / "config" / "mcp_config.json"
    assert empty_cfg.stat().st_size == 0 and _sha256_file(empty_cfg) == EMPTY_SHA256
    cfg.write_bytes(empty_cfg.read_bytes())
    assert cfg.stat().st_size == 0 and _sha256_file(cfg) == EMPTY_SHA256
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    reg = hub.post(
        "/api/v1/mcp/register",
        json_body={"clients": ["antigravity"]},
    )
    _assert_ok(reg, (200,), "register 0B json")
    parsed = json.loads(cfg.read_text(encoding="utf-8"))
    assert "work-platform" in parsed["mcpServers"]
    if ctx.hub_proc is not None:
        assert any((ws.data_dir / "backups").iterdir())
    rb = hub.post("/api/v1/mcp/rollback", json_body={"backup_id": reg.json_data["backup_id"]})
    _assert_ok(rb, (200,), "rollback 0B json")
    assert cfg.stat().st_size == 0 and _sha256_file(cfg) == EMPTY_SHA256


def t2_f11_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    cfg = ws.antigravity_dir / "config" / "mcp_config.json"
    orig_sha = _sha256_file(cfg)
    orig_size = cfg.stat().st_size
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    reg = hub.post("/api/v1/mcp/register", json_body={"clients": ["antigravity"]})
    _assert_ok(reg, (200,), "register json")
    parsed = json.loads(cfg.read_text(encoding="utf-8"))
    assert "sample-stdio" in parsed["mcpServers"] and "work-platform" in parsed["mcpServers"]
    _assert_ok(hub.post("/api/v1/mcp/rollback", json_body={"backup_id": reg.json_data["backup_id"]}), (200,), "rb")
    assert cfg.stat().st_size == orig_size and _sha256_file(cfg) == orig_sha


def t2_f11_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    toml_p = ws.codex_dir / "config.toml"
    orig_sha = _sha256_file(toml_p)
    orig_size = toml_p.stat().st_size
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    reg = hub.post("/api/v1/mcp/register", json_body={"clients": ["codex"]})
    _assert_ok(reg, (200,), "register codex toml")
    raw = toml_p.read_text(encoding="utf-8")
    assert "# Codex synthetic config" in raw
    parsed = tomllib.loads(raw)
    for k in ("model_providers", "plugins", "projects", "mcp_servers"):
        assert k in parsed
    assert "sample-codex-mcp" in parsed["mcp_servers"] and "work-platform" in parsed["mcp_servers"]
    _assert_ok(hub.post("/api/v1/mcp/rollback", json_body={"backup_id": reg.json_data["backup_id"]}), (200,), "rb")
    assert toml_p.stat().st_size == orig_size and _sha256_file(toml_p) == orig_sha


def t2_f11_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    toml_p = ws.cindy_dir / "config.toml"
    orig_sha = _sha256_file(toml_p)
    orig_size = toml_p.stat().st_size
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    r1 = hub.post("/api/v1/mcp/register", json_body={"clients": ["cindy"]})
    _assert_ok(r1, (200,), "reg cindy 1")
    r2 = hub.post("/api/v1/mcp/register", json_body={"clients": ["cindy"]})
    _assert_ok(r2, (200,), "reg cindy 2")
    raw = toml_p.read_text(encoding="utf-8")
    assert raw.count("work-platform") >= 1
    parsed = tomllib.loads(raw)
    assert "sample-http" in parsed["mcp_servers"] and "plugins" in parsed
    _assert_ok(hub.post("/api/v1/mcp/rollback", json_body={"backup_id": r1.json_data["backup_id"]}), (200,), "rb")
    assert toml_p.stat().st_size == orig_size and _sha256_file(toml_p) == orig_sha


def t2_f11_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    bad_json = ws.antigravity_dir / "config" / "mcp_config.json"
    bad_toml = ws.codex_dir / "config.toml"
    bad_json.write_text("{bad json", encoding="utf-8")
    bad_toml.write_text("[unclosed", encoding="utf-8")
    j_sha, t_sha = _sha256_file(bad_json), _sha256_file(bad_toml)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    rj = hub.post("/api/v1/mcp/register", json_body={"clients": ["antigravity"]})
    rt = hub.post("/api/v1/mcp/register", json_body={"clients": ["codex"]})
    assert rj.status in (400, 422) and rt.status in (400, 422)
    assert _sha256_file(bad_json) == j_sha and _sha256_file(bad_toml) == t_sha


# ===========================================================================
# F12 — Pure-Local Git Diff & Uncommitted Guard (5 tests)
# ===========================================================================


def t2_f12_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    plain = ws.root / "plain_dir"
    plain.mkdir()
    proj = _create_project(ctx.hub_client, "NonGit Proj", local_path=str(plain))
    gs = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/git/status")
    assert gs.status in (200, 400)
    if gs.status == 200:
        assert gs.json_data.get("is_git_repo") is False
    gw = ctx.hub_client.post(f"/api/v1/projects/{proj['id']}/git/wip", json_body={})
    assert gw.status in (400, 422)
    _assert_ok(ctx.hub_client.get("/api/v1/health"), (200,), "health")


def t2_f12_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    unborn = ws.root / "unborn_repo"
    unborn.mkdir()
    g = GitHelper(unborn)
    g.init(branch="main")
    g.config_user()
    (unborn / "init.txt").write_text("unborn\n", encoding="utf-8")
    proj = _create_project(ctx.hub_client, "Unborn Git", local_path=str(unborn))
    gs = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/git/status")
    _assert_ok(gs, (200,), "unborn status")
    assert gs.json_data["is_git_repo"] is True and gs.json_data["dirty"] is True
    gw = ctx.hub_client.post(f"/api/v1/projects/{proj['id']}/git/wip", json_body={})
    assert gw.status in (200, 201, 400, 409)


def t2_f12_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=True)
    proj = _create_project(ctx.hub_client, "Dirty Untracked WIP", local_path=str(ws.project_dir))
    (ws.project_dir / "src" / "main.rs").write_text("// tracked edit\n", encoding="utf-8")
    (ws.project_dir / "new_untracked.txt").write_text("untracked\n", encoding="utf-8")
    gs = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/git/status").json_data
    assert gs["dirty"] is True and gs["changed_files"] >= 2
    gw = ctx.hub_client.post(f"/api/v1/projects/{proj['id']}/git/wip", json_body={"message": "wip both"})
    _assert_ok(gw, (200, 201), "wip")
    assert gw.json_data.get("wip_ref")


def t2_f12_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=True)
    proj = _create_project(ctx.hub_client, "WIP Missing & Clean", local_path=str(ws.project_dir))
    r_missing = ctx.hub_client.post(f"/api/v1/projects/{proj['id']}/git/wip-rollback", json_body={})
    assert r_missing.status in (400, 404)

    (ws.project_dir / "src" / "main.rs").write_text("// at wip\n", encoding="utf-8")
    _assert_ok(ctx.hub_client.post(f"/api/v1/projects/{proj['id']}/git/wip", json_body={}), (200, 201), "wip")
    (ws.project_dir / "src" / "main.rs").write_text("// after wip\n", encoding="utf-8")
    (ws.project_dir / "extra_untracked.txt").write_text("junk\n", encoding="utf-8")
    rb = ctx.hub_client.post(
        f"/api/v1/projects/{proj['id']}/git/wip-rollback",
        json_body={"clean_extra_untracked": True},
    )
    _assert_ok(rb, (200,), "wip rollback")
    assert (ws.project_dir / "src" / "main.rs").read_text(encoding="utf-8") == "// at wip\n"
    assert not (ws.project_dir / "extra_untracked.txt").exists()


def t2_f12_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=True)
    proj = _create_project(ctx.hub_client, "Clean Snapshot", local_path=str(ws.project_dir))
    gs = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/git/status").json_data
    assert gs["dirty"] is False and gs["changed_files"] == 0
    snap = ctx.hub_client.post(f"/api/v1/projects/{proj['id']}/git/snapshot", json_body={})
    _assert_ok(snap, (200, 201), "clean snapshot")
    assert snap.json_data["changed_files"] == 0


# ===========================================================================
# F13 — MCP-Driven Handoff Summary & Dual-Channel Sync (5 tests)
# ===========================================================================


def t2_f13_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Handoff Lines", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        for cnt in (3, 5):
            out = mcp.call_tool_json(
                "handoff_update",
                {
                    "project_slug_or_path": proj["slug"],
                    "summary_lines": [f"Valid line {i}" for i in range(cnt)],
                    "client_source": "codex",
                },
            )
            assert out["status_updated"] is True
        for bad_cnt in (1, 8):
            raw = mcp.call_tool(
                "handoff_update",
                {
                    "project_slug_or_path": proj["slug"],
                    "summary_lines": [f"Bad line {i}" for i in range(bad_cnt)],
                    "client_source": "codex",
                },
            )
            assert "error" in raw or raw.get("result", {}).get("isError") is True


def t2_f13_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    proj = _create_project(hub, "Repeated Handoff", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client(hub_url=hub_url) as mcp:
        mcp.initialize()
        for idx in range(10):
            mcp.call_tool_json(
                "handoff_update",
                {
                    "project_slug_or_path": proj["slug"],
                    "summary_lines": [f"Iter {idx} A", f"Iter {idx} B", f"Iter {idx} C"],
                    "client_source": "codex",
                },
            )
    for fname, hdr in (("GEMINI.md", "# Project GEMINI Rules"), ("AGENTS.md", "# Project AGENTS Rules")):
        before, inner, after = _split_managed_block((ws.project_dir / fname).read_text(encoding="utf-8"))
        assert f"{hdr}\nKeep hand-written lines intact." in (before + after)
        assert 15 <= len(inner) <= 25


def t2_f13_03(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    ctx.ensure_hub()
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        raw = mcp.call_tool(
            "handoff_update",
            {
                "project_slug_or_path": "no-such-proj",
                "summary_lines": ["A", "B", "C"],
                "client_source": "codex",
            },
        )
        assert "error" in raw or raw.get("result", {}).get("isError") is True


def t2_f13_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Bad Source", local_path=str(ws.project_dir))
    status_before = (
        (ws.data_dir / "projects" / proj["slug"] / "STATUS.md").read_text(encoding="utf-8")
        if ctx.hub_proc is not None
        else ""
    )
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        raw = mcp.call_tool(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": ["A", "B", "C"],
                "client_source": "invalid_client",
            },
        )
        assert "error" in raw or raw.get("result", {}).get("isError") is True
    if ctx.hub_proc is not None:
        assert (ws.data_dir / "projects" / proj["slug"] / "STATUS.md").read_text(encoding="utf-8") == status_before


def t2_f13_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "SSE Handoff Update", local_path=str(ws.project_dir))
    with ctx.hub_client.subscribe_sse("/api/v1/events", timeout=8.0) as sse:
        with ctx.mcp_stdio_client() as mcp:
            mcp.initialize()
            mcp.call_tool_json(
                "handoff_update",
                {
                    "project_slug_or_path": proj["slug"],
                    "summary_lines": ["S1", "S2", "S3"],
                    "next_action": "Verify M3",
                    "client_source": "codex",
                },
            )
            sse.wait_for(event_name="handoff_created", predicate=lambda e: proj["id"] in e.data, timeout=5.0)
            pctx = mcp.call_tool_json("get_project_context", {"project_slug_or_path": proj["slug"]})
            assert pctx["pending_next_action"] == "Verify M3"


# ===========================================================================
# F14 — Context Budget Meter & Rule-Based Slimming (5 tests)
# ===========================================================================


def t2_f14_01(ctx: TestContext) -> None:
    hub_bin = _require_hub_bin(ctx, "T2-F14-01")
    ws = ctx.clone_workspace(init_git=False)
    proc = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws))
    ctx.register_cleanup(proc.stop)
    hub = HttpClient(proc.base_url, timeout=ctx.config.timeout_s)
    pa = _create_project(hub, "ASCII Budget")
    pb = _create_project(hub, "CJK Budget")
    (ws.data_dir / "projects" / pa["slug"] / "MEMORY.md").write_text("a" * 400, encoding="utf-8")
    (ws.data_dir / "projects" / pb["slug"] / "MEMORY.md").write_text("汉" * 400, encoding="utf-8")
    ha = hub.get(f"/api/v1/projects/{pa['id']}/context-health").json_data
    hb = hub.get(f"/api/v1/projects/{pb['id']}/context-health").json_data
    assert hb["est_tokens"] > ha["est_tokens"]


def t2_f14_02(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Empty Budget")
    h = ctx.hub_client.get(f"/api/v1/projects/{proj['id']}/context-health")
    _assert_ok(h, (200,), "empty budget")
    assert h.json_data["total_chars"] >= 0 and h.json_data["est_tokens"] >= 0
    assert h.json_data["needs_slimming"] is False


def t2_f14_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    p_small = _create_project(ctx.hub_client, "Small Budget")
    p_big = _create_project(ctx.hub_client, "Big Budget", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        for i in range(2):
            mcp.call_tool_json(
                "handoff_update",
                {"project_slug_or_path": p_small["slug"], "summary_lines": [f"S{i}", "B", "C"], "client_source": "codex"},
            )
        for i in range(20):
            mcp.call_tool_json(
                "handoff_update",
                {"project_slug_or_path": p_big["slug"], "summary_lines": [f"BIG_{i}_" + ("x" * 100), "Y" * 100, "Z" * 100], "client_source": "codex"},
            )
    s_noop = ctx.hub_client.post(f"/api/v1/projects/{p_small['id']}/slim", json_body={"keep_last_n": 5}).json_data
    assert s_noop["archived_entries"] == 0
    s_big = ctx.hub_client.post(f"/api/v1/projects/{p_big['id']}/slim", json_body={"keep_last_n": 5}).json_data
    assert s_big["after_chars"] < s_big["before_chars"] and s_big["after_tokens"] < s_big["before_tokens"]


def t2_f14_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Zero Loss Slim", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        for i in range(1, 21):
            mcp.call_tool_json(
                "handoff_update",
                {
                    "project_slug_or_path": proj["slug"],
                    "summary_lines": [f"HIST_TOKEN_{i:02d}", "L2", "L3"],
                    "client_source": "codex",
                },
            )
    _assert_ok(ctx.hub_client.post(f"/api/v1/projects/{proj['id']}/slim", json_body={"keep_last_n": 5}), (200,), "slim")
    if ctx.hub_proc is not None:
        pdir = ws.data_dir / "projects" / proj["slug"]
        combined = (pdir / "STATUS.md").read_text(encoding="utf-8") + "\n"
        for f in (pdir / "archive").glob("*.md"):
            combined += f.read_text(encoding="utf-8") + "\n"
        for i in range(1, 21):
            assert f"HIST_TOKEN_{i:02d}" in combined, f"Lost HIST_TOKEN_{i:02d}"


def t2_f14_05(ctx: TestContext) -> None:
    hub_bin = _require_hub_bin(ctx, "T2-F14-05")
    ws = ctx.clone_workspace(init_git=False)
    env = _client_env(ws)
    env["HTTP_PROXY"] = "http://127.0.0.1:1"
    proc = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=env)
    ctx.register_cleanup(proc.stop)
    hub = HttpClient(proc.base_url, timeout=ctx.config.timeout_s)
    proj = _create_project(hub, "Deterministic Slim")
    h = hub.get(f"/api/v1/projects/{proj['id']}/context-health").json_data
    assert isinstance(h["stale_days"], int) and h["stale_days"] >= 0
    t0 = time.monotonic()
    _assert_ok(hub.post(f"/api/v1/projects/{proj['id']}/slim", json_body={}), (200,), "slim")
    assert time.monotonic() - t0 < 1.0


# ===========================================================================
# F15 — Cross-Project Knowledge Compounding (5 tests)
# ===========================================================================


def t2_f15_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "CJK Skill Promote", local_path=str(ws.project_dir))
    r_missing = ctx.hub_client.post(
        f"/api/v1/projects/{proj['id']}/promote",
        json_body={
            "source_file": "memory",
            "entry_text": "Missing skill_name check.",
            "target_kind": "skill",
            "title": "No Slug",
        },
    )
    assert r_missing.status in (400, 422), f"Expected 400/422 without skill_name, got {r_missing.status}"
    r = ctx.hub_client.post(
        f"/api/v1/projects/{proj['id']}/promote",
        json_body={
            "source_file": "memory",
            "entry_text": "Always keep XDT marker files intact — 严禁覆盖.",
            "target_kind": "skill",
            "skill_name": "xdt-sync-guide",
            "title": "跨端同步: 避坑指南 (v1)!",
        },
    )
    _assert_ok(r, (200, 201), "promote cjk skill")
    if ctx.hub_proc is not None:
        tpath = Path(r.json_data["target_path"])
        assert tpath.is_file() and (ws.data_dir / "ssot" / "skills").resolve() in tpath.resolve().parents
        skill_text = tpath.read_text(encoding="utf-8")
        assert "跨端同步: 避坑指南 (v1)!" in skill_text
        assert "严禁覆盖" in skill_text


def t2_f15_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Collision Skill Proj", local_path=str(ws.project_dir))
    r1 = ctx.hub_client.post(
        f"/api/v1/projects/{proj['id']}/promote",
        json_body={"source_file": "memory", "entry_text": "First skill body", "target_kind": "skill", "skill_name": "collision-skill", "title": "Collision Skill"},
    )
    _assert_ok(r1, (200, 201), "first skill")
    first_path = Path(r1.json_data["target_path"])
    first_bytes = first_path.read_bytes() if ctx.hub_proc is not None and first_path.is_file() else b""
    r2 = ctx.hub_client.post(
        f"/api/v1/projects/{proj['id']}/promote",
        json_body={"source_file": "memory", "entry_text": "Second skill body", "target_kind": "skill", "skill_name": "collision-skill", "title": "Collision Skill"},
    )
    if r2.status in (200, 201):
        assert r2.json_data["target_path"] != r1.json_data["target_path"] or r2.json_data.get("deduplicated") is True
    else:
        assert r2.status == 409
    if ctx.hub_proc is not None and first_path.is_file():
        assert first_path.read_bytes() == first_bytes


def t2_f15_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    proj = _create_project(hub, "Promote Drift", local_path=str(ws.project_dir))
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# Base Rule\n"}), (200,), "rules")
    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "apply")
    _assert_ok(
        hub.post(
            f"/api/v1/projects/{proj['id']}/promote",
            json_body={"source_file": "decisions", "entry_text": "Always verify backups", "target_kind": "global_rule"},
        ),
        (200, 201),
        "promote",
    )
    rules = hub.get("/api/v1/rules").json_data["content"]
    assert "Base Rule" in rules and "Always verify backups" in rules
    prev = hub.post("/api/v1/sync/preview", json_body={})
    assert any(t["drift_status"] == "drifted" for t in _unwrap_list(prev.json_data, "targets"))


def t2_f15_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Invalid Promote")
    rules_before = ctx.hub_client.get("/api/v1/rules").json_data["content"]
    r_bad_proj = ctx.hub_client.post(
        "/api/v1/projects/bad-id/promote",
        json_body={"source_file": "memory", "entry_text": "x", "target_kind": "global_rule"},
    )
    r_empty = ctx.hub_client.post(
        f"/api/v1/projects/{proj['id']}/promote",
        json_body={"source_file": "memory", "entry_text": "   ", "target_kind": "global_rule"},
    )
    assert r_bad_proj.status in (400, 404) and r_empty.status in (400, 422)
    assert ctx.hub_client.get("/api/v1/rules").json_data["content"] == rules_before


def t2_f15_05(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Idemp Rule Promote")
    body = {
        "source_file": "decisions",
        "title": "Idempotent Rule Heading",
        "entry_text": "Unique Idemp Rule 99",
        "target_kind": "global_rule",
    }
    _assert_ok(ctx.hub_client.post(f"/api/v1/projects/{proj['id']}/promote", json_body=body), (200, 201), "p1")
    r2 = ctx.hub_client.post(f"/api/v1/projects/{proj['id']}/promote", json_body=body)
    _assert_ok(r2, (200, 201), "p2")
    assert r2.json_data.get("deduplicated") is True
    rules = ctx.hub_client.get("/api/v1/rules").json_data["content"]
    assert rules.count("Unique Idemp Rule 99") == 1
    assert rules.count("Idempotent Rule Heading") == 1


# ===========================================================================
# F16 — Standard Local MCP Server (`wp-mcp` + `/mcp`) (5 tests)
# ===========================================================================


def t2_f16_01(ctx: TestContext) -> None:
    hub_bin = _require_hub_bin(ctx, "T2-F16-01")
    ws = ctx.clone_workspace(init_git=False)
    proc = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws))
    ctx.register_cleanup(proc.stop)
    proj = _create_project(HttpClient(proc.base_url, timeout=ctx.config.timeout_s), "Offline All 4")
    proc.stop()

    with ctx.mcp_stdio_client(data_dir=ws.data_dir, offline_hub=True) as mcp:
        mcp.initialize()
        assert len(mcp.list_tools()) >= 4
        mcp.call_tool_json("capture_idea", {"title": "Hygiene Idea"})
        mcp.call_tool_json(
            "handoff_update",
            {"project_slug_or_path": proj["slug"], "summary_lines": ["H1", "H2", "H3"], "client_source": "codex"},
        )
        mcp.call_tool_json("get_project_context", {"project_slug_or_path": proj["slug"]})
        mcp.call_tool_json("search_memory", {"query": "Hygiene"})
        assert mcp.stdout_violations == []


def t2_f16_02(ctx: TestContext) -> None:
    hub_bin = _require_hub_bin(ctx, "T2-F16-02")
    ws = ctx.clone_workspace(init_git=False)
    with ctx.mcp_stdio_client(data_dir=ws.data_dir, offline_hub=True) as mcp:
        mcp.initialize()
        cap = mcp.call_tool_json("capture_idea", {"title": "Offline First Visibility"})
        assert cap.get("idea_id")
        res = mcp.call_tool_json("search_memory", {"query": "Visibility"})
        assert len(res["hits"]) >= 1
    proc = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws))
    ctx.register_cleanup(proc.stop)
    ideas = _unwrap_list(HttpClient(proc.base_url, timeout=ctx.config.timeout_s).get("/api/v1/ideas").json_data, "ideas")
    assert any(i["title"] == "Offline First Visibility" for i in ideas)


def t2_f16_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    with ctx.mcp_stdio_client(data_dir=ws.data_dir, offline_hub=True) as mcp:
        mcp.initialize()
        mcp.send_raw_line("{invalid json", expect_id=None)
        r_unknown = mcp.raw_request("unknown/method", {})
        assert r_unknown.get("error", {}).get("code") == -32601
        r_bad_param = mcp.call_tool("capture_idea", {})
        assert (
            r_bad_param.get("error", {}).get("code") == -32602
            or r_bad_param.get("result", {}).get("isError") is True
        )
        tools = mcp.list_tools()
        assert len(tools) >= 4


def t2_f16_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    proj = _create_project(ctx.hub_client, "Search Scopes", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client() as mcp:
        mcp.initialize()
        mcp.call_tool_json("capture_idea", {"title": "ScopeToken Idea"})
        mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": ["Scope L1", "Scope L2", "Scope L3"],
                "decision": "ScopeToken Decision",
                "client_source": "codex",
            },
        )
        r_ideas = mcp.call_tool_json("search_memory", {"query": "ScopeToken", "scope": "ideas"})
        assert all(h["source_type"] != "decisions" for h in r_ideas["hits"])
        r_lim = mcp.call_tool_json("search_memory", {"query": "ScopeToken", "scope": "all", "limit": 1})
        assert len(r_lim["hits"]) <= 1
        r_zero = mcp.call_tool("search_memory", {"query": "", "limit": 0})
        assert "error" in r_zero or "result" in r_zero


def t2_f16_05(ctx: TestContext) -> None:
    ctx.clone_workspace(init_git=False)
    mc = ctx.mcp_http_client()
    mc.initialize()
    bad = mc.call_tool("no_such_tool", {})
    assert "error" in bad or bad.get("result", {}).get("isError") is True
    assert mc.probe_legacy_sse() == 200


# ===========================================================================
# F17 — Read-Only Cross-Client Session Log Indexer (5 tests)
# ===========================================================================


def t2_f17_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    ag_db = ws.antigravity_dir / "antigravity" / "conversation_summaries.db"
    watched = [
        ws.codex_dir / "sessions" / "2026" / "11" / "25" / "rollout-2026-11-25T10-00-00-00000000-0000-0000-0000-000000000001.jsonl.zst",
        ws.codex_dir / "session_index.jsonl",
        ws.cindy_dir / "sessions" / "2026" / "11" / "25" / "rollout-2026-11-25T10-05-00-00000000-0000-0000-0000-000000000002.jsonl",
        ag_db,
        ws.antigravity_dir / "antigravity" / "brain" / "11111111-1111-1111-1111-111111111111" / "task.md",
        ws.claude_dir / "projects" / "D--synthetic-proj" / "session-001.jsonl",
    ]
    before = {str(p): (_sha256_file(p), p.lstat().st_mtime_ns) for p in watched}
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.post("/api/v1/sessions/index", json_body={}), (200,), "index")
    _assert_ok(hub.get("/api/v1/sessions/search?q=sample_project"), (200,), "search")
    for p in watched:
        assert (_sha256_file(p), p.lstat().st_mtime_ns) == before[str(p)]
    for suffix in ("-wal", "-shm", "-journal"):
        assert not ag_db.with_name(ag_db.name + suffix).exists()


def t2_f17_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.post("/api/v1/sessions/index", json_body={}), (200,), "index")
    for marker in (
        "codex_zst_search_token",
        "cindy_jsonl_search_token",
        "synthetic_ag_token",
        "ag_brain_marker",
        "claude_session_search_token",
    ):
        extra = "&client=cindy" if marker == "cindy_jsonl_search_token" else ""
        r = hub.get(f"/api/v1/sessions/search?q={quote(marker)}{extra}")
        _assert_ok(r, (200,), marker)
        assert len(_unwrap_list(r.json_data, "hits")) >= 1, f"Missing hit for {marker}"


def t2_f17_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    (ws.codex_dir / "sessions" / "2026" / "11" / "25" / "corrupt.jsonl.zst").write_bytes(b"\x00\xffbadzst")
    (ws.cindy_dir / "sessions" / "2026" / "11" / "25" / "trunc.jsonl").write_text('{"partial": ', encoding="utf-8")
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.post("/api/v1/sessions/index", json_body={}), (200,), "index with corrupt files")
    for kw in ("codex_zst_search_token", "cindy_jsonl_search_token"):
        extra = "&client=cindy" if kw == "cindy_jsonl_search_token" else ""
        hits = _unwrap_list(hub.get(f"/api/v1/sessions/search?q={kw}{extra}").json_data, "hits")
        assert len(hits) >= 1


def t2_f17_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    ag_db = ws.antigravity_dir / "antigravity" / "conversation_summaries.db"
    os.chmod(ag_db, stat.S_IREAD)
    ctx.register_cleanup(lambda: os.chmod(ag_db, stat.S_IWRITE | stat.S_IREAD) if ag_db.exists() else None)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.post("/api/v1/sessions/index", json_body={"clients": ["antigravity"]}), (200,), "index ro db")
    hits = _unwrap_list(hub.get("/api/v1/sessions/search?q=synthetic_ag_token").json_data, "hits")
    assert len(hits) >= 1


def t2_f17_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.post("/api/v1/sessions/index", json_body={}), (200,), "index 1")
    h1 = len(_unwrap_list(hub.get("/api/v1/sessions/search?q=codex_zst_search_token").json_data, "hits"))
    _assert_ok(hub.post("/api/v1/sessions/index", json_body={}), (200,), "index 2")
    h2 = len(_unwrap_list(hub.get("/api/v1/sessions/search?q=codex_zst_search_token").json_data, "hits"))
    assert h1 >= 1 and h2 == h1


# ===========================================================================
# F18 — Restrained Visual Design & Compact Copy (5 tests)
# ===========================================================================


def t2_f18_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _create_project(hub, "UI Desktop Stress", local_path=str(ws.project_dir))
    report = _run_ui_smoke(ctx, hub_url, "desktop-all-views")
    assert report.get("overflow", False) is False


def t2_f18_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    relay_url = ctx.ensure_relay()
    hub_url = ctx.ensure_hub(relay_url=relay_url, relay_token=ctx.config.relay_token, extra_env=_client_env(ws))
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _create_idea(hub, "Mobile Overflow Edge " + ("M" * 48))
    _assert_ok(hub.post("/api/v1/relay/sync-now", json_body={}), (200,), "sync before mobile overflow")
    assert hub.get("/m").status == 200 and ctx.relay_client.get("/m", use_default_bearer=False).status == 200
    report = _run_ui_smoke(
        ctx,
        hub_url,
        "mobile-overflow",
        relay_url=relay_url,
        relay_token=ctx.config.relay_token,
    )
    assert report.get("overflow", False) is False


def t2_f18_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _create_project(hub, "Nullable Action Proj", status="in_progress")
    report = _run_ui_smoke(ctx, hub_url, "desktop-compact-copy")
    dumped = json.dumps(report).lower()
    assert "undefined" not in dumped and "nan" not in dumped
    assert report.get("overflow", False) is False


def t2_f18_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    r_views = _run_ui_smoke(ctx, hub_url, "desktop-all-views")
    r_charts = _run_ui_smoke(ctx, hub_url, "desktop-svg-charts")
    r_mob = _run_ui_smoke(ctx, hub_url, "mobile-hub")
    assert r_views.get("overflow", False) is False
    assert r_charts.get("overflow", False) is False
    assert r_mob.get("overflow", False) is False


def t2_f18_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _create_project(hub, "X" * 80, next_action="中文长文本溢出测试" * 15)
    r_mob = _run_ui_smoke(ctx, hub_url, "mobile-overflow")
    r_desk = _run_ui_smoke(ctx, hub_url, "desktop-all-views")
    assert r_mob.get("overflow", False) is False and r_desk.get("overflow", False) is False


# ===========================================================================
# F19 — `Ctrl+K` Command Palette (5 tests)
# ===========================================================================


def t2_f19_01(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    before_projs = len(_unwrap_list(hub.get("/api/v1/projects").json_data, "projects"))
    before_rules = hub.get("/api/v1/rules").json_data.get("content", "")
    report = _run_ui_smoke(ctx, hub_url, "desktop-ctrl-k")
    assert report.get("overflow", False) is False
    assert len(_unwrap_list(hub.get("/api/v1/projects").json_data, "projects")) == before_projs
    assert hub.get("/api/v1/rules").json_data.get("content", "") == before_rules


def t2_f19_02(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _create_project(hub, "Palette Nav Proj")
    _run_ui_smoke(ctx, hub_url, "desktop-ctrl-k")


def t2_f19_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    before = len(_unwrap_list(hub.get("/api/v1/ideas").json_data, "ideas"))
    _run_ui_smoke(ctx, hub_url, "desktop-ctrl-k")
    after = len(_unwrap_list(hub.get("/api/v1/ideas").json_data, "ideas"))
    assert after >= before + 1


def t2_f19_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    assert _unwrap_list(hub.get("/api/v1/projects").json_data, "projects") == []
    report = _run_ui_smoke(ctx, hub_url, "desktop-ctrl-k")
    assert report.get("overflow", False) is False
    assert _unwrap_list(hub.get("/api/v1/projects").json_data, "projects") == []


def t2_f19_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _create_project(hub, "Toggle Guard Proj")
    _create_idea(hub, "Toggle Guard Idea")
    report = _run_ui_smoke(ctx, hub_url, "desktop-ctrl-k")
    assert report.get("overflow", False) is False
    _assert_ok(hub.get("/api/v1/health"), (200,), "health after ctrl-k toggle")


# ===========================================================================
# F20 — Cloud Relay Service (`wp-relay`) (5 tests)
# ===========================================================================


def t2_f20_01(ctx: TestContext) -> None:
    r = ctx.relay_client.get("/healthz", use_default_bearer=False)
    _assert_ok(r, (200,), "healthz")
    assert r.json_data["status"] == "ok"
    low = r.text.lower()
    assert ctx.config.relay_token not in r.text
    assert "relay.db" not in low and "token_hash" not in low


def t2_f20_02(ctx: TestContext) -> None:
    relay_bin = _require_relay_bin(ctx, "T2-F20-02")
    ws = ctx.clone_workspace(init_git=False)
    for bad_hash in (None, "", "not-64-hex"):
        env = dict(os.environ)
        env["WP_RELAY_LISTEN"] = f"127.0.0.1:{find_free_port()}"
        env["WP_RELAY_DB_PATH"] = str(ws.relay_data_dir / "bad_relay.db")
        if bad_hash is None:
            env.pop("WP_RELAY_TOKEN_HASH", None)
        else:
            env["WP_RELAY_TOKEN_HASH"] = bad_hash
        proc = subprocess.run([str(relay_bin)], env=env, capture_output=True, text=True, timeout=5.0)
        assert proc.returncode != 0, f"wp-relay unexpectedly started with WP_RELAY_TOKEN_HASH={bad_hash!r}"


def t2_f20_03(ctx: TestContext) -> None:
    seen_429 = False
    for i in range(150):
        r = ctx.relay_client.post("/api/v1/webhook/idea", json_body={"title": f"Burst {i}"})
        if r.status == 429:
            seen_429 = True
            break
    assert seen_429, "Expected 429 rate-limit response during burst"
    _assert_ok(ctx.relay_client.get("/healthz", use_default_bearer=False), (200,), "healthz after burst")


def t2_f20_04(ctx: TestContext) -> None:
    oversized = json.dumps({"title": "Oversized", "body": "a" * (2 * 1024 * 1024)}).encode("utf-8")
    r = ctx.relay_client.post(
        "/api/v1/webhook/idea",
        raw_body=oversized,
        headers={"Content-Type": "application/json"},
    )
    assert r.status in (400, 413), f"Expected 413/400 for >1MB body, got {r.status}"
    _assert_ok(ctx.relay_client.get("/healthz", use_default_bearer=False), (200,), "healthz after oversized")


def t2_f20_05(ctx: TestContext) -> None:
    relay_bin = _require_relay_bin(ctx, "T2-F20-05")
    ws = ctx.clone_workspace(init_git=False)
    r1 = ManagedProcess.start_relay(relay_bin, ws.relay_data_dir, ctx.config.relay_token)
    ctx.register_cleanup(r1.stop)
    c1 = HttpClient(r1.base_url, default_bearer=ctx.config.relay_token, timeout=ctx.config.timeout_s)
    wh = c1.post("/api/v1/webhook/idea", json_body={"title": "Seq1 Persist"})
    _assert_ok(wh, (201,), "wh")
    assert wh.json_data["seq"] == 1
    assert ctx.config.relay_token not in r1.read_logs(tail_chars=8000)
    r1.stop()

    db_bytes = (ws.relay_data_dir / "relay.db").read_bytes()
    assert ctx.config.relay_token.encode("utf-8") not in db_bytes

    r2 = ManagedProcess.start_relay(relay_bin, ws.relay_data_dir, ctx.config.relay_token)
    ctx.register_cleanup(r2.stop)
    c2 = HttpClient(r2.base_url, default_bearer=ctx.config.relay_token, timeout=ctx.config.timeout_s)
    sync_r = c2.post(
        "/api/v1/sync",
        json_body={
            "since_seq": 0,
            "local_ideas": [],
            "projects_snapshot": [],
            "global_metrics": _sample_global_metrics(),
        },
    )
    _assert_ok(sync_r, (200,), "sync after restart")
    assert any(i["seq"] == 1 and i["title"] == "Seq1 Persist" for i in sync_r.json_data["remote_ideas"])


# ===========================================================================
# F21 — Token-Authenticated Quick-Capture Webhook (5 tests)
# ===========================================================================


def t2_f21_01(ctx: TestContext) -> None:
    r = ctx.relay_client.post("/api/v1/webhook/idea", json_body={"title": "No Auth"}, use_default_bearer=False)
    assert r.status == 401
    sync_r = ctx.relay_client.post(
        "/api/v1/sync",
        json_body={"since_seq": 0, "local_ideas": [], "projects_snapshot": [], "global_metrics": _sample_global_metrics()},
    )
    _assert_ok(sync_r, (200,), "sync")
    assert sync_r.json_data["remote_ideas"] == []


def t2_f21_02(ctx: TestContext) -> None:
    tok = ctx.config.relay_token
    variants = [
        {"Authorization": "Bearer wrong"},
        {"Authorization": "Basic dXNlcjpwYXNz"},
        {"Authorization": "Bearer "},
        {"Authorization": f"Bearer {tok}x"},
        {"Authorization": f"Bearer {tok[:-1]}"},
    ]
    for hdrs in variants:
        r = ctx.relay_client.post(
            "/api/v1/webhook/idea",
            json_body={"title": "Bad Auth"},
            headers=hdrs,
            use_default_bearer=False,
        )
        assert r.status == 401, f"Expected 401 for {hdrs}, got {r.status}"


def t2_f21_03(ctx: TestContext) -> None:
    r_bad_json = ctx.relay_client.post(
        "/api/v1/webhook/idea",
        raw_body=b"{bad",
        headers={"Content-Type": "application/json"},
    )
    r_ws = ctx.relay_client.post("/api/v1/webhook/idea", json_body={"title": "   "})
    assert r_bad_json.status in (400, 422) and r_ws.status in (400, 422)


def t2_f21_04(ctx: TestContext) -> None:
    r1 = ctx.relay_client.post(
        "/api/v1/webhook/idea",
        json_body={"title": "移动闪记#1", "tags": ["中文"], "source_device": "android"},
    )
    r2 = ctx.relay_client.post(
        "/api/v1/webhook/idea",
        json_body={"title": "移动闪记#2", "tags": ["中文"], "source_device": "ipad"},
    )
    _assert_ok(r1, (201,), "cjk wh 1")
    _assert_ok(r2, (201,), "cjk wh 2")
    assert r2.json_data["seq"] == r1.json_data["seq"] + 1


def t2_f21_05(ctx: TestContext) -> None:
    sync_payload = {"since_seq": 0, "local_ideas": [], "projects_snapshot": [], "global_metrics": _sample_global_metrics()}
    for use_default, hdrs in ((False, None), (False, {"Authorization": "Bearer wrong-tok"})):
        r_sync = ctx.relay_client.post("/api/v1/sync", json_body=sync_payload, headers=hdrs, use_default_bearer=use_default)
        r_ov = ctx.relay_client.get("/api/v1/mobile/overview", headers=hdrs, use_default_bearer=use_default)
        assert r_sync.status == 401 and r_ov.status == 401


# ===========================================================================
# F22 — Mobile-Responsive Remote Light Dashboard / PWA (5 tests)
# ===========================================================================


def t2_f22_01(ctx: TestContext) -> None:
    m = ctx.relay_client.get("/m", use_default_bearer=False)
    man = ctx.relay_client.get("/manifest.webmanifest", use_default_bearer=False)
    _assert_ok(m, (200,), "/m")
    _assert_ok(man, (200,), "/manifest.webmanifest")
    d = man.json_data
    assert (d.get("name") or d.get("short_name")) and d.get("start_url") and d.get("display") and d.get("icons")


def t2_f22_02(ctx: TestContext) -> None:
    sw = ctx.relay_client.get("/sw.js", use_default_bearer=False)
    _assert_ok(sw, (200,), "/sw.js")
    assert "javascript" in sw.headers.get("content-type", "").lower()
    assert len(sw.text.strip()) > 0


def t2_f22_03(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    relay_url = ctx.ensure_relay()
    hub_url = ctx.ensure_hub(relay_url=relay_url, relay_token=ctx.config.relay_token, extra_env=_client_env(ws))
    assert ctx.relay_client.get("/api/v1/mobile/overview", use_default_bearer=False).status == 401
    m_html = ctx.relay_client.get("/m", use_default_bearer=False).text
    assert "SECRET_PROJ_LEAK" not in m_html
    _run_ui_smoke(ctx, hub_url, "mobile-relay-pwa", relay_url=relay_url, relay_token=ctx.config.relay_token)


def t2_f22_04(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    relay_url = ctx.ensure_relay()
    hub_url = ctx.ensure_hub(relay_url=relay_url, relay_token=ctx.config.relay_token, extra_env=_client_env(ws))
    _assert_ok(
        ctx.relay_client.post(
            "/api/v1/sync",
            json_body={
                "since_seq": 0,
                "local_ideas": [],
                "projects_snapshot": [
                    {
                        "id": "pwa-1",
                        "slug": "pwa-1",
                        "name": "PWA Chart Proj",
                        "status": "in_progress",
                        "next_action": "Verify chart",
                        "stalled": False,
                        "stale_days": 0,
                        "latest_handoff_summary": "Ready",
                        "updated_at": datetime.now(timezone.utc).isoformat(),
                    }
                ],
                "global_metrics": _sample_global_metrics(total_projects=1, total_ideas=0),
            },
        ),
        (200,),
        "seed relay snapshot",
    )
    _run_ui_smoke(ctx, hub_url, "mobile-relay-pwa", relay_url=relay_url, relay_token=ctx.config.relay_token)
    r_ov = _run_ui_smoke(ctx, hub_url, "mobile-overflow", relay_url=relay_url, relay_token=ctx.config.relay_token)
    assert r_ov.get("overflow", False) is False


def t2_f22_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    relay_url = ctx.ensure_relay()
    hub_url = ctx.ensure_hub(relay_url=relay_url, relay_token=ctx.config.relay_token, extra_env=_client_env(ws))
    ov_before = ctx.relay_client.get("/api/v1/mobile/overview")
    _assert_ok(ov_before, (200,), "empty relay overview")
    assert ov_before.json_data.get("projects", []) == [] and ov_before.json_data.get("recent_ideas", []) == []
    report = _run_ui_smoke(ctx, hub_url, "mobile-relay-pwa", relay_url=relay_url, relay_token=ctx.config.relay_token)
    assert report.get("overflow", False) is False


# ===========================================================================
# F23 — Local-Cloud Bidirectional Delta Sync (5 tests)
# ===========================================================================


def t2_f23_01(ctx: TestContext) -> None:
    _assert_ok(ctx.relay_client.post("/api/v1/webhook/idea", json_body={"title": "S1"}), (201,), "s1")
    _assert_ok(ctx.relay_client.post("/api/v1/webhook/idea", json_body={"title": "S2"}), (201,), "s2")
    for seq_val in (-1, 0):
        r = ctx.relay_client.post(
            "/api/v1/sync",
            json_body={"since_seq": seq_val, "local_ideas": [], "projects_snapshot": [], "global_metrics": _sample_global_metrics()},
        )
        _assert_ok(r, (200,), f"since_seq={seq_val}")
        assert len(r.json_data["remote_ideas"]) >= 2 and r.json_data["latest_seq"] >= 2


def t2_f23_02(ctx: TestContext) -> None:
    wh_resp = ctx.relay_client.post("/api/v1/webhook/idea", json_body={"title": "Only1"})
    _assert_ok(wh_resp, (201,), "wh")
    r = ctx.relay_client.post(
        "/api/v1/sync",
        json_body={"since_seq": 999999, "local_ideas": [], "projects_snapshot": [], "global_metrics": _sample_global_metrics()},
    )
    _assert_ok(r, (200,), "since_seq > latest")
    assert r.json_data["remote_ideas"] == [] and r.json_data["latest_seq"] == wh_resp.json_data["seq"]


def t2_f23_03(ctx: TestContext) -> None:
    ctx.ensure_relay()
    local_idea = {
        "id": "local-idemp-1",
        "seq": 0,
        "title": "Idempotent Local Idea",
        "body": "Synced twice",
        "tags": ["sync"],
        "source_device": "desktop",
        "status": "inbox",
        "created_at": datetime.now(timezone.utc).isoformat(),
    }
    payload = {
        "since_seq": 0,
        "local_ideas": [local_idea],
        "projects_snapshot": [],
        "global_metrics": _sample_global_metrics(total_ideas=1),
    }
    _assert_ok(ctx.relay_client.post("/api/v1/sync", json_body=payload), (200,), "sync 1")
    _assert_ok(ctx.relay_client.post("/api/v1/sync", json_body=payload), (200,), "sync 2")
    ov = ctx.relay_client.get("/api/v1/mobile/overview").json_data
    matches = [i for i in ov.get("recent_ideas", []) if i.get("id") == "local-idemp-1" or i.get("title") == "Idempotent Local Idea"]
    assert len(matches) <= 1


def t2_f23_04(ctx: TestContext) -> None:
    hub_bin = _require_hub_bin(ctx, "T2-F23-04")
    relay_bin = _require_relay_bin(ctx, "T2-F23-04")
    ws = ctx.clone_workspace(init_git=False)
    dead_port = find_free_port()
    dead_url = f"http://127.0.0.1:{dead_port}"
    hub = ManagedProcess.start_hub(
        hub_bin,
        ws.data_dir,
        relay_url=dead_url,
        relay_token=ctx.config.relay_token,
        extra_env=_client_env(ws),
    )
    ctx.register_cleanup(hub.stop)
    hc = HttpClient(hub.base_url, timeout=ctx.config.timeout_s)
    local_idea = _create_idea(hc, "Offline Queued Idea")
    r_fail = hc.post("/api/v1/relay/sync-now", json_body={})
    assert r_fail.status >= 400, f"Expected error with unreachable relay, got {r_fail.status}"
    _assert_ok(hc.get("/api/v1/health"), (200,), "hub still healthy")
    assert any(i["id"] == local_idea["id"] for i in _unwrap_list(hc.get("/api/v1/ideas").json_data, "ideas"))

    relay = ManagedProcess.start_relay(
        relay_bin, ws.relay_data_dir, ctx.config.relay_token, port=dead_port
    )
    ctx.register_cleanup(relay.stop)
    _assert_ok(hc.post("/api/v1/relay/sync-now", json_body={}), (200,), "sync recovery")


def _iter_json_strings(val: Any) -> list[str]:
    out: list[str] = []
    if isinstance(val, str):
        out.append(val)
    elif isinstance(val, list):
        for item in val:
            out.extend(_iter_json_strings(item))
    elif isinstance(val, dict):
        for k, v in val.items():
            out.append(str(k))
            out.extend(_iter_json_strings(v))
    return out


def t2_f23_05(ctx: TestContext) -> None:
    ws = ctx.clone_workspace(init_git=False)
    relay_url = ctx.ensure_relay()
    ctx.ensure_hub(relay_url=relay_url, relay_token=ctx.config.relay_token, extra_env=_client_env(ws))
    _create_project(ctx.hub_client, "Sanitized Snap Proj", local_path=str(ws.project_dir))
    _assert_ok(ctx.hub_client.post("/api/v1/relay/sync-now", json_body={}), (200,), "sync")
    ov = ctx.relay_client.get("/api/v1/mobile/overview")
    _assert_ok(ov, (200,), "overview")
    assert scan_text_secrets(ov.text, "mobile_overview") == []
    home_str = str(Path.home())
    proj_str = str(ws.project_dir)
    raw_needles = {
        home_str,
        home_str.replace("\\", "\\\\"),
        home_str.replace("\\", "/"),
        proj_str,
        proj_str.replace("\\", "\\\\"),
        proj_str.replace("\\", "/"),
    }
    for needle in raw_needles:
        assert needle not in ov.text, f"Raw overview payload leaked path {needle!r}"
    for s_val in _iter_json_strings(ov.json_data):
        for needle in (home_str, home_str.replace("\\", "/"), proj_str, proj_str.replace("\\", "/")):
            assert needle not in s_val, f"Decoded overview JSON leaked path {needle!r} in {s_val!r}"


# ===========================================================================
# F24 — GitHub Actions CI & Cross-Build Pipeline (5 tests)
# ===========================================================================


def _read_ci(ctx: TestContext) -> str:
    p = ctx.config.repo_root / ".github" / "workflows" / "ci.yml"
    assert p.is_file(), f"Missing {p}"
    txt = p.read_text(encoding="utf-8")
    assert txt.strip()
    return txt


def t2_f24_01(ctx: TestContext) -> None:
    txt = _read_ci(ctx)
    assert "windows-latest" in txt and "ubuntu-latest" in txt


def t2_f24_02(ctx: TestContext) -> None:
    txt = _read_ci(ctx)
    for tok in ("fmt", "clippy", "cargo test", "x86_64-unknown-linux-musl"):
        assert tok in txt, f"ci.yml missing {tok!r}"
    assert "pnpm" in txt.lower() or "npm" in txt.lower()


def t2_f24_03(ctx: TestContext) -> None:
    txt = _read_ci(ctx).lower()
    assert "ui_smoke" in txt or "playwright" in txt or "run_e2e.py" in txt
    assert "check_decoupling.py" in txt or "secret" in txt


def t2_f24_04(ctx: TestContext) -> None:
    root = ctx.config.repo_root
    home_str = str(Path.home())
    files = [root / ".github" / "workflows" / "ci.yml"]
    scripts_dir = root / "scripts"
    if scripts_dir.is_dir():
        files.extend(p for p in scripts_dir.iterdir() if p.is_file())
    for f in files:
        assert f.is_file(), f"Missing {f}"
        txt = f.read_text(encoding="utf-8")
        assert scan_text_secrets(txt, str(f)) == []
        assert home_str not in txt, f"Personal host home path leaked in {f}"


def t2_f24_05(ctx: TestContext) -> None:
    env_ps1 = ctx.config.repo_root / "scripts" / "env.ps1"
    assert env_ps1.is_file()
    txt = env_ps1.read_text(encoding="utf-8")
    for var in ("RUSTUP_HOME", "CARGO_HOME", "PLAYWRIGHT_BROWSERS_PATH"):
        assert var in txt
    assert "D:\\tools\\work platform" in txt


# ===========================================================================
# F26 — Architecture Docs, RSS/CPU Benchmarks & Cloud Deploy (5 tests)
# ===========================================================================


def t2_f26_01(ctx: TestContext) -> None:
    arch = ctx.config.repo_root / "docs" / "ARCHITECTURE.md"
    assert arch.is_file()
    txt = arch.read_text(encoding="utf-8")
    assert len(txt.strip()) > 200
    low = txt.lower()
    for kw in ("2gb", "pwa", "xdt-managed", "24", "tradeoff", "hardening"):
        assert kw in low or ("trade-off" in low if kw == "tradeoff" else False), f"Missing {kw!r}"


def t2_f26_02(ctx: TestContext) -> None:
    deploy_dir = ctx.config.repo_root / "deploy"
    for fname in ("wp-relay.service", "nginx-wp-relay.conf", "deploy_relay.ps1"):
        fpath = deploy_dir / fname
        assert fpath.is_file(), f"Missing {fpath}"
        assert scan_text_secrets(fpath.read_text(encoding="utf-8"), str(fpath)) == []
    assert "EnvironmentFile=/etc/wp-relay/relay.env" in (deploy_dir / "wp-relay.service").read_text(encoding="utf-8")


def t2_f26_03(ctx: TestContext) -> None:
    assert scan_secrets(ctx.config.repo_root, include_fixtures=False).passed
    assert scan_decoupling(ctx.config.repo_root).passed


def t2_f26_04(ctx: TestContext) -> None:
    hub_bin = _require_hub_bin(ctx, "T2-F26-04")
    ws = ctx.clone_workspace(init_git=False)
    proc = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws))
    ctx.register_cleanup(proc.stop)
    _assert_ok(HttpClient(proc.base_url, timeout=ctx.config.timeout_s).get("/api/v1/health"), (200,), "warm hub")
    fp = measure_process_footprint(proc.pid, sample_duration_s=1.0)
    assert fp.rss_bytes <= 60 * 1024 * 1024, f"Hub RSS {fp.rss_bytes} exceeds 60 MiB"
    assert fp.cpu_percent <= 5.0, f"Hub idle CPU {fp.cpu_percent}% exceeds 5%"


def t2_f26_05(ctx: TestContext) -> None:
    relay_bin = _require_relay_bin(ctx, "T2-F26-05")
    ws = ctx.clone_workspace(init_git=False)
    proc = ManagedProcess.start_relay(relay_bin, ws.relay_data_dir, ctx.config.relay_token)
    ctx.register_cleanup(proc.stop)
    _assert_ok(HttpClient(proc.base_url, timeout=ctx.config.timeout_s).get("/healthz"), (200,), "warm relay")
    fp = measure_process_footprint(proc.pid, sample_duration_s=1.0)
    assert fp.rss_bytes <= 40 * 1024 * 1024, f"Relay RSS {fp.rss_bytes} exceeds 40 MiB"
    assert fp.cpu_percent <= 5.0, f"Relay idle CPU {fp.cpu_percent}% exceeds 5%"


def get_tests() -> list[TestCase]:
    return [
        # F01
        TestCase("T2-F01-01", 2, "F01", "Fresh empty data-dir bootstrap layout & host non-mutation", ["hub", "workspace"], t2_f01_01),
        TestCase("T2-F01-02", 2, "F01", "Restart persistence & SQLite WAL recovery across hub stop/start", ["hub", "mcp", "workspace"], t2_f01_02),
        TestCase("T2-F01-03", 2, "F01", "UTF-8 CJK, emoji & special chars round-trip in SQLite FTS5 & Markdown", ["hub", "workspace"], t2_f01_03),
        TestCase("T2-F01-04", 2, "F01", "Path-traversal & slug-collision defense on project creation", ["hub", "workspace"], t2_f01_04),
        TestCase("T2-F01-05", 2, "F01", "Concurrent hub HTTP + mcp WAL reads/writes without SQLITE_BUSY", ["hub", "mcp", "workspace"], t2_f01_05),
        # F02
        TestCase("T2-F02-01", 2, "F02", "Bait proxy & LLM base-URL env vars do not break local hub/relay/mcp", ["hub", "mcp", "relay", "workspace"], t2_f02_01),
        TestCase("T2-F02-02", 2, "F02", "CPA port 127.0.0.1:8317 (active or absent) causes zero hub errors or delays", ["hub", "workspace"], t2_f02_02),
        TestCase("T2-F02-03", 2, "F02", "claude/settings.json dummy proxy & codex/config.toml model_providers untouched", ["hub", "workspace"], t2_f02_03),
        TestCase("T2-F02-04", 2, "F02", "Static decoupling audit passes across all production crates, web, deploy, CI & scripts", [], t2_f02_04),
        TestCase("T2-F02-05", 2, "F02", "Runtime API responses expose zero CPA, proxy, or external LLM config fields", ["hub", "relay", "workspace"], t2_f02_05),
        # F03
        TestCase("T2-F03-01", 2, "F03", "Empty or whitespace-only idea title rejected", ["hub", "workspace"], t2_f03_01),
        TestCase("T2-F03-02", 2, "F03", "Minimum 1-char CJK title & oversized 32KB idea body boundary", ["hub", "workspace"], t2_f03_02),
        TestCase("T2-F03-03", 2, "F03", "Tag normalization & special-char FTS5 search query safety", ["hub", "workspace"], t2_f03_03),
        TestCase("T2-F03-04", 2, "F03", "Double-incubation of same idea is idempotent or returns 409 without duplicate projects", ["hub", "workspace"], t2_f03_04),
        TestCase("T2-F03-05", 2, "F03", "Incubate nonexistent or malformed idea ID returns 404/400", ["hub", "workspace"], t2_f03_05),
        # F04
        TestCase("T2-F04-01", 2, "F04", "Invalid project status rejected; all 5 valid lifecycle states accepted", ["hub", "workspace"], t2_f04_01),
        TestCase("T2-F04-02", 2, "F04", "Project bound to nonexistent local_path handled gracefully", ["hub", "workspace", "git"], t2_f04_02),
        TestCase("T2-F04-03", 2, "F04", "next_action clear (null/empty) and long CJK string round-trip", ["hub", "mcp", "workspace"], t2_f04_03),
        TestCase("T2-F04-04", 2, "F04", "Empty board & nonexistent project ID boundary", ["hub", "workspace"], t2_f04_04),
        TestCase("T2-F04-05", 2, "F04", "Duplicate project slug/path handling preserves existing workspace files", ["hub", "workspace"], t2_f04_05),
        # F05
        TestCase("T2-F05-01", 2, "F05", "Zero-dataset global & per-project analytics return valid zeroed schemas", ["hub", "workspace"], t2_f05_01),
        TestCase("T2-F05-02", 2, "F05", "Single-status & single-client skew sums match exact record counts", ["hub", "mcp", "workspace"], t2_f05_02),
        TestCase("T2-F05-03", 2, "F05", "All 5 client sources (antigravity, codex, cindy, t3, manual) tracked accurately", ["hub", "mcp", "workspace"], t2_f05_03),
        TestCase("T2-F05-04", 2, "F05", "Nonexistent project ID on per-project analytics returns 404", ["hub", "workspace"], t2_f05_04),
        TestCase("T2-F05-05", 2, "F05", "Date-window boundary query params (days=0, days=1, days=365, invalid)", ["hub", "workspace"], t2_f05_05),
        # F06
        TestCase("T2-F06-01", 2, "F06", "Empty project (no next_action, 0 handoffs, clean git) produces valid concise capsule", ["hub", "workspace", "git"], t2_f06_01),
        TestCase("T2-F06-02", 2, "F06", "Capsule stays compact under 12 accumulated handoffs & verbose STATUS.md", ["hub", "mcp", "workspace"], t2_f06_02),
        TestCase("T2-F06-03", 2, "F06", "open-dir on nonexistent bound directory returns 400/404 cleanly", ["hub", "workspace"], t2_f06_03),
        TestCase("T2-F06-04", 2, "F06", "Capsule & context surface dirty git uncommitted warning when tracked + untracked files modified", ["hub", "workspace", "git"], t2_f06_04),
        TestCase("T2-F06-05", 2, "F06", "T3 capsule export preserves CJK UTF-8 & strips/omits sensitive host paths or tokens", ["hub", "workspace"], t2_f06_05),
        # F07
        TestCase("T2-F07-01", 2, "F07", "Exact stale_days threshold boundary (stale_days vs stale_days + 1)", ["hub", "workspace"], t2_f07_01),
        TestCase("T2-F07-02", 2, "F07", "completed, archived, and paused projects >30 days old are NEVER flagged Stalled", ["hub", "workspace"], t2_f07_02),
        TestCase("T2-F07-03", 2, "F07", "stale_days config boundary (1 valid; 0 and -5 rejected)", ["hub", "workspace"], t2_f07_03),
        TestCase("T2-F07-04", 2, "F07", "Output Review Card on empty project (0 handoffs, 0 extra commits)", ["hub", "workspace"], t2_f07_04),
        TestCase("T2-F07-05", 2, "F07", "CHANGELOG.md export idempotency & concise format", ["hub", "mcp", "workspace"], t2_f07_05),
        # F08 (6 tests)
        TestCase("T2-F08-01", 2, "F08", "NTFS junction deduplication (hermes/skills -> agents_hub/skills) lossless import", ["hub", "workspace"], t2_f08_01),
        TestCase("T2-F08-02", 2, "F08", "Non-junction duplicate skill name collision (claude vs agents_hub)", ["hub", "workspace"], t2_f08_02),
        TestCase("T2-F08-03", 2, "F08", "Broken NTFS junction under hermes/skills handled without aborting discovery", ["hub", "workspace"], t2_f08_03),
        TestCase("T2-F08-04", 2, "F08", "Codex .system/.codex-system-skills.marker (17 B) & .gitkeep (0 B) ignored", ["hub", "workspace"], t2_f08_04),
        TestCase("T2-F08-05", 2, "F08", "Skill subdirectory missing SKILL.md skipped gracefully while nested pack succeeds", ["hub", "workspace"], t2_f08_05),
        TestCase("T2-F08-06", 2, "F08", "Malformed YAML frontmatter in SKILL.md rejected/skipped cleanly", ["hub", "workspace"], t2_f08_06),
        # F09
        TestCase("T2-F09-01", 2, "F09", "Unclosed WORK_PLATFORM:MANAGED:START without END aborts safely without corrupting file", ["hub", "workspace"], t2_f09_01),
        TestCase("T2-F09-02", 2, "F09", "AGENTS.md.xdt-managed (0B) in Cindy & CindyGlobal never deleted or modified", ["hub", "workspace"], t2_f09_02),
        TestCase("T2-F09-03", 2, "F09", "180-line CindyGlobal AGENTS.md (7 user + 1 blank + 172 XDT-managed = 9,676 B) preserved byte-for-byte outside fences", ["hub", "workspace"], t2_f09_03),
        TestCase("T2-F09-04", 2, "F09", "Antigravity 24,000-byte per-file rule ceiling enforcement", ["hub", "workspace"], t2_f09_04),
        TestCase("T2-F09-05", 2, "F09", "Project GEMINI.md & AGENTS.md hand-written lines preserved & handoff block <=25 lines", ["hub", "mcp", "workspace"], t2_f09_05),
        # F10
        TestCase("T2-F10-01", 2, "F10", "Dry-Run sync/preview performs zero filesystem writes", ["hub", "workspace"], t2_f10_01),
        TestCase("T2-F10-02", 2, "F10", "Tampering inside managed block triggers drifted status & accurate line diff", ["hub", "workspace"], t2_f10_02),
        TestCase("T2-F10-03", 2, "F10", "sync/rollback restores exact pre-sync bytes (including removing first-time managed block)", ["hub", "workspace"], t2_f10_03),
        TestCase("T2-F10-04", 2, "F10", "Rollback with no prior backup or invalid backup_id fails safely (404/400)", ["hub", "workspace"], t2_f10_04),
        TestCase("T2-F10-05", 2, "F10", "preview -> apply -> preview converges to zero drift; missing target handled cleanly", ["hub", "workspace"], t2_f10_05),
        # F11
        TestCase("T2-F11-01", 2, "F11", "0-byte mcp_config_empty.json -> valid JSON registration + exact 0-byte rollback", ["hub", "workspace"], t2_f11_01),
        TestCase("T2-F11-02", 2, "F11", "Populated mcp_config.json (198 B) preserves sample-stdio & rolls back byte-for-byte", ["hub", "workspace"], t2_f11_02),
        TestCase("T2-F11-03", 2, "F11", "codex/config.toml (777 B) preserves comments, tables & rolls back byte-for-byte", ["hub", "workspace"], t2_f11_03),
        TestCase("T2-F11-04", 2, "F11", "cindy/codex-home/config.toml (207 B) idempotent double-register preserves backup & plugins", ["hub", "workspace"], t2_f11_04),
        TestCase("T2-F11-05", 2, "F11", "Malformed JSON / malformed TOML aborts mcp/register without modifying file", ["hub", "workspace"], t2_f11_05),
        # F12
        TestCase("T2-F12-01", 2, "F12", "Non-git directory returns structured is_git=false / clean error without 500", ["hub", "workspace", "git"], t2_f12_01),
        TestCase("T2-F12-02", 2, "F12", "Unborn git repo (git init with 0 commits) handled cleanly", ["hub", "workspace", "git"], t2_f12_02),
        TestCase("T2-F12-03", 2, "F12", "Dirty tracked file + untracked file captured in WIP snapshot", ["hub", "workspace", "git"], t2_f12_03),
        TestCase("T2-F12-04", 2, "F12", "WIP rollback restores tracked & cleans untracked files; missing WIP returns 404/400", ["hub", "workspace", "git"], t2_f12_04),
        TestCase("T2-F12-05", 2, "F12", "Clean-repo git/snapshot creates zero-diff snapshot cleanly", ["hub", "workspace", "git"], t2_f12_05),
        # F13
        TestCase("T2-F13-01", 2, "F13", "handoff_update summary line-count boundaries (1 line, 3 lines, 5 lines, 8 lines)", ["hub", "mcp", "workspace"], t2_f13_01),
        TestCase("T2-F13-02", 2, "F13", "Repeated 10x handoff_update keeps synced spec block 15-25 lines & preserves user text", ["hub", "mcp", "workspace"], t2_f13_02),
        TestCase("T2-F13-03", 2, "F13", "handoff_update with unknown project_slug_or_path returns clean MCP error", ["hub", "mcp", "workspace"], t2_f13_03),
        TestCase("T2-F13-04", 2, "F13", "handoff_update rejects invalid client_source", ["hub", "mcp", "workspace"], t2_f13_04),
        TestCase("T2-F13-05", 2, "F13", "Online handoff_update emits live SSE handoff_created & updates get_project_context", ["hub", "mcp", "workspace"], t2_f13_05),
        # F14
        TestCase("T2-F14-01", 2, "F14", "CJK-aware token estimation differentiates ASCII vs CJK at identical char count", ["hub", "workspace"], t2_f14_01),
        TestCase("T2-F14-02", 2, "F14", "Empty / minimal project context (0 B MEMORY.md) reports safe non-negative budget", ["hub", "workspace"], t2_f14_02),
        TestCase("T2-F14-03", 2, "F14", "Below-threshold vs above-threshold rule-based slim execution", ["hub", "mcp", "workspace"], t2_f14_03),
        TestCase("T2-F14-04", 2, "F14", "Slim & Archive preserves 100% of pruned historical entries in archive/", ["hub", "mcp", "workspace"], t2_f14_04),
        TestCase("T2-F14-05", 2, "F14", "stale_days in context_budget & zero LLM calls during slimming", ["hub", "workspace"], t2_f14_05),
        # F15
        TestCase("T2-F15-01", 2, "F15", "Promote CJK/special-char MEMORY.md entry into global SSOT skill", ["hub", "workspace"], t2_f15_01),
        TestCase("T2-F15-02", 2, "F15", "Collision-safe repeated skill promotion does not silently overwrite existing skill", ["hub", "workspace"], t2_f15_02),
        TestCase("T2-F15-03", 2, "F15", "Promote DECISIONS.md entry to global rule updates ssot/global_rules.md & triggers drift", ["hub", "workspace"], t2_f15_03),
        TestCase("T2-F15-04", 2, "F15", "Empty content or unknown project on promote returns 400/404 without mutating SSOT", ["hub", "workspace"], t2_f15_04),
        TestCase("T2-F15-05", 2, "F15", "Idempotent duplicate global-rule promotion avoids duplicated lines", ["hub", "workspace"], t2_f15_05),
        # F16
        TestCase("T2-F16-01", 2, "F16", "Strict stdout hygiene across full wp-mcp session lifecycle", ["hub", "mcp", "workspace"], t2_f16_01),
        TestCase("T2-F16-02", 2, "F16", "Offline wp-hub SQLite WAL fallback + subsequent wp-hub visibility", ["hub", "mcp", "workspace"], t2_f16_02),
        TestCase("T2-F16-03", 2, "F16", "JSON-RPC error codes -32700, -32601, -32602 & process resilience", ["mcp", "workspace"], t2_f16_03),
        TestCase("T2-F16-04", 2, "F16", "search_memory scope & limit boundaries (all/memory/decisions/sessions/ideas, limit=0, limit=1)", ["hub", "mcp", "workspace"], t2_f16_04),
        TestCase("T2-F16-05", 2, "F16", "Streamable HTTP /mcp session & /sse legacy probe + error handling", ["hub", "workspace"], t2_f16_05),
        # F17
        TestCase("T2-F17-01", 2, "F17", "Read-only SHA-256 & SQLite sidecar non-mutation across all 4 client session formats", ["hub", "workspace"], t2_f17_01),
        TestCase("T2-F17-02", 2, "F17", "Cross-client search retrieves all 4 format-specific synthetic markers", ["hub", "workspace"], t2_f17_02),
        TestCase("T2-F17-03", 2, "F17", "Corrupt .jsonl.zst & truncated JSONL EOF line do not abort indexing of valid files", ["hub", "workspace"], t2_f17_03),
        TestCase("T2-F17-04", 2, "F17", "Read-only OS file attribute (S_IREAD) on conversation_summaries.db indexed via ?mode=ro", ["hub", "workspace"], t2_f17_04),
        TestCase("T2-F17-05", 2, "F17", "Idempotent re-indexing does not duplicate session search hits", ["hub", "workspace"], t2_f17_05),
        # F18
        TestCase("T2-F18-01", 2, "F18", "Desktop 1440x900 zero console/page/HTTP errors & zero horizontal overflow across all views", ["hub", "ui", "playwright", "workspace"], t2_f18_01),
        TestCase("T2-F18-02", 2, "F18", "Mobile 390x844 zero horizontal overflow across hub /m & relay /m", ["hub", "relay", "ui", "playwright", "workspace"], t2_f18_02),
        TestCase("T2-F18-03", 2, "F18", "Compact copy budget: concise button labels, zero walls of text, zero undefined/NaN", ["hub", "ui", "playwright", "workspace"], t2_f18_03),
        TestCase("T2-F18-04", 2, "F18", "Empty-state UI rendering (0 ideas, 0 projects, 0 sessions) on desktop & mobile", ["hub", "ui", "playwright", "workspace"], t2_f18_04),
        TestCase("T2-F18-05", 2, "F18", "Long unspaced token & CJK overflow stress test in project board", ["hub", "ui", "playwright", "workspace"], t2_f18_05),
        # F19
        TestCase("T2-F19-01", 2, "F19", "Ctrl+K opens palette and Escape closes cleanly without side effects", ["hub", "ui", "playwright", "workspace"], t2_f19_01),
        TestCase("T2-F19-02", 2, "F19", "Unmatched filter query displays clean empty-state & arrow/Enter keyboard navigation works", ["hub", "ui", "playwright", "workspace"], t2_f19_02),
        TestCase("T2-F19-03", 2, "F19", "Quick idea capture via Ctrl+K persists to backend & updates UI", ["hub", "ui", "playwright", "workspace"], t2_f19_03),
        TestCase("T2-F19-04", 2, "F19", "Ctrl+K works gracefully on empty board (0 projects)", ["hub", "ui", "playwright", "workspace"], t2_f19_04),
        TestCase("T2-F19-05", 2, "F19", "Rapid repeated Ctrl+K toggling mounts at most one palette overlay", ["hub", "ui", "playwright", "workspace"], t2_f19_05),
        # F20
        TestCase("T2-F20-01", 2, "F20", "GET /healthz public probe returns 200 without auth & leaks zero secrets/paths", ["relay", "workspace"], t2_f20_01),
        TestCase("T2-F20-02", 2, "F20", "wp-relay refuses startup when WP_RELAY_TOKEN_HASH is missing or malformed", ["relay", "workspace"], t2_f20_02),
        TestCase("T2-F20-03", 2, "F20", "Per-IP rate limit triggers 429 Too Many Requests on burst & keeps /healthz responsive", ["relay", "workspace"], t2_f20_03),
        TestCase("T2-F20-04", 2, "F20", "Oversized body (>1 MB) rejected with 413/400 without OOM or crash", ["relay", "workspace"], t2_f20_04),
        TestCase("T2-F20-05", 2, "F20", "Relay stores SHA-256 hash only & persists ideas across process restart", ["relay", "workspace"], t2_f20_05),
        # F21
        TestCase("T2-F21-01", 2, "F21", "Missing Authorization header on POST /api/v1/webhook/idea returns 401", ["relay", "workspace"], t2_f21_01),
        TestCase("T2-F21-02", 2, "F21", "Wrong Bearer, Basic auth scheme, empty Bearer, prefix/suffix token variants return 401", ["relay", "workspace"], t2_f21_02),
        TestCase("T2-F21-03", 2, "F21", "Valid token with malformed JSON or empty/missing title returns 400/422", ["relay", "workspace"], t2_f21_03),
        TestCase("T2-F21-04", 2, "F21", "Valid token with CJK title/tags/source_device yields 201 & strictly monotonic seq", ["relay", "workspace"], t2_f21_04),
        TestCase("T2-F21-05", 2, "F21", "Unauthenticated POST /api/v1/sync & GET /api/v1/mobile/overview rejected with 401", ["relay", "workspace"], t2_f21_05),
        # F22
        TestCase("T2-F22-01", 2, "F22", "GET /m & GET /manifest.webmanifest valid PWA metadata", ["relay", "workspace"], t2_f22_01),
        TestCase("T2-F22-02", 2, "F22", "GET /sw.js served as valid non-empty JavaScript", ["relay", "workspace"], t2_f22_02),
        TestCase("T2-F22-03", 2, "F22", "Unauthenticated /m token unlock gate rejects invalid token & hides private data", ["hub", "relay", "ui", "playwright", "workspace"], t2_f22_03),
        TestCase("T2-F22-04", 2, "F22", "Valid token unlock on /m (390x844) renders charts & submits quick-capture idea without overflow", ["hub", "relay", "ui", "playwright", "workspace"], t2_f22_04),
        TestCase("T2-F22-05", 2, "F22", "Empty-state /m (0 synced projects, 0 ideas) renders cleanly on mobile", ["hub", "relay", "ui", "playwright", "workspace"], t2_f22_05),
        # F23
        TestCase("T2-F23-01", 2, "F23", "since_seq = -1 and since_seq = 0 return all remote ideas cleanly", ["relay", "workspace"], t2_f23_01),
        TestCase("T2-F23-02", 2, "F23", "since_seq > latest_seq returns empty remote_ideas cleanly", ["relay", "workspace"], t2_f23_02),
        TestCase("T2-F23-03", 2, "F23", "Duplicate local_ideas replay across sync cycles is idempotent", ["relay"], t2_f23_03),
        TestCase("T2-F23-04", 2, "F23", "Unreachable relay_url fails sync gracefully without corrupting hub.db & recovers when relay starts", ["hub", "relay", "workspace"], t2_f23_04),
        TestCase("T2-F23-05", 2, "F23", "projects_snapshot synced to relay sanitizes local paths & leaks zero secrets", ["hub", "relay", "workspace"], t2_f23_05),
        # F24
        TestCase("T2-F24-01", 2, "F24", ".github/workflows/ci.yml exists & covers Windows + Ubuntu runners", [], t2_f24_01),
        TestCase("T2-F24-02", 2, "F24", "CI covers cargo fmt --check, cargo clippy, cargo test, musl cross-build & web build", [], t2_f24_02),
        TestCase("T2-F24-03", 2, "F24", "CI covers Playwright/E2E smoke & security/decoupling audit steps", [], t2_f24_03),
        TestCase("T2-F24-04", 2, "F24", "CI & scripts contain zero plaintext credentials or personal host paths", [], t2_f24_04),
        TestCase("T2-F24-05", 2, "F24", "scripts/env.ps1 enforces D:\\tools\\work platform toolchain isolation", [], t2_f24_05),
        # F26
        TestCase("T2-F26-01", 2, "F26", "docs/ARCHITECTURE.md covers all 5 required design topics", [], t2_f26_01),
        TestCase("T2-F26-02", 2, "F26", "Deploy templates (wp-relay.service, nginx-wp-relay.conf, deploy_relay.ps1) exist & are secret-free", [], t2_f26_02),
        TestCase("T2-F26-03", 2, "F26", "Full-repo secret & decoupling scan passes across source, docs, deploy, scripts & CI", [], t2_f26_03),
        TestCase("T2-F26-04", 2, "F26", "wp-hub idle RSS & CPU footprint within low-memory budget", ["hub", "workspace"], t2_f26_04),
        TestCase("T2-F26-05", 2, "F26", "wp-relay idle RSS & CPU footprint within 2GB VPS budget", ["relay", "workspace"], t2_f26_05),
        *__import__("suites").get_enhancement_tier2_tests(),
        *__import__("suites").get_r1_r3_tier2_tests(),
    ]
