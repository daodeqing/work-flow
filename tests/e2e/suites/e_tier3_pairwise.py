"""Tier 3 pairwise cross-feature combination tests for E01–E08 (T3-PAIR-31..42)."""

from __future__ import annotations

import json
import subprocess
import sys
from typing import TYPE_CHECKING

from lib.audit_helpers import measure_process_footprint
from lib.clients import HttpClient
from lib.config import TestCase
from lib.sandbox import ManagedProcess, assert_paths_unchanged, snapshot_paths
from lib.usage_fixtures import Mock8317Server, seed_full_usage_sandbox
from lib.zip_helpers import validate_session_export_zip

from .common import (
    assert_ok,
    client_env,
    create_project,
    ensure_sandbox_hub,
    index_and_find_session,
    run_ui_smoke,
    seed_claude_session,
    seed_codex_rollout,
    unwrap_list,
    unwrap_obj,
    write_skill_dir,
)
from .e02_sessions_denoise import AGENTS_BOILERPLATE

if TYPE_CHECKING:
    from lib.sandbox import TestContext


def t3_pair_31(ctx: TestContext) -> None:
    """[F1+F8] Batch delete UI in Unified & Per-Client views meets compact copy & zero overflow."""
    ws = ctx.clone_workspace(init_git=False)
    for slug in ("ui-batch-u1", "ui-batch-u2", "ui-client-c1", "ui-client-c2"):
        write_skill_dir(ws.codex_dir / "skills", slug)
        write_skill_dir(ws.claude_dir / "skills", slug)

    hub_url = ensure_sandbox_hub(ctx, ws)
    r_del = run_ui_smoke(ctx, hub_url, "desktop-skills-batch-delete")
    assert r_del.get("actions", {}).get("unified_batch_deleted") is True
    r_copy = run_ui_smoke(ctx, hub_url, "desktop-compact-copy-all")
    assert r_copy.get("actions", {}).get("all_tabs_compact_copy_zh_ok") is True
    assert r_copy.get("actions", {}).get("all_tabs_compact_copy_en_ok") is True


def t3_pair_32(ctx: TestContext) -> None:
    """[F1+F7] Batch deleting 10 skills updates SyncView cleanly with low hub RSS/CPU."""
    ws = ctx.clone_workspace(init_git=False)
    for idx in range(10):
        write_skill_dir(ws.codex_dir / "skills", f"bulk-del-{idx:02d}")
        write_skill_dir(ws.claude_dir / "skills", f"bulk-del-{idx:02d}")

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    resp = hub.post(
        "/api/v1/skills/workbench/batch-delete",
        json_body={"items": [{"slug": f"bulk-del-{idx:02d}", "all": True} for idx in range(10)]},
    )
    assert_ok(resp, (200,), "batch-delete 10 skills")
    assert len(unwrap_obj(resp.json_data).get("deleted", [])) == 10

    assert ctx.hub_proc is not None
    fp = measure_process_footprint(ctx.hub_proc.pid, sample_duration_s=1.0)
    assert fp.rss_bytes < 25 * 1024 * 1024
    assert fp.cpu_percent <= 2.0


