"""W02 (F4, F5): Custom model IDs & custom client registry extensibility."""

from __future__ import annotations

import json
from pathlib import Path
from typing import TYPE_CHECKING, Any

from lib.audit_helpers import scan_text_decoupling, scan_text_secrets
from lib.clients import HttpClient
from lib.config import TestCase
from lib.sandbox import ManagedProcess

from .common import (
    assert_ok,
    client_env,
    create_workflow,
    ensure_sandbox_hub,
    register_custom_client,
    register_custom_model,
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


def _list_models(hub: HttpClient) -> list[dict[str, Any]]:
    resp = hub.get("/api/v1/registry/models")
    assert_ok(resp, (200,), "GET /api/v1/registry/models")
    return unwrap_list(resp.json_data, "models")


def _list_clients(hub: HttpClient) -> list[dict[str, Any]]:
    resp = hub.get("/api/v1/registry/clients")
    assert_ok(resp, (200,), "GET /api/v1/registry/clients")
    return unwrap_list(resp.json_data, "clients")


# ---------------------------------------------------------------------------
# Tier 1 — Happy Path (5 tests)
# ---------------------------------------------------------------------------


def t1_w02_01(ctx: TestContext) -> None:
    """[W02] Register, list, update & delete custom model IDs (global and client-scoped)."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    m_global = register_custom_model(
        hub,
        "gpt-99-preview",
        display_name="GPT-99 Preview",
        client_id=None,
        reasoning_effort="xhigh",
        params_json='{"max_tokens": 16384}',
    )
    m_scoped = register_custom_model(
        hub,
        "claude-next-opus",
        display_name="Claude Next Opus",
        client_id="claude",
        reasoning_effort="high",
        params_json='{"thinking": true}',
    )

    models = _list_models(hub)
    by_id = {m["id"]: m for m in models}
    assert m_global["id"] in by_id and by_id[m_global["id"]]["model_id"] == "gpt-99-preview"
    assert m_scoped["id"] in by_id and by_id[m_scoped["id"]]["client_id"] == "claude"

    upd = hub.put(
        f"/api/v1/registry/models/{m_global['id']}",
        json_body={
            "model_id": "gpt-99-preview-r2",
            "display_name": "GPT-99 Preview R2",
            "client_id": "codex",
            "reasoning_effort": "max",
            "params_json": '{"max_tokens": 32768}',
        },
    )
    assert_ok(upd, (200,), "PUT /api/v1/registry/models/{id}")
    upd_obj = unwrap_obj(upd.json_data, "model")
    assert upd_obj["model_id"] == "gpt-99-preview-r2"
    assert upd_obj["client_id"] == "codex"

    assert_ok(hub.delete(f"/api/v1/registry/models/{m_scoped['id']}"), (200, 204), "delete model")
    remaining = {m["id"] for m in _list_models(hub)}
    assert m_scoped["id"] not in remaining
    assert m_global["id"] in remaining


def t1_w02_02(ctx: TestContext) -> None:
    """[W02] Register, list, update & delete custom client (markdown_managed + json_mcp_servers)."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    client_dir = ws.root / "custom_client_alpha"
    client_dir.mkdir(parents=True, exist_ok=True)
    rule_path = str(client_dir / "RULES.md")
    mcp_path = str(client_dir / "mcp.json")

    created = register_custom_client(
        hub,
        "custom-windsurf-e2e",
        name="Windsurf E2E",
        description="Sandboxed custom IDE client",
        cli_command="windsurf-cli",
        launch_args_template="--dir {project_path} --prompt {prompt}",
        rule_file_path=rule_path,
        rule_format="markdown_managed",
        mcp_config_path=mcp_path,
        mcp_config_format="json_mcp_servers",
    )
    assert created["rule_format"] == "markdown_managed"
    assert created["mcp_config_format"] == "json_mcp_servers"

    clients = _list_clients(hub)
    assert any(c["id"] == "custom-windsurf-e2e" for c in clients)

    upd = hub.put(
        f"/api/v1/registry/clients/{created['id']}",
        json_body={
            "name": "Windsurf E2E v2",
            "description": "Updated custom client",
            "cli_command": "windsurf-v2",
            "launch_args_template": "--project {project_path} {prompt}",
            "rule_file_path": rule_path,
            "rule_format": "markdown_managed",
            "mcp_config_path": mcp_path,
            "mcp_config_format": "json_mcp_servers",
        },
    )
    assert_ok(upd, (200,), "PUT /api/v1/registry/clients/{id}")
    assert unwrap_obj(upd.json_data, "client")["name"] == "Windsurf E2E v2"

    assert_ok(hub.delete(f"/api/v1/registry/clients/{created['id']}"), (200, 204), "delete custom client")
    assert all(c["id"] != created["id"] for c in _list_clients(hub))


def t1_w02_03(ctx: TestContext) -> None:
    """[W02] Workflow planner & subagent accept arbitrary unregistered/future model & client IDs."""
    hub_bin = _require_hub_bin(ctx, "T1-W02-03")
    ws = ctx.clone_workspace(init_git=False)

    proc1 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=client_env(ws))
    ctx.register_cleanup(proc1.stop)
    hub1 = HttpClient(proc1.base_url, timeout=ctx.config.timeout_s)

    wf = create_workflow(
        hub1,
        "Unregistered Future Stack",
        planner={
            "client_id": "future-ide-2029",
            "model_id": "unregistered-omni-999",
            "reasoning_effort": "ultra-deep",
            "custom_params": '{"mode": "adaptive"}',
            "responsibility": "Plan without hardcoded allowlists",
        },
        subagents=[
            {
                "sort_order": 0,
                "name": "Future Agent",
                "responsibility": "Build with future model",
                "is_readonly": False,
                "client_id": "another-custom-cli",
                "model_id": "unregistered-mini-42",
                "reasoning_effort": "low",
                "custom_params": "{}",
            }
        ],
    )
    proc1.stop()

    proc2 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=client_env(ws))
    ctx.register_cleanup(proc2.stop)
    hub2 = HttpClient(proc2.base_url, timeout=ctx.config.timeout_s)
    wfs = unwrap_list(hub2.get("/api/v1/workflows").json_data, "workflows")
    loaded = next(w for w in wfs if w["id"] == wf["id"])
    assert loaded["planner"]["client_id"] == "future-ide-2029"
    assert loaded["planner"]["model_id"] == "unregistered-omni-999"
    assert loaded["subagents"][0]["client_id"] == "another-custom-cli"
    assert loaded["subagents"][0]["model_id"] == "unregistered-mini-42"


