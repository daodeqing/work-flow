"""W01 (F1, F2, F3): Multi-workflow CRUD, planner/subagent config & built-in reference template."""

from __future__ import annotations

import re
from pathlib import Path
from typing import TYPE_CHECKING, Any

from lib.clients import HttpClient
from lib.config import TestCase
from lib.sandbox import ManagedProcess

from .common import (
    assert_ok,
    client_env,
    clone_workflow,
    create_workflow,
    ensure_sandbox_hub,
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


def _list_workflows(hub: HttpClient) -> list[dict[str, Any]]:
    resp = hub.get("/api/v1/workflows")
    assert_ok(resp, (200,), "GET /api/v1/workflows")
    return unwrap_list(resp.json_data, "workflows")


# ---------------------------------------------------------------------------
# Tier 1 — Happy Path (5 tests)
# ---------------------------------------------------------------------------


def t1_w01_01(ctx: TestContext) -> None:
    """[W01] Built-in reference workflow seeded on fresh DB with full master/fullstack/review/periodic rules."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    workflows = _list_workflows(hub)
    builtins = [w for w in workflows if w.get("is_builtin") is True]
    assert builtins, f"Expected built-in reference workflow seeded on fresh DB, got {workflows!r}"

    wf = next(
        (w for w in builtins if w.get("id") == "builtin-master-fullstack-review"),
        builtins[0],
    )
    assert wf.get("name"), f"Built-in workflow missing name: {wf!r}"
    assert wf.get("description"), f"Built-in workflow missing description: {wf!r}"

    planner = wf.get("planner") or {}
    assert (
        planner.get("client_id")
        and "model_id" in planner
        and isinstance(planner["model_id"], str)
        and planner.get("responsibility")
    ), f"Built-in planner incomplete: {planner!r}"

    subagents = wf.get("subagents") or []
    assert len(subagents) >= 2, f"Expected >= 2 built-in subagents, got {subagents!r}"
    assert any(sa.get("is_readonly") is True for sa in subagents), (
        f"Expected at least one read-only review subagent in built-in workflow: {subagents!r}"
    )
    assert any(sa.get("is_readonly") is False for sa in subagents), (
        f"Expected at least one implementation subagent in built-in workflow: {subagents!r}"
    )

    rules = str(wf.get("execution_rules") or "")
    assert len(rules.strip()) >= 80, f"Built-in execution_rules unexpectedly short: {rules!r}"
    required_concepts = [
        ("plan_to_main", r"主分支|main|验收标准|acceptance"),
        ("isolated_worktree", r"工作副本|隔离|worktree|临时分支|branch"),
        ("test_evidence", r"测试|命令|结果|test|evidence"),
        ("chat_isolation", r"原对话|新对话|返工|same\s*chat|new\s*chat|rework"),
        ("readonly_review", r"只读|复核|审核|readonly|review"),
        ("periodic_cleanup", r"4[–\-~到]5|周期|清理|死代码|重复代码|cleanup|periodic"),
        ("final_merge_archive", r"全量|实测|合并|归档|文档|merge|archive"),
    ]
    for label, pattern in required_concepts:
        assert re.search(pattern, rules, re.IGNORECASE), (
            f"Built-in execution_rules missing concept {label!r}: {rules!r}"
        )


def t1_w01_02(ctx: TestContext) -> None:
    """[W01] Create and edit custom workflow with free-form planner & multiple ordered subagents."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    created = create_workflow(
        hub,
        "Custom Multi-Model Flow",
        description="Planner + 3 ordered subagents",
        planner={
            "client_id": "antigravity",
            "model_id": "future-planner-v9",
            "reasoning_effort": "xhigh",
            "custom_params": '{"temperature": 0.2}',
            "responsibility": "Decompose scope and gate deliveries",
        },
        subagents=[
            {
                "sort_order": 0,
                "name": "Backend Implementer",
                "responsibility": "Implement Rust API endpoints",
                "is_readonly": False,
                "client_id": "codex",
                "model_id": "future-coder-v2",
                "reasoning_effort": "high",
                "custom_params": "{}",
            },
            {
                "sort_order": 1,
                "name": "Frontend Implementer",
                "responsibility": "Implement React components",
                "is_readonly": False,
                "client_id": "claude",
                "model_id": "future-fe-v3",
                "reasoning_effort": "medium",
                "custom_params": "{}",
            },
            {
                "sort_order": 2,
                "name": "Security Auditor",
                "responsibility": "Read-only static and contract check",
                "is_readonly": True,
                "client_id": "t3",
                "model_id": "future-audit-v1",
                "reasoning_effort": "high",
                "custom_params": "{}",
            },
        ],
        execution_rules="Always run cargo test before merge.",
    )
    wf_id = created["id"]
    assert created.get("is_builtin") is False
    assert created["planner"]["model_id"] == "future-planner-v9"
    assert [s["name"] for s in created["subagents"]] == [
        "Backend Implementer",
        "Frontend Implementer",
        "Security Auditor",
    ]
    assert [s["is_readonly"] for s in created["subagents"]] == [False, False, True]

    update_resp = hub.put(
        f"/api/v1/workflows/{wf_id}",
        json_body={
            "name": "Custom Multi-Model Flow Updated",
            "description": "Updated description",
            "planner": {
                "client_id": "codex",
                "model_id": "future-planner-v10",
                "reasoning_effort": "max",
                "custom_params": '{"seed": 42}',
                "responsibility": "Updated planner responsibility",
            },
            "subagents": [
                {
                    "sort_order": 0,
                    "name": "Security Auditor",
                    "responsibility": "First read-only check",
                    "is_readonly": True,
                    "client_id": "claude",
                    "model_id": "future-audit-v2",
                    "reasoning_effort": "high",
                    "custom_params": "{}",
                },
                {
                    "sort_order": 1,
                    "name": "Fullstack Builder",
                    "responsibility": "Execute implementation",
                    "is_readonly": False,
                    "client_id": "codex",
                    "model_id": "future-coder-v3",
                    "reasoning_effort": "medium",
                    "custom_params": "{}",
                },
            ],
            "execution_rules": "Updated strict rules.",
        },
    )
    assert_ok(update_resp, (200,), "PUT /api/v1/workflows/{id}")

    listed = _list_workflows(hub)
    found = next(w for w in listed if w["id"] == wf_id)
    assert found["name"] == "Custom Multi-Model Flow Updated"
    assert found["planner"]["model_id"] == "future-planner-v10"
    assert found["planner"]["reasoning_effort"] == "max"
    assert [s["name"] for s in found["subagents"]] == ["Security Auditor", "Fullstack Builder"]
    assert found["execution_rules"] == "Updated strict rules."


