"""W04 (F7, F8): Safe multi-client workflow sync & MCP workflow tools (stdio, HTTP, offline)."""

from __future__ import annotations

import json
import tomllib
from pathlib import Path
from typing import TYPE_CHECKING, Any

from lib.clients import HttpClient
from lib.config import TestCase
from lib.sandbox import ManagedProcess

from .common import (
    assert_ok,
    bind_workflow_projects,
    client_env,
    create_project,
    create_workflow,
    ensure_sandbox_hub,
    register_custom_client,
    sha256_file,
    split_managed_blocks,
    strip_managed_blocks,
    sync_workflow,
    unwrap_list,
    unwrap_obj,
)

if TYPE_CHECKING:
    from lib.sandbox import TestContext


def _require_hub_bin(ctx: TestContext, test_id: str) -> Path:
    if not ctx.config.hub_bin or not ctx.config.hub_bin.is_file():
        raise AssertionError(
            f"{test_id} requires a local wp-hub binary (--hub-bin / WP_E2E_HUB_BIN)"
        )
    return ctx.config.hub_bin


# ---------------------------------------------------------------------------
# Tier 1 — Happy Path (5 tests)
# ---------------------------------------------------------------------------


def t1_w04_01(ctx: TestContext) -> None:
    """[W04] Sync workflow rules, Option B /workflow + /wf-* slash skills/commands & MCP preserving user config, plus clean rollback."""
    ws = ctx.clone_workspace(init_git=False)
    ag_rule = ws.antigravity_dir / "GEMINI.md"
    codex_rule = ws.codex_dir / "AGENTS.md"
    codex_toml = ws.codex_dir / "config.toml"
    claude_rule = ws.claude_dir / "CLAUDE.md"
    ag_mcp = ws.antigravity_dir / "config" / "mcp_config.json"

    # Pre-seed non-workflow user skills/commands that MUST NEVER be modified or deleted by sync or rollback
    user_skill_files = [
        (
            ws.antigravity_dir / "config" / "skills" / "user-ag-keep" / "SKILL.md",
            "---\nname: user-ag-keep\ndescription: user skill\n---\nKeep AG user skill.\n",
        ),
        (
            ws.codex_dir / "skills" / "user-codex-keep" / "SKILL.md",
            "---\nname: user-codex-keep\ndescription: user skill\n---\nKeep Codex user skill.\n",
        ),
        (
            ws.claude_dir / "commands" / "user-claude-keep.md",
            "---\ndescription: user command\n---\nKeep Claude user command.\n",
        ),
        (
            ws.cindy_dir / "skills" / "user-cindy-keep" / "SKILL.md",
            "---\nname: user-cindy-keep\ndescription: user skill\n---\nKeep Cindy user skill.\n",
        ),
        (
            ws.t3_dir / "skills" / "user-t3-keep" / "SKILL.md",
            "---\nname: user-t3-keep\ndescription: user skill\n---\nKeep T3 user skill.\n",
        ),
    ]
    for path, content in user_skill_files:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")

    ag_user_before = strip_managed_blocks(ag_rule.read_text(encoding="utf-8")) if ag_rule.is_file() else ""
    codex_user_before = strip_managed_blocks(codex_rule.read_text(encoding="utf-8")) if codex_rule.is_file() else ""
    claude_user_before = strip_managed_blocks(claude_rule.read_text(encoding="utf-8")) if claude_rule.is_file() else ""
    codex_toml_before = codex_toml.read_text(encoding="utf-8")

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    wf = create_workflow(
        hub,
        "Multi-Client Sync Flow",
        execution_rules="SYNC_MARKER_W04_01: Always verify tests in isolated worktree.",
    )
    cmd_slug = str(wf.get("command_slug", ""))
    assert cmd_slug.startswith("wf-") and len(cmd_slug) > 3, f"Missing/invalid command_slug on workflow: {wf!r}"

    sync_res = sync_workflow(hub, wf["id"], ["antigravity", "codex", "claude", "cindy", "t3"])
    assert sync_res is not None
    backup_id = str(sync_res.get("backup_id", ""))
    assert backup_id, f"Expected non-empty backup_id in sync response: {sync_res!r}"

    # Verify slash_commands returned for every synced client
    expected_slash = {"/workflow", "/wf-默认模板", f"/{cmd_slug}"}
    client_results = sync_res.get("clients", [])
    assert len(client_results) >= 5, f"Expected >= 5 client sync results, got: {client_results!r}"
    for cr in client_results:
        returned_cmds = set(cr.get("slash_commands") or [])
        assert expected_slash <= returned_cmds, (
            f"Client {cr.get('client_id')} missing Option B slash_commands: expected {expected_slash}, got {returned_cmds}"
        )

    # Verify rules written cleanly in managed blocks while preserving user lines
    for label, path, user_before in (
        ("antigravity", ag_rule, ag_user_before),
        ("codex", codex_rule, codex_user_before),
        ("claude", claude_rule, claude_user_before),
    ):
        assert path.is_file(), f"Missing synced rule file for {label}: {path}"
        txt = path.read_text(encoding="utf-8")
        assert "SYNC_MARKER_W04_01" in txt, f"{label} missing synced workflow rule: {txt[:300]}"
        blocks = split_managed_blocks(txt)
        assert blocks, f"{label} missing WORK_PLATFORM:MANAGED block"
        assert strip_managed_blocks(txt).strip() == user_before.strip(), (
            f"{label} user lines altered outside managed block!"
        )

    # Verify Option B SKILL.md files (Antigravity, Codex, Cindy, T3) with line-1 YAML frontmatter
    expected_slugs = ("workflow", "wf-默认模板", cmd_slug)
    skill_roots = (
        ("antigravity", ws.antigravity_dir / "config" / "skills"),
        ("codex", ws.codex_dir / "skills"),
        ("cindy", ws.cindy_dir / "skills"),
        ("t3", ws.t3_dir / "skills"),
    )
    for label, root in skill_roots:
        for slug in expected_slugs:
            skill_file = root / slug / "SKILL.md"
            assert skill_file.is_file(), f"{label} missing Option B SKILL.md: {skill_file}"
            lines = skill_file.read_text(encoding="utf-8").splitlines()
            assert len(lines) >= 4 and lines[0] == "---", f"{label} {slug} missing YAML frontmatter start"
            assert lines[1] == f"name: {slug}", f"{label} {slug} bad frontmatter name: {lines[:4]}"
            assert lines[2].startswith("description: "), f"{label} {slug} missing description: {lines[:4]}"
            assert lines[3] == "---", f"{label} {slug} missing YAML frontmatter close: {lines[:4]}"

        unified_txt = (root / "workflow" / "SKILL.md").read_text(encoding="utf-8")
        assert "workflow_get_for_project" in unified_txt and f"/{cmd_slug}" in unified_txt
        single_txt = (root / cmd_slug / "SKILL.md").read_text(encoding="utf-8")
        assert wf["id"] in single_txt and "SYNC_MARKER_W04_01" in single_txt

    # Verify Claude Code Option B commands/*.md with YAML frontmatter and $ARGUMENTS
    claude_cmds_dir = ws.claude_dir / "commands"
    for slug in expected_slugs:
        cmd_file = claude_cmds_dir / f"{slug}.md"
        assert cmd_file.is_file(), f"Claude missing Option B command file: {cmd_file}"
        txt = cmd_file.read_text(encoding="utf-8")
        lines = txt.splitlines()
        assert len(lines) >= 3 and lines[0] == "---" and lines[1].startswith("description: ") and lines[2] == "---", (
            f"Claude command {slug} invalid YAML frontmatter: {lines[:4]}"
        )
        assert "$ARGUMENTS" in txt, f"Claude command {slug} missing $ARGUMENTS"
    assert "workflow_get_for_project" in (claude_cmds_dir / "workflow.md").read_text(encoding="utf-8")
    assert "SYNC_MARKER_W04_01" in (claude_cmds_dir / f"{cmd_slug}.md").read_text(encoding="utf-8")

    # Verify MCP registration in Antigravity JSON and Codex TOML preserved existing entries
    ag_mcp_data = json.loads(ag_mcp.read_text(encoding="utf-8"))
    assert "work-platform" in ag_mcp_data.get("mcpServers", {}), f"Missing work-platform MCP in {ag_mcp_data}"
    assert "sample-stdio" in ag_mcp_data.get("mcpServers", {}), "Existing sample-stdio MCP server lost"

    codex_toml_after = codex_toml.read_text(encoding="utf-8")
    parsed_toml = tomllib.loads(codex_toml_after)
    assert "work-platform" in parsed_toml.get("mcp_servers", {}), "Missing work-platform in codex config.toml"
    assert "model_providers" in parsed_toml, "Existing model_providers table lost in codex config.toml"
    for comment_line in [ln for ln in codex_toml_before.splitlines() if ln.lstrip().startswith("#")]:
        assert comment_line in codex_toml_after, f"Comment lost in codex config.toml: {comment_line!r}"

    # Verify T3 export artifact created inside sandboxed ws.t3_dir and synced_clients persisted
    t3_files = list(ws.t3_dir.rglob("*"))
    assert any(p.is_file() and "SYNC_MARKER_W04_01" in p.read_text(encoding="utf-8", errors="ignore") for p in t3_files), (
        f"T3 export missing synced rule inside {ws.t3_dir}"
    )
    wfs = unwrap_list(hub.get("/api/v1/workflows").json_data, "workflows")
    loaded = next(w for w in wfs if w["id"] == wf["id"])
    assert {"antigravity", "codex", "claude"}.issubset(set(loaded.get("synced_clients", [])))

    # Verify workflow_sync_rollback cleanly removes all generated /workflow & /wf-* files without touching user skills
    rb_resp = hub.post("/api/v1/workflows/sync/rollback", json_body={"backup_id": backup_id})
    assert_ok(rb_resp, (200,), "workflow_sync_rollback")
    for label, root in skill_roots:
        for slug in expected_slugs:
            assert not (root / slug / "SKILL.md").exists(), (
                f"Rollback did not remove {label} slash skill: {root / slug / 'SKILL.md'}"
            )
    for slug in expected_slugs:
        assert not (claude_cmds_dir / f"{slug}.md").exists(), (
            f"Rollback did not remove Claude command: {claude_cmds_dir / f'{slug}.md'}"
        )
    for path, content in user_skill_files:
        assert path.is_file() and path.read_text(encoding="utf-8") == content, (
            f"Non-workflow user skill/command altered by sync/rollback: {path}"
        )


