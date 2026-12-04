"""Tier 4 real-world end-to-end application scenarios for E01–E08 (T4-SCEN-11..16)."""

from __future__ import annotations

import json
import subprocess
import sys
import time
from typing import TYPE_CHECKING

from lib.clients import HttpClient
from lib.config import TestCase
from lib.desktop_perf import (
    BASELINE_MEMORY_MB,
    check_desktop_singleton_mutex,
    sample_process_tree_idle,
)
from lib.sandbox import ManagedProcess, assert_paths_unchanged, create_junction, snapshot_paths
from lib.usage_fixtures import (
    Mock8317Server,
    seed_full_usage_sandbox,
    snapshot_tree_sha256,
)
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
    upsert_antigravity_db_session,
    write_skill_dir,
)
from .e02_sessions_denoise import AGENTS_BOILERPLATE

if TYPE_CHECKING:
    from lib.sandbox import TestContext


def t4_scen_11(ctx: TestContext) -> None:
    """[F1] End-to-End Skill Lifecycle & Safe Cleanup (Unified + Per-Client + Readonly + Junction + Backup)."""
    ws = ctx.clone_workspace(init_git=False)

    # Mixed skills: shared junction (agents->claude), writable AG-only, UI batch skills, builtin .system, AG plugin
    shared_target = write_skill_dir(ws.agents_hub_dir / "skills", "scen11-shared", companion={"run.txt": "keep-claude"})
    create_junction(ws.claude_dir / "skills" / "scen11-shared", shared_target)
    write_skill_dir(ws.antigravity_dir / "config" / "skills", "scen11-ag-only")
    write_skill_dir(ws.codex_dir / "skills" / ".system", "scen11-ro-builtin")
    write_skill_dir(ws.antigravity_dir / "config" / "plugins" / "p1" / "skills", "scen11-ro-plugin")
    for slug in ("ui-batch-u1", "ui-batch-u2", "ui-client-c1", "ui-client-c2"):
        write_skill_dir(ws.codex_dir / "skills", slug)
        write_skill_dir(ws.claude_dir / "skills", slug)

    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    # UI batch delete flow
    r_ui = run_ui_smoke(ctx, hub_url, "desktop-skills-batch-delete")
    assert r_ui.get("actions", {}).get("unified_batch_deleted") is True
    assert r_ui.get("actions", {}).get("per_client_batch_deleted") is True
    assert r_ui.get("actions", {}).get("readonly_guard_verified") is True

    # API mixed batch delete: shared (codex only), ag-only (all), readonly (skipped)
    resp = hub.post(
        "/api/v1/skills/workbench/batch-delete",
        json_body={
            "items": [
                {"slug": "scen11-shared", "clients": ["codex"]},
                {"slug": "scen11-ag-only", "all": True},
                {"slug": "scen11-ro-builtin", "all": True},
                {"slug": "scen11-ro-plugin", "all": True},
            ]
        },
    )
    assert_ok(resp, (200,), "scen11 batch-delete")
    data = unwrap_obj(resp.json_data)
    assert set(data.get("deleted", [])) == {"scen11-shared", "scen11-ag-only"}
    assert {"scen11-ro-builtin", "scen11-ro-plugin"}.issubset(set(data.get("skipped_readonly", [])))
    assert (ws.claude_dir / "skills" / "scen11-shared" / "run.txt").read_text(encoding="utf-8") == "keep-claude"
    assert (ws.codex_dir / "skills" / ".system" / "scen11-ro-builtin" / "SKILL.md").is_file()
    assert (ws.antigravity_dir / "config" / "plugins" / "p1" / "skills" / "scen11-ro-plugin" / "SKILL.md").is_file()
    assert len(list((ws.data_dir / "backups" / "skills").glob("*"))) >= 2


