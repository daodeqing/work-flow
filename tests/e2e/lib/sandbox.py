"""Isolated sandbox workspace, Windows NTFS junction lifecycle, SHA-256 guards, and process manager."""

from __future__ import annotations

import ctypes
import hashlib
import json
import os
import shutil
import socket
import sqlite3
import stat
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Callable

from .clients import ClientError, GitHelper, HttpClient, McpHttpClient, McpStdioClient
from .config import RunnerConfig

MANIFEST_EXCLUDED_NAMES = {"generate_fixtures.py", "manifest.sha256.json"}
ZSTD_MAGIC = b"\x28\xb5\x2f\xfd"
KEY_EXTERNAL_FILE_EXTS = frozenset({".db", ".sqlite", ".sqlite3", ".json", ".toml", ".yaml", ".yml"})


def find_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def _is_junction(path: Path) -> bool:
    return bool(hasattr(os.path, "isjunction") and os.path.isjunction(path))


def create_junction(link_path: Path, target_path: Path) -> None:
    """Create a Windows NTFS directory junction (or POSIX symlink) cleanly."""
    target_resolved = target_path.resolve()
    if not target_resolved.is_dir():
        raise FileNotFoundError(f"Junction target directory does not exist: {target_resolved}")

    link_path.parent.mkdir(parents=True, exist_ok=True)
    if _is_junction(link_path):
        os.rmdir(link_path)
    elif link_path.is_symlink():
        link_path.unlink()
    elif link_path.exists():
        if link_path.is_dir() and not any(link_path.iterdir()):
            os.rmdir(link_path)
        else:
            raise FileExistsError(f"Cannot create junction at non-empty path: {link_path}")

    if sys.platform == "win32":
        proc = subprocess.run(
            ["cmd", "/c", "mklink", "/J", str(link_path), str(target_resolved)],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        if proc.returncode != 0:
            raise OSError(
                f"mklink /J failed ({proc.returncode}): {proc.stderr.strip() or proc.stdout.strip()}"
            )
        if not _is_junction(link_path):
            raise OSError(f"Created link is not reported as NTFS junction: {link_path}")
    else:
        os.symlink(target_resolved, link_path, target_is_directory=True)


def safe_rmtree(path: Path) -> None:
    """Recursively delete a directory without ever recursing into NTFS junctions or symlinks."""
    if not path.exists() and not path.is_symlink() and not _is_junction(path):
        return
    if _is_junction(path):
        os.rmdir(path)
        return
    if path.is_symlink():
        path.unlink()
        return

    with os.scandir(path) as it:
        for entry in it:
            ep = Path(entry.path)
            if _is_junction(ep):
                os.rmdir(ep)
            elif entry.is_symlink():
                os.unlink(ep)
            elif entry.is_dir(follow_symlinks=False):
                safe_rmtree(ep)
            else:
                try:
                    os.unlink(ep)
                except PermissionError:
                    os.chmod(ep, stat.S_IWRITE)
                    os.unlink(ep)
    try:
        os.rmdir(path)
    except PermissionError:
        os.chmod(path, stat.S_IWRITE | stat.S_IEXEC | stat.S_IREAD)
        os.rmdir(path)


def _file_sha256(path: Path) -> str:
    with path.open("rb") as fh:
        return hashlib.file_digest(fh, "sha256").hexdigest()


def verify_fixtures_manifest(fixtures_dir: Path) -> dict[str, str]:
    """Verify all fixture files match manifest.sha256.json and no extra/missing files exist."""
    manifest_path = fixtures_dir / "manifest.sha256.json"
    if not manifest_path.is_file():
        raise AssertionError(f"Fixture manifest missing: {manifest_path}")

    raw = json.loads(manifest_path.read_text(encoding="utf-8"))
    if isinstance(raw, dict) and isinstance(raw.get("files"), dict):
        expected_map = raw["files"]
    elif isinstance(raw, dict):
        expected_map = {
            k: v
            for k, v in raw.items()
            if k not in ("schema_version", "version")
        }
    else:
        raise AssertionError(f"Invalid manifest format in {manifest_path}")

    actual_files: dict[str, Path] = {}
    for root, dirs, filenames in os.walk(fixtures_dir):
        dirs[:] = sorted(d for d in dirs if d != "__pycache__")
        for fname in sorted(filenames):
            if fname in MANIFEST_EXCLUDED_NAMES or fname.endswith(".pyc"):
                continue
            fpath = Path(root) / fname
            rel_posix = fpath.relative_to(fixtures_dir).as_posix()
            actual_files[rel_posix] = fpath

    expected_keys = set(expected_map.keys())
    actual_keys = set(actual_files.keys())
    missing = sorted(expected_keys - actual_keys)
    extra = sorted(actual_keys - expected_keys)
    errors: list[str] = []
    if missing:
        errors.append(f"Missing fixture files: {missing}")
    if extra:
        errors.append(f"Unexpected extra fixture files: {extra}")

    baseline: dict[str, str] = {}
    for rel_posix in sorted(expected_keys & actual_keys):
        fpath = actual_files[rel_posix]
        meta = expected_map[rel_posix]
        exp_sha = meta["sha256"] if isinstance(meta, dict) else str(meta)
        exp_size = meta.get("size") if isinstance(meta, dict) else None
        act_sha = _file_sha256(fpath)
        if act_sha != exp_sha:
            errors.append(f"SHA-256 mismatch for {rel_posix}: expected {exp_sha}, got {act_sha}")
        if exp_size is not None:
            act_size = fpath.stat().st_size
            if act_size != exp_size:
                errors.append(f"Size mismatch for {rel_posix}: expected {exp_size}, got {act_size}")
        baseline[rel_posix] = act_sha

    if errors:
        raise AssertionError("Fixture integrity check failed:\n  - " + "\n  - ".join(errors))
    return baseline


def validate_fixture_formats(fixtures_dir: Path) -> list[str]:
    """Validate synthetic fixture file formats using strictly stdlib + zstd CLI."""
    checks: list[str] = []

    empty_mcp = fixtures_dir / "antigravity" / "config" / "mcp_config_empty.json"
    assert empty_mcp.is_file() and empty_mcp.stat().st_size == 0, f"Expected 0-byte {empty_mcp}"
    checks.append("antigravity mcp_config_empty.json is 0 bytes")

    pop_mcp = fixtures_dir / "antigravity" / "config" / "mcp_config.json"
    mcp_obj = json.loads(pop_mcp.read_text(encoding="utf-8"))
    assert isinstance(mcp_obj.get("mcpServers"), dict) and len(mcp_obj["mcpServers"]) >= 1
    checks.append("antigravity mcp_config.json valid JSON with mcpServers")

    db_path = fixtures_dir / "antigravity" / "antigravity" / "conversation_summaries.db"
    assert db_path.is_file(), f"Missing SQLite fixture: {db_path}"
    conn = sqlite3.connect(f"file:{db_path.as_posix()}?mode=ro", uri=True)
    try:
        cnt = conn.execute("SELECT count(*) FROM conversation_summaries").fetchone()[0]
        fts_cnt = conn.execute(
            "SELECT count(*) FROM conversations_fts WHERE conversations_fts MATCH 'synthetic_ag_token'"
        ).fetchone()[0]
        assert cnt >= 1 and fts_cnt >= 1, f"Unexpected DB rows cnt={cnt}, fts_cnt={fts_cnt}"
    finally:
        conn.close()
    checks.append(f"antigravity conversation_summaries.db ?mode=ro + FTS5 ok (rows={cnt})")

    zst_files = sorted((fixtures_dir / "codex" / "sessions").rglob("*.jsonl.zst"))
    assert zst_files, "Missing Codex .jsonl.zst fixture"
    zstd_bin = shutil.which("zstd")
    assert zstd_bin, "zstd CLI not found on PATH (required to validate .jsonl.zst with stdlib-only runner)"
    for zf in zst_files:
        raw_head = zf.read_bytes()[:4]
        assert raw_head == ZSTD_MAGIC, f"Invalid zstd magic bytes in {zf}: {raw_head!r}"
        proc = subprocess.run([zstd_bin, "-dc", str(zf)], capture_output=True)
        assert proc.returncode == 0, f"zstd -dc failed on {zf}: {proc.stderr.decode('utf-8', errors='replace')}"
        lines = [ln for ln in proc.stdout.decode("utf-8").splitlines() if ln.strip()]
        assert len(lines) >= 1
        for ln in lines:
            obj = json.loads(ln)
            for key in ("timestamp", "type", "payload"):
                assert key in obj, f"Missing {key!r} in {zf}"
    checks.append(f"codex .jsonl.zst valid via zstd -dc ({len(zst_files)} file(s))")

    for xdt_rel in (
        Path("cindy/codex-home/AGENTS.md.xdt-managed"),
        Path("cindy/cindy-global/codex-home/AGENTS.md.xdt-managed"),
    ):
        xp = fixtures_dir / xdt_rel
        assert xp.is_file() and xp.stat().st_size == 0, f"Expected 0-byte {xp}"
    checks.append("cindy & cindy-global AGENTS.md.xdt-managed are 0 bytes")

    cg_agents = fixtures_dir / "cindy" / "cindy-global" / "codex-home" / "AGENTS.md"
    cg_lines = cg_agents.read_text(encoding="utf-8").splitlines()
    assert len(cg_lines) == 180, f"Expected 180 lines in CindyGlobal AGENTS.md, got {len(cg_lines)}"
    checks.append("cindy-global AGENTS.md has 180 lines")

    for jsonl_glob, base in (
        ("*.jsonl", fixtures_dir / "cindy" / "codex-home" / "sessions"),
        ("*.jsonl", fixtures_dir / "claude" / "projects"),
    ):
        found = sorted(base.rglob(jsonl_glob))
        assert found, f"No JSONL fixtures under {base}"
        for jf in found:
            lines = [ln for ln in jf.read_text(encoding="utf-8").splitlines() if ln.strip()]
            assert len(lines) >= 1
            for ln in lines:
                json.loads(ln)
    checks.append("cindy & claude JSONL fixtures valid")

    claude_settings = json.loads((fixtures_dir / "claude" / "settings.json").read_text(encoding="utf-8"))
    assert isinstance(claude_settings.get("env"), dict)
    checks.append("claude/settings.json valid JSON")

    return checks


_EXTERNAL_VOLATILE_DIRS = frozenset(
    {"logs", "cache", "webview2", "ebwebview", ".cockpit-token-locks"}
)
_EXTERNAL_VOLATILE_FILE_SUFFIXES = (".lock", ".tmp")


def _external_tool_watch_roots() -> list[Path]:
    home = Path.home()
    return [
        home / ".antigravity_cockpit",
        home / ".antigravity_cockpit_dev",
        home / ".cockpit_tools",
        home / "AppData" / "Local" / "com.jlcodes.cockpit-tools",
        home / "AppData" / "Local" / "com.jlcodes.cockpit-tools.dev",
        home / "AppData" / "Roaming" / "cli-proxy-api",
        home / "AppData" / "Roaming" / "com.cpa.gui",
        home / "AppData" / "Local" / "com.cpa.gui",
    ]


def default_host_watch_paths() -> list[Path]:
    home = Path.home()
    return [
        home / ".gemini" / "config" / "mcp_config.json",
        home / ".gemini" / "GEMINI.md",
        home / ".codex" / "config.toml",
        home / ".codex" / "AGENTS.md",
        home / ".claude.json",
        home / ".claude" / "settings.json",
        home / "AppData" / "Roaming" / "Cindy" / "codex-home" / "AGENTS.md",
        home / "AppData" / "Roaming" / "Cindy" / "codex-home" / "config.toml",
        home / "AppData" / "Roaming" / "CindyGlobal" / "codex-home" / "AGENTS.md",
        home / "AppData" / "Roaming" / "CindyGlobal" / "codex-home" / "config.toml",
        home / ".agents" / "skills",
        home / ".hermes" / "skills",
        home / ".claude" / "skills",
        *_external_tool_watch_roots(),
    ]


def _snapshot_external_key_files(root_dir: Path) -> dict[str, dict[str, Any]]:
    """Read-only SHA-256 + mtime snapshot of key DB/JSON/config files inside external tool roots."""
    hashes: dict[str, dict[str, Any]] = {}
    key_names = {
        "usage.db",
        "agent_usage.db",
        "platform-quota-history-v1.sqlite",
        "config.toml",
        "config.yaml",
        "config.json",
    }
    try:
        for cur_str, dirs, filenames in os.walk(root_dir, followlinks=False):
            dirs[:] = sorted(d for d in dirs if d.lower() not in _EXTERNAL_VOLATILE_DIRS)
            cur_path = Path(cur_str)
            for fname in sorted(filenames):
                low = fname.lower()
                is_key = (
                    low in key_names
                    or (low.startswith("scan-cache-v3-") and low.endswith(".json"))
                    or (low.endswith((".db", ".sqlite", ".sqlite3")) and ("quota" in low or "usage" in low))
                )
                if not is_key:
                    continue
                fpath = cur_path / fname
                rel = fpath.relative_to(root_dir).as_posix()
                try:
                    st = fpath.lstat()
                    hashes[rel] = {
                        "size": st.st_size,
                        "mtime_ns": st.st_mtime_ns,
                        "sha256": _file_sha256(fpath),
                    }
                except OSError as exc:
                    hashes[rel] = {"error": str(exc)}
    except OSError as exc:
        hashes["<walk_error>"] = {"error": str(exc)}
    return hashes


def snapshot_paths(paths: list[Path] | None = None) -> dict[str, dict[str, Any]]:
    """Take a read-only metadata + SHA-256 snapshot of host user paths."""
    watch = paths if paths is not None else default_host_watch_paths()
    external_roots = {str(p) for p in _external_tool_watch_roots()}
    snap: dict[str, dict[str, Any]] = {}
    for p in watch:
        key = str(p)
        if not p.exists() and not p.is_symlink() and not _is_junction(p):
            snap[key] = {"exists": False}
            continue
        st = p.lstat()
        if stat.S_ISDIR(st.st_mode):
            is_ext_root = key in external_roots
            try:
                if is_ext_root:
                    children = sorted(
                        e.name
                        for e in os.scandir(p)
                        if e.name.lower() not in _EXTERNAL_VOLATILE_DIRS
                        and (
                            e.is_dir(follow_symlinks=False)
                            or not e.name.lower().endswith(_EXTERNAL_VOLATILE_FILE_SUFFIXES)
                        )
                    )
                else:
                    children = sorted(e.name for e in os.scandir(p))
            except OSError as exc:
                children = [f"<error:{exc}>"]
            if is_ext_root:
                entry: dict[str, Any] = {
                    "exists": True,
                    "kind": "dir",
                    "children": children,
                    "key_files": _snapshot_external_key_files(p),
                }
            else:
                entry = {
                    "exists": True,
                    "kind": "dir",
                    "mtime_ns": st.st_mtime_ns,
                    "children": children,
                }
            snap[key] = entry
        else:
            snap[key] = {
                "exists": True,
                "kind": "file",
                "size": st.st_size,
                "mtime_ns": st.st_mtime_ns,
                "sha256": _file_sha256(p),
            }
    return snap


def assert_paths_unchanged(
    before: dict[str, dict[str, Any]],
    after: dict[str, dict[str, Any]],
) -> None:
    if before != after:
        diffs: list[str] = []
        for key in sorted(set(before.keys()) | set(after.keys())):
            if before.get(key) != after.get(key):
                diffs.append(f"{key}: before={before.get(key)} after={after.get(key)}")
        raise AssertionError("Real host paths mutated during test run:\n  - " + "\n  - ".join(diffs))


@dataclass
class IsolatedWorkspace:
    root: Path
    data_dir: Path
    relay_data_dir: Path
    project_dir: Path
    antigravity_dir: Path
    codex_dir: Path
    cindy_dir: Path
    cindy_global_dir: Path
    claude_dir: Path
    agents_hub_dir: Path
    hermes_dir: Path
    t3_dir: Path
    cpa_data_dir: Path
    cockpit_tools_dir: Path


def clone_workspace(
    fixtures_dir: Path,
    base_tmp: Path | None = None,
    *,
    init_git: bool = True,
) -> IsolatedWorkspace:
    """Clone synthetic fixtures into an isolated temp directory with runtime NTFS junction & git repo."""
    root = Path(tempfile.mkdtemp(prefix="wp_e2e_", dir=str(base_tmp) if base_tmp else None)).resolve()
    data_dir = root / "data"
    relay_data_dir = root / "relay_data"
    cpa_data_dir = root / "cpa_data"
    cockpit_tools_dir = root / "cockpit_tools"
    data_dir.mkdir(parents=True, exist_ok=True)
    relay_data_dir.mkdir(parents=True, exist_ok=True)
    cpa_data_dir.mkdir(parents=True, exist_ok=True)
    cockpit_tools_dir.mkdir(parents=True, exist_ok=True)

    mapping = [
        ("antigravity", root / "antigravity"),
        ("codex", root / "codex"),
        ("cindy/codex-home", root / "cindy" / "codex-home"),
        ("cindy/cindy-global/codex-home", root / "cindy-global" / "codex-home"),
        ("claude", root / "claude"),
        ("agents_hub", root / "agents_hub"),
        ("hermes", root / "hermes"),
        ("t3", root / "t3"),
        ("sample_project", root / "sample_project"),
    ]
    for src_rel, dst in mapping:
        src = fixtures_dir / src_rel
        if not src.is_dir():
            raise FileNotFoundError(f"Fixture directory missing: {src}")
        shutil.copytree(src, dst, symlinks=False, dirs_exist_ok=True)

    ws = IsolatedWorkspace(
        root=root,
        data_dir=data_dir,
        relay_data_dir=relay_data_dir,
        project_dir=root / "sample_project",
        antigravity_dir=root / "antigravity",
        codex_dir=root / "codex",
        cindy_dir=root / "cindy" / "codex-home",
        cindy_global_dir=root / "cindy-global" / "codex-home",
        claude_dir=root / "claude",
        agents_hub_dir=root / "agents_hub",
        hermes_dir=root / "hermes",
        t3_dir=root / "t3",
        cpa_data_dir=cpa_data_dir,
        cockpit_tools_dir=cockpit_tools_dir,
    )

    create_junction(
        ws.hermes_dir / "skills" / "shared-skill-alpha",
        ws.agents_hub_dir / "skills" / "shared-skill-alpha",
    )

    if init_git:
        git = GitHelper(ws.project_dir)
        git.init(branch="main")
        git.config_user("WP E2E", "e2e@local.invalid")
        git.add_all()
        git.commit("chore: initial sample project")

    return ws


def build_isolated_env(
    ws: IsolatedWorkspace,
    *,
    cpa_usage_url: str | None = None,
    extra_env: dict[str, str] | None = None,
) -> dict[str, str]:
    """Return full client + usage isolation environment overrides for wp-hub / wp-desktop."""
    env = {
        "WP_ISOLATED_CLIENTS": "1",
        "WP_ANTIGRAVITY_DIR": str(ws.antigravity_dir),
        "WP_CODEX_DIR": str(ws.codex_dir),
        "WP_CINDY_DIR": str(ws.cindy_dir),
        "WP_CINDY_GLOBAL_DIR": str(ws.cindy_global_dir),
        "WP_CLAUDE_DIR": str(ws.claude_dir),
        "WP_AGENTS_HUB_DIR": str(ws.agents_hub_dir),
        "WP_HERMES_DIR": str(ws.hermes_dir),
        "WP_T3_DIR": str(ws.t3_dir),
        "WP_CPA_DATA_DIR": str(ws.cpa_data_dir),
        "WP_COCKPIT_TOOLS_DIR": str(ws.cockpit_tools_dir),
        "WP_NO_GUI_OPEN": "1",
    }
    if cpa_usage_url is not None:
        env["WP_CPA_USAGE_URL"] = cpa_usage_url
    if extra_env:
        env.update(extra_env)
    return env


def _desktop_singleton_exists() -> bool:
    if sys.platform != "win32":
        return False
    from ctypes import wintypes

    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.OpenMutexW.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.LPCWSTR]
    kernel32.OpenMutexW.restype = wintypes.HANDLE
    kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
    kernel32.CloseHandle.restype = wintypes.BOOL
    SYNCHRONIZE = 0x00100000
    handle = kernel32.OpenMutexW(SYNCHRONIZE, False, "Local\\WorkPlatformDesktopSingleton")
    if handle:
        kernel32.CloseHandle(handle)
        return True
    return False


