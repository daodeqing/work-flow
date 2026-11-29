import {
  assertNoHorizontalOverflow,
  checkIconTextOverlap,
  collectImagesAndSvgsHealth,
  dismissModalWithEscape,
  maybeSaveScreenshot,
  rectsOverlap,
} from "./dom_metrics.mjs";

const CONFIG_TABS = [
  "common",
  "connectivity",
  "network",
  "logging",
  "streaming",
  "advanced",
  "payload",
];

const USAGE_SUBTABS = [
  "overview",
  "live-routing",
  "analysis",
  "events",
  "pricing",
  "agent-usage",
  "data-management",
];

async function waitEcpaReady(page, helpers) {
  const ecpaRoot = await helpers.openEcpaWorkspace(page);
  await ecpaRoot
    .locator(".ecpa-embed-loading")
    .waitFor({ state: "detached", timeout: 15000 })
    .catch(() => {});
  await helpers.waitSettle(page, 250);
  return ecpaRoot;
}

async function setEcpaTheme(page, ecpaRoot, themeId, helpers) {
  const trigger = ecpaRoot.locator(".theme-selector-trigger").first();
  await trigger.waitFor({ state: "visible", timeout: 5000 });
  await trigger.click();
  const card = ecpaRoot.locator(`button.theme-selector-card[data-theme-id="${themeId}"]`).first();
  await card.waitFor({ state: "visible", timeout: 5000 });
  await card.click();
  await page.waitForFunction(
    (expectedId) => {
      const root = document.querySelector(".ecpa-embed-root");
      return root && root.getAttribute("data-theme-id") === expectedId;
    },
    themeId,
    { timeout: 5000 },
  );
  await page.keyboard.press("Escape");
  await ecpaRoot
    .locator(".theme-selector-menu")
    .waitFor({ state: "hidden", timeout: 1500 })
    .catch(() => {});
  await helpers.waitSettle(page, 180);
}

async function verifySectionCardsLayout(page, label) {
  const res = await page.evaluate(() => {
    const panel = document.querySelector("#mock-config-section-panel");
    if (!panel) return { ok: false, reason: "missing #mock-config-section-panel" };
    const cards = Array.from(panel.querySelectorAll("section")).filter((sec) => {
      const hdr = sec.querySelector(":scope > header");
      return Boolean(hdr);
    });
    if (cards.length === 0) {
      return { ok: false, reason: "no SectionCard <section> with direct <header> found" };
    }
    const card = cards[0];
    const cs = getComputedStyle(card);
    const borderTopWidth = Number.parseFloat(cs.borderTopWidth || "0");
    const borderRadius = Number.parseFloat(cs.borderTopLeftRadius || "0");
    const hdr = card.querySelector(":scope > header");
    const hdrCs = getComputedStyle(hdr);
    const hdrBorderBottom = Number.parseFloat(hdrCs.borderBottomWidth || "0");
    const borderColor = cs.borderTopColor || "";
    return {
      ok:
        borderTopWidth >= 1 &&
        borderRadius >= 10 &&
        hdrBorderBottom >= 1 &&
        borderColor !== "rgba(0, 0, 0, 0)" &&
        borderColor !== "transparent",
      borderTopWidth,
      borderRadius,
      hdrBorderBottom,
      borderColor,
    };
  });
  if (!res.ok) {
    throw new Error(`SectionCard layout check failed on ${label}: ${JSON.stringify(res)}`);
  }
  return res;
}

async function verifySearchGeometry(page, label) {
  const geo = await page.evaluate(() => {
    const input = document.querySelector('.mock-config-toolbar input[role="combobox"]');
    const addon = document.querySelector(".mock-config-toolbar .mock-config-input-addon");
    if (!input || !addon) {
      return { ok: false, reason: "missing ConfigSearch input or addon" };
    }
    const cs = getComputedStyle(input);
    const paddingRight = Number.parseFloat(cs.paddingRight || "0");
    const ir = input.getBoundingClientRect();
    const ar = addon.getBoundingClientRect();
    const textStart = ir.left + Number.parseFloat(cs.paddingLeft || "12");
    return {
      ok:
        paddingRight >= 34 &&
        ar.width > 0 &&
        ar.height > 0 &&
        ar.left >= textStart + 60 &&
        ar.right <= ir.right + 2,
      paddingRight,
      inputWidth: Math.round(ir.width),
      addonLeft: Math.round(ar.left),
      addonRight: Math.round(ar.right),
      inputRight: Math.round(ir.right),
      textStart: Math.round(textStart),
    };
  });
  if (!geo.ok) {
    throw new Error(`ConfigSearch geometry failed on ${label}: ${JSON.stringify(geo)}`);
  }
  return geo;
}

