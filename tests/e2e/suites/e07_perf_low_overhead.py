"""E07 (F7): Low-overhead release profile, WebView2 flags, CSS/lazy-load & idle footprint tests."""

from __future__ import annotations

import json
import shlex
import sys
import time
import tomllib
from typing import TYPE_CHECKING

from lib.audit_helpers import measure_process_footprint
from lib.config import TestCase
from lib.desktop_perf import (
    BASELINE_MEMORY_MB,
    check_desktop_singleton_mutex,
    sample_process_tree_idle,
)

from .common import ensure_sandbox_hub, run_ui_smoke

if TYPE_CHECKING:
    from lib.sandbox import TestContext


# ---------------------------------------------------------------------------
# Tier 1 — Happy Path (5 tests)
# ---------------------------------------------------------------------------


def t1_e07_01(ctx: TestContext) -> None:
    """[F7] Root Cargo.toml defines [profile.release] low-overhead optimization settings."""
    cargo_toml = ctx.config.repo_root / "Cargo.toml"
    data = tomllib.loads(cargo_toml.read_text(encoding="utf-8"))
    prof = data.get("profile", {}).get("release")
    assert isinstance(prof, dict), f"Root Cargo.toml missing [profile.release]: {data.get('profile')!r}"
    assert prof.get("lto") not in (None, False), f"Expected LTO enabled in [profile.release]: {prof!r}"
    assert prof.get("strip") not in (None, False, "none"), (
        f"Expected symbol stripping in [profile.release]: {prof!r}"
    )
    assert int(prof.get("codegen-units", 16)) <= 4, (
        f"Expected low codegen-units in [profile.release]: {prof!r}"
    )


def t1_e07_02(ctx: TestContext) -> None:
    """[F7] Zero resting infinite CSS animations, zero backdrop-filter blur, and no fixed canvas."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-low-overhead-audit")
    acts = report.get("actions", {})
    assert acts.get("zero_idle_infinite_animations") is True, f"Idle infinite animations found: {report!r}"
    assert acts.get("zero_surface_backdrop_blur") is True, f"Expensive backdrop-filter found: {report!r}"
    assert acts.get("zero_fixed_background") is True, f"Fixed background attachment found: {report!r}"


def t1_e07_03(ctx: TestContext) -> None:
    """[F7] Inactive heavy tabs (Usage, Sessions) are lazy-loaded only when visited."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-low-overhead-audit")
    assert report.get("actions", {}).get("lazy_tab_fetch_verified") is True, f"Eager inactive fetches: {report!r}"


def _parse_disabled_features(browser_args: str) -> set[str]:
    disabled_features: set[str] = set()
    for token in shlex.split(browser_args):
        if token.startswith("--disable-features="):
            disabled_features.update(
                part.strip() for part in token.split("=", 1)[1].split(",") if part.strip()
            )
    return disabled_features


def _strip_rust_comments(source: str) -> str:
    """Remove Rust // line and nested /* ... */ block comments while preserving string literals."""
    out: list[str] = []
    i = 0
    n = len(source)
    while i < n:
        ch = source[i]
        # Raw string literal: r"...", r#"..."#, br#"..."#
        if ch in ("r", "b") and i + 1 < n:
            j = i + 1
            if ch == "b" and j < n and source[j] == "r":
                j += 1
            if (j == i + 1 and ch == "r") or (j == i + 2 and ch == "b"):
                hashes = 0
                while j < n and source[j] == "#":
                    hashes += 1
                    j += 1
                if j < n and source[j] == '"':
                    end_marker = '"' + ("#" * hashes)
                    end_idx = source.find(end_marker, j + 1)
                    if end_idx == -1:
                        out.append(source[i:])
                        break
                    out.append(source[i : end_idx + len(end_marker)])
                    i = end_idx + len(end_marker)
                    continue
        if ch == '"':
            j = i + 1
            while j < n:
                if source[j] == "\\":
                    j += 2
                    continue
                if source[j] == '"':
                    j += 1
                    break
                j += 1
            out.append(source[i:j])
            i = j
            continue
        if ch == "/" and i + 1 < n and source[i + 1] == "/":
            nl = source.find("\n", i + 2)
            if nl == -1:
                break
            out.append("\n")
            i = nl + 1
            continue
        if ch == "/" and i + 1 < n and source[i + 1] == "*":
            depth = 1
            j = i + 2
            while j < n and depth > 0:
                if j + 1 < n and source[j] == "/" and source[j + 1] == "*":
                    depth += 1
                    j += 2
                elif j + 1 < n and source[j] == "*" and source[j + 1] == "/":
                    depth -= 1
                    j += 2
                else:
                    if source[j] == "\n":
                        out.append("\n")
                    j += 1
            i = j
            continue
        out.append(ch)
        i += 1
    return "".join(out)


