"""E03 (F3): Full session display (>64KB) & single/batch ZIP export tests (Tier 1 & Tier 2)."""

from __future__ import annotations

from typing import TYPE_CHECKING

from lib.clients import HttpClient
from lib.config import TestCase
from lib.zip_helpers import validate_session_export_zip

from .common import (
    assert_ok,
    ensure_sandbox_hub,
    index_and_find_session,
    run_ui_smoke,
    seed_claude_session,
    seed_codex_rollout,
    unwrap_obj,
    upsert_antigravity_db_session,
)

if TYPE_CHECKING:
    from lib.sandbox import TestContext


def _build_large_codex_records(sid: str, turns: int, pad_chars: int, final_token: str) -> list[dict]:
    records: list[dict] = [
        {"timestamp": "2026-11-26T10:00:00Z", "type": "session_meta", "payload": {"id": sid, "cwd": "d:/repo"}}
    ]
    filler = "x" * pad_chars
    for idx in range(turns):
        role = "user" if idx % 2 == 0 else "assistant"
        content_type = "input_text" if role == "user" else "output_text"
        text = f"Turn-{idx:03d} {filler}"
        if idx == turns - 1:
            text = f"Final turn {final_token} {filler[:64]}"
        records.append(
            {
                "timestamp": f"2026-11-26T10:{idx // 60:02d}:{idx % 60:02d}Z",
                "type": "response_item",
                "payload": {"role": role, "content": [{"type": content_type, "text": text}]},
            }
        )
    return records


# ---------------------------------------------------------------------------
# Tier 1 — Happy Path (5 tests)
# ---------------------------------------------------------------------------


def t1_e03_01(ctx: TestContext) -> None:
    """[F3] Full conversation display beyond 64 KB / 260-char truncation."""
    ws = ctx.clone_workspace(init_git=False)
    final_tok = "END_OF_90KB_SESSION_TOKEN"
    recs = _build_large_codex_records("large-90kb-01", turns=46, pad_chars=2100, final_token=final_tok)
    rollout = seed_codex_rollout(ws.codex_dir, "rollout-large-90kb", recs)
    assert rollout.stat().st_size > 90 * 1024

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    hits = index_and_find_session(hub, client_filter="codex", query="Turn-000")
    hit = next(h for h in hits if h.get("external_session_id") == "large-90kb-01")

    d_resp = hub.get(f"/api/v1/sessions/{hit['id']}")
    assert_ok(d_resp, (200,), "large session detail")
    detail = unwrap_obj(d_resp.json_data)
    messages = detail.get("messages", [])
    assert int(detail.get("message_count", 0)) >= 46
    assert len(messages) >= 46, f"Truncated messages: got {len(messages)}"
    assert final_tok in messages[-1]["content"], "Final turn beyond 64KB was truncated!"


def t1_e03_02(ctx: TestContext) -> None:
    """[F3] Single session ZIP export matches manifest.json, SHA-256, and raw file contract."""
    ws = ctx.clone_workspace(init_git=False)
    recs = _build_large_codex_records("single-zip-02", turns=10, pad_chars=300, final_token="ZIP_SINGLE_END")
    seed_codex_rollout(ws.codex_dir, "rollout-single-zip", recs)

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    hits = index_and_find_session(hub, client_filter="codex", query="ZIP_SINGLE_END")
    hit = next(h for h in hits if h.get("external_session_id") == "single-zip-02")

    exp_resp = hub.get(f"/api/v1/sessions/{hit['id']}/export")
    assert_ok(exp_resp, (200,), "single session export")
    ctype = exp_resp.headers.get("content-type", "").lower()
    assert "application/zip" in ctype, f"Unexpected Content-Type: {ctype!r}"
    cdisp = exp_resp.headers.get("content-disposition", "")
    assert ".zip" in cdisp.lower(), f"Missing .zip filename in Content-Disposition: {cdisp!r}"

    parsed = validate_session_export_zip(exp_resp.body, expected_min_sessions=1, expected_ids=[hit["id"]])
    sess = parsed["sessions"][hit["id"]]
    assert sess["raw_bytes"] is not None, "Expected rawEntry log bytes for file-backed Codex session"
    assert "ZIP_SINGLE_END" in sess["conversation_md"]