def t1_w01_03(ctx: TestContext) -> None:
    """[W01] Clone existing workflow creates independent copy preserving planner, subagents & rules."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    src = next(w for w in _list_workflows(hub) if w.get("is_builtin") is True)
    cloned = clone_workflow(hub, src["id"])
    assert cloned["id"] != src["id"]
    assert cloned.get("is_builtin") is False
    assert cloned["planner"]["model_id"] == src["planner"]["model_id"]
    assert len(cloned.get("subagents", [])) == len(src.get("subagents", []))
    assert cloned.get("execution_rules") == src.get("execution_rules")

    # Mutate clone and ensure source remains untouched
    upd = hub.put(
        f"/api/v1/workflows/{cloned['id']}",
        json_body={
            "name": "Cloned Diverged Flow",
            "description": "Diverged clone",
            "planner": {
                **cloned["planner"],
                "model_id": "cloned-only-model-z",
            },
            "subagents": cloned.get("subagents", []),
            "execution_rules": "Clone-only rule",
        },
    )
    assert_ok(upd, (200,), "update cloned workflow")

    after = _list_workflows(hub)
    src_after = next(w for w in after if w["id"] == src["id"])
    clone_after = next(w for w in after if w["id"] == cloned["id"])
    assert src_after["planner"]["model_id"] == src["planner"]["model_id"]
    assert src_after["execution_rules"] == src["execution_rules"]
    assert clone_after["planner"]["model_id"] == "cloned-only-model-z"


def t1_w01_04(ctx: TestContext) -> None:
    """[W01] Edit built-in workflow and restore default via reset-builtin."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    orig = next(w for w in _list_workflows(hub) if w.get("is_builtin") is True)
    bid = orig["id"]

    edit_resp = hub.put(
        f"/api/v1/workflows/{bid}",
        json_body={
            "name": "Modified Builtin Temp",
            "description": "Temporarily edited",
            "planner": {
                **orig["planner"],
                "model_id": "temp-override-model",
            },
            "subagents": [],
            "execution_rules": "Temporary override rule",
        },
    )
    assert_ok(edit_resp, (200,), "edit builtin workflow")
    edited = next(w for w in _list_workflows(hub) if w["id"] == bid)
    assert edited["planner"]["model_id"] == "temp-override-model"
    assert edited["execution_rules"] == "Temporary override rule"

    reset_resp = hub.post(f"/api/v1/workflows/{bid}/reset-builtin", json_body={})
    assert_ok(reset_resp, (200,), "reset-builtin")
    restored = unwrap_obj(reset_resp.json_data, "workflow")
    assert restored.get("is_builtin") is True
    assert restored["name"] == orig["name"]
    assert restored["planner"]["model_id"] == orig["planner"]["model_id"]
    assert restored["execution_rules"] == orig["execution_rules"]
    assert len(restored.get("subagents", [])) == len(orig.get("subagents", []))