def t1_e07_04(ctx: TestContext) -> None:
    """[F7] wp-desktop configures WebView2 lightweight flags and hides WebView on tray minimize."""
    desktop_dir = ctx.config.repo_root / "crates" / "wp-desktop"
    tauri_conf_path = desktop_dir / "tauri.conf.json"
    tauri_conf = json.loads(tauri_conf_path.read_text(encoding="utf-8"))
    windows = tauri_conf.get("app", {}).get("windows", [])
    assert isinstance(windows, list) and windows, f"Missing app.windows in {tauri_conf_path}"
    main_win = next((w for w in windows if isinstance(w, dict) and w.get("label") == "main"), windows[0])
    browser_args = str(main_win.get("additionalBrowserArgs") or "")
    disabled_features = _parse_disabled_features(browser_args)
    for flag in ("msWebOOUI", "msPdfOOUI", "msSmartScreenProtection"):
        assert flag in disabled_features, (
            f"wp-desktop tauri.conf.json additionalBrowserArgs missing --disable-features flag {flag!r}: {browser_args!r}"
        )

    main_rs = _strip_rust_comments((desktop_dir / "src" / "main.rs").read_text(encoding="utf-8"))
    if "window_activity::hide(" in main_rs:
        window_activity_rs = _strip_rust_comments(
            (desktop_dir / "src" / "window_activity.rs").read_text(encoding="utf-8")
        )
        assert "pub(crate) fn hide(" in window_activity_rs, (
            "window_activity.rs missing pub(crate) fn hide() implementation"
        )
        assert "window.hide()" in window_activity_rs, "window_activity.rs missing window.hide() on tray hide"
        assert "webview.hide()" in window_activity_rs, "window_activity.rs missing webview.hide() on tray hide"
    else:
        assert "set_visible(false)" in main_rs, (
            "wp-desktop main.rs missing window_activity::hide( or webview.set_visible(false) on tray hide"
        )


def t1_e07_05(ctx: TestContext) -> None:
    """[F7] Idle resource footprint stays <= 1.0% CPU and well below 184.7 MB baseline."""
    ctx.clone_workspace(init_git=False)
    if check_desktop_singleton_mutex():
        raise AssertionError(
            "Cannot run WorkPlatform.exe idle footprint check while another WorkPlatform.exe instance "
            "holds Local\\WorkPlatformDesktopSingleton mutex. Close existing WorkPlatform.exe first."
        )
    desktop_proc = ctx.ensure_desktop()
    time.sleep(5.0)
    perf = sample_process_tree_idle(desktop_proc.pid, duration_s=10.0, interval_s=1.0)
    summary = (
        f"cpu_avg={perf.avg_cpu_percent}% (max={perf.max_cpu_percent}%), "
        f"gpu_avail={perf.gpu_available}, gpu_avg={perf.avg_gpu_percent}%, "
        f"priv_ws_avg={perf.avg_private_working_set_mb}MB (ws={perf.avg_working_set_mb}MB, "
        f"commit={perf.avg_private_mb}MB, baseline={BASELINE_MEMORY_MB}MB, "
        f"reduction={perf.memory_reduction_pct}%, growth={perf.memory_growth_pct}%)"
    )
    print(f"       [T1-E07-05] {summary}")
    assert perf.passed_cpu, f"Desktop idle CPU {perf.avg_cpu_percent}% > 1.0% ({summary})"
    if sys.platform == "win32":
        assert perf.gpu_available, f"Expected Windows PDH GPU sampling available ({summary})"
    assert perf.passed_gpu, f"Desktop idle GPU {perf.avg_gpu_percent}% > 1.0% ({summary})"
    assert perf.avg_private_working_set_mb > 0.0, (
        f"Expected positive Private WS RAM measurement, got {perf.avg_private_working_set_mb} MB ({summary})"
    )
    assert perf.second_half_avg_mb > 0.0, (
        f"Expected positive second-half Private WS RAM measurement, got {perf.second_half_avg_mb} MB ({summary})"
    )
    assert perf.avg_private_working_set_mb < BASELINE_MEMORY_MB, (
        f"Desktop Private WS RAM {perf.avg_private_working_set_mb} MB >= baseline {BASELINE_MEMORY_MB} MB ({summary})"
    )
    assert perf.memory_growth_pct <= 5.0, f"Desktop RAM grew {perf.memory_growth_pct}% ({summary})"


