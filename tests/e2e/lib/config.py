"""CLI configuration, TestCase descriptor, and strict live-target validation."""

from __future__ import annotations

import argparse
import os
import re
import shutil
import sys
from dataclasses import dataclass, field
from pathlib import Path
from typing import TYPE_CHECKING, Any, Callable
from urllib.parse import urlparse

if TYPE_CHECKING:
    from .sandbox import TestContext

VALID_REQUIRES = frozenset(
    {"hub", "mcp", "relay", "ui", "workspace", "git", "playwright", "desktop"}
)
OPERATIONAL_FEATURES = [f"F{i:02d}" for i in range(1, 25)] + ["F26"]
ENHANCEMENT_FEATURES = [f"E{i:02d}" for i in range(1, 9)]
UI_POLISH_FEATURES = [f"R{i:02d}" for i in range(1, 4)]
ALL_FEATURES = OPERATIONAL_FEATURES + ENHANCEMENT_FEATURES + UI_POLISH_FEATURES
TIER_MIN_COUNTS = {1: 180, 2: 181, 3: 48, 4: 20}
TIER1_MIN_PER_FEATURE = 5
TIER2_MIN_PER_FEATURE = 5
FEATURE_RE = re.compile(r"^(?:F(?:0[1-9]|1[0-9]|2[0-6])|E0[1-8]|R0[1-3])$")
DEFAULT_SYNTHETIC_RELAY_TOKEN = "wp-e2e-synthetic-relay-token-001"


class ConfigError(RuntimeError):
    """Raised on invalid CLI configuration or missing required live test targets."""


@dataclass(frozen=True)
class TestCase:
    id: str
    tier: int
    feature: str
    title: str
    requires: list[str]
    fn: Callable[["TestContext"], None]

    def __post_init__(self) -> None:
        if not isinstance(self.id, str) or not self.id.strip():
            raise ValueError(f"TestCase.id must be a non-empty string, got {self.id!r}")
        if not isinstance(self.title, str) or not self.title.strip():
            raise ValueError(f"TestCase.title must be a non-empty string, got {self.title!r}")
        if self.tier not in (1, 2, 3, 4):
            raise ValueError(f"TestCase.tier must be 1..4, got {self.tier!r}")
        if not isinstance(self.feature, str) or not FEATURE_RE.match(self.feature):
            raise ValueError(
                f"TestCase.feature must match F01..F26, E01..E08, or R01..R03, got {self.feature!r}"
            )
        if not isinstance(self.requires, list) or not set(self.requires).issubset(VALID_REQUIRES):
            unknown = (
                set(self.requires) - VALID_REQUIRES
                if isinstance(self.requires, list)
                else self.requires
            )
            raise ValueError(f"TestCase {self.id} has invalid requires: {unknown!r}")
        if not callable(self.fn):
            raise ValueError(f"TestCase {self.id}.fn must be callable")


@dataclass
class TestResult:
    id: str
    tier: int
    feature: str
    title: str
    status: str  # "passed" | "failed" | "error" | "skipped"
    duration_s: float
    error: str | None = None
    traceback: str | None = None


