#!/usr/bin/env python3
"""Opaque-box E2E test runner for work-platform (Python 3.13 stdlib only)."""

from __future__ import annotations

import hashlib
import http.server
import importlib
import json
import os
import re
import socketserver
import sys
import tempfile
import textwrap
import threading
import time
import traceback
from dataclasses import asdict
from pathlib import Path
from typing import Any

# Bootstrap import path so `lib` and `test_tier*` resolve regardless of cwd.
E2E_DIR = Path(__file__).resolve().parent
if str(E2E_DIR) not in sys.path:
    sys.path.insert(0, str(E2E_DIR))

from lib.audit_helpers import (  # noqa: E402
    measure_process_footprint,
    scan_decoupling,
    scan_secrets,
    scan_text_decoupling,
    scan_text_secrets,
)
from lib.clients import GitHelper, HttpClient, McpHttpClient, McpStdioClient  # noqa: E402
from lib.config import (  # noqa: E402
    ALL_FEATURES,
    OPERATIONAL_FEATURES,
    TIER1_MIN_PER_FEATURE,
    TIER2_MIN_PER_FEATURE,
    TIER_MIN_COUNTS,
    ConfigError,
    RunnerConfig,
    TestCase,
    TestResult,
    parse_args,
    resolve_config,
    validate_live_targets,
)
from lib.desktop_perf import find_process_tree_pids  # noqa: E402
from lib.sandbox import (  # noqa: E402
    TestContext,
    assert_paths_unchanged,
    clone_workspace,
    create_junction,
    safe_rmtree,
    snapshot_paths,
    validate_fixture_formats,
    verify_fixtures_manifest,
)
from lib.usage_fixtures import Mock8317Server, seed_full_usage_sandbox  # noqa: E402
from lib.zip_helpers import validate_session_export_zip  # noqa: E402


def _selected_tiers(tier_arg: str) -> list[int]:
    if tier_arg == "all":
        return [1, 2, 3, 4]
    return [int(tier_arg)]


def discover_tier_tests(
    tiers: list[int],
) -> tuple[dict[int, list[TestCase]], list[int], list[str]]:
    """Dynamically import `test_tier{N}` modules and validate TestCase contracts & quotas."""
    loaded: dict[int, list[TestCase]] = {}
    missing_tiers: list[int] = []
    quota_errors: list[str] = []
    seen_ids: set[str] = set()

    for t in tiers:
        mod_name = f"test_tier{t}"
        try:
            mod = importlib.import_module(mod_name)
        except ModuleNotFoundError as exc:
            if exc.name == mod_name:
                missing_tiers.append(t)
                continue
            raise

        get_tests_fn = getattr(mod, "get_tests", None)
        if not callable(get_tests_fn):
            raise RuntimeError(f"{mod_name}.py does not define callable get_tests() -> list[TestCase]")

        cases = list(get_tests_fn())
        for tc in cases:
            if not isinstance(tc, TestCase):
                raise TypeError(f"{mod_name}.get_tests() returned non-TestCase item: {tc!r}")
            if tc.tier != t:
                raise ValueError(f"{mod_name} returned TestCase {tc.id} with mismatched tier={tc.tier}")
            if tc.id in seen_ids:
                raise ValueError(f"Duplicate TestCase id across suites: {tc.id}")
            seen_ids.add(tc.id)

        min_total = TIER_MIN_COUNTS[t]
        if len(cases) < min_total:
            quota_errors.append(
                f"Tier {t} has {len(cases)} tests, below minimum quota {min_total}"
            )

        if t in (1, 2):
            min_per_feat = TIER1_MIN_PER_FEATURE if t == 1 else TIER2_MIN_PER_FEATURE
            counts: dict[str, int] = {f: 0 for f in ALL_FEATURES}
            for tc in cases:
                if tc.feature in counts:
                    counts[tc.feature] += 1
            under = {f: c for f, c in counts.items() if c < min_per_feat}
            if under:
                quota_errors.append(
                    f"Tier {t} features below minimum {min_per_feat} tests: {under}"
                )

        loaded[t] = cases

    return loaded, missing_tiers, quota_errors


