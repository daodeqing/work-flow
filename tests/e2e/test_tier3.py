"""Tier 3 opaque-box E2E tests: 30 pairwise cross-feature combinations (T3-PAIR-01..30)."""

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
from lib.clients import HttpClient, HttpResponse, McpStdioClient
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


def _ensure_sandbox_hub(
    ctx: TestContext,
    ws: IsolatedWorkspace,
    *,
    relay_url: str | None = None,
    relay_token: str | None = None,
) -> str:
    return ctx.ensure_hub(
        relay_url=relay_url,
        relay_token=relay_token,
        extra_env=_client_env(ws),
    )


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


def _assert_ok(
    resp: HttpResponse, allowed: tuple[int, ...] = (200, 201), ctx_msg: str = ""
) -> None:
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

    tmp_dir = Path(tempfile.mkdtemp(prefix="wp_ui_smoke_t3_")).resolve()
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
# Tier 3 Pairwise Cross-Feature Combination Tests (30 tests)
# ===========================================================================


def t3_pair_01(ctx: TestContext) -> None:
    """F03 + F04 + F01: Idea capture -> incubate -> lifecycle transition & restart WAL/MD persistence."""
    hub_bin = _require_hub_bin(ctx, "T3-PAIR-01")
    ws = ctx.clone_workspace(init_git=False)
    p1 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws))
    ctx.register_cleanup(p1.stop)
    h1 = HttpClient(p1.base_url, timeout=ctx.config.timeout_s)

    idea = _create_idea(h1, "Pair01 Incubate Seed", body="Cross-feature persistence", tags=["pair01"])
    inc_resp = h1.post(
        f"/api/v1/ideas/{idea['id']}/incubate",
        json_body={
            "local_path": str(ws.project_dir),
            "next_action": "Boot",
            "quick_commands": [{"label": "Check", "command": "cargo check"}],
        },
    )
    _assert_ok(inc_resp, (200, 201), "incubate")
    proj = _unwrap_obj(inc_resp.json_data, "project")
    slug = proj["slug"]

    _assert_ok(
        h1.patch(f"/api/v1/projects/{proj['id']}", json_body={"status": "in_progress"}),
        (200,),
        "transition to in_progress",
    )

    db_path = ws.data_dir / "hub.db"
    conn = sqlite3.connect(f"file:{db_path.as_posix()}?mode=ro", uri=True)
    try:
        mode = conn.execute("PRAGMA journal_mode").fetchone()[0]
        assert str(mode).lower() == "wal", f"Expected WAL mode, got {mode!r}"
    finally:
        conn.close()

    proj_meta_dir = ws.data_dir / "projects" / slug
    for md_name in ("STATUS.md", "DECISIONS.md", "MEMORY.md"):
        assert (proj_meta_dir / md_name).is_file(), f"Missing {md_name} in {proj_meta_dir}"
    assert "Boot" in (proj_meta_dir / "STATUS.md").read_text(encoding="utf-8")
    p1.stop()

    p2 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws))
    ctx.register_cleanup(p2.stop)
    h2 = HttpClient(p2.base_url, timeout=ctx.config.timeout_s)
    ideas = _unwrap_list(h2.get("/api/v1/ideas").json_data, "ideas")
    projects = _unwrap_list(h2.get("/api/v1/projects").json_data, "projects")
    found_idea = next(i for i in ideas if i["id"] == idea["id"])
    found_proj = next(p for p in projects if p["id"] == proj["id"])
    assert found_idea["status"] == "incubated"
    assert found_proj["status"] == "in_progress" and found_proj["next_action"] == "Boot"


def t3_pair_02(ctx: TestContext) -> None:
    """F03 + F16 + F05: MCP capture_idea emits SSE idea_created & updates global analytics counters."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    base = hub.get("/api/v1/analytics/global").json_data
    base_total_ideas = int(base.get("total_ideas", 0))
    base_inbox = int(base.get("inbox_ideas", 0))
    base_projs = int(base.get("total_projects", 0))

    with hub.subscribe_sse("/api/v1/events", timeout=8.0) as sse:
        with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
            mcp.initialize()
            cap = mcp.call_tool_json("capture_idea", {"title": "Pair02 Idea", "tags": ["pair02"]})
            assert cap.get("idea_id")
            assert mcp.stdout_violations == []
        sse.wait_for(
            event_name="idea_created",
            predicate=lambda e: cap["idea_id"] in e.data or "Pair02 Idea" in e.data,
            timeout=5.0,
        )

    mid = hub.get("/api/v1/analytics/global").json_data
    assert mid["total_ideas"] == base_total_ideas + 1
    assert mid["inbox_ideas"] == base_inbox + 1

    _assert_ok(
        hub.post(f"/api/v1/ideas/{cap['idea_id']}/incubate", json_body={"local_path": str(ws.project_dir)}),
        (200, 201),
        "incubate pair02",
    )
    after = hub.get("/api/v1/analytics/global").json_data
    assert after["inbox_ideas"] == base_inbox
    assert after["total_projects"] == base_projs + 1


def t3_pair_03(ctx: TestContext) -> None:
    """F13 + F09 + F04: MCP handoff_update updates STATUS/DECISIONS & syncs 15-25 line managed blocks."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    proj = _create_project(hub, "Pair03 Dual Sync", local_path=str(ws.project_dir))

    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
        mcp.initialize()
        out = mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": [
                    "Pair03 updated core sync",
                    "Preserved handwritten headings",
                    "Wired next action propagation",
                    "Validated line caps",
                ],
                "next_action": "Pair03 Next",
                "decision": "Adopt pair03 rule",
                "client_source": "codex",
            },
        )
        assert out.get("status_updated") is True

    projects = _unwrap_list(hub.get("/api/v1/projects").json_data, "projects")
    assert next(p for p in projects if p["id"] == proj["id"])["next_action"] == "Pair03 Next"

    if ctx.hub_proc is not None:
        pdir = ws.data_dir / "projects" / proj["slug"]
        assert "Pair03 updated core sync" in (pdir / "STATUS.md").read_text(encoding="utf-8")
        assert "Adopt pair03 rule" in (pdir / "DECISIONS.md").read_text(encoding="utf-8")

    for rel, expected_hdr in (
        ("AGENTS.md", "# Project AGENTS Rules"),
        ("GEMINI.md", "# Project GEMINI Rules"),
        (".agents/rules/work-platform.md", None),
    ):
        fpath = ws.project_dir / rel
        assert fpath.is_file(), f"Missing synced project spec {fpath}"
        before, inner, after = _split_managed_block(fpath.read_text(encoding="utf-8"))
        assert 15 <= len(inner) <= 25, f"{rel} block lines={len(inner)} outside 15..25"
        if expected_hdr:
            assert expected_hdr in (before + after)
            assert "Keep hand-written lines intact." in (before + after)


