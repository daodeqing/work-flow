"""E01 (F1): Skills multi-select batch delete & automatic backup tests (Tier 1 & Tier 2)."""

from __future__ import annotations

from pathlib import Path
from typing import TYPE_CHECKING

from lib.clients import HttpClient
from lib.config import TestCase
from lib.sandbox import create_junction

from .common import (
    assert_ok,
    ensure_sandbox_hub,
    run_ui_smoke,
    unwrap_obj,
    write_skill_dir,
)

if TYPE_CHECKING:
    from lib.sandbox import TestContext


def _backup_skill_dirs(data_dir: Path, slug: str) -> list[Path]:
    broot = data_dir / "backups" / "skills"
    if not broot.is_dir():
        return []
    return sorted(p for p in broot.iterdir() if p.is_dir() and f"_{slug}_" in p.name)


# ---------------------------------------------------------------------------
# Tier 1 — Happy Path (5 tests)
# ---------------------------------------------------------------------------


def t1_e01_01(ctx: TestContext) -> None:
    """[F1] Batch delete in Unified scope removes selected skills & creates backups."""
    ws = ctx.clone_workspace(init_git=False)
    for slug in ("batch-s1", "batch-s2", "batch-s3"):
        write_skill_dir(
            ws.codex_dir / "skills",
            slug,
            body=f"Codex instructions for {slug}\n",
            companion={"scripts/check.txt": f"companion-{slug}\n"},
        )
        write_skill_dir(
            ws.claude_dir / "skills",
            slug,
            body=f"Claude instructions for {slug}\n",
            companion={"scripts/check.txt": f"companion-{slug}\n"},
        )

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    resp = hub.post(
        "/api/v1/skills/workbench/batch-delete",
        json_body={
            "items": [
                {"slug": "batch-s1", "all": True},
                {"slug": "batch-s2", "all": True},
            ]
        },
    )
    assert_ok(resp, (200,), "batch-delete unified")
    data = unwrap_obj(resp.json_data)
    assert sorted(data.get("deleted", [])) == ["batch-s1", "batch-s2"], f"Unexpected deleted: {data!r}"
    assert data.get("skipped_readonly", []) == [], f"Unexpected skipped_readonly: {data!r}"
    assert data.get("failed", []) == [], f"Unexpected failed: {data!r}"
    assert len(data.get("backup_paths", [])) >= 1, f"Expected backup_paths: {data!r}"

    for slug in ("batch-s1", "batch-s2"):
        assert not (ws.codex_dir / "skills" / slug).exists()
        assert not (ws.claude_dir / "skills" / slug).exists()
        bdirs = _backup_skill_dirs(ws.data_dir, slug)
        assert bdirs, f"Missing backup dir for {slug} under {ws.data_dir / 'backups' / 'skills'}"
        backed_skill_mds = list(bdirs[0].rglob("SKILL.md"))
        assert backed_skill_mds, f"Backup dir {bdirs[0]} missing SKILL.md"
        backed_companions = list(bdirs[0].rglob("check.txt"))
        assert backed_companions, f"Backup dir {bdirs[0]} missing companion check.txt"

    # s3 untouched
    assert (ws.codex_dir / "skills" / "batch-s3" / "SKILL.md").is_file()
    assert (ws.claude_dir / "skills" / "batch-s3" / "SKILL.md").is_file()
    wb = unwrap_obj(hub.get("/api/v1/skills/workbench").json_data)
    slugs = {s["slug"] for s in wb.get("skills", [])}
    assert "batch-s3" in slugs
    assert "batch-s1" not in slugs and "batch-s2" not in slugs