@dataclass
class RunnerConfig:
    tier: str
    dry_run: bool
    list_only: bool
    self_check: bool
    strict_tiers: bool
    hub_url: str | None
    relay_url: str | None
    hub_bin: Path | None
    mcp_bin: Path | None
    relay_bin: Path | None
    desktop_bin: Path | None
    relay_token: str
    json_report: Path | None
    filter_expr: str | None
    timeout_s: float
    keep_sandbox: bool
    repo_root: Path
    fixtures_dir: Path
    resolution_notes: dict[str, str] = field(default_factory=dict)


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Opaque-box E2E test runner for work-platform."
    )
    parser.add_argument(
        "--tier",
        choices=["1", "2", "3", "4", "all"],
        default="all",
        help="Tier(s) to load/execute (default: all).",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Validate imports, fixtures, and tier quotas without starting binaries or running live tests.",
    )
    parser.add_argument(
        "--list",
        dest="list_only",
        action="store_true",
        help="List discovered tests and exit (implies dry-run validation).",
    )
    parser.add_argument(
        "--self-check",
        action="store_true",
        help="Run self-checks on sandbox, stdlib HTTP/SSE/MCP/Git clients, audit helpers, and fixtures.",
    )
    parser.add_argument(
        "--strict-tiers",
        action="store_true",
        help="Fail if any selected test_tier{1..4}.py module is missing during --dry-run/--list.",
    )
    parser.add_argument("--hub-url", default=None, help="Existing wp-hub base URL (e.g. http://127.0.0.1:18420).")
    parser.add_argument("--relay-url", default=None, help="Existing wp-relay base URL.")
    parser.add_argument("--hub-bin", default=None, help="Path to compiled wp-hub binary.")
    parser.add_argument("--mcp-bin", default=None, help="Path to compiled wp-mcp binary.")
    parser.add_argument("--relay-bin", default=None, help="Path to compiled wp-relay binary.")
    parser.add_argument("--desktop-bin", default=None, help="Path to compiled WorkPlatform desktop binary.")
    parser.add_argument("--relay-token", default=None, help="Bearer token for wp-relay tests.")
    parser.add_argument("--json-report", default=None, help="Write JSON execution report to path.")
    parser.add_argument("--filter", dest="filter_expr", default=None, help="Substring/regex filter on test id/feature/title.")
    parser.add_argument("--timeout", dest="timeout_s", type=float, default=30.0, help="HTTP/MCP operation timeout in seconds.")
    parser.add_argument("--keep-sandbox", action="store_true", help="Preserve sandbox directories when a test fails.")
    parser.add_argument("--fixtures-dir", default=None, help="Override path to tests/fixtures.")
    return parser.parse_args(argv)


def _validate_http_url(raw_url: str, label: str) -> str:
    parsed = urlparse(raw_url)
    if parsed.scheme not in ("http", "https") or not parsed.netloc:
        raise ConfigError(f"Invalid {label}: {raw_url!r} (expected http:// or https:// URL)")
    return raw_url.rstrip("/")


def _resolve_url(cli_val: str | None, env_name: str, label: str, notes: dict[str, str]) -> str | None:
    if cli_val:
        notes[label] = "cli"
        return _validate_http_url(cli_val, label)
    env_val = os.environ.get(env_name, "").strip()
    if env_val:
        notes[label] = f"env:{env_name}"
        return _validate_http_url(env_val, label)
    notes[label] = "missing"
    return None


def _resolve_binary(
    cli_val: str | None,
    env_name: str,
    bin_stem: str,
    repo_root: Path,
    notes: dict[str, str],
    *,
    cli_flag: str | None = None,
    note_key: str | None = None,
) -> Path | None:
    exe_name = f"{bin_stem}.exe" if sys.platform == "win32" else bin_stem
    key = note_key or bin_stem
    flag_label = cli_flag or f"--{bin_stem.replace('_', '-')}"

    if cli_val:
        candidate = Path(cli_val).expanduser().resolve()
        if not candidate.is_file():
            raise ConfigError(f"{flag_label} path does not exist: {candidate}")
        notes[key] = "cli"
        return candidate

    env_val = os.environ.get(env_name, "").strip()
    if env_val:
        candidate = Path(env_val).expanduser().resolve()
        if not candidate.is_file():
            raise ConfigError(f"Env {env_name} points to nonexistent file: {candidate}")
        notes[key] = f"env:{env_name}"
        return candidate

    for profile in ("release", "debug"):
        candidate = repo_root / "target" / profile / exe_name
        if candidate.is_file():
            notes[key] = f"target/{profile}"
            return candidate.resolve()

    notes[key] = "missing"
    return None