def t3_pair_33(ctx: TestContext) -> None:
    """[F2+F3] Noisy >80KB Codex session denoised in list, folded in detail, complete in ZIP."""
    ws = ctx.clone_workspace(init_git=False)
    records = [
        {"timestamp": "2026-11-26T10:00:00Z", "type": "session_meta", "payload": {"id": "pair33-codex"}},
        {"timestamp": "2026-11-26T10:00:01Z", "type": "response_item", "payload": {"role": "user", "content": AGENTS_BOILERPLATE}},
        {"timestamp": "2026-11-26T10:00:02Z", "type": "response_item", "payload": {"role": "user", "content": "<environment_context>d:/repo</environment_context>"}},
        {"timestamp": "2026-11-26T10:00:03Z", "type": "response_item", "payload": {"role": "user", "content": "PAIR33_REAL_START fix layout jank"}},
    ]
    pad = "detail-payload-" * 140
    for i in range(44):
        role = "assistant" if i % 2 == 0 else "user"
        txt = f"PAIR33 turn {i} {pad}" if i < 43 else "PAIR33_FINAL_TURN_TOKEN"
        records.append(
            {"timestamp": f"2026-11-26T10:{1 + i // 60:02d}:{i % 60:02d}Z", "type": "response_item", "payload": {"role": role, "content": txt}}
        )
    rollout = seed_codex_rollout(ws.codex_dir, "rollout-pair33", records)
    assert rollout.stat().st_size > 80 * 1024

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    hits = index_and_find_session(hub, client_filter="codex", query="PAIR33_REAL_START")
    hit = next(h for h in hits if h.get("external_session_id") == "pair33-codex")
    assert "# AGENTS.md instructions" not in hit.get("snippet", "")
    assert "PAIR33_REAL_START" in f"{hit.get('title', '')} {hit.get('snippet', '')}"

    detail = unwrap_obj(hub.get(f"/api/v1/sessions/{hit['id']}").json_data)
    assert len(detail.get("injected_instructions", [])) >= 2
    assert "PAIR33_FINAL_TURN_TOKEN" in detail["messages"][-1]["content"]

    exp = hub.get(f"/api/v1/sessions/{hit['id']}/export")
    assert_ok(exp, (200,), "pair33 single export")
    parsed = validate_session_export_zip(exp.body, expected_ids=[hit["id"]])
    sess = parsed["sessions"][hit["id"]]
    assert "PAIR33_FINAL_TURN_TOKEN" in sess["conversation_md"]
    assert sess["raw_bytes"] is not None


def t3_pair_34(ctx: TestContext) -> None:
    """[F2+F8] SessionsView detail drawer & folded instruction block satisfy copy & 960x640 overflow bounds."""
    ws = ctx.clone_workspace(init_git=False)
    seed_codex_rollout(
        ws.codex_dir,
        "rollout-pair34",
        [
            {"timestamp": "2026-11-26T10:00:00Z", "type": "session_meta", "payload": {"id": "pair34-session"}},
            {"timestamp": "2026-11-26T10:00:01Z", "type": "response_item", "payload": {"role": "user", "content": AGENTS_BOILERPLATE}},
            {"timestamp": "2026-11-26T10:00:02Z", "type": "response_item", "payload": {"role": "user", "content": "Check compact copy in SessionsView"}},
            {"timestamp": "2026-11-26T10:00:03Z", "type": "response_item", "payload": {"role": "assistant", "content": "Verified responsive layout."}},
        ],
    )
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    assert_ok(hub.post("/api/v1/sessions/index", json_body={}), (200,), "index")
    r_sess = run_ui_smoke(ctx, hub_url, "desktop-sessions-detail-zip")
    assert r_sess.get("actions", {}).get("injected_instructions_folded_verified") is True
    r_copy = run_ui_smoke(ctx, hub_url, "desktop-compact-copy-all")
    assert r_copy.get("actions", {}).get("narrow_960x640_zero_overflow") is True


def t3_pair_35(ctx: TestContext) -> None:
    """[F3+F7] Lazy-loaded SessionsView does not eagerly fetch session details on app startup."""
    ws = ctx.clone_workspace(init_git=False)
    seed_claude_session(
        ws.claude_dir,
        "D--synthetic-pair35",
        "pair35",
        [
            {"type": "user", "sessionId": "pair35-cl", "cwd": "d:/p35", "timestamp": "2026-11-26T10:00:00Z", "message": {"content": "Lazy load session check"}},
            {"type": "assistant", "sessionId": "pair35-cl", "timestamp": "2026-11-26T10:00:02Z", "message": {"content": "Reply"}},
        ],
    )
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    assert_ok(hub.post("/api/v1/sessions/index", json_body={}), (200,), "index")

    r_perf = run_ui_smoke(ctx, hub_url, "desktop-low-overhead-audit")
    assert r_perf.get("actions", {}).get("lazy_tab_fetch_verified") is True
    r_zip = run_ui_smoke(ctx, hub_url, "desktop-sessions-detail-zip")
    assert r_zip.get("actions", {}).get("full_detail_verified") is True