def t1_w02_04(ctx: TestContext) -> None:
    """[W02] Custom model & client registry survives wp-hub restart and passes decoupling/secret scans."""
    hub_bin = _require_hub_bin(ctx, "T1-W02-04")
    ws = ctx.clone_workspace(init_git=False)

    proc1 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=client_env(ws))
    ctx.register_cleanup(proc1.stop)
    hub1 = HttpClient(proc1.base_url, timeout=ctx.config.timeout_s)

    model = register_custom_model(hub1, "persist-model-2028", client_id="codex")
    c_dir = ws.root / "persist_custom_client"
    c_dir.mkdir(parents=True, exist_ok=True)
    client = register_custom_client(
        hub1,
        "persist-custom-cli",
        name="Persist Custom CLI",
        rule_file_path=str(c_dir / "AGENTS.md"),
    )
    proc1.stop()

    proc2 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=client_env(ws))
    ctx.register_cleanup(proc2.stop)
    hub2 = HttpClient(proc2.base_url, timeout=ctx.config.timeout_s)

    m_resp = hub2.get("/api/v1/registry/models")
    c_resp = hub2.get("/api/v1/registry/clients")
    assert_ok(m_resp, (200,), "models after restart")
    assert_ok(c_resp, (200,), "clients after restart")
    assert any(m["id"] == model["id"] for m in unwrap_list(m_resp.json_data, "models"))
    assert any(c["id"] == client["id"] for c in unwrap_list(c_resp.json_data, "clients"))

    for label, text in (("registry_models", m_resp.text), ("registry_clients", c_resp.text)):
        assert scan_text_decoupling(text, label) == [], f"Decoupling leak in {label}: {text}"
        assert scan_text_secrets(text, label) == [], f"Secret leak in {label}"


