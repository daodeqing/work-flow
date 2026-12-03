import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import {
  assertNoHorizontalOverflow,
  checkIconTextOverlap,
  dismissModalWithEscape,
  maybeSaveScreenshot,
} from "./dom_metrics.mjs";

const LEGACY_PIPELINE_PATTERNS = [
  { label: "切片 DAG", rx: /切片\s*DAG/i },
  { label: "周期体检", rx: /周期体检/ },
  { label: "查云编译", rx: /查云编译/ },
  { label: "规划树路径", rx: /规划树路径/ },
  { label: "体检周期", rx: /体检周期/ },
];

export async function assertNoLegacyPipelineJargon(page, label = "advisor-pipeline") {
  const findings = await page.evaluate(() => {
    const scope =
      document.querySelector("[data-testid='advisor-view']") ||
      document.querySelector("main") ||
      document.body;
    if (!scope) return { text: "", rawSlicesTab: false, rawTierSelect: false, legacyComponents: [] };

    const text = (scope.innerText || "").trim();
    const tabsAndBtns = Array.from(scope.querySelectorAll("button, [role='tab']"));
    const rawSlicesTab = tabsAndBtns.some((el) => {
      const r = el.getBoundingClientRect();
      if (r.width <= 0 || r.height <= 0) return false;
      const t = (el.innerText || "").replace(/\s+/g, " ").trim();
      return /^slices$/i.test(t);
    });

    const rawTierSelect = Array.from(scope.querySelectorAll("select")).some((sel) => {
      const opts = Array.from(sel.querySelectorAll("option")).map((o) =>
        (o.value || o.textContent || "").trim().toLowerCase(),
      );
      return opts.includes("fast") && opts.includes("standard") && opts.includes("flagship");
    });

    const legacySelectors = [
      "[data-testid='pipeline-slice-drawer']",
      "[data-testid='pipeline-triage-board']",
      "[data-testid='cloud-ci-btn']",
    ];
    const legacyComponents = legacySelectors.filter((s) => scope.querySelector(s) !== null);
    return { text, rawSlicesTab, rawTierSelect, legacyComponents };
  });

  for (const item of LEGACY_PIPELINE_PATTERNS) {
    if (item.rx.test(findings.text)) {
      throw new Error(`Legacy removed pipeline jargon "${item.label}" still present on ${label}`);
    }
  }
  if (findings.rawSlicesTab) {
    throw new Error(`Legacy "Slices" tab still present on ${label}`);
  }
  if (findings.rawTierSelect) {
    throw new Error(`Legacy raw Tier (fast/standard/flagship) <select> still present on ${label}`);
  }
  if (findings.legacyComponents.length > 0) {
    throw new Error(
      `Legacy pipeline components still mounted on ${label}: ${findings.legacyComponents.join(", ")}`,
    );
  }
}

async function resolveFirstLocator(root, selectors) {
  for (const sel of selectors) {
    const loc = root.locator(sel);
    const cnt = await loc.count().catch(() => 0);
    for (let i = 0; i < cnt; i += 1) {
      const item = loc.nth(i);
      if (await item.isVisible().catch(() => false)) {
        return item;
      }
    }
  }
  return null;
}

async function openAdvisorWorkflowsTab(page, helpers) {
  await page
    .locator("[data-testid='nav-advisor']")
    .first()
    .waitFor({ state: "visible", timeout: 8000 })
    .catch(() => {});
  const navAdvisor = await helpers.firstVisible(page.locator("[data-testid='nav-advisor']"));
  if (!navAdvisor) {
    throw new Error("Missing topbar [data-testid='nav-advisor']");
  }
  await navAdvisor.click();
  await helpers.waitSettle(page, 250);

  await page
    .locator("[data-testid='advisor-tab-pipeline']")
    .first()
    .waitFor({ state: "visible", timeout: 8000 })
    .catch(() => {});
  const pipelineTab = await resolveFirstLocator(page, [
    "[data-testid='advisor-tab-pipeline']",
    "[role='tab']:has-text('工作流')",
    "[role='tab']:has-text('Workflow')",
    "[role='tab']:has-text('流水线')",
    "button:has-text('工作流')",
    "button:has-text('Workflows')",
  ]);
  if (!pipelineTab) {
    throw new Error("Missing workflow/pipeline sub-tab inside AdvisorView");
  }
  await pipelineTab.click();
  await page
    .locator("[data-testid='workflow-list']")
    .first()
    .waitFor({ state: "visible", timeout: 8000 });
  await page
    .locator("[data-testid^='workflow-item-']")
    .first()
    .waitFor({ state: "visible", timeout: 8000 })
    .catch(() => {});
  await helpers.waitSettle(page, 150);
}

async function fillFieldResilient(root, selectors, value) {
  const loc = await resolveFirstLocator(root, selectors);
  if (!loc) {
    throw new Error(`Could not locate input field matching: ${selectors.join(" | ")}`);
  }
  await loc.fill(value);
  return loc;
}

async function selectSearchableModel(studio, page, triggerTestId, modelId) {
  const trigger = studio.locator(`[data-testid='${triggerTestId}']`).first();
  await trigger.waitFor({ state: "visible", timeout: 5000 });
  await trigger.click();

  const search = studio.locator(`[data-testid='${triggerTestId}-search']`).first();
  await search.waitFor({ state: "visible", timeout: 4000 });
  await search.fill(modelId);

  const option = studio.locator(`[data-testid='${triggerTestId}-opt-${modelId}']`).first();
  await option.waitFor({ state: "visible", timeout: 4000 });
  await option.click();
  await page.waitForTimeout(80);
}

