"""Tier 4 opaque-box E2E tests: 10 real-world scenarios & non-functional audits (T4-SCEN-01..10)."""

from __future__ import annotations

import hashlib
import http.server
import json
import os
import re
import socketserver
import sqlite3
import stat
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
from lib.clients import HttpClient, HttpResponse, McpHttpClient, McpStdioClient
from lib.config import TestCase
from lib.sandbox import ManagedProcess, create_junction, safe_rmtree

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
) -> dict[str, Any]:
    payload: dict[str, Any] = {"title": title}
    if body is not None:
        payload["body"] = body
    if tags is not None:
        payload["tags"] = tags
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

    tmp_dir = Path(tempfile.mkdtemp(prefix="wp_ui_smoke_t4_")).resolve()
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
            timeout=max(45.0, ctx.config.timeout_s * 3.0),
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
# Tier 4 Real-World Scenarios & Non-Functional Audits (10 tests)
# ===========================================================================


def t4_scen_01(ctx: TestContext) -> None:
    """Multi-client handoff relay: Antigravity -> Codex -> Cindy -> T3 capsule."""
    ws = ctx.clone_workspace(init_git=True)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    _assert_ok(
        hub.put("/api/v1/settings", json_body={"t3_export_dir": str(ws.t3_dir / "export_target")}),
        (200,),
        "set t3_export_dir",
    )
    proj = _create_project(
        hub,
        "Multi Client Relay",
        local_path=str(ws.project_dir),
        quick_commands=[{"label": "Test", "command": "cargo test"}],
    )

    # Antigravity stage
    (ws.project_dir / "src" / "main.rs").write_text('fn main() { println!("ag stage"); }\n', encoding="utf-8")
    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
        mcp.initialize()
        mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": [
                    "Antigravity implemented base entrypoint",
                    "Prepared WAL storage bindings",
                    "Pending Codex verification",
                ],
                "next_action": "Codex tests",
                "decision": "Keep WAL",
                "client_source": "antigravity",
            },
        )
        assert mcp.stdout_violations == []

    if ctx.hub_proc is not None:
        pdir = ws.data_dir / "projects" / proj["slug"]
        assert "Antigravity implemented base entrypoint" in (pdir / "STATUS.md").read_text(encoding="utf-8")
        assert "Keep WAL" in (pdir / "DECISIONS.md").read_text(encoding="utf-8")

    for rel, hdr in (
        ("GEMINI.md", "# Project GEMINI Rules"),
        ("AGENTS.md", "# Project AGENTS Rules"),
        (".agents/rules/work-platform.md", None),
    ):
        fpath = ws.project_dir / rel
        assert fpath.is_file(), f"Missing {fpath}"
        before, inner, after = _split_managed_block(fpath.read_text(encoding="utf-8"))
        assert 15 <= len(inner) <= 25
        if hdr:
            assert hdr in (before + after) and "Keep hand-written lines intact." in (before + after)

    # Codex stage
    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
        mcp.initialize()
        codex_ctx = mcp.call_tool_json("get_project_context", {"project_slug_or_path": proj["slug"]})
        assert codex_ctx["git_uncommitted_warning"]["dirty"] is True
        assert codex_ctx["pending_next_action"] == "Codex tests"

        git = ctx.git_helper()
        git.add_all()
        git.commit("feat: antigravity stage")

        mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": [
                    "Codex committed baseline changes",
                    "Verified clean git working tree",
                    "Handed over to Cindy review",
                ],
                "next_action": "Cindy check",
                "client_source": "codex",
            },
        )

    # Cindy stage via Streamable HTTP /mcp
    mc_http = McpHttpClient(hub_url, timeout=ctx.config.timeout_s)
    mc_http.initialize()
    cindy_ctx = mc_http.call_tool_json("get_project_context", {"project_slug_or_path": proj["slug"]})
    assert cindy_ctx["git_uncommitted_warning"]["dirty"] is False
    mc_http.call_tool_json(
        "handoff_update",
        {
            "project_slug_or_path": proj["slug"],
            "summary_lines": [
                "Cindy verified cross-client spec parity",
                "Confirmed XDT marker safety",
                "Ready for T3 web paste",
            ],
            "next_action": "T3 web handoff",
            "client_source": "cindy",
        },
    )

    # T3 capsule stage
    cap = hub.get(f"/api/v1/projects/{proj['id']}/capsule")
    _assert_ok(cap, (200,), "t3 capsule")
    cap_txt = cap.json_data["capsule_text"]
    assert len(cap_txt) <= 2500 and len(cap_txt.splitlines()) <= 35
    assert "T3 web handoff" in cap_txt
    assert "Cindy verified cross-client spec parity" in cap_txt
    assert scan_text_secrets(cap_txt, "t4_scen_01_capsule") == []

    ana = hub.get(f"/api/v1/projects/{proj['id']}/analytics").json_data
    assert ana["total_handoffs"] == 3
    dist = {c["client_source"]: c["handoffs"] for c in ana.get("client_distribution", [])}
    assert dist.get("antigravity") == 1 and dist.get("codex") == 1 and dist.get("cindy") == 1


