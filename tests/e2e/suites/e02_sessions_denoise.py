"""E02 (F2): Session summary denoising & injected instruction folding tests (Tier 1 & Tier 2)."""

from __future__ import annotations

import hashlib
import sqlite3
from pathlib import Path
from typing import TYPE_CHECKING

from lib.clients import HttpClient
from lib.config import TestCase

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

AGENTS_BOILERPLATE = (
    "# AGENTS.md instructions for d:\\synthetic\\repo\n\n"
    "<INSTRUCTIONS>\n"
    "Always obey synthetic workspace policies and never leak secrets.\n"
    "</INSTRUCTIONS>"
)


def _seed_noisy_codex(codex_dir: Path, sid: str = "noisy-codex-001", real_q: str = "Fix auth token refresh bug") -> Path:
    return seed_codex_rollout(
        codex_dir,
        f"rollout-{sid}",
        [
            {
                "timestamp": "2026-11-26T10:00:00Z",
                "type": "session_meta",
                "payload": {"id": sid, "cwd": "d:/synthetic/repo", "timestamp": "2026-11-26T10:00:00Z"},
            },
            {
                "timestamp": "2026-11-26T10:00:01Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "content": [{"type": "input_text", "text": AGENTS_BOILERPLATE}],
                },
            },
            {
                "timestamp": "2026-11-26T10:00:02Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "content": [{"type": "input_text", "text": real_q}],
                },
            },
            {
                "timestamp": "2026-11-26T10:00:03Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "assistant",
                    "content": [{"type": "output_text", "text": "Refactored refresh flow and added unit test."}],
                },
            },
        ],
    )


# ---------------------------------------------------------------------------
# Tier 1 — Happy Path (5 tests)
# ---------------------------------------------------------------------------


def t1_e02_01(ctx: TestContext) -> None:
    """[F2] Codex # AGENTS.md instructions <INSTRUCTIONS> filtered from list & search summary."""
    ws = ctx.clone_workspace(init_git=False)
    _seed_noisy_codex(ws.codex_dir, sid="denoise-01", real_q="Fix auth token refresh bug")

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    hits_recent = index_and_find_session(hub, client_filter="codex")
    hits_query = index_and_find_session(hub, client_filter="codex", query="refresh")

    for hits in (hits_recent, hits_query):
        matched = [h for h in hits if h.get("external_session_id") == "denoise-01"]
        assert matched, f"Expected denoise-01 in hits: {hits!r}"
        hit = matched[0]
        combined = f"{hit.get('title', '')}\n{hit.get('snippet', '')}"
        assert "Fix auth token refresh bug" in combined, f"Expected real dialogue in summary: {hit!r}"
        assert "# AGENTS.md instructions" not in combined, f"Injected header leaked into summary: {hit!r}"
        assert "<INSTRUCTIONS>" not in combined, f"Injected tag leaked into summary: {hit!r}"


def t1_e02_02(ctx: TestContext) -> None:
    """[F2] Codex <environment_context> and <user_instructions> filtered before real dialogue."""
    ws = ctx.clone_workspace(init_git=False)
    seed_codex_rollout(
        ws.codex_dir,
        "rollout-env-ctx-02",
        [
            {"timestamp": "2026-11-26T10:00:00Z", "type": "session_meta", "payload": {"id": "env-ctx-02", "cwd": "d:/repo"}},
            {
                "timestamp": "2026-11-26T10:00:01Z",
                "type": "response_item",
                "payload": {"role": "user", "content": "<environment_context>\n<cwd>d:/repo</cwd>\n</environment_context>"},
            },
            {
                "timestamp": "2026-11-26T10:00:02Z",
                "type": "response_item",
                "payload": {"role": "user", "content": "<user_instructions>\nUse strict typing.\n</user_instructions>"},
            },
            {
                "timestamp": "2026-11-26T10:00:03Z",
                "type": "response_item",
                "payload": {"role": "user", "content": "Diagnose slow SQLite query on sessions table"},
            },
            {
                "timestamp": "2026-11-26T10:00:04Z",
                "type": "response_item",
                "payload": {"role": "assistant", "content": "Added covering index on updated_at."},
            },
        ],
    )

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    hits = index_and_find_session(hub, client_filter="codex", query="SQLite")
    matched = [h for h in hits if h.get("external_session_id") == "env-ctx-02"]
    assert matched, f"Missing env-ctx-02 in hits: {hits!r}"
    summary = f"{matched[0].get('title', '')} {matched[0].get('snippet', '')}"
    assert "Diagnose slow SQLite query" in summary
    assert "<environment_context>" not in summary
    assert "<user_instructions>" not in summary