async function clickSafely(page, loc) {
  await loc.evaluate((el) => {
    el.scrollIntoView({ block: "center", inline: "nearest" });
  });
  await loc.click();
}

export async function runWorkflowsStudioLifecycle(browser, hubUrl, report, helpers, opts = {}) {
  const { context, page, state } = await helpers.createTrackedContext(browser, {
    viewport: { width: 1440, height: 900 },
  });
  await context.grantPermissions(["clipboard-read", "clipboard-write"]).catch(() => {});

  let tempSandboxDir = null;
  let customSandboxBase = opts.sandboxDir || "";
  if (!customSandboxBase) {
    tempSandboxDir = fs.mkdtempSync(path.join(os.tmpdir(), "wp_e2e_ui_wf_"));
    customSandboxBase = tempSandboxDir;
  } else {
    fs.mkdirSync(customSandboxBase, { recursive: true });
  }

  try {
    // Seed selectable ECPA/registry models so WorkflowModelSelect works in browser Hub mode
    for (const modelId of ["ui-planner-custom-v1", "ui-planner-custom-v2"]) {
      await fetch(`${hubUrl}/api/v1/registry/models`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ model_id: modelId, label: modelId }),
      }).catch(() => {});
    }

    // Ensure >= 2 projects exist for M:N project binding UI testing
    const existingProjectsResp = await fetch(`${hubUrl}/api/v1/projects`);
    const existingProjectsRaw = existingProjectsResp.ok ? await existingProjectsResp.json() : [];
    const existingProjects = Array.isArray(existingProjectsRaw)
      ? existingProjectsRaw
      : existingProjectsRaw.projects || existingProjectsRaw.items || [];
    const needed = Math.max(0, 2 - existingProjects.length);
    for (let i = 0; i < needed; i += 1) {
      const pDir = path.join(customSandboxBase, `ui_proj_${i + 1}`);
      fs.mkdirSync(pDir, { recursive: true });
      await fetch(`${hubUrl}/api/v1/projects`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          name: `UI Workflow Proj ${i + 1}`,
          local_path: pDir,
          status: "in_progress",
        }),
      });
    }

    await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
    await helpers.waitSettle(page, 300);

    await openAdvisorWorkflowsTab(page, helpers);
    await assertNoLegacyPipelineJargon(page, "desktop-workflows-studio:initial");
    report.actions.legacy_pipeline_jargon_absent = true;

    const studio = page.locator("[data-testid='workflow-studio'], [data-testid='advisor-view']").first();

    // 0. Assert removed legacy/bloated controls & free-text model input & OAuth client noise are absent
    const removedSelectors = [
      "[data-testid='planner-params-input']",
      "[data-testid^='subagent-params-']",
      "[data-testid='launch-project-select']",
      "[data-testid='launch-client-btn']",
      "[data-testid='launch-copy-prompt-btn']",
      "[data-testid='custom-model-id-input']",
      "[data-testid='custom-client-name-input']",
      "[data-testid='planner-model-input']",
      "input[name='planner_model_id']",
    ];
    for (const sel of removedSelectors) {
      const cnt = await studio.locator(sel).count();
      if (cnt > 0) {
        throw new Error(`Removed UI control still mounted in streamlined Workflow Studio: ${sel}`);
      }
    }
    const clientOptionLabels = await studio
      .locator("[data-testid='planner-client-select'] option")
      .allInnerTexts()
      .catch(() => []);
    for (const lbl of clientOptionLabels) {
      if (/OAuth\s*·|ECPA Kernel|ACP\s*·/i.test(lbl)) {
        throw new Error(`Unexpected OAuth/credential noise option in planner-client-select: ${lbl}`);
      }
    }
    const studioTextInitial = (await studio.innerText()) || "";
    if (/带上下文使用工作流|自定义模型与客户端/.test(studioTextInitial)) {
      throw new Error("Removed card headings ('带上下文使用工作流' / '自定义模型与客户端') still visible");
    }

    // 1. Verify built-in reference template, /wf-默认模板 slash badge, collapsible subagents & rules, and reset-builtin
    const builtinItem = await resolveFirstLocator(studio, [
      "[data-testid='workflow-item-builtin-master-fullstack-review']",
      "[data-testid^='workflow-item-']:has-text('主控统筹')",
      "[data-testid^='workflow-item-']:has-text('Master')",
      "button:has-text('主控统筹')",
    ]);
    if (!builtinItem) {
      throw new Error("Built-in reference workflow item not found in Workflow Studio");
    }
    await builtinItem.click();
    await helpers.waitSettle(page, 180);

    // Verify slash command badges in both sidebar and editor header
    const headerSlashBadge = studio.locator("[data-testid='workflow-slash-badge']").first();
    await headerSlashBadge.waitFor({ state: "visible", timeout: 4000 });
    const headerSlashText = ((await headerSlashBadge.innerText()) || "").trim();
    if (headerSlashText !== "/wf-默认模板") {
      throw new Error(`Expected built-in workflow slash badge '/wf-默认模板', got '${headerSlashText}'`);
    }
    const sidebarSlashBadge = studio
      .locator("[data-testid='workflow-slash-builtin-master-fullstack-review']")
      .first();
    if ((await sidebarSlashBadge.count()) > 0) {
      const sideSlashText = ((await sidebarSlashBadge.innerText()) || "").trim();
      if (sideSlashText !== "/wf-默认模板") {
        throw new Error(`Expected sidebar slash badge '/wf-默认模板', got '${sideSlashText}'`);
      }
    }

    // Verify collapsible subagents (default collapsed on workflow switch -> click toggle expands -> no subagent-params -> collapse back)
    const firstSubToggle = studio.locator("[data-testid='subagent-toggle-0']").first();
    await firstSubToggle.waitFor({ state: "visible", timeout: 4000 });
    const firstSubExpandedInitially = await firstSubToggle.getAttribute("aria-expanded");
    if (firstSubExpandedInitially !== "false") {
      throw new Error(`Expected subagent-toggle-0 collapsed by default, got aria-expanded=${firstSubExpandedInitially}`);
    }
    if (await studio.locator("[data-testid='subagent-name-0']").isVisible().catch(() => false)) {
      throw new Error("Expected subagent-name-0 hidden while subagent accordion is collapsed");
    }
    await firstSubToggle.click();
    await studio.locator("[data-testid='subagent-name-0']").first().waitFor({ state: "visible", timeout: 3000 });
    if ((await studio.locator("[data-testid^='subagent-params-']").count()) > 0) {
      throw new Error("Removed subagent-params-* input appeared after expanding subagent accordion");
    }
    await firstSubToggle.click();
    await page.waitForTimeout(80);
    if (await studio.locator("[data-testid='subagent-name-0']").isVisible().catch(() => false)) {
      throw new Error("Expected subagent-name-0 hidden after collapsing subagent accordion");
    }

    // Helper to ensure collapsible execution rules textarea is expanded
    const ensureRulesExpanded = async () => {
      const inputLoc = studio.locator("[data-testid='workflow-rules-input']").first();
      if (await inputLoc.isVisible().catch(() => false)) {
        return inputLoc;
      }
      const toggleLoc = studio.locator("[data-testid='workflow-rules-toggle']").first();
      await toggleLoc.waitFor({ state: "visible", timeout: 4000 });
      await toggleLoc.click();
      await inputLoc.waitFor({ state: "visible", timeout: 4000 });
      return inputLoc;
    };

    // Execution rules should start collapsed by default on workflow selection
    const rulesToggle = studio.locator("[data-testid='workflow-rules-toggle']").first();
    await rulesToggle.waitFor({ state: "visible", timeout: 4000 });
    const rulesExpandedInitially = await rulesToggle.getAttribute("aria-expanded");
    if (rulesExpandedInitially !== "false") {
      throw new Error(`Expected workflow-rules-toggle collapsed by default, got aria-expanded=${rulesExpandedInitially}`);
    }
    report.actions.onepage_collapsible_ui_verified = true;

    const rulesEl = await ensureRulesExpanded();
    const origRulesVal = await rulesEl.inputValue().catch(async () => (await rulesEl.innerText()) || "");
    if (!/主分支|main|worktree|工作副本|只读|readonly|复核|review/i.test(origRulesVal)) {
      throw new Error(`Built-in workflow execution rules incomplete: ${origRulesVal.slice(0, 200)}`);
    }
    report.actions.builtin_workflow_verified = true;

    // Temporarily edit built-in rules, save, then reset-builtin
    await rulesEl.fill(`${origRulesVal}\n- TEMP_UI_OVERRIDE`);
    const saveBtn = await resolveFirstLocator(studio, [
      "[data-testid='workflow-save-btn']",
      "button:has-text('保存工作流')",
      "button:has-text('保存')",
      "button:has-text('Save')",
    ]);
    if (!saveBtn) {
      throw new Error("Missing workflow save button");
    }
    await helpers.waitForResponseAndTrigger(
      page,
      (res) => res.url().includes("/api/v1/workflows/") && res.request().method() === "PUT",
      () => clickSafely(page, saveBtn),
    );
    await helpers.waitSettle(page, 180);

    const resetBtn = await resolveFirstLocator(studio, [
      "[data-testid='workflow-reset-builtin-btn']",
      "button:has-text('恢复默认模板')",
      "button:has-text('恢复默认')",
      "button:has-text('Reset')",
    ]);
    if (!resetBtn) {
      throw new Error("Missing workflow reset-builtin button");
    }
    await helpers.waitForResponseAndTrigger(
      page,
      (res) => res.url().includes("/reset-builtin") && res.request().method() === "POST",
      () => clickSafely(page, resetBtn),
    );
    await helpers.waitSettle(page, 220);
    const rulesElAfterReset = await ensureRulesExpanded();
    const restoredRulesVal = await rulesElAfterReset
      .inputValue()
      .catch(async () => (await rulesElAfterReset.innerText()) || "");
    if (restoredRulesVal.includes("TEMP_UI_OVERRIDE")) {
      throw new Error("Reset built-in workflow did not restore original template rules");
    }
    report.actions.builtin_workflow_reset_verified = true;

    // 2. Create new custom workflow (including empty-name guard check)
    const newBtn = await resolveFirstLocator(studio, [
      "[data-testid='workflow-new-btn']",
      "button:has-text('新建工作流')",
      "button:has-text('New Workflow')",
    ]);
    if (!newBtn) {
      throw new Error("Missing [data-testid='workflow-new-btn']");
    }
    await newBtn.click();
    await helpers.waitSettle(page, 180);

    // Negative boundary: empty name should be blocked cleanly without 500 or creating a blank workflow
    const nameInput = await fillFieldResilient(
      studio,
      ["[data-testid='workflow-name-input']", "input[name='name']"],
      "   ",
    );
    const beforeEmptyCheckResp = await fetch(`${hubUrl}/api/v1/workflows`);
    const beforeEmptyListRaw = beforeEmptyCheckResp.ok ? await beforeEmptyCheckResp.json() : [];
    const beforeEmptyList = Array.isArray(beforeEmptyListRaw)
      ? beforeEmptyListRaw
      : beforeEmptyListRaw.workflows || beforeEmptyListRaw.items || [];

    const isSaveDisabled = await saveBtn.isDisabled().catch(() => false);
    if (!isSaveDisabled) {
      const emptySaveStatuses = [];
      const onEmptySaveResp = (res) => {
        if (
          res.url().includes("/api/v1/workflows") &&
          (res.request().method() === "POST" || res.request().method() === "PUT")
        ) {
          emptySaveStatuses.push(res.status());
        }
      };
      state.expect4xx = true;
      page.on("response", onEmptySaveResp);
      try {
        await saveBtn.click();
        await helpers.waitSettle(page, 200);
      } finally {
        page.off("response", onEmptySaveResp);
        state.expect4xx = false;
      }
      if (emptySaveStatuses.some((s) => s >= 200 && s < 300)) {
        throw new Error(`Empty/whitespace workflow name save unexpectedly succeeded: ${JSON.stringify(emptySaveStatuses)}`);
      }
      if (emptySaveStatuses.some((s) => s >= 500)) {
        throw new Error(`Empty/whitespace workflow name save triggered 5xx: ${JSON.stringify(emptySaveStatuses)}`);
      }
      const has4xx = emptySaveStatuses.some((s) => s >= 400 && s < 500);
      const hasValidationFeedback = await page.evaluate(() => {
        const root =
          document.querySelector("[data-testid='workflow-studio']") ||
          document.querySelector("[data-testid='advisor-view']") ||
          document.body;
        if (!root) return false;
        const nameEl = root.querySelector("[data-testid='workflow-name-input'], input[name='name']");
        if (nameEl && typeof nameEl.checkValidity === "function" && !nameEl.checkValidity()) {
          return true;
        }
        if (
          root.querySelector(
            "[role='alert'], [aria-invalid='true'], [data-testid*='error'], [data-testid*='validation']",
          )
        ) {
          return true;
        }
        const txt = root.innerText || "";
        return /名称不能为空|不能为空|请输入.*名称|请填写|name.*required|cannot be empty|invalid.*name/i.test(txt);
      });
      if (!has4xx && !hasValidationFeedback) {
        throw new Error(
          "Empty/whitespace workflow name was neither blocked by a disabled Save button nor rejected with 4xx or visible validation feedback",
        );
      }
    }

    const afterEmptyCheckResp = await fetch(`${hubUrl}/api/v1/workflows`);
    const afterEmptyListRaw = afterEmptyCheckResp.ok ? await afterEmptyCheckResp.json() : [];
    const afterEmptyList = Array.isArray(afterEmptyListRaw)
      ? afterEmptyListRaw
      : afterEmptyListRaw.workflows || afterEmptyListRaw.items || [];
    if (
      afterEmptyList.length > beforeEmptyList.length ||
      afterEmptyList.some((w) => !String(w?.name || "").trim())
    ) {
      throw new Error("Empty/whitespace workflow name created a workflow record in backend");
    }

    const wfName = `UI Studio Flow ${Date.now()}`;
    await nameInput.fill(wfName);
    await fillFieldResilient(
      studio,
      ["[data-testid='workflow-desc-input']", "input[name='description']", "textarea[name='description']"],
      "Created via Playwright E2E",
    );
    await selectSearchableModel(
      studio,
      page,
      "planner-model-select",
      "ui-planner-custom-v1",
    );
    await fillFieldResilient(
      studio,
      ["[data-testid='planner-responsibility-input']", "textarea[name='planner_responsibility']"],
      "Coordinate tasks and verify test outputs",
    );

    // Add 2 subagents (newly added subagents auto-expand so inputs are immediately visible)
    const addSubBtn = await resolveFirstLocator(studio, [
      "[data-testid='subagent-add-btn']",
      "button:has-text('添加子代理')",
      "button:has-text('Add Subagent')",
    ]);
    if (!addSubBtn) {
      throw new Error("Missing required [data-testid='subagent-add-btn'] in Workflow Studio");
    }
    await addSubBtn.click();
    await page.waitForTimeout(100);
    await addSubBtn.click();
    await page.waitForTimeout(120);
    const subNames = studio.locator("[data-testid^='subagent-name-']");
    const subNameCount = await subNames.count();
    if (subNameCount < 2) {
      throw new Error(`Expected >= 2 auto-expanded [data-testid^='subagent-name-'] inputs after adding subagents, found ${subNameCount}`);
    }
    await subNames.nth(0).fill("UI Fullstack Subagent");
    await subNames.nth(1).fill("UI Readonly Reviewer");
    const roToggle = studio.locator("[data-testid^='subagent-readonly-']").nth(1);
    if (!(await roToggle.isVisible().catch(() => false))) {
      throw new Error("Missing required [data-testid^='subagent-readonly-'] toggle for second subagent");
    }
    await roToggle.check().catch(async () => {
      await roToggle.click();
    });

    const newRulesEl = await ensureRulesExpanded();
    await newRulesEl.fill("UI_E2E_RULE: Commit plan first, run tests in isolated worktree.");
    await page.evaluate(() => window.scrollTo(0, 0));
    await helpers.waitForResponseAndTrigger(
      page,
      (res) => res.url().endsWith("/api/v1/workflows") && res.request().method() === "POST",
      () => clickSafely(page, saveBtn),
    );
    await helpers.waitSettle(page, 250);

    // Reload and verify created workflow persists
    await page.reload({ waitUntil: "domcontentloaded", timeout: 15000 });
    await helpers.waitSettle(page, 300);
    await openAdvisorWorkflowsTab(page, helpers);
    await page
      .locator(`[data-testid^='workflow-item-']:has-text('${wfName}'), button:has-text('${wfName}')`)
      .first()
      .waitFor({ state: "visible", timeout: 8000 })
      .catch(() => {});
    const createdItem = await resolveFirstLocator(page, [
      `[data-testid^='workflow-item-']:has-text('${wfName}')`,
      `button:has-text('${wfName}')`,
    ]);
    if (!createdItem) {
      throw new Error(`Created workflow "${wfName}" did not persist after reload`);
    }
    await createdItem.click();
    await helpers.waitSettle(page, 180);

    // Verify dynamic slash badge for created workflow starts with /wf-
    const createdSlashText = ((await headerSlashBadge.innerText()) || "").trim();
    if (!createdSlashText.startsWith("/wf-")) {
      throw new Error(`Expected created workflow slash badge to start with '/wf-', got '${createdSlashText}'`);
    }

    // Verify search filter hides non-existent custom strings (strict select, no free-text creation)
    const modelTrigger = studio.locator("[data-testid='planner-model-select']").first();
    await modelTrigger.click();
    const modelSearch = studio.locator("[data-testid='planner-model-select-search']").first();
    await modelSearch.waitFor({ state: "visible", timeout: 4000 });
    await modelSearch.fill("__unregistered_freeform_model__");
    const bogusOpts = await studio.locator("[data-testid^='planner-model-select-opt-']").count();
    if (bogusOpts > 0) {
      throw new Error(`Expected strict searchable model dropdown to offer 0 options for unconfigured string, found ${bogusOpts}`);
    }
    await page.keyboard.press("Escape");
    await page.waitForTimeout(80);

    // Edit workflow planner model via searchable ECPA dropdown -> PUT -> verify
    await selectSearchableModel(
      studio,
      page,
      "planner-model-select",
      "ui-planner-custom-v2",
    );
    await helpers.waitForResponseAndTrigger(
      page,
      (res) => res.url().includes("/api/v1/workflows/") && res.request().method() === "PUT",
      () => clickSafely(page, saveBtn),
    );
    await helpers.waitSettle(page, 200);

    // Clone workflow -> verify duplicate -> delete clone
    const cloneBtn = await resolveFirstLocator(studio, [
      "[data-testid='workflow-clone-btn']",
      "button:has-text('复制')",
      "button:has-text('Clone')",
    ]);
    if (!cloneBtn) {
      throw new Error("Missing [data-testid='workflow-clone-btn']");
    }
    await helpers.waitForResponseAndTrigger(
      page,
      (res) => res.url().includes("/clone") && res.request().method() === "POST",
      () => clickSafely(page, cloneBtn),
    );
    await helpers.waitSettle(page, 220);

    const deleteBtn = await resolveFirstLocator(studio, [
      "[data-testid='workflow-delete-btn']",
      "button:has-text('删除')",
      "button:has-text('Delete')",
    ]);
    if (!deleteBtn) {
      throw new Error("Missing [data-testid='workflow-delete-btn']");
    }
    await helpers.waitForResponseAndTrigger(
      page,
      (res) => res.url().includes("/api/v1/workflows/") && res.request().method() === "DELETE",
      () => clickSafely(page, deleteBtn),
    );
    await helpers.waitSettle(page, 220);
    report.actions.workflow_crud_ui_verified = true;

    // Select our created workflow again for inline project binding & client sync
    await page
      .locator(`[data-testid^='workflow-item-']:has-text('${wfName}'), button:has-text('${wfName}')`)
      .first()
      .waitFor({ state: "visible", timeout: 8000 })
      .catch(() => {});
    const targetItem = await resolveFirstLocator(page, [
      `[data-testid^='workflow-item-']:has-text('${wfName}')`,
      `button:has-text('${wfName}')`,
    ]);
    if (targetItem) {
      await targetItem.click();
      await helpers.waitSettle(page, 180);
    }

    // 3. M:N Project binding via inline Planner Col 4 Dropdown Popover
    const projectDropdownBtn = studio.locator("[data-testid='workflow-project-dropdown-btn']").first();
    await projectDropdownBtn.waitFor({ state: "visible", timeout: 5000 });
    const projectDropdownMenu = studio.locator("[data-testid='workflow-project-dropdown-menu']").first();
    if (await projectDropdownMenu.isVisible().catch(() => false)) {
      throw new Error("Expected workflow-project-dropdown-menu closed before clicking dropdown button");
    }
    await projectDropdownBtn.click();
    await projectDropdownMenu.waitFor({ state: "visible", timeout: 4000 });

    const projToggles = projectDropdownMenu.locator("[data-testid^='workflow-project-toggle-']");
    const toggleCnt = await projToggles.count();
    if (toggleCnt < 2) {
      throw new Error(`Expected >= 2 project binding toggles inside inline dropdown, found ${toggleCnt}`);
    }
    await helpers.waitForResponseAndTrigger(
      page,
      (res) => res.url().includes("/projects") && res.request().method() === "PUT",
      () => projToggles.nth(0).click(),
    );
    await helpers.waitSettle(page, 160);
    await helpers.waitForResponseAndTrigger(
      page,
      (res) => res.url().includes("/projects") && res.request().method() === "PUT",
      () => projToggles.nth(1).click(),
    );
    await helpers.waitSettle(page, 160);
    // Unbind second project cleanly
    await helpers.waitForResponseAndTrigger(
      page,
      (res) => res.url().includes("/projects") && res.request().method() === "PUT",
      () => projToggles.nth(1).click(),
    );
    await helpers.waitSettle(page, 160);

    // Escape key closes the popover cleanly
    await page.keyboard.press("Escape");
    await page.waitForTimeout(120);
    if (await projectDropdownMenu.isVisible().catch(() => false)) {
      throw new Error("Expected workflow-project-dropdown-menu to close on Escape key");
    }
    const dropdownBtnText = ((await projectDropdownBtn.innerText()) || "").trim();
    if (!/已绑 1|1 bound|1 project/i.test(dropdownBtnText)) {
      throw new Error(`Expected inline project dropdown button to reflect 1 bound project, got: '${dropdownBtnText}'`);
    }
    report.actions.workflow_project_binding_ui_verified = true;

    // 4. Compact Left-Column Client Sync Panel (/workflow + /wf-* slash commands, preview, apply, rollback, re-sync)
    const RAW_ENUM_LEAK_RX =
      /\b(preview|applied|not_configured|size_exceeded|prompt_only_fallback|not_installed_fallback|cli_terminal|unchanged|skipped|dry_run|ide_window|gui_folder|desktop_app)\b/;

    const syncPanel = studio.locator("[data-testid='workflow-sync-panel']").first();
    await syncPanel.waitFor({ state: "visible", timeout: 5000 });
    const syncPanelText = (await syncPanel.innerText()) || "";
    if (!syncPanelText.includes("/workflow") || !/\/wf-/.test(syncPanelText)) {
      throw new Error(`Expected compact sync panel to advertise /workflow and /wf-* commands, got: ${syncPanelText}`);
    }

    const codexSyncToggle = await resolveFirstLocator(syncPanel, [
      "[data-testid='workflow-sync-client-codex']",
      "[data-testid^='workflow-sync-client-']",
    ]);
    if (!codexSyncToggle) {
      throw new Error("Missing required [data-testid='workflow-sync-client-codex'] toggle in Workflow Studio");
    }
    const checked = await codexSyncToggle.isChecked().catch(() => false);
    if (!checked) {
      await codexSyncToggle.click();
    }

    const previewBtn = await resolveFirstLocator(syncPanel, [
      "[data-testid='workflow-sync-preview-btn']",
      "button:has-text('预览变更')",
      "button:has-text('Preview')",
    ]);
    if (!previewBtn) {
      throw new Error("Missing [data-testid='workflow-sync-preview-btn']");
    }
    await helpers.waitForResponseAndTrigger(
      page,
      (res) => res.url().includes("/sync") && res.request().method() === "POST",
      () => previewBtn.click(),
    );
    const previewResultBox = syncPanel.locator("[data-testid='workflow-sync-result']").first();
    await previewResultBox.waitFor({ state: "visible", timeout: 5000 });
    const previewResultText = (await previewResultBox.innerText()) || "";
    if (RAW_ENUM_LEAK_RX.test(previewResultText)) {
      throw new Error(`Raw enum token leaked in sync preview result: ${previewResultText}`);
    }
    if (!/预览|无变化|已同步|MCP/.test(previewResultText)) {
      throw new Error(`Expected localized sync preview copy, got: ${previewResultText}`);
    }
    if (!previewResultText.includes("/workflow") || !/\/wf-/.test(previewResultText)) {
      throw new Error(`Expected synced slash commands in preview result, got: ${previewResultText}`);
    }

    const syncBtn = await resolveFirstLocator(syncPanel, [
      "[data-testid='workflow-sync-btn']",
      "button:has-text('同步到客户端')",
      "button:has-text('Sync')",
    ]);
    if (!syncBtn) {
      throw new Error("Missing [data-testid='workflow-sync-btn']");
    }
    await helpers.waitForResponseAndTrigger(
      page,
      (res) => res.url().includes("/sync") && res.request().method() === "POST",
      () => syncBtn.click(),
    );
    const applyResultBox = syncPanel.locator("[data-testid='workflow-sync-result']").first();
    await applyResultBox.waitFor({ state: "visible", timeout: 5000 });
    const applyResultText = (await applyResultBox.innerText()) || "";
    if (RAW_ENUM_LEAK_RX.test(applyResultText)) {
      throw new Error(`Raw enum token leaked in sync apply result: ${applyResultText}`);
    }
    if (!/已同步|无变化|MCP/.test(applyResultText)) {
      throw new Error(`Expected localized sync apply copy, got: ${applyResultText}`);
    }
    if (!applyResultText.includes("/workflow") || !/\/wf-/.test(applyResultText)) {
      throw new Error(`Expected synced slash commands in apply result, got: ${applyResultText}`);
    }

    // Verify rollback clears workflow synced_clients, then re-sync for downstream disk assertions
    const rollbackBtn = await resolveFirstLocator(syncPanel, [
      "[data-testid='workflow-sync-rollback-btn']",
      "button:has-text('撤销同步')",
      "button:has-text('Rollback')",
    ]);
    if (!rollbackBtn) {
      throw new Error("Missing [data-testid='workflow-sync-rollback-btn'] after real sync");
    }
    await helpers.waitForResponseAndTrigger(
      page,
      (res) => res.url().includes("/api/v1/workflows/sync/rollback") && res.request().method() === "POST",
      () => rollbackBtn.click(),
    );
    await helpers.waitSettle(page, 220);
    const createdIdAttr = await page
      .locator(`[data-testid^='workflow-item-']:has-text('${wfName}')`)
      .first()
      .getAttribute("data-testid");
    const wfId = createdIdAttr ? createdIdAttr.replace("workflow-item-", "") : "";
    if (wfId) {
      const wfAfterRb = await fetch(`${hubUrl}/api/v1/workflows/${encodeURIComponent(wfId)}`).then((r) =>
        r.json(),
      );
      if (Array.isArray(wfAfterRb.synced_clients) && wfAfterRb.synced_clients.length !== 0) {
        throw new Error(
          `Expected synced_clients empty after rollback in UI, got: ${JSON.stringify(wfAfterRb.synced_clients)}`,
        );
      }
    }
    await helpers.waitForResponseAndTrigger(
      page,
      (res) => res.url().includes("/sync") && res.request().method() === "POST",
      () => syncBtn.click(),
    );
    await applyResultBox.waitFor({ state: "visible", timeout: 5000 });
    await helpers.waitSettle(page, 220);
    report.actions.workflow_sync_slash_ui_verified = true;

    // 5. Responsive & icon overlap checks across 1440x900, 960x640, 390x844
    for (const vp of [
      { width: 1440, height: 900 },
      { width: 960, height: 640 },
      { width: 390, height: 844 },
    ]) {
      await page.setViewportSize(vp);
      await helpers.waitSettle(page, 180);
      await assertNoHorizontalOverflow(page, `workflows-studio:${vp.width}x${vp.height}`, report);
      const overlaps = await checkIconTextOverlap(page, "[data-testid='advisor-view']");
      if (overlaps.length > 0) {
        throw new Error(
          `Icon/text overlaps in Workflow Studio at ${vp.width}x${vp.height}: ${JSON.stringify(overlaps.slice(0, 3))}`,
        );
      }
      if (vp.width === 960) report.actions.advisor_pipeline_responsive_960_ok = true;
      if (vp.width === 390) report.actions.advisor_pipeline_responsive_390_ok = true;
    }

    await page.setViewportSize({ width: 1440, height: 900 });
    await maybeSaveScreenshot(page, opts.screenshotDir, "workflows-studio.png");
    report.views_checked.push("desktop-workflows-studio");
  } finally {
    report.console_errors.push(...state.consoleErrors);
    report.page_errors.push(...state.pageErrors);
    report.failed_requests.push(...state.failedRequests);
    await context.close();
    if (tempSandboxDir) {
      fs.rmSync(tempSandboxDir, { recursive: true, force: true });
    }
  }
}