def t3_pair_36(ctx: TestContext) -> None:
    """[F4+F5] Mock8317Server online -> offline mid-session transition updates UsageView cleanly with zero PII."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)

    with Mock8317Server(mode="online") as mock8317:
        hub_url = ensure_sandbox_hub(ctx, ws, cpa_usage_url=mock8317.base_url)
        hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
        s_on = unwrap_obj(hub.get("/api/v1/usage/summary?days=30").json_data)
        assert s_on["sources"]["easy_cli_proxy"]["live_8317_online"] is True
        r_on = run_ui_smoke(ctx, hub_url, "desktop-usage-tab")
        assert r_on.get("actions", {}).get("zero_pii_in_usage_dom") is True

        mock8317.set_mode("closed")
        s_off = unwrap_obj(hub.get("/api/v1/usage/summary?days=30").json_data)
        assert s_off["sources"]["easy_cli_proxy"]["live_8317_online"] is False
        r_off = run_ui_smoke(ctx, hub_url, "desktop-usage-tab")
        assert r_off.get("actions", {}).get("usage_kpis_verified") is True


def t3_pair_37(ctx: TestContext) -> None:
    """[F4+F8] scripts/check_decoupling.py passes AND UsageView passes compact copy bounds."""
    proc = subprocess.run(
        [sys.executable, str(ctx.config.repo_root / "scripts" / "check_decoupling.py"), "--json"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    assert proc.returncode == 0
    assert json.loads(proc.stdout).get("passed") is True

    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)
    hub_url = ensure_sandbox_hub(ctx, ws)
    r_copy = run_ui_smoke(ctx, hub_url, "desktop-compact-copy-all")
    assert r_copy.get("actions", {}).get("all_tabs_compact_copy_zh_ok") is True


def t3_pair_38(ctx: TestContext) -> None:
    """[F5+F7] nav-usage lazy-fetches only on visit and renders SVG charts without feDropShadow/infinite anims."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)
    hub_url = ensure_sandbox_hub(ctx, ws)

    r_perf = run_ui_smoke(ctx, hub_url, "desktop-low-overhead-audit")
    acts = r_perf.get("actions", {})
    assert acts.get("lazy_tab_fetch_verified") is True
    assert acts.get("zero_svg_drop_shadow_verified") is True
    assert acts.get("zero_idle_infinite_animations") is True


def t3_pair_39(ctx: TestContext) -> None:
    """[F6+F8] 2-step quick capture (IdeasView, topbar, Ctrl+K) passes compact copy & zero overflow."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    create_project(hub, "Pair39 Idea Target", local_path=str(ws.project_dir))

    r_q = run_ui_smoke(ctx, hub.base_url, "desktop-ideas-quick-capture")
    assert r_q.get("actions", {}).get("in_page_quick_capture_verified") is True
    assert r_q.get("actions", {}).get("topbar_quick_capture_verified") is True
    r_c = run_ui_smoke(ctx, hub.base_url, "desktop-compact-copy-all")
    assert r_c.get("overflow") is False


def t3_pair_40(ctx: TestContext) -> None:
    """[F6+F4/F5] 2-step idea linked to project persists alongside UsageView queries & search_memory."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    proj = create_project(hub, "Pair40 Project", local_path=str(ws.project_dir))

    idea_resp = hub.post(
        "/api/v1/ideas",
        json_body={"content": "Track pair40 token usage spike alongside project backlog.", "project_id": proj["id"]},
    )
    assert_ok(idea_resp, (201,), "pair40 idea")
    assert_ok(hub.get("/api/v1/usage/summary?days=7"), (200,), "pair40 usage summary")
    ideas = unwrap_list(hub.get(f"/api/v1/ideas?project_id={proj['id']}").json_data, "ideas")
    assert len(ideas) == 1 and "pair40 token usage spike" in ideas[0]["body"]