def t1_e01_02(ctx: TestContext) -> None:
    """[F1] Batch delete scoped to a single client leaves other clients untouched."""
    ws = ctx.clone_workspace(init_git=False)
    for slug in ("scoped-s1", "scoped-s2"):
        write_skill_dir(ws.codex_dir / "skills", slug, body=f"Codex {slug}\n")
        write_skill_dir(ws.claude_dir / "skills", slug, body=f"Claude {slug}\n")

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    resp = hub.post(
        "/api/v1/skills/workbench/batch-delete",
        json_body={
            "items": [
                {"slug": "scoped-s1", "clients": ["codex"]},
                {"slug": "scoped-s2", "clients": ["codex"]},
            ]
        },
    )
    assert_ok(resp, (200,), "batch-delete codex only")
    data = unwrap_obj(resp.json_data)
    assert sorted(data.get("deleted", [])) == ["scoped-s1", "scoped-s2"], f"Unexpected deleted: {data!r}"
    assert len(data.get("backup_paths", [])) >= 1

    for slug in ("scoped-s1", "scoped-s2"):
        assert not (ws.codex_dir / "skills" / slug).exists()
        assert (ws.claude_dir / "skills" / slug / "SKILL.md").is_file()
        assert _backup_skill_dirs(ws.data_dir, slug)

    wb = unwrap_obj(hub.get("/api/v1/skills/workbench?client=claude").json_data)
    claude_slugs = {s["slug"] for s in wb.get("skills", [])}
    assert {"scoped-s1", "scoped-s2"}.issubset(claude_slugs)


def t1_e01_03(ctx: TestContext) -> None:
    """[F1] Batch delete emits HubEvent::SyncCompleted SSE event when >= 1 skill deleted."""
    ws = ctx.clone_workspace(init_git=False)
    write_skill_dir(ws.codex_dir / "skills", "sse-del-1")
    write_skill_dir(ws.codex_dir / "skills", "sse-del-2")

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    with hub.subscribe_sse("/api/v1/events", timeout=ctx.config.timeout_s) as sse:
        resp = hub.post(
            "/api/v1/skills/workbench/batch-delete",
            json_body={
                "items": [
                    {"slug": "sse-del-1", "all": True},
                    {"slug": "sse-del-2", "all": True},
                ]
            },
        )
        assert_ok(resp, (200,), "batch-delete sse")
        ev = sse.wait_for(event_name="sync_completed", timeout=5.0)
        assert ev.json_data is not None, f"Expected JSON payload in sync_completed event: {ev!r}"


def t1_e01_04(ctx: TestContext) -> None:
    """[F1] Playwright UI multi-select batch delete in Unified view removes selected cards."""
    ws = ctx.clone_workspace(init_git=False)
    for slug in ("ui-batch-u1", "ui-batch-u2", "ui-batch-keep"):
        write_skill_dir(ws.codex_dir / "skills", slug, description=f"UI Unified {slug}")
        write_skill_dir(ws.claude_dir / "skills", slug, description=f"UI Unified {slug}")

    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-skills-batch-delete")
    assert report.get("actions", {}).get("unified_batch_deleted") is True
    assert not (ws.codex_dir / "skills" / "ui-batch-u1").exists()
    assert not (ws.codex_dir / "skills" / "ui-batch-u2").exists()
    assert (ws.codex_dir / "skills" / "ui-batch-keep" / "SKILL.md").is_file()


def t1_e01_05(ctx: TestContext) -> None:
    """[F1] Playwright UI multi-select batch uninstall in Per-Client view preserves other clients."""
    ws = ctx.clone_workspace(init_git=False)
    for slug in ("ui-client-c1", "ui-client-c2"):
        write_skill_dir(ws.codex_dir / "skills", slug, description=f"Per-client {slug}")
        write_skill_dir(ws.claude_dir / "skills", slug, description=f"Per-client {slug}")

    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-skills-batch-delete")
    assert report.get("actions", {}).get("per_client_batch_deleted") is True
    assert not (ws.codex_dir / "skills" / "ui-client-c1").exists()
    assert not (ws.codex_dir / "skills" / "ui-client-c2").exists()
    assert (ws.claude_dir / "skills" / "ui-client-c1" / "SKILL.md").is_file()
    assert (ws.claude_dir / "skills" / "ui-client-c2" / "SKILL.md").is_file()