def t4_scen_02(ctx: TestContext) -> None:
    """Mobile PWA + webhook -> wp-relay -> wp-hub sync -> incubate -> /m reflection."""
    ws = ctx.clone_workspace(init_git=False)
    relay_url = ctx.ensure_relay()
    hub_url = _ensure_sandbox_hub(ctx, ws, relay_url=relay_url, relay_token=ctx.config.relay_token)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    unauth = ctx.relay_client.post(
        "/api/v1/webhook/idea",
        json_body={"title": "Rejected Unauth"},
        use_default_bearer=False,
    )
    assert unauth.status == 401

    wh1 = ctx.relay_client.post(
        "/api/v1/webhook/idea",
        json_body={"title": "Mobile Webhook Idea #1", "tags": ["webhook"]},
    )
    _assert_ok(wh1, (201,), "webhook #1")
    seq1 = int(wh1.json_data["seq"])
    assert seq1 >= 1

    wh2 = ctx.relay_client.post(
        "/api/v1/webhook/idea",
        json_body={"title": "Mobile Webhook Idea #2", "tags": ["webhook"]},
    )
    _assert_ok(wh2, (201,), "webhook #2")
    assert int(wh2.json_data["seq"]) > seq1

    r_pwa = _run_ui_smoke(
        ctx,
        hub_url,
        "mobile-relay-pwa",
        relay_url=relay_url,
        relay_token=ctx.config.relay_token,
    )
    assert r_pwa.get("passed") is True and r_pwa.get("overflow", False) is False

    with hub.subscribe_sse("/api/v1/events", timeout=8.0) as sse:
        _assert_ok(hub.post("/api/v1/relay/sync-now", json_body={}), (200,), "pull remote ideas")
        sse.wait_for(event_name="sync_completed", timeout=5.0)

    ideas = _unwrap_list(hub.get("/api/v1/ideas").json_data, "ideas")
    idea1 = next((i for i in ideas if i.get("title") == "Mobile Webhook Idea #1"), None)
    assert idea1 is not None, f"Webhook idea missing from Hub: {ideas!r}"
    assert len(ideas) >= 2, "Expected both webhook and PWA-captured ideas in Hub"

    _assert_ok(
        hub.post(
            f"/api/v1/ideas/{idea1['id']}/incubate",
            json_body={
                "name": "Mobile Incubated Proj",
                "local_path": str(ws.project_dir),
                "next_action": "Verify on mobile",
            },
        ),
        (200, 201),
        "incubate mobile idea",
    )
    _assert_ok(hub.post("/api/v1/relay/sync-now", json_body={}), (200,), "push project snapshot")

    ov = ctx.relay_client.get("/api/v1/mobile/overview")
    _assert_ok(ov, (200,), "overview after incubate")
    d = ov.json_data
    assert any(p.get("name") == "Mobile Incubated Proj" for p in d.get("projects", []))
    assert d["global_metrics"]["total_projects"] >= 1
    assert str(ws.project_dir) not in ov.text
    assert str(Path.home()) not in ov.text

    r_ov = _run_ui_smoke(
        ctx,
        hub_url,
        "mobile-overflow",
        relay_url=relay_url,
        relay_token=ctx.config.relay_token,
    )
    assert r_ov.get("overflow", False) is False


