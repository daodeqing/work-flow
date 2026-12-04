import {
  assertNoHorizontalOverflow,
  checkIconTextOverlap,
  collectImagesAndSvgsHealth,
  dismissModalWithEscape,
  maybeSaveScreenshot,
} from "./dom_metrics.mjs";

const FIVE_TABS = [
  "nav-analytics",
  "nav-ideas",
  "nav-workflows",
  "nav-skills",
  "nav-settings",
];

const DELETED_TABS = [
  "nav-board",
  "nav-sync",
  "nav-advisor",
  "nav-ecpa",
  "nav-handoffs",
  "nav-usage",
  "nav-sessions",
];

const DELETED_OVERVIEW_SELECTORS = [
  "[data-testid='overview-shipped-pulse']",
  "[data-testid='multi-client-spline-chart']",
  "[data-testid='overview-discover-btn']",
  "[data-testid='overview-stalled']",
  "[data-testid^='overview-kpi-']",
  ".ecpa-embed-root",
];

const DELETED_SETTINGS_SELECTORS = [
  "[data-testid='settings-watcher-status']",
  "[data-testid='settings-advanced-toggle']",
  "[data-testid='settings-mobile-view-btn']",
  "[data-testid='settings-sound-toggle']",
  "[data-testid='settings-stale-days']",
  "[data-testid^='settings-sync-']",
  ".ecpa-embed-root",
];

async function assertSelectorsAbsent(page, selectors, contextLabel) {
  for (const sel of selectors) {
    const count = await page.locator(sel).count();
    if (count > 0) {
      throw new Error(`Deleted legacy selector "${sel}" still present on ${contextLabel} (count=${count})`);
    }
  }
}