# ---------------------------------------------------------------------------
# Tier 2 — Boundary, Error & Security Cases (5 tests)
# ---------------------------------------------------------------------------


def t2_e01_01(ctx: TestContext) -> None:
    """[F1] Read-only .system/ and plugins/ skills are skipped in skipped_readonly and never deleted."""
    ws = ctx.clone_workspace(init_git=False)
    write_skill_dir(ws.codex_dir / "skills", "ro-mix-user", body="Writable user skill\n")
    write_skill_dir(ws.codex_dir / "skills" / ".system", "ro-builtin-sys", body="Builtin system skill\n")
    write_skill_dir(
        ws.antigravity_dir / "config" / "plugins" / "synth-plugin" / "skills",
        "ro-plugin-sub",
        body="Plugin readonly skill\n",
    )
    # Mixed writable + readonly skills (Queued #1 & N3)
    write_skill_dir(ws.claude_dir / "skills", "mixed-batch-skill", body="Mixed batch RW\n")
    write_skill_dir(ws.codex_dir / "skills" / ".system", "mixed-batch-skill", body="Mixed batch RO\n")
    write_skill_dir(ws.claude_dir / "skills", "mixed-single-skill", body="Mixed single RW\n")
    write_skill_dir(ws.codex_dir / "skills" / ".system", "mixed-single-skill", body="Mixed single RO\n")

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    wb = unwrap_obj(hub.get("/api/v1/skills/workbench").json_data)
    by_slug = {s["slug"]: s for s in wb.get("skills", [])}
    assert by_slug["ro-builtin-sys"]["readonly"] is True
    assert by_slug["ro-plugin-sub"]["readonly"] is True
    assert by_slug["ro-mix-user"]["readonly"] is False

    resp = hub.post(
        "/api/v1/skills/workbench/batch-delete",
        json_body={
            "items": [
                {"slug": "ro-mix-user", "all": True},
                {"slug": "ro-builtin-sys", "all": True},
                {"slug": "ro-plugin-sub", "all": True},
                {"slug": "mixed-batch-skill", "all": True},
            ]
        },
    )
    assert_ok(resp, (200,), "mixed readonly batch-delete")
    data = unwrap_obj(resp.json_data)
    assert "ro-mix-user" in data.get("deleted", []), f"User skill should be deleted: {data!r}"
    assert "mixed-batch-skill" in data.get("deleted", []), f"Mixed skill writable side should be deleted: {data!r}"
    skipped = set(data.get("skipped_readonly", []))
    assert {"ro-builtin-sys", "ro-plugin-sub", "mixed-batch-skill"}.issubset(skipped), (
        f"Expected readonly & mixed-preserved skills in skipped_readonly: {data!r}"
    )
    assert not (ws.codex_dir / "skills" / "ro-mix-user").exists()
    assert not (ws.claude_dir / "skills" / "mixed-batch-skill").exists()
    assert (ws.codex_dir / "skills" / ".system" / "mixed-batch-skill" / "SKILL.md").is_file()
    assert (ws.codex_dir / "skills" / ".system" / "ro-builtin-sys" / "SKILL.md").is_file()
    assert (
        ws.antigravity_dir
        / "config"
        / "plugins"
        / "synth-plugin"
        / "skills"
        / "ro-plugin-sub"
        / "SKILL.md"
    ).is_file()

    # N3: Single DELETE ?all=true deletes writable side of mixed skill while keeping readonly copy;
    # explicit ?clients=codex targeting readonly-only client still fails 400 PathSafety
    ro_explicit = hub.delete("/api/v1/skills/workbench/mixed-single-skill?clients=codex")
    assert ro_explicit.status == 400, f"Expected 400 for explicit readonly client: {ro_explicit.status}"
    single_mixed_resp = hub.delete("/api/v1/skills/workbench/mixed-single-skill?all=true")
    assert_ok(single_mixed_resp, (200,), "single delete ?all=true on mixed skill")
    assert not (ws.claude_dir / "skills" / "mixed-single-skill").exists()
    assert (ws.codex_dir / "skills" / ".system" / "mixed-single-skill" / "SKILL.md").is_file()