def t1_w04_02(ctx: TestContext) -> None:
    """[W04] Sync workflow to registered custom clients (markdown_managed+json and dedicated_file+toml)."""
    ws = ctx.clone_workspace(init_git=False)

    c1_dir = ws.root / "custom_sync_md"
    c1_dir.mkdir(parents=True, exist_ok=True)
    c1_rules = c1_dir / "RULES.md"
    c1_rules.write_text("# User Header\nKeep me intact.\n\n# User Footer\nAlso keep me.\n", encoding="utf-8")
    c1_mcp = c1_dir / "mcp.json"
    c1_mcp.write_text(json.dumps({"mcpServers": {"existing-srv": {"command": "echo", "args": ["ok"]}}}, indent=2), encoding="utf-8")

    c2_dir = ws.root / "custom_sync_dedicated"
    c2_dir.mkdir(parents=True, exist_ok=True)
    c2_rules = c2_dir / "wp-workflow.md"
    c2_mcp = c2_dir / "config.toml"
    c2_mcp.write_text("# User TOML comment\n[mcp_servers.legacy]\ncommand = \"echo\"\n", encoding="utf-8")

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    c1 = register_custom_client(
        hub,
        "custom-md-client",
        name="Custom MD Client",
        rule_file_path=str(c1_rules),
        rule_format="markdown_managed",
        mcp_config_path=str(c1_mcp),
        mcp_config_format="json_mcp_servers",
    )
    c2 = register_custom_client(
        hub,
        "custom-ded-client",
        name="Custom Dedicated Client",
        rule_file_path=str(c2_rules),
        rule_format="dedicated_file",
        mcp_config_path=str(c2_mcp),
        mcp_config_format="toml_mcp_servers",
    )
    wf = create_workflow(hub, "Custom Client Delivery", execution_rules="CUSTOM_CLIENT_RULE_TOKEN_42")
    sync_workflow(hub, wf["id"], [c1["id"], c2["id"]])

    c1_text = c1_rules.read_text(encoding="utf-8")
    assert "Keep me intact." in c1_text and "Also keep me." in c1_text
    assert "CUSTOM_CLIENT_RULE_TOKEN_42" in c1_text
    assert split_managed_blocks(c1_text), "markdown_managed custom client missing MANAGED block"
    c1_mcp_json = json.loads(c1_mcp.read_text(encoding="utf-8"))
    assert "existing-srv" in c1_mcp_json["mcpServers"]
    assert "work-platform" in c1_mcp_json["mcpServers"]

    c2_text = c2_rules.read_text(encoding="utf-8")
    assert "CUSTOM_CLIENT_RULE_TOKEN_42" in c2_text
    c2_toml_text = c2_mcp.read_text(encoding="utf-8")
    assert "# User TOML comment" in c2_toml_text
    parsed_c2 = tomllib.loads(c2_toml_text)
    assert "legacy" in parsed_c2["mcp_servers"] and "work-platform" in parsed_c2["mcp_servers"]