def t4_scen_12(ctx: TestContext) -> None:
    """[F2+F3] Multi-Client Session Audit (Denoised Summary, Folded Instructions, >80KB Detail, Single & Batch ZIP)."""
    ws = ctx.clone_workspace(init_git=False)

    # 1. Noisy >80KB Codex .jsonl.zst
    codex_recs = [
        {"timestamp": "2026-11-26T10:00:00Z", "type": "session_meta", "payload": {"id": "scen12-codex-zst"}},
        {"timestamp": "2026-11-26T10:00:01Z", "type": "response_item", "payload": {"role": "user", "content": AGENTS_BOILERPLATE}},
        {"timestamp": "2026-11-26T10:00:02Z", "type": "response_item", "payload": {"role": "user", "content": "SCEN12_CLEAN_START audit multi-client sessions"}},
    ]
    pad = "scen12-content-" * 140
    for i in range(48):
        role = "assistant" if i % 2 == 0 else "user"
        txt = f"Turn {i} {pad}" if i < 47 else "SCEN12_FINAL_TURN_90KB"
        codex_recs.append(
            {"timestamp": f"2026-11-26T10:{1 + i // 60:02d}:{i % 60:02d}Z", "type": "response_item", "payload": {"role": role, "content": txt}}
        )
    seed_codex_rollout(ws.codex_dir, "rollout-scen12", codex_recs, zst=True)

    # 2. Claude session
    seed_claude_session(
        ws.claude_dir,
        "D--synthetic-scen12",
        "scen12-claude",
        [
            {"type": "user", "sessionId": "scen12-claude", "cwd": "d:/s12", "timestamp": "2026-11-26T10:00:00Z", "message": {"content": "<system-reminder>skip</system-reminder>\nSCEN12_CLAUDE_PROMPT"}},
            {"type": "assistant", "sessionId": "scen12-claude", "timestamp": "2026-11-26T10:00:04Z", "message": {"content": "Claude response ready"}},
        ],
    )

    # 3. Antigravity DB session
    upsert_antigravity_db_session(
        ws.antigravity_dir,
        conv_id="scen12-ag",
        title="SCEN12 Antigravity Audit",
        preview="SCEN12_AG_PROMPT",
        user_body="SCEN12_AG_PROMPT",
        agent_body="Antigravity response ready",
    )

    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    hits = index_and_find_session(hub)
    by_ext = {h.get("external_session_id"): h for h in hits}
    c_hit = by_ext["scen12-codex-zst"]
    assert "# AGENTS.md instructions" not in c_hit.get("snippet", "")
    assert "SCEN12_CLEAN_START" in f"{c_hit.get('title', '')} {c_hit.get('snippet', '')}"

    r_ui = run_ui_smoke(ctx, hub_url, "desktop-sessions-detail-zip")
    assert r_ui.get("actions", {}).get("injected_instructions_folded_verified") is True
    assert r_ui.get("actions", {}).get("full_detail_verified") is True
    assert r_ui.get("actions", {}).get("single_zip_downloaded") is True
    assert r_ui.get("actions", {}).get("batch_zip_downloaded") is True

    ids = [by_ext["scen12-codex-zst"]["id"], by_ext["scen12-claude"]["id"], by_ext["scen12-ag"]["id"]]
    batch_zip = hub.post("/api/v1/sessions/export-zip", json_body={"ids": ids})
    assert_ok(batch_zip, (200,), "scen12 batch export-zip")
    parsed = validate_session_export_zip(batch_zip.body, expected_min_sessions=3, expected_ids=ids)
    assert "SCEN12_FINAL_TURN_90KB" in parsed["sessions"][ids[0]]["conversation_md"]