def t1_e03_03(ctx: TestContext) -> None:
    """[F3] Multi-session batch ZIP export packages Codex, Claude, and Antigravity sessions."""
    ws = ctx.clone_workspace(init_git=False)
    seed_codex_rollout(
        ws.codex_dir,
        "rollout-batch-c1",
        _build_large_codex_records("batch-codex-03", turns=4, pad_chars=120, final_token="BATCH_CODEX_OK"),
    )
    seed_claude_session(
        ws.claude_dir,
        "D--synthetic-batch",
        "batch-claude",
        [
            {"type": "user", "sessionId": "batch-claude-03", "cwd": "d:/b", "timestamp": "2026-11-26T10:00:00Z", "message": {"content": "BATCH_CLAUDE_OK"}},
            {"type": "assistant", "sessionId": "batch-claude-03", "timestamp": "2026-11-26T10:00:02Z", "message": {"content": "Claude reply"}},
        ],
    )
    upsert_antigravity_db_session(
        ws.antigravity_dir,
        conv_id="batch-ag-03",
        title="Batch AG Session",
        preview="BATCH_AG_OK",
        user_body="BATCH_AG_OK",
        agent_body="AG reply",
    )

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    hits = index_and_find_session(hub)
    by_ext = {h.get("external_session_id"): h["id"] for h in hits}
    target_ids = [by_ext["batch-codex-03"], by_ext["batch-claude-03"], by_ext["batch-ag-03"]]

    exp_resp = hub.post("/api/v1/sessions/export-zip", json_body={"ids": target_ids})
    assert_ok(exp_resp, (200,), "batch export-zip")
    assert "application/zip" in exp_resp.headers.get("content-type", "").lower()
    parsed = validate_session_export_zip(exp_resp.body, expected_min_sessions=3, expected_ids=target_ids)
    assert "BATCH_CODEX_OK" in parsed["sessions"][target_ids[0]]["conversation_md"]
    assert "BATCH_CLAUDE_OK" in parsed["sessions"][target_ids[1]]["conversation_md"]
    assert "BATCH_AG_OK" in parsed["sessions"][target_ids[2]]["conversation_md"]


def t1_e03_04(ctx: TestContext) -> None:
    """[F3] Codex .jsonl.zst zstd-compressed session serves full detail and valid ZIP."""
    ws = ctx.clone_workspace(init_git=False)
    recs = _build_large_codex_records("zst-zip-04", turns=12, pad_chars=250, final_token="ZST_END_MARKER")
    seed_codex_rollout(ws.codex_dir, "rollout-zst-zip-04", recs, zst=True)

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    hits = index_and_find_session(hub, client_filter="codex", query="ZST_END_MARKER")
    hit = next(h for h in hits if h.get("external_session_id") == "zst-zip-04")

    d_resp = hub.get(f"/api/v1/sessions/{hit['id']}")
    assert_ok(d_resp, (200,), "zst detail")
    detail = unwrap_obj(d_resp.json_data)
    assert any("ZST_END_MARKER" in m["content"] for m in detail.get("messages", []))

    exp_resp = hub.get(f"/api/v1/sessions/{hit['id']}/export")
    assert_ok(exp_resp, (200,), "zst export")
    parsed = validate_session_export_zip(exp_resp.body, expected_ids=[hit["id"]])
    assert "ZST_END_MARKER" in parsed["sessions"][hit["id"]]["conversation_md"]


def t1_e03_05(ctx: TestContext) -> None:
    """[F3] Playwright UI renders full session detail and downloads single & batch ZIPs."""
    ws = ctx.clone_workspace(init_git=False)
    seed_codex_rollout(
        ws.codex_dir,
        "rollout-ui-zip-1",
        _build_large_codex_records("ui-zip-1", turns=14, pad_chars=300, final_token="UI_ZIP_FINAL_TURN"),
    )
    seed_claude_session(
        ws.claude_dir,
        "D--synthetic-ui-zip",
        "ui-zip-2",
        [
            {"type": "user", "sessionId": "ui-zip-2", "cwd": "d:/u", "timestamp": "2026-11-26T10:00:00Z", "message": {"content": "Second session for UI batch ZIP"}},
            {"type": "assistant", "sessionId": "ui-zip-2", "timestamp": "2026-11-26T10:00:02Z", "message": {"content": "Ready for batch export."}},
        ],
    )

    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    assert_ok(hub.post("/api/v1/sessions/index", json_body={}), (200,), "index")

    report = run_ui_smoke(ctx, hub_url, "desktop-sessions-detail-zip")
    acts = report.get("actions", {})
    assert acts.get("full_detail_verified") is True
    assert acts.get("single_zip_downloaded") is True
    assert acts.get("batch_zip_downloaded") is True