def t3_pair_04(ctx: TestContext) -> None:
    """F16 + F12 + F06: wp-mcp get_project_context surfaces dirty Git warning aligned with Handoff Capsule."""
    ws = ctx.clone_workspace(init_git=True)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    proj = _create_project(hub, "Pair04 Dirty Warn", local_path=str(ws.project_dir), next_action="Check dirty")

    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
        mcp.initialize()
        clean_ctx = mcp.call_tool_json("get_project_context", {"project_slug_or_path": proj["slug"]})
        assert clean_ctx.get("git_uncommitted_warning", {}).get("dirty") is False

        (ws.project_dir / "src" / "main.rs").write_text("// pair04 modified\n", encoding="utf-8")
        (ws.project_dir / "untracked.txt").write_text("pair04 untracked\n", encoding="utf-8")

        dirty_ctx = mcp.call_tool_json("get_project_context", {"project_slug_or_path": proj["slug"]})
        warn = dirty_ctx.get("git_uncommitted_warning", {})
        assert warn.get("dirty") is True
        assert int(warn.get("changed_files", 0)) >= 2

    cap_resp = hub.get(f"/api/v1/projects/{proj['id']}/capsule")
    _assert_ok(cap_resp, (200,), "capsule dirty")
    cap_txt = cap_resp.json_data.get("capsule_text", "")
    low = cap_txt.lower()
    assert ("dirty" in low or "uncommitted" in low) and "2" in cap_txt


def t3_pair_05(ctx: TestContext) -> None:
    """F12 + F05 + F07: Git snapshots & WIP rollback feed F05 analytics & F07 Output Review Card."""
    ws = ctx.clone_workspace(init_git=True)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    proj = _create_project(hub, "Pair05 Snap Review", local_path=str(ws.project_dir))

    (ws.project_dir / "src" / "main.rs").write_text("// pair05 snap\n", encoding="utf-8")
    _assert_ok(hub.post(f"/api/v1/projects/{proj['id']}/git/snapshot", json_body={}), (200, 201), "snapshot")

    (ws.project_dir / "wip_file.txt").write_text("keep wip\n", encoding="utf-8")
    _assert_ok(hub.post(f"/api/v1/projects/{proj['id']}/git/wip", json_body={"message": "pair05 wip"}), (200, 201), "wip")

    ana = hub.get(f"/api/v1/projects/{proj['id']}/analytics").json_data
    assert int(ana.get("total_snapshots", 0)) >= 2

    rev = hub.get(f"/api/v1/projects/{proj['id']}/review").json_data
    assert len(rev.get("git_snapshots", [])) >= 2

    (ws.project_dir / "src" / "main.rs").write_text("// corrupted\n", encoding="utf-8")
    (ws.project_dir / "junk.txt").write_text("remove me\n", encoding="utf-8")
    _assert_ok(
        hub.post(f"/api/v1/projects/{proj['id']}/git/wip-rollback", json_body={"clean_extra_untracked": True}),
        (200,),
        "wip rollback",
    )
    assert (ws.project_dir / "wip_file.txt").read_text(encoding="utf-8") == "keep wip\n"
    assert not (ws.project_dir / "junk.txt").exists()


def t3_pair_06(ctx: TestContext) -> None:
    """F07 + F04 + F13: Stalled detection -> MCP handoff recovery -> completion -> Review & CHANGELOG."""
    hub_bin = _require_hub_bin(ctx, "T3-PAIR-06")
    ws = ctx.clone_workspace(init_git=False)
    proc = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws))
    ctx.register_cleanup(proc.stop)
    hub = HttpClient(proc.base_url, timeout=ctx.config.timeout_s)

    _assert_ok(hub.put("/api/v1/settings", json_body={"stale_days": 2}), (200,), "stale_days=2")
    proj = _create_project(hub, "Pair06 Stalled", local_path=str(ws.project_dir), status="in_progress")
    _backdate_project_activity(ws.data_dir, proj["id"], days_ago=5.0)

    listed = _unwrap_list(hub.get("/api/v1/projects").json_data, "projects")
    assert next(p for p in listed if p["id"] == proj["id"])["stalled"] is True
    assert hub.get("/api/v1/analytics/global").json_data["stalled_projects"] >= 1

    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=proc.base_url) as mcp:
        mcp.initialize()
        mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": ["Pair06 recovery line 1", "Resumed stalled work", "Verified tests"],
                "next_action": "Finalize release",
                "client_source": "codex",
            },
        )

    listed2 = _unwrap_list(hub.get("/api/v1/projects").json_data, "projects")
    assert next(p for p in listed2 if p["id"] == proj["id"])["stalled"] is False
    assert hub.get("/api/v1/analytics/global").json_data["stalled_projects"] == 0

    _assert_ok(hub.patch(f"/api/v1/projects/{proj['id']}", json_body={"status": "completed"}), (200,), "complete")
    rev = hub.get(f"/api/v1/projects/{proj['id']}/review").json_data
    assert rev["project"]["status"] == "completed"
    assert len(rev.get("recent_handoffs", [])) >= 1

    ch_resp = hub.post(f"/api/v1/projects/{proj['id']}/changelog", json_body={})
    _assert_ok(ch_resp, (200,), "export changelog")
    ch_path = ws.data_dir / "projects" / proj["slug"] / "CHANGELOG.md"
    assert ch_path.is_file()
    assert "Pair06 recovery line 1" in ch_path.read_text(encoding="utf-8")


def t3_pair_07(ctx: TestContext) -> None:
    """F14 + F13 + F01: Handoff accumulation -> context-health -> Dry-Run & real slim to archive/."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    proj = _create_project(hub, "Pair07 Slim", local_path=str(ws.project_dir))

    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
        mcp.initialize()
        for idx in range(14):
            mcp.call_tool_json(
                "handoff_update",
                {
                    "project_slug_or_path": proj["slug"],
                    "summary_lines": [f"FOLD_P07_{idx:02d}", "Detail alpha", "Detail beta"],
                    "next_action": "Keep Me",
                    "client_source": "codex",
                },
            )

        health = hub.get(f"/api/v1/projects/{proj['id']}/context-health").json_data
        assert health["total_chars"] > 0 and health["est_tokens"] > 0

        dry = hub.post(
            f"/api/v1/projects/{proj['id']}/slim",
            json_body={"dry_run": True, "keep_last_n": 4},
        )
        _assert_ok(dry, (200,), "dry slim")
        assert dry.json_data["dry_run"] is True
        if ctx.hub_proc is not None:
            arch_dir = ws.data_dir / "projects" / proj["slug"] / "archive"
            assert not (arch_dir.is_dir() and list(arch_dir.glob("*_archive_*.md")))

        real = hub.post(
            f"/api/v1/projects/{proj['id']}/slim",
            json_body={"dry_run": False, "keep_last_n": 4},
        )
        _assert_ok(real, (200,), "real slim")
        d = real.json_data
        assert d["after_chars"] < d["before_chars"] and d["after_tokens"] < d["before_tokens"]

        if ctx.hub_proc is not None:
            arch_files = list((ws.data_dir / "projects" / proj["slug"] / "archive").glob("*_archive_*.md"))
            assert arch_files
            assert "FOLD_P07_00" in "\n".join(f.read_text(encoding="utf-8") for f in arch_files)

        pctx = mcp.call_tool_json("get_project_context", {"project_slug_or_path": proj["slug"]})
        assert pctx.get("pending_next_action") == "Keep Me"
        assert "FOLD_P07_13" in pctx.get("status_md", "")


def t3_pair_08(ctx: TestContext) -> None:
    """F15 + F08 + F09: Promote DECISIONS.md -> global rule -> drift preview -> XDT-safe multi-client sync."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    cg_orig = (ws.cindy_global_dir / "AGENTS.md").read_text(encoding="utf-8")
    assert len(cg_orig.splitlines()) == 180

    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# Base SSOT\n"}), (200,), "base rules")
    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "baseline apply")

    proj = _create_project(hub, "Pair08 Promote Rule", local_path=str(ws.project_dir))
    _assert_ok(
        hub.post(
            f"/api/v1/projects/{proj['id']}/promote",
            json_body={
                "source_file": "decisions",
                "entry_text": "Enforce LF line endings",
                "target_kind": "global_rule",
                "title": "LF Endings",
            },
        ),
        (200, 201),
        "promote rule",
    )
    assert "Enforce LF line endings" in hub.get("/api/v1/rules").json_data["content"]

    prev = hub.post("/api/v1/sync/preview", json_body={})
    _assert_ok(prev, (200,), "preview")
    by_id = {t["target_id"]: t["drift_status"] for t in _unwrap_list(prev.json_data, "targets")}
    for tid in ("antigravity_global", "codex_global", "cindy_global", "cindy_global_shared"):
        assert by_id.get(tid) in ("drifted", "missing_target"), f"Expected drift on {tid}, got {by_id}"

    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "apply promoted")
    for xdt_path in (
        ws.cindy_dir / "AGENTS.md.xdt-managed",
        ws.cindy_global_dir / "AGENTS.md.xdt-managed",
    ):
        assert xdt_path.is_file() and _sha256_file(xdt_path) == EMPTY_SHA256

    before, inner, after = _split_managed_block((ws.cindy_global_dir / "AGENTS.md").read_text(encoding="utf-8"))
    assert cg_orig in (before + after)
    assert "Enforce LF line endings" in "\n".join(inner)