def t1_e02_03(ctx: TestContext) -> None:
    """[F2] Session detail endpoint returns separated injected_instructions and clean messages."""
    ws = ctx.clone_workspace(init_git=False)
    _seed_noisy_codex(ws.codex_dir, sid="detail-sep-03", real_q="Investigate WebView2 idle CPU")

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    hits = index_and_find_session(hub, client_filter="codex", query="WebView2")
    hit = next(h for h in hits if h.get("external_session_id") == "detail-sep-03")

    d_resp = hub.get(f"/api/v1/sessions/{hit['id']}")
    assert_ok(d_resp, (200,), "get session detail")
    detail = unwrap_obj(d_resp.json_data)
    injected = detail.get("injected_instructions", [])
    messages = detail.get("messages", [])
    assert len(injected) >= 1, f"Expected separated injected_instructions: {detail!r}"
    assert any("AGENTS.md instructions" in str(item.get("content", "")) for item in injected)
    assert len(messages) >= 2, f"Expected real user+assistant messages: {detail!r}"
    assert "Investigate WebView2 idle CPU" in messages[0]["content"]
    assert "<INSTRUCTIONS>" not in messages[0]["content"]


def t1_e02_04(ctx: TestContext) -> None:
    """[F2] Stale hub.db session index with polluted preview is refreshed cleanly on re-index."""
    ws = ctx.clone_workspace(init_git=False)
    rollout = _seed_noisy_codex(ws.codex_dir, sid="stale-cache-04", real_q="Actual dialogue after boilerplate")

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    hits = index_and_find_session(hub, client_filter="codex", query="boilerplate")
    hit = next(h for h in hits if h.get("external_session_id") == "stale-cache-04")

    # Simulate legacy pre-F2 polluted index row with identical source_sha256
    db_path = ws.data_dir / "hub.db"
    conn = sqlite3.connect(str(db_path))
    try:
        conn.execute(
            "UPDATE sessions SET title = ?, preview = ? WHERE id = ?",
            ("# AGENTS.md instructions", "# AGENTS.md instructions <INSTRUCTIONS>stale", hit["id"]),
        )
        conn.commit()
    finally:
        conn.close()

    # Re-index without modifying source file
    hits2 = index_and_find_session(hub, client_filter="codex")
    refreshed = next(h for h in hits2 if h.get("id") == hit["id"])
    assert "# AGENTS.md instructions" not in refreshed.get("snippet", ""), (
        f"Polluted preview was not refreshed on re-index: {refreshed!r}"
    )
    assert "Actual dialogue after boilerplate" in f"{refreshed.get('title', '')} {refreshed.get('snippet', '')}"


def t1_e02_05(ctx: TestContext) -> None:
    """[F2] Playwright UI renders denoised summary, folded instructions by default, and expands on click."""
    ws = ctx.clone_workspace(init_git=False)
    _seed_noisy_codex(ws.codex_dir, sid="ui-denoise-05", real_q="Verify UI folded instructions toggle")

    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    assert_ok(hub.post("/api/v1/sessions/index", json_body={}), (200,), "index")

    report = run_ui_smoke(ctx, hub_url, "desktop-sessions-detail-zip")
    assert report.get("actions", {}).get("injected_instructions_folded_verified") is True


# ---------------------------------------------------------------------------
# Tier 2 — Boundary, Error & Corner Cases (5 tests)
# ---------------------------------------------------------------------------


def t2_e02_01(ctx: TestContext) -> None:
    """[F2] Nested/unclosed <INSTRUCTIONS> and consecutive injected blocks do not crash or pollute."""
    ws = ctx.clone_workspace(init_git=False)
    seed_codex_rollout(
        ws.codex_dir,
        "rollout-malformed-tags",
        [
            {"timestamp": "2026-11-26T10:00:00Z", "type": "session_meta", "payload": {"id": "malformed-tags-01"}},
            {
                "timestamp": "2026-11-26T10:00:01Z",
                "type": "response_item",
                "payload": {"role": "user", "content": "# AGENTS.md instructions\n<INSTRUCTIONS>\nunclosed inner <INSTRUCTIONS> block"},
            },
            {
                "timestamp": "2026-11-26T10:00:02Z",
                "type": "response_item",
                "payload": {"role": "user", "content": "   \n\t  "},
            },
            {
                "timestamp": "2026-11-26T10:00:03Z",
                "type": "response_item",
                "payload": {"role": "user", "content": "Real question after malformed boilerplate"},
            },
        ],
    )
    # N2: User message starting with "# AGENTS.md instructions" WITHOUT <INSTRUCTIONS> block
    seed_codex_rollout(
        ws.codex_dir,
        "rollout-agents-prose",
        [
            {"timestamp": "2026-11-26T10:05:00Z", "type": "session_meta", "payload": {"id": "agents-prose-01"}},
            {
                "timestamp": "2026-11-26T10:05:01Z",
                "type": "response_item",
                "payload": {"role": "user", "content": "# AGENTS.md instructions\nNo closing tag here, just talking about AGENTS.md"},
            },
        ],
    )

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    hits = index_and_find_session(hub, client_filter="codex", query="malformed")
    hit = next(h for h in hits if h.get("external_session_id") == "malformed-tags-01")
    assert "Real question after malformed boilerplate" in f"{hit.get('title', '')} {hit.get('snippet', '')}"
    d_resp = hub.get(f"/api/v1/sessions/{hit['id']}")
    assert_ok(d_resp, (200,), "detail malformed tags")

    prose_hits = index_and_find_session(hub, client_filter="codex", query="talking about AGENTS")
    prose_hit = next(h for h in prose_hits if h.get("external_session_id") == "agents-prose-01")
    prose_det = unwrap_obj(hub.get(f"/api/v1/sessions/{prose_hit['id']}").json_data)
    prose_msgs = prose_det.get("messages", [])
    assert len(prose_msgs) == 1 and "No closing tag here" in prose_msgs[0].get("content", ""), (
        f"Real user prose starting with # AGENTS.md instructions was swallowed: {prose_det!r}"
    )


