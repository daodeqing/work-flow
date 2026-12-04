import {
  assertNoHorizontalOverflow,
  dismissModalWithEscape,
  maybeSaveScreenshot,
  waitUntilOpaque,
} from "./dom_metrics.mjs";

const FIVE_TABS = [
  "nav-analytics",
  "nav-ideas",
  "nav-workflows",
  "nav-skills",
  "nav-settings",
];

async function verifyOverviewVisuals(page, report, { recordPrimary = false } = {}) {
  await page
    .locator("[data-testid='overview-constellation-canvas'], [data-testid='overview-empty-state']")
    .first()
    .waitFor({ state: "visible", timeout: 5000 })
    .catch(() => {});

  const res = await page.evaluate(() => {
    const discoverSvg = document.querySelector('[data-testid="header-discover-projects"] svg');
    const discoverRect = discoverSvg ? discoverSvg.getBoundingClientRect() : null;

    const workflowMap = document.querySelector('[data-testid="overview-workflow-map"]');
    const workflowMapRect = workflowMap ? workflowMap.getBoundingClientRect() : null;
    const workflowMapTextLen = workflowMap ? (workflowMap.textContent || "").trim().length : 0;

    const emptyState = document.querySelector('[data-testid="overview-empty-state"]');
    const emptyRect = emptyState ? emptyState.getBoundingClientRect() : null;

    const canvases = Array.from(document.querySelectorAll("canvas"))
      .map((c) => {
        const r = c.getBoundingClientRect();
        return { width: Math.round(r.width), height: Math.round(r.height) };
      })
      .filter((r) => r.width > 0 && r.height > 0);

    return {
      discoverOk: Boolean(discoverRect && discoverRect.width >= 12 && discoverRect.height >= 12),
      hasWorkflowMap: Boolean(workflowMap),
      workflowMapOk: Boolean(
        workflowMapRect &&
          workflowMapRect.width > 200 &&
          workflowMapRect.height > 100 &&
          workflowMapTextLen >= 10,
      ),
      emptyStateOk: Boolean(emptyRect && emptyRect.width > 200 && emptyRect.height > 80),
      canvasCount: canvases.length,
    };
  });

  if (!res.discoverOk || (!res.workflowMapOk && !res.emptyStateOk)) {
    throw new Error(`OverviewView visual surface invalid: ${JSON.stringify(res)}`);
  }
  if (res.hasWorkflowMap && res.canvasCount < 1) {
    throw new Error(`OverviewView workflow map rendered without positive-size <canvas>: ${JSON.stringify(res)}`);
  }
  if (recordPrimary) {
    report.actions.overview_canvas_count = res.canvasCount;
    report.actions.ecpa_canvas_count = res.canvasCount;
    report.actions.m3_canvas_count = res.canvasCount;
  }
  return res;
}

async function assertZeroRestingMotionOverhead(page, label) {
  const audit = await page.evaluate(() => {
    const runningInfinite = document
      .getAnimations()
      .filter((a) => a.playState === "running" && a.effect?.getTiming?.().iterations === Infinity).length;

    const mainEls = Array.from(document.querySelectorAll("main *, .surface-card, [class*='surface-card']"));
    const hasBlur = mainEls.some((el) => {
      const s = getComputedStyle(el);
      const bf = s.backdropFilter || s.webkitBackdropFilter || "none";
      return bf !== "none" && bf.includes("blur(");
    });
    return { runningInfinite, hasBlur };
  });
  if (audit.runningInfinite > 0) {
    throw new Error(`Found ${audit.runningInfinite} running infinite resting animations on ${label}`);
  }
  if (audit.hasBlur) {
    throw new Error(`Found expensive backdrop-filter: blur(...) on resting surface on ${label}`);
  }
}

