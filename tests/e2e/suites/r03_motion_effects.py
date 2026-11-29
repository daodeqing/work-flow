"""Requirement-driven Tier 1 & Tier 2 E2E suites for R03 (UI Motion, Transitions & 2D/3D/Canvas/Lottie Visuals)."""

from __future__ import annotations

import json
from typing import TYPE_CHECKING

from lib.clients import HttpClient
from lib.config import TestCase
from lib.usage_fixtures import seed_full_usage_sandbox

from .common import create_project, ensure_sandbox_hub, run_ui_smoke

if TYPE_CHECKING:
    from lib.sandbox import TestContext


def _seed_motion_project(ctx: TestContext) -> str:
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir, mirrored_dedup=True)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    create_project(hub, "R03 Motion Project", local_path=str(ws.project_dir), next_action="Verify motion")
    return hub_url


def t1_r03_01(ctx: TestContext) -> None:
    """Smooth Work Flow & ECPA tab/sub-view transitions with settled opacity >= 0.9 and zero errors."""
    hub_url = _seed_motion_project(ctx)
    rep = run_ui_smoke(ctx, hub_url, "motion-visual-effects", timeout_s=120.0)
    assert rep.get("actions", {}).get("rapid_tab_transitions_ok") is True


def t1_r03_02(ctx: TestContext) -> None:
    """Interactive micro-motion non-obstruction (BoardView drawer, OverviewView pills/cards) & modal Escape <= 400ms."""
    hub_url = _seed_motion_project(ctx)
    rep = run_ui_smoke(ctx, hub_url, "motion-visual-effects", timeout_s=120.0)
    acts = rep.get("actions", {})
    assert acts.get("board_drawer_no_stall_ok") is True
    assert acts.get("overview_micro_motion_ok") is True
    assert acts.get("modal_escape_timings_ok") is True


def t1_r03_03(ctx: TestContext) -> None:
    """Work Flow OverviewView LottieSyncBeacon, StatusDistributionChart donut & ActivityTimelineChart spline."""
    hub_url = _seed_motion_project(ctx)
    rep = run_ui_smoke(ctx, hub_url, "motion-visual-effects", timeout_s=120.0)
    assert rep.get("actions", {}).get("overview_visual_effects_ok") is True


def t1_r03_04(ctx: TestContext) -> None:
    """ECPA Kernel/RoutingMap/Usage visual panels & M3 2D/3D <canvas> surfaces render with positive bounds."""
    hub_url = _seed_motion_project(ctx)
    rep = run_ui_smoke(ctx, hub_url, "motion-visual-effects", timeout_s=120.0)
    acts = rep.get("actions", {})
    assert acts.get("ecpa_visual_surfaces_ok") is True
    assert acts.get("adversarial_mid_animation_ok") is True
    overview_canvas_cnt = int(acts.get("overview_canvas_count", 0))
    ecpa_canvas_cnt = int(acts.get("ecpa_canvas_count", 0))
    assert overview_canvas_cnt >= 1, (
        f"Expected >= 1 rendered M3 2D/3D <canvas> surface in OverviewView, got {overview_canvas_cnt}"
    )
    assert ecpa_canvas_cnt >= 1, (
        f"Expected >= 1 rendered M3 2D/3D <canvas> surface in ECPA (Kernel/RoutingMap/Usage), got {ecpa_canvas_cnt}"
    )


def t1_r03_05(ctx: TestContext) -> None:
    """Headless Chromium WebGL-safe fallback & prefers-reduced-motion: reduce emulation with zero errors."""
    hub_url = _seed_motion_project(ctx)
    rep = run_ui_smoke(ctx, hub_url, "motion-visual-effects", timeout_s=120.0)
    acts = rep.get("actions", {})
    assert acts.get("reduced_motion_ok") is True
    assert acts.get("webgl_disabled_fallback_ok") is True


def t2_r03_01(ctx: TestContext) -> None:
    """Rapid 2x tab-switching stress test without stale backdrop traps or frozen opacity: 0."""
    hub_url = _seed_motion_project(ctx)
    rep = run_ui_smoke(ctx, hub_url, "motion-visual-effects", timeout_s=120.0)
    assert rep.get("actions", {}).get("rapid_tab_transitions_ok") is True


def t2_r03_02(ctx: TestContext) -> None:
    """Modal open + Escape dismissal <= 400ms across CommandPalette, QuickIdea, CoreHealth & ApiKeys dialogs."""
    hub_url = _seed_motion_project(ctx)
    rep = run_ui_smoke(ctx, hub_url, "motion-visual-effects", timeout_s=120.0)
    assert rep.get("actions", {}).get("modal_escape_timings_ok") is True