def _sanitized_child_env(extra_env: dict[str, str] | None = None) -> dict[str, str]:
    env = dict(os.environ)
    for proxy_var in (
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ):
        env.pop(proxy_var, None)
    if extra_env:
        env.update(extra_env)
    return env


class ManagedProcess:
    """Manages an isolated subprocess (e.g. wp-hub, wp-relay, WorkPlatform) with health polling."""

    def __init__(
        self,
        name: str,
        proc: subprocess.Popen[bytes],
        base_url: str,
        stdout_path: Path,
        stderr_path: Path,
    ) -> None:
        self.name = name
        self.proc = proc
        self.base_url = base_url
        self.stdout_path = stdout_path
        self.stderr_path = stderr_path

    @property
    def pid(self) -> int:
        return self.proc.pid

    def read_logs(self, tail_chars: int = 2000) -> str:
        out = self.stdout_path.read_text(encoding="utf-8", errors="replace") if self.stdout_path.is_file() else ""
        err = self.stderr_path.read_text(encoding="utf-8", errors="replace") if self.stderr_path.is_file() else ""
        return f"--- {self.name} stdout ---\n{out[-tail_chars:]}\n--- {self.name} stderr ---\n{err[-tail_chars:]}"

    @classmethod
    def _wait_health(
        cls,
        managed: "ManagedProcess",
        health_path: str,
        startup_timeout: float,
    ) -> "ManagedProcess":
        client = HttpClient(managed.base_url, timeout=2.0)
        deadline = time.monotonic() + startup_timeout
        last_err: str = ""
        while time.monotonic() < deadline:
            rc = managed.proc.poll()
            if rc is not None:
                logs = managed.read_logs()
                managed.stop()
                raise ClientError(f"{managed.name} exited prematurely with code {rc}.\n{logs}")
            try:
                resp = client.get(health_path, timeout=1.0)
                if resp.status == 200:
                    return managed
                last_err = f"HTTP {resp.status}: {resp.text[:200]}"
            except Exception as exc:
                last_err = str(exc)
            time.sleep(0.1)

        logs = managed.read_logs()
        managed.stop()
        raise ClientError(
            f"Timed out waiting {startup_timeout}s for {managed.name} {health_path} "
            f"(last_err={last_err}).\n{logs}"
        )

    @classmethod
    def start_hub(
        cls,
        hub_bin: Path,
        data_dir: Path,
        *,
        port: int | None = None,
        relay_url: str | None = None,
        relay_token: str | None = None,
        extra_env: dict[str, str] | None = None,
        startup_timeout: float = 15.0,
    ) -> "ManagedProcess":
        listen_port = port if port is not None else find_free_port()
        log_dir = data_dir / "_e2e_logs"
        log_dir.mkdir(parents=True, exist_ok=True)
        stdout_path = log_dir / "wp-hub.stdout.log"
        stderr_path = log_dir / "wp-hub.stderr.log"

        env_updates = {
            "WP_DATA_DIR": str(data_dir),
            "WP_HOST": "127.0.0.1",
            "WP_PORT": str(listen_port),
        }
        static_dist = Path(__file__).resolve().parents[3] / "web" / "dist"
        if (
            not os.environ.get("WP_STATIC_DIR")
            and not (extra_env and "WP_STATIC_DIR" in extra_env)
            and (static_dist / "index.html").is_file()
        ):
            env_updates["WP_STATIC_DIR"] = str(static_dist)
        if relay_url:
            env_updates["WP_RELAY_URL"] = relay_url
        if relay_token:
            env_updates["WP_RELAY_TOKEN"] = relay_token
        if extra_env:
            env_updates.update(extra_env)

        cmd = [str(hub_bin), "--data-dir", str(data_dir), "--port", str(listen_port)]
        with stdout_path.open("wb") as fout, stderr_path.open("wb") as ferr:
            proc = subprocess.Popen(
                cmd,
                stdout=fout,
                stderr=ferr,
                env=_sanitized_child_env(env_updates),
            )
        managed = cls("wp-hub", proc, f"http://127.0.0.1:{listen_port}", stdout_path, stderr_path)
        return cls._wait_health(managed, "/api/v1/health", startup_timeout)

    @classmethod
    def start_relay(
        cls,
        relay_bin: Path,
        relay_data_dir: Path,
        token: str,
        *,
        port: int | None = None,
        extra_env: dict[str, str] | None = None,
        startup_timeout: float = 15.0,
    ) -> "ManagedProcess":
        listen_port = port if port is not None else find_free_port()
        relay_data_dir.mkdir(parents=True, exist_ok=True)
        log_dir = relay_data_dir / "_e2e_logs"
        log_dir.mkdir(parents=True, exist_ok=True)
        stdout_path = log_dir / "wp-relay.stdout.log"
        stderr_path = log_dir / "wp-relay.stderr.log"

        token_hash = hashlib.sha256(token.encode("utf-8")).hexdigest()
        db_path = relay_data_dir / "relay.db"
        env_updates = {
            "WP_RELAY_LISTEN": f"127.0.0.1:{listen_port}",
            "WP_RELAY_DB_PATH": str(db_path),
            "WP_RELAY_TOKEN_HASH": token_hash,
        }
        if extra_env:
            env_updates.update(extra_env)

        cmd = [str(relay_bin)]
        with stdout_path.open("wb") as fout, stderr_path.open("wb") as ferr:
            proc = subprocess.Popen(
                cmd,
                stdout=fout,
                stderr=ferr,
                env=_sanitized_child_env(env_updates),
            )
        managed = cls("wp-relay", proc, f"http://127.0.0.1:{listen_port}", stdout_path, stderr_path)
        return cls._wait_health(managed, "/healthz", startup_timeout)

    @classmethod
    def start_desktop(
        cls,
        desktop_bin: Path,
        data_dir: Path,
        *,
        port: int | None = None,
        extra_env: dict[str, str] | None = None,
        startup_timeout: float = 20.0,
    ) -> "ManagedProcess":
        if _desktop_singleton_exists():
            raise ClientError(
                "Another WorkPlatform.exe instance is already running "
                "(holds Local\\WorkPlatformDesktopSingleton mutex). Close it before running desktop tests."
            )

        listen_port = port if port is not None else find_free_port()
        log_dir = data_dir / "_e2e_logs"
        log_dir.mkdir(parents=True, exist_ok=True)
        stdout_path = log_dir / "wp-desktop.stdout.log"
        stderr_path = log_dir / "wp-desktop.stderr.log"

        env_updates = {
            "WP_ISOLATED_CLIENTS": "1",
            "WP_DATA_DIR": str(data_dir),
            "WP_HOST": "127.0.0.1",
            "WP_PORT": str(listen_port),
            "WP_DESKTOP_MINIMIZE_TO_TRAY": "0",
        }
        if extra_env:
            env_updates.update(extra_env)

        cmd = [str(desktop_bin), "--data-dir", str(data_dir), "--port", str(listen_port)]
        with stdout_path.open("wb") as fout, stderr_path.open("wb") as ferr:
            proc = subprocess.Popen(
                cmd,
                stdout=fout,
                stderr=ferr,
                env=_sanitized_child_env(env_updates),
            )
        managed = cls("WorkPlatform", proc, f"http://127.0.0.1:{listen_port}", stdout_path, stderr_path)
        return cls._wait_health(managed, "/api/v1/health", startup_timeout)

    def stop(self) -> None:
        if self.proc.poll() is None:
            if sys.platform == "win32" and self.name == "WorkPlatform":
                # Terminate the entire desktop + WebView2 child process tree cleanly.
                subprocess.run(
                    ["taskkill", "/PID", str(self.proc.pid), "/T", "/F"],
                    capture_output=True,
                )
                try:
                    self.proc.wait(timeout=5.0)
                    return
                except Exception:
                    pass
            try:
                self.proc.terminate()
                self.proc.wait(timeout=5.0)
            except Exception:
                try:
                    self.proc.kill()
                    self.proc.wait(timeout=2.0)
                except Exception:
                    pass