def t1_w04_03(ctx: TestContext) -> None:
    """[W04] wp-mcp stdio exposes & executes workflow_list, workflow_get, workflow_get_for_project with zero stdout noise."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    proj = create_project(hub, "MCP Stdio WF Project", local_path=str(ws.project_dir))
    wf = create_workflow(hub, "MCP Stdio Flow", execution_rules="STDIO_RULE_MARKER_03")
    bind_workflow_projects(hub, wf["id"], [proj["id"]])

    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
        mcp.initialize()
        tool_names = {t.get("name") for t in mcp.list_tools()}
        expected = {
            "capture_idea",
            "get_project_context",
            "handoff_update",
            "search_memory",
            "workflow_list",
            "workflow_get",
            "workflow_get_for_project",
        }
        assert expected <= tool_names, f"Missing MCP workflow tools: {expected - tool_names}"

        listed = mcp.call_tool_json("workflow_list", {"project_id": proj["id"]})
        wfs = unwrap_list(listed, "workflows")
        assert any(w.get("id") == wf["id"] for w in wfs)

        got = mcp.call_tool_json("workflow_get", {"workflow_id": wf["id"]})
        got_wf = unwrap_obj(got, "workflow")
        assert got_wf.get("id") == wf["id"]
        assert "STDIO_RULE_MARKER_03" in str(got_wf.get("execution_rules", ""))

        for arg_key, arg_val in (("project_id", proj["id"]), ("project_path", str(ws.project_dir))):
            res = mcp.call_tool_json("workflow_get_for_project", {arg_key: arg_val})
            p_wfs = unwrap_list(res, "workflows")
            assert any(w.get("id") == wf["id"] for w in p_wfs), (
                f"workflow_get_for_project({arg_key}) missing bound workflow: {res!r}"
            )
        assert mcp.stdout_violations == [], f"Stdout violations: {mcp.stdout_violations}"


def t1_w04_04(ctx: TestContext) -> None:
    """[W04] Streamable HTTP /mcp executes workflow_list, workflow_get, workflow_get_for_project & extensible handoff_update."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)

    proj = create_project(hub, "HTTP MCP WF Project", local_path=str(ws.project_dir))
    wf = create_workflow(hub, "HTTP MCP Flow", execution_rules="HTTP_MCP_RULE_04")
    bind_workflow_projects(hub, wf["id"], [proj["id"]])

    mc = ctx.mcp_http_client()
    mc.initialize()
    names = {t.get("name") for t in mc.list_tools()}
    assert {"workflow_list", "workflow_get", "workflow_get_for_project"} <= names

    w_list = unwrap_list(mc.call_tool_json("workflow_list", {}), "workflows")
    assert any(w.get("id") == wf["id"] for w in w_list)

    w_get = unwrap_obj(mc.call_tool_json("workflow_get", {"workflow_id": wf["id"]}), "workflow")
    assert "HTTP_MCP_RULE_04" in w_get.get("execution_rules", "")

    w_proj = unwrap_list(
        mc.call_tool_json("workflow_get_for_project", {"project_id": proj["id"]}),
        "workflows",
    )
    assert any(w.get("id") == wf["id"] for w in w_proj)

    h_out = mc.call_tool_json(
        "handoff_update",
        {
            "project_slug_or_path": proj["slug"],
            "summary_lines": ["HTTP custom client L1", "HTTP custom client L2", "HTTP custom client L3"],
            "client_source": "custom_windsurf",
        },
    )
    assert h_out.get("handoff_id") or h_out.get("capsule") or h_out.get("updated_at")