def t2_e01_02(ctx: TestContext) -> None:
    """[F1] NTFS junction target materializes for untouched client before partial batch delete."""
    ws = ctx.clone_workspace(init_git=False)
    target_dir = write_skill_dir(
        ws.agents_hub_dir / "skills",
        "junc-shared-skill",
        body="Shared junction content\n",
        companion={"notes.txt": "keep-me-intact\n"},
    )
    claude_link = ws.claude_dir / "skills" / "junc-shared-skill"
    create_junction(claude_link, target_dir)

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    resp = hub.post(
        "/api/v1/skills/workbench/batch-delete",
        json_body={"items": [{"slug": "junc-shared-skill", "clients": ["codex"]}]},
    )
    assert_ok(resp, (200,), "partial junction batch-delete")
    data = unwrap_obj(resp.json_data)
    assert "junc-shared-skill" in data.get("deleted", [])
    assert not target_dir.exists(), "Codex/Agents target should be removed"
    assert (claude_link / "SKILL.md").is_file(), "Claude copy must remain intact"
    assert (claude_link / "notes.txt").read_text(encoding="utf-8") == "keep-me-intact\n"
    assert _backup_skill_dirs(ws.data_dir, "junc-shared-skill")

    # N4: Inner NTFS junction inside writable skill must NOT be dereferenced into backup dir
    outside_secret = ws.root / "outside_secret"
    outside_secret.mkdir(parents=True, exist_ok=True)
    (outside_secret / "secret.txt").write_text("SECRET_OUTSIDE_FILE\n", encoding="utf-8")
    inner_skill = write_skill_dir(ws.codex_dir / "skills", "inner-junc-bak-test")
    create_junction(inner_skill / "linked_ref", outside_secret)
    del_inner = hub.delete("/api/v1/skills/workbench/inner-junc-bak-test?all=true")
    assert_ok(del_inner, (200,), "delete skill with inner junction")
    assert not inner_skill.exists()
    assert (outside_secret / "secret.txt").read_text(encoding="utf-8") == "SECRET_OUTSIDE_FILE\n"
    inner_baks = _backup_skill_dirs(ws.data_dir, "inner-junc-bak-test")
    assert inner_baks, "Expected backup directory for inner-junc-bak-test"
    assert not list(inner_baks[0].rglob("secret.txt")), (
        "Backup dereferenced inner NTFS junction and copied external secret.txt!"
    )


def t2_e01_03(ctx: TestContext) -> None:
    """[F1] Empty items, path traversal slug, and nonexistent slug are safely rejected/reported."""
    ws = ctx.clone_workspace(init_git=False)
    sentinel = ws.root / "outside_sentinel.txt"
    sentinel.write_text("do-not-delete\n", encoding="utf-8")

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)

    empty_resp = hub.post("/api/v1/skills/workbench/batch-delete", json_body={"items": []})
    assert empty_resp.status in (200, 400, 422), (
        f"Unexpected status for empty items: {empty_resp.status} {empty_resp.text}"
    )

    bad_resp = hub.post(
        "/api/v1/skills/workbench/batch-delete",
        json_body={
            "items": [
                {"slug": "../outside_sentinel", "all": True},
                {"slug": "does-not-exist-xyz", "all": True},
            ]
        },
    )
    assert bad_resp.status in (200, 400, 404, 422), (
        f"Unexpected status for traversal/missing slug: {bad_resp.status}"
    )
    if bad_resp.status == 200:
        data = unwrap_obj(bad_resp.json_data)
        assert data.get("deleted", []) == []
        assert len(data.get("failed", [])) >= 1
    assert sentinel.is_file() and sentinel.read_text(encoding="utf-8") == "do-not-delete\n"


