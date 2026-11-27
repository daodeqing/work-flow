#!/usr/bin/env python3
"""Deterministic synthetic fixture generator & integrity verifier for work-platform E2E tests.

Usage:
    python generate_fixtures.py [--write | --check] [--out-dir <path>]
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import tomllib
from pathlib import Path
from typing import Any

FIXED_TS = "2026-11-25T10:00:00Z"
FIXED_TS_US = "2026-11-25T10:00:00.000000Z"
FIXED_TS_NS_STR = "2026-11-25T10:00:00.000000000Z"
FIXED_SQLITE_DT_1 = "2026-11-25 10:00:00.0000000+00:00"
FIXED_SQLITE_DT_2 = "2026-11-25 10:05:00.0000000+00:00"
FIXED_EPOCH_NS_1 = 1795600800000000000
FIXED_EPOCH_NS_2 = 1795601100000000000

EXCLUDED_MANIFEST_NAMES = {"generate_fixtures.py", "manifest.sha256.json"}


def _json_pretty(obj: Any) -> bytes:
    return (json.dumps(obj, indent=2, sort_keys=True, ensure_ascii=False) + "\n").encode("utf-8")


def _jsonl_bytes(records: list[dict[str, Any]]) -> bytes:
    lines = [
        json.dumps(rec, sort_keys=True, ensure_ascii=False, separators=(",", ":"))
        for rec in records
    ]
    return ("\n".join(lines) + "\n").encode("utf-8")


def _text_bytes(text: str) -> bytes:
    normalized = text.replace("\r\n", "\n").replace("\r", "\n")
    return normalized.encode("utf-8")


def _compress_zstd(raw_bytes: bytes) -> bytes:
    try:
        import zstandard  # type: ignore

        cctx = zstandard.ZstdCompressor(
            level=3,
            write_content_size=True,
            write_checksum=True,
        )
        return cctx.compress(raw_bytes)
    except ImportError:
        zstd_bin = shutil.which("zstd")
        if not zstd_bin:
            raise RuntimeError(
                "Neither 'zstandard' Python package nor 'zstd' CLI is available to compress .jsonl.zst"
            )
        with tempfile.TemporaryDirectory(prefix="wp_zstd_") as tmp_dir:
            tmp_in = Path(tmp_dir) / "input.jsonl"
            tmp_out = Path(tmp_dir) / "output.jsonl.zst"
            tmp_in.write_bytes(raw_bytes)
            subprocess.run(
                [zstd_bin, "-q", "-f", "-3", str(tmp_in), "-o", str(tmp_out)],
                check=True,
                capture_output=True,
            )
            return tmp_out.read_bytes()


def _decompress_zstd(compressed_bytes: bytes) -> bytes:
    try:
        import zstandard  # type: ignore

        dctx = zstandard.ZstdDecompressor()
        return dctx.decompress(compressed_bytes)
    except ImportError:
        zstd_bin = shutil.which("zstd")
        if not zstd_bin:
            raise RuntimeError(
                "Neither 'zstandard' Python package nor 'zstd' CLI is available to decompress .jsonl.zst"
            )
        proc = subprocess.run(
            [zstd_bin, "-dc"],
            input=compressed_bytes,
            check=True,
            capture_output=True,
        )
        return proc.stdout


def _build_cindy_global_agents_md() -> str:
    user_lines = [
        "# Synthetic CindyGlobal User Rules",
        "- Keep all local-first workspace files deterministic and UTF-8 LF.",
        "- Never alter proxy environment variables or CPA endpoints.",
        "- Preserve existing hand-written project specifications.",
        "- Store temporary scratch artifacts outside project source trees.",
        "- Prefer concise handoff summaries of 3 to 5 lines.",
        "- Do not delete client-managed marker files.",
    ]
    assert len(user_lines) == 7

    blank_line = [""]

    xdt_sections: list[str] = [
        "You are Codex, an agent based on GPT-6. You and the user share one workspace, and your job is to collaborate with them until their intended goal is completely handled.",
        "",
        "# When to ask the user for permission",
        "Synthetic XDT-managed guideline block for permission boundaries.",
        "Confirm destructive actions outside the designated sandbox directory.",
        "Never modify real host user configuration directories during tests.",
        "Preserve existing environment variables and proxy settings at all times.",
        "Escalate only when requirements are ambiguous or safety invariants conflict.",
        "Document any prerequisite tool checks clearly before execution.",
        "Keep user-authored rules above this managed section completely intact.",
        "Respect local-first storage paths and explicit workspace flags.",
        "Verify target file ownership before applying automated updates.",
        "Report permission denials cleanly with actionable remediation hints.",
        "",
        "# Autonomy and persistence",
        "Work methodically through multi-step tasks until verification completes.",
        "Prefer small, reversible edits over sweeping unverified rewrites.",
        "Re-read modified configuration files to ensure structural integrity.",
        "Check exit codes and output artifacts after every shell command.",
        "Do not fabricate results when a prerequisite binary is unavailable.",
        "Keep intermediate state reproducible across repeated executions.",
        "Isolate temporary test files inside dedicated scratch directories.",
        "Surface concrete error diagnostics rather than silent fallbacks.",
        "Validate schema constraints prior to persisting workspace state.",
        "Clean up temporary subprocesses and file handles before exiting.",
        "",
        "# Personality",
        "Communicate directly, calmly, and concisely without unnecessary filler.",
        "Focus on factual observations, verified paths, and deterministic behavior.",
        "",
        "## Writing style",
        "Use short paragraphs and scannable bullet points for technical summaries.",
        "Cite exact file paths, symbol names, and command outputs.",
        "Avoid speculative statements when direct inspection is possible.",
        "Keep markdown headings consistent and properly nested.",
        "Prefer active voice and unambiguous terminology.",
        "Highlight breaking changes and invariants prominently.",
        "Ensure all code blocks declare an explicit language tag when helpful.",
        "Maintain consistent terminology matching the project specification.",
        "Keep status updates brief and anchored to observable progress.",
        "Avoid redundant restatements across adjacent sections.",
        "Format identifiers and CLI flags in inline code spans.",
        "Keep line lengths readable across desktop and terminal views.",
        "Separate factual observations from inferred conclusions.",
        "Ensure every checklist item maps to an independently testable outcome.",
        "",
        "## Technical communication",
        "State assumptions explicitly whenever external state is not inspected.",
        "Include exact commands and exit codes in verification reports.",
        "Describe boundary conditions and failure modes alongside happy paths.",
        "Reference contract schemas rather than internal implementation details.",
        "Report resource measurements with units and sampling parameters.",
        "Document caveats whenever platform-specific behavior applies.",
        "",
        "### Writing PR descriptions",
        "Summarize the problem solved, key changes, and verification performed.",
        "List modified files grouped by functional module.",
        "Note any follow-up work or intentionally excluded scope.",
        "Confirm that security and decoupling checks passed.",
        "",
        "# Working with the user",
        "Treat user-authored rules as authoritative over default templates.",
        "Never overwrite sections outside designated managed block markers.",
        "Provide dry-run previews before mutating multi-client configurations.",
        "Maintain timestamped backups before modifying existing config files.",
        "Support fast rollback to exact pre-edit byte contents.",
        "Keep handoff capsules compact enough for rapid cross-client pasting.",
        "Surface uncommitted Git changes prior to cross-client transitions.",
        "Respect read-only session logs without altering source timestamps.",
        "Preserve native client directory layouts and marker files.",
        "Ensure desktop and mobile views stay responsive and concise.",
        "Keep keyboard shortcuts predictable across all application views.",
        "Synchronize remote ideas safely using authenticated delta endpoints.",
        "",
        "## Intermediate commentary",
        "Share brief milestone updates during long-running operations.",
        "Explain the purpose of each verification step before running it.",
        "Flag unexpected workspace states immediately upon discovery.",
        "Keep progress notes synchronized with actual completed steps.",
        "Avoid noisy output during routine passing checks.",
        "Summarize batch tool results clearly after execution.",
        "Record exact failure reasons when a check exits non-zero.",
        "Trace errors back to the specific contract or input that triggered them.",
        "",
        "## Final answer",
        "Present verified outcomes concisely with supporting file paths.",
        "Confirm all required checks ran after the final edit.",
        "",
        "### Formatting rules",
        "Use three-line tables or compact bulleted lists for structured results.",
        "Use exact relative or absolute paths as requested.",
        "Keep numeric metrics paired with their measurement context.",
        "Do not emit raw credentials, tokens, or sensitive host paths.",
        "Maintain LF line endings across all generated text artifacts.",
        "Sort manifest entries lexicographically using POSIX slashes.",
        "Keep JSON output deterministic with sorted keys and trailing newline.",
        "Escape special characters properly in TOML and JSON fixtures.",
        "Preserve comments and key ordering when editing TOML configurations.",
        "Validate 0-byte edge-case files before and after transformations.",
        "Keep archive snapshots readable in plain Markdown format.",
        "Verify UTF-8 encoding for CJK and Unicode content.",
        "Ensure fenced code blocks and HTML comment markers are balanced.",
        "",
        "### Visualizations",
        "Render charts with explicit non-zero SVG bounding dimensions.",
        "Use restrained color palettes and legible axis labels.",
        "Keep chart legends compact without overlapping data series.",
        "Ensure mobile viewports display charts without horizontal overflow.",
        "Update chart metrics dynamically when underlying records change.",
        "Handle empty-dataset states gracefully with clear placeholders.",
        "Keep chart calculations deterministic from persisted event counts.",
        "Avoid heavy external charting dependencies when lightweight SVG suffices.",
        "",
        "# Rules for getting work done",
        "1. Read project specifications and interface contracts before coding.",
        "2. Verify existing directory contents before writing new artifacts.",
        "3. Follow minimal-change principles within assigned module boundaries.",
        "4. Write deterministic generators with fixed timestamps and UUIDs.",
        "5. Test boundary conditions alongside standard happy-path scenarios.",
        "6. Validate compressed and binary formats using real parsers.",
        "7. Protect Windows NTFS junction targets during recursive cleanup.",
        "8. Bypass local proxy variables when probing localhost test servers.",
        "9. Never fall back to stub servers during live verification runs.",
        "10. Enforce strict stdout JSON-RPC hygiene for stdio MCP servers.",
        "11. Keep SQLite session index readers strictly read-only (?mode=ro).",
        "12. Record exact verification commands and exit codes in handoffs.",
        "13. Confirm zero unintended modifications outside designated folders.",
        "14. Re-verify manifests byte-for-byte after repeated generator runs.",
        "",
        "# Using skills",
        "Skills encapsulate reusable workflows and domain conventions.",
        "Discover skills read-only across supported client directories.",
        "Deduplicate junctioned or symlinked skill trees without data loss.",
        "Import canonical copies into the SSOT skills directory.",
        "Validate SKILL.md frontmatter before registering imported skills.",
        "Ignore internal system skill markers during user skill discovery.",
        "Preserve original skill timestamps and source files untouched.",
        "Support nested multi-skill packs discovered under client skill roots.",
        "Allow promoting project memory entries into global shared skills.",
        "Keep promoted skill slugs sanitized and collision-safe.",
        "",
        "## When to use a skill",
        "Activate a skill whenever a workflow matches its documented trigger.",
        "Combine global rules with project-specific handoff context cleanly.",
        "Prefer canonical SSOT definitions over stale client copies.",
        "Detect drift when client skill or rule files diverge from SSOT.",
        "",
        "## How to use skills",
        "Read the skill SKILL.md entry file and referenced assets on demand.",
        "Follow documented constraints without copying boilerplate into code.",
        "Keep skill descriptions concise for rapid discovery and indexing.",
        "Verify skill distribution sync using dry-run previews first.",
        "",
        "# Apps (Connectors)",
        "Connectors bridge local control-plane state with external client surfaces.",
        "Register local MCP servers safely using pre-edit backups.",
        "Support clean rollback of connector entries to exact prior bytes.",
        "Keep cloud relay communication strictly token-authenticated.",
        "",
        "# Plugins",
        "Respect existing [plugins.*] tables inside client TOML configs.",
        "Never strip enabled flags or comments from unrelated plugin blocks.",
        "",
        "## How to use plugins",
        "Leave plugin configuration intact when registering MCP servers.",
        "Verify TOML round-trip syntax after any configuration mutation.",
        "Report malformed config files cleanly without overwriting them.",
        "Preserve user-defined marketplace and plugin trust settings.",
        "Keep synthetic fixture plugin entries clearly marked for tests.",
        "Ensure plugin table ordering stays deterministic across runs.",
        "Validate plugin coexistence across Codex and Cindy configurations.",
        "End of synthetic XDT-managed CindyGlobal prompt fixture.",
    ]
    all_lines = user_lines + blank_line + xdt_sections
    assert len(all_lines) == 180, f"Expected 180 lines, got {len(all_lines)}"
    return "\n".join(all_lines) + "\n"


def _write_conversation_summaries_db(db_path: Path) -> None:
    db_path.parent.mkdir(parents=True, exist_ok=True)
    for suffix in ("", "-wal", "-shm", "-journal"):
        candidate = Path(str(db_path) + suffix)
        if candidate.exists():
            candidate.unlink()

    conn = sqlite3.connect(str(db_path))
    try:
        conn.execute("PRAGMA page_size = 4096;")
        conn.execute("PRAGMA journal_mode = DELETE;")
        conn.execute("PRAGMA user_version = 3;")

        conn.executescript(
            """
            CREATE TABLE `conversation_summaries` (
              `conversation_id` text,
              `title` text NOT NULL DEFAULT "",
              `preview` text NOT NULL DEFAULT "",
              `step_count` integer NOT NULL DEFAULT 0,
              `last_modified_time` datetime NOT NULL,
              `workspace_uris` text NOT NULL,
              `status` text NOT NULL DEFAULT "",
              `source` text NOT NULL DEFAULT "",
              `project_id` text NOT NULL DEFAULT "",
              `agent_name` text NOT NULL DEFAULT "",
              `parent_conversation_id` text NOT NULL DEFAULT "",
              `nesting_depth` integer NOT NULL DEFAULT 0,
              `battle_id` text NOT NULL DEFAULT "",
              `winning_conversation_id` text NOT NULL DEFAULT "",
              `not_fully_idle` numeric NOT NULL DEFAULT false,
              `killed` numeric NOT NULL DEFAULT false,
              `last_user_input_time` datetime NOT NULL,
              `last_user_input_step_index` integer NOT NULL DEFAULT -1,
              `app_data_dir` text NOT NULL DEFAULT "",
              `raw_summary` blob,
              group_id TEXT NOT NULL DEFAULT '',
              PRIMARY KEY (`conversation_id`)
            );
            CREATE INDEX `idx_conversation_summaries_last_modified_time`
              ON `conversation_summaries`(`last_modified_time`);
            CREATE INDEX `idx_conversation_summaries_last_user_input_time`
              ON `conversation_summaries`(`last_user_input_time`);

            CREATE VIRTUAL TABLE conversations_fts USING fts5(
              conversation_id UNINDEXED,
              chunk_index UNINDEXED,
              chunk_first_step UNINDEXED,
              chunk_last_step UNINDEXED,
              last_modified_time UNINDEXED,
              step_count UNINDEXED,
              last_step_created_at UNINDEXED,
              archived UNINDEXED,
              user_step_byte_offsets UNINDEXED,
              agent_step_byte_offsets UNINDEXED,
              title,
              workspace,
              project,
              user_body,
              agent_body,
              tokenize = 'unicode61 remove_diacritics 2',
              prefix = '1 2 3'
            );

            CREATE TABLE conversation_parents (
              conversation_id TEXT PRIMARY KEY,
              parent_id TEXT NOT NULL
            ) WITHOUT ROWID;

            CREATE TABLE search_schema_version (
              version INTEGER PRIMARY KEY
            );
            """
        )

        conn.execute("INSERT INTO search_schema_version (version) VALUES (?)", (3,))

        summaries = [
            (
                "11111111-1111-1111-1111-111111111111",
                "Synthetic Antigravity Planning Session",
                "Initialized sample_project handoff pipeline and synthetic_ag_token.",
                6,
                FIXED_SQLITE_DT_1,
                '["file:///d%3A/synthetic/sample_project"]',
                "CASCADE_RUN_STATUS_IDLE",
                "",
                "proj-synthetic-001",
                "planner",
                "",
                0,
                "",
                "",
                0,
                0,
                FIXED_SQLITE_DT_1,
                2,
                "antigravity",
                b'{"synthetic":true}',
                "group-synthetic-1",
            ),
            (
                "22222222-2222-2222-2222-222222222222",
                "Synthetic Antigravity Followup Worker",
                "Verified cross-client handoff capsule for sample_project.",
                4,
                FIXED_SQLITE_DT_2,
                '["file:///d%3A/synthetic/sample_project"]',
                "CASCADE_RUN_STATUS_IDLE",
                "",
                "proj-synthetic-001",
                "worker",
                "11111111-1111-1111-1111-111111111111",
                1,
                "",
                "",
                0,
                0,
                FIXED_SQLITE_DT_2,
                1,
                "antigravity",
                b'{"synthetic":true,"child":true}',
                "group-synthetic-1",
            ),
        ]
        conn.executemany(
            """
            INSERT INTO conversation_summaries (
              conversation_id, title, preview, step_count, last_modified_time,
              workspace_uris, status, source, project_id, agent_name,
              parent_conversation_id, nesting_depth, battle_id,
              winning_conversation_id, not_fully_idle, killed,
              last_user_input_time, last_user_input_step_index,
              app_data_dir, raw_summary, group_id
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            """,
            summaries,
        )

        conn.execute(
            "INSERT INTO conversation_parents (conversation_id, parent_id) VALUES (?, ?)",
            (
                "22222222-2222-2222-2222-222222222222",
                "11111111-1111-1111-1111-111111111111",
            ),
        )

        fts_rows = [
            (
                "11111111-1111-1111-1111-111111111111",
                -1,
                0,
                5,
                FIXED_EPOCH_NS_1,
                6,
                FIXED_EPOCH_NS_1,
                0,
                "",
                "",
                "Synthetic Antigravity Planning Session",
                "file:///d%3A/synthetic/sample_project",
                "sample_project",
                "Verify synthetic_ag_token and handoff workflow for sample_project.",
                "Completed synthetic_ag_token planning and prepared handoff summary.",
            ),
            (
                "22222222-2222-2222-2222-222222222222",
                -1,
                0,
                3,
                FIXED_EPOCH_NS_2,
                4,
                FIXED_EPOCH_NS_2,
                0,
                "",
                "",
                "Synthetic Antigravity Followup Worker",
                "file:///d%3A/synthetic/sample_project",
                "sample_project",
                "Check handoff token and sample_project status.",
                "Confirmed handoff capsule readiness with synthetic_ag_token.",
            ),
        ]
        conn.executemany(
            """
            INSERT INTO conversations_fts (
              conversation_id, chunk_index, chunk_first_step, chunk_last_step,
              last_modified_time, step_count, last_step_created_at, archived,
              user_step_byte_offsets, agent_step_byte_offsets,
              title, workspace, project, user_body, agent_body
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            """,
            fts_rows,
        )

        conn.commit()
    finally:
        conn.close()

    for suffix in ("-wal", "-shm", "-journal"):
        sidecar = Path(str(db_path) + suffix)
        if sidecar.exists():
            sidecar.unlink()


def _rollout_records(session_uuid: str, timestamp_prefix: str, search_token: str, originator: str) -> list[dict[str, Any]]:
    return [
        {
            "ordinal": 0,
            "payload": {
                "base_instructions": "Synthetic base instructions.",
                "cli_version": "0.0.0-synthetic",
                "context_window": 128000,
                "cwd": "D:\\synthetic\\sample_project",
                "id": session_uuid,
                "model_provider": "synthetic-local",
                "originator": originator,
                "runtime_workspace_roots": ["D:\\synthetic\\sample_project"],
                "session_id": session_uuid,
                "source": "desktop",
                "timestamp": timestamp_prefix,
            },
            "timestamp": timestamp_prefix,
            "type": "session_meta",
        },
        {
            "ordinal": 1,
            "payload": {
                "collaboration_mode_kind": "default",
                "model_context_window": 128000,
                "root_turn_id": "turn-001",
                "started_at": timestamp_prefix,
                "turn_id": "turn-001",
                "type": "task_started",
            },
            "timestamp": timestamp_prefix,
            "type": "event_msg",
        },
        {
            "ordinal": 2,
            "payload": {
                "content": [
                    {
                        "text": f"Inspect sample_project and verify {search_token} handoff.",
                        "type": "input_text",
                    }
                ],
                "id": "msg-user-001",
                "role": "user",
                "type": "message",
            },
            "timestamp": timestamp_prefix,
            "type": "response_item",
        },
        {
            "ordinal": 3,
            "payload": {
                "content": [
                    {
                        "text": f"Verified {search_token} inside synthetic rollout session.",
                        "type": "output_text",
                    }
                ],
                "id": "msg-assistant-001",
                "role": "assistant",
                "status": "completed",
                "type": "message",
            },
            "timestamp": timestamp_prefix,
            "type": "response_item",
        },
        {
            "ordinal": 4,
            "payload": {
                "completed_at": timestamp_prefix,
                "duration_ms": 250,
                "last_agent_message": f"Completed {search_token} verification.",
                "root_turn_id": "turn-001",
                "started_at": timestamp_prefix,
                "time_to_first_token_ms": 40,
                "turn_id": "turn-001",
                "type": "task_complete",
            },
            "timestamp": timestamp_prefix,
            "type": "event_msg",
        },
    ]


def _build_fixture_blobs() -> dict[str, bytes]:
    codex_toml = (
        "# Codex synthetic config (preserving comments and model_providers)\n"
        'model = "gpt-synthetic"\n'
        'model_catalog_json = "synthetic-catalog.json"\n'
        'model_reasoning_effort = "medium"\n'
        'service_tier = "standard"\n'
        'model_provider = "synthetic-local"\n'
        'notify = ["synthetic-notify"]\n'
        "\n"
        "[model_providers.synthetic-local]\n"
        'name = "Synthetic Local Provider"\n'
        'base_url = "http://127.0.0.1:19999/v1"\n'
        'wire_api = "responses"\n'
        'experimental_bearer_token = "DUMMY_TOKEN_DO_NOT_USE"\n'
        "requires_openai_auth = false\n"
        "\n"
        '[plugins."synthetic@local"]\n'
        "enabled = true\n"
        "\n"
        "[projects.'D:\\synthetic\\sample_project']\n"
        'trust_level = "trusted"\n'
        "\n"
        "[mcp_servers.sample-codex-mcp]\n"
        'command = "sample-mcp-bin"\n'
        'args = ["--stdio"]\n'
        'env_vars = ["SAMPLE_FLAG"]\n'
        "startup_timeout_sec = 10\n"
        "\n"
        "[mcp_servers.sample-codex-mcp.env]\n"
        'SAMPLE_MODE = "synthetic"\n'
    )
    tomllib.loads(codex_toml)

    cindy_toml = (
        "# Cindy synthetic codex-home config\n"
        '[plugins."synthetic@cindy"]\n'
        "enabled = true\n"
        "\n"
        "[projects.'D:\\synthetic\\sample_project']\n"
        'trust_level = "trusted"\n'
        "\n"
        "[mcp_servers.sample-http]\n"
        'url = "http://127.0.0.1:19999/mcp"\n'
    )
    tomllib.loads(cindy_toml)

    cindy_global_toml = (
        "# CindyGlobal synthetic codex-home config\n"
        '[plugins."synthetic@cindy-global"]\n'
        "enabled = true\n"
    )
    tomllib.loads(cindy_global_toml)

    codex_rollout_jsonl = _jsonl_bytes(
        _rollout_records(
            session_uuid="00000000-0000-0000-0000-000000000001",
            timestamp_prefix=FIXED_TS_US,
            search_token="codex_zst_search_token",
            originator="Codex Desktop",
        )
    )
    codex_rollout_zst = _compress_zstd(codex_rollout_jsonl)

    cindy_rollout_jsonl = _jsonl_bytes(
        _rollout_records(
            session_uuid="00000000-0000-0000-0000-000000000002",
            timestamp_prefix="2026-11-25T10:05:00.000000Z",
            search_token="cindy_jsonl_search_token",
            originator="Cindy Desktop",
        )
    )

    claude_session_jsonl = _jsonl_bytes(
        [
            {
                "content": "Start synthetic Claude session",
                "operation": "enqueue",
                "sessionId": "00000000-0000-0000-0000-000000000003",
                "timestamp": FIXED_TS,
                "type": "queue-operation",
            },
            {
                "gitBranch": "main",
                "isSidechain": False,
                "message": {
                    "content": "Review sample_project and locate claude_session_search_token.",
                    "role": "user",
                },
                "parentUuid": None,
                "permissionMode": "default",
                "promptId": "prompt-001",
                "sessionId": "00000000-0000-0000-0000-000000000003",
                "timestamp": FIXED_TS,
                "type": "user",
                "uuid": "33333333-3333-3333-3333-333333333001",
                "version": "1.0.0-synthetic",
                "cwd": "D:\\synthetic\\sample_project",
            },
            {
                "gitBranch": "main",
                "isSidechain": False,
                "message": {
                    "content": [
                        {
                            "text": "Located claude_session_search_token in synthetic project.",
                            "type": "text",
                        }
                    ],
                    "id": "msg_synthetic_001",
                    "model": "synthetic-model",
                    "role": "assistant",
                    "stop_reason": "end_turn",
                    "type": "message",
                },
                "parentUuid": "33333333-3333-3333-3333-333333333001",
                "sessionId": "00000000-0000-0000-0000-000000000003",
                "timestamp": FIXED_TS,
                "type": "assistant",
                "uuid": "33333333-3333-3333-3333-333333333002",
                "version": "1.0.0-synthetic",
                "cwd": "D:\\synthetic\\sample_project",
            },
            {
                "customTitle": "Synthetic Claude Session",
                "sessionId": "00000000-0000-0000-0000-000000000003",
                "type": "custom-title",
            },
            {
                "lastPrompt": "Review sample_project and locate claude_session_search_token.",
                "leafUuid": "33333333-3333-3333-3333-333333333002",
                "sessionId": "00000000-0000-0000-0000-000000000003",
                "type": "last-prompt",
            },
        ]
    )

    files: dict[str, bytes] = {
        # Antigravity
        "antigravity/config/mcp_config.json": _json_pretty(
            {
                "mcpServers": {
                    "sample-stdio": {
                        "args": ["--mode", "stdio"],
                        "command": "sample-mcp-bin",
                        "env": {"SAMPLE_ENV": "ok"},
                    }
                }
            }
        ),
        "antigravity/config/mcp_config_empty.json": b"",
        "antigravity/config/skills/sample-ag-skill/SKILL.md": _text_bytes(
            "---\n"
            "name: sample-ag-skill\n"
            "description: Synthetic Antigravity sample skill for E2E import.\n"
            "---\n\n"
            "# Sample Antigravity Skill\n\n"
            "Use this synthetic skill fixture for read-only discovery and SSOT import verification.\n"
        ),
        "antigravity/antigravity/brain/11111111-1111-1111-1111-111111111111/.metadata.json": _json_pretty(
            {
                "requestFeedback": False,
                "summary": "Synthetic planning artifact metadata for E2E tests.",
                "updatedAt": FIXED_TS_NS_STR,
                "userFacing": True,
            }
        ),
        "antigravity/antigravity/brain/11111111-1111-1111-1111-111111111111/task.md": _text_bytes(
            "# Synthetic Brain Task\n\n"
            "- [x] Initialize synthetic fixture\n"
            "- [ ] Verify handoff token ag_brain_marker\n"
        ),
        "antigravity/antigravity/brain/11111111-1111-1111-1111-111111111111/implementation_plan.md": _text_bytes(
            "# Implementation Plan\n\n"
            "Synthetic architecture note referencing `sample_project` and `ag_plan_keyword`.\n"
        ),
        "antigravity/antigravity/brain/11111111-1111-1111-1111-111111111111/walkthrough.md": _text_bytes(
            "# Walkthrough\n\n"
            "Synthetic verification walkthrough referencing `ag_walkthrough_keyword`.\n"
        ),
        # Codex
        "codex/AGENTS.md": _text_bytes(
            "# Synthetic Codex User Rules\n"
            "- Keep generated Rust and TypeScript code deterministic.\n"
            "- Never touch external proxy or CPA settings.\n"
            "- Preserve hand-written rules outside managed blocks.\n"
            "- Record concise handoff summaries after completing tasks.\n"
        ),
        "codex/config.toml": _text_bytes(codex_toml),
        "codex/session_index.jsonl": _jsonl_bytes(
            [
                {
                    "id": "00000000-0000-0000-0000-000000000001",
                    "thread_name": "Synthetic Codex Session",
                    "updated_at": FIXED_TS_US,
                }
            ]
        ),
        "codex/skills/.system/.codex-system-skills.marker": _text_bytes("0000000000000001\n"),
        "codex/sessions/2026/11/25/rollout-2026-11-25T10-00-00-00000000-0000-0000-0000-000000000001.jsonl.zst": codex_rollout_zst,
        # Cindy
        "cindy/codex-home/AGENTS.md": _text_bytes(
            "# Synthetic Cindy User Rules\n"
            "- Keep Cindy hand-written rules above any managed block.\n"
            "- Never delete AGENTS.md.xdt-managed.\n"
            "- Preserve existing HTTP MCP server entries.\n"
        ),
        "cindy/codex-home/AGENTS.md.xdt-managed": b"",
        "cindy/codex-home/config.toml": _text_bytes(cindy_toml),
        "cindy/codex-home/skills/cindy-sample/SKILL.md": _text_bytes(
            "---\n"
            "name: cindy-sample\n"
            "description: Synthetic Cindy skill fixture.\n"
            "---\n\n"
            "# Cindy Sample Skill\n\n"
            "Synthetic skill inside `cindy/codex-home/skills/`.\n"
        ),
        "cindy/codex-home/sessions/2026/11/25/rollout-2026-11-25T10-05-00-00000000-0000-0000-0000-000000000002.jsonl": cindy_rollout_jsonl,
        # CindyGlobal (nested under cindy/ per SCOPE.md)
        "cindy/cindy-global/codex-home/AGENTS.md": _text_bytes(_build_cindy_global_agents_md()),
        "cindy/cindy-global/codex-home/AGENTS.md.xdt-managed": b"",
        "cindy/cindy-global/codex-home/config.toml": _text_bytes(cindy_global_toml),
        # Claude
        "claude/.claude.json": _json_pretty(
            {
                "mcpServers": {
                    "sample-http": {
                        "url": "http://127.0.0.1:19999/mcp",
                    }
                },
                "projects": {
                    "D:\\synthetic\\sample_project": {
                        "allowedTools": [],
                        "disabledMcpjsonServers": [],
                        "enabledMcpjsonServers": [],
                        "hasClaudeMdExternalIncludesApproved": False,
                        "hasClaudeMdExternalIncludesWarningShown": False,
                        "hasTrustDialogAccepted": True,
                        "mcpContextUris": [],
                    }
                },
            }
        ),
        "claude/settings.json": _json_pretty(
            {
                "env": {
                    "ANTHROPIC_AUTH_TOKEN": "DUMMY_TOKEN_DO_NOT_USE",
                    "ANTHROPIC_BASE_URL": "http://127.0.0.1:19999",
                }
            }
        ),
        "claude/projects/D--synthetic-proj/session-001.jsonl": claude_session_jsonl,
        "claude/skills/nested-pack/skills/skill-a/SKILL.md": _text_bytes(
            "---\n"
            "name: skill-a\n"
            "description: First nested skill in multi-skill pack.\n"
            "---\n\n"
            "# Skill A\n\n"
            "First nested skill fixture.\n"
        ),
        "claude/skills/nested-pack/skills/skill-b/SKILL.md": _text_bytes(
            "---\n"
            "name: skill-b\n"
            "description: Second nested skill in multi-skill pack.\n"
            "---\n\n"
            "# Skill B\n\n"
            "Second nested skill fixture.\n"
        ),
        "claude/skills/shared-skill-alpha/SKILL.md": _text_bytes(
            "---\n"
            "name: shared-skill-alpha\n"
            "description: Non-junction duplicate skill in Claude skills for name-dedup tests.\n"
            "---\n\n"
            "# Shared Skill Alpha (Claude Copy)\n\n"
            "Duplicate-name non-junction skill fixture under `claude/skills/` for collision/dedup testing against `agents_hub/skills/shared-skill-alpha`.\n"
        ),
        # Agents Hub / Hermes / T3 / Sample Project
        "agents_hub/skills/shared-skill-alpha/SKILL.md": _text_bytes(
            "---\n"
            "name: shared-skill-alpha\n"
            "description: Canonical shared skill for junction dedup tests.\n"
            "---\n\n"
            "# Shared Skill Alpha\n\n"
            "Canonical shared skill fixture used as NTFS junction target in temp sandboxes.\n"
        ),
        "hermes/skills/.gitkeep": b"",
        "t3/export_target/.gitkeep": b"",
        "sample_project/README.md": _text_bytes(
            "# Synthetic Sample Project\n\n"
            "Isolated template repository for work-platform E2E tests.\n"
        ),
        "sample_project/GEMINI.md": _text_bytes(
            "# Project GEMINI Rules\n"
            "Keep hand-written lines intact.\n"
        ),
        "sample_project/AGENTS.md": _text_bytes(
            "# Project AGENTS Rules\n"
            "Keep hand-written lines intact.\n"
        ),
        "sample_project/src/main.rs": _text_bytes(
            'fn main() {\n    println!("synthetic sample project");\n}\n'
        ),
    }
    return files


def _collect_manifest_entries(out_dir: Path) -> dict[str, dict[str, Any]]:
    entries: dict[str, dict[str, Any]] = {}
    for root, dirs, filenames in os.walk(out_dir):
        dirs[:] = sorted(d for d in dirs if d != "__pycache__")
        for fname in sorted(filenames):
            if fname in EXCLUDED_MANIFEST_NAMES or fname.endswith(".pyc"):
                continue
            fpath = Path(root) / fname
            rel_posix = fpath.relative_to(out_dir).as_posix()
            data = fpath.read_bytes()
            entries[rel_posix] = {
                "sha256": hashlib.sha256(data).hexdigest(),
                "size": len(data),
            }
    return dict(sorted(entries.items(), key=lambda kv: kv[0]))


def write_fixtures(out_dir: Path) -> Path:
    out_dir.mkdir(parents=True, exist_ok=True)
    blobs = _build_fixture_blobs()
    for rel_posix, payload in sorted(blobs.items()):
        target = out_dir / rel_posix
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(payload)

    db_path = out_dir / "antigravity" / "antigravity" / "conversation_summaries.db"
    _write_conversation_summaries_db(db_path)

    manifest = {
        "schema_version": 1,
        "files": _collect_manifest_entries(out_dir),
    }
    manifest_path = out_dir / "manifest.sha256.json"
    manifest_path.write_bytes(_json_pretty(manifest))
    return manifest_path


def check_fixtures(out_dir: Path) -> list[str]:
    errors: list[str] = []
    manifest_path = out_dir / "manifest.sha256.json"
    if not manifest_path.is_file():
        return [f"Missing manifest: {manifest_path}"]

    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except Exception as exc:
        return [f"Invalid JSON in {manifest_path}: {exc}"]

    if manifest.get("schema_version") != 1 or not isinstance(manifest.get("files"), dict):
        return [f"Invalid manifest schema in {manifest_path}"]

    expected_files: dict[str, dict[str, Any]] = manifest["files"]
    actual_files = _collect_manifest_entries(out_dir)

    missing = sorted(set(expected_files.keys()) - set(actual_files.keys()))
    extra = sorted(set(actual_files.keys()) - set(expected_files.keys()))
    if missing:
        errors.append(f"Missing fixture files: {missing}")
    if extra:
        errors.append(f"Unexpected extra fixture files: {extra}")

    for rel_posix, exp_meta in sorted(expected_files.items()):
        if rel_posix not in actual_files:
            continue
        act_meta = actual_files[rel_posix]
        if act_meta["sha256"] != exp_meta.get("sha256"):
            errors.append(
                f"SHA-256 mismatch for {rel_posix}: expected {exp_meta.get('sha256')}, got {act_meta['sha256']}"
            )
        if act_meta["size"] != exp_meta.get("size"):
            errors.append(
                f"Size mismatch for {rel_posix}: expected {exp_meta.get('size')}, got {act_meta['size']}"
            )

    # Zero-byte checks
    for zero_rel in (
        "antigravity/config/mcp_config_empty.json",
        "cindy/codex-home/AGENTS.md.xdt-managed",
        "cindy/cindy-global/codex-home/AGENTS.md.xdt-managed",
    ):
        zp = out_dir / zero_rel
        if not zp.is_file() or zp.stat().st_size != 0:
            errors.append(f"Expected 0-byte sentinel file at {zero_rel}")

    # CindyGlobal 180-line check
    cg_agents = out_dir / "cindy" / "cindy-global" / "codex-home" / "AGENTS.md"
    if cg_agents.is_file():
        lines = cg_agents.read_text(encoding="utf-8").splitlines()
        if len(lines) != 180:
            errors.append(f"Expected 180 lines in CindyGlobal AGENTS.md, got {len(lines)}")
    else:
        errors.append(f"Missing {cg_agents}")

    # SQLite ?mode=ro + FTS5 check
    db_path = out_dir / "antigravity" / "antigravity" / "conversation_summaries.db"
    if db_path.is_file():
        try:
            conn = sqlite3.connect(f"file:{db_path.as_posix()}?mode=ro", uri=True)
            try:
                ver = conn.execute("PRAGMA user_version").fetchone()[0]
                if ver != 3:
                    errors.append(f"Expected SQLite user_version=3, got {ver}")
                cnt = conn.execute("SELECT count(*) FROM conversation_summaries").fetchone()[0]
                if cnt != 2:
                    errors.append(f"Expected 2 conversation_summaries rows, got {cnt}")
                fts_hits = conn.execute(
                    "SELECT count(*) FROM conversations_fts WHERE conversations_fts MATCH 'synthetic_ag_token'"
                ).fetchone()[0]
                if fts_hits < 1:
                    errors.append("FTS5 query for 'synthetic_ag_token' returned 0 hits")
            finally:
                conn.close()
        except Exception as exc:
            errors.append(f"SQLite ?mode=ro verification failed: {exc}")
    else:
        errors.append(f"Missing SQLite fixture: {db_path}")

    # Zstd .jsonl.zst check
    zst_path = (
        out_dir
        / "codex"
        / "sessions"
        / "2026"
        / "11"
        / "25"
        / "rollout-2026-11-25T10-00-00-00000000-0000-0000-0000-000000000001.jsonl.zst"
    )
    if zst_path.is_file():
        raw_zst = zst_path.read_bytes()
        if not raw_zst.startswith(b"\x28\xb5\x2f\xfd"):
            errors.append(f"Invalid zstd magic bytes in {zst_path}")
        else:
            try:
                decompressed = _decompress_zstd(raw_zst).decode("utf-8")
                lines = [ln for ln in decompressed.splitlines() if ln.strip()]
                if len(lines) != 5:
                    errors.append(f"Expected 5 lines in decompressed .jsonl.zst, got {len(lines)}")
                for idx, ln in enumerate(lines):
                    obj = json.loads(ln)
                    for req_key in ("timestamp", "type", "payload"):
                        if req_key not in obj:
                            errors.append(f"Missing key '{req_key}' in .jsonl.zst line {idx}")
            except Exception as exc:
                errors.append(f"Failed to decompress/parse .jsonl.zst: {exc}")
    else:
        errors.append(f"Missing zstd fixture: {zst_path}")

    return errors


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Generate or verify synthetic E2E fixtures.")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--write", action="store_true", help="Write deterministic fixtures and manifest (default).")
    mode.add_argument("--check", action="store_true", help="Verify existing fixtures against manifest without writing.")
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=Path(__file__).resolve().parent,
        help="Target fixtures directory (default: directory of generate_fixtures.py).",
    )
    args = parser.parse_args(argv)
    out_dir = args.out_dir.resolve()

    if args.check:
        errors = check_fixtures(out_dir)
        if errors:
            for err in errors:
                print(f"[FAIL] {err}", file=sys.stderr)
            return 1
        print(f"[OK] Fixtures verified in {out_dir}")
        return 0

    manifest_path = write_fixtures(out_dir)
    errors = check_fixtures(out_dir)
    if errors:
        for err in errors:
            print(f"[FAIL] {err}", file=sys.stderr)
        return 1
    manifest_data = json.loads(manifest_path.read_text(encoding="utf-8"))
    print(f"[OK] Generated {len(manifest_data['files'])} deterministic fixtures -> {manifest_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