def t1_w01_05(ctx: TestContext) -> None:
    """[W01] Delete custom workflow & verify SQLite WAL persistence across wp-hub restart."""
    hub_bin = _require_hub_bin(ctx, "T1-W01-05")
    ws = ctx.clone_workspace(init_git=False)

    proc1 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=client_env(ws))
    ctx.register_cleanup(proc1.stop)
    hub1 = HttpClient(proc1.base_url, timeout=ctx.config.timeout_s)

    keep_wf = create_workflow(hub1, "Surviving Restart Workflow")
    del_wf = create_workflow(hub1, "Deleted Before Restart Workflow")

    del_resp = hub1.delete(f"/api/v1/workflows/{del_wf['id']}")
    assert_ok(del_resp, (200, 204), "delete custom workflow")
    proc1.stop()

    proc2 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=client_env(ws))
    ctx.register_cleanup(proc2.stop)
    hub2 = HttpClient(proc2.base_url, timeout=ctx.config.timeout_s)

    ids = {w["id"] for w in _list_workflows(hub2)}
    assert keep_wf["id"] in ids, "Surviving workflow lost across wp-hub restart"
    assert del_wf["id"] not in ids, "Deleted workflow reappeared after wp-hub restart"


# ---------------------------------------------------------------------------
# Tier 2 — Boundary, Error & Corner Cases (5 tests)
# ---------------------------------------------------------------------------


def t2_w01_01(ctx: TestContext) -> None:
    """[W01] Empty/whitespace workflow name & invalid payload rejected with 4xx without 500."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    before_cnt = len(_list_workflows(hub))

    for bad_name in ("", "   ", "\t\n"):
        resp = hub.post(
            "/api/v1/workflows",
            json_body={
                "name": bad_name,
                "description": "invalid",
                "planner": {
                    "client_id": "codex",
                    "model_id": "m1",
                    "reasoning_effort": "medium",
                    "custom_params": "{}",
                    "responsibility": "plan",
                },
                "subagents": [],
                "execution_rules": "rules",
            },
        )
        assert 400 <= resp.status < 500, f"Expected 4xx for name={bad_name!r}, got {resp.status}: {resp.text}"

    bad_json = hub.post(
        "/api/v1/workflows",
        raw_body=b"{not-valid-json",
        headers={"Content-Type": "application/json"},
    )
    assert 400 <= bad_json.status < 500, f"Expected 4xx for malformed JSON, got {bad_json.status}"
    assert len(_list_workflows(hub)) == before_cnt


def t2_w01_02(ctx: TestContext) -> None:
    """[W01] Duplicate workflow name handled cleanly without overwriting existing workflow."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    first = create_workflow(hub, "UniqueFlowName", description="First copy")
    second_resp = hub.post(
        "/api/v1/workflows",
        json_body={
            "name": "UniqueFlowName",
            "description": "Second copy",
            "planner": first["planner"],
            "subagents": first.get("subagents", []),
            "execution_rules": "Second rules",
        },
    )
    assert second_resp.status in (200, 201, 400, 409, 422), (
        f"Unexpected status on duplicate workflow name: {second_resp.status}"
    )
    all_wfs = _list_workflows(hub)
    orig_after = next(w for w in all_wfs if w["id"] == first["id"])
    assert orig_after["description"] == "First copy", "Duplicate POST overwrote existing workflow!"