# ---------------------------------------------------------------------------
# Tier 2 — Boundary, Error & Security Cases (5 tests)
# ---------------------------------------------------------------------------


def t2_e03_01(ctx: TestContext) -> None:
    """[F3] Oversized session (>512 KB, 120+ turns) preserves all turns in detail and ZIP."""
    ws = ctx.clone_workspace(init_git=False)
    recs = _build_large_codex_records("huge-512kb-01", turns=124, pad_chars=4400, final_token="END_512KB_124_TURNS")
    rollout = seed_codex_rollout(ws.codex_dir, "rollout-huge-512kb", recs)
    assert rollout.stat().st_size > 512 * 1024

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    hits = index_and_find_session(hub, client_filter="codex", query="END_512KB_124_TURNS")
    hit = next(h for h in hits if h.get("external_session_id") == "huge-512kb-01")

    d_resp = hub.get(f"/api/v1/sessions/{hit['id']}")
    assert_ok(d_resp, (200,), "512kb detail")
    detail = unwrap_obj(d_resp.json_data)
    assert len(detail.get("messages", [])) >= 124
    assert "END_512KB_124_TURNS" in detail["messages"][-1]["content"]

    exp_resp = hub.get(f"/api/v1/sessions/{hit['id']}/export")
    assert_ok(exp_resp, (200,), "512kb export")
    parsed = validate_session_export_zip(exp_resp.body, expected_ids=[hit["id"]])
    assert len(parsed["sessions"][hit["id"]]["conversation_json"]["messages"]) >= 124


def t2_e03_02(ctx: TestContext) -> None:
    """[F3] Empty/unknown ids fail cleanly; duplicate ids in export-zip deduplicate cleanly."""
    ws = ctx.clone_workspace(init_git=False)
    seed_codex_rollout(
        ws.codex_dir,
        "rollout-dedup-zip",
        _build_large_codex_records("dedup-zip-02", turns=2, pad_chars=40, final_token="DEDUP_OK"),
    )

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    empty_resp = hub.post("/api/v1/sessions/export-zip", json_body={"ids": []})
    assert empty_resp.status in (400, 422), f"Expected 400/422 for empty ids, got {empty_resp.status}"

    miss_resp = hub.post("/api/v1/sessions/export-zip", json_body={"ids": ["nonexistent-id-000"]})
    assert miss_resp.status in (400, 404, 422), f"Expected 400/404/422, got {miss_resp.status}"

    hits = index_and_find_session(hub, client_filter="codex", query="DEDUP_OK")
    sid = next(h["id"] for h in hits if h.get("external_session_id") == "dedup-zip-02")

    dup_resp = hub.post("/api/v1/sessions/export-zip", json_body={"ids": [sid, sid]})
    assert_ok(dup_resp, (200,), "duplicate ids export-zip")
    parsed = validate_session_export_zip(dup_resp.body, expected_min_sessions=1, expected_ids=[sid])
    assert len(parsed["manifest"]["sessions"]) == 1, (
        f"Duplicate session IDs produced duplicate entries: {parsed['manifest']['sessions']!r}"
    )


def t2_e03_03(ctx: TestContext) -> None:
    """[F3] Path traversal & special characters in external_session_id/title are sanitized in ZIP."""
    ws = ctx.clone_workspace(init_git=False)
    evil_sid = "../../etc/passwd:测试\\bad"
    seed_codex_rollout(
        ws.codex_dir,
        "rollout-traversal-03",
        [
            {"timestamp": "2026-11-26T10:00:00Z", "type": "session_meta", "payload": {"id": evil_sid}},
            {"timestamp": "2026-11-26T10:00:01Z", "type": "response_item", "payload": {"role": "user", "content": "修复: a/b 测试路径净化"}},
        ],
    )

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    hits = index_and_find_session(hub, client_filter="codex", query="路径净化")
    hit = next(h for h in hits if h.get("external_session_id") == evil_sid)

    exp_resp = hub.get(f"/api/v1/sessions/{hit['id']}/export")
    assert_ok(exp_resp, (200,), "traversal sanitized export")
    # validate_session_export_zip strictly enforces no '..', '/', '\', ':' escapes
    validate_session_export_zip(exp_resp.body, expected_ids=[hit["id"]])