def t1_w04_05(ctx: TestContext) -> None:
    """[W04] wp-mcp offline SQLite WAL fallback executes workflow_list, workflow_get, workflow_get_for_project."""
    hub_bin = _require_hub_bin(ctx, "T1-W04-05")
    ws = ctx.clone_workspace(init_git=False)

    proc = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=client_env(ws))
    ctx.register_cleanup(proc.stop)
    hub = HttpClient(proc.base_url, timeout=ctx.config.timeout_s)

    proj = create_project(hub, "Offline MCP WF Project", local_path=str(ws.project_dir))
    wf = create_workflow(hub, "Offline Fallback Flow", execution_rules="OFFLINE_WAL_RULE_05")
    bind_workflow_projects(hub, wf["id"], [proj["id"]])
    proc.stop()

    with ctx.mcp_stdio_client(data_dir=ws.data_dir, offline_hub=True) as mcp:
        mcp.initialize()
        wfs = unwrap_list(mcp.call_tool_json("workflow_list", {}), "workflows")
        assert any(w.get("id") == wf["id"] for w in wfs)

        got = unwrap_obj(mcp.call_tool_json("workflow_get", {"workflow_id": wf["id"]}), "workflow")
        assert "OFFLINE_WAL_RULE_05" in got.get("execution_rules", "")

        proj_wfs = unwrap_list(
            mcp.call_tool_json("workflow_get_for_project", {"project_path": str(ws.project_dir)}),
            "workflows",
        )
        assert any(w.get("id") == wf["id"] for w in proj_wfs)
        assert mcp.stdout_violations == []