def t2_w01_03(ctx: TestContext) -> None:
    """[W01] Built-in workflow deletion blocked & reset-builtin on custom workflow rejected."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    builtin_wf = next(w for w in _list_workflows(hub) if w.get("is_builtin") is True)
    del_builtin = hub.delete(f"/api/v1/workflows/{builtin_wf['id']}")
    assert 400 <= del_builtin.status < 500, (
        f"Expected 4xx deleting built-in workflow, got {del_builtin.status}"
    )
    assert any(w["id"] == builtin_wf["id"] for w in _list_workflows(hub))

    custom = create_workflow(hub, "NonBuiltin Reset Guard")
    reset_custom = hub.post(f"/api/v1/workflows/{custom['id']}/reset-builtin", json_body={})
    assert 400 <= reset_custom.status < 500, (
        f"Expected 4xx calling reset-builtin on custom workflow, got {reset_custom.status}"
    )


def t2_w01_04(ctx: TestContext) -> None:
    """[W01] Unknown workflow ID on PUT/clone/DELETE/reset returns 404 without side effects."""
    ws = ctx.clone_workspace(init_git=False)
    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    before = len(_list_workflows(hub))

    missing_id = "wf-does-not-exist-99999"
    assert hub.put(
        f"/api/v1/workflows/{missing_id}",
        json_body={
            "name": "Missing",
            "description": "",
            "planner": {
                "client_id": "codex",
                "model_id": "m",
                "reasoning_effort": "low",
                "custom_params": "{}",
                "responsibility": "r",
            },
            "subagents": [],
            "execution_rules": "x",
        },
    ).status in (400, 404)
    assert hub.post(f"/api/v1/workflows/{missing_id}/clone", json_body={}).status in (400, 404)
    assert hub.delete(f"/api/v1/workflows/{missing_id}").status in (400, 404)
    assert hub.post(f"/api/v1/workflows/{missing_id}/reset-builtin", json_body={}).status in (400, 404)
    assert len(_list_workflows(hub)) == before


def t2_w01_05(ctx: TestContext) -> None:
    """[W01] CJK, emoji, JSON custom_params & large multi-subagent list (10+ subagents) round-trip."""
    hub_bin = _require_hub_bin(ctx, "T2-W01-05")
    ws = ctx.clone_workspace(init_git=False)

    proc1 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=client_env(ws))
    ctx.register_cleanup(proc1.stop)
    hub1 = HttpClient(proc1.base_url, timeout=ctx.config.timeout_s)

    subagents = [
        {
            "sort_order": idx,
            "name": f"子代理-{idx:02d} 🚀",
            "responsibility": f"负责第 {idx} 阶段检查与验证",
            "is_readonly": (idx % 2 == 1),
            "client_id": "claude" if idx % 2 else "codex",
            "model_id": f"cjk-model-{idx:02d}",
            "reasoning_effort": "high",
            "custom_params": f'{{"stage": {idx}}}',
        }
        for idx in range(10)
    ]
    created = create_workflow(
        hub1,
        "中文工作流 🧠 Multi-Stage",
        description="支持 UTF-8 与多子代理顺序持久化",
        subagents=subagents,
        execution_rules="规则：必须先在主分支提交计划，再于隔离目录执行测试 ✅。",
    )
    wf_id = created["id"]
    proc1.stop()

    proc2 = ManagedProcess.start_hub(hub_bin, ws.data_dir, extra_env=client_env(ws))
    ctx.register_cleanup(proc2.stop)
    hub2 = HttpClient(proc2.base_url, timeout=ctx.config.timeout_s)

    loaded = next(w for w in _list_workflows(hub2) if w["id"] == wf_id)
    assert loaded["name"] == "中文工作流 🧠 Multi-Stage"
    assert len(loaded["subagents"]) == 10
    assert [s["sort_order"] for s in loaded["subagents"]] == list(range(10))
    assert [s["name"] for s in loaded["subagents"]] == [f"子代理-{idx:02d} 🚀" for idx in range(10)]
    assert "✅" in loaded["execution_rules"]


def get_tier1_tests() -> list[TestCase]:
    return [
        TestCase("T1-W01-01", 1, "W01", "[W01] Built-in reference workflow seeded on fresh DB with full rules", ["hub", "workspace"], t1_w01_01),
        TestCase("T1-W01-02", 1, "W01", "[W01] Create and edit custom workflow with free-form planner & ordered subagents", ["hub", "workspace"], t1_w01_02),
        TestCase("T1-W01-03", 1, "W01", "[W01] Clone existing workflow creates independent copy", ["hub", "workspace"], t1_w01_03),
        TestCase("T1-W01-04", 1, "W01", "[W01] Edit built-in workflow and restore default via reset-builtin", ["hub", "workspace"], t1_w01_04),
        TestCase("T1-W01-05", 1, "W01", "[W01] Delete custom workflow & verify SQLite WAL persistence across restart", ["hub", "workspace"], t1_w01_05),
    ]


def get_tier2_tests() -> list[TestCase]:
    return [
        TestCase("T2-W01-01", 2, "W01", "[W01] Empty/whitespace workflow name & invalid payload rejected with 4xx", ["hub", "workspace"], t2_w01_01),
        TestCase("T2-W01-02", 2, "W01", "[W01] Duplicate workflow name collision handled cleanly", ["hub", "workspace"], t2_w01_02),
        TestCase("T2-W01-03", 2, "W01", "[W01] Built-in deletion blocked & reset-builtin on custom rejected", ["hub", "workspace"], t2_w01_03),
        TestCase("T2-W01-04", 2, "W01", "[W01] Unknown workflow ID on PUT/clone/DELETE/reset returns 404", ["hub", "workspace"], t2_w01_04),
        TestCase("T2-W01-05", 2, "W01", "[W01] CJK, emoji, custom_params & 10+ ordered subagents persist across restart", ["hub", "workspace"], t2_w01_05),
    ]