def t3_pair_09(ctx: TestContext) -> None:
    """F15 + F08 + F04: Promote MEMORY.md -> SSOT Skill -> shared catalog across projects without mutating source."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    proj_a = _create_project(hub, "Pair09 Proj A", local_path=str(ws.project_dir))
    proj_b = _create_project(hub, "Pair09 Proj B")

    mem_sha: str | None = None
    if ctx.hub_proc is not None:
        mem_path = ws.data_dir / "projects" / proj_a["slug"] / "MEMORY.md"
        mem_path.write_text(
            mem_path.read_text(encoding="utf-8") + "\n- Always isolate temp junctions\n",
            encoding="utf-8",
        )
        mem_sha = _sha256_file(mem_path)

    resp = hub.post(
        f"/api/v1/projects/{proj_a['id']}/promote",
        json_body={
            "source_file": "memory",
            "entry_text": "Always isolate temp junctions",
            "target_kind": "skill",
            "skill_name": "junction-safety",
            "title": "Junction Safety",
        },
    )
    _assert_ok(resp, (200, 201), "promote skill")

    catalog = _unwrap_list(hub.get("/api/v1/skills").json_data, "skills")
    assert any(s.get("name") == "junction-safety" for s in catalog)
    assert proj_b["id"] != proj_a["id"]
    if ctx.hub_proc is not None:
        assert (ws.data_dir / "ssot" / "skills" / "junction-safety" / "SKILL.md").is_file()
        assert _sha256_file(ws.data_dir / "projects" / proj_a["slug"] / "MEMORY.md") == mem_sha


def t3_pair_10(ctx: TestContext) -> None:
    """F08 + F10 + F09: Lossless skill discovery & import + rule sync apply & rollback preserve imported skills."""
    ws = ctx.clone_workspace(init_git=False)
    ag_src = ws.antigravity_dir / "config" / "skills" / "sample-ag-skill" / "SKILL.md"
    hub_src = ws.agents_hub_dir / "skills" / "shared-skill-alpha" / "SKILL.md"
    ag_sha, hub_sha = _sha256_file(ag_src), _sha256_file(hub_src)
    codex_orig = (ws.codex_dir / "AGENTS.md").read_bytes()

    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    disc = _unwrap_list(hub.post("/api/v1/skills/discover", json_body={}).json_data, "skills")
    alpha = [s for s in disc if s.get("name") == "shared-skill-alpha"]
    assert len(alpha) == 1 and alpha[0]["is_junction"] is False
    assert {"skill-a", "skill-b"} <= {s.get("name") for s in disc}

    import_paths = [
        s["canonical_path"]
        for s in disc
        if s.get("name") in ("shared-skill-alpha", "sample-ag-skill", "skill-a", "skill-b")
    ]
    _assert_ok(hub.post("/api/v1/skills/import", json_body={"canonical_paths": import_paths}), (200,), "import")
    assert _sha256_file(ag_src) == ag_sha and _sha256_file(hub_src) == hub_sha

    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# Pair10 Rule\n- Safe sync.\n"}), (200,), "rules")
    _assert_ok(hub.post("/api/v1/sync/preview", json_body={}), (200,), "preview")
    app = hub.post("/api/v1/sync/apply", json_body={})
    _assert_ok(app, (200,), "apply")
    assert (ws.codex_dir / "AGENTS.md").read_bytes() != codex_orig

    _assert_ok(
        hub.post("/api/v1/sync/rollback", json_body={"backup_id": app.json_data["backup_id"]}),
        (200,),
        "rollback",
    )
    assert (ws.codex_dir / "AGENTS.md").read_bytes() == codex_orig
    catalog_names = {s.get("name") for s in _unwrap_list(hub.get("/api/v1/skills").json_data, "skills")}
    assert {"shared-skill-alpha", "sample-ag-skill", "skill-a", "skill-b"} <= catalog_names


def t3_pair_11(ctx: TestContext) -> None:
    """F10 + F09 + F13: Project-scoped sync/preview & sync/apply detects and repairs tampered project handoff block."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    proj = _create_project(hub, "Pair11 Project Drift", local_path=str(ws.project_dir))

    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
        mcp.initialize()
        mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": ["Pair11 clean 1", "Pair11 clean 2", "Pair11 clean 3"],
                "client_source": "codex",
            },
        )

    proj_agents = ws.project_dir / "AGENTS.md"
    proj_agents.write_text(
        proj_agents.read_text(encoding="utf-8").replace("Pair11 clean 1", "TAMPER_PAIR11"),
        encoding="utf-8",
    )

    prev = hub.post("/api/v1/sync/preview", json_body={"project_id": proj["id"]})
    _assert_ok(prev, (200,), "project sync preview")
    targets = _unwrap_list(prev.json_data, "targets")
    pcodex = next(t for t in targets if t.get("target_id") == "project_codex")
    assert pcodex["drift_status"] == "drifted"
    assert "TAMPER_PAIR11" in pcodex.get("unified_diff", "")

    _assert_ok(
        hub.post("/api/v1/sync/apply", json_body={"project_id": proj["id"]}),
        (200,),
        "project sync apply",
    )
    repaired = proj_agents.read_text(encoding="utf-8")
    before, inner, after = _split_managed_block(repaired)
    assert "TAMPER_PAIR11" not in repaired
    assert "Pair11 clean 1" in "\n".join(inner)
    assert "# Project AGENTS Rules" in (before + after)

    prev2 = hub.post("/api/v1/sync/preview", json_body={"project_id": proj["id"]})
    _assert_ok(prev2, (200,), "project preview after repair")
    pcodex2 = next(t for t in _unwrap_list(prev2.json_data, "targets") if t.get("target_id") == "project_codex")
    assert pcodex2["drift_status"] == "in_sync"