def t3_pair_41(ctx: TestContext) -> None:
    """[F1+F3] Batch skill delete + session ZIP export preserve host paths and SQLite state across restart."""
    ws = ctx.clone_workspace(init_git=False)
    host_before = snapshot_paths()
    write_skill_dir(ws.codex_dir / "skills", "pair41-skill")
    seed_codex_rollout(
        ws.codex_dir,
        "rollout-pair41",
        [
            {"timestamp": "2026-11-26T10:00:00Z", "type": "session_meta", "payload": {"id": "pair41-sess"}},
            {"timestamp": "2026-11-26T10:00:01Z", "type": "response_item", "payload": {"role": "user", "content": "PAIR41_SESSION_MARKER"}},
        ],
    )

    hub_bin = ctx.config.hub_bin
    assert hub_bin is not None
    p1 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=client_env(ws))
    try:
        hc1 = HttpClient(p1.base_url, timeout=ctx.config.timeout_s)
        assert_ok(
            hc1.post("/api/v1/skills/workbench/batch-delete", json_body={"items": [{"slug": "pair41-skill", "all": True}]}),
            (200,),
            "pair41 batch-delete",
        )
        hits = index_and_find_session(hc1, client_filter="codex", query="PAIR41_SESSION_MARKER")
        sid = hits[0]["id"]
        exp = hc1.get(f"/api/v1/sessions/{sid}/export")
        assert_ok(exp, (200,), "pair41 export")
        validate_session_export_zip(exp.body, expected_ids=[sid])
    finally:
        p1.stop()

    p2 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=client_env(ws))
    try:
        hc2 = HttpClient(p2.base_url, timeout=ctx.config.timeout_s)
        assert_ok(hc2.get(f"/api/v1/sessions/{sid}"), (200,), "pair41 detail after restart")
    finally:
        p2.stop()

    host_after = snapshot_paths()
    assert_paths_unchanged(host_before, host_after)


def t3_pair_42(ctx: TestContext) -> None:
    """[F5+F6] Topbar hosts nav-usage and topbar-quick-idea with zero masthead jump and 960x640 fit."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    create_project(hub, "Pair42 Project", local_path=str(ws.project_dir))

    r_all = run_ui_smoke(ctx, hub_url, "desktop-all-views", expect_usage=True)
    assert r_all.get("actions", {}).get("zero_jank_tabs_verified") is True
    r_copy = run_ui_smoke(ctx, hub_url, "desktop-compact-copy-all")
    assert r_copy.get("actions", {}).get("narrow_960x640_zero_overflow") is True


def t3_pair_43(ctx: TestContext) -> None:
    """[R01+R02] ECPA 配置面板 + EasyMode + RoutingMap in Light & Dark with unified Work Flow /icon.svg."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir, mirrored_dedup=True)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    create_project(hub, "Pair43 R01 R02", local_path=str(ws.project_dir))

    r_cfg = run_ui_smoke(ctx, hub_url, "ecpa-config-all-tabs", timeout_s=120.0)
    assert r_cfg.get("actions", {}).get("ecpa_7tabs_light_verified") is True
    assert r_cfg.get("actions", {}).get("ecpa_dark_isolation_verified") is True
    r_ico = run_ui_smoke(ctx, hub_url, "icons-brand-audit", timeout_s=120.0)
    assert r_ico.get("actions", {}).get("zero_dom_logo_jpg") is True
    assert r_ico.get("actions", {}).get("ecpa_brand_uses_workflow_icon") is True
    assert r_ico.get("actions", {}).get("easymode_brand_uses_workflow_icon") is True


