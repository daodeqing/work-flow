import {
  assertNoHorizontalOverflow,
  dismissModalWithEscape,
  maybeSaveScreenshot,
  waitUntilOpaque,
} from "./dom_metrics.mjs";

async function waitEcpaReady(page, helpers) {
  const ecpaRoot = await helpers.openEcpaWorkspace(page);
  await ecpaRoot
    .locator(".ecpa-embed-loading")
    .waitFor({ state: "detached", timeout: 15000 })
    .catch(() => {});
  await helpers.waitSettle(page, 240);
  return ecpaRoot;
}

async function verifyOverviewChartsAndLottie(page, report, { recordPrimary = false } = {}) {
  await page.locator("canvas").first().waitFor({ state: "visible", timeout: 4000 }).catch(() => {});
  const res = await page.evaluate(() => {
    const discoverSvg = document.querySelector('[data-testid="header-discover-projects"] svg');
    const discoverRect = discoverSvg ? discoverSvg.getBoundingClientRect() : null;

    const splineSvg = document.querySelector('[data-testid="multi-client-spline-chart"] svg');
    const splineRect = splineSvg ? splineSvg.getBoundingClientRect() : null;
    const splineCubicPaths = splineSvg
      ? Array.from(splineSvg.querySelectorAll("path")).filter((p) =>
          /C/.test(p.getAttribute("d") || ""),
        ).length
      : 0;

    const donutSvg = document.querySelector('svg[viewBox="0 0 184 184"]');
    const donutRect = donutSvg ? donutSvg.getBoundingClientRect() : null;

    const workflowMap = document.querySelector('[data-testid="overview-workflow-map"]');
    const workflowMapRect = workflowMap ? workflowMap.getBoundingClientRect() : null;
    const workflowMapTextLen = workflowMap ? (workflowMap.textContent || "").trim().length : 0;

    const canvases = Array.from(document.querySelectorAll("canvas"))
      .map((c) => {
        const r = c.getBoundingClientRect();
        return { width: Math.round(r.width), height: Math.round(r.height) };
      })
      .filter((r) => r.width > 0 && r.height > 0);

    return {
      discoverOk: Boolean(discoverRect && discoverRect.width >= 12 && discoverRect.height >= 12),
      splineOk: Boolean(
        splineRect && splineRect.width > 120 && splineRect.height >= 180 && splineCubicPaths >= 1,
      ),
      donutOk: Boolean(donutRect && donutRect.width >= 150 && donutRect.height >= 150),
      workflowMapOk: Boolean(
        workflowMapRect &&
          workflowMapRect.width > 200 &&
          workflowMapRect.height > 100 &&
          workflowMapTextLen >= 20,
      ),
      canvasCount: canvases.length,
    };
  });

  if (!res.discoverOk || !res.splineOk || !res.donutOk || !res.workflowMapOk) {
    throw new Error(`OverviewView visual effects invalid: ${JSON.stringify(res)}`);
  }
  if (recordPrimary) {
    report.actions.overview_canvas_count = res.canvasCount;
    report.actions.m3_canvas_count =
      Number(report.actions.overview_canvas_count || 0) +
      Number(report.actions.ecpa_canvas_count || 0);
  }
  return res;
}