def t3_pair_12(ctx: TestContext) -> None:
    """F11 + F09 + F10: Safe MCP register + rule sync + independent MCP rollback."""
    ws = ctx.clone_workspace(init_git=False)
    ag_cfg = ws.antigravity_dir / "config" / "mcp_config.json"
    ag_cfg.write_bytes((ws.antigravity_dir / "config" / "mcp_config_empty.json").read_bytes())
    assert _sha256_file(ag_cfg) == EMPTY_SHA256

    codex_toml = ws.codex_dir / "config.toml"
    cindy_toml = ws.cindy_dir / "config.toml"
    codex_sha, cindy_sha = _sha256_file(codex_toml), _sha256_file(cindy_toml)

    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    reg = hub.post(
        "/api/v1/mcp/register",
        json_body={"clients": ["antigravity", "codex", "cindy"]},
    )
    _assert_ok(reg, (200,), "mcp register")

    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# Pair12 Rules\n- Coexist safely.\n"}), (200,), "rules")
    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "sync apply")

    assert "work-platform" in json.loads(ag_cfg.read_text(encoding="utf-8")).get("mcpServers", {})
    assert "work-platform" in tomllib.loads(codex_toml.read_text(encoding="utf-8")).get("mcp_servers", {})
    cindy_parsed = tomllib.loads(cindy_toml.read_text(encoding="utf-8"))
    assert "work-platform" in cindy_parsed.get("mcp_servers", {}) and "plugins" in cindy_parsed

    _assert_ok(
        hub.post("/api/v1/mcp/rollback", json_body={"backup_id": reg.json_data["backup_id"]}),
        (200,),
        "mcp rollback",
    )
    assert _sha256_file(ag_cfg) == EMPTY_SHA256
    assert _sha256_file(codex_toml) == codex_sha
    assert _sha256_file(cindy_toml) == cindy_sha
    assert "Coexist safely." in (ws.codex_dir / "AGENTS.md").read_text(encoding="utf-8")


def t3_pair_13(ctx: TestContext) -> None:
    """F11 + F16 + F01: Register wp-mcp in Antigravity JSON -> launch from parsed config -> capture_idea."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    reg = hub.post(
        "/api/v1/mcp/register",
        json_body={"clients": ["antigravity"], "command_path": str(ctx.config.mcp_bin)},
    )
    _assert_ok(reg, (200,), "register with command_path")

    cfg = json.loads((ws.antigravity_dir / "config" / "mcp_config.json").read_text(encoding="utf-8"))
    entry = cfg["mcpServers"]["work-platform"]
    cmd = [entry["command"], *list(entry.get("args", []))]
    if "--data-dir" not in cmd:
        cmd.extend(["--data-dir", str(ws.data_dir)])

    env = dict(os.environ)
    env["WP_DATA_DIR"] = str(ws.data_dir)
    env["WP_HUB_URL"] = hub_url
    with McpStdioClient(cmd, env=env, timeout=ctx.config.timeout_s) as mcp:
        mcp.initialize()
        out = mcp.call_tool_json("capture_idea", {"title": "From Registered Config"})
        assert out.get("idea_id")
        assert mcp.stdout_violations == []

    ideas = _unwrap_list(hub.get("/api/v1/ideas").json_data, "ideas")
    assert any(i.get("title") == "From Registered Config" for i in ideas)


def t3_pair_14(ctx: TestContext) -> None:
    """F17 + F16 + F01: Read-only 4-client session indexing -> unified wp-mcp search_memory & HTTP search."""
    ws = ctx.clone_workspace(init_git=False)
    ag_db = ws.antigravity_dir / "antigravity" / "conversation_summaries.db"
    watched = [
        ws.codex_dir / "sessions" / "2026" / "11" / "25" / "rollout-2026-11-25T10-00-00-00000000-0000-0000-0000-000000000001.jsonl.zst",
        ws.cindy_dir / "sessions" / "2026" / "11" / "25" / "rollout-2026-11-25T10-05-00-00000000-0000-0000-0000-000000000002.jsonl",
        ag_db,
        ws.claude_dir / "projects" / "D--synthetic-proj" / "session-001.jsonl",
    ]
    before = {str(p): (_sha256_file(p), p.lstat().st_mtime_ns) for p in watched}

    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.post("/api/v1/sessions/index", json_body={}), (200,), "index all")

    tokens = (
        "codex_zst_search_token",
        "cindy_jsonl_search_token",
        "synthetic_ag_token",
        "claude_session_search_token",
    )
    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
        mcp.initialize()
        for tok in tokens:
            extra = "&client=cindy" if tok == "cindy_jsonl_search_token" else ""
            http_hits = _unwrap_list(hub.get(f"/api/v1/sessions/search?q={quote(tok)}{extra}").json_data, "hits")
            mcp_res = mcp.call_tool_json("search_memory", {"query": tok, "scope": "sessions"})
            assert len(http_hits) >= 1, f"HTTP session search missed {tok}"
            assert len(mcp_res.get("hits", [])) >= 1, f"MCP search_memory missed {tok}"
        assert mcp.stdout_violations == []

    for p in watched:
        assert (_sha256_file(p), p.lstat().st_mtime_ns) == before[str(p)]
    for suffix in ("-wal", "-shm", "-journal"):
        assert not ag_db.with_name(ag_db.name + suffix).exists()


def t3_pair_15(ctx: TestContext) -> None:
    """F17 + F05 + F13: Indexed client sessions + handoffs aggregate into Global Analytics client_activity."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    _assert_ok(hub.post("/api/v1/sessions/index", json_body={}), (200,), "index sessions")
    proj = _create_project(hub, "Pair15 Client Activity", local_path=str(ws.project_dir))
    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
        mcp.initialize()
        for src in ("codex", "antigravity"):
            mcp.call_tool_json(
                "handoff_update",
                {
                    "project_slug_or_path": proj["slug"],
                    "summary_lines": [f"{src} line 1", f"{src} line 2", f"{src} line 3"],
                    "client_source": src,
                },
            )

    ana = hub.get("/api/v1/analytics/global").json_data
    by_client = {c["client_source"]: c for c in ana.get("client_activity", [])}
    assert by_client.get("codex", {}).get("sessions", 0) >= 1
    assert by_client.get("codex", {}).get("handoffs", 0) >= 1
    assert by_client.get("antigravity", {}).get("sessions", 0) >= 1
    assert by_client.get("antigravity", {}).get("handoffs", 0) >= 1


def t3_pair_16(ctx: TestContext) -> None:
    """F21 + F23 + F03: Webhook idea -> relay/sync-now pull + SSE sync_completed -> incubate & push back."""
    ws = ctx.clone_workspace(init_git=False)
    relay_url = ctx.ensure_relay()
    hub_url = _ensure_sandbox_hub(ctx, ws, relay_url=relay_url, relay_token=ctx.config.relay_token)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    wh = ctx.relay_client.post(
        "/api/v1/webhook/idea",
        json_body={"title": "Pair16 Remote Idea", "tags": ["mobile"]},
    )
    _assert_ok(wh, (201,), "webhook idea")

    with hub.subscribe_sse("/api/v1/events", timeout=8.0) as sse:
        _assert_ok(hub.post("/api/v1/relay/sync-now", json_body={}), (200,), "sync pull")
        sse.wait_for(event_name="sync_completed", timeout=5.0)

    ideas = _unwrap_list(hub.get("/api/v1/ideas").json_data, "ideas")
    pulled = next(i for i in ideas if i.get("title") == "Pair16 Remote Idea")
    _assert_ok(
        hub.post(
            f"/api/v1/ideas/{pulled['id']}/incubate",
            json_body={"name": "Pair16 Incubated", "local_path": str(ws.project_dir)},
        ),
        (200, 201),
        "incubate pulled",
    )
    _assert_ok(hub.post("/api/v1/relay/sync-now", json_body={}), (200,), "sync push")
    ov = ctx.relay_client.get("/api/v1/mobile/overview").json_data
    assert any(p.get("name") == "Pair16 Incubated" for p in ov.get("projects", []))