@dataclass
class TestContext:
    """Per-test execution context providing isolated workspaces, clients, and teardown."""

    config: RunnerConfig
    fixture_baseline: dict[str, str]
    workspace: IsolatedWorkspace | None = None
    hub_proc: ManagedProcess | None = None
    relay_proc: ManagedProcess | None = None
    desktop_proc: ManagedProcess | None = None
    _workspaces: list[IsolatedWorkspace] = field(default_factory=list)
    _processes: list[ManagedProcess] = field(default_factory=list)
    _mcp_clients: list[McpStdioClient] = field(default_factory=list)
    _cleanups: list[Callable[[], None]] = field(default_factory=list)

    def clone_workspace(self, *, init_git: bool = True) -> IsolatedWorkspace:
        ws = clone_workspace(self.config.fixtures_dir, init_git=init_git)
        self._workspaces.append(ws)
        if self.workspace is None:
            self.workspace = ws
        return ws

    def _require_workspace(self) -> IsolatedWorkspace:
        if self.workspace is None:
            return self.clone_workspace()
        return self.workspace

    def ensure_hub(
        self,
        *,
        relay_url: str | None = None,
        relay_token: str | None = None,
        extra_env: dict[str, str] | None = None,
    ) -> str:
        if self.config.hub_url:
            return self.config.hub_url
        if self.hub_proc is not None and self.hub_proc.proc.poll() is None:
            return self.hub_proc.base_url
        if not self.config.hub_bin:
            raise ClientError("No --hub-url or --hub-bin configured")
        ws = self._require_workspace()
        merged_env = build_isolated_env(ws, extra_env=extra_env)
        static_dist = self.config.repo_root / "web" / "dist"
        if (
            not os.environ.get("WP_STATIC_DIR")
            and "WP_STATIC_DIR" not in merged_env
            and (static_dist / "index.html").is_file()
        ):
            merged_env["WP_STATIC_DIR"] = str(static_dist)
        proc = ManagedProcess.start_hub(
            self.config.hub_bin,
            ws.data_dir,
            relay_url=relay_url,
            relay_token=relay_token,
            extra_env=merged_env,
        )
        self.hub_proc = proc
        self._processes.append(proc)
        return proc.base_url

    @property
    def hub_client(self) -> HttpClient:
        return HttpClient(self.ensure_hub(), timeout=self.config.timeout_s)

    def ensure_relay(self, *, extra_env: dict[str, str] | None = None) -> str:
        if self.config.relay_url:
            return self.config.relay_url
        if self.relay_proc is not None and self.relay_proc.proc.poll() is None:
            return self.relay_proc.base_url
        if not self.config.relay_bin:
            raise ClientError("No --relay-url or --relay-bin configured")
        ws = self._require_workspace()
        proc = ManagedProcess.start_relay(
            self.config.relay_bin,
            ws.relay_data_dir,
            self.config.relay_token,
            extra_env=extra_env,
        )
        self.relay_proc = proc
        self._processes.append(proc)
        return proc.base_url

    @property
    def relay_client(self) -> HttpClient:
        return HttpClient(
            self.ensure_relay(),
            default_bearer=self.config.relay_token,
            timeout=self.config.timeout_s,
        )

    def ensure_desktop(self, *, extra_env: dict[str, str] | None = None) -> ManagedProcess:
        if self.desktop_proc is not None and self.desktop_proc.proc.poll() is None:
            return self.desktop_proc
        if not self.config.desktop_bin:
            raise ClientError("No --desktop-bin configured")
        ws = self._require_workspace()
        merged_env = build_isolated_env(ws, extra_env=extra_env)
        proc = ManagedProcess.start_desktop(
            self.config.desktop_bin,
            ws.data_dir,
            extra_env=merged_env,
        )
        self.desktop_proc = proc
        self._processes.append(proc)
        return proc

    def mcp_stdio_client(
        self,
        *,
        data_dir: Path | None = None,
        hub_url: str | None = None,
        offline_hub: bool = False,
        extra_args: list[str] | None = None,
        extra_env: dict[str, str] | None = None,
    ) -> McpStdioClient:
        if not self.config.mcp_bin:
            raise ClientError("No --mcp-bin configured")
        ws = self._require_workspace()
        target_data_dir = data_dir or ws.data_dir
        args = ["--data-dir", str(target_data_dir)]
        if extra_args:
            args.extend(extra_args)

        env_updates: dict[str, str] = {"WP_DATA_DIR": str(target_data_dir)}
        if offline_hub:
            unused_port = find_free_port()
            env_updates["WP_HUB_URL"] = f"http://127.0.0.1:{unused_port}"
        elif hub_url:
            env_updates["WP_HUB_URL"] = hub_url
        elif self.hub_proc is not None:
            env_updates["WP_HUB_URL"] = self.hub_proc.base_url
        elif self.config.hub_url:
            env_updates["WP_HUB_URL"] = self.config.hub_url

        if extra_env:
            env_updates.update(extra_env)

        client = McpStdioClient(
            [self.config.mcp_bin, *args],
            env=_sanitized_child_env(env_updates),
            timeout=self.config.timeout_s,
        )
        self._mcp_clients.append(client)
        return client

    def mcp_http_client(self) -> McpHttpClient:
        return McpHttpClient(self.ensure_hub(), timeout=self.config.timeout_s)

    def git_helper(self, repo_dir: Path | None = None) -> GitHelper:
        if repo_dir is not None:
            return GitHelper(repo_dir)
        return GitHelper(self._require_workspace().project_dir)

    def register_cleanup(self, fn: Callable[[], None]) -> None:
        self._cleanups.append(fn)

    def verify_fixtures_unmodified(self) -> None:
        current = verify_fixtures_manifest(self.config.fixtures_dir)
        if current != self.fixture_baseline:
            raise AssertionError("Synthetic fixtures modified during test execution!")

    def cleanup(self, *, failed: bool = False) -> None:
        for fn in reversed(self._cleanups):
            try:
                fn()
            except Exception:
                pass
        for mc in reversed(self._mcp_clients):
            try:
                mc.close()
            except Exception:
                pass
        for proc in reversed(self._processes):
            try:
                proc.stop()
            except Exception:
                pass
        if not (failed and self.config.keep_sandbox):
            for ws in reversed(self._workspaces):
                try:
                    safe_rmtree(ws.root)
                except Exception:
                    pass
        self.verify_fixtures_unmodified()
