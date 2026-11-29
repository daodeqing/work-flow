"""Shared sandbox, HTTP, UI smoke, and dynamic fixture helpers for E01–E08 suites."""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timezone
from pathlib import Path
from typing import TYPE_CHECKING, Any

from lib.clients import HttpClient, HttpResponse
from lib.sandbox import build_isolated_env, safe_rmtree

if TYPE_CHECKING:
    from lib.sandbox import IsolatedWorkspace, TestContext

DEFAULT_PLAYWRIGHT_BROWSERS = r"D:\tools\work platform\ms-playwright"


def client_env(
    ws: IsolatedWorkspace,
    *,
    cpa_usage_url: str | None = None,
    extra_env: dict[str, str] | None = None,
) -> dict[str, str]:
    return build_isolated_env(ws, cpa_usage_url=cpa_usage_url, extra_env=extra_env)


def ensure_sandbox_hub(
    ctx: TestContext,
    ws: IsolatedWorkspace,
    *,
    cpa_usage_url: str | None = None,
    extra_env: dict[str, str] | None = None,
) -> str:
    return ctx.ensure_hub(
        extra_env=client_env(ws, cpa_usage_url=cpa_usage_url, extra_env=extra_env)
    )


def assert_ok(
    resp: HttpResponse,
    allowed: tuple[int, ...] = (200, 201),
    ctx_msg: str = "",
) -> None:
    prefix = f"{ctx_msg}: " if ctx_msg else ""
    assert resp.status in allowed, (
        f"{prefix}expected HTTP {allowed}, got {resp.status}: {resp.text[:500]}"
    )


def unwrap_list(data: Any, *keys: str) -> list[Any]:
    if isinstance(data, list):
        return data
    if isinstance(data, dict):
        for k in (*keys, "items", "data", "results"):
            if isinstance(data.get(k), list):
                return list(data[k])
    raise AssertionError(f"Expected list or dict with {keys}, got {data!r}")


def unwrap_obj(data: Any, *keys: str) -> dict[str, Any]:
    if isinstance(data, dict):
        for k in keys:
            if isinstance(data.get(k), dict):
                return dict(data[k])
        return data
    raise AssertionError(f"Expected JSON object, got {data!r}")


def sha256_file(path: Path) -> str:
    with path.open("rb") as fh:
        return hashlib.file_digest(fh, "sha256").hexdigest()