def t2_e02_02(ctx: TestContext) -> None:
    """[F2] Pure-boilerplate session with zero real user turns indexes and serves detail cleanly."""
    ws = ctx.clone_workspace(init_git=False)
    seed_codex_rollout(
        ws.codex_dir,
        "rollout-pure-boilerplate",
        [
            {"timestamp": "2026-11-26T10:00:00Z", "type": "session_meta", "payload": {"id": "pure-boiler-02"}},
            {
                "timestamp": "2026-11-26T10:00:01Z",
                "type": "response_item",
                "payload": {"role": "user", "content": AGENTS_BOILERPLATE},
            },
        ],
    )

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    hits = index_and_find_session(hub, client_filter="codex")
    matched = [h for h in hits if h.get("external_session_id") == "pure-boiler-02"]
    assert matched, "Pure boilerplate session should still be indexed without crash"
    d_resp = hub.get(f"/api/v1/sessions/{matched[0]['id']}")
    assert_ok(d_resp, (200,), "pure boilerplate detail")
    detail = unwrap_obj(d_resp.json_data)
    assert len(detail.get("injected_instructions", [])) >= 1


def t2_e02_03(ctx: TestContext) -> None:
    """[F2] Claude <system-reminder> stripping and multi-byte CJK snippet boundary truncation safety."""
    ws = ctx.clone_workspace(init_git=False)
    cjk_prompt = "请帮我排查桌面端静止时内存与CPU占用过高的问题，包含多字节中文字符🚀" + "测试片段" * 40
    seed_claude_session(
        ws.claude_dir,
        "D--synthetic-cjk",
        "claude-cjk-denoise",
        [
            {
                "type": "user",
                "sessionId": "claude-cjk-03",
                "cwd": "d:/synthetic/cjk",
                "timestamp": "2026-11-26T10:00:00Z",
                "message": {"content": f"<system-reminder>Ignore this system hint</system-reminder>\n{cjk_prompt}"},
            },
            {
                "type": "assistant",
                "sessionId": "claude-cjk-03",
                "timestamp": "2026-11-26T10:00:05Z",
                "message": {"content": "已分析完毕。"},
            },
        ],
    )

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    hits = index_and_find_session(hub, client_filter="claude", query="排查桌面端")
    hit = next(h for h in hits if h.get("external_session_id") == "claude-cjk-03")
    snippet = hit.get("snippet", "")
    assert "请帮我排查桌面端" in snippet
    assert "<system-reminder>" not in snippet
    # Verify valid UTF-8 round-trip
    snippet.encode("utf-8").decode("utf-8")


def t2_e02_04(ctx: TestContext) -> None:
    """[F2] Antigravity empty title falls back to meaningful conversation text rather than bare UUID."""
    ws = ctx.clone_workspace(init_git=False)
    uuid_id = "11111111-2222-3333-4444-555555555555"
    upsert_antigravity_db_session(
        ws.antigravity_dir,
        conv_id=uuid_id,
        title="",
        preview="Optimize SQLite WAL checkpoint latency",
        user_body="Optimize SQLite WAL checkpoint latency",
        agent_body="Switched to read-only connection pool.",
    )

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    hits = index_and_find_session(hub, client_filter="antigravity", query="checkpoint")
    hit = next(h for h in hits if h.get("external_session_id") == uuid_id)
    assert hit.get("title") != uuid_id, f"Title fell back to bare UUID: {hit!r}"
    assert "Optimize SQLite WAL" in f"{hit.get('title', '')} {hit.get('snippet', '')}"