# ---------------------------------------------------------------------------
# Tier 2 — Boundary, Error & Corner Cases (5 tests)
# ---------------------------------------------------------------------------


def t2_w04_01(ctx: TestContext) -> None:
    """[W04] Antigravity 24,000-byte ceiling enforced on workflow sync without corrupting GEMINI.md."""
    ws = ctx.clone_workspace(init_git=False)
    ag_rule = ws.antigravity_dir / "GEMINI.md"
    ag_rule.write_text("# User Preexisting AG Rule\nDo not corrupt.\n", encoding="utf-8")
    before_sha = sha256_file(ag_rule)

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    huge_rules = ("- Rule line exceeding Antigravity 24KB cap.\n" * 700)
    assert len(huge_rules.encode("utf-8")) > 24_000

    wf = create_workflow(hub, "Oversized AG Flow", execution_rules=huge_rules)
    resp = hub.post(f"/api/v1/workflows/{wf['id']}/sync", json_body={"client_ids": ["antigravity"]})
    assert resp.status in (200, 400, 409, 422), f"Unexpected status on >24KB sync: {resp.status}"
    if resp.status == 200:
        dumped = json.dumps(resp.json_data).lower()
        assert any(k in dumped for k in ("24000", "24,000", "limit", "exceed", "error", "ceiling")), (
            f"Expected 24KB ceiling rejection in sync response: {resp.json_data!r}"
        )
    assert sha256_file(ag_rule) == before_sha, "Antigravity GEMINI.md mutated despite 24KB cap violation!"


def t2_w04_02(ctx: TestContext) -> None:
    """[W04] Cindy AGENTS.md.xdt-managed (0B) & 180-line CindyGlobal AGENTS.md preserved outside fences."""
    ws = ctx.clone_workspace(init_git=False)
    xdt_marker = ws.cindy_dir / "AGENTS.md.xdt-managed"
    cindy_global_agents = ws.cindy_global_dir / "AGENTS.md"
    assert xdt_marker.is_file()
    cindy_marker_sha = sha256_file(xdt_marker)
    assert cindy_global_agents.is_file()
    outside_before = strip_managed_blocks(cindy_global_agents.read_text(encoding="utf-8"))

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    wf = create_workflow(hub, "Cindy Safe Sync", execution_rules="CINDY_SAFE_RULE_02")
    sync_workflow(hub, wf["id"], ["cindy"])

    assert xdt_marker.is_file() and sha256_file(xdt_marker) == cindy_marker_sha
    assert xdt_marker.stat().st_size == 0
    if cindy_global_agents.is_file():
        outside_after = strip_managed_blocks(cindy_global_agents.read_text(encoding="utf-8"))
        assert outside_after.strip() == outside_before.strip(), (
            "CindyGlobal AGENTS.md lines outside managed fences were modified!"
        )