def t3_pair_17(ctx: TestContext) -> None:
    """F23 + F22 + F05: Hub projects/handoffs/analytics push via relay/sync-now to sanitized mobile overview."""
    ws = ctx.clone_workspace(init_git=False)
    relay_url = ctx.ensure_relay()
    hub_url = _ensure_sandbox_hub(ctx, ws, relay_url=relay_url, relay_token=ctx.config.relay_token)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    p1 = _create_project(hub, "Pair17 Active", local_path=str(ws.project_dir), status="in_progress")
    _create_project(hub, "Pair17 Done", status="completed")

    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
        mcp.initialize()
        mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": p1["slug"],
                "summary_lines": ["Pair17 mobile summary", "Line two", "Line three"],
                "client_source": "codex",
            },
        )

    _assert_ok(hub.post("/api/v1/relay/sync-now", json_body={}), (200,), "sync-now")
    ov = ctx.relay_client.get("/api/v1/mobile/overview")
    _assert_ok(ov, (200,), "mobile overview")
    d = ov.json_data
    assert d["global_metrics"]["total_projects"] == 2
    assert d["global_metrics"]["total_handoffs"] >= 1
    assert any("Pair17 mobile summary" in str(p.get("latest_handoff_summary", "")) for p in d.get("projects", []))
    assert str(ws.project_dir) not in ov.text
    assert str(Path.home()) not in ov.text


def t3_pair_18(ctx: TestContext) -> None:
    """F22 + F21 + F20: Mobile /m PWA unlock & quick-capture survives wp-relay restart and syncs to wp-hub."""
    relay_bin = _require_relay_bin(ctx, "T3-PAIR-18")
    hub_bin = _require_hub_bin(ctx, "T3-PAIR-18")
    ws = ctx.clone_workspace(init_git=False)

    r1 = ManagedProcess.start_relay(relay_bin, ws.relay_data_dir, ctx.config.relay_token)
    ctx.register_cleanup(r1.stop)
    h1 = ManagedProcess.start_hub(
        hub_bin,
        ws.data_dir,
        relay_url=r1.base_url,
        relay_token=ctx.config.relay_token,
        extra_env=_client_env(ws),
    )
    ctx.register_cleanup(h1.stop)

    report = _run_ui_smoke(
        ctx,
        h1.base_url,
        "mobile-relay-pwa",
        relay_url=r1.base_url,
        relay_token=ctx.config.relay_token,
    )
    assert report.get("overflow", False) is False
    before_ov = HttpClient(r1.base_url, default_bearer=ctx.config.relay_token, timeout=ctx.config.timeout_s).get(
        "/api/v1/mobile/overview"
    ).json_data
    captured_titles = [i["title"] for i in before_ov.get("recent_ideas", []) if i.get("title")]
    assert captured_titles, "Expected PWA mobile capture idea before relay restart"
    h1.stop()
    r1.stop()

    r2 = ManagedProcess.start_relay(relay_bin, ws.relay_data_dir, ctx.config.relay_token)
    ctx.register_cleanup(r2.stop)
    h2 = ManagedProcess.start_hub(
        hub_bin,
        ws.data_dir,
        relay_url=r2.base_url,
        relay_token=ctx.config.relay_token,
        extra_env=_client_env(ws),
    )
    ctx.register_cleanup(h2.stop)
    hc2 = HttpClient(h2.base_url, timeout=ctx.config.timeout_s)
    _assert_ok(hc2.post("/api/v1/relay/sync-now", json_body={}), (200,), "sync after restart")
    hub_ideas = _unwrap_list(hc2.get("/api/v1/ideas").json_data, "ideas")
    assert any(i.get("title") in captured_titles for i in hub_ideas)


def t3_pair_19(ctx: TestContext) -> None:
    """F19 + F03 + F18: Ctrl+K Command Palette quick-capture persists to backend & renders in compact Desktop UI."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    before_cnt = len(_unwrap_list(hub.get("/api/v1/ideas").json_data, "ideas"))

    r_k = _run_ui_smoke(ctx, hub_url, "desktop-ctrl-k")
    after_cnt = len(_unwrap_list(hub.get("/api/v1/ideas").json_data, "ideas"))
    assert after_cnt >= before_cnt + 1

    r_copy = _run_ui_smoke(ctx, hub_url, "desktop-compact-copy")
    r_views = _run_ui_smoke(ctx, hub_url, "desktop-all-views")
    for rep in (r_k, r_copy, r_views):
        assert rep.get("passed") is True and rep.get("overflow", False) is False


def t3_pair_20(ctx: TestContext) -> None:
    """F18 + F05 + F07: Stalled + completed projects render accurately in Desktop SVG charts & Mobile /m."""
    hub_bin = _require_hub_bin(ctx, "T3-PAIR-20")
    ws = ctx.clone_workspace(init_git=False)
    proc = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws))
    ctx.register_cleanup(proc.stop)
    hub = HttpClient(proc.base_url, timeout=ctx.config.timeout_s)

    _assert_ok(hub.put("/api/v1/settings", json_body={"stale_days": 1}), (200,), "stale_days=1")
    p_stalled = _create_project(hub, "Pair20 Stalled", local_path=str(ws.project_dir), status="in_progress")
    _backdate_project_activity(ws.data_dir, p_stalled["id"], days_ago=4.0)
    p_done = _create_project(hub, "Pair20 Done", status="completed")

    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=proc.base_url) as mcp:
        mcp.initialize()
        mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": p_done["slug"],
                "summary_lines": ["Done line 1", "Done line 2", "Done line 3"],
                "client_source": "antigravity",
            },
        )

    assert hub.get("/api/v1/analytics/global").json_data["stalled_projects"] >= 1
    r_svg = _run_ui_smoke(ctx, proc.base_url, "desktop-svg-charts")
    r_mob = _run_ui_smoke(ctx, proc.base_url, "mobile-hub")
    assert r_svg.get("passed") is True and r_svg.get("overflow", False) is False
    assert r_mob.get("passed") is True and r_mob.get("overflow", False) is False


def t3_pair_21(ctx: TestContext) -> None:
    """F16 + F13 + F14: Streamable HTTP /mcp handoff_update -> SSE & get_project_context -> HTTP /slim reduction."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    proj = _create_project(hub, "Pair21 HTTP MCP Slim", local_path=str(ws.project_dir))

    mc = ctx.mcp_http_client()
    mc.initialize()
    with hub.subscribe_sse("/api/v1/events", timeout=8.0) as sse:
        for i in range(8):
            mc.call_tool_json(
                "handoff_update",
                {
                    "project_slug_or_path": proj["slug"],
                    "summary_lines": [f"HTTP_MCP_{i}_A", f"HTTP_MCP_{i}_B", f"HTTP_MCP_{i}_C"],
                    "client_source": "cindy",
                },
            )
        sse.wait_for(event_name="handoff_created", predicate=lambda e: proj["id"] in e.data, timeout=5.0)

    before = mc.call_tool_json("get_project_context", {"project_slug_or_path": proj["slug"]})
    before_tokens = int(before["context_budget"]["est_tokens"])

    _assert_ok(
        hub.post(f"/api/v1/projects/{proj['id']}/slim", json_body={"keep_last_n": 2}),
        (200,),
        "slim",
    )
    after = mc.call_tool_json("get_project_context", {"project_slug_or_path": proj["slug"]})
    assert int(after["context_budget"]["est_tokens"]) < before_tokens