export async function runAdvisorAndGlobalCopyAudit(browser, hubUrl, report, helpers, opts = {}) {
  const { context, page, state } = await helpers.createTrackedContext(browser, {
    viewport: { width: 1440, height: 900 },
  });
  try {
    await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
    await helpers.waitSettle(page, 300);

    const auditSurface = async (label, strictCopyBudget = true, scopeSelector = null) => {
      await assertNoHorizontalOverflow(page, label, report);
      const res = await page.evaluate((scopeSel) => {
        const root = scopeSel ? document.querySelector(scopeSel) || document : document;
        const bodyTxt = (scopeSel && root !== document ? root.innerText : document.body?.innerText) || "";
        const hasGarbled =
          /\bundefined\b/i.test(bodyTxt) ||
          /\bNaN\b/.test(bodyTxt) ||
          /\[object Object\]/.test(bodyTxt) ||
          /WORK_PLATFORM:MANAGED/.test(bodyTxt);
        const btnLens = [];
        for (const el of root.querySelectorAll("button, [role='button']")) {
          const r = el.getBoundingClientRect();
          if (r.width <= 0 || r.height <= 0) continue;
          const t = (el.innerText || "").replace(/\s+/g, " ").trim();
          if (t) btnLens.push({ t, len: t.length });
        }
        const longParas = [];
        for (const p of root.querySelectorAll("article p, [data-testid*='card'] p, .card p")) {
          const r = p.getBoundingClientRect();
          if (r.width <= 0 || r.height <= 0) continue;
          const t = (p.innerText || "").trim();
          if (t.length > 320) longParas.push(t.length);
        }
        const sorted = btnLens.map((b) => b.len).sort((a, b) => a - b);
        return {
          bodyTxt: bodyTxt.slice(0, 600),
          hasGarbled,
          maxBtn: sorted.length ? sorted[sorted.length - 1] : 0,
          medianBtn: sorted.length ? sorted[Math.floor(sorted.length / 2)] : 0,
          longParaCount: longParas.length,
        };
      }, scopeSelector);

      if (res.hasGarbled) {
        throw new Error(`Garbled token found on ${label}`);
      }
      if (strictCopyBudget) {
        if (res.maxBtn > 48) {
          throw new Error(`Button label > 48 chars (${res.maxBtn}) on ${label}`);
        }
        if (res.medianBtn > 20) {
          throw new Error(`Median button label > 20 chars (${res.medianBtn}) on ${label}`);
        }
        if (res.longParaCount > 0) {
          throw new Error(`Found ${res.longParaCount} long card paragraphs (>320 chars) on ${label}`);
        }
      }
      return res;
    };

    const sweepAllViewsAndAdvisorSubtabs = async (langTag) => {
      const advisorSnapshots = {};
      const navTids = ["nav-analytics", "nav-board", "nav-ideas", "nav-advisor", "nav-ecpa", "nav-settings"];
      for (const tid of navTids) {
        const btn = await helpers.firstVisible(page.locator(`[data-testid='${tid}']`));
        if (!btn) {
          throw new Error(`Missing topbar tab [data-testid='${tid}'] in ${langTag}`);
        }
        await btn.click();
        await helpers.waitSettle(page, 200);
        await auditSurface(`advisor-audit:${langTag}:${tid}`, tid !== "nav-ecpa");

        if (tid === "nav-advisor") {
          const subTabs = page.locator("[data-testid^='advisor-tab-']");
          const subCount = await subTabs.count();
          if (subCount < 5) {
            throw new Error(`Expected >= 5 advisor-tab-* sub-tabs, found ${subCount}`);
          }
          for (let i = 0; i < subCount; i += 1) {
            const sub = subTabs.nth(i);
            if (!(await sub.isVisible().catch(() => false))) continue;
            const subTid = (await sub.getAttribute("data-testid")) || `sub-${i}`;
            await sub.click();
            await helpers.waitSettle(page, 180);
            if (subTid === "advisor-tab-pipeline") {
              await page
                .locator("[data-testid='workflow-list']")
                .first()
                .waitFor({ state: "visible", timeout: 8000 })
                .catch(() => {});
              await assertNoLegacyPipelineJargon(page, `advisor-audit:${langTag}:${subTid}`);
            }
            const res = await auditSurface(`advisor-audit:${langTag}:${subTid}`, true);
            advisorSnapshots[subTid] = res.bodyTxt;
          }
        }
      }
      return advisorSnapshots;
    };

    const toggleLanguage = async () => {
      let toggle = await helpers.firstVisible(page.locator("[data-testid='lang-toggle']"));
      if (!toggle) {
        await helpers.clickNavMatching(page, [/设置|settings/i], ["nav-settings"]);
        await helpers.waitSettle(page, 180);
        toggle = await helpers.firstVisible(page.locator("[data-testid='lang-toggle']"));
      }
      if (!toggle) {
        throw new Error("Missing [data-testid='lang-toggle']");
      }
      await toggle.click();
      await helpers.waitSettle(page, 200);
    };

    const snap1 = await sweepAllViewsAndAdvisorSubtabs("lang1");
    await toggleLanguage();
    const snap2 = await sweepAllViewsAndAdvisorSubtabs("lang2");
    await toggleLanguage();

    let diffCount = 0;
    for (const k of Object.keys(snap1)) {
      if (snap2[k] && snap1[k] !== snap2[k]) {
        diffCount += 1;
      }
    }
    if (diffCount < 3) {
      throw new Error(`Expected bilingual zh<->en text switch across Advisor sub-tabs, diffCount=${diffCount}`);
    }
    report.actions.advisor_all_subtabs_zh_ok = true;
    report.actions.advisor_all_subtabs_en_ok = true;
    report.actions.bilingual_advisor_switch_ok = true;
    report.actions.legacy_pipeline_jargon_absent = true;
    report.actions.zero_garbled_tokens_verified = true;

    // Audit AdvisorDrawer (Ctrl+J) and QuickIdeaModal (Ctrl+I)
    await page.locator("[data-testid='nav-analytics']").first().click();
    await page.locator("main").first().click({ position: { x: 10, y: 10 } }).catch(() => {});
    await helpers.waitSettle(page, 150);

    await page.keyboard.press("Control+j");
    await page.locator("[data-testid='advisor-drawer']").first().waitFor({ state: "visible", timeout: 4000 });
    await auditSurface("advisor-audit:modal:advisor-drawer", true, "[data-testid='advisor-drawer']");
    await dismissModalWithEscape(page, "[data-testid='advisor-drawer']", 400);

    await page.keyboard.press("Control+i");
    await page.locator("[data-testid='quick-idea-modal']").first().waitFor({ state: "visible", timeout: 4000 });
    await auditSurface("advisor-audit:modal:quick-idea-modal", true, "[data-testid='quick-idea-modal']");
    await dismissModalWithEscape(page, "[data-testid='quick-idea-modal']", 400);
    report.actions.advisor_drawer_and_hud_verified = true;

    // Responsive 960x640 and 390x844 across advisor sub-tabs
    for (const vp of [
      { width: 960, height: 640 },
      { width: 390, height: 844 },
    ]) {
      await page.setViewportSize(vp);
      await helpers.waitSettle(page, 160);
      await sweepAllViewsAndAdvisorSubtabs(`vp-${vp.width}x${vp.height}`);
      if (vp.width === 960) report.actions.advisor_pipeline_responsive_960_ok = true;
      if (vp.width === 390) report.actions.advisor_pipeline_responsive_390_ok = true;
    }

    await maybeSaveScreenshot(page, opts.screenshotDir, "advisor-all-subtabs.png");
    report.views_checked.push("desktop-advisor-all-subtabs");
  } finally {
    report.console_errors.push(...state.consoleErrors);
    report.page_errors.push(...state.pageErrors);
    report.failed_requests.push(...state.failedRequests);
    await context.close();
  }
}