def t2_w04_03(ctx: TestContext) -> None:
    """[W04] Custom client non-managed sections, comments & existing MCP servers preserved + backup IDs returned."""
    ws = ctx.clone_workspace(init_git=False)
    c_dir = ws.root / "custom_backup_check"
    c_dir.mkdir(parents=True, exist_ok=True)
    rule_file = c_dir / "RULES.md"
    rule_file.write_text("# Custom Top\nKeep top line.\n\n# Custom Bottom\nKeep bottom line.\n", encoding="utf-8")
    mcp_file = c_dir / "mcp.json"
    mcp_file.write_text(
        json.dumps({"mcpServers": {"keep-me": {"command": "node", "args": ["srv.js"]}}, "theme": "dark"}, indent=2),
        encoding="utf-8",
    )

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    c = register_custom_client(
        hub,
        "custom-backup-cli",
        name="Custom Backup CLI",
        rule_file_path=str(rule_file),
        rule_format="markdown_managed",
        mcp_config_path=str(mcp_file),
        mcp_config_format="json_mcp_servers",
    )
    wf = create_workflow(hub, "Backup Check Flow", execution_rules="BACKUP_RULE_03")
    res = sync_workflow(hub, wf["id"], [c["id"]])

    assert "Keep top line." in rule_file.read_text(encoding="utf-8")
    assert "Keep bottom line." in rule_file.read_text(encoding="utf-8")
    mcp_after = json.loads(mcp_file.read_text(encoding="utf-8"))
    assert mcp_after.get("theme") == "dark" and "keep-me" in mcp_after.get("mcpServers", {})
    assert "work-platform" in mcp_after.get("mcpServers", {})
    assert any(k in json.dumps(res).lower() for k in ("backup", "applied", "targets", "clients"))


def t2_w04_04(ctx: TestContext) -> None:
    """[W04] MCP workflow_get unknown ID & workflow_get_for_project unknown/unbound return clean results."""
    ws = ctx.clone_workspace(init_git=False)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    unbound = create_project(hub, "Unbound MCP Proj", local_path=str(ws.project_dir))

    with ctx.mcp_stdio_client(data_dir=ws.data_dir, hub_url=hub_url) as mcp:
        mcp.initialize()
        raw_missing = mcp.call_tool("workflow_get", {"workflow_id": "nonexistent-wf-999"})
        assert "error" in raw_missing or raw_missing.get("result", {}).get("isError") is True

        res_unbound = mcp.call_tool_json("workflow_get_for_project", {"project_id": unbound["id"]})
        assert unwrap_list(res_unbound, "workflows") == []

        raw_unknown_proj = mcp.call_tool("workflow_get_for_project", {"project_id": "no-such-proj-999"})
        if "error" not in raw_unknown_proj and raw_unknown_proj.get("result", {}).get("isError") is not True:
            # Either clean empty list or structured error is acceptable; must not crash
            txt = raw_unknown_proj["result"]["content"][0]["text"]
            assert unwrap_list(json.loads(txt), "workflows") == []
        assert mcp.stdout_violations == []