def create_project(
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
    assert_ok(resp, (200, 201), "create_project")
    obj = unwrap_obj(resp.json_data, "project")
    assert obj.get("id"), f"Project missing id: {obj!r}"
    return obj


def create_idea(
    hub: HttpClient,
    *,
    title: str | None = None,
    body: str | None = None,
    content: str | None = None,
    tags: list[str] | None = None,
    project_id: str | None = None,
    project_hint: str | None = None,
) -> dict[str, Any]:
    payload: dict[str, Any] = {}
    if title is not None:
        payload["title"] = title
    if body is not None:
        payload["body"] = body
    if content is not None:
        payload["content"] = content
    if tags is not None:
        payload["tags"] = tags
    if project_id is not None:
        payload["project_id"] = project_id
    if project_hint is not None:
        payload["project_hint"] = project_hint
    resp = hub.post("/api/v1/ideas", json_body=payload)
    assert_ok(resp, (200, 201), "create_idea")
    obj = unwrap_obj(resp.json_data, "idea")
    assert obj.get("id"), f"Idea missing id: {obj!r}"
    return obj


def sanitized_node_env() -> dict[str, str]:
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


def run_ui_smoke(
    ctx: TestContext,
    hub_url: str,
    case_name: str,
    *,
    relay_url: str | None = None,
    relay_token: str | None = None,
    expect_usage: bool = False,
    extra_args: list[str] | None = None,
    timeout_s: float | None = None,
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
        if expect_usage:
            cmd.append("--expect-usage")
        if extra_args:
            cmd.extend(extra_args)

        proc = subprocess.run(
            cmd,
            env=sanitized_node_env(),
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout_s or max(45.0, ctx.config.timeout_s * 2.5),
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
        assert report.get("passed") is True, f"ui_smoke report failed: {report!r}"
        return report
    finally:
        safe_rmtree(tmp_dir)


def write_skill_dir(
    skills_root: Path,
    slug: str,
    *,
    name: str | None = None,
    description: str = "Synthetic E2E skill",
    body: str = "Run synthetic verification step.\n",
    companion: dict[str, str] | None = None,
) -> Path:
    sdir = skills_root / slug
    sdir.mkdir(parents=True, exist_ok=True)
    skill_md = (
        f"---\nname: {name or slug}\ndescription: {description}\n---\n\n{body}"
    )
    (sdir / "SKILL.md").write_text(skill_md, encoding="utf-8")
    if companion:
        for rel, content in companion.items():
            fp = sdir / rel
            fp.parent.mkdir(parents=True, exist_ok=True)
            fp.write_text(content, encoding="utf-8")
    return sdir


def seed_codex_rollout(
    codex_dir: Path,
    rel_name: str,
    records: list[dict[str, Any]],
    *,
    zst: bool = False,
) -> Path:
    sessions_dir = codex_dir / "sessions" / "2026" / "11" / "26"
    sessions_dir.mkdir(parents=True, exist_ok=True)
    jsonl_text = "\n".join(json.dumps(r, ensure_ascii=False) for r in records) + "\n"
    if zst:
        zstd_bin = shutil.which("zstd")
        assert zstd_bin, "zstd CLI required to create synthetic .jsonl.zst session"
        raw_tmp = sessions_dir / f"{rel_name}.tmp.jsonl"
        out_path = sessions_dir / (rel_name if rel_name.endswith(".jsonl.zst") else f"{rel_name}.jsonl.zst")
        raw_tmp.write_text(jsonl_text, encoding="utf-8")
        try:
            proc = subprocess.run(
                [zstd_bin, "-q", "-f", str(raw_tmp), "-o", str(out_path)],
                capture_output=True,
                text=True,
            )
            assert proc.returncode == 0, f"zstd failed: {proc.stderr}"
        finally:
            if raw_tmp.exists():
                raw_tmp.unlink()
        return out_path
    out_path = sessions_dir / (rel_name if rel_name.endswith(".jsonl") else f"{rel_name}.jsonl")
    out_path.write_text(jsonl_text, encoding="utf-8")
    return out_path


def seed_claude_session(
    claude_dir: Path,
    project_encoded: str,
    filename: str,
    records: list[dict[str, Any]],
) -> Path:
    pdir = claude_dir / "projects" / project_encoded
    pdir.mkdir(parents=True, exist_ok=True)
    out = pdir / (filename if filename.endswith(".jsonl") else f"{filename}.jsonl")
    out.write_text(
        "\n".join(json.dumps(r, ensure_ascii=False) for r in records) + "\n",
        encoding="utf-8",
    )
    return out


def upsert_antigravity_db_session(
    antigravity_dir: Path,
    *,
    conv_id: str,
    title: str,
    preview: str,
    user_body: str,
    agent_body: str,
    workspace_uri: str = "file:///d:/synthetic/project",
) -> Path:
    db_path = antigravity_dir / "antigravity" / "conversation_summaries.db"
    db_path.parent.mkdir(parents=True, exist_ok=True)
    now_ms = int(time.time() * 1000)
    now_ns = now_ms * 1_000_000
    now_dt = datetime.fromtimestamp(now_ms / 1000.0, tz=timezone.utc).strftime(
        "%Y-%m-%d %H:%M:%S.0000000+00:00"
    )
    conn = sqlite3.connect(str(db_path))
    try:
        conn.execute(
            """
            CREATE TABLE IF NOT EXISTS conversation_summaries (
                conversation_id TEXT PRIMARY KEY,
                title TEXT,
                preview TEXT,
                step_count INTEGER,
                last_modified_time INTEGER,
                workspace_uris TEXT,
                last_user_input_time TEXT
            )
            """
        )
        conn.execute(
            """
            CREATE VIRTUAL TABLE IF NOT EXISTS conversations_fts USING fts5(
                conversation_id,
                title,
                workspace,
                project,
                user_body,
                agent_body
            )
            """
        )

        known_summary_vals: dict[str, Any] = {
            "conversation_id": conv_id,
            "title": title,
            "preview": preview,
            "step_count": 4,
            "last_modified_time": now_dt,
            "workspace_uris": json.dumps([workspace_uri]),
            "status": "CASCADE_RUN_STATUS_IDLE",
            "last_user_input_time": now_dt,
            "app_data_dir": "antigravity",
        }
        summary_info = conn.execute("PRAGMA table_info(conversation_summaries)").fetchall()
        summary_cols: list[str] = []
        summary_vals: list[Any] = []
        for _cid, col_name, col_type, notnull, dflt_value, _pk in summary_info:
            if col_name in known_summary_vals:
                summary_cols.append(col_name)
                summary_vals.append(known_summary_vals[col_name])
            elif notnull and dflt_value is None:
                upper_t = str(col_type or "").upper()
                summary_cols.append(col_name)
                if "INT" in upper_t or "NUM" in upper_t or "REAL" in upper_t:
                    summary_vals.append(0)
                elif "BLOB" in upper_t:
                    summary_vals.append(b"")
                else:
                    summary_vals.append("")
        placeholders = ",".join("?" for _ in summary_cols)
        col_list = ", ".join(summary_cols)
        conn.execute(
            f"INSERT OR REPLACE INTO conversation_summaries ({col_list}) VALUES ({placeholders})",
            summary_vals,
        )

        known_fts_vals: dict[str, Any] = {
            "conversation_id": conv_id,
            "chunk_index": -1,
            "chunk_first_step": 0,
            "chunk_last_step": 3,
            "last_modified_time": now_ns,
            "step_count": 4,
            "last_step_created_at": now_ns,
            "archived": 0,
            "user_step_byte_offsets": "",
            "agent_step_byte_offsets": "",
            "title": title,
            "workspace": workspace_uri,
            "project": "synthetic-proj",
            "user_body": user_body,
            "agent_body": agent_body,
        }
        fts_info = conn.execute("PRAGMA table_info(conversations_fts)").fetchall()
        fts_cols: list[str] = []
        fts_vals: list[Any] = []
        for _cid, col_name, _col_type, _notnull, _dflt_value, _pk in fts_info:
            if col_name in known_fts_vals:
                fts_cols.append(col_name)
                fts_vals.append(known_fts_vals[col_name])
        if not fts_cols:
            fts_cols = ["conversation_id", "title", "workspace", "project", "user_body", "agent_body"]
            fts_vals = [conv_id, title, workspace_uri, "synthetic-proj", user_body, agent_body]
        fts_placeholders = ",".join("?" for _ in fts_cols)
        fts_col_list = ", ".join(fts_cols)
        conn.execute("DELETE FROM conversations_fts WHERE conversation_id = ?", (conv_id,))
        conn.execute(
            f"INSERT INTO conversations_fts ({fts_col_list}) VALUES ({fts_placeholders})",
            fts_vals,
        )
        conn.commit()
    finally:
        conn.close()
    return db_path


def index_and_find_session(
    hub: HttpClient,
    *,
    client_filter: str | None = None,
    query: str | None = None,
) -> list[dict[str, Any]]:
    resp = hub.post("/api/v1/sessions/index", json_body={})
    assert_ok(resp, (200,), "sessions/index")
    params: list[str] = ["limit=100"]
    if client_filter:
        params.append(f"client={client_filter}")
    if query:
        from urllib.parse import quote

        params.append(f"q={quote(query)}")
    else:
        params.append("recent=true")
    s_resp = hub.get(f"/api/v1/sessions/search?{'&'.join(params)}")
    assert_ok(s_resp, (200,), "sessions/search")
    return unwrap_list(s_resp.json_data, "hits")