def t1_w02_05(ctx: TestContext) -> None:
    """[W02] Register custom client with dedicated_file & toml_mcp_servers format."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    c_dir = ws.root / "custom_toml_client"
    c_dir.mkdir(parents=True, exist_ok=True)
    created = register_custom_client(
        hub,
        "custom-toml-agent",
        name="Custom TOML Agent",
        rule_file_path=str(c_dir / "work-platform-workflow.md"),
        rule_format="dedicated_file",
        mcp_config_path=str(c_dir / "config.toml"),
        mcp_config_format="toml_mcp_servers",
    )
    assert created["rule_format"] == "dedicated_file"
    assert created["mcp_config_format"] == "toml_mcp_servers"
    listed = _list_clients(hub)
    match = next(c for c in listed if c["id"] == "custom-toml-agent")
    assert match["rule_file_path"] == str(c_dir / "work-platform-workflow.md")
    assert match["mcp_config_path"] == str(c_dir / "config.toml")


# ---------------------------------------------------------------------------
# Tier 2 — Boundary, Error & Corner Cases (5 tests)
# ---------------------------------------------------------------------------


def t2_w02_01(ctx: TestContext) -> None:
    """[W02] Empty/whitespace model_id or client.id and invalid rule_format/mcp_config_format return 4xx."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    for bad_mid in ("", "   "):
        r_m = hub.post(
            "/api/v1/registry/models",
            json_body={"model_id": bad_mid, "display_name": "Bad", "params_json": "{}"},
        )
        assert 400 <= r_m.status < 500, f"Expected 4xx for model_id={bad_mid!r}, got {r_m.status}"

    c_dir = ws.root / "bad_client_dir"
    c_dir.mkdir(parents=True, exist_ok=True)
    r_bad_id = hub.post(
        "/api/v1/registry/clients",
        json_body={
            "id": "   ",
            "name": "Bad Client",
            "cli_command": "bad",
            "launch_args_template": "{prompt}",
            "rule_file_path": str(c_dir / "RULES.md"),
            "rule_format": "markdown_managed",
        },
    )
    assert 400 <= r_bad_id.status < 500, f"Expected 4xx for blank client id, got {r_bad_id.status}"

    r_bad_fmt = hub.post(
        "/api/v1/registry/clients",
        json_body={
            "id": "bad-fmt-client",
            "name": "Bad Format",
            "cli_command": "bad",
            "launch_args_template": "{prompt}",
            "rule_file_path": str(c_dir / "RULES.md"),
            "rule_format": "binary_unknown_format",
            "mcp_config_path": str(c_dir / "mcp.json"),
            "mcp_config_format": "xml_unknown",
        },
    )
    assert 400 <= r_bad_fmt.status < 500, f"Expected 4xx for invalid formats, got {r_bad_fmt.status}"


def t2_w02_02(ctx: TestContext) -> None:
    """[W02] Duplicate custom client slug / duplicate model entry rejected cleanly without corruption."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    c_dir = ws.root / "dup_client"
    c_dir.mkdir(parents=True, exist_ok=True)
    register_custom_client(
        hub,
        "dup-client-slug",
        name="Original Custom",
        rule_file_path=str(c_dir / "RULES.md"),
    )
    dup_c = hub.post(
        "/api/v1/registry/clients",
        json_body={
            "id": "dup-client-slug",
            "name": "Overwrite Attempt",
            "cli_command": "evil",
            "launch_args_template": "{prompt}",
            "rule_file_path": str(c_dir / "RULES2.md"),
            "rule_format": "markdown_managed",
        },
    )
    assert 400 <= dup_c.status < 500, f"Expected 4xx on duplicate client id, got {dup_c.status}"
    stored = next(c for c in _list_clients(hub) if c["id"] == "dup-client-slug")
    assert stored["name"] == "Original Custom"

    m1 = register_custom_model(hub, "dup-model-id", display_name="Original Model")
    dup_m = hub.post(
        "/api/v1/registry/models",
        json_body={"model_id": "dup-model-id", "display_name": "Duplicate Attempt", "params_json": "{}"},
    )
    assert dup_m.status in (200, 201, 400, 409, 422)
    stored_m = next(m for m in _list_models(hub) if m["id"] == m1["id"])
    assert stored_m["display_name"] == "Original Model"


def t2_w02_03(ctx: TestContext) -> None:
    """[W02] Deleting custom model or client referenced by workflow does not break workflow retrieval."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    m = register_custom_model(hub, "ephemeral-model-9", display_name="Ephemeral")
    c_dir = ws.root / "ephemeral_client"
    c_dir.mkdir(parents=True, exist_ok=True)
    c = register_custom_client(
        hub,
        "ephemeral-client",
        name="Ephemeral Client",
        rule_file_path=str(c_dir / "RULES.md"),
    )
    wf = create_workflow(
        hub,
        "Ref Resilience Flow",
        planner={
            "client_id": c["id"],
            "model_id": m["model_id"],
            "reasoning_effort": "medium",
            "custom_params": "{}",
            "responsibility": "Test dangling ref resilience",
        },
    )

    assert_ok(hub.delete(f"/api/v1/registry/models/{m['id']}"), (200, 204), "delete ref model")
    assert_ok(hub.delete(f"/api/v1/registry/clients/{c['id']}"), (200, 204), "delete ref client")

    wfs_resp = hub.get("/api/v1/workflows")
    assert_ok(wfs_resp, (200,), "GET workflows after deleting referenced registry entries")
    loaded = next(w for w in unwrap_list(wfs_resp.json_data, "workflows") if w["id"] == wf["id"])
    assert loaded["planner"]["model_id"] == "ephemeral-model-9"