def resolve_config(ns: argparse.Namespace) -> RunnerConfig:
    repo_root = Path(__file__).resolve().parents[3]
    fixtures_dir = (
        Path(ns.fixtures_dir).expanduser().resolve()
        if ns.fixtures_dir
        else (repo_root / "tests" / "fixtures").resolve()
    )
    notes: dict[str, str] = {}

    hub_url = _resolve_url(ns.hub_url, "WP_E2E_HUB_URL", "hub_url", notes)
    relay_url = _resolve_url(ns.relay_url, "WP_E2E_RELAY_URL", "relay_url", notes)
    hub_bin = _resolve_binary(ns.hub_bin, "WP_E2E_HUB_BIN", "wp-hub", repo_root, notes)
    mcp_bin = _resolve_binary(ns.mcp_bin, "WP_E2E_MCP_BIN", "wp-mcp", repo_root, notes)
    relay_bin = _resolve_binary(ns.relay_bin, "WP_E2E_RELAY_BIN", "wp-relay", repo_root, notes)
    desktop_bin = _resolve_binary(
        ns.desktop_bin,
        "WP_E2E_DESKTOP_BIN",
        "WorkPlatform",
        repo_root,
        notes,
        cli_flag="--desktop-bin",
        note_key="wp-desktop",
    )

    relay_token = (
        ns.relay_token
        or os.environ.get("WP_E2E_RELAY_TOKEN", "").strip()
        or DEFAULT_SYNTHETIC_RELAY_TOKEN
    )

    json_report = Path(ns.json_report).expanduser().resolve() if ns.json_report else None
    if ns.timeout_s <= 0:
        raise ConfigError(f"--timeout must be > 0, got {ns.timeout_s}")

    return RunnerConfig(
        tier=ns.tier,
        dry_run=bool(ns.dry_run),
        list_only=bool(ns.list_only),
        self_check=bool(ns.self_check),
        strict_tiers=bool(ns.strict_tiers),
        hub_url=hub_url,
        relay_url=relay_url,
        hub_bin=hub_bin,
        mcp_bin=mcp_bin,
        relay_bin=relay_bin,
        desktop_bin=desktop_bin,
        relay_token=relay_token,
        json_report=json_report,
        filter_expr=ns.filter_expr,
        timeout_s=float(ns.timeout_s),
        keep_sandbox=bool(ns.keep_sandbox),
        repo_root=repo_root,
        fixtures_dir=fixtures_dir,
        resolution_notes=notes,
    )


def validate_live_targets(cfg: RunnerConfig, tests: list[TestCase]) -> None:
    if not tests:
        raise ConfigError("No test cases available for live execution.")

    needed = {req for tc in tests for req in tc.requires}
    missing: list[str] = []

    if ("hub" in needed or "ui" in needed) and not (
        cfg.hub_url or (cfg.hub_bin and cfg.hub_bin.is_file())
    ):
        missing.append("wp-hub target missing: pass --hub-bin <path> or --hub-url <url> (or WP_E2E_HUB_BIN/WP_E2E_HUB_URL)")

    if "mcp" in needed and not (cfg.mcp_bin and cfg.mcp_bin.is_file()):
        missing.append("wp-mcp binary missing: pass --mcp-bin <path> (or WP_E2E_MCP_BIN)")

    if "relay" in needed and not (
        cfg.relay_url or (cfg.relay_bin and cfg.relay_bin.is_file())
    ):
        missing.append("wp-relay target missing: pass --relay-bin <path> or --relay-url <url> (or WP_E2E_RELAY_BIN/WP_E2E_RELAY_URL)")

    if "desktop" in needed and not (cfg.desktop_bin and cfg.desktop_bin.is_file()):
        missing.append(
            "WorkPlatform desktop binary missing: pass --desktop-bin <path> (or WP_E2E_DESKTOP_BIN)"
        )

    if "git" in needed and shutil.which("git") is None:
        missing.append("git CLI not found on PATH")

    if "playwright" in needed:
        if shutil.which("node") is None:
            missing.append("node CLI not found on PATH (required for Playwright)")
        smoke_script = cfg.repo_root / "tests" / "e2e" / "ui_smoke.mjs"
        if not smoke_script.is_file():
            missing.append(f"Playwright smoke script missing: {smoke_script}")
        pw_pkg = cfg.repo_root / "tests" / "e2e" / "node_modules" / "playwright"
        if not pw_pkg.exists():
            missing.append(f"Playwright dependency missing: {pw_pkg} (run npm/pnpm install in tests/e2e)")

    if missing:
        raise ConfigError("Cannot run live E2E tests:\n  - " + "\n  - ".join(missing))