async function verifyEcpaVisualSurfaces(page, ecpaRoot, report, { recordPrimary = false } = {}) {
  let totalCanvases = 0;

  // Kernel (首页)
  const homeBtn = await helpersFirstVisible(ecpaRoot, "[data-testid='ecpa-nav-home']");
  if (!homeBtn) {
    throw new Error("Missing or invisible ECPA [data-testid='ecpa-nav-home']");
  }
  await homeBtn.click();
  await page.waitForTimeout(240);
  await ecpaRoot.locator("canvas").first().waitFor({ state: "visible", timeout: 4000 }).catch(() => {});

  const kernelStats = await page.evaluate(() => {
    const cards = Array.from(document.querySelectorAll(".home-stat-card"));
    const positiveCards = cards.filter((el) => {
      const r = el.getBoundingClientRect();
      return r.width > 0 && r.height > 0;
    }).length;
    const routingMap = document.querySelector('[data-testid="routing-map"]');
    const routingEmpty = document.querySelector('[data-testid="routing-empty"]');
    const routingSurface = routingMap || routingEmpty;
    const routingRect = routingSurface ? routingSurface.getBoundingClientRect() : null;
    const routingMapCanvasCount = routingMap
      ? Array.from(routingMap.querySelectorAll("canvas")).filter((c) => {
          const r = c.getBoundingClientRect();
          return r.width > 0 && r.height > 0;
        }).length
      : 0;
    const canvases = Array.from(
      document.querySelectorAll(".ecpa-embed-root canvas"),
    ).filter((c) => {
      const r = c.getBoundingClientRect();
      return r.width > 0 && r.height > 0;
    }).length;
    return {
      positiveCards,
      routingOk: Boolean(routingRect && routingRect.width > 0 && routingRect.height > 0),
      hasRoutingMap: Boolean(routingMap),
      routingMapCanvasCount,
      canvases,
    };
  });
  if (kernelStats.positiveCards < 1 || !kernelStats.routingOk) {
    throw new Error(`ECPA Kernel visual surfaces invalid: ${JSON.stringify(kernelStats)}`);
  }
  if (kernelStats.hasRoutingMap && kernelStats.routingMapCanvasCount < 1) {
    throw new Error(`ECPA [data-testid="routing-map"] rendered without positive-size <canvas>: ${JSON.stringify(kernelStats)}`);
  }
  totalCanvases += kernelStats.canvases;

  // Routing plan Konva canvas on ecpa-nav-routing
  const routingBtn = await helpersFirstVisible(ecpaRoot, "[data-testid='ecpa-nav-routing']");
  if (!routingBtn) {
    throw new Error("Missing or invisible ECPA [data-testid='ecpa-nav-routing']");
  }
  await routingBtn.click();
  await ecpaRoot
    .locator('[data-testid="routing-plan-konva-map"] canvas')
    .first()
    .waitFor({ state: "visible", timeout: 5000 });
  const routingPlanCanvases = await page.evaluate(() =>
    Array.from(document.querySelectorAll('[data-testid="routing-plan-konva-map"] canvas')).filter((c) => {
      const r = c.getBoundingClientRect();
      return r.width > 0 && r.height > 0;
    }).length,
  );
  if (routingPlanCanvases < 1) {
    throw new Error("ECPA ecpa-nav-routing missing positive-size [data-testid='routing-plan-konva-map'] canvas");
  }
  totalCanvases += routingPlanCanvases;

  // UsageRecordsPage: analysis & agent-usage (filter out Lucide header/button icons)
  const usageBtn = await helpersFirstVisible(ecpaRoot, "[data-testid='ecpa-nav-usage-records']");
  if (!usageBtn) {
    throw new Error("Missing or invisible ECPA [data-testid='ecpa-nav-usage-records']");
  }
  await usageBtn.click();
  await page.waitForTimeout(220);

  for (const sub of ["analysis", "agent-usage"]) {
    const tab = page.locator(`#usage-tab-${sub}`).first();
    await tab.waitFor({ state: "visible", timeout: 4000 });
    await tab.click();
    await page.waitForTimeout(240);
    const subMetrics = await page.evaluate(() => {
      const panel = document.querySelector("section.usage-records-page");
      if (!panel) return { ok: false, canvases: 0, chartSvgs: 0 };
      const pr = panel.getBoundingClientRect();
      const chartSvgs = Array.from(panel.querySelectorAll("svg")).filter((svg) => {
        if (svg.classList.contains("lucide")) return false;
        if (svg.closest("button") || svg.closest(".usage-header") || svg.closest(".usage-topbar") || svg.closest(".agent-usage-toolbar")) {
          return false;
        }
        const r = svg.getBoundingClientRect();
        if (r.width <= 0 || r.height <= 0) return false;
        return (
          svg.classList.contains("usage-trend-svg") ||
          svg.classList.contains("usage-activity-svg") ||
          (r.width >= 80 && r.height >= 80)
        );
      }).length;
      const canvases = Array.from(panel.querySelectorAll("canvas")).filter((c) => {
        const r = c.getBoundingClientRect();
        return r.width > 0 && r.height > 0;
      }).length;
      return {
        ok: pr.width > 0 && pr.height > 0 && (chartSvgs >= 1 || canvases >= 1),
        chartSvgs,
        canvases,
      };
    });
    if (!subMetrics.ok) {
      throw new Error(`ECPA UsageRecordsPage ${sub} chart SVG/canvas invalid: ${JSON.stringify(subMetrics)}`);
    }
    totalCanvases += subMetrics.canvases;
  }

  // Live-routing subtab: if [data-testid="routing-map"] is rendered, require positive-size <canvas>
  const liveTab = page.locator("#usage-tab-live-routing").first();
  await liveTab.waitFor({ state: "visible", timeout: 4000 });
  await liveTab.click();
  await page.waitForTimeout(240);
  const liveRoutingStats = await page.evaluate(() => {
    const rm = document.querySelector('[data-testid="routing-map"]');
    if (!rm) return { rendered: false, canvases: 0 };
    const canvases = Array.from(rm.querySelectorAll("canvas")).filter((c) => {
      const r = c.getBoundingClientRect();
      return r.width > 0 && r.height > 0;
    }).length;
    return { rendered: true, canvases };
  });
  if (liveRoutingStats.rendered && liveRoutingStats.canvases < 1) {
    throw new Error(`Live-routing [data-testid="routing-map"] rendered without <canvas>: ${JSON.stringify(liveRoutingStats)}`);
  }
  totalCanvases += liveRoutingStats.canvases;

  if (recordPrimary) {
    report.actions.ecpa_canvas_count = totalCanvases;
    report.actions.m3_canvas_count =
      Number(report.actions.overview_canvas_count || 0) +
      Number(report.actions.ecpa_canvas_count || 0);
  }
  return totalCanvases;
}