def t4_scen_13(ctx: TestContext) -> None:
    """[F4+F5] Zero-Config Read-Only Usage Dashboard (Online Mock8317 -> Offline + Mirrored Dedup + Zero PII/Mutation)."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir, mirrored_dedup=True, readonly_dbs=True)

    cpa_before = snapshot_tree_sha256(ws.cpa_data_dir)
    ct_before = snapshot_tree_sha256(ws.cockpit_tools_dir)

    with Mock8317Server(mode="online") as mock8317:
        hub_url = ensure_sandbox_hub(ctx, ws, cpa_usage_url=mock8317.base_url)
        hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

        r_on = run_ui_smoke(ctx, hub_url, "desktop-usage-tab")
        assert r_on.get("actions", {}).get("usage_kpis_verified") is True
        assert r_on.get("actions", {}).get("zero_pii_in_usage_dom") is True

        # Switch Mock8317 offline
        mock8317.set_mode("closed")
        r_off = run_ui_smoke(ctx, hub_url, "desktop-usage-tab")
        assert r_off.get("actions", {}).get("usage_kpis_verified") is True

        summary_txt = hub.get("/api/v1/usage/summary?days=30").text
        assert "example.invalid" not in summary_txt
        assert "wp-e2e-synthetic-api-key" not in summary_txt

    assert snapshot_tree_sha256(ws.cpa_data_dir) == cpa_before
    assert snapshot_tree_sha256(ws.cockpit_tools_dir) == ct_before


def t4_scen_14(ctx: TestContext) -> None:
    """[F6+F8] Global 2-Step Idea Capture Workflow (Topbar + IdeasView + Ctrl+K + Restart + Tag Enrichment)."""
    ws = ctx.clone_workspace(init_git=False)
    hub_bin = ctx.config.hub_bin
    assert hub_bin is not None

    p1 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=client_env(ws))
    try:
        hc1 = HttpClient(p1.base_url, timeout=ctx.config.timeout_s)
        proj_a = create_project(hc1, "Scenario14 Project A", local_path=str(ws.project_dir))

        r_q = run_ui_smoke(ctx, p1.base_url, "desktop-ideas-quick-capture")
        assert r_q.get("actions", {}).get("in_page_quick_capture_verified") is True
        assert r_q.get("actions", {}).get("topbar_quick_capture_verified") is True
        r_k = run_ui_smoke(ctx, p1.base_url, "desktop-ctrl-k")
        assert r_k.get("actions", {}).get("ctrl_k_idea_captured") is True

        ideas_before = unwrap_list(hc1.get("/api/v1/ideas").json_data, "ideas")
        assert len(ideas_before) >= 3
        first_id = ideas_before[0]["id"]
        assert_ok(hc1.patch(f"/api/v1/ideas/{first_id}", json_body={"tags": ["scen14"]}), (200,), "patch tag")
        _ = proj_a
    finally:
        p1.stop()

    p2 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=client_env(ws))
    try:
        hc2 = HttpClient(p2.base_url, timeout=ctx.config.timeout_s)
        ideas_after = unwrap_list(hc2.get("/api/v1/ideas").json_data, "ideas")
        assert len(ideas_after) >= len(ideas_before)
        enriched = next(i for i in ideas_after if i["id"] == first_id)
        assert "scen14" in enriched.get("tags", [])
    finally:
        p2.stop()


def t4_scen_15(ctx: TestContext) -> None:
    """[F7] 30s+ Idle Resource Benchmark (WorkPlatform.exe + msedgewebview2.exe CPU<=1%, GPU<=1%, RAM < 184.7 MB & stable)."""
    ws = ctx.clone_workspace(init_git=False)
    if check_desktop_singleton_mutex():
        raise AssertionError(
            "Cannot run WorkPlatform.exe 30s idle benchmark while another WorkPlatform.exe instance "
            "holds Local\\WorkPlatformDesktopSingleton mutex. Close existing WorkPlatform.exe first."
        )

    desktop_proc = ctx.ensure_desktop()
    # Allow WebView2 and initial route settle (5s) before 30s idle observation window
    time.sleep(5.0)
    perf = sample_process_tree_idle(desktop_proc.pid, duration_s=30.0, interval_s=1.0, sample_gpu=True)

    summary = (
        f"WorkPlatform.exe+WebView2 30s idle: avg_cpu={perf.avg_cpu_percent}% (max={perf.max_cpu_percent}%), "
        f"gpu_avail={perf.gpu_available}, gpu={'N/A' if not perf.gpu_available else f'{perf.avg_gpu_percent}%'}, "
        f"priv_ws_avg={perf.avg_private_working_set_mb}MB (ws={perf.avg_working_set_mb}MB, "
        f"commit={perf.avg_private_mb}MB, baseline={BASELINE_MEMORY_MB}MB, "
        f"reduction={perf.memory_reduction_pct}%, growth={perf.memory_growth_pct}%)"
    )
    print(f"       [T4-SCEN-15] {summary}")
    assert perf.passed_cpu, f"Idle CPU > 1.0%: {summary}"
    if sys.platform == "win32":
        assert perf.gpu_available, f"Expected Windows PDH GPU sampling available: {summary}"
    assert perf.passed_gpu, f"Idle GPU > 1.0%: {summary}"
    assert perf.avg_private_working_set_mb > 0.0, (
        f"Expected positive Private WS RAM measurement, got {perf.avg_private_working_set_mb} MB: {summary}"
    )
    assert perf.second_half_avg_mb > 0.0, (
        f"Expected positive second-half Private WS RAM measurement, got {perf.second_half_avg_mb} MB: {summary}"
    )
    assert perf.passed_memory, f"Idle memory failed (< {BASELINE_MEMORY_MB} MB & growth <= 5%): {summary}"


def t4_scen_16(ctx: TestContext) -> None:
    """[F1-F8] Full Workspace UI Smoke + Static Decoupling/Security + External Host Non-Mutation Gate."""
    ws = ctx.clone_workspace(init_git=False)
    host_before = snapshot_paths()
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir, mirrored_dedup=True)

    with Mock8317Server(mode="online") as mock8317:
        hub_url = ensure_sandbox_hub(ctx, ws, cpa_usage_url=mock8317.base_url)
        hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
        create_project(hub, "Scen16 Regression Project", local_path=str(ws.project_dir))

        r_all = run_ui_smoke(ctx, hub_url, "all", expect_usage=True, timeout_s=120.0)
        assert r_all.get("passed") is True
        r_copy = run_ui_smoke(ctx, hub_url, "desktop-compact-copy-all")
        assert r_copy.get("passed") is True
        r_perf = run_ui_smoke(ctx, hub_url, "desktop-low-overhead-audit")
        assert r_perf.get("passed") is True

    proc = subprocess.run(
        [sys.executable, str(ctx.config.repo_root / "scripts" / "check_decoupling.py"), "--json"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    assert proc.returncode == 0
    assert json.loads(proc.stdout).get("passed") is True

    host_after = snapshot_paths()
    assert_paths_unchanged(host_before, host_after)


def t4_scen_17(ctx: TestContext) -> None:
    """[R01+R03] Full User Onboarding & Configuration Journey across Overview, Settings & all 7 ECPA Config tabs."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir, mirrored_dedup=True)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    create_project(hub, "Scen17 Onboarding", local_path=str(ws.project_dir), next_action="Configure ECPA")

    r_mot = run_ui_smoke(ctx, hub_url, "motion-visual-effects", timeout_s=120.0)
    assert r_mot.get("actions", {}).get("overview_visual_effects_ok") is True
    assert r_mot.get("actions", {}).get("board_drawer_no_stall_ok") is True

    r_cfg = run_ui_smoke(ctx, hub_url, "ecpa-config-all-tabs", timeout_s=120.0)
    acts = r_cfg.get("actions", {})
    assert acts.get("ecpa_config_search_verified") is True
    assert acts.get("ecpa_7tabs_light_verified") is True
    assert acts.get("ecpa_2col_grid_verified") is True
    assert acts.get("ecpa_switch_footer_verified") is True
    assert acts.get("ecpa_apikeys_modal_verified") is True
    assert acts.get("ecpa_dark_isolation_verified") is True
    assert acts.get("ecpa_payload_dark_thumb_verified") is True
    assert r_cfg.get("overflow") is False