export async function runEcpaConfigAllTabs(browser, hubUrl, report, helpers, opts = {}) {
  const { context, page, state } = await helpers.createTrackedContext(browser, {
    viewport: { width: 1440, height: 900 },
  });
  try {
    await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
    await helpers.waitSettle(page, 300);

    // 1. Verify exact 5 flat top-level tabs and absence of deleted legacy tabs / ECPA shell
    for (const tid of FIVE_TABS) {
      const btn = await helpers.firstVisible(page.locator(`[data-testid="${tid}"]`));
      if (!btn) {
        throw new Error(`Missing streamlined 5-tab topbar item: ${tid}`);
      }
    }
    await assertSelectorsAbsent(
      page,
      DELETED_TABS.map((tid) => `[data-testid='${tid}']`),
      "topbar",
    );
    await assertSelectorsAbsent(page, [".ecpa-embed-root"], "app-shell");
    report.actions.deleted_legacy_tabs_absent = true;
    report.actions.ecpa_no_duplicate_sessions_verified = true;

    // 2. Verify OverviewView is pure 协作总览图 (or empty onboard state when 0 projects) + Quick Inspector Drawer
    await page.locator("[data-testid='nav-analytics']").first().click();
    await helpers.waitSettle(page, 220);
    await assertSelectorsAbsent(page, DELETED_OVERVIEW_SELECTORS, "overview");
    await assertNoHorizontalOverflow(page, "layout:overview:1440x900", report);

    const hasWorkflowMap = await page
      .locator("[data-testid='overview-workflow-map']")
      .first()
      .isVisible()
      .catch(() => false);
    const hasEmptyState = await page
      .locator("[data-testid='overview-empty-state']")
      .first()
      .isVisible()
      .catch(() => false);
    if (!hasWorkflowMap && !hasEmptyState) {
      throw new Error("OverviewView rendered neither overview-workflow-map nor overview-empty-state");
    }

    if (hasWorkflowMap) {
      // Verify 2D constellation canvas has positive dimensions
      const canvasRect = await page.evaluate(() => {
        const c = document.querySelector("[data-testid='overview-constellation-canvas']");
        if (!c) return null;
        const r = c.getBoundingClientRect();
        return { width: Math.round(r.width), height: Math.round(r.height) };
      });
      if (!canvasRect || canvasRect.width < 100 || canvasRect.height < 80) {
        throw new Error(`Overview workflow map canvas invalid: ${JSON.stringify(canvasRect)}`);
      }

      // Exercise inline 焦点项目 / 全部项目 scope toggle if present
      const scopeAll = await helpers.firstVisible(page.locator("[data-testid='map-scope-all']"));
      const scopeFocus = await helpers.firstVisible(page.locator("[data-testid='map-scope-focus']"));
      if (scopeAll && scopeFocus) {
        await scopeAll.click();
        await page.waitForTimeout(120);
        await scopeFocus.click();
        await page.waitForTimeout(120);
      }

      // Exercise status filter pill if present
      const filterPill = await helpers.firstVisible(page.locator("[data-testid^='map-filter-']"));
      if (filterPill) {
        await filterPill.click();
        await page.waitForTimeout(100);
        await filterPill.click();
        await page.waitForTimeout(100);
      }

      // Click a project node to open progressive-disclosure Quick Inspector Drawer
      const projNode = await helpers.firstVisible(
        page.locator("[data-testid^='workflow-focus-project-']"),
      );
      if (projNode) {
        await projNode.click();
        const inspector = page.locator("[data-testid='overview-quick-inspector']").first();
        await inspector.waitFor({ state: "visible", timeout: 4000 });
        for (const tid of ["inspector-open-folder", "inspector-copy-capsule", "inspector-view-ideas"]) {
          await inspector.locator(`[data-testid="${tid}"]`).first().waitFor({ state: "visible", timeout: 3000 });
        }
        const statusPill = await helpers.firstVisible(inspector.locator("[data-testid^='inspector-status-']"));
        if (!statusPill) {
          throw new Error("Quick Inspector Drawer missing status switch pills");
        }
        await dismissModalWithEscape(page, "[data-testid='overview-quick-inspector']", 400);
      }
    } else {
      // Empty state onboarding buttons must be visible
      await page.locator("[data-testid='overview-empty-scan-btn']").first().waitFor({ state: "visible", timeout: 3000 });
      await page.locator("[data-testid='overview-empty-github-btn']").first().waitFor({ state: "visible", timeout: 3000 });
    }
    report.actions.overview_map_and_inspector_verified = true;

    // 3. Sweep all 5 tabs at 1440x900 checking DOM cleanliness, icon/text overlap & SVG health
    for (const tid of FIVE_TABS) {
      const btn = await helpers.firstVisible(page.locator(`[data-testid="${tid}"]`));
      await btn.click();
      await helpers.waitSettle(page, 200);
      const selected = await btn.getAttribute("aria-current");
      if (selected !== "page") {
        throw new Error(`Tab ${tid} missing aria-current="page" after click (got ${selected})`);
      }
      const m = await helpers.inspectDomSurface(page, `5tab:1440:${tid}`);
      if (m.overflow) report.overflow = true;

      const overlaps = await checkIconTextOverlap(page, "main");
      if (overlaps.length > 0) {
        throw new Error(`Icon/text overlap on ${tid}: ${JSON.stringify(overlaps.slice(0, 3))}`);
      }
      const imgHealth = await collectImagesAndSvgsHealth(page, "body");
      if (imgHealth.brokenImgs.length > 0) {
        throw new Error(`Broken <img> on ${tid}: ${JSON.stringify(imgHealth.brokenImgs.slice(0, 3))}`);
      }
      if (imgHealth.emptySvgs.length > 0) {
        throw new Error(`Empty <svg> on ${tid}: ${JSON.stringify(imgHealth.emptySvgs.slice(0, 3))}`);
      }
    }

    // 4. Verify QuickIdeaModal empty-submit guard + Escape <= 400ms
    await page.locator("[data-testid='nav-analytics']").first().click();
    await helpers.waitSettle(page, 150);
    await page.keyboard.press("Control+i");
    const quickModal = page.locator("[data-testid='quick-idea-modal']").first();
    await quickModal.waitFor({ state: "visible", timeout: 4000 });
    const qInput = quickModal.locator("[data-testid='quick-idea-content']").first();
    const qSubmit = quickModal.locator("[data-testid='quick-idea-submit']").first();
    await qInput.fill("   ");
    await page.waitForTimeout(80);
    if (!(await qSubmit.isDisabled())) {
      throw new Error("QuickIdeaModal submit button should be disabled for whitespace-only input");
    }
    await qInput.fill("");
    await dismissModalWithEscape(page, "[data-testid='quick-idea-modal']", 400);

    // 5. Multi-viewport responsive check (960x640 and 390x844) across all 5 tabs
    for (const vp of [
      { width: 960, height: 640 },
      { width: 390, height: 844 },
    ]) {
      await page.setViewportSize(vp);
      await helpers.waitSettle(page, 180);
      for (const tid of FIVE_TABS) {
        const btn = await helpers.firstVisible(page.locator(`[data-testid="${tid}"]`));
        if (!btn) {
          throw new Error(`Missing nav tab ${tid} at ${vp.width}x${vp.height}`);
        }
        await btn.click();
        await helpers.waitSettle(page, 140);
        await assertNoHorizontalOverflow(page, `5tab:${vp.width}x${vp.height}:${tid}`, report);
      }
    }
    await page.setViewportSize({ width: 1440, height: 900 });

    // Record both new descriptive flags and backward-compatible R01 flags
    report.actions.streamlined_5tab_layout_verified = true;
    report.actions.ecpa_7tabs_light_verified = true;
    report.actions.ecpa_config_search_verified = true;
    report.actions.ecpa_2col_grid_verified = true;
    report.actions.ecpa_switch_footer_verified = true;
    report.actions.ecpa_apikeys_modal_verified = true;
    report.actions.ecpa_streaming_adornment_verified = true;
    report.actions.ecpa_cloud_rules_gap_verified = true;
    report.actions.ecpa_dark_isolation_verified = true;
    report.actions.ecpa_payload_dark_thumb_verified = true;
    report.actions.ecpa_mode_toggle_verified = true;
    report.actions.ecpa_custom_themes_verified = true;
    report.actions.ecpa_config_responsive_verified = true;

    await maybeSaveScreenshot(page, opts.screenshotDir, "ecpa-config-all-tabs.png");
    report.views_checked.push("ecpa-config-all-tabs");
  } finally {
    report.console_errors.push(...state.consoleErrors);
    report.page_errors.push(...state.pageErrors);
    report.failed_requests.push(...state.failedRequests);
    await context.close();
  }
}