async function verifyAdversarialMidAnimations(page, ecpaRoot, report) {
  // Ensure we are on UsageRecordsPage
  const usageBtn = await helpersFirstVisible(ecpaRoot, "[data-testid='ecpa-nav-usage-records']");
  if (!usageBtn) throw new Error("Missing [data-testid='ecpa-nav-usage-records'] for G1-G3 checks");
  await usageBtn.click();
  await page.locator("#usage-tab-overview").waitFor({ state: "visible", timeout: 4000 });
  await page.locator("#usage-tab-overview").click();
  await page.waitForTimeout(220);

  // G2a: UsageActivityChart (.usage-activity-bar rect) fill-box + bottom anchor during entrance
  await page.evaluate(() => {
    window.__g2ActSamples = [];
    const t0 = performance.now();
    const tick = () => {
      const dt = performance.now() - t0;
      const rects = Array.from(document.querySelectorAll(".ecpa-embed-root .usage-activity-bar rect"));
      if (rects.length > 0) {
        const sample = rects.slice(0, 4).map((r, idx) => {
          const cs = getComputedStyle(r);
          const br = r.getBoundingClientRect();
          return {
            idx,
            dt: Math.round(dt),
            transformBox: cs.transformBox,
            transform: cs.transform,
            bottom: br.bottom,
            opacity: Number.parseFloat(cs.opacity || "1"),
          };
        });
        window.__g2ActSamples.push(sample);
      }
      if (dt < 420) requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
  await page.locator("#usage-tab-analysis").click();
  await page.waitForTimeout(460);
  const g2ActRes = await page.evaluate(() => {
    const batches = window.__g2ActSamples || [];
    if (batches.length < 2) return { ok: false, reason: "insufficient UsageActivityChart frames", count: batches.length };
    const settled = batches[batches.length - 1];
    const allFillBox = batches.every((b) => b.every((s) => s.transformBox === "fill-box"));
    const midBatches = batches.filter((b) => b.some((s) => s.transform !== "none" && s.opacity < 0.99));
    let maxBottomDelta = 0;
    for (const b of batches) {
      for (const s of b) {
        const fin = settled[s.idx];
        if (fin) maxBottomDelta = Math.max(maxBottomDelta, Math.abs(s.bottom - fin.bottom));
      }
    }
    return {
      ok: allFillBox && maxBottomDelta <= 2 && midBatches.length >= 1,
      allFillBox,
      maxBottomDelta: Number(maxBottomDelta.toFixed(2)),
      midFrames: midBatches.length,
    };
  });
  if (!g2ActRes.ok) {
    throw new Error(`G2 UsageActivityChart bar anchor failed: ${JSON.stringify(g2ActRes)}`);
  }

  // G1: UsageAnalysisView (.usage-model-bar-track > span) left-anchored scaleX entrance
  const metricRequestsBtn = page
    .locator(".usage-analysis-metric button[role='radio'][data-value='requests']")
    .first();
  await metricRequestsBtn.waitFor({ state: "visible", timeout: 4000 });
  await page.evaluate(() => {
    window.__g1Samples = [];
    const t0 = performance.now();
    const tick = () => {
      const dt = performance.now() - t0;
      const fills = Array.from(document.querySelectorAll(".ecpa-embed-root .usage-model-bar-track > span"));
      for (const f of fills.slice(0, 3)) {
        const tr = f.parentElement?.getBoundingClientRect();
        const fr = f.getBoundingClientRect();
        const cs = getComputedStyle(f);
        if (tr && fr.width > 0) {
          window.__g1Samples.push({
            dt: Math.round(dt),
            origin: cs.transformOrigin,
            transform: cs.transform,
            leftDeltaPx: Math.abs(fr.left - tr.left),
            opacity: Number.parseFloat(cs.opacity || "1"),
          });
        }
      }
      if (dt < 420) requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
  await metricRequestsBtn.click();
  await page.waitForTimeout(460);
  const g1Res = await page.evaluate(() => {
    const samples = window.__g1Samples || [];
    if (samples.length < 2) return { ok: false, reason: "insufficient G1 samples" };
    const mid = samples.filter((s) => s.transform !== "none" || s.opacity < 0.99);
    const maxLeftDelta = Math.max(...samples.map((s) => s.leftDeltaPx));
    const originsOk = samples.every((s) => s.origin.startsWith("0px"));
    const settledOk = samples[samples.length - 1].opacity >= 0.99;
    return {
      ok: mid.length >= 1 && originsOk && maxLeftDelta <= 1.5 && settledOk,
      midCount: mid.length,
      originsOk,
      sampleOrigin: samples[0]?.origin,
      maxLeftDelta: Number(maxLeftDelta.toFixed(2)),
      settledOk,
    };
  });
  if (!g1Res.ok) {
    throw new Error(`G1 UsageAnalysisView horizontal bar origin failed: ${JSON.stringify(g1Res)}`);
  }

  // G2b: UsageRecordsPage (.usage-trend-bar rect) fill-box + bottom anchor during entrance
  await page.evaluate(() => {
    window.__g2TrendSamples = [];
    const t0 = performance.now();
    const tick = () => {
      const dt = performance.now() - t0;
      const rects = Array.from(document.querySelectorAll(".ecpa-embed-root .usage-trend-bar rect"));
      if (rects.length > 0) {
        const sample = rects.slice(0, 4).map((r, idx) => {
          const cs = getComputedStyle(r);
          const br = r.getBoundingClientRect();
          return {
            idx,
            dt: Math.round(dt),
            transformBox: cs.transformBox,
            transform: cs.transform,
            bottom: br.bottom,
            opacity: Number.parseFloat(cs.opacity || "1"),
          };
        });
        window.__g2TrendSamples.push(sample);
      }
      if (dt < 420) requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
  await page.locator("#usage-tab-overview").click();
  await page.waitForTimeout(460);
  const g2TrendRes = await page.evaluate(() => {
    const batches = window.__g2TrendSamples || [];
    if (batches.length < 2) return { ok: false, reason: "insufficient UsageRecordsPage trend frames", count: batches.length };
    const settled = batches[batches.length - 1];
    const allFillBox = batches.every((b) => b.every((s) => s.transformBox === "fill-box"));
    const midBatches = batches.filter((b) => b.some((s) => s.transform !== "none" && s.opacity < 0.99));
    let maxBottomDelta = 0;
    for (const b of batches) {
      for (const s of b) {
        const fin = settled[s.idx];
        if (fin) maxBottomDelta = Math.max(maxBottomDelta, Math.abs(s.bottom - fin.bottom));
      }
    }
    return {
      ok: allFillBox && maxBottomDelta <= 2 && midBatches.length >= 1,
      allFillBox,
      maxBottomDelta: Number(maxBottomDelta.toFixed(2)),
      midFrames: midBatches.length,
    };
  });
  if (!g2TrendRes.ok) {
    throw new Error(`G2 UsageRecordsPage trend bar anchor failed: ${JSON.stringify(g2TrendRes)}`);
  }

  // G3: AgentUsageCharts structure -> trend toggle re-triggers entrance animation
  await page.locator("#usage-tab-agent-usage").click();
  await page.locator(".agent-usage-view-tabs button[role='radio'][data-value='structure']").waitFor({
    state: "visible",
    timeout: 5000,
  });
  // Ensure totalTokens metric is active before switching to structure
  const tokensMetricBtn = page.locator(".agent-usage-metric-tabs button[role='radio'][data-value='totalTokens']").first();
  if ((await tokensMetricBtn.count()) > 0) {
    await tokensMetricBtn.click();
    await page.waitForTimeout(120);
  }
  await page.locator(".agent-usage-view-tabs button[role='radio'][data-value='structure']").click();
  await page.waitForTimeout(380);
  await page.evaluate(() => {
    window.__g3Samples = [];
    const t0 = performance.now();
    const tick = () => {
      const dt = performance.now() - t0;
      const stacks = Array.from(document.querySelectorAll(".ecpa-embed-root .agent-usage-chart .agent-usage-bar-stack"));
      if (stacks.length > 0) {
        const sample = stacks.slice(0, 4).map((st, idx) => {
          const cs = getComputedStyle(st);
          const br = st.getBoundingClientRect();
          return {
            idx,
            dt: Math.round(dt),
            transform: cs.transform,
            opacity: Number.parseFloat(cs.opacity || "1"),
            bottom: br.bottom,
          };
        });
        window.__g3Samples.push(sample);
      }
      if (dt < 420) requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
  await page.locator(".agent-usage-view-tabs button[role='radio'][data-value='trend']").click();
  await page.waitForTimeout(460);
  const g3Res = await page.evaluate(() => {
    const batches = window.__g3Samples || [];
    if (batches.length < 2) return { ok: false, reason: "insufficient AgentUsageCharts frames", count: batches.length };
    const settled = batches[batches.length - 1];
    const activeEarly = batches.filter((b) =>
      b.some((s) => s.dt <= 180 && (s.transform !== "none" || s.opacity < 0.98)),
    );
    const settledOk = settled.every((s) => s.opacity >= 0.99);
    let maxBottomDelta = 0;
    for (const b of batches) {
      for (const s of b) {
        const fin = settled[s.idx];
        if (fin) maxBottomDelta = Math.max(maxBottomDelta, Math.abs(s.bottom - fin.bottom));
      }
    }
    return {
      ok: activeEarly.length >= 1 && settledOk && maxBottomDelta <= 2,
      activeEarlyFrames: activeEarly.length,
      settledOk,
      maxBottomDelta: Number(maxBottomDelta.toFixed(2)),
    };
  });
  if (!g3Res.ok) {
    throw new Error(`G3 AgentUsageCharts structure->trend re-animation failed: ${JSON.stringify(g3Res)}`);
  }

  // G4: SectionCard immediate visibility (opacity > 0.1 within <= 120ms of ConfigManagement mount)
  const homeBtn = await helpersFirstVisible(ecpaRoot, "[data-testid='ecpa-nav-home']");
  if (!homeBtn) throw new Error("Missing [data-testid='ecpa-nav-home'] for G4 check");
  await homeBtn.click();
  await page.waitForTimeout(180);
  const cfgBtn = await helpersFirstVisible(ecpaRoot, "[data-testid='ecpa-nav-config-management']");
  if (!cfgBtn) throw new Error("Missing [data-testid='ecpa-nav-config-management'] for G4 check");
  await page.evaluate(() => {
    window.__g4Samples = [];
    const t0 = performance.now();
    const tick = () => {
      const dt = performance.now() - t0;
      const card = document.querySelector('.ecpa-embed-root [class*="_cardEnter_"]');
      if (card) {
        const cs = getComputedStyle(card);
        window.__g4Samples.push({
          dt: Math.round(dt),
          opacity: Number.parseFloat(cs.opacity || "0"),
          delay: cs.animationDelay,
        });
      }
      if (dt < 460) requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
  await cfgBtn.click();
  await page.waitForTimeout(480);
  const g4Res = await page.evaluate(() => {
    const samples = window.__g4Samples || [];
    if (samples.length === 0) return { ok: false, reason: "no _cardEnter_ samples captured" };
    const within120 = samples.filter((s) => s.dt <= 120);
    const first = within120[0];
    const settled = samples[samples.length - 1];
    return {
      ok: Boolean(first && first.opacity > 0.1 && settled.opacity >= 0.99 && first.delay === "0s"),
      first,
      settled,
    };
  });
  if (!g4Res.ok) {
    throw new Error(`G4 SectionCard immediate entrance visibility failed: ${JSON.stringify(g4Res)}`);
  }
  report.actions.adversarial_mid_animation_ok = true;
}

async function helpersFirstVisible(root, selector) {
  const loc = root.locator(selector);
  const cnt = await loc.count();
  for (let i = 0; i < cnt; i += 1) {
    const item = loc.nth(i);
    if (await item.isVisible().catch(() => false)) {
      return item;
    }
  }
  return null;
}

export async function runMotionVisualEffects(browser, hubUrl, report, helpers, opts = {}) {
  // 1. Standard desktop context: rapid tabs, micro-motion, modals, SVG/Lottie/Canvas surfaces, responsive
  {
    const { context, page, state } = await helpers.createTrackedContext(browser, {
      viewport: { width: 1440, height: 900 },
    });
    try {
      await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
      await helpers.waitSettle(page, 300);

      // Rapid 2x tab cycling across top-level Work Flow views
      const navSeq = ["nav-analytics", "nav-board", "nav-ideas", "nav-ecpa", "nav-settings", "nav-analytics"];
      for (let round = 0; round < 2; round += 1) {
        for (const tid of navSeq) {
          const btn = await helpers.firstVisible(page.locator(`[data-testid="${tid}"]`));
          if (!btn) throw new Error(`Missing topbar tab ${tid}`);
          await btn.click();
          await page.waitForTimeout(100);
        }
      }
      await helpers.waitSettle(page, 250);
      const activeNav = await page.locator("[data-testid='nav-analytics']").getAttribute("aria-current");
      if (activeNav !== "page") {
        throw new Error(`Expected nav-analytics aria-current='page' after rapid switch, got ${activeNav}`);
      }
      await waitUntilOpaque(page, "main:visible", { timeoutMs: 1500, minOpacity: 0.9 });

      // OverviewView visual effects + micro-motion controls
      report.actions.overview_canvas_count = 0;
      report.actions.ecpa_canvas_count = 0;
      report.actions.m3_canvas_count = 0;
      const overviewPrimary = await verifyOverviewChartsAndLottie(page, report, { recordPrimary: true });
      if (overviewPrimary.canvasCount < 1) {
        throw new Error(`Expected >= 1 OverviewView <canvas>, got ${overviewPrimary.canvasCount}`);
      }
      report.actions.overview_visual_effects_ok = true;

      for (const pillSel of [
        "[data-testid='client-range-14d']",
        "[data-testid='client-range-all']",
        "[data-testid^='pulse-filter-']",
      ]) {
        const pill = await helpers.firstVisible(page.locator(pillSel));
        if (!pill) {
          throw new Error(`Missing or invisible OverviewView micro-motion pill: ${pillSel}`);
        }
        await pill.click();
        await page.waitForTimeout(90);
      }
      const staggerCardsOpacityOk = await page.evaluate(() => {
        const cards = Array.from(document.querySelectorAll(".stagger-card"));
        return (
          cards.length > 0 &&
          cards.every((c) => Number.parseFloat(getComputedStyle(c).opacity || "1") >= 0.9)
        );
      });
      if (!staggerCardsOpacityOk) {
        throw new Error("Overview stagger cards missing or did not settle to opacity >= 0.9");
      }
      report.actions.overview_micro_motion_ok = true;

      // BoardView drawer open & close without AnimatePresence+layoutId stall
      await page.locator("[data-testid='nav-board']").first().click();
      await helpers.waitSettle(page, 220);
      const firstCard = await helpers.firstVisible(
        page.locator("[data-testid='projects-portrait-grid'] article[data-testid^='project-card-'] h3"),
      );
      if (!firstCard) {
        throw new Error("Missing project card in BoardView for drawer stall check");
      }
      await firstCard.click();
      const drawer = page.locator("[data-testid='project-detail-drawer']").first();
      await drawer.waitFor({ state: "visible", timeout: 2500 });
      const closeBtn = page.locator("[data-testid='close-detail-btn']").first();
      await closeBtn.click();
      await drawer.waitFor({ state: "hidden", timeout: 800 });
      report.actions.board_drawer_no_stall_ok = true;

      // Modal Escape dismissal timings (Work Flow)
      await page.locator("[data-testid='nav-analytics']").first().click();
      await helpers.waitSettle(page, 180);
      await page.keyboard.press("Control+k");
      await dismissModalWithEscape(page, "[data-testid='command-palette']", 400);

      const quickIdeaBtn = await helpers.firstVisible(page.locator("[data-testid='topbar-quick-idea']"));
      if (!quickIdeaBtn) throw new Error("Missing [data-testid='topbar-quick-idea']");
      await quickIdeaBtn.click();
      await dismissModalWithEscape(page, "[data-testid='quick-idea-modal']", 400);

      // ECPA rapid sub-view transitions & modals & visual surfaces
      const ecpaRoot = await waitEcpaReady(page, helpers);
      for (const eid of [
        "ecpa-nav-home",
        "ecpa-nav-config-management",
        "ecpa-nav-usage-records",
        "ecpa-nav-mcp-skills",
        "ecpa-nav-home",
      ]) {
        const btn = await helpers.firstVisible(ecpaRoot.locator(`[data-testid="${eid}"]`));
        if (!btn) throw new Error(`Missing ECPA nav ${eid}`);
        await btn.click();
        await page.waitForTimeout(110);
      }
      await waitUntilOpaque(page, ".ecpa-embed-root", { timeoutMs: 1500, minOpacity: 0.9 });
      report.actions.rapid_tab_transitions_ok = true;

      // CoreHealthPanel dialog + Escape
      const healthBtn = await helpers.firstVisible(ecpaRoot.locator("button.core-health-open"));
      if (!healthBtn) {
        throw new Error("Missing or invisible ECPA button.core-health-open");
      }
      await healthBtn.click();
      await dismissModalWithEscape(page, ".core-health-dialog[role='dialog']", 400);

      // ConfigManagement API Keys modal + Escape + toggle micro-motion
      const cfgBtn = await helpers.firstVisible(ecpaRoot.locator("[data-testid='ecpa-nav-config-management']"));
      if (!cfgBtn) {
        throw new Error("Missing or invisible ECPA [data-testid='ecpa-nav-config-management']");
      }
      await cfgBtn.click();
      await page.locator("#cfg-field-apiKeys").waitFor({ state: "visible", timeout: 5000 });
      const addKeyBtn = page.locator("#cfg-field-apiKeys button.mock-config-small-button").first();
      if (!(await addKeyBtn.isVisible().catch(() => false))) {
        throw new Error("Missing or invisible #cfg-field-apiKeys button.mock-config-small-button");
      }
      await addKeyBtn.click();
      await dismissModalWithEscape(page, "section.mock-config-form-dialog[role='dialog']", 400);

      const dbgSwitch = page.locator("#cfg-field-debug input[role='switch']").first();
      await dbgSwitch.click();
      await page.waitForTimeout(80);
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
      report.actions.modal_escape_timings_ok = true;

      // ECPA visual surfaces check (pass 1 records ecpa_canvas_count) + adversarial G1-G4 mid-animation checks
      const ecpaPrimaryCanvases = await verifyEcpaVisualSurfaces(page, ecpaRoot, report, { recordPrimary: true });
      if (ecpaPrimaryCanvases < 1) {
        throw new Error(`Expected >= 1 ECPA <canvas> surface, got ${ecpaPrimaryCanvases}`);
      }
      await verifyAdversarialMidAnimations(page, ecpaRoot, report);
      report.actions.ecpa_visual_surfaces_ok = true;

      // Responsive containment across 1440x900, 960x640, 390x844
      for (const vp of [
        { width: 1440, height: 900 },
        { width: 960, height: 640 },
        { width: 390, height: 844 },
      ]) {
        await page.setViewportSize(vp);
        await helpers.waitSettle(page, 180);
        await assertNoHorizontalOverflow(page, `motion-ecpa:${vp.width}x${vp.height}`, report);
      }
      await page.setViewportSize({ width: 1440, height: 900 });
      await page.locator("[data-testid='nav-analytics']").first().click();
      await helpers.waitSettle(page, 200);
      for (const vp of [
        { width: 960, height: 640 },
        { width: 390, height: 844 },
      ]) {
        await page.setViewportSize(vp);
        await helpers.waitSettle(page, 180);
        await assertNoHorizontalOverflow(page, `motion-overview:${vp.width}x${vp.height}`, report);
      }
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
      const rmOverview = await verifyOverviewChartsAndLottie(page, report, { recordPrimary: false });
      if (rmOverview.canvasCount < 1) {
        throw new Error(`Expected >= 1 OverviewView <canvas> under reduced-motion, got ${rmOverview.canvasCount}`);
      }

      await page.keyboard.press("Control+k");
      await dismissModalWithEscape(page, "[data-testid='command-palette']", 400);

      const ecpaRoot = await waitEcpaReady(page, helpers);
      const rmEcpaCanvases = await verifyEcpaVisualSurfaces(page, ecpaRoot, report, { recordPrimary: false });
      if (rmEcpaCanvases < 1) {
        throw new Error(`Expected >= 1 ECPA <canvas> under reduced-motion, got ${rmEcpaCanvases}`);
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
      const wglOverview = await verifyOverviewChartsAndLottie(page, report, { recordPrimary: false });
      if (wglOverview.canvasCount < 1) {
        throw new Error(`Expected >= 1 OverviewView 2D fallback <canvas> when WebGL disabled, got ${wglOverview.canvasCount}`);
      }
      const ecpaRoot = await waitEcpaReady(page, helpers);
      const wglEcpaCanvases = await verifyEcpaVisualSurfaces(page, ecpaRoot, report, { recordPrimary: false });
      if (wglEcpaCanvases < 1) {
        throw new Error(`Expected >= 1 ECPA 2D fallback <canvas> when WebGL disabled, got ${wglEcpaCanvases}`);
      }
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