def t4_scen_03(ctx: TestContext) -> None:
    """Anti-stagnation recovery: Stalled -> 5-sec resume -> handoff -> Output Review & CHANGELOG.md."""
    hub_bin = _require_hub_bin(ctx, "T4-SCEN-03")
    ws = ctx.clone_workspace(init_git=True)
    proc = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws))
    ctx.register_cleanup(proc.stop)
    hub = HttpClient(proc.base_url, timeout=ctx.config.timeout_s)

    _assert_ok(hub.put("/api/v1/settings", json_body={"stale_days": 3}), (200,), "stale_days=3")
    proj = _create_project(
        hub,
        "Stagnation Recovery Proj",
        local_path=str(ws.project_dir),
        status="in_progress",
        next_action="Resume feature",
    )
    _backdate_project_activity(ws.data_dir, proj["id"], days_ago=6.0)

    listed = _unwrap_list(hub.get("/api/v1/projects").json_data, "projects")
    assert next(p for p in listed if p["id"] == proj["id"])["stalled"] is True
    assert hub.get("/api/v1/analytics/global").json_data["stalled_projects"] >= 1

    # 5-second resume flow
    cap = hub.get(f"/api/v1/projects/{proj['id']}/capsule")
    _assert_ok(cap, (200,), "resume capsule")
    assert "Resume feature" in cap.json_data["capsule_text"]
    od = hub.post(f"/api/v1/projects/{proj['id']}/open-dir", json_body={})
    _assert_ok(od, (200,), "open-dir")

    (ws.project_dir / "src" / "main.rs").write_text('fn main() { println!("resumed"); }\n', encoding="utf-8")
    _assert_ok(hub.post(f"/api/v1/projects/{proj['id']}/git/snapshot", json_body={}), (200, 201), "git snapshot")

    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=proc.base_url) as mcp:
        mcp.initialize()
        mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": proj["slug"],
                "summary_lines": [
                    "Resumed stalled implementation",
                    "Captured git diff snapshot",
                    "Ready to mark completed",
                ],
                "next_action": "Ship changelog",
                "client_source": "codex",
            },
        )

    listed2 = _unwrap_list(hub.get("/api/v1/projects").json_data, "projects")
    assert next(p for p in listed2 if p["id"] == proj["id"])["stalled"] is False
    assert hub.get("/api/v1/analytics/global").json_data["stalled_projects"] == 0

    _assert_ok(hub.patch(f"/api/v1/projects/{proj['id']}", json_body={"status": "completed"}), (200,), "complete")
    rev = hub.get(f"/api/v1/projects/{proj['id']}/review").json_data
    assert rev["project"]["status"] == "completed"
    assert len(rev.get("status_transitions", [])) >= 1
    assert len(rev.get("git_snapshots", [])) >= 1
    assert len(rev.get("recent_handoffs", [])) >= 1

    ch = hub.post(f"/api/v1/projects/{proj['id']}/changelog", json_body={})
    _assert_ok(ch, (200,), "export changelog")
    ch_path = ws.data_dir / "projects" / proj["slug"] / "CHANGELOG.md"
    assert ch_path.is_file() and ch_path.stat().st_size > 0

    _backdate_project_activity(ws.data_dir, proj["id"], days_ago=35.0)
    listed3 = _unwrap_list(hub.get("/api/v1/projects").json_data, "projects")
    assert next(p for p in listed3 if p["id"] == proj["id"])["stalled"] is False