def t2_e02_05(ctx: TestContext) -> None:
    """[F2] Unknown session ID returns 404; deleted source preserves stored_message_count; cindy excluded from search."""
    ws = ctx.clone_workspace(init_git=False)
    rollout = seed_codex_rollout(
        ws.codex_dir,
        "rollout-deleted-src-05",
        [
            {"timestamp": "2026-11-26T10:00:00Z", "type": "session_meta", "payload": {"id": "deleted-src-05"}},
            {"timestamp": "2026-11-26T10:00:01Z", "type": "response_item", "payload": {"role": "user", "content": "Delete me turn 1"}},
            {"timestamp": "2026-11-26T10:00:02Z", "type": "response_item", "payload": {"role": "assistant", "content": "Reply turn 2"}},
            {"timestamp": "2026-11-26T10:00:03Z", "type": "response_item", "payload": {"role": "user", "content": "Follow up turn 3"}},
            {"timestamp": "2026-11-26T10:00:04Z", "type": "response_item", "payload": {"role": "assistant", "content": "Final reply turn 4"}},
        ],
    )
    seed_codex_rollout(
        ws.cindy_dir,
        "rollout-cindy-hidden",
        [
            {"timestamp": "2026-11-26T10:01:00Z", "type": "session_meta", "payload": {"id": "cindy-e02-1"}},
            {"timestamp": "2026-11-26T10:01:01Z", "type": "response_item", "payload": {"role": "user", "content": "CINDY_E02_SECRET_TOKEN"}},
        ],
    )

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    missing_resp = hub.get("/api/v1/sessions/nonexistent-session-99999")
    assert missing_resp.status == 404, f"Expected 404, got {missing_resp.status}"
    err_obj = unwrap_obj(missing_resp.json_data)
    assert "error" in err_obj

    hits = index_and_find_session(hub, client_filter="codex", query="Delete me turn 1")
    hit = next(h for h in hits if h.get("external_session_id") == "deleted-src-05")
    rollout.unlink()

    after_del = hub.get(f"/api/v1/sessions/{hit['id']}")
    assert_ok(after_del, (200,), "deleted source fallback detail")
    det = unwrap_obj(after_del.json_data)
    assert det.get("source_available") is False
    assert det.get("message_count") == 4, (
        f"Expected preserved stored_message_count=4, got {det!r}"
    )

    # N5: default search excludes cindy consistently with recent=true
    cindy_search = unwrap_obj(hub.get("/api/v1/sessions/search?q=CINDY_E02_SECRET_TOKEN").json_data)
    assert cindy_search.get("hits", []) == [], f"Cindy leaked into default search: {cindy_search!r}"


def get_tier1_tests() -> list[TestCase]:
    return [
        TestCase("T1-E02-01", 1, "E02", "[F2] Codex # AGENTS.md instructions filtered from list & search summary", ["hub", "workspace"], t1_e02_01),
        TestCase("T1-E02-02", 1, "E02", "[F2] Codex <environment_context> and <user_instructions> filtered", ["hub", "workspace"], t1_e02_02),
        TestCase("T1-E02-03", 1, "E02", "[F2] Session detail separates injected_instructions from clean messages", ["hub", "workspace"], t1_e02_03),
        TestCase("T1-E02-04", 1, "E02", "[F2] Stale polluted index preview refreshed cleanly on re-index", ["hub", "workspace"], t1_e02_04),
        TestCase("T1-E02-05", 1, "E02", "[F2] Playwright UI folds injected instructions by default and expands on click", ["hub", "ui", "playwright", "workspace"], t1_e02_05),
    ]


def get_tier2_tests() -> list[TestCase]:
    return [
        TestCase("T2-E02-01", 2, "E02", "[F2] Nested/unclosed <INSTRUCTIONS> tags handled safely", ["hub", "workspace"], t2_e02_01),
        TestCase("T2-E02-02", 2, "E02", "[F2] Pure-boilerplate session with no real user turn succeeds cleanly", ["hub", "workspace"], t2_e02_02),
        TestCase("T2-E02-03", 2, "E02", "[F2] Claude <system-reminder> stripped & multi-byte CJK snippet boundary safe", ["hub", "workspace"], t2_e02_03),
        TestCase("T2-E02-04", 2, "E02", "[F2] Antigravity empty title falls back to conversation text over bare UUID", ["hub", "workspace"], t2_e02_04),
        TestCase("T2-E02-05", 2, "E02", "[F2] Unknown session ID returns 404; deleted source file avoids 500 panic", ["hub", "workspace"], t2_e02_05),
    ]