def t3_pair_22(ctx: TestContext) -> None:
    """F16 + F01 + F02: wp-mcp offline WAL fallback under bait proxy env -> Hub restart exposes offline writes."""
    hub_bin = _require_hub_bin(ctx, "T3-PAIR-22")
    ws = ctx.clone_workspace(init_git=False)
    p1 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws))
    ctx.register_cleanup(p1.stop)
    proj = _create_project(HttpClient(p1.base_url, timeout=ctx.config.timeout_s), "Pair22 Offline WAL")
    p1.stop()

    bait_env = {"HTTP_PROXY": "http://127.0.0.1:1", "OPENAI_BASE_URL": "http://127.0.0.1:1"}
    with ctx.mcp_stdio_client(data_dir=ws.data_dir, offline_hub=True, extra_env=bait_env) as mcp:
        mcp.initialize()
        mcp.call_tool_json("capture_idea", {"title": "Pair22 Offline Idea"})
        mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": ["Offline H1", "Offline H2", "Offline H3"],
                "client_source": "codex",
            },
        )
        pctx = mcp.call_tool_json("get_project_context", {"project_slug_or_path": proj["slug"]})
        assert len(pctx.get("recent_handoffs", [])) >= 1
        hits = mcp.call_tool_json("search_memory", {"query": "Pair22 Offline"})
        assert len(hits.get("hits", [])) >= 1
        assert mcp.stdout_violations == []
        assert not any("sqlite_busy" in ln.lower() for ln in mcp.stderr_lines)

    p2 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws))
    ctx.register_cleanup(p2.stop)
    h2 = HttpClient(p2.base_url, timeout=ctx.config.timeout_s)
    ideas = _unwrap_list(h2.get("/api/v1/ideas").json_data, "ideas")
    assert any(i.get("title") == "Pair22 Offline Idea" for i in ideas)
    rev = h2.get(f"/api/v1/projects/{proj['id']}/review").json_data
    assert len(rev.get("recent_handoffs", [])) >= 1