def t2_r03_03(ctx: TestContext) -> None:
    """Responsive canvas/chart/3D container containment across 1440x900, 960x640, and 390x844."""
    hub_url = _seed_motion_project(ctx)
    rep = run_ui_smoke(ctx, hub_url, "motion-visual-effects", timeout_s=120.0)
    assert rep.get("actions", {}).get("motion_responsive_overflow_free") is True
    assert rep.get("overflow") is False


def t2_r03_04(ctx: TestContext) -> None:
    """M3 packages (three, @types/three, konva, shifty) present in package.json, pnpm-lock.yaml & vite manualChunks."""
    web_dir = ctx.config.repo_root / "web"
    pkg = json.loads((web_dir / "package.json").read_text(encoding="utf-8"))
    deps = pkg.get("dependencies", {})
    dev_deps = pkg.get("devDependencies", {})
    all_pkgs = {**deps, **dev_deps}
    for name in ("three", "konva", "shifty"):
        assert name in deps, f"web/package.json dependencies missing M3 library {name!r}"
    assert "@types/three" in all_pkgs, "web/package.json missing @types/three"

    lock_txt = (web_dir / "pnpm-lock.yaml").read_text(encoding="utf-8")
    for name in ("three", "konva", "shifty"):
        assert f"{name}:" in lock_txt or f"/{name}@" in lock_txt or f"'{name}'" in lock_txt, (
            f"web/pnpm-lock.yaml missing lock entry for {name!r} (frozen-lockfile parity)"
        )

    vite_txt = (web_dir / "vite.config.ts").read_text(encoding="utf-8")
    for name in ("three", "konva", "shifty"):
        assert name in vite_txt, f"web/vite.config.ts manualChunks missing chunk-split for {name!r}"


def t2_r03_05(ctx: TestContext) -> None:
    """Strict WebGL-disabled simulation yields clean 2D Canvas/SVG fallback with zero console/page errors."""
    hub_url = _seed_motion_project(ctx)
    rep = run_ui_smoke(ctx, hub_url, "motion-visual-effects", timeout_s=120.0)
    assert rep.get("actions", {}).get("webgl_disabled_fallback_ok") is True


def get_tier1_tests() -> list[TestCase]:
    return [
        TestCase("T1-R03-01", 1, "R03", "Work Flow & ECPA tab transitions settle at opacity >= 0.9 with zero errors", ["hub", "ui", "playwright", "workspace"], t1_r03_01),
        TestCase("T1-R03-02", 1, "R03", "BoardView drawer & Overview micro-motion non-obstruction + Escape <= 400ms", ["hub", "ui", "playwright", "workspace"], t1_r03_02),
        TestCase("T1-R03-03", 1, "R03", "OverviewView LottieSyncBeacon, donut SVG & cubic spline charts render cleanly", ["hub", "ui", "playwright", "workspace"], t1_r03_03),
        TestCase("T1-R03-04", 1, "R03", "ECPA Kernel/RoutingMap/Usage visual panels & M3 2D/3D <canvas> surfaces render", ["hub", "ui", "playwright", "workspace"], t1_r03_04),
        TestCase("T1-R03-05", 1, "R03", "Headless WebGL fallback & prefers-reduced-motion: reduce render with zero errors", ["hub", "ui", "playwright", "workspace"], t1_r03_05),
    ]


def get_tier2_tests() -> list[TestCase]:
    return [
        TestCase("T2-R03-01", 2, "R03", "Rapid 2x tab-switching stress test without stale overlays or opacity traps", ["hub", "ui", "playwright", "workspace"], t2_r03_01),
        TestCase("T2-R03-02", 2, "R03", "All 4 modal Escape dismissals complete within <= 400ms without backdrops", ["hub", "ui", "playwright", "workspace"], t2_r03_02),
        TestCase("T2-R03-03", 2, "R03", "Responsive chart/canvas containment at 1440x900, 960x640, and 390x844", ["hub", "ui", "playwright", "workspace"], t2_r03_03),
        TestCase("T2-R03-04", 2, "R03", "M3 libraries (three, konva, shifty) parity in package.json, pnpm-lock & vite chunks", [], t2_r03_04),
        TestCase("T2-R03-05", 2, "R03", "WebGL disabled context simulation falls back cleanly with zero errors", ["hub", "ui", "playwright", "workspace"], t2_r03_05),
    ]