def t2_w04_05(ctx: TestContext) -> None:
    """[W04] Repeated workflow sync is idempotent and unclosed MANAGED:START aborts safely."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    wf = create_workflow(hub, "Idempotent & Guard Flow", execution_rules="IDEMPOTENT_RULE_05")
    cmd_slug = str(wf.get("command_slug", ""))
    assert cmd_slug.startswith("wf-")
    sync_workflow(hub, wf["id"], ["codex"])
    codex_agents = ws.codex_dir / "AGENTS.md"
    codex_unified_skill = ws.codex_dir / "skills" / "workflow" / "SKILL.md"
    codex_single_skill = ws.codex_dir / "skills" / cmd_slug / "SKILL.md"
    assert codex_unified_skill.is_file() and codex_single_skill.is_file()
    sha_first = sha256_file(codex_agents)
    sha_unified_first = sha256_file(codex_unified_skill)
    sha_single_first = sha256_file(codex_single_skill)

    res_second = sync_workflow(hub, wf["id"], ["codex"])
    assert sha256_file(codex_agents) == sha_first, "Repeated workflow sync was not idempotent on AGENTS.md!"
    assert sha256_file(codex_unified_skill) == sha_unified_first, "Repeated sync not idempotent on /workflow SKILL.md!"
    assert sha256_file(codex_single_skill) == sha_single_first, "Repeated sync not idempotent on /wf-* SKILL.md!"
    assert res_second.get("applied_files") == [], f"Expected zero applied files on idempotent re-sync: {res_second!r}"

    # Corrupt marker (unclosed START without END) on custom client
    c_dir = ws.root / "corrupt_marker_client"
    c_dir.mkdir(parents=True, exist_ok=True)
    corrupt_file = c_dir / "RULES.md"
    corrupt_file.write_text(
        '# Safe Header\n<!-- WORK_PLATFORM:MANAGED:START scope="workflow" version="1" -->\n# Unclosed\n',
        encoding="utf-8",
    )
    corrupt_sha = sha256_file(corrupt_file)
    c = register_custom_client(
        hub,
        "corrupt-marker-cli",
        name="Corrupt Marker CLI",
        rule_file_path=str(corrupt_file),
        rule_format="markdown_managed",
    )
    bad_sync = hub.post(f"/api/v1/workflows/{wf['id']}/sync", json_body={"client_ids": [c["id"]]})
    assert bad_sync.status in (200, 400, 409, 422)
    if bad_sync.status == 200:
        assert any(k in json.dumps(bad_sync.json_data).lower() for k in ("error", "corrupt", "unclosed", "marker"))
    assert sha256_file(corrupt_file) == corrupt_sha, "Unclosed marker target file was modified!"


def get_tier1_tests() -> list[TestCase]:
    return [
        TestCase("T1-W04-01", 1, "W04", "[W04] Sync workflow rules & MCP to sandboxed clients preserving user config", ["hub", "workspace"], t1_w04_01),
        TestCase("T1-W04-02", 1, "W04", "[W04] Sync workflow to registered custom clients (markdown+json & dedicated+toml)", ["hub", "workspace"], t1_w04_02),
        TestCase("T1-W04-03", 1, "W04", "[W04] wp-mcp stdio executes workflow_list, workflow_get, workflow_get_for_project", ["hub", "mcp", "workspace"], t1_w04_03),
        TestCase("T1-W04-04", 1, "W04", "[W04] Streamable HTTP /mcp executes workflow tools & extensible handoff_update", ["hub", "workspace"], t1_w04_04),
        TestCase("T1-W04-05", 1, "W04", "[W04] wp-mcp offline WAL fallback executes all 3 workflow query tools", ["hub", "mcp", "workspace"], t1_w04_05),
    ]


def get_tier2_tests() -> list[TestCase]:
    return [
        TestCase("T2-W04-01", 2, "W04", "[W04] Antigravity 24,000-byte ceiling enforced without corrupting GEMINI.md", ["hub", "workspace"], t2_w04_01),
        TestCase("T2-W04-02", 2, "W04", "[W04] Cindy AGENTS.md.xdt-managed & 180-line AGENTS.md preserved", ["hub", "workspace"], t2_w04_02),
        TestCase("T2-W04-03", 2, "W04", "[W04] Custom client non-managed sections & existing MCP preserved + backup IDs", ["hub", "workspace"], t2_w04_03),
        TestCase("T2-W04-04", 2, "W04", "[W04] MCP workflow_get unknown ID & unbound project handled cleanly", ["hub", "mcp", "workspace"], t2_w04_04),
        TestCase("T2-W04-05", 2, "W04", "[W04] Repeated workflow sync idempotent & unclosed MANAGED:START aborts safely", ["hub", "workspace"], t2_w04_05),
    ]