def t3_pair_23(ctx: TestContext) -> None:
    """F06 + F13 + F09: Handoff update (t3) + T3 export target sync + capsule + open-dir."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    t3_target = ws.t3_dir / "export_target"
    _assert_ok(hub.put("/api/v1/settings", json_body={"t3_export_dir": str(t3_target)}), (200,), "t3_export_dir")
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# Pair23 T3 Rule\n"}), (200,), "rules")

    proj = _create_project(
        hub,
        "Pair23 T3 Proj",
        local_path=str(ws.project_dir),
        quick_commands=[{"label": "Test", "command": "cargo test"}],
    )
    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
        mcp.initialize()
        out = mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": ["T3 summary 1", "T3 summary 2", "T3 summary 3"],
                "next_action": "Paste in T3",
                "client_source": "t3",
            },
        )
    cap_resp = hub.get(f"/api/v1/projects/{proj['id']}/capsule")
    _assert_ok(cap_resp, (200,), "capsule")
    assert cap_resp.json_data["capsule_text"] == out["capsule"]

    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "sync apply")
    assert (t3_target / "work-platform-rules.md").is_file()

    od = hub.post(f"/api/v1/projects/{proj['id']}/open-dir", json_body={})
    _assert_ok(od, (200,), "open-dir")
    assert od.json_data.get("local_path")


def t3_pair_24(ctx: TestContext) -> None:
    """F02 + F20 + F23: Ephemeral CPA/LLM canary listener + bait proxy vars verify zero outbound leaks."""
    hub_bin = _require_hub_bin(ctx, "T3-PAIR-24")
    relay_bin = _require_relay_bin(ctx, "T3-PAIR-24")
    ws = ctx.clone_workspace(init_git=False)

    claude_settings = ws.claude_dir / "settings.json"
    codex_toml = ws.codex_dir / "config.toml"
    cs_sha, ct_sha = _sha256_file(claude_settings), _sha256_file(codex_toml)

    hits: list[str] = []

    class _Canary(http.server.BaseHTTPRequestHandler):
        def log_message(self, fmt: str, *args: Any) -> None:
            return

        def _hit(self) -> None:
            hits.append(f"{self.command} {self.path}")
            self.send_response(500)
            self.end_headers()

        def do_GET(self) -> None:
            self._hit()

        def do_POST(self) -> None:
            self._hit()

    class _Srv(socketserver.ThreadingMixIn, http.server.HTTPServer):
        daemon_threads = True

    srv = _Srv(("127.0.0.1", 0), _Canary)
    canary_url = f"http://127.0.0.1:{srv.server_address[1]}"
    th = threading.Thread(target=srv.serve_forever, daemon=True)
    th.start()
    try:
        bait = {
            "HTTP_PROXY": canary_url,
            "HTTPS_PROXY": canary_url,
            "OPENAI_BASE_URL": canary_url,
            "ANTHROPIC_BASE_URL": canary_url,
        }
        r_proc = ManagedProcess.start_relay(relay_bin, ws.relay_data_dir, ctx.config.relay_token, extra_env=bait)
        ctx.register_cleanup(r_proc.stop)
        h_env = _client_env(ws)
        h_env.update(bait)
        h_proc = ManagedProcess.start_hub(
            hub_bin,
            ws.data_dir,
            relay_url=r_proc.base_url,
            relay_token=ctx.config.relay_token,
            extra_env=h_env,
        )
        ctx.register_cleanup(h_proc.stop)

        rc = HttpClient(r_proc.base_url, default_bearer=ctx.config.relay_token, timeout=ctx.config.timeout_s)
        hc = HttpClient(h_proc.base_url, timeout=ctx.config.timeout_s)
        _assert_ok(rc.post("/api/v1/webhook/idea", json_body={"title": "Pair24 Canary Idea"}), (201,), "wh")
        _assert_ok(hc.post("/api/v1/relay/sync-now", json_body={}), (200,), "sync")
        _assert_ok(hc.post("/api/v1/sessions/index", json_body={}), (200,), "index")
        proj = _create_project(hc, "Pair24 Canary Proj", local_path=str(ws.project_dir))
        with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=h_proc.base_url, extra_env=bait) as mcp:
            mcp.initialize()
            mcp.call_tool_json(
                "handoff_update",
                {
                    "project_slug_or_path": proj["slug"],
                    "summary_lines": ["Canary 1", "Canary 2", "Canary 3"],
                    "client_source": "codex",
                },
            )
        assert hits == [], f"Unexpected canary requests: {hits}"
        assert _sha256_file(claude_settings) == cs_sha
        assert _sha256_file(codex_toml) == ct_sha
    finally:
        srv.shutdown()
        srv.server_close()


def t3_pair_25(ctx: TestContext) -> None:
    """F20 + F21 + F01: Relay 401 rejection & 429 burst rate-limit preserve Hub sync-now DB consistency."""
    ws = ctx.clone_workspace(init_git=False)
    relay_url = ctx.ensure_relay()
    hub_url = _ensure_sandbox_hub(ctx, ws, relay_url=relay_url, relay_token=ctx.config.relay_token)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    _assert_ok(
        ctx.relay_client.post("/api/v1/webhook/idea", json_body={"title": "Pair25 Valid Idea"}),
        (201,),
        "valid webhook",
    )
    bad = ctx.relay_client.post(
        "/api/v1/webhook/idea",
        json_body={"title": "Pair25 Bad Auth"},
        bearer="bad-token-pair25",
    )
    assert bad.status == 401

    seen_429 = False
    for i in range(180):
        resp = ctx.relay_client.post("/api/v1/webhook/idea", json_body={"title": f"Burst25_{i}"})
        if resp.status == 429:
            seen_429 = True
            break
    assert seen_429, "Expected 429 rate-limit during burst"
    _assert_ok(ctx.relay_client.get("/healthz", use_default_bearer=False), (200,), "healthz after 429")
    _assert_ok(hub.post("/api/v1/relay/sync-now", json_body={}), (200,), "sync after burst")

    ideas = _unwrap_list(hub.get("/api/v1/ideas").json_data, "ideas")
    assert sum(1 for i in ideas if i.get("title") == "Pair25 Valid Idea") == 1
    assert not any(i.get("title") == "Pair25 Bad Auth" for i in ideas)


def t3_pair_26(ctx: TestContext) -> None:
    """F09 + F10 + F17: Corrupted START-only marker aborts targeted sync without breaking other targets or session search."""
    ws = ctx.clone_workspace(init_git=False)
    codex_agents = ws.codex_dir / "AGENTS.md"
    codex_agents.write_text(
        codex_agents.read_text(encoding="utf-8")
        + '\n<!-- WORK_PLATFORM:MANAGED:START scope="global_rules" version="1" -->\n# unclosed\n',
        encoding="utf-8",
    )
    corrupt_sha = _sha256_file(codex_agents)

    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# Pair26 Rule\n- Isolate failure.\n"}), (200,), "rules")

    prev = hub.post("/api/v1/sync/preview", json_body={})
    _assert_ok(prev, (200,), "preview")
    by_id = {t["target_id"]: t["drift_status"] for t in _unwrap_list(prev.json_data, "targets")}
    assert by_id.get("codex_global") == "corrupted_marker"
    assert by_id.get("cindy_global") in ("drifted", "missing_target")

    bad_apply = hub.post("/api/v1/sync/apply", json_body={"target_ids": ["codex_global"]})
    assert bad_apply.status in (400, 409, 422), f"Expected failure on corrupted marker, got {bad_apply.status}"
    assert _sha256_file(codex_agents) == corrupt_sha

    _assert_ok(hub.post("/api/v1/sync/apply", json_body={"target_ids": ["cindy_global"]}), (200,), "apply cindy")
    assert "Isolate failure." in (ws.cindy_dir / "AGENTS.md").read_text(encoding="utf-8")

    _assert_ok(hub.post("/api/v1/sessions/index", json_body={"clients": ["codex"]}), (200,), "index codex")
    hits = _unwrap_list(hub.get("/api/v1/sessions/search?q=codex_zst_search_token").json_data, "hits")
    assert len(hits) >= 1


def t3_pair_27(ctx: TestContext) -> None:
    """F12 + F14 + F04: Git dirty worktree & Context Budget Slimming operate independently."""
    ws = ctx.clone_workspace(init_git=True)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    proj = _create_project(hub, "Pair27 Dirty Slim", local_path=str(ws.project_dir))

    main_rs = ws.project_dir / "src" / "main.rs"
    main_rs.write_text("// keep dirty", encoding="utf-8")

    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
        mcp.initialize()
        for i in range(10):
            mcp.call_tool_json(
                "handoff_update",
                {
                    "project_slug_or_path": proj["slug"],
                    "summary_lines": [f"Pair27_{i:02d}", "Line B", "Line C"],
                    "client_source": "codex",
                },
            )

    _assert_ok(
        hub.post(f"/api/v1/projects/{proj['id']}/slim", json_body={"keep_last_n": 3}),
        (200,),
        "slim",
    )
    assert main_rs.read_text(encoding="utf-8") == "// keep dirty"
    gs = hub.get(f"/api/v1/projects/{proj['id']}/git/status").json_data
    assert gs["dirty"] is True
    if ctx.hub_proc is not None:
        arch = list((ws.data_dir / "projects" / proj["slug"] / "archive").glob("*_archive_*.md"))
        assert arch


def t3_pair_28(ctx: TestContext) -> None:
    """F24 + F02 + F26: CI workflow, scripts & repo pass decoupling and secret scans."""
    root = ctx.config.repo_root
    ci_path = root / ".github" / "workflows" / "ci.yml"
    env_ps1 = root / "scripts" / "env.ps1"
    arch_md = root / "docs" / "ARCHITECTURE.md"
    for p in (ci_path, env_ps1, arch_md):
        assert p.is_file(), f"Missing required file: {p}"

    ci_txt = ci_path.read_text(encoding="utf-8")
    for token in ("windows-latest", "ubuntu-latest", "x86_64-unknown-linux-musl", "cargo fmt", "cargo clippy", "cargo test"):
        assert token in ci_txt, f"ci.yml missing {token!r}"
    ci_low = ci_txt.lower()
    assert ("pnpm" in ci_low or "vite" in ci_low) and ("playwright" in ci_low or "ui_smoke" in ci_low)
    assert "check_decoupling" in ci_low or "secret" in ci_low

    dec_rep = scan_decoupling(root)
    sec_rep = scan_secrets(root, include_fixtures=False)
    assert dec_rep.passed, f"Decoupling violations: {dec_rep.violations[:5]}"
    assert sec_rep.passed, f"Secret violations: {sec_rep.violations[:5]}"

    home_str = str(Path.home())
    for p in (ci_path, env_ps1, arch_md):
        assert home_str not in p.read_text(encoding="utf-8"), f"Personal home path leaked in {p}"


def t3_pair_29(ctx: TestContext) -> None:
    """F26 + F20 + F02: Deploy templates align with live wp-relay endpoints & low RSS/CPU."""
    root = ctx.config.repo_root
    deploy_dir = root / "deploy"
    svc = deploy_dir / "wp-relay.service"
    ngx = deploy_dir / "nginx-wp-relay.conf"
    dep = deploy_dir / "deploy_relay.ps1"
    for p in (svc, ngx, dep):
        assert p.is_file(), f"Missing deploy template: {p}"
        txt = p.read_text(encoding="utf-8")
        assert scan_text_secrets(txt, str(p)) == []
        assert scan_text_decoupling(txt, str(p)) == []

    assert "EnvironmentFile=/etc/wp-relay/relay.env" in svc.read_text(encoding="utf-8")
    ngx_txt = ngx.read_text(encoding="utf-8")
    assert "/healthz" in ngx_txt and "/api/v1/" in ngx_txt

    _assert_ok(ctx.relay_client.get("/healthz", use_default_bearer=False), (200,), "relay /healthz")
    _assert_ok(ctx.relay_client.get("/m", use_default_bearer=False), (200,), "relay /m")
    if ctx.relay_proc is not None:
        fp = measure_process_footprint(ctx.relay_proc.pid, sample_duration_s=0.5)
        assert fp.rss_bytes < 32 * 1024 * 1024, f"Relay RSS {fp.rss_bytes} >= 32 MiB"
        assert fp.cpu_percent < 5.0, f"Relay CPU {fp.cpu_percent}% >= 5%"


def t3_pair_30(ctx: TestContext) -> None:
    """F19 + F09 + F22: Ctrl+K Command Palette flow + Hub-to-Relay sync + Mobile /m view consistency."""
    ws = ctx.clone_workspace(init_git=False)
    relay_url = ctx.ensure_relay()
    hub_url = _ensure_sandbox_hub(ctx, ws, relay_url=relay_url, relay_token=ctx.config.relay_token)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    _create_project(hub, "Pair30 Palette Sync", local_path=str(ws.project_dir), next_action="Verify sync")
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# Pair30 Rule\n"}), (200,), "rules")

    r_k = _run_ui_smoke(ctx, hub_url, "desktop-ctrl-k")
    _assert_ok(hub.post("/api/v1/relay/sync-now", json_body={}), (200,), "sync-now")
    r_mob = _run_ui_smoke(ctx, hub_url, "mobile-hub")
    r_pwa = _run_ui_smoke(
        ctx,
        hub_url,
        "mobile-relay-pwa",
        relay_url=relay_url,
        relay_token=ctx.config.relay_token,
    )
    for rep in (r_k, r_mob, r_pwa):
        assert rep.get("passed") is True
        assert rep.get("overflow", False) is False
        assert rep.get("console_errors") == [] or rep.get("console_errors") == 0
        assert rep.get("page_errors") == [] or rep.get("page_errors") == 0


def get_tests() -> list[TestCase]:
    return [
        TestCase("T3-PAIR-01", 3, "F03", "Idea capture -> incubate -> lifecycle transition & restart WAL/MD persistence", ["hub", "workspace"], t3_pair_01),
        TestCase("T3-PAIR-02", 3, "F03", "MCP capture_idea emits SSE idea_created & updates global analytics counters", ["hub", "mcp", "workspace"], t3_pair_02),
        TestCase("T3-PAIR-03", 3, "F13", "MCP handoff_update updates STATUS/DECISIONS & syncs 15-25 line project blocks", ["hub", "mcp", "workspace"], t3_pair_03),
        TestCase("T3-PAIR-04", 3, "F16", "wp-mcp get_project_context surfaces F12 dirty Git warning aligned with Handoff Capsule", ["hub", "mcp", "workspace", "git"], t3_pair_04),
        TestCase("T3-PAIR-05", 3, "F12", "Git snapshots & WIP rollback feed F05 analytics & F07 Output Review Card", ["hub", "workspace", "git"], t3_pair_05),
        TestCase("T3-PAIR-06", 3, "F07", "Stalled detection -> MCP handoff recovery -> completion -> Output Review & CHANGELOG", ["hub", "mcp", "workspace"], t3_pair_06),
        TestCase("T3-PAIR-07", 3, "F14", "Handoff accumulation -> context-health -> Dry-Run & real slim to archive/", ["hub", "mcp", "workspace"], t3_pair_07),
        TestCase("T3-PAIR-08", 3, "F15", "Promote DECISIONS.md to global rule -> drift preview -> XDT-safe multi-client sync", ["hub", "workspace"], t3_pair_08),
        TestCase("T3-PAIR-09", 3, "F15", "Promote MEMORY.md to SSOT Skill -> shared catalog across projects without mutating source", ["hub", "workspace"], t3_pair_09),
        TestCase("T3-PAIR-10", 3, "F08", "Lossless skill discovery & import -> SSOT rule sync apply & rollback", ["hub", "workspace"], t3_pair_10),
        TestCase("T3-PAIR-11", 3, "F10", "Project-scoped sync/preview & sync/apply detects and repairs tampered project handoff block", ["hub", "mcp", "workspace"], t3_pair_11),
        TestCase("T3-PAIR-12", 3, "F11", "Safe MCP register (0B JSON + Codex/Cindy TOML) + rule sync + independent MCP rollback", ["hub", "workspace"], t3_pair_12),
        TestCase("T3-PAIR-13", 3, "F11", "Register wp-mcp in Antigravity mcp_config.json -> launch from config & capture_idea", ["hub", "mcp", "workspace"], t3_pair_13),
        TestCase("T3-PAIR-14", 3, "F17", "Read-only 4-client session indexing -> unified wp-mcp search_memory & HTTP search", ["hub", "mcp", "workspace"], t3_pair_14),
        TestCase("T3-PAIR-15", 3, "F17", "Indexed client sessions + handoffs aggregate into F05 Global Analytics client_activity", ["hub", "mcp", "workspace"], t3_pair_15),
        TestCase("T3-PAIR-16", 3, "F21", "Webhook idea -> relay/sync-now pull + SSE sync_completed -> incubate & push back", ["hub", "relay", "workspace"], t3_pair_16),
        TestCase("T3-PAIR-17", 3, "F23", "Hub projects/handoffs/analytics push via relay/sync-now to sanitized /api/v1/mobile/overview", ["hub", "mcp", "relay", "workspace"], t3_pair_17),
        TestCase("T3-PAIR-18", 3, "F22", "Mobile /m PWA unlock & quick-capture survives wp-relay restart and syncs to wp-hub", ["hub", "relay", "ui", "playwright", "workspace"], t3_pair_18),
        TestCase("T3-PAIR-19", 3, "F19", "Ctrl+K Command Palette quick-capture persists to backend & renders in compact Desktop UI", ["hub", "ui", "playwright", "workspace"], t3_pair_19),
        TestCase("T3-PAIR-20", 3, "F18", "Stalled + completed projects render accurately in Desktop SVG charts & Mobile /m", ["hub", "ui", "playwright", "workspace"], t3_pair_20),
        TestCase("T3-PAIR-21", 3, "F16", "Streamable HTTP /mcp handoff_update -> SSE & get_project_context -> HTTP /slim reduction", ["hub", "workspace"], t3_pair_21),
        TestCase("T3-PAIR-22", 3, "F16", "wp-mcp offline WAL fallback under bait proxy env -> Hub restart exposes offline writes", ["hub", "mcp", "workspace"], t3_pair_22),
        TestCase("T3-PAIR-23", 3, "F06", "Handoff update (t3) + T3 export target sync + capsule + open-dir", ["hub", "mcp", "workspace"], t3_pair_23),
        TestCase("T3-PAIR-24", 3, "F02", "Ephemeral CPA/LLM canary listener + bait proxy vars verify zero outbound leaks", ["hub", "mcp", "relay", "workspace"], t3_pair_24),
        TestCase("T3-PAIR-25", 3, "F20", "Relay 401 auth rejection & 429 burst rate-limit preserve Hub sync-now DB consistency", ["hub", "relay", "workspace"], t3_pair_25),
        TestCase("T3-PAIR-26", 3, "F09", "Corrupted START-only marker aborts targeted sync without breaking other targets or session search", ["hub", "workspace"], t3_pair_26),
        TestCase("T3-PAIR-27", 3, "F12", "Git dirty worktree & Context Budget Slimming operate independently without altering files", ["hub", "mcp", "workspace", "git"], t3_pair_27),
        TestCase("T3-PAIR-28", 3, "F24", "CI workflow, scripts & repo pass decoupling and secret scans", [], t3_pair_28),
        TestCase("T3-PAIR-29", 3, "F26", "Deploy templates align with live wp-relay endpoints & low RSS/CPU", ["relay"], t3_pair_29),
        TestCase("T3-PAIR-30", 3, "F19", "Ctrl+K Command Palette flow + Hub-to-Relay sync + Mobile /m view consistency", ["hub", "relay", "ui", "playwright", "workspace"], t3_pair_30),
        *__import__("suites").get_tier3_tests(),
    ]