def _filter_tests(tests: list[TestCase], expr: str | None) -> list[TestCase]:
    if not expr:
        return tests
    stripped = expr.strip()
    m_feat = re.fullmatch(r"\[F([1-8])\]", stripped, re.IGNORECASE)
    if m_feat:
        num = m_feat.group(1)
        feat_code = f"E0{num}"
        tag_rx = re.compile(rf"\[[^\]]*\bF{num}\b[^\]]*\]", re.IGNORECASE)
        return [
            t
            for t in tests
            if t.feature == feat_code
            or bool(tag_rx.search(t.title))
            or "[f1-f8]" in t.title.lower()
        ]
    if re.fullmatch(r"\[F[1-8](?:[+/,-]F?[1-8])+\]", stripped, re.IGNORECASE):
        needle = stripped.lower()
        return [t for t in tests if needle in t.title.lower()]
    try:
        rx = re.compile(expr, re.IGNORECASE)
    except re.error:
        needle = expr.lower()
        return [
            t
            for t in tests
            if needle in t.id.lower() or needle in t.feature.lower() or needle in t.title.lower()
        ]
    return [
        t
        for t in tests
        if rx.search(t.id) or rx.search(t.feature) or rx.search(t.title)
    ]


def _write_json_report(path: Path | None, payload: dict[str, Any]) -> None:
    if path is None:
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8")


# ---------------------------------------------------------------------------
# Ephemeral stdlib test server for --self-check (never used in live mode)
# ---------------------------------------------------------------------------