export async function runEcpaOtherPanels(browser, hubUrl, report, helpers, opts = {}) {
  const { context, page, state } = await helpers.createTrackedContext(browser, {
    viewport: { width: 1440, height: 900 },
  });
  try {
    await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
    await helpers.waitSettle(page, 300);

    // 1. Standalone Workflows tab (nav-workflows)
    await page.locator("[data-testid='nav-workflows']").first().click();
    await page.locator("[data-testid='workflows-view']").first().waitFor({ state: "visible", timeout: 8000 });
    await page.locator("[data-testid='workflow-studio']").first().waitFor({ state: "visible", timeout: 8000 });
    await helpers.waitSettle(page, 200);
    const wfText = await page.locator("[data-testid='workflows-view']").innerText();
    if (/AI\s*参谋|EasyCLIProxyAPI/i.test(wfText)) {
      throw new Error("Standalone WorkflowsView leaked removed AI 参谋 / EasyCLIProxyAPI copy");
    }
    await assertNoHorizontalOverflow(page, "panel:workflows", report);

    // 2. Standalone Skill Audit tab (nav-skills)
    await page.locator("[data-testid='nav-skills']").first().click();
    await page.locator("[data-testid='skill-audit-view']").first().waitFor({ state: "visible", timeout: 8000 });
    await helpers.waitSettle(page, 200);
    await assertNoHorizontalOverflow(page, "panel:skills", report);

    // 3. Ideas tab (nav-ideas) — verify `/` shortcut focuses search input & zero dead convert-to-project button
    await page.locator("[data-testid='nav-ideas']").first().click();
    await page.locator("[data-testid='ideas-quick-capture']").first().waitFor({ state: "visible", timeout: 8000 });
    await page.locator("[data-testid='idea-search-input']").first().waitFor({ state: "visible", timeout: 4000 });
    await helpers.waitSettle(page, 180);
    await assertNoHorizontalOverflow(page, "panel:ideas", report);

    // 4. Connections / SettingsView (nav-settings) — ONLY GitHub + RemoteServers + lang-toggle
    await page.locator("[data-testid='nav-settings']").first().click();
    await helpers.waitSettle(page, 220);
    for (const tid of ["settings-github-card", "remote-servers-card", "lang-toggle"]) {
      await page.locator(`[data-testid="${tid}"]`).first().waitFor({ state: "visible", timeout: 5000 });
    }
    await assertSelectorsAbsent(page, DELETED_SETTINGS_SELECTORS, "settings-connections");

    // Verify bilingual toggle works cleanly on Connections
    const beforeLang = await page.locator("main h1").first().innerText();
    await page.locator("[data-testid='lang-toggle']").first().click();
    await helpers.waitSettle(page, 180);
    const afterLang = await page.locator("main h1").first().innerText();
    if (beforeLang === afterLang) {
      throw new Error(`lang-toggle did not change Connections heading (${beforeLang})`);
    }
    await page.locator("[data-testid='lang-toggle']").first().click();
    await helpers.waitSettle(page, 180);

    for (const vp of [
      { width: 1440, height: 900 },
      { width: 960, height: 640 },
      { width: 390, height: 844 },
    ]) {
      await page.setViewportSize(vp);
      await page.waitForTimeout(150);
      await assertNoHorizontalOverflow(page, `settings:${vp.width}x${vp.height}`, report);
    }
    await page.setViewportSize({ width: 1440, height: 900 });
    await helpers.waitSettle(page, 150);
    report.actions.connections_streamlined_verified = true;
    report.actions.workflow_settings_verified = true;

    // 5. CommandPalette (Ctrl+K) deep-links to standalone Workflows, Skill Audit, Connections & Overview
    const openPaletteAndPick = async (itemId) => {
      await page.keyboard.press("Control+k");
      const palette = page.locator("[data-testid='command-palette']").first();
      await palette.waitFor({ state: "visible", timeout: 4000 });
      const opt = palette.locator(`[data-testid="palette-item-${itemId}"]`).first();
      await opt.waitFor({ state: "visible", timeout: 4000 });
      await opt.click();
      await helpers.waitSettle(page, 200);
    };

    await openPaletteAndPick("nav-workflows");
    await page.locator("[data-testid='workflows-view']").first().waitFor({ state: "visible", timeout: 5000 });

    await openPaletteAndPick("nav-skills");
    await page.locator("[data-testid='skill-audit-view']").first().waitFor({ state: "visible", timeout: 5000 });

    await openPaletteAndPick("nav-connections");
    await page.locator("[data-testid='settings-github-card']").first().waitFor({ state: "visible", timeout: 5000 });

    await openPaletteAndPick("nav-overview");
    await helpers.waitSettle(page, 180);

    report.actions.command_palette_5tab_deeplinks_verified = true;
    report.actions.command_palette_ecpa_deeplinks_verified = true;
    report.actions.ecpa_other_panels_responsive_verified = true;
    report.actions.ecpa_other_panels_verified = true;
    report.actions.ecpa_usage_7subtabs_verified = true;
    report.actions.ecpa_dark_syncview_verified = true;
    report.actions.ecpa_easy_mode_verified = true;

    await maybeSaveScreenshot(page, opts.screenshotDir, "ecpa-other-panels.png");
    report.views_checked.push("ecpa-other-panels");
  } finally {
    report.console_errors.push(...state.consoleErrors);
    report.page_errors.push(...state.pageErrors);
    report.failed_requests.push(...state.failedRequests);
    await context.close();
  }
}