# ---------------------------------------------------------------------------
# Tier 2 — Boundary, Error & Corner Cases (5 tests)
# ---------------------------------------------------------------------------


def t2_e07_01(ctx: TestContext) -> None:
    """[F7] Zero running infinite animations under both default and prefers-reduced-motion: reduce."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-low-overhead-audit")
    assert report.get("actions", {}).get("reduced_motion_verified") is True


def t2_e07_02(ctx: TestContext) -> None:
    """[F7] Idle UI issues zero background fetch polling storms over extended observation."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-low-overhead-audit")
    assert report.get("actions", {}).get("zero_idle_polling_verified") is True


def t2_e07_03(ctx: TestContext) -> None:
    """[F7] SVG charts avoid expensive <feDropShadow> filters and CSS avoids heavy blur filters."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-low-overhead-audit")
    assert report.get("actions", {}).get("zero_svg_drop_shadow_verified") is True


def t2_e07_04(ctx: TestContext) -> None:
    """[F7] Repeated multi-cycle tab navigation keeps DOM node count bounded without leak."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-low-overhead-audit")
    assert report.get("actions", {}).get("dom_node_stability_verified") is True


def t2_e07_05(ctx: TestContext) -> None:
    """[F7] wp-hub isolated idle RSS < 25 MiB and CPU <= 1.0%."""
    ws = ctx.clone_workspace(init_git=False)
    ensure_sandbox_hub(ctx, ws)
    assert ctx.hub_proc is not None
    fp = measure_process_footprint(ctx.hub_proc.pid, sample_duration_s=2.0)
    assert fp.rss_bytes < 25 * 1024 * 1024, (
        f"wp-hub RSS {fp.rss_bytes} >= 25 MiB (method={fp.method})"
    )
    assert fp.cpu_percent <= 1.0, (
        f"wp-hub idle CPU {fp.cpu_percent}% > 1.0% (method={fp.method})"
    )


def get_tier1_tests() -> list[TestCase]:
    return [
        TestCase("T1-E07-01", 1, "E07", "[F7] Cargo.toml defines [profile.release] LTO and symbol stripping", [], t1_e07_01),
        TestCase("T1-E07-02", 1, "E07", "[F7] Zero resting infinite CSS animations, backdrop blur, or fixed canvas", ["hub", "ui", "playwright", "workspace"], t1_e07_02),
        TestCase("T1-E07-03", 1, "E07", "[F7] Lazy-load non-active tabs without eager startup fetches", ["hub", "ui", "playwright", "workspace"], t1_e07_03),
        TestCase("T1-E07-04", 1, "E07", "[F7] wp-desktop injects lightweight WebView2 flags and hides on tray", [], t1_e07_04),
        TestCase("T1-E07-05", 1, "E07", "[F7] Idle process footprint <= 1.0% CPU and below 184.7 MB baseline", ["desktop", "workspace"], t1_e07_05),
    ]


def get_tier2_tests() -> list[TestCase]:
    return [
        TestCase("T2-E07-01", 2, "E07", "[F7] Reduced-motion & default motion zero running infinite animations", ["hub", "ui", "playwright", "workspace"], t2_e07_01),
        TestCase("T2-E07-02", 2, "E07", "[F7] Extended idle UI issues zero background fetch polling storms", ["hub", "ui", "playwright", "workspace"], t2_e07_02),
        TestCase("T2-E07-03", 2, "E07", "[F7] Zero SVG feDropShadow filter bloat across rendered charts", ["hub", "ui", "playwright", "workspace"], t2_e07_03),
        TestCase("T2-E07-04", 2, "E07", "[F7] Repeated tab navigation keeps DOM node count bounded", ["hub", "ui", "playwright", "workspace"], t2_e07_04),
        TestCase("T2-E07-05", 2, "E07", "[F7] wp-hub isolated idle RSS < 25 MiB and CPU <= 1.0%", ["hub", "workspace"], t2_e07_05),
    ]