def t2_e01_04(ctx: TestContext) -> None:
    """[F1] Duplicate slugs and partial failures are idempotent and accurately summarized."""
    ws = ctx.clone_workspace(init_git=False)
    write_skill_dir(ws.codex_dir / "skills", "dup-skill-1")

    hub = HttpClient(ensure_sandbox_hub(ctx, ws), timeout=ctx.config.timeout_s)
    resp = hub.post(
        "/api/v1/skills/workbench/batch-delete",
        json_body={
            "items": [
                {"slug": "dup-skill-1", "all": True},
                {"slug": "dup-skill-1", "all": True},
                {"slug": "missing-skill-2", "all": True},
            ]
        },
    )
    assert_ok(resp, (200,), "duplicate + missing partial batch-delete")
    data = unwrap_obj(resp.json_data)
    assert "dup-skill-1" in data.get("deleted", [])
    assert not (ws.codex_dir / "skills" / "dup-skill-1").exists()
    failed_slugs = {f.get("slug") for f in data.get("failed", []) if isinstance(f, dict)}
    assert "missing-skill-2" in failed_slugs or len(data.get("failed", [])) >= 1


def t2_e01_05(ctx: TestContext) -> None:
    """[F1] UI disables or safely guards readonly skills during multi-select batch delete."""
    ws = ctx.clone_workspace(init_git=False)
    write_skill_dir(ws.codex_dir / "skills", "ui-batch-u1")
    write_skill_dir(ws.codex_dir / "skills", "ui-batch-u2")
    write_skill_dir(ws.codex_dir / "skills", "ui-client-c1")
    write_skill_dir(ws.codex_dir / "skills", "ui-client-c2")
    write_skill_dir(ws.codex_dir / "skills" / ".system", "ui-ro-builtin")

    hub_url = ensure_sandbox_hub(ctx, ws)
    report = run_ui_smoke(ctx, hub_url, "desktop-skills-batch-delete")
    assert report.get("actions", {}).get("readonly_guard_verified") is True
    assert (ws.codex_dir / "skills" / ".system" / "ui-ro-builtin" / "SKILL.md").is_file()


def get_tier1_tests() -> list[TestCase]:
    return [
        TestCase("T1-E01-01", 1, "E01", "[F1] Batch delete in Unified scope across multiple clients with backup", ["hub", "workspace"], t1_e01_01),
        TestCase("T1-E01-02", 1, "E01", "[F1] Batch delete scoped to single client preserves other clients", ["hub", "workspace"], t1_e01_02),
        TestCase("T1-E01-03", 1, "E01", "[F1] Batch delete emits SSE sync_completed event", ["hub", "workspace"], t1_e01_03),
        TestCase("T1-E01-04", 1, "E01", "[F1] Playwright UI multi-select batch delete in Unified view", ["hub", "ui", "playwright", "workspace"], t1_e01_04),
        TestCase("T1-E01-05", 1, "E01", "[F1] Playwright UI multi-select batch uninstall in Per-Client view", ["hub", "ui", "playwright", "workspace"], t1_e01_05),
    ]


def get_tier2_tests() -> list[TestCase]:
    return [
        TestCase("T2-E01-01", 2, "E01", "[F1] Read-only .system/ and plugins/ skills skipped in batch delete", ["hub", "workspace"], t2_e01_01),
        TestCase("T2-E01-02", 2, "E01", "[F1] NTFS junction target materialized before partial batch delete", ["hub", "workspace"], t2_e01_02),
        TestCase("T2-E01-03", 2, "E01", "[F1] Empty items, path traversal, and nonexistent slug safety", ["hub", "workspace"], t2_e01_03),
        TestCase("T2-E01-04", 2, "E01", "[F1] Duplicate slugs and partial failure breakdown idempotency", ["hub", "workspace"], t2_e01_04),
        TestCase("T2-E01-05", 2, "E01", "[F1] UI disables or safely guards readonly skills during multi-select", ["hub", "ui", "playwright", "workspace"], t2_e01_05),
    ]