class _ThreadedHTTPServer(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True
    allow_reuse_address = True


def _run_self_check(cfg: RunnerConfig) -> int:
    print("[self-check] Starting E2E harness self-check (stdlib ephemeral servers only)...")
    host_before = snapshot_paths()
    steps: list[tuple[str, bool, str]] = []

    def record(name: str, ok: bool, detail: str) -> None:
        steps.append((name, ok, detail))
        tag = "PASS" if ok else "FAIL"
        print(f"  [{tag}] {name}: {detail}")

    # 1. Fixture manifest & format checks
    try:
        baseline = verify_fixtures_manifest(cfg.fixtures_dir)
        fmt_checks = validate_fixture_formats(cfg.fixtures_dir)
        record(
            "fixtures",
            True,
            f"{len(baseline)} files verified; {len(fmt_checks)} format checks passed",
        )
    except Exception as exc:
        record("fixtures", False, str(exc))
        baseline = {}

    # 2. Sandbox NTFS junction + safe_rmtree target preservation + clone_workspace
    tmp_root = Path(tempfile.mkdtemp(prefix="wp_selfcheck_")).resolve()
    try:
        target_dir = tmp_root / "target_store" / "skill_x"
        target_dir.mkdir(parents=True, exist_ok=True)
        sentinel = target_dir / "SKILL.md"
        sentinel.write_text("sentinel-intact\n", encoding="utf-8")

        sandbox_dir = tmp_root / "sandbox_parent"
        junc_path = sandbox_dir / "skills" / "skill_x"
        create_junction(junc_path, target_dir)
        assert (junc_path / "SKILL.md").read_text(encoding="utf-8") == "sentinel-intact\n"
        safe_rmtree(sandbox_dir)
        assert not sandbox_dir.exists(), "sandbox_dir should be removed"
        assert sentinel.is_file() and sentinel.read_text(encoding="utf-8") == "sentinel-intact\n"

        if baseline:
            ws = clone_workspace(cfg.fixtures_dir, base_tmp=tmp_root)
            try:
                junc_skill = ws.hermes_dir / "skills" / "shared-skill-alpha" / "SKILL.md"
                assert junc_skill.is_file()
                git = GitHelper(ws.project_dir)
                assert not git.is_dirty(), "cloned sample_project git repo should start clean"
                (ws.project_dir / "dirty.txt").write_text("temp\n", encoding="utf-8")
                assert git.is_dirty(), "git should detect dirty file"
            finally:
                safe_rmtree(ws.root)
            after_clone_sha = verify_fixtures_manifest(cfg.fixtures_dir)
            assert after_clone_sha == baseline
        record("sandbox_junction_git", True, "junction target preserved; clone_workspace & GitHelper ok")
    except Exception as exc:
        record("sandbox_junction_git", False, f"{exc}\n{traceback.format_exc()}")
    finally:
        safe_rmtree(tmp_root)

    # 3. Ephemeral stdlib HTTP/SSE/MCP server + HttpClient/SseSubscriber/McpHttpClient
    sse_release = threading.Event()

    class _SelfCheckHandler(http.server.BaseHTTPRequestHandler):
        def log_message(self, fmt: str, *args: Any) -> None:
            return

        def do_GET(self) -> None:
            if self.path == "/health":
                body = json.dumps({"status": "ok"}).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
            elif self.path == "/err":
                body = json.dumps({"error": "unauthorized"}).encode("utf-8")
                self.send_response(401)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
            elif self.path in ("/events", "/sse"):
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.send_header("Cache-Control", "no-cache")
                self.end_headers()
                self.wfile.write(b': connected\n\nevent: self_check\nid: 1\ndata: {"ping":true}\n\n')
                self.wfile.flush()
                sse_release.wait(timeout=3.0)
            else:
                self.send_response(404)
                self.end_headers()

        def do_POST(self) -> None:
            length = int(self.headers.get("Content-Length", "0"))
            raw = self.rfile.read(length) if length > 0 else b"{}"
            req = json.loads(raw.decode("utf-8"))
            if self.path == "/echo":
                resp_obj = {
                    "auth": self.headers.get("Authorization", ""),
                    "echo": req,
                }
                body = json.dumps(resp_obj).encode("utf-8")
                self.send_response(201)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
            elif self.path == "/mcp":
                method = req.get("method")
                req_id = req.get("id")
                if method == "initialize":
                    result: dict[str, Any] = {
                        "protocolVersion": "2024-11-05",
                        "serverInfo": {"name": "ephemeral-selfcheck", "version": "1.0"},
                        "capabilities": {"tools": {}},
                    }
                elif method == "tools/list":
                    result = {"tools": [{"name": "echo_tool", "description": "Self-check echo"}]}
                elif method == "tools/call":
                    args = req.get("params", {}).get("arguments", {})
                    result = {"content": [{"type": "text", "text": json.dumps({"ok": True, "args": args})}]}
                else:
                    result = {"ok": True}
                body = json.dumps({"jsonrpc": "2.0", "id": req_id, "result": result}).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Mcp-Session-Id", "selfcheck-session-1")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
            else:
                self.send_response(404)
                self.end_headers()

    srv = _ThreadedHTTPServer(("127.0.0.1", 0), _SelfCheckHandler)
    port = srv.server_address[1]
    srv_thread = threading.Thread(target=srv.serve_forever, daemon=True)
    srv_thread.start()
    try:
        base_url = f"http://127.0.0.1:{port}"
        client = HttpClient(base_url, default_bearer="wp-e2e-synthetic-token", timeout=5.0)
        r_health = client.get("/health")
        assert r_health.status == 200 and r_health.json_data == {"status": "ok"}
        r_echo = client.post("/echo", json_body={"hello": "world"})
        assert r_echo.status == 201 and r_echo.json_data["auth"] == "Bearer wp-e2e-synthetic-token"
        r_err = client.get("/err")
        assert r_err.status == 401 and r_err.json_data["error"] == "unauthorized"

        with client.subscribe_sse("/events", timeout=5.0) as sse:
            ev = sse.wait_for(event_name="self_check", timeout=3.0)
            assert ev.json_data == {"ping": True} and ev.id == "1"
        assert sse._thread is not None and not sse._thread.is_alive(), (
            "SseSubscriber reader thread remained alive after close()"
        )

        mcp_http = McpHttpClient(base_url, timeout=5.0)
        mcp_http.initialize()
        assert mcp_http.session_id == "selfcheck-session-1"
        tools = mcp_http.list_tools()
        assert len(tools) == 1 and tools[0]["name"] == "echo_tool"
        out = mcp_http.call_tool_json("echo_tool", {"k": "v"})
        assert out == {"ok": True, "args": {"k": "v"}}
        assert mcp_http.probe_legacy_sse() == 200
        record("http_sse_mcp_clients", True, f"HttpClient, SseSubscriber, McpHttpClient ok on 127.0.0.1:{port}")
    except Exception as exc:
        record("http_sse_mcp_clients", False, f"{exc}\n{traceback.format_exc()}")
    finally:
        sse_release.set()
        srv.shutdown()
        srv.server_close()

    # 4. Ephemeral Python stdio JSON-RPC echo -> McpStdioClient
    tmp_mcp_dir = Path(tempfile.mkdtemp(prefix="wp_mcp_selfcheck_")).resolve()
    try:
        echo_script = tmp_mcp_dir / "echo_mcp.py"
        echo_script.write_text(
            textwrap.dedent(
                """
                import json, sys
                sys.stderr.write("selfcheck stderr boot\\n")
                sys.stderr.flush()
                for line in sys.stdin:
                    line = line.strip()
                    if not line:
                        continue
                    req = json.loads(line)
                    method = req.get("method")
                    req_id = req.get("id")
                    if req_id is None:
                        continue
                    if method == "initialize":
                        res = {"protocolVersion": "2024-11-05", "capabilities": {"tools": {}}}
                    elif method == "tools/list":
                        res = {"tools": [{"name": "capture_idea"}]}
                    elif method == "tools/call":
                        args = req.get("params", {}).get("arguments", {})
                        if args.get("emit_noise"):
                            sys.stdout.write("NON_JSON_NOISE\\n")
                            sys.stdout.flush()
                        res = {"content": [{"type": "text", "text": json.dumps({"echoed": args})}]}
                    else:
                        res = {}
                    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": req_id, "result": res}) + "\\n")
                    sys.stdout.flush()
                """
            ).strip()
            + "\n",
            encoding="utf-8",
        )
        with McpStdioClient([sys.executable, str(echo_script)], timeout=5.0) as mcp:
            mcp.initialize()
            tools = mcp.list_tools()
            assert tools and tools[0]["name"] == "capture_idea"
            clean_res = mcp.call_tool_json("capture_idea", {"title": "abc"})
            assert clean_res == {"echoed": {"title": "abc"}}
            assert mcp.stdout_violations == [], f"Unexpected stdout_violations: {mcp.stdout_violations}"
            assert any("selfcheck stderr boot" in ln for ln in mcp.stderr_lines)
            noisy_res = mcp.call_tool_json("capture_idea", {"emit_noise": True})
            assert noisy_res == {"echoed": {"emit_noise": True}}
            assert mcp.stdout_violations == ["NON_JSON_NOISE"]
        record("mcp_stdio_client", True, "McpStdioClient JSON-RPC, stderr capture & stdout hygiene tracking ok")
    except Exception as exc:
        record("mcp_stdio_client", False, f"{exc}\n{traceback.format_exc()}")
    finally:
        safe_rmtree(tmp_mcp_dir)

    # 5. Audit helpers (footprint + secret/decoupling positive & clean checks)
    try:
        fp = measure_process_footprint(os.getpid(), sample_duration_s=0.05)
        assert fp.rss_bytes > 0

        # Dynamically construct test strings so this file contains zero literal secret patterns.
        fake_pat = "ghp_" + "A" * 24
        fake_pem = "-----BEGIN RSA " + "PRIVATE KEY-----"
        assert len(scan_text_secrets(f"token={fake_pat}\n{fake_pem}\n", "mem")) == 2
        assert len(scan_text_secrets('password="DUMMY_TOKEN_DO_NOT_USE"\n', "mem")) == 0
        assert len(scan_text_secrets('password="real_secret_value_123" # SYNTHETIC_FIXTURE_ONLY\n', "mem")) == 0

        bad_cpa = "http://127.0.0.1:" + "8317/v1"
        bad_llm = "https://api." + "openai.com/v1"
        assert len(scan_text_decoupling(f'url = "{bad_cpa}"\nother = "{bad_llm}"\n', "mem.rs")) == 2
        assert len(scan_text_decoupling('let v = "HTTP_PROXY";\n', "mem.rs")) == 1
        assert len(scan_text_decoupling('async-openai = "0.20"\n', "Cargo.toml", is_manifest=True)) == 1
        assert len(scan_text_decoupling('openai = "0.1"\n', "Cargo.toml", is_manifest=True)) == 1
        assert len(scan_text_decoupling('openai-custom = "0.1"\n# openai = "0.1"\n', "Cargo.toml", is_manifest=True)) == 0
        assert len(scan_text_decoupling("// read-only note about HTTP_PROXY\n", "mem.rs")) == 0

        sec_report = scan_secrets(cfg.repo_root, include_fixtures=False)
        dec_report = scan_decoupling(cfg.repo_root)
        detail = (
            f"RSS={fp.rss_bytes}B ({fp.method}), "
            f"secrets_scanned={sec_report.scanned_files}, "
            f"decoupling_scanned={dec_report.scanned_files}"
        )
        if not sec_report.passed:
            sec_preview = "; ".join(f"{v.rule}:{v.file}:{v.line}" for v in sec_report.violations[:5])
            detail += f"; secret_violations=[{sec_preview}]"
        if not dec_report.passed:
            dec_preview = "; ".join(f"{v.rule}:{v.file}:{v.line}" for v in dec_report.violations[:5])
            detail += f"; decoupling_violations=[{dec_preview}]"
        record(
            "audit_helpers",
            dec_report.passed and sec_report.passed,
            detail,
        )
    except Exception as exc:
        record("audit_helpers", False, f"{exc}\n{traceback.format_exc()}")

    # 5b. R1-R6 helpers (usage_fixtures, Mock8317Server, zip_helpers, desktop_perf)
    tmp_r3_dir = Path(tempfile.mkdtemp(prefix="wp_r3_selfcheck_")).resolve()
    try:
        import io
        import zipfile

        seeded = seed_full_usage_sandbox(
            tmp_r3_dir / "cpa", tmp_r3_dir / "cockpit", mirrored_dedup=True
        )
        assert seeded["usage_db"]["events_count"] >= 3
        with Mock8317Server(mode="online") as mock8317:
            mc = HttpClient(mock8317.base_url, timeout=3.0)
            assert mc.get("/healthz").status == 200
            assert mc.get("/v0/management/usage").status == 404
            mock8317.set_mode("unauthorized")
            assert mc.get("/v0/management/usage-queue").status == 401
            saved_port = mock8317.port
            mock8317.set_mode("closed")
            mock8317.set_mode("online")
            assert mock8317.port == saved_port
            assert mc.get("/healthz").status == 200

        with Mock8317Server(mode="closed") as mock_closed:
            mc2 = HttpClient(mock_closed.base_url, timeout=3.0)
            closed_port = mock_closed.port
            mock_closed.set_mode("online")
            assert mock_closed.port == closed_port
            assert mc2.get("/healthz").status == 200

        from unittest.mock import patch

        sample_cases = [
            TestCase("T1-F01-01", 1, "F01", "Legacy F01", [], lambda _: None),
            TestCase("T1-E01-01", 1, "E01", "[F1] Batch delete", [], lambda _: None),
            TestCase("T3-PAIR-41", 3, "E03", "[F1+F3] Batch delete + ZIP", [], lambda _: None),
            TestCase("T4-SCEN-16", 4, "E08", "[F1-F8] Full gate", [], lambda _: None),
        ]
        f1_filtered = _filter_tests(sample_cases, "[F1]")
        assert [t.id for t in f1_filtered] == ["T1-E01-01", "T3-PAIR-41", "T4-SCEN-16"], (
            f"Unexpected [F1] filter result: {[t.id for t in f1_filtered]}"
        )

        ext_mock = tmp_r3_dir / "ext_root_mock"
        ext_mock.mkdir(parents=True, exist_ok=True)
        (ext_mock / "usage.db").write_bytes(b"sqlite-mock")
        (ext_mock / "logs").mkdir(exist_ok=True)
        with patch("lib.sandbox._external_tool_watch_roots", return_value=[ext_mock]):
            snap_before = snapshot_paths([ext_mock])
            (ext_mock / "transient.lock").write_text("1", encoding="utf-8")
            (ext_mock / "logs" / "run.log").write_text("x", encoding="utf-8")
            os.utime(ext_mock, None)
            snap_churn = snapshot_paths([ext_mock])
            assert_paths_unchanged(snap_before, snap_churn)
            (ext_mock / "config.json").write_text('{"mutated":true}', encoding="utf-8")
            snap_mut = snapshot_paths([ext_mock])
            try:
                assert_paths_unchanged(snap_before, snap_mut)
            except AssertionError:
                pass
            else:
                raise AssertionError("Expected assert_paths_unchanged to fail on real config.json creation")

        buf = io.BytesIO()
        conv_obj = {"id": "s1", "messages": [{"index": 0, "role": "user", "content": "hi"}]}
        conv_bytes = json.dumps(conv_obj).encode("utf-8")
        manifest_obj = {
            "kind": "wp-session-export",
            "packageVersion": 1,
            "exportedAt": "2026-11-26T12:00:00Z",
            "sessions": [
                {
                    "id": "s1",
                    "client": "codex",
                    "externalSessionId": "ext-s1",
                    "title": "Selfcheck",
                    "updatedAt": "2026-11-26T12:00:00Z",
                    "messageCount": 1,
                    "fileEntry": "files/0001-ext_s1/conversation.json",
                    "sizeBytes": len(conv_bytes),
                    "sha256": hashlib.sha256(conv_bytes).hexdigest(),
                }
            ],
        }
        with zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED) as zf:
            zf.writestr("manifest.json", json.dumps(manifest_obj))
            zf.writestr("files/0001-ext_s1/conversation.json", conv_bytes)
            zf.writestr("files/0001-ext_s1/conversation.md", "# Selfcheck\n\nhi\n")
        z_res = validate_session_export_zip(buf.getvalue(), expected_ids=["s1"])
        assert "s1" in z_res["sessions"]

        tree = find_process_tree_pids(os.getpid())
        assert any(pid == os.getpid() for pid, _ in tree)
        record(
            "r1_r6_helpers",
            True,
            f"usage_fixtures, Mock8317Server, zip_helpers, desktop_perf ok (tree={len(tree)})",
        )
    except Exception as exc:
        record("r1_r6_helpers", False, f"{exc}\n{traceback.format_exc()}")
    finally:
        safe_rmtree(tmp_r3_dir)

    # 6. Host path non-mutation check
    try:
        host_after = snapshot_paths()
        assert_paths_unchanged(host_before, host_after)
        record("host_non_mutation", True, f"Verified {len(host_before)} host paths unchanged")
    except Exception as exc:
        record("host_non_mutation", False, str(exc))

    all_ok = all(ok for _, ok, _ in steps)
    _write_json_report(
        cfg.json_report,
        {
            "mode": "self-check",
            "passed": all_ok,
            "steps": [{"name": n, "passed": ok, "detail": d} for n, ok, d in steps],
        },
    )
    print(f"[self-check] {'PASSED' if all_ok else 'FAILED'} ({sum(1 for _, ok, _ in steps if ok)}/{len(steps)} checks)")
    return 0 if all_ok else 1


