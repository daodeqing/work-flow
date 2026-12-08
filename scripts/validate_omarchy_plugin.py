#!/usr/bin/env python3
"""Validate an Omarchy Quattro plugin directory against omarchy-plugin-validate rules
and run Node.js unit assertions on Model.js (stdlib + node)."""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from pathlib import Path

VALID_ID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]*$")
VALID_SECTIONS = frozenset({"left", "centerBegin", "center", "centerEnd", "tray", "right"})
KIND_TO_ENTRYPOINT = {
    "bar": "bar",
    "bar-widget": "barWidget",
    "menu": "menu",
    "overlay": "overlay",
    "panel": "panel",
    "service": "service",
}


def fail(msg: str) -> int:
    print(f"validate_omarchy_plugin: FAIL: {msg}", file=sys.stderr)
    return 1


def validate_plugin(plugin_dir: Path) -> int:
    if not plugin_dir.is_dir():
        return fail(f"plugin folder not found: {plugin_dir}")

    manifest_path = plugin_dir / "manifest.json"
    if not manifest_path.is_file():
        return fail(f"missing manifest.json in {plugin_dir}")

    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except Exception as exc:
        return fail(f"manifest.json is not valid JSON: {exc}")

    if not isinstance(manifest, dict):
        return fail("manifest.json must be a JSON object")

    # schemaVersion must be JSON integer 1 (bool is a subclass of int in Python!)
    sv = manifest.get("schemaVersion")
    if isinstance(sv, bool) or sv != 1:
        return fail(f"unsupported or missing schemaVersion (expected integer 1, got {sv!r})")

    for field in ("id", "name", "version", "kinds", "entryPoints"):
        if field not in manifest:
            return fail(f"manifest missing required field '{field}'")

    plugin_id = manifest["id"]
    if not isinstance(plugin_id, str) or not plugin_id:
        return fail("manifest 'id' is empty")
    if not VALID_ID_RE.match(plugin_id) or ".." in plugin_id:
        return fail(f"invalid plugin id '{plugin_id}'")
    if plugin_id.startswith("omarchy."):
        return fail(f"plugin id '{plugin_id}' uses reserved omarchy.* namespace")

    kinds = manifest["kinds"]
    if not isinstance(kinds, list) or len(kinds) == 0:
        return fail("'kinds' must be a non-empty array")

    entry_points = manifest["entryPoints"]
    if not isinstance(entry_points, dict):
        return fail("'entryPoints' must be an object")

    bar_widget = manifest.get("barWidget")
    if isinstance(bar_widget, dict) and "defaultSection" in bar_widget:
        section = bar_widget["defaultSection"]
        if not isinstance(section, str) or section not in VALID_SECTIONS:
            return fail(
                f"'barWidget.defaultSection' must be one of {sorted(VALID_SECTIONS)}, got {section!r}"
            )

    for key, ep in entry_points.items():
        if not isinstance(ep, str) or not ep:
            return fail(f"entry point '{key}' is empty")
        if "\n" in ep or "\r" in ep:
            return fail(f"entry point '{key}' may not contain a newline")
        if ep.startswith("/") or ep.startswith("\\") or ".." in ep:
            return fail(f"entry point '{key}' must be a safe relative path: '{ep}'")
        target = plugin_dir / ep
        if not target.is_file():
            return fail(f"entry point file not found: '{ep}'")

    for kind in kinds:
        req_ep = KIND_TO_ENTRYPOINT.get(kind)
        if req_ep and req_ep not in entry_points:
            return fail(f"kind '{kind}' requires 'entryPoints.{req_ep}'")

    # Refuse any symlink anywhere inside the plugin folder (skipping .git)
    for root, dirs, files in os.walk(plugin_dir, followlinks=False):
        dirs[:] = [d for d in dirs if d != ".git"]
        for name in dirs + files:
            candidate = Path(root) / name
            if candidate.is_symlink():
                return fail(f"symlinks are not allowed inside a plugin folder: {candidate}")

    # Validate i18n catalogs (en.json + zh-CN.json parity)
    i18n_dir = plugin_dir / "i18n"
    en_path = i18n_dir / "en.json"
    zh_path = i18n_dir / "zh-CN.json"
    if not en_path.is_file() or not zh_path.is_file():
        return fail("i18n/en.json and i18n/zh-CN.json must both exist")
    try:
        en_cat = json.loads(en_path.read_text(encoding="utf-8"))
        zh_cat = json.loads(zh_path.read_text(encoding="utf-8"))
    except Exception as exc:
        return fail(f"i18n catalog JSON parse failed: {exc}")
    if not isinstance(en_cat, dict) or not isinstance(zh_cat, dict):
        return fail("i18n catalogs must be JSON objects")
    en_keys = set(en_cat.keys())
    zh_keys = set(zh_cat.keys())
    if en_keys != zh_keys:
        missing_zh = sorted(en_keys - zh_keys)
        extra_zh = sorted(zh_keys - en_keys)
        return fail(f"i18n key mismatch (missing in zh-CN={missing_zh}, extra={extra_zh})")

    # QML contract + PlainText safety checks
    for ep_name in (entry_points.get("barWidget"), entry_points.get("overlay")):
        if not ep_name:
            continue
        qml_text = (plugin_dir / ep_name).read_text(encoding="utf-8")
        text_blocks = len(re.findall(r"(?<![A-Za-z0-9_])Text\s*\{", qml_text))
        plain_decls = qml_text.count("textFormat: Text.PlainText")
        if text_blocks != plain_decls:
            return fail(
                f"{ep_name} has {text_blocks} Text blocks but only {plain_decls} 'textFormat: Text.PlainText' declarations"
            )
        if "Style.font.bar" in qml_text:
            return fail(f"{ep_name} references unsupported Style.font.bar")

    panel_ep = entry_points.get("barWidget")
    if panel_ep:
        panel_text = (plugin_dir / panel_ep).read_text(encoding="utf-8")
        if "implicitWidth:" not in panel_text or "implicitHeight:" not in panel_text:
            return fail(f"{panel_ep} must declare implicitWidth and implicitHeight")
        if "Commons.Translations" not in panel_text:
            return fail(f"{panel_ep} must wire Commons.Translations")

    overlay_ep = entry_points.get("overlay")
    if overlay_ep:
        overlay_text = (plugin_dir / overlay_ep).read_text(encoding="utf-8")
        if "function open(" not in overlay_text or "function close(" not in overlay_text:
            return fail(f"{overlay_ep} must declare function open(...) and function close()")
        if "Commons.Translations" not in overlay_text:
            return fail(f"{overlay_ep} must wire Commons.Translations")

    # Unit-test Model.js with Node if present
    model_js = plugin_dir / "Model.js"
    if model_js.is_file():
        test_script = r"""
const fs = require("node:fs");
const vm = require("node:vm");
const assert = require("node:assert/strict");
const raw = fs.readFileSync(process.argv[1], "utf8").replace(/^\s*\.pragma\s+library\s*/m, "");
const ctx = { console };
vm.createContext(ctx);
vm.runInContext(raw, ctx);

// Red > Yellow > Green strict priority
const redBoth = ctx.computeProjectHealth({ stale_days: 12 }, 2, 3, 200);
assert.equal(redBoth.tone, "red");
assert.ok(redBoth.level >= 2);

const redStale10 = ctx.computeProjectHealth({ stale_days: 10 }, 0, 0, 50);
assert.equal(redStale10.tone, "red");

const yellowPr = ctx.computeProjectHealth({ stale_days: 1 }, 1, 0, 3);
assert.equal(yellowPr.tone, "yellow");

const greenLow = ctx.computeProjectHealth({ stale_days: 2 }, 0, 0, 0);
assert.equal(greenLow.tone, "green");
assert.equal(greenLow.level, 0);

const greenDeep = ctx.computeProjectHealth({ stale_days: 0 }, 0, 0, 220);
assert.equal(greenDeep.tone, "green");
assert.equal(greenDeep.level, 4);

const rows = ctx.buildProjectRows(
  [
    { id: "g1", slug: "g1", name: "Green", status: "in_progress", stale_days: 0, recent_activity_14d: [30, 40] },
    { id: "y1", slug: "y1", name: "Yellow", status: "in_progress", stale_days: 1, recent_activity_14d: [2] },
    { id: "r1", slug: "r1", name: "Red", status: "in_progress", stale_days: 15, recent_activity_14d: [0] },
  ],
  {
    open_prs: [{ project_id: "y1" }],
    project_summaries: { r1: { open_issues_count: 2 }, y1: { open_prs_count: 1, open_issues_count: 0 } },
  }
);
assert.equal(rows.map((r) => r.id).join(","), "r1,y1,g1");
const counts = ctx.summarizeHealthCounts(rows);
assert.equal(counts.red, 1);
assert.equal(counts.yellow, 1);
assert.equal(counts.green, 1);
assert.equal(ctx.filterProjectRows(rows, "yel", "all").length, 1);
assert.equal(ctx.nextProjectStatus("incubating"), "in_progress");
assert.equal(ctx.nextProjectStatus("in_progress"), "completed");

// Flow graph + Bezier + highlight + SSE sanitization
const bezMid = ctx.evalCubicBezier({ x: 0, y: 0 }, { x: 50, y: 0 }, { x: 50, y: 100 }, { x: 100, y: 100 }, 0.5);
assert.equal(Math.round(bezMid.x), 50);
assert.equal(Math.round(bezMid.y), 50);

const graphPopulated = ctx.buildFlowGraph(
  [
    { id: "p1", name: "Alpha", status: "in_progress", stale_days: 0, client_sources: ["codex"], recent_activity_14d: [12] },
    { id: "p2", name: "Beta", status: "incubating", stale_days: 15, client_sources: ["t3"], recent_activity_14d: [0] },
  ],
  {
    open_prs: [{ project_id: "p1", project_name: "Alpha", item: { title: "chore(release): promote" } }],
    project_summaries: {
      p1: { open_prs_count: 1, open_issues_count: 0, percent: 85, latest_achievement: { title: "feat: build map" } },
      p2: { open_prs_count: 0, open_issues_count: 1, percent: 45 },
    },
    stats: { merged_prs_14d: 3, releases_14d: 1, milestones_done_14d: 0 },
  },
  { client_activity_14d: [{ client_source: "codex", sessions: 8 }], inbox_ideas: 1, total_ideas: 2 },
  [{ clientId: "codex", installed: true, detected: true, discoveredModels: ["gpt-5.4"] }],
  5,
  "all"
);
assert.equal(graphPopulated.clients.length, 1);
assert.ok(graphPopulated.hiddenClientsCount >= 3);
assert.equal(graphPopulated.clients.find((c) => c.id === "codex").sessions, 8);
assert.equal(graphPopulated.clients.find((c) => c.id === "codex").projectCount, 1);
assert.equal(graphPopulated.statusCounts.ideas, 1);
const graphExpanded = ctx.buildFlowGraph(
  [
    { id: "p1", name: "Alpha", status: "in_progress", stale_days: 0, client_sources: ["codex"], recent_activity_14d: [12] },
    { id: "p2", name: "Beta", status: "incubating", stale_days: 15, client_sources: ["t3"], recent_activity_14d: [0] },
  ],
  { open_prs: [], project_summaries: {}, stats: {} },
  { client_activity_14d: [{ client_source: "codex", sessions: 8 }], total_ideas: 2 },
  [{ clientId: "codex", installed: true, detected: true, discoveredModels: ["gpt-5.4"] }],
  5,
  "all",
  "",
  true
);
assert.ok(graphExpanded.clients.length >= 4);
assert.equal(graphExpanded.statusCounts.ideas, 2);
assert.equal(graphPopulated.projects.length, 2);
assert.equal(graphPopulated.projects.find((p) => p.id === "p1").percent, 85);
assert.equal(graphPopulated.projects.find((p) => p.id === "p1").subtitle, "feat: build map");
assert.equal(graphPopulated.statusCounts.incubating, 1);
assert.equal(graphPopulated.statusCounts.inProgress, 1);
assert.equal(graphPopulated.outputs.length, 3);
assert.equal(graphPopulated.outputs[0].kind, "open_pr");
assert.equal(graphPopulated.outputs[0].meta.hasPr, true);
assert.equal(graphPopulated.outputs[1].kind, "shipped");
assert.equal(graphPopulated.outputs[1].meta.merged14d, 3);
assert.equal(graphPopulated.outputs[2].kind, "alert");
assert.ok(graphPopulated.outputs[0].subtitle.includes("Alpha"));
assert.ok(graphPopulated.edges.some((e) => e.kind === "client-project" && e.fromId === "codex" && e.toId === "p1"));
assert.ok(graphPopulated.edges.some((e) => e.kind === "project-output" && e.fromId === "p2" && e.toId === "alert"));

const graphFiltered = ctx.buildFlowGraph(
  [
    { id: "p1", name: "Alpha", status: "in_progress", stale_days: 0, client_sources: ["codex"], recent_activity_14d: [12] },
    { id: "p2", name: "Beta", status: "incubating", stale_days: 15, client_sources: ["t3"], recent_activity_14d: [0] },
  ],
  {
    open_prs: [{ project_id: "p1" }],
    project_summaries: { p1: { open_prs_count: 1, open_issues_count: 0 }, p2: { open_prs_count: 0, open_issues_count: 1 } },
  },
  { client_activity_14d: [{ client_source: "codex", sessions: 8 }] },
  [],
  5,
  "yellow"
);
assert.equal(graphFiltered.projects.length, 1);
assert.equal(graphFiltered.projects[0].id, "p1");

const hl = ctx.computeHighlightSets(graphPopulated.edges, "project", "p1");
assert.equal(hl.filtering, true);
assert.equal(hl.activeClients.codex, true);
assert.equal(hl.activeOutputs.open_pr, true);

const graphEmpty = ctx.buildFlowGraph([], null, null, [{ clientId: "codex", detected: true, discoveredModels: ["gpt-5.4"] }], 5);
assert.equal(graphEmpty.projects.length, 1);
assert.equal(graphEmpty.projects[0].isPlaceholder, true);
assert.equal(graphEmpty.projects[0].placeholderKind, "scan");
assert.ok(graphEmpty.edges.length >= 2);

const sseParsed = ctx.parseSseEvent("session_indexed", JSON.stringify({ client_source: "codex", project_id: "<img src=x>proj" }));
assert.equal(sseParsed.kind, "session");
assert.equal(sseParsed.src, "codex");
assert.ok(!sseParsed.pid.includes("<") && !sseParsed.pid.includes(">"));

const sseLine = ctx.formatSseEventLine("session_indexed", JSON.stringify({ client_source: "codex", project_id: "<img src=x>proj" }));
assert.ok(!sseLine.includes("<") && !sseLine.includes(">"));
assert.ok(sseLine.includes("codex"));

// Decisions provider descriptor (default unconfigured + custom provider)
const dpDefault = ctx.describeDecisionsProvider(null);
assert.equal(dpDefault.configured, false);
assert.equal(dpDefault.host, "generativelanguage.googleapis.com");
assert.equal(dpDefault.model, "gemini-decision-1");
assert.equal(dpDefault.label, "generativelanguage.googleapis.com (gemini-decision-1)");

const dpCustom = ctx.describeDecisionsProvider({
  decisions_api_key_configured: true,
  decisions_api_url: "https://decisions.example.org/v1/route",
  decisions_model: "custom-router-2",
});
assert.equal(dpCustom.configured, true);
assert.equal(dpCustom.host, "decisions.example.org");
assert.equal(dpCustom.model, "custom-router-2");
assert.equal(dpCustom.label, "decisions.example.org (custom-router-2)");
"""
        proc = subprocess.run(
            ["node", "-e", test_script, str(model_js)],
            capture_output=True,
            text=True,
            check=False,
        )
        if proc.returncode != 0:
            return fail(f"Model.js unit tests failed:\n{proc.stderr}\n{proc.stdout}")

    print(f"[validate_omarchy_plugin] OK: {plugin_id} ({plugin_dir})")
    return 0


def main() -> int:
    target = Path(sys.argv[1]) if len(sys.argv) > 1 else Path("omarchy/plugin")
    return validate_plugin(target)


if __name__ == "__main__":
    sys.exit(main())