def t2_w02_04(ctx: TestContext) -> None:
    """[W02] Update/delete nonexistent custom model or client ID returns 404."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    assert hub.put(
        "/api/v1/registry/models/no-such-model-id",
        json_body={"model_id": "x", "display_name": "x", "params_json": "{}"},
    ).status in (400, 404)
    assert hub.delete("/api/v1/registry/models/no-such-model-id").status in (400, 404)

    assert hub.put(
        "/api/v1/registry/clients/no-such-client-id",
        json_body={
            "name": "x",
            "cli_command": "x",
            "launch_args_template": "{prompt}",
            "rule_file_path": str(ws.root / "x.md"),
            "rule_format": "markdown_managed",
        },
    ).status in (400, 404)
    assert hub.delete("/api/v1/registry/clients/no-such-client-id").status in (400, 404)


def t2_w02_05(ctx: TestContext) -> None:
    """[W02] Custom client pointing rule_file_path to a directory fails sync cleanly without crash."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    dir_target = ws.root / "not_a_file_dir"
    dir_target.mkdir(parents=True, exist_ok=True)
    c = register_custom_client(
        hub,
        "dir-target-client",
        name="Dir Target Client",
        rule_file_path=str(dir_target),
        rule_format="markdown_managed",
    )
    wf = create_workflow(hub, "Bad Target Sync Flow")
    sync_resp = hub.post(
        f"/api/v1/workflows/{wf['id']}/sync",
        json_body={"client_ids": [c["id"]]},
    )
    assert sync_resp.status in (200, 400, 409, 422), (
        f"Sync with directory rule_file_path crashed/returned unexpected {sync_resp.status}: {sync_resp.text}"
    )
    if sync_resp.status == 200:
        dumped = json.dumps(sync_resp.json_data).lower()
        assert any(tok in dumped for tok in ("error", "fail", "directory", "is a directory")), (
            f"Expected structured error for directory rule_file_path, got {sync_resp.json_data!r}"
        )
    assert_ok(hub.get("/api/v1/health"), (200,), "hub remains healthy after directory target sync")


def get_tier1_tests() -> list[TestCase]:
    return [
        TestCase("T1-W02-01", 1, "W02", "[W02] Register, list, update & delete custom model IDs", ["hub", "workspace"], t1_w02_01),
        TestCase("T1-W02-02", 1, "W02", "[W02] Register, list, update & delete custom client (markdown + json)", ["hub", "workspace"], t1_w02_02),
        TestCase("T1-W02-03", 1, "W02", "[W02] Workflow planner & subagent accept arbitrary unregistered models/clients", ["hub", "workspace"], t1_w02_03),
        TestCase("T1-W02-04", 1, "W02", "[W02] Custom registry persists across restart and passes decoupling/secret scan", ["hub", "workspace"], t1_w02_04),
        TestCase("T1-W02-05", 1, "W02", "[W02] Register custom client with dedicated_file & toml_mcp_servers", ["hub", "workspace"], t1_w02_05),
    ]


def get_tier2_tests() -> list[TestCase]:
    return [
        TestCase("T2-W02-01", 2, "W02", "[W02] Empty model_id/client.id and invalid rule/mcp formats return 4xx", ["hub", "workspace"], t2_w02_01),
        TestCase("T2-W02-02", 2, "W02", "[W02] Duplicate custom client slug or model handled without corruption", ["hub", "workspace"], t2_w02_02),
        TestCase("T2-W02-03", 2, "W02", "[W02] Deleting referenced custom model/client preserves workflow retrieval", ["hub", "workspace"], t2_w02_03),
        TestCase("T2-W02-04", 2, "W02", "[W02] Update/delete nonexistent custom model or client returns 404", ["hub", "workspace"], t2_w02_04),
        TestCase("T2-W02-05", 2, "W02", "[W02] Syncing custom client with directory rule_file_path fails cleanly", ["hub", "workspace"], t2_w02_05),
    ]