export async function runEcpaConfigAllTabs(browser, hubUrl, report, helpers, opts = {}) {
  const { context, page, state } = await helpers.createTrackedContext(browser, {
    viewport: { width: 1440, height: 900 },
  });
  try {
    await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
    await helpers.waitSettle(page, 300);

    const ecpaRoot = await waitEcpaReady(page, helpers);

    // Check zero duplicate 会话统计 in ECPA sidebar
    const dupTestIdCount = await ecpaRoot.locator("[data-testid='ecpa-nav-sessions']").count();
    const dupTextCount = await ecpaRoot
      .locator("aside button, aside a, nav button, nav a")
      .filter({ hasText: /会话统计/i })
      .count();
    if (dupTestIdCount > 0 || dupTextCount > 0) {
      throw new Error(
        `Duplicate 会话统计 found in ECPA sidebar (testid=${dupTestIdCount}, text=${dupTextCount})`,
      );
    }
    report.actions.ecpa_no_duplicate_sessions_verified = true;

    // Open ConfigManagementPage
    const cfgNav = await helpers.firstVisible(
      ecpaRoot.locator("[data-testid='ecpa-nav-config-management']"),
    );
    if (!cfgNav) {
      throw new Error("Missing [data-testid='ecpa-nav-config-management'] in ECPA sidebar");
    }
    await cfgNav.click();
    await page
      .locator("section.mock-config-page[data-config-management]")
      .waitFor({ state: "visible", timeout: 10000 });
    await helpers.waitSettle(page, 250);

    // Ensure Light mode first
    await setEcpaTheme(page, ecpaRoot, "light", helpers);

    // Verify header flex & non-overlap
    const hdr = await page.evaluate(() => {
      const header = document.querySelector("header.mock-config-header");
      if (!header) return { ok: false, reason: "missing header.mock-config-header" };
      const cs = getComputedStyle(header);
      const h1 = header.querySelector("h1");
      const btn = header.querySelector("button");
      if (!h1 || !btn) return { ok: false, reason: "missing header h1 or button" };
      const hr = h1.getBoundingClientRect();
      const br = btn.getBoundingClientRect();
      const ox = Math.min(hr.right, br.right) - Math.max(hr.left, br.left);
      const oy = Math.min(hr.bottom, br.bottom) - Math.max(hr.top, br.top);
      return {
        ok: cs.display === "flex" && !(ox > 1 && oy > 1),
        display: cs.display,
        overlap: ox > 1 && oy > 1,
      };
    });
    if (!hdr.ok) {
      throw new Error(`ConfigManagement header invalid: ${JSON.stringify(hdr)}`);
    }

    // Search geometry & boundary queries
    await verifySearchGeometry(page, "light-1440");
    const searchInput = page.locator('.mock-config-toolbar input[role="combobox"]').first();

    // Empty / nonexistent query
    await searchInput.fill("nonexistent_xyz_key_999");
    await page.waitForTimeout(150);
    const noneOptions = await page.locator('.mock-config-toolbar [role="listbox"] [role="option"]').count();
    if (noneOptions !== 0) {
      throw new Error(`Expected 0 search options for nonexistent query, got ${noneOptions}`);
    }

    // Long query check (does not overlap right-side search addon)
    await searchInput.fill("very_long_config_search_query_without_breaking_addon_layout_padding_012345");
    await page.waitForTimeout(120);
    await verifySearchGeometry(page, "long-query-1440");

    // Matching query "port" -> click option -> jumps to #cfg-field-port
    await searchInput.fill("port");
    await page
      .locator('.mock-config-toolbar [role="listbox"] [role="option"]')
      .first()
      .waitFor({ state: "visible", timeout: 4000 });
    const portOpt = page
      .locator('.mock-config-toolbar [role="listbox"] [role="option"]')
      .filter({ hasText: /接入与认证|Connectivity/i })
      .filter({ hasText: /端口|Port/i })
      .first();
    await portOpt.click();
    await page.locator("#cfg-field-port").waitFor({ state: "visible", timeout: 4000 });
    await searchInput.fill("");
    await page.keyboard.press("Escape").catch(() => {});
    report.actions.ecpa_config_search_verified = true;

    // Mode toggle round-trip (可视化 <-> 源码)
    const modeBtns = page.locator(".mock-config-modes[role='group'] button[aria-pressed]");
    if ((await modeBtns.count()) < 2) {
      throw new Error("Missing Visual/Source mode buttons in .mock-config-modes");
    }
    await modeBtns.nth(1).click();
    await page.locator(".cm-editor, textarea").first().waitFor({ state: "visible", timeout: 5000 });
    await modeBtns.nth(0).click();
    await page.locator("#mock-config-section-panel").waitFor({ state: "visible", timeout: 5000 });
    report.actions.ecpa_mode_toggle_verified = true;

    // Inspect all 7 tabs in Light mode
    for (const tabId of CONFIG_TABS) {
      const tabBtn = page.locator(`#mock-config-tab-${tabId}`);
      await tabBtn.waitFor({ state: "visible", timeout: 5000 });
      await tabBtn.click();
      await helpers.waitSettle(page, 180);

      const selected = await tabBtn.getAttribute("aria-selected");
      const labelledBy = await page.locator("#mock-config-section-panel").getAttribute("aria-labelledby");
      if (selected !== "true" || labelledBy !== `mock-config-tab-${tabId}`) {
        throw new Error(
          `Tab ${tabId} aria mismatch: selected=${selected}, labelledby=${labelledBy}`,
        );
      }

      await verifySectionCardsLayout(page, `light:${tabId}`);
      const m = await helpers.inspectDomSurface(page, `ecpa-config:light:${tabId}`);
      if (m.overflow) report.overflow = true;

      const overlaps = await checkIconTextOverlap(page, "section.mock-config-page");
      if (overlaps.length > 0) {
        throw new Error(`Icon/text overlap on light:${tabId}: ${JSON.stringify(overlaps.slice(0, 3))}`);
      }

      if (tabId === "common") {
        // 2-column SettingList grid at 1440x900
        const gridRes = await page.evaluate(() => {
          const hostRow = document.querySelector("#cfg-field-host");
          if (!hostRow || !hostRow.parentElement) {
            return { ok: false, reason: "missing #cfg-field-host" };
          }
          const grid = hostRow.parentElement;
          const cs = getComputedStyle(grid);
          const cols = cs.gridTemplateColumns.trim().split(/\s+/).filter(Boolean);
          const children = Array.from(grid.children).filter(
            (el) => el.getBoundingClientRect().height > 0,
          );
          let overlapFound = false;
          if (children.length >= 2) {
            const r0 = children[0].getBoundingClientRect();
            const r1 = children[1].getBoundingClientRect();
            const ox = Math.min(r0.right, r1.right) - Math.max(r0.left, r1.left);
            const oy = Math.min(r0.bottom, r1.bottom) - Math.max(r0.top, r1.top);
            if (ox > 1 && oy > 1) overlapFound = true;
          }
          return {
            ok: cs.display === "grid" && cols.length === 2 && !overlapFound,
            display: cs.display,
            cols: cols.length,
            overlapFound,
          };
        });
        if (!gridRes.ok) {
          throw new Error(`2-col SettingList check failed: ${JSON.stringify(gridRes)}`);
        }
        report.actions.ecpa_2col_grid_verified = true;

        // Toggle #cfg-field-debug switch & verify footer actions appear then discard
        const debugSwitch = page.locator("#cfg-field-debug input[role='switch']").first();
        await debugSwitch.waitFor({ state: "visible", timeout: 4000 });
        const swRect = await debugSwitch.boundingBox();
        if (!swRect || swRect.width < 24 || swRect.height < 14) {
          throw new Error(`Switch #cfg-field-debug dimensions invalid: ${JSON.stringify(swRect)}`);
        }
        const beforeChecked = await debugSwitch.getAttribute("aria-checked");
        await debugSwitch.click();
        await page.waitForTimeout(120);
        const afterChecked = await debugSwitch.getAttribute("aria-checked");
        if (beforeChecked === afterChecked) {
          throw new Error("Switch #cfg-field-debug did not toggle aria-checked");
        }
        await page
          .locator(".mock-config-footer .mock-config-actions button")
          .first()
          .waitFor({ state: "visible", timeout: 3000 });
        const discardBtn = page
          .locator(".mock-config-footer .mock-config-actions button")
          .filter({ hasText: /放弃|discard/i })
          .first();
        await discardBtn.waitFor({ state: "visible", timeout: 3000 });
        await discardBtn.click();
        const confirmBtn = page
          .locator(".app-confirm-dialog button.danger-button, .app-confirm-dialog button.primary-button")
          .last();
        await confirmBtn.waitFor({ state: "visible", timeout: 3000 });
        await confirmBtn.click();
        await page
          .locator(".app-confirm-backdrop")
          .waitFor({ state: "hidden", timeout: 3000 });
        await page.waitForTimeout(120);
        report.actions.ecpa_switch_footer_verified = true;

        // API Keys editor + modal open + empty submit validation + Escape (<=400ms)
        const apiField = page.locator("#cfg-field-apiKeys");
        await apiField.waitFor({ state: "visible", timeout: 4000 });
        const addKeyBtn = apiField.locator("button.mock-config-small-button").first();
        await addKeyBtn.click();
        const keyDialog = page.locator("section.mock-config-form-dialog[role='dialog']").first();
        await keyDialog.waitFor({ state: "visible", timeout: 4000 });
        // Submit empty form to confirm clean inline .error-box validation without crash
        const submitBtn = keyDialog.locator("button[type='submit'], button.primary-button").last();
        await submitBtn.waitFor({ state: "visible", timeout: 3000 });
        await submitBtn.click();
        const errBox = keyDialog.locator(".error-box").first();
        await errBox.waitFor({ state: "visible", timeout: 3000 });
        const errText = ((await errBox.innerText()) || "").trim();
        if (!errText) {
          throw new Error("ApiKeysCardEditor empty submit displayed an empty .error-box");
        }
        await dismissModalWithEscape(page, "section.mock-config-form-dialog[role='dialog']", 400);
        report.actions.ecpa_apikeys_modal_verified = true;
      }

      if (tabId === "streaming") {
        const keepalive = await page.evaluate(() => {
          const inp = document.querySelector("#cfg-field-streamingKeepaliveSeconds input.input");
          if (!inp) return { ok: false, reason: "missing streamingKeepaliveSeconds input" };
          const pr = Number.parseFloat(getComputedStyle(inp).paddingRight || "0");
          return { ok: pr >= 56, paddingRight: pr };
        });
        if (!keepalive.ok) {
          throw new Error(`Streaming keepalive paddingRight check failed: ${JSON.stringify(keepalive)}`);
        }
        report.actions.ecpa_streaming_adornment_verified = true;
      }

      if (tabId === "advanced") {
        const cloudGap = await page.evaluate(() => {
          const panel = document.querySelector("#mock-config-section-panel");
          if (!panel) return { ok: false, reason: "missing panel" };
          const btn = panel.querySelector(":scope > button.compact-button");
          const card = panel.querySelector(":scope > section");
          if (!btn || !card) {
            return { ok: false, reason: "missing cloud-rules button or SectionCard" };
          }
          const br = btn.getBoundingClientRect();
          const cr = card.getBoundingClientRect();
          const gap = cr.top - br.bottom;
          return { ok: gap >= 12, gap: Math.round(gap) };
        });
        if (!cloudGap.ok) {
          throw new Error(`Advanced cloud-rules gap check failed: ${JSON.stringify(cloudGap)}`);
        }
        report.actions.ecpa_cloud_rules_gap_verified = true;
      }
    }
    report.actions.ecpa_7tabs_light_verified = true;

    // Switch ECPA to Dark mode & verify theme isolation + 7 tabs + PayloadReplaceRulesEditor
    await setEcpaTheme(page, ecpaRoot, "dark", helpers);
    const isolation = await page.evaluate(() => {
      const root = document.querySelector(".ecpa-embed-root");
      const bodyBg = getComputedStyle(document.body).backgroundColor;
      const ecpaBg = root ? getComputedStyle(root).backgroundColor : "";
      return {
        ecpaTheme: root?.getAttribute("data-theme") || "",
        bodyBg,
        ecpaBg,
        isolated: root?.getAttribute("data-theme") === "dark" && bodyBg !== ecpaBg,
      };
    });
    if (!isolation.isolated) {
      throw new Error(`Dark theme isolation failed: ${JSON.stringify(isolation)}`);
    }
    report.actions.ecpa_dark_isolation_verified = true;

    for (const tabId of CONFIG_TABS) {
      await page.locator(`#mock-config-tab-${tabId}`).click();
      await helpers.waitSettle(page, 140);
      await verifySectionCardsLayout(page, `dark:${tabId}`);
      await assertNoHorizontalOverflow(page, `ecpa-config:dark:${tabId}`, report);
    }

    // PayloadReplaceRulesEditor dark segmented thumb contrast, <details> collapse/expand & RowTools delete
    await page.locator("#mock-config-tab-payload").click();
    await helpers.waitSettle(page, 150);
    const replaceDetails = page.locator("#cfg-field-payloadReplaceRules details").first();
    await replaceDetails.waitFor({ state: "visible", timeout: 4000 });
    const summaryLoc = replaceDetails.locator("summary").first();
    const isOpen = await replaceDetails.getAttribute("open");
    if (isOpen === null) {
      await summaryLoc.click();
      await page.waitForTimeout(150);
    }
    // Verify <details> collapse and re-expand toggle when valid/clean
    const initialRulesCount = await replaceDetails.locator('[role="radiogroup"][data-side]').count();
    if (initialRulesCount === 0) {
      await summaryLoc.click();
      await page.waitForTimeout(120);
      if ((await replaceDetails.getAttribute("open")) !== null) {
        throw new Error("PayloadReplaceRulesEditor <details> failed to collapse on summary click");
      }
      await summaryLoc.click();
      await page.waitForTimeout(120);
      if ((await replaceDetails.getAttribute("open")) === null) {
        throw new Error("PayloadReplaceRulesEditor <details> failed to re-expand on summary click");
      }
    }
    const addRuleBtn = replaceDetails
      .locator("button")
      .filter({ hasText: /添加规则|Add rule/i })
      .first();
    await addRuleBtn.waitFor({ state: "visible", timeout: 3000 });
    await addRuleBtn.click();
    await page.waitForTimeout(150);
    const afterAddCount = await replaceDetails.locator('[role="radiogroup"][data-side]').count();
    if (afterAddCount !== initialRulesCount + 1) {
      throw new Error(
        `PayloadReplaceRulesEditor failed to add rule (expected ${initialRulesCount + 1}, got ${afterAddCount})`,
      );
    }
    const thumbCheck = await page.evaluate(() => {
      const group = document.querySelector(
        '#cfg-field-payloadReplaceRules [role="radiogroup"][data-side]',
      );
      if (!group) return { ok: false, reason: "missing segmented radiogroup" };
      const thumb = group.querySelector(':scope > span[aria-hidden="true"]');
      if (!thumb) return { ok: false, reason: "missing segmented thumb span" };
      const trackBg = getComputedStyle(group).backgroundColor;
      const thumbBg = getComputedStyle(thumb).backgroundColor;
      const thumbBox = thumb.getBoundingClientRect();
      return {
        ok:
          thumbBox.width > 10 &&
          thumbBox.height > 10 &&
          thumbBg !== "rgba(0, 0, 0, 0)" &&
          thumbBg !== "transparent" &&
          thumbBg !== trackBg,
        trackBg,
        thumbBg,
      };
    });
    if (!thumbCheck.ok) {
      throw new Error(`PayloadReplaceRulesEditor dark thumb check failed: ${JSON.stringify(thumbCheck)}`);
    }

    // Verify RowTools delete button removes the newly added rule
    const lastRuleRemoveBtn = replaceDetails
      .locator("ol")
      .first()
      .locator(":scope > li")
      .last()
      .locator(":scope > header button")
      .last();
    await lastRuleRemoveBtn.waitFor({ state: "visible", timeout: 3000 });
    await lastRuleRemoveBtn.click();
    await page.waitForTimeout(150);
    const afterDeleteCount = await replaceDetails.locator('[role="radiogroup"][data-side]').count();
    if (afterDeleteCount !== initialRulesCount) {
      throw new Error(
        `PayloadReplaceRulesEditor RowTools delete failed (expected ${initialRulesCount}, got ${afterDeleteCount})`,
      );
    }
    // Verify <details> collapse/expand now that invalid empty rule is removed
    await summaryLoc.click();
    await page.waitForTimeout(120);
    if ((await replaceDetails.getAttribute("open")) !== null) {
      throw new Error("PayloadReplaceRulesEditor <details> did not collapse after RowTools delete");
    }
    await summaryLoc.click();
    await page.waitForTimeout(120);
    if ((await replaceDetails.getAttribute("open")) === null) {
      throw new Error("PayloadReplaceRulesEditor <details> did not expand on second toggle");
    }

    // Add one rule again so dirty footer discard+confirm flow runs unconditionally
    await addRuleBtn.click();
    await page.waitForTimeout(120);
    report.actions.ecpa_payload_dark_thumb_verified = true;

    // Discard edits & test custom themes (midnight, sakura)
    const discardBtn = page
      .locator(".mock-config-footer .mock-config-actions button")
      .filter({ hasText: /放弃|discard/i })
      .first();
    await discardBtn.waitFor({ state: "visible", timeout: 3000 });
    await discardBtn.click();
    const confirmBtn = page
      .locator(".app-confirm-dialog button.danger-button, .app-confirm-dialog button.primary-button")
      .last();
    await confirmBtn.waitFor({ state: "visible", timeout: 3000 });
    await confirmBtn.click();
    await page
      .locator(".app-confirm-backdrop")
      .waitFor({ state: "hidden", timeout: 3000 });
    await page.waitForTimeout(120);
    for (const tid of ["midnight-dark", "sakura-light", "light"]) {
      await setEcpaTheme(page, ecpaRoot, tid, helpers);
    }
    report.actions.ecpa_custom_themes_verified = true;

    // Multi-viewport overflow check on all 7 tabs at 960x640 and 390x844
    for (const vp of [
      { width: 960, height: 640 },
      { width: 390, height: 844 },
    ]) {
      await page.setViewportSize(vp);
      await helpers.waitSettle(page, 200);
      for (const tabId of CONFIG_TABS) {
        await page.locator(`#mock-config-tab-${tabId}`).click();
        await page.waitForTimeout(110);
        await assertNoHorizontalOverflow(page, `ecpa-config:${vp.width}x${vp.height}:${tabId}`, report);
      }
    }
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

    const ecpaRoot = await waitEcpaReady(page, helpers);
    await setEcpaTheme(page, ecpaRoot, "light", helpers);

    const ecpaNavIds = [
      "ecpa-nav-home",
      "ecpa-nav-api",
      "ecpa-nav-oauth",
      "ecpa-nav-quota",
      "ecpa-nav-routing",
      "ecpa-nav-agents",
      "ecpa-nav-usage-records",
      "ecpa-nav-config",
      "ecpa-nav-versions",
      "ecpa-nav-plugins",
      "ecpa-nav-mcp-skills",
    ];

    for (const navId of ecpaNavIds) {
      const navBtn = await helpers.firstVisible(ecpaRoot.locator(`[data-testid="${navId}"]`));
      if (!navBtn) {
        throw new Error(`Missing ECPA sidebar nav item: ${navId}`);
      }
      await navBtn.click();
      await helpers.waitSettle(page, 200);
      const m = await helpers.inspectDomSurface(page, `ecpa:${navId}`);
      if (m.overflow) report.overflow = true;

      const overlaps = await checkIconTextOverlap(page, ".ecpa-embed-root");
      if (overlaps.length > 0) {
        throw new Error(`Icon/text overlap on ${navId}: ${JSON.stringify(overlaps.slice(0, 3))}`);
      }
      const imgHealth = await collectImagesAndSvgsHealth(page, ".ecpa-embed-root");
      if (imgHealth.brokenImgs.length > 0) {
        throw new Error(`Broken <img> on ${navId}: ${JSON.stringify(imgHealth.brokenImgs.slice(0, 3))}`);
      }
      if (imgHealth.emptySvgs.length > 0) {
        throw new Error(`Empty <svg> on ${navId}: ${JSON.stringify(imgHealth.emptySvgs.slice(0, 3))}`);
      }

      if (navId === "ecpa-nav-usage-records") {
        for (const sub of USAGE_SUBTABS) {
          const tab = page.locator(`#usage-tab-${sub}`).first();
          await tab.waitFor({ state: "visible", timeout: 4000 });
          await tab.click();
          await page.waitForTimeout(140);
          const active = await page
            .locator("section.usage-records-page")
            .getAttribute("data-active-tab");
          if (active !== sub) {
            throw new Error(`UsageRecordsPage expected data-active-tab=${sub}, got ${active}`);
          }
          await assertNoHorizontalOverflow(page, `ecpa-usage:${sub}`, report);
        }
        report.actions.ecpa_usage_7subtabs_verified = true;
      }

      if (navId === "ecpa-nav-plugins") {
        for (const ptab of ["installed", "store", "ecpa", "settings"]) {
          const btn = page.locator(`#plugin-tab-${ptab}`).first();
          await btn.waitFor({ state: "visible", timeout: 5000 });
          await btn.click();
          await page.waitForTimeout(120);
          await assertNoHorizontalOverflow(page, `ecpa-plugins:${ptab}`, report);
        }
      }

      if (navId === "ecpa-nav-mcp-skills") {
        const ecpaSub = page.locator("[data-testid='ecpa-mcp-subtab-ecpa']").first();
        await ecpaSub.waitFor({ state: "visible", timeout: 4000 });
        await ecpaSub.click();
        await page.waitForTimeout(150);
        const srvTab = page.locator("#mcp-subpage-tab-servers").first();
        const sklTab = page.locator("#mcp-subpage-tab-skills").first();
        await srvTab.waitFor({ state: "visible", timeout: 4000 });
        await srvTab.click();
        await sklTab.waitFor({ state: "visible", timeout: 4000 });
        await sklTab.click();

        const wfSub = page.locator("[data-testid='ecpa-mcp-subtab-workflow']").first();
        await wfSub.waitFor({ state: "visible", timeout: 4000 });
        await wfSub.click();
        await page
          .locator("[data-testid='ecpa-workflow-skills-slot']")
          .waitFor({ state: "visible", timeout: 6000 });
        await helpers.waitSettle(page, 200);
        await assertNoHorizontalOverflow(page, "ecpa-mcp-workflow-light", report);

        // Switch ECPA to Dark mode and verify .wf-embedded-dark SyncView
        await setEcpaTheme(page, ecpaRoot, "dark", helpers);
        const darkSync = await page.evaluate(() => {
          const host = document.querySelector(".ecpa-workflow-skills-host .wf-embedded-dark");
          if (!host) return { ok: false, reason: "missing .wf-embedded-dark host" };
          const r = host.getBoundingClientRect();
          const bg = getComputedStyle(host).backgroundColor;
          return {
            ok: r.width > 300 && r.height > 150 && bg !== "rgb(255, 255, 255)",
            width: Math.round(r.width),
            height: Math.round(r.height),
            bg,
          };
        });
        if (!darkSync.ok) {
          throw new Error(`Dark SyncView in ECPA failed: ${JSON.stringify(darkSync)}`);
        }
        report.actions.ecpa_dark_syncview_verified = true;
        await setEcpaTheme(page, ecpaRoot, "light", helpers);
      }
    }

    // EasyModePage open & exit
    const easyBtn = ecpaRoot.locator(".sidebar-easy-entry").first();
    await easyBtn.waitFor({ state: "visible", timeout: 4000 });
    await easyBtn.click();
    await page.locator("section.simple-mode-page").waitFor({ state: "visible", timeout: 5000 });
    await helpers.waitSettle(page, 200);
    await assertNoHorizontalOverflow(page, "ecpa-easy-mode", report);
    const exitBtn = page.locator(".simple-mode-exit-btn").first();
    await exitBtn.waitFor({ state: "visible", timeout: 4000 });
    await exitBtn.click();
    await helpers.waitSettle(page, 200);
    report.actions.ecpa_easy_mode_verified = true;

    // Responsive 960x640 & 390x844 horizontal-overflow sweep across representative other ECPA panels
    const responsiveEcpaPanels = [
      "ecpa-nav-config",
      "ecpa-nav-agents",
      "ecpa-nav-usage-records",
      "ecpa-nav-versions",
    ];
    for (const vp of [
      { width: 960, height: 640 },
      { width: 390, height: 844 },
    ]) {
      await page.setViewportSize(vp);
      await helpers.waitSettle(page, 180);
      for (const navId of responsiveEcpaPanels) {
        const navBtn = await helpers.firstVisible(ecpaRoot.locator(`[data-testid="${navId}"]`));
        if (!navBtn) {
          throw new Error(`Missing ECPA sidebar nav item at ${vp.width}x${vp.height}: ${navId}`);
        }
        await navBtn.click();
        await helpers.waitSettle(page, 160);
        await assertNoHorizontalOverflow(page, `ecpa-other:${vp.width}x${vp.height}:${navId}`, report);
      }
    }
    await page.setViewportSize({ width: 1440, height: 900 });
    await helpers.waitSettle(page, 180);
    report.actions.ecpa_other_panels_responsive_verified = true;
    report.actions.ecpa_other_panels_verified = true;

    // Work Flow SettingsView (nav-settings)
    const settingsBtn = await helpers.firstVisible(page.locator("[data-testid='nav-settings']"));
    if (!settingsBtn) {
      throw new Error("Missing [data-testid='nav-settings']");
    }
    await settingsBtn.click();
    await helpers.waitSettle(page, 250);
    for (const tid of ["settings-github-card", "lang-toggle", "settings-watcher-status", "settings-advanced-toggle"]) {
      await page.locator(`[data-testid="${tid}"]`).first().waitFor({ state: "visible", timeout: 5000 });
    }
    await page.locator("[data-testid='settings-advanced-toggle']").first().click();
    await page.waitForTimeout(180);
    await page.locator("[data-testid='settings-mobile-view-btn']").first().waitFor({ state: "visible", timeout: 4000 });
    for (const vp of [
      { width: 1440, height: 900 },
      { width: 960, height: 640 },
      { width: 390, height: 844 },
    ]) {
      await page.setViewportSize(vp);
      await page.waitForTimeout(160);
      await assertNoHorizontalOverflow(page, `settings:${vp.width}x${vp.height}`, report);
    }
    await page.setViewportSize({ width: 1440, height: 900 });
    await helpers.waitSettle(page, 180);
    report.actions.workflow_settings_verified = true;

    // CommandPalette deep-links: nav-usage -> overview, nav-sessions -> agent-usage, nav-sync -> mcp-skills workflow
    const openPaletteAndPick = async (query, optionPattern) => {
      await page.keyboard.press("Control+k");
      const palette = page.locator("[data-testid='command-palette']").first();
      await palette.waitFor({ state: "visible", timeout: 4000 });
      const input = palette.locator("input").first();
      await input.fill(query);
      await page.waitForTimeout(120);
      const opt = palette.locator("[role='option']").filter({ hasText: optionPattern }).first();
      await opt.waitFor({ state: "visible", timeout: 4000 });
      await opt.click();
      await helpers.waitSettle(page, 250);
    };

    await openPaletteAndPick("nav-usage", /用量统计|Usage/i);
    const usageTab1 = await page.locator("section.usage-records-page").getAttribute("data-active-tab");
    if (usageTab1 !== "overview") {
      throw new Error(`CommandPalette nav-usage expected overview, got ${usageTab1}`);
    }

    await openPaletteAndPick("nav-sessions", /Agent\s*使用记录|Agent\s*Sessions/i);
    const usageTab2 = await page.locator("section.usage-records-page").getAttribute("data-active-tab");
    const agentSel = await page.locator("#usage-tab-agent-usage").getAttribute("aria-selected");
    if (usageTab2 !== "agent-usage" || agentSel !== "true") {
      throw new Error(
        `CommandPalette nav-sessions deep-link failed: activeTab=${usageTab2}, aria-selected=${agentSel}`,
      );
    }

    await openPaletteAndPick("nav-sync", /技能与指令|Skills\s*&\s*Instructions/i);
    await page.locator("[data-testid='ecpa-workflow-skills-slot']").waitFor({ state: "visible", timeout: 5000 });
    report.actions.command_palette_ecpa_deeplinks_verified = true;

    await maybeSaveScreenshot(page, opts.screenshotDir, "ecpa-other-panels.png");
    report.views_checked.push("ecpa-other-panels");
  } finally {
    report.console_errors.push(...state.consoleErrors);
    report.page_errors.push(...state.pageErrors);
    report.failed_requests.push(...state.failedRequests);
    await context.close();
  }
}