def t2_e03_04(ctx: TestContext) -> None:
    """[F3] Antigravity DB-backed session (#<uuid>) exports cleanly without failing on missing raw file."""
    ws = ctx.clone_workspace(init_git=False)
    ag_id = "ag-db-export-04"
    upsert_antigravity_db_session(
        ws.antigravity_dir,
        conv_id=ag_id,
        title="DB Only Session",
        preview="DB backed session preview",
        user_body="How does DB-only export work?",
        agent_body="It synthesizes conversation.json and conversation.md from indexed content.",
    )

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    hits = index_and_find_session(hub, client_filter="antigravity", query="DB-only")
    hit = next(h for h in hits if h.get("external_session_id") == ag_id)

    exp_resp = hub.get(f"/api/v1/sessions/{hit['id']}/export")
    assert_ok(exp_resp, (200,), "antigravity db export")
    parsed = validate_session_export_zip(exp_resp.body, expected_ids=[hit["id"]])
    assert "conversation.md" in "\n".join(parsed["names"])


def t2_e03_05(ctx: TestContext) -> None:
    """[F3] Deleted raw source file on export returns deterministic 404 or valid fallback ZIP (never 500)."""
    ws = ctx.clone_workspace(init_git=False)
    rollout = seed_codex_rollout(
        ws.codex_dir,
        "rollout-missing-raw-05",
        _build_large_codex_records("missing-raw-05", turns=2, pad_chars=50, final_token="MISSING_RAW_OK"),
    )

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    hits = index_and_find_session(hub, client_filter="codex", query="MISSING_RAW_OK")
    hit = next(h for h in hits if h.get("external_session_id") == "missing-raw-05")
    rollout.unlink()

    exp_resp = hub.get(f"/api/v1/sessions/{hit['id']}/export")
    assert exp_resp.status in (200, 404), f"Expected 200 or 404 on deleted raw file, got {exp_resp.status}"
    if exp_resp.status == 200:
        validate_session_export_zip(exp_resp.body, expected_ids=[hit["id"]])


def get_tier1_tests() -> list[TestCase]:
    return [
        TestCase("T1-E03-01", 1, "E03", "[F3] Full conversation display beyond 64KB and 260-char truncation", ["hub", "workspace"], t1_e03_01),
        TestCase("T1-E03-02", 1, "E03", "[F3] Single session ZIP export with manifest.json and SHA-256 verification", ["hub", "workspace"], t1_e03_02),
        TestCase("T1-E03-03", 1, "E03", "[F3] Multi-session batch ZIP export across Codex, Claude, Antigravity", ["hub", "workspace"], t1_e03_03),
        TestCase("T1-E03-04", 1, "E03", "[F3] Codex .jsonl.zst zstd session detail & ZIP export", ["hub", "workspace"], t1_e03_04),
        TestCase("T1-E03-05", 1, "E03", "[F3] Playwright UI full detail render and single/batch ZIP downloads", ["hub", "ui", "playwright", "workspace"], t1_e03_05),
    ]


def get_tier2_tests() -> list[TestCase]:
    return [
        TestCase("T2-E03-01", 2, "E03", "[F3] Oversized session (>512KB, 120+ turns) detail & ZIP export", ["hub", "workspace"], t2_e03_01),
        TestCase("T2-E03-02", 2, "E03", "[F3] Empty/unknown ids rejected & duplicate ids deduplicated in export-zip", ["hub", "workspace"], t2_e03_02),
        TestCase("T2-E03-03", 2, "E03", "[F3] Path traversal & special chars sanitized in ZIP archive entries", ["hub", "workspace"], t2_e03_03),
        TestCase("T2-E03-04", 2, "E03", "[F3] Antigravity DB-backed session exports cleanly without raw file", ["hub", "workspace"], t2_e03_04),
        TestCase("T2-E03-05", 2, "E03", "[F3] Deleted raw source file returns clean 404 or valid fallback ZIP", ["hub", "workspace"], t2_e03_05),
    ]