def t3_pair_44(ctx: TestContext) -> None:
    """[R01+R03] ConfigManagement toggles/dialogs + UsageRecords 7 subtabs + Overview charts/transitions."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir, mirrored_dedup=True)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    create_project(hub, "Pair44 R01 R03", local_path=str(ws.project_dir))

    r_cfg = run_ui_smoke(ctx, hub_url, "ecpa-config-all-tabs", timeout_s=120.0)
    assert r_cfg.get("actions", {}).get("ecpa_switch_footer_verified") is True
    assert r_cfg.get("actions", {}).get("ecpa_apikeys_modal_verified") is True
    r_mot = run_ui_smoke(ctx, hub_url, "motion-visual-effects", timeout_s=120.0)
    assert r_mot.get("actions", {}).get("overview_visual_effects_ok") is True
    assert r_mot.get("actions", {}).get("ecpa_visual_surfaces_ok") is True


def t3_pair_45(ctx: TestContext) -> None:
    """[R02+R03] Work Flow & ECPA brand/Lottie/OSS icons alongside animated status panels & micro-motion."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir, mirrored_dedup=True)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    create_project(hub, "Pair45 R02 R03", local_path=str(ws.project_dir))

    r_mot = run_ui_smoke(ctx, hub_url, "motion-visual-effects", timeout_s=120.0)
    assert r_mot.get("actions", {}).get("overview_micro_motion_ok") is True
    r_ico = run_ui_smoke(ctx, hub_url, "icons-brand-audit", timeout_s=120.0)
    assert r_ico.get("actions", {}).get("zero_broken_images_or_empty_svgs") is True
    assert r_ico.get("actions", {}).get("ecpa_brand_uses_workflow_icon") is True


def t3_pair_46(ctx: TestContext) -> None:
    """[R01+Responsive] ConfigManagement + McpSkillsPage (dark SyncView) + SettingsView across 1440/960/390."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    create_project(hub, "Pair46 Responsive", local_path=str(ws.project_dir))

    r_cfg = run_ui_smoke(ctx, hub_url, "ecpa-config-all-tabs", timeout_s=120.0)
    assert r_cfg.get("actions", {}).get("ecpa_config_responsive_verified") is True
    r_oth = run_ui_smoke(ctx, hub_url, "ecpa-other-panels", timeout_s=120.0)
    assert r_oth.get("actions", {}).get("ecpa_dark_syncview_verified") is True
    assert r_oth.get("actions", {}).get("workflow_settings_verified") is True


def t3_pair_47(ctx: TestContext) -> None:
    """[R03+ReducedMotion] End-to-end navigation, modals & overview/ECPA visual panels under reduced-motion."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir, mirrored_dedup=True)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    create_project(hub, "Pair47 Reduced Motion", local_path=str(ws.project_dir))

    r_mot = run_ui_smoke(ctx, hub_url, "motion-visual-effects", timeout_s=120.0)
    assert r_mot.get("actions", {}).get("reduced_motion_ok") is True
    assert r_mot.get("actions", {}).get("modal_escape_timings_ok") is True