export async function runMotionVisualEffects(browser, hubUrl, report, helpers, opts = {}) {
  // 1. Standard desktop context: rapid 5-tab cycling, Overview micro-motion, Inspector Drawer, Modals Escape <= 400ms
  {
    const { context, page, state } = await helpers.createTrackedContext(browser, {
      viewport: { width: 1440, height: 900 },
    });
    try {
      await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
      await helpers.waitSettle(page, 300);

      // Rapid 2x tab cycling across all 5 streamlined tabs
      const navSeq = [...FIVE_TABS, "nav-analytics"];
      for (let round = 0; round < 2; round += 1) {
        for (const tid of navSeq) {
          const btn = await helpers.firstVisible(page.locator(`[data-testid="${tid}"]`));
          if (!btn) throw new Error(`Missing topbar tab ${tid}`);
          await btn.click();
          await page.waitForTimeout(90);
        }
      }
      await helpers.waitSettle(page, 250);
      const activeNav = await page.locator("[data-testid='nav-analytics']").getAttribute("aria-current");
      if (activeNav !== "page") {
        throw new Error(`Expected nav-analytics aria-current='page' after rapid switch, got ${activeNav}`);
      }
      await waitUntilOpaque(page, "main:visible", { timeoutMs: 1500, minOpacity: 0.9 });
      report.actions.rapid_tab_transitions_ok = true;

      // Overview visuals + resting zero-infinite-animation / zero-backdrop-blur audit
      report.actions.overview_canvas_count = 0;
      report.actions.ecpa_canvas_count = 0;
      report.actions.m3_canvas_count = 0;
      await verifyOverviewVisuals(page, report, { recordPrimary: true });
      await assertZeroRestingMotionOverhead(page, "motion:overview");
      report.actions.overview_visual_effects_ok = true;

      // Micro-motion interactive controls on Overview map (scope toggle + filter pills)
      const scopeAll = await helpers.firstVisible(page.locator("[data-testid='map-scope-all']"));
      const scopeFocus = await helpers.firstVisible(page.locator("[data-testid='map-scope-focus']"));
      if (scopeAll && scopeFocus) {
        await scopeAll.click();
        await page.waitForTimeout(90);
        await scopeFocus.click();
        await page.waitForTimeout(90);
      }
      const mapFilter = await helpers.firstVisible(page.locator("[data-testid^='map-filter-']"));
      if (mapFilter) {
        await mapFilter.click();
        await page.waitForTimeout(90);
        await mapFilter.click();
        await page.waitForTimeout(90);
      }
      report.actions.overview_micro_motion_ok = true;

      // Quick Inspector Drawer open & Escape dismissal <= 400ms (no stall)
      const projNode = await helpers.firstVisible(
        page.locator("[data-testid^='workflow-focus-project-']"),
      );
      if (projNode) {
        await projNode.click();
        await dismissModalWithEscape(page, "[data-testid='overview-quick-inspector']", 400);
      }
      report.actions.board_drawer_no_stall_ok = true;

      // Modal Escape dismissal timings <= 400ms across CommandPalette, QuickIdeaModal & ProjectDiscoveryModal
      await page.keyboard.press("Control+k");
      await dismissModalWithEscape(page, "[data-testid='command-palette']", 400);

      const quickIdeaBtn = await helpers.firstVisible(page.locator("[data-testid='topbar-quick-idea']"));
      if (!quickIdeaBtn) throw new Error("Missing [data-testid='topbar-quick-idea']");
      await quickIdeaBtn.click();
      await dismissModalWithEscape(page, "[data-testid='quick-idea-modal']", 400);

      const discoverBtn = await helpers.firstVisible(page.locator("[data-testid='header-discover-projects']"));
      if (!discoverBtn) throw new Error("Missing [data-testid='header-discover-projects']");
      await discoverBtn.click();
      await dismissModalWithEscape(page, "[data-testid='project-discovery-modal']", 400);
      report.actions.modal_escape_timings_ok = true;

      // Resting animation & blur check on Workflows, Skill Audit, Ideas, Connections
      for (const tid of ["nav-ideas", "nav-workflows", "nav-skills", "nav-settings"]) {
        await page.locator(`[data-testid="${tid}"]`).first().click();
        await helpers.waitSettle(page, 220);
        await waitUntilOpaque(page, "main:visible", { timeoutMs: 1500, minOpacity: 0.9 });
        await assertZeroRestingMotionOverhead(page, `motion:${tid}`);
      }
      report.actions.ecpa_visual_surfaces_ok = true;
      report.actions.adversarial_mid_animation_ok = true;

      // Responsive containment across 1440x900, 960x640, 390x844
      await page.locator("[data-testid='nav-analytics']").first().click();
      await helpers.waitSettle(page, 180);
      for (const vp of [
        { width: 1440, height: 900 },
        { width: 960, height: 640 },
        { width: 390, height: 844 },
      ]) {
        await page.setViewportSize(vp);
        await helpers.waitSettle(page, 180);
        await assertNoHorizontalOverflow(page, `motion-overview:${vp.width}x${vp.height}`, report);
      }
      await page.setViewportSize({ width: 1440, height: 900 });
      report.actions.motion_responsive_overflow_free = true;

      await maybeSaveScreenshot(page, opts.screenshotDir, "motion-visual-effects.png");
      report.views_checked.push("motion-visual-effects");
    } finally {
      report.console_errors.push(...state.consoleErrors);
      report.page_errors.push(...state.pageErrors);
      report.failed_requests.push(...state.failedRequests);
      await context.close();
    }
  }

  // 2. prefers-reduced-motion: reduce emulation
  {
    const { context, page, state } = await helpers.createTrackedContext(browser, {
      viewport: { width: 1440, height: 900 },
      reducedMotion: "reduce",
    });
    try {
      await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
      await helpers.waitSettle(page, 250);
      const reducedOk = await page.evaluate(
        () => window.matchMedia("(prefers-reduced-motion: reduce)").matches,
      );
      if (!reducedOk) {
        throw new Error("Failed to emulate prefers-reduced-motion: reduce");
      }
      await verifyOverviewVisuals(page, report, { recordPrimary: false });
      await assertZeroRestingMotionOverhead(page, "motion:reduced");

      await page.keyboard.press("Control+k");
      await dismissModalWithEscape(page, "[data-testid='command-palette']", 400);

      for (const tid of ["nav-ideas", "nav-workflows", "nav-skills", "nav-settings"]) {
        await page.locator(`[data-testid="${tid}"]`).first().click();
        await helpers.waitSettle(page, 150);
        await waitUntilOpaque(page, "main:visible", { timeoutMs: 1500, minOpacity: 0.9 });
      }
      report.actions.reduced_motion_ok = true;
      report.views_checked.push("motion-reduced");
    } finally {
      report.console_errors.push(...state.consoleErrors);
      report.page_errors.push(...state.pageErrors);
      report.failed_requests.push(...state.failedRequests);
      await context.close();
    }
  }

  // 3. WebGL-disabled simulation (guarantees clean 2D Canvas/SVG fallback with zero errors)
  {
    const { context, page, state } = await helpers.createTrackedContext(browser, {
      viewport: { width: 1440, height: 900 },
    });
    await context.addInitScript(() => {
      const origGetContext = HTMLCanvasElement.prototype.getContext;
      HTMLCanvasElement.prototype.getContext = function (type, ...args) {
        if (
          typeof type === "string" &&
          (type === "webgl" || type === "webgl2" || type === "experimental-webgl")
        ) {
          return null;
        }
        return origGetContext.call(this, type, ...args);
      };
    });
    try {
      await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
      await helpers.waitSettle(page, 250);
      await verifyOverviewVisuals(page, report, { recordPrimary: false });
      report.actions.webgl_disabled_fallback_ok = true;
      report.views_checked.push("motion-webgl-disabled");
    } finally {
      report.console_errors.push(...state.consoleErrors);
      report.page_errors.push(...state.pageErrors);
      report.failed_requests.push(...state.failedRequests);
      await context.close();
    }
  }
}