def t4_scen_18(ctx: TestContext) -> None:
    """[R01] Cross-View ECPA Monitoring, Skills Sync, Easy Mode & Ctrl+K Deep-Link Journey."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir, mirrored_dedup=True)
    with Mock8317Server(mode="online") as mock8317:
        hub_url = ensure_sandbox_hub(ctx, ws, cpa_usage_url=mock8317.base_url)
        hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
        create_project(hub, "Scen18 Monitoring", local_path=str(ws.project_dir))

        r_oth = run_ui_smoke(ctx, hub_url, "ecpa-other-panels", timeout_s=120.0)
        acts = r_oth.get("actions", {})
        assert acts.get("ecpa_other_panels_verified") is True
        assert acts.get("ecpa_usage_7subtabs_verified") is True
        assert acts.get("ecpa_dark_syncview_verified") is True
        assert acts.get("ecpa_easy_mode_verified") is True
        assert acts.get("workflow_settings_verified") is True
        assert acts.get("command_palette_ecpa_deeplinks_verified") is True


def t4_scen_19(ctx: TestContext) -> None:
    """[R02] Release Asset & Desktop Brand Integrity Audit (web/public, web/dist, web/src, wp-desktop icons/tray, decoupling)."""
    from .r02_icons_assets import t1_r02_01, t1_r02_02, t1_r02_03, t1_r02_04, t2_r02_02, t2_r02_03, t2_r02_04

    t1_r02_03(ctx)
    t2_r02_03(ctx)
    t1_r02_04(ctx)
    t2_r02_04(ctx)
    t2_r02_02(ctx)
    t1_r02_01(ctx)
    t1_r02_02(ctx)

    proc = subprocess.run(
        [sys.executable, str(ctx.config.repo_root / "scripts" / "check_decoupling.py"), "--json"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    assert proc.returncode == 0
    assert json.loads(proc.stdout).get("passed") is True


def t4_scen_20(ctx: TestContext) -> None:
    """[R03] Multi-Viewport Visual Polish & Motion Stress Journey (1440/960/390, light/dark, reduced-motion, WebGL fallback)."""
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir, mirrored_dedup=True)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    create_project(hub, "Scen20 Motion Stress", local_path=str(ws.project_dir))

    r_mot = run_ui_smoke(ctx, hub_url, "motion-visual-effects", timeout_s=120.0)
    acts = r_mot.get("actions", {})
    assert acts.get("rapid_tab_transitions_ok") is True
    assert acts.get("modal_escape_timings_ok") is True
    assert acts.get("motion_responsive_overflow_free") is True
    assert acts.get("reduced_motion_ok") is True
    assert acts.get("webgl_disabled_fallback_ok") is True

    r_cfg = run_ui_smoke(ctx, hub_url, "ecpa-config-all-tabs", timeout_s=120.0)
    assert r_cfg.get("actions", {}).get("ecpa_config_responsive_verified") is True


def get_tier4_tests() -> list[TestCase]:
    return [
        TestCase("T4-SCEN-11", 4, "E01", "[F1] End-to-End Skill Lifecycle & Safe Batch Cleanup", ["hub", "ui", "playwright", "workspace"], t4_scen_11),
        TestCase("T4-SCEN-12", 4, "E02", "[F2+F3] Multi-Client Session Audit, Denoised Summary & Batch ZIP Export", ["hub", "ui", "playwright", "workspace"], t4_scen_12),
        TestCase("T4-SCEN-13", 4, "E04", "[F4+F5] Zero-Config Read-Only Usage Dashboard Online->Offline & Dedup", ["hub", "ui", "playwright", "workspace"], t4_scen_13),
        TestCase("T4-SCEN-14", 4, "E06", "[F6+F8] Global 2-Step Idea Capture Workflow & Restart Persistence", ["hub", "ui", "playwright", "workspace"], t4_scen_14),
        TestCase("T4-SCEN-15", 4, "E07", "[F7] 30s+ Idle Resource Benchmark on WorkPlatform.exe + WebView2", ["desktop", "workspace"], t4_scen_15),
        TestCase("T4-SCEN-16", 4, "E08", "[F1-F8] Full Workspace UI Smoke + Decoupling + External Non-Mutation Gate", ["hub", "ui", "playwright", "workspace"], t4_scen_16),
        TestCase("T4-SCEN-17", 4, "R01", "[R01+R03] Full User Onboarding & Configuration Journey across Overview, Settings & 7 ECPA tabs", ["hub", "ui", "playwright", "workspace"], t4_scen_17),
        TestCase("T4-SCEN-18", 4, "R01", "[R01] Cross-View ECPA Monitoring, Skills Sync, Easy Mode & Ctrl+K Deep-Link Journey", ["hub", "ui", "playwright", "workspace"], t4_scen_18),
        TestCase("T4-SCEN-19", 4, "R02", "[R02] Release Asset & Desktop Brand Integrity Audit (Web + Desktop Icons + Tray + Decoupling)", ["hub", "ui", "playwright", "workspace"], t4_scen_19),
        TestCase("T4-SCEN-20", 4, "R03", "[R03] Multi-Viewport Visual Polish & Motion Stress Journey (1440/960/390, ReducedMotion, WebGL Fallback)", ["hub", "ui", "playwright", "workspace"], t4_scen_20),
    ]