def t4_scen_04(ctx: TestContext) -> None:
    """Context bloat slimming + cross-project knowledge compounding (promote -> SSOT -> client sync)."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    cg_orig = (ws.cindy_global_dir / "AGENTS.md").read_text(encoding="utf-8")
    assert len(cg_orig.splitlines()) == 180

    alpha = _create_project(hub, "Compounding Alpha", local_path=str(ws.project_dir))
    beta = _create_project(hub, "Compounding Beta")

    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
        mcp.initialize()
        for i in range(18):
            mcp.call_tool_json(
                "handoff_update",
                {
                    "project_slug_or_path": alpha["slug"],
                    "summary_lines": [
                        f"BLOAT_T4_{i:02d} 中文上下文记录",
                        f"Detail item {i} alpha",
                        f"Detail item {i} beta",
                    ],
                    "next_action": "Slim & Promote",
                    "decision": f"Decision #{i}: keep WAL deterministic" if i % 4 == 0 else None,
                    "client_source": "codex",
                },
            )

        health = hub.get(f"/api/v1/projects/{alpha['id']}/context-health").json_data
        before_tokens = int(health["est_tokens"])
        assert before_tokens > 0

        dry = hub.post(
            f"/api/v1/projects/{alpha['id']}/slim",
            json_body={"dry_run": True, "keep_last_n": 4},
        )
        _assert_ok(dry, (200,), "dry slim")
        if ctx.hub_proc is not None:
            arch_dir = ws.data_dir / "projects" / alpha["slug"] / "archive"
            assert not (arch_dir.is_dir() and list(arch_dir.glob("*_archive_*.md")))

        real = hub.post(
            f"/api/v1/projects/{alpha['id']}/slim",
            json_body={"dry_run": False, "keep_last_n": 4},
        )
        _assert_ok(real, (200,), "real slim")
        assert int(real.json_data["after_tokens"]) < before_tokens

        if ctx.hub_proc is not None:
            arch_files = list((ws.data_dir / "projects" / alpha["slug"] / "archive").glob("*_archive_*.md"))
            assert arch_files
            archived_text = "\n".join(f.read_text(encoding="utf-8") for f in arch_files)
            for i in range(14):
                assert f"BLOAT_T4_{i:02d}" in archived_text

        pctx = mcp.call_tool_json("get_project_context", {"project_slug_or_path": alpha["slug"]})
        assert pctx["pending_next_action"] == "Slim & Promote"
        assert "BLOAT_T4_17" in pctx.get("status_md", "")

    dec_before = (
        (ws.data_dir / "projects" / alpha["slug"] / "DECISIONS.md").read_text(encoding="utf-8")
        if ctx.hub_proc is not None
        else ""
    )
    mem_before = (
        (ws.data_dir / "projects" / alpha["slug"] / "MEMORY.md").read_text(encoding="utf-8")
        if ctx.hub_proc is not None
        else ""
    )

    _assert_ok(
        hub.post(
            f"/api/v1/projects/{alpha['id']}/promote",
            json_body={
                "source_file": "decisions",
                "entry_text": "Always keep WAL deterministic across clients",
                "target_kind": "global_rule",
                "title": "WAL Determinism",
            },
        ),
        (200, 201),
        "promote rule",
    )
    _assert_ok(
        hub.post(
            f"/api/v1/projects/{alpha['id']}/promote",
            json_body={
                "source_file": "memory",
                "entry_text": "Slim context cleanly without dropping archived milestones.",
                "target_kind": "skill",
                "skill_name": "compounded-rule-skill",
                "title": "Compounded Rule Skill",
            },
        ),
        (200, 201),
        "promote skill",
    )

    assert "Always keep WAL deterministic across clients" in hub.get("/api/v1/rules").json_data["content"]
    assert any(s["name"] == "compounded-rule-skill" for s in _unwrap_list(hub.get("/api/v1/skills").json_data, "skills"))
    assert beta["id"] != alpha["id"]

    if ctx.hub_proc is not None:
        assert (ws.data_dir / "ssot" / "skills" / "compounded-rule-skill" / "SKILL.md").is_file()
        assert "Always keep WAL deterministic" in (ws.data_dir / "ssot" / "global_rules.md").read_text(encoding="utf-8")
        assert (ws.data_dir / "projects" / alpha["slug"] / "DECISIONS.md").read_text(encoding="utf-8") == dec_before
        assert (ws.data_dir / "projects" / alpha["slug"] / "MEMORY.md").read_text(encoding="utf-8") == mem_before

    prev = hub.post("/api/v1/sync/preview", json_body={})
    assert any(t["drift_status"] in ("drifted", "missing_target") for t in _unwrap_list(prev.json_data, "targets"))
    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "distribute promoted rule")

    assert _sha256_file(ws.cindy_dir / "AGENTS.md.xdt-managed") == EMPTY_SHA256
    assert _sha256_file(ws.cindy_global_dir / "AGENTS.md.xdt-managed") == EMPTY_SHA256
    before, _, after = _split_managed_block((ws.cindy_global_dir / "AGENTS.md").read_text(encoding="utf-8"))
    assert cg_orig in (before + after)


def t4_scen_05(ctx: TestContext) -> None:
    """Drift detection, Dry-Run, Rollback & Git WIP crash-recovery."""
    ws = ctx.clone_workspace(init_git=True)
    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# Scen05 SSOT\n- Clean baseline.\n"}), (200,), "rules")
    _assert_ok(hub.post("/api/v1/sync/apply", json_body={}), (200,), "baseline apply")

    codex_agents = ws.codex_dir / "AGENTS.md"
    cindy_agents = ws.cindy_dir / "AGENTS.md"
    cindy_valid_bytes = cindy_agents.read_bytes()

    codex_agents.write_text(
        codex_agents.read_text(encoding="utf-8").replace("Clean baseline.", "DRIFT_SCEN05"),
        encoding="utf-8",
    )
    cindy_agents.write_text(
        "# Cindy User Header\n<!-- WORK_PLATFORM:MANAGED:START scope=\"global_rules\" version=\"1\" -->\n# broken\n",
        encoding="utf-8",
    )
    codex_tamper_sha = _sha256_file(codex_agents)
    cindy_corrupt_sha = _sha256_file(cindy_agents)

    prev = hub.post("/api/v1/sync/preview", json_body={})
    _assert_ok(prev, (200,), "preview")
    assert _sha256_file(codex_agents) == codex_tamper_sha
    assert _sha256_file(cindy_agents) == cindy_corrupt_sha
    targets = {t["target_id"]: t for t in _unwrap_list(prev.json_data, "targets")}
    assert targets["codex_global"]["drift_status"] == "drifted"
    assert "DRIFT_SCEN05" in targets["codex_global"]["unified_diff"]
    assert targets["cindy_global"]["drift_status"] == "corrupted_marker"

    aborted = hub.post("/api/v1/sync/apply", json_body={"target_ids": ["cindy_global"]})
    assert aborted.status in (400, 409, 422)
    assert _sha256_file(cindy_agents) == cindy_corrupt_sha

    cindy_agents.write_bytes(cindy_valid_bytes)
    pre_apply_codex_bytes = codex_agents.read_bytes()
    app = hub.post("/api/v1/sync/apply", json_body={})
    _assert_ok(app, (200,), "apply after restore")
    assert codex_agents.read_bytes() != pre_apply_codex_bytes

    _assert_ok(
        hub.post("/api/v1/sync/rollback", json_body={"backup_id": app.json_data["backup_id"]}),
        (200,),
        "rollback sync",
    )
    assert codex_agents.read_bytes() == pre_apply_codex_bytes

    # Git WIP crash-recovery
    proj = _create_project(hub, "Scen05 WIP Recovery", local_path=str(ws.project_dir))
    main_rs = ws.project_dir / "src" / "main.rs"
    wip_keep = ws.project_dir / "wip_keep.txt"
    main_rs.write_text("// wip checkpoint\n", encoding="utf-8")
    wip_keep.write_text("wip_keep_payload\n", encoding="utf-8")
    _assert_ok(hub.post(f"/api/v1/projects/{proj['id']}/git/wip", json_body={"message": "scen05 wip"}), (200, 201), "git wip")

    main_rs.write_text("// CRASH CORRUPTED\n", encoding="utf-8")
    crash_junk = ws.project_dir / "crash_junk.txt"
    crash_junk.write_text("junk\n", encoding="utf-8")

    _assert_ok(
        hub.post(f"/api/v1/projects/{proj['id']}/git/wip-rollback", json_body={"clean_extra_untracked": True}),
        (200,),
        "git wip rollback",
    )
    assert main_rs.read_text(encoding="utf-8") == "// wip checkpoint\n"
    assert wip_keep.read_text(encoding="utf-8") == "wip_keep_payload\n"
    assert not crash_junk.exists()


def t4_scen_06(ctx: TestContext) -> None:
    """Safe MCP register/rollback across 0-byte mcp_config.json & commented config.toml."""
    ws = ctx.clone_workspace(init_git=False)
    ag_cfg = ws.antigravity_dir / "config" / "mcp_config.json"
    ag_cfg.write_bytes((ws.antigravity_dir / "config" / "mcp_config_empty.json").read_bytes())
    assert _sha256_file(ag_cfg) == EMPTY_SHA256

    codex_toml = ws.codex_dir / "config.toml"
    cindy_toml = ws.cindy_dir / "config.toml"
    claude_settings = ws.claude_dir / "settings.json"
    codex_sha, cindy_sha, claude_sha = (
        _sha256_file(codex_toml),
        _sha256_file(cindy_toml),
        _sha256_file(claude_settings),
    )

    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    reg = hub.post(
        "/api/v1/mcp/register",
        json_body={
            "clients": ["antigravity", "codex", "cindy"],
            "command_path": str(ctx.config.mcp_bin),
        },
    )
    _assert_ok(reg, (200,), "mcp register")

    ag_parsed = json.loads(ag_cfg.read_text(encoding="utf-8"))
    assert "work-platform" in ag_parsed.get("mcpServers", {})

    codex_raw = codex_toml.read_text(encoding="utf-8")
    assert "# Codex synthetic config" in codex_raw
    codex_parsed = tomllib.loads(codex_raw)
    for tbl in ("model_providers", "plugins", "projects", "mcp_servers"):
        assert tbl in codex_parsed
    assert "work-platform" in codex_parsed["mcp_servers"]

    cindy_parsed = tomllib.loads(cindy_toml.read_text(encoding="utf-8"))
    assert "plugins" in cindy_parsed and "work-platform" in cindy_parsed.get("mcp_servers", {})
    assert _sha256_file(claude_settings) == claude_sha

    entry = codex_parsed["mcp_servers"]["work-platform"]
    cmd = [entry["command"], *list(entry.get("args", []))]
    if "--data-dir" not in cmd:
        cmd.extend(["--data-dir", str(ws.data_dir)])
    env = dict(os.environ)
    env["WP_DATA_DIR"] = str(ws.data_dir)
    env["WP_HUB_URL"] = hub_url
    with McpStdioClient(cmd, env=env, timeout=ctx.config.timeout_s) as mcp:
        mcp.initialize()
        cap = mcp.call_tool_json("capture_idea", {"title": "Scen06 From Codex TOML"})
        assert cap.get("idea_id")
        assert mcp.stdout_violations == []

    _assert_ok(
        hub.post("/api/v1/mcp/rollback", json_body={"backup_id": reg.json_data["backup_id"]}),
        (200,),
        "mcp rollback",
    )
    assert ag_cfg.stat().st_size == 0 and _sha256_file(ag_cfg) == EMPTY_SHA256
    assert _sha256_file(codex_toml) == codex_sha
    assert _sha256_file(cindy_toml) == cindy_sha


def t4_scen_07(ctx: TestContext) -> None:
    """Multi-format read-only session archiving + global FTS5 search + wp-mcp offline WAL fallback."""
    hub_bin = _require_hub_bin(ctx, "T4-SCEN-07")
    ws = ctx.clone_workspace(init_git=False)

    ag_db = ws.antigravity_dir / "antigravity" / "conversation_summaries.db"
    os.chmod(ag_db, stat.S_IREAD)
    ctx.register_cleanup(lambda: os.chmod(ag_db, stat.S_IWRITE | stat.S_IREAD) if ag_db.exists() else None)

    watched = [
        ws.codex_dir / "sessions" / "2026" / "11" / "25" / "rollout-2026-11-25T10-00-00-00000000-0000-0000-0000-000000000001.jsonl.zst",
        ws.cindy_dir / "sessions" / "2026" / "11" / "25" / "rollout-2026-11-25T10-05-00-00000000-0000-0000-0000-000000000002.jsonl",
        ag_db,
        ws.antigravity_dir / "antigravity" / "brain" / "11111111-1111-1111-1111-111111111111" / "task.md",
        ws.claude_dir / "projects" / "D--synthetic-proj" / "session-001.jsonl",
    ]
    before = {str(p): (_sha256_file(p), p.lstat().st_mtime_ns) for p in watched}

    p1 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws))
    ctx.register_cleanup(p1.stop)
    h1 = HttpClient(p1.base_url, timeout=ctx.config.timeout_s)
    _assert_ok(h1.post("/api/v1/sessions/index", json_body={}), (200,), "index all sessions")

    markers = (
        "codex_zst_search_token",
        "cindy_jsonl_search_token",
        "synthetic_ag_token",
        "ag_brain_marker",
        "claude_session_search_token",
    )
    for kw in markers:
        extra = "&client=cindy" if kw == "cindy_jsonl_search_token" else ""
        hits = _unwrap_list(h1.get(f"/api/v1/sessions/search?q={quote(kw)}{extra}").json_data, "hits")
        assert len(hits) >= 1, f"Missing session search hit for {kw}"

    for p in watched:
        assert (_sha256_file(p), p.lstat().st_mtime_ns) == before[str(p)]
    for suffix in ("-wal", "-shm", "-journal"):
        assert not ag_db.with_name(ag_db.name + suffix).exists()

    p1.stop()

    with ctx.mcp_stdio_client(data_dir=ws.data_dir, offline_hub=True) as mcp:
        mcp.initialize()
        sess_res = mcp.call_tool_json("search_memory", {"query": "codex_zst_search_token", "scope": "sessions"})
        assert len(sess_res.get("hits", [])) >= 1
        cap = mcp.call_tool_json("capture_idea", {"title": "Offline WAL T4"})
        assert cap.get("idea_id")
        assert mcp.stdout_violations == []

    p2 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=_client_env(ws))
    ctx.register_cleanup(p2.stop)
    h2 = HttpClient(p2.base_url, timeout=ctx.config.timeout_s)
    ideas = _unwrap_list(h2.get("/api/v1/ideas").json_data, "ideas")
    assert any(i.get("title") == "Offline WAL T4" for i in ideas)


def t4_scen_08(ctx: TestContext) -> None:
    """Windows NTFS junction skill dedup & nested multi-skill repo lossless import."""
    ws = ctx.clone_workspace(init_git=False)

    junction_path = ws.hermes_dir / "skills" / "shared-skill-alpha"
    assert (junction_path / "SKILL.md").is_file()

    broken_target = ws.root / "deleted_skill_target"
    broken_target.mkdir(parents=True, exist_ok=True)
    broken_link = ws.hermes_dir / "skills" / "broken-link"
    create_junction(broken_link, broken_target)
    safe_rmtree(broken_target)

    watched_skills = [
        ws.antigravity_dir / "config" / "skills" / "sample-ag-skill" / "SKILL.md",
        ws.cindy_dir / "skills" / "cindy-sample" / "SKILL.md",
        ws.agents_hub_dir / "skills" / "shared-skill-alpha" / "SKILL.md",
    ] + sorted((ws.claude_dir / "skills").rglob("SKILL.md"))
    before_hashes = {str(p): _sha256_file(p) for p in watched_skills}

    hub_url = _ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    disc = _unwrap_list(hub.post("/api/v1/skills/discover", json_body={}).json_data, "skills")
    alpha = [s for s in disc if s.get("name") == "shared-skill-alpha"]
    assert len(alpha) == 1 and alpha[0]["is_junction"] is False
    assert Path(alpha[0]["canonical_path"]).resolve() == (ws.agents_hub_dir / "skills" / "shared-skill-alpha").resolve()

    names = {s.get("name") for s in disc}
    assert {"sample-ag-skill", "cindy-sample", "shared-skill-alpha", "skill-a", "skill-b"} <= names
    assert ".codex-system-skills.marker" not in names

    valid_paths = [s["canonical_path"] for s in disc if s.get("canonical_path")]
    _assert_ok(hub.post("/api/v1/skills/import", json_body={"canonical_paths": valid_paths}), (200,), "import skills")

    catalog_names = {s.get("name") for s in _unwrap_list(hub.get("/api/v1/skills").json_data, "skills")}
    assert {"sample-ag-skill", "cindy-sample", "shared-skill-alpha", "skill-a", "skill-b"} <= catalog_names

    if ctx.hub_proc is not None:
        for req_name in ("sample-ag-skill", "cindy-sample", "shared-skill-alpha", "skill-a", "skill-b"):
            assert (ws.data_dir / "ssot" / "skills" / req_name / "SKILL.md").is_file()

    for p in watched_skills:
        assert _sha256_file(p) == before_hashes[str(p)], f"Source skill mutated: {p}"


def t4_scen_09(ctx: TestContext) -> None:
    """Playwright Desktop (1440x900) & Mobile (390x844) full UI smoke + Ctrl+K + SVG chart checks."""
    ws = ctx.clone_workspace(init_git=False)
    relay_url = ctx.ensure_relay()
    hub_url = _ensure_sandbox_hub(ctx, ws, relay_url=relay_url, relay_token=ctx.config.relay_token)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    _create_idea(hub, "Scen09 Desktop Idea", tags=["ui"])
    p_active = _create_project(
        hub,
        "Scen09 Active Proj",
        local_path=str(ws.project_dir),
        next_action="Verify charts",
        status="in_progress",
        quick_commands=[{"label": "Test", "command": "cargo test"}],
    )
    _create_project(hub, "Scen09 Done Proj", status="completed")
    _assert_ok(hub.put("/api/v1/rules", json_body={"content": "# Scen09 Rule\n"}), (200,), "rules")
    _assert_ok(hub.post("/api/v1/sessions/index", json_body={}), (200,), "sessions index")

    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
        mcp.initialize()
        mcp.call_tool_json(
            "handoff_update",
            {
                "project_slug_or_path": p_active["slug"],
                "summary_lines": ["Scen09 UI seeding", "Populated handoff series", "Ready for Playwright"],
                "client_source": "codex",
            },
        )

    _assert_ok(hub.post("/api/v1/relay/sync-now", json_body={}), (200,), "relay sync-now")

    report = _run_ui_smoke(
        ctx,
        hub_url,
        "all",
        relay_url=relay_url,
        relay_token=ctx.config.relay_token,
    )
    assert report.get("passed") is True
    assert report.get("overflow", False) is False
    assert int(report.get("svg_count", 0)) >= 1
    assert report.get("actions", {}).get("ctrl_k_idea_captured") is True
    assert len(report.get("views_checked", [])) >= 4


def t4_scen_10(ctx: TestContext) -> None:
    """Non-functional audit: RSS/CPU footprint (< 25 MB), decoupling, secret scan, CI/deploy/docs checks."""
    root = ctx.config.repo_root
    dec_rep = scan_decoupling(root)
    sec_rep = scan_secrets(root, include_fixtures=False)
    assert dec_rep.passed, f"Decoupling audit failed: {dec_rep.violations[:10]}"
    assert sec_rep.passed, f"Secret scan failed: {sec_rep.violations[:10]}"

    required_files = [
        root / ".github" / "workflows" / "ci.yml",
        root / "docs" / "ARCHITECTURE.md",
        root / "README.md",
        root / "scripts" / "env.ps1",
        root / "scripts" / "check_decoupling.py",
        root / "scripts" / "measure_rss.ps1",
        root / "deploy" / "wp-relay.service",
        root / "deploy" / "nginx-wp-relay.conf",
        root / "deploy" / "deploy_relay.ps1",
    ]
    for fpath in required_files:
        assert fpath.is_file(), f"Missing required project artifact: {fpath}"
        txt = fpath.read_text(encoding="utf-8")
        assert scan_text_secrets(txt, str(fpath)) == [], f"Secret in {fpath}"
        if fpath.suffix in (".ps1", ".yml", ".service", ".conf"):
            assert scan_text_decoupling(txt, str(fpath)) == [], f"Decoupling violation in {fpath}"

    hub_bin = _require_hub_bin(ctx, "T4-SCEN-10")
    relay_bin = _require_relay_bin(ctx, "T4-SCEN-10")

    # Live CPA/LLM canary check under bait proxy env
    ws_canary = ctx.clone_workspace(init_git=False)
    canary_hits: list[str] = []

    class _CanaryHandler(http.server.BaseHTTPRequestHandler):
        def log_message(self, fmt: str, *args: Any) -> None:
            return

        def _hit(self) -> None:
            canary_hits.append(f"{self.command} {self.path}")
            self.send_response(500)
            self.end_headers()

        def do_GET(self) -> None:
            self._hit()

        def do_POST(self) -> None:
            self._hit()

    class _CanarySrv(socketserver.ThreadingMixIn, http.server.HTTPServer):
        daemon_threads = True

    srv = _CanarySrv(("127.0.0.1", 0), _CanaryHandler)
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
        r_bait = ManagedProcess.start_relay(relay_bin, ws_canary.relay_data_dir, ctx.config.relay_token, extra_env=bait)
        ctx.register_cleanup(r_bait.stop)
        h_env = _client_env(ws_canary)
        h_env.update(bait)
        h_bait = ManagedProcess.start_hub(
            hub_bin,
            ws_canary.data_dir,
            relay_url=r_bait.base_url,
            relay_token=ctx.config.relay_token,
            extra_env=h_env,
        )
        ctx.register_cleanup(h_bait.stop)

        _assert_ok(HttpClient(r_bait.base_url, timeout=ctx.config.timeout_s).get("/healthz", use_default_bearer=False), (200,), "bait relay healthz")
        hc_bait = HttpClient(h_bait.base_url, timeout=ctx.config.timeout_s)
        _assert_ok(hc_bait.get("/api/v1/health"), (200,), "bait hub health")
        _assert_ok(hc_bait.post("/api/v1/relay/sync-now", json_body={}), (200,), "bait relay sync-now")
        with ctx.mcp_stdio_client(data_dir=ws_canary.data_dir, hub_url=h_bait.base_url, extra_env=bait) as mcp:
            mcp.initialize()
            mcp.call_tool_json("capture_idea", {"title": "Canary T4 Idea"})
            assert mcp.stdout_violations == []
        assert canary_hits == [], f"Unexpected outbound canary hits: {canary_hits}"
        h_bait.stop()
        r_bait.stop()
    finally:
        srv.shutdown()
        srv.server_close()

    # Clean warm RSS & CPU footprint (< 25 MB RSS, <= 5.0% CPU)
    ws_perf = ctx.clone_workspace(init_git=False)
    r_clean = ManagedProcess.start_relay(relay_bin, ws_perf.relay_data_dir, ctx.config.relay_token)
    ctx.register_cleanup(r_clean.stop)
    h_clean = ManagedProcess.start_hub(
        hub_bin,
        ws_perf.data_dir,
        relay_url=r_clean.base_url,
        relay_token=ctx.config.relay_token,
        extra_env=_client_env(ws_perf),
    )
    ctx.register_cleanup(h_clean.stop)

    _assert_ok(HttpClient(r_clean.base_url, timeout=ctx.config.timeout_s).get("/healthz", use_default_bearer=False), (200,), "warm relay")
    _assert_ok(HttpClient(h_clean.base_url, timeout=ctx.config.timeout_s).get("/api/v1/health"), (200,), "warm hub")

    hub_fp = measure_process_footprint(h_clean.pid, sample_duration_s=1.0)
    relay_fp = measure_process_footprint(r_clean.pid, sample_duration_s=1.0)
    limit_bytes = 25 * 1024 * 1024
    assert hub_fp.rss_bytes < limit_bytes, (
        f"wp-hub RSS {hub_fp.rss_bytes} >= 25 MiB (private_bytes={hub_fp.private_bytes}, method={hub_fp.method})"
    )
    assert relay_fp.rss_bytes < limit_bytes, (
        f"wp-relay RSS {relay_fp.rss_bytes} >= 25 MiB (private_bytes={relay_fp.private_bytes}, method={relay_fp.method})"
    )
    assert hub_fp.cpu_percent <= 5.0, (
        f"wp-hub CPU {hub_fp.cpu_percent}% > 5.0% (method={hub_fp.method})"
    )
    assert relay_fp.cpu_percent <= 5.0, (
        f"wp-relay CPU {relay_fp.cpu_percent}% > 5.0% (method={relay_fp.method})"
    )


def get_tests() -> list[TestCase]:
    return [
        TestCase("T4-SCEN-01", 4, "F13", "Multi-client handoff relay (Antigravity -> Codex -> Cindy -> T3 capsule)", ["hub", "mcp", "workspace", "git"], t4_scen_01),
        TestCase("T4-SCEN-02", 4, "F23", "Mobile PWA + webhook -> wp-relay -> wp-hub sync -> incubate -> /m reflection", ["hub", "relay", "ui", "playwright", "workspace"], t4_scen_02),
        TestCase("T4-SCEN-03", 4, "F07", "Anti-stagnation recovery (Stalled -> resume -> handoff -> Output Review & CHANGELOG.md)", ["hub", "mcp", "workspace", "git"], t4_scen_03),
        TestCase("T4-SCEN-04", 4, "F14", "Context bloat slimming + cross-project knowledge compounding (promote -> SSOT -> client sync)", ["hub", "mcp", "workspace"], t4_scen_04),
        TestCase("T4-SCEN-05", 4, "F10", "Drift detection, Dry-Run, Rollback & Git WIP crash-recovery", ["hub", "workspace", "git"], t4_scen_05),
        TestCase("T4-SCEN-06", 4, "F11", "Safe MCP register/rollback across 0-byte mcp_config.json & commented config.toml", ["hub", "mcp", "workspace"], t4_scen_06),
        TestCase("T4-SCEN-07", 4, "F17", "Multi-format read-only session archiving + global FTS5 search + wp-mcp offline WAL fallback", ["hub", "mcp", "workspace"], t4_scen_07),
        TestCase("T4-SCEN-08", 4, "F08", "Windows NTFS junction skill dedup & nested multi-skill repo lossless import", ["hub", "workspace"], t4_scen_08),
        TestCase("T4-SCEN-09", 4, "F18", "Playwright Desktop (1440x900) & Mobile (390x844) full UI smoke + Ctrl+K + SVG chart checks", ["hub", "relay", "ui", "playwright", "workspace"], t4_scen_09),
        TestCase("T4-SCEN-10", 4, "F26", "Non-functional audit: RSS/CPU footprint (< 25 MB), decoupling, secret scan, CI/deploy/docs checks", ["hub", "mcp", "relay", "workspace"], t4_scen_10),
        *__import__("suites").get_tier4_tests(),
    ]