def _run_dry_run(cfg: RunnerConfig) -> int:
    tiers = _selected_tiers(cfg.tier)
    fixture_ok = True
    fixture_count = 0
    fixture_errors: list[str] = []

    try:
        baseline = verify_fixtures_manifest(cfg.fixtures_dir)
        validate_fixture_formats(cfg.fixtures_dir)
        fixture_count = len(baseline)
    except Exception as exc:
        fixture_ok = False
        fixture_errors.append(str(exc))

    loaded, missing_tiers, quota_errors = discover_tier_tests(tiers)

    print(f"[dry-run] Fixtures: {'OK' if fixture_ok else 'FAIL'} ({fixture_count} files)")
    for err in fixture_errors:
        print(f"  [FAIL] {err}", file=sys.stderr)

    all_loaded_tests: list[TestCase] = []
    tier_summary: dict[str, Any] = {}
    for t in tiers:
        if t in loaded:
            cases = loaded[t]
            all_loaded_tests.extend(cases)
            by_feat: dict[str, int] = {}
            for tc in cases:
                by_feat[tc.feature] = by_feat.get(tc.feature, 0) + 1
            tier_summary[str(t)] = {"status": "loaded", "count": len(cases), "by_feature": dict(sorted(by_feat.items()))}
            print(f"  Tier {t}: LOADED ({len(cases)} tests)")
        else:
            tier_summary[str(t)] = {"status": "missing", "count": 0}
            print(f"  Tier {t}: MISSING (test_tier{t}.py not present)")

    filtered = _filter_tests(all_loaded_tests, cfg.filter_expr)
    if cfg.list_only and filtered:
        print("[list] Selected tests:")
        for tc in filtered:
            print(f"  {tc.id} [T{tc.tier} {tc.feature}] {tc.title} (requires={','.join(tc.requires) or 'none'})")

    print(f"[dry-run] Targets: {cfg.resolution_notes}")
    for qerr in quota_errors:
        print(f"  [FAIL] {qerr}", file=sys.stderr)

    strict_fail = cfg.strict_tiers and bool(missing_tiers)
    if strict_fail:
        print(f"  [FAIL] --strict-tiers enabled and missing tiers: {missing_tiers}", file=sys.stderr)

    passed = fixture_ok and not quota_errors and not strict_fail
    _write_json_report(
        cfg.json_report,
        {
            "mode": "dry-run",
            "passed": passed,
            "fixtures_ok": fixture_ok,
            "fixtures_count": fixture_count,
            "fixture_errors": fixture_errors,
            "tiers": tier_summary,
            "missing_tiers": missing_tiers,
            "quota_errors": quota_errors,
            "filtered_count": len(filtered),
            "resolution_notes": cfg.resolution_notes,
        },
    )
    return 0 if passed else 1