def t3_pair_48(ctx: TestContext) -> None:
    """[R01+CommandPalette] Ctrl+K deep-links (nav-usage, nav-sync, nav-sessions->agent-usage) + dark ECPA layout."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir, mirrored_dedup=True)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    create_project(hub, "Pair48 CommandPalette", local_path=str(ws.project_dir))

    r_oth = run_ui_smoke(ctx, hub_url, "ecpa-other-panels", timeout_s=120.0)
    assert r_oth.get("actions", {}).get("command_palette_ecpa_deeplinks_verified") is True
    assert r_oth.get("actions", {}).get("ecpa_dark_syncview_verified") is True


def get_tier3_tests() -> list[TestCase]:
    return [
        TestCase("T3-PAIR-31", 3, "E01", "[F1+F8] Batch delete UI satisfies compact copy & zero overflow in ZH/EN", ["hub", "ui", "playwright", "workspace"], t3_pair_31),
        TestCase("T3-PAIR-32", 3, "E01", "[F1+F7] Batch deleting 10 skills keeps hub RSS < 25 MiB & CPU <= 2%", ["hub", "workspace"], t3_pair_32),
        TestCase("T3-PAIR-33", 3, "E02", "[F2+F3] Noisy >80KB Codex session denoised, folded & complete in ZIP", ["hub", "workspace"], t3_pair_33),
        TestCase("T3-PAIR-34", 3, "E02", "[F2+F8] SessionsView detail & folded instructions fit compact copy & 960x640", ["hub", "ui", "playwright", "workspace"], t3_pair_34),
        TestCase("T3-PAIR-35", 3, "E03", "[F3+F7] SessionsView lazy-loads list & detail without startup eager fetch", ["hub", "ui", "playwright", "workspace"], t3_pair_35),
        TestCase("T3-PAIR-36", 3, "E04", "[F4+F5] Mock8317Server online->offline transition updates UsageView cleanly", ["hub", "ui", "playwright", "workspace"], t3_pair_36),
        TestCase("T3-PAIR-37", 3, "E04", "[F4+F8] check_decoupling.py passes & UsageView obeys compact copy bounds", ["hub", "ui", "playwright", "workspace"], t3_pair_37),
        TestCase("T3-PAIR-38", 3, "E05", "[F5+F7] nav-usage lazy-fetches on visit with zero feDropShadow or infinite CSS", ["hub", "ui", "playwright", "workspace"], t3_pair_38),
        TestCase("T3-PAIR-39", 3, "E06", "[F6+F8] 2-step quick capture (IdeasView + topbar) meets compact copy bounds", ["hub", "ui", "playwright", "workspace"], t3_pair_39),
        TestCase("T3-PAIR-40", 3, "E06", "[F6+F4/F5] 2-step idea persists alongside UsageView aggregation", ["hub", "workspace"], t3_pair_40),
        TestCase("T3-PAIR-41", 3, "E03", "[F1+F3] Batch delete + ZIP export preserve host paths across hub restart", ["hub", "workspace"], t3_pair_41),
        TestCase("T3-PAIR-42", 3, "E05", "[F5+F6] Topbar hosts nav-usage & topbar-quick-idea with zero masthead jank", ["hub", "ui", "playwright", "workspace"], t3_pair_42),
        TestCase("T3-PAIR-43", 3, "R02", "[R01+R02] ECPA 配置面板 + EasyMode in light/dark with unified Work Flow /icon.svg", ["hub", "ui", "playwright", "workspace"], t3_pair_43),
        TestCase("T3-PAIR-44", 3, "R01", "[R01+R03] ConfigManagement controls + UsageRecords 7 subtabs + Overview charts", ["hub", "ui", "playwright", "workspace"], t3_pair_44),
        TestCase("T3-PAIR-45", 3, "R02", "[R02+R03] Work Flow & ECPA brand/Lottie/OSS icons alongside animated panels", ["hub", "ui", "playwright", "workspace"], t3_pair_45),
        TestCase("T3-PAIR-46", 3, "R01", "[R01+Responsive] ConfigManagement + dark SyncView + SettingsView at 1440/960/390", ["hub", "ui", "playwright", "workspace"], t3_pair_46),
        TestCase("T3-PAIR-47", 3, "R03", "[R03+ReducedMotion] Full navigation, modals & visual panels under reduced-motion", ["hub", "ui", "playwright", "workspace"], t3_pair_47),
        TestCase("T3-PAIR-48", 3, "R01", "[R01+CommandPalette] Ctrl+K deep-links (usage, sync, agent-usage) + dark ECPA", ["hub", "ui", "playwright", "workspace"], t3_pair_48),
    ]