def _run_live(cfg: RunnerConfig) -> int:
    tiers = _selected_tiers(cfg.tier)
    host_before = snapshot_paths()

    try:
        fixture_baseline = verify_fixtures_manifest(cfg.fixtures_dir)
        validate_fixture_formats(cfg.fixtures_dir)
    except Exception as exc:
        print(f"[ERROR] Fixture validation failed: {exc}", file=sys.stderr)
        return 2

    loaded, missing_tiers, quota_errors = discover_tier_tests(tiers)
    if missing_tiers:
        print(
            f"[ERROR] Live mode requires tier module(s) {missing_tiers} "
            f"(missing test_tier*.py). No mock fallback allowed.",
            file=sys.stderr,
        )
        return 2
    if quota_errors:
        for qerr in quota_errors:
            print(f"[ERROR] Quota violation: {qerr}", file=sys.stderr)
        return 2

    all_tests = [tc for t in tiers for tc in loaded[t]]
    selected = _filter_tests(all_tests, cfg.filter_expr)
    if not selected:
        print("[ERROR] No tests matched selection/filter.", file=sys.stderr)
        return 2

    try:
        validate_live_targets(cfg, selected)
    except ConfigError as exc:
        print(f"[ERROR] {exc}", file=sys.stderr)
        return 2

    results: list[TestResult] = []
    for tc in selected:
        ctx = TestContext(config=cfg, fixture_baseline=fixture_baseline)
        t0 = time.perf_counter()
        status = "passed"
        err_msg: str | None = None
        tb_str: str | None = None
        try:
            tc.fn(ctx)
        except AssertionError as exc:
            status = "failed"
            err_msg = str(exc) or "AssertionError"
            tb_str = traceback.format_exc()
        except Exception as exc:
            status = "error"
            err_msg = f"{type(exc).__name__}: {exc}"
            tb_str = traceback.format_exc()
        finally:
            try:
                ctx.cleanup(failed=(status != "passed"))
            except Exception as cleanup_exc:
                if status == "passed":
                    status = "error"
                    err_msg = f"Cleanup failed: {cleanup_exc}"
                    tb_str = traceback.format_exc()

        dur = round(time.perf_counter() - t0, 4)
        results.append(
            TestResult(
                id=tc.id,
                tier=tc.tier,
                feature=tc.feature,
                title=tc.title,
                status=status,
                duration_s=dur,
                error=err_msg,
                traceback=tb_str,
            )
        )
        tag = "PASS" if status == "passed" else status.upper()
        print(f"[{tag}] {tc.id} ({dur:.2f}s) {tc.title}")
        if err_msg:
            print(f"       {err_msg}", file=sys.stderr)

    host_after = snapshot_paths()
    host_intact = True
    try:
        assert_paths_unchanged(host_before, host_after)
    except AssertionError as exc:
        host_intact = False
        print(f"[ERROR] {exc}", file=sys.stderr)

    passed_cnt = sum(1 for r in results if r.status == "passed")
    failed_cnt = sum(1 for r in results if r.status == "failed")
    error_cnt = sum(1 for r in results if r.status == "error")

    _write_json_report(
        cfg.json_report,
        {
            "mode": "live",
            "total": len(results),
            "passed": passed_cnt,
            "failed": failed_cnt,
            "error": error_cnt,
            "host_paths_intact": host_intact,
            "resolution_notes": cfg.resolution_notes,
            "results": [asdict(r) for r in results],
        },
    )

    print(
        f"[summary] total={len(results)} passed={passed_cnt} failed={failed_cnt} error={error_cnt} host_intact={host_intact}"
    )
    return 0 if (failed_cnt == 0 and error_cnt == 0 and host_intact) else 1


def main(argv: list[str] | None = None) -> int:
    ns = parse_args(argv)
    try:
        cfg = resolve_config(ns)
    except ConfigError as exc:
        print(f"[ERROR] {exc}", file=sys.stderr)
        return 2

    if cfg.self_check:
        return _run_self_check(cfg)
    if cfg.dry_run or cfg.list_only:
        return _run_dry_run(cfg)
    return _run_live(cfg)


if __name__ == "__main__":
    raise SystemExit(main())
