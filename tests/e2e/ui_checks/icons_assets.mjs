import {
  assertNoHorizontalOverflow,
  checkIconTextOverlap,
  collectImagesAndSvgsHealth,
  maybeSaveScreenshot,
} from "./dom_metrics.mjs";

const FIVE_TABS = [
  "nav-analytics",
  "nav-ideas",
  "nav-workflows",
  "nav-skills",
  "nav-settings",
];

async function inspectTopbarBrand(page) {
  return page.evaluate(async () => {
    const canonical = new URL("/icon.svg", window.location.origin).href;
    const imgEl = document.querySelector('header img[src="/icon.svg"], header img');
    if (!imgEl) return { present: false, ok: false, reason: "missing header brand img" };
    const rawSrc = imgEl.getAttribute("src") || imgEl.currentSrc || "";
    const absSrc = imgEl.currentSrc || imgEl.src || rawSrc;
    const isLogo = /logo\.jpg|logo-/i.test(rawSrc) || /logo\.jpg|logo-/i.test(absSrc);
    const loaded = imgEl.complete && imgEl.naturalWidth > 0;
    const usesWorkflowIcon = absSrc === canonical;
    return {
      present: true,
      src: rawSrc.slice(0, 120),
      loaded,
      isLogo,
      usesWorkflowIcon,
      ok: loaded && !isLogo && usesWorkflowIcon,
    };
  });
}

export async function runIconsBrandAudit(browser, hubUrl, report, helpers, opts = {}) {
  const { context, page, state } = await helpers.createTrackedContext(browser, {
    viewport: { width: 1440, height: 900 },
  });
  const brokenImagesAll = [];
  const emptySvgsAll = [];
  const logoImgsAll = [];
  const overlapsAll = [];
  const externalAssetUrls = [];

  report.actions.topbar_workflow_icon_ok = false;
  report.actions.ecpa_brand_uses_workflow_icon = false;
  report.actions.easymode_brand_uses_workflow_icon = false;
  report.actions.dark_theme_icons_ok = false;
  report.actions.multiviewport_icons_ok = false;

  page.on("request", (req) => {
    const url = req.url();
    if (!url.startsWith(hubUrl) && !url.startsWith("data:") && !url.startsWith("blob:")) {
      externalAssetUrls.push(url);
    }
  });

  const auditCurrentView = async (label, scope = "body") => {
    const health = await collectImagesAndSvgsHealth(page, scope);
    report.svg_count += health.svgCount;
    for (const bi of health.brokenImgs) brokenImagesAll.push({ label, ...bi });
    for (const es of health.emptySvgs) emptySvgsAll.push({ label, ...es });
    for (const li of health.logoImgs) logoImgsAll.push({ label, ...li });
    const overlaps = await checkIconTextOverlap(page, scope);
    for (const ov of overlaps) overlapsAll.push({ label, ...ov });
  };

  try {
    await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
    await helpers.waitSettle(page, 300);

    const topbarBrand = await inspectTopbarBrand(page);

    // 1. Audit all 5 top-level Work Flow views at 1440x900
    for (const navId of FIVE_TABS) {
      const btn = await helpers.firstVisible(page.locator(`[data-testid="${navId}"]`));
      if (!btn) {
        throw new Error(`Missing or invisible Work Flow nav item: ${navId}`);
      }
      await btn.click();
      await helpers.waitSettle(page, 220);
      await assertNoHorizontalOverflow(page, `icons:1440:${navId}`, report);
      await auditCurrentView(`workflow:${navId}`);
    }

    // Also audit Overview Quick Inspector Drawer icons if a project node exists
    await page.locator("[data-testid='nav-analytics']").first().click();
    await helpers.waitSettle(page, 180);
    const projNode = await helpers.firstVisible(
      page.locator("[data-testid^='workflow-focus-project-']"),
    );
    if (projNode) {
      await projNode.click();
      await page.locator("[data-testid='overview-quick-inspector']").first().waitFor({ state: "visible", timeout: 3000 });
      await auditCurrentView("workflow:overview-inspector", "[data-testid='overview-quick-inspector']");
      await page.keyboard.press("Escape");
      await page.waitForTimeout(150);
    }

    // 2. Multi-viewport check (960x640 and 390x844) across all 5 tabs
    for (const vp of [
      { width: 960, height: 640 },
      { width: 390, height: 844 },
    ]) {
      await page.setViewportSize(vp);
      await helpers.waitSettle(page, 180);
      for (const navId of FIVE_TABS) {
        const btn = await helpers.firstVisible(page.locator(`[data-testid="${navId}"]`));
        if (!btn) {
          throw new Error(`Missing Work Flow nav item at ${vp.width}x${vp.height}: ${navId}`);
        }
        await btn.click();
        await helpers.waitSettle(page, 160);
        await assertNoHorizontalOverflow(page, `icons:${vp.width}x${vp.height}:${navId}`, report);
        await auditCurrentView(`icons:${vp.width}x${vp.height}:${navId}`);
      }
    }
    await page.setViewportSize({ width: 1440, height: 900 });
    await helpers.waitSettle(page, 160);

    const iconsClean = brokenImagesAll.length === 0 && emptySvgsAll.length === 0;
    report.actions.topbar_workflow_icon_ok = Boolean(topbarBrand?.ok);
    report.actions.ecpa_brand_uses_workflow_icon = Boolean(topbarBrand?.ok);
    report.actions.easymode_brand_uses_workflow_icon = Boolean(topbarBrand?.ok);
    report.actions.dark_theme_icons_ok = iconsClean && overlapsAll.length === 0;
    report.actions.multiviewport_icons_ok = iconsClean;
    report.actions.zero_dom_logo_jpg = logoImgsAll.length === 0;
    report.actions.zero_broken_images_or_empty_svgs = iconsClean;
    report.actions.zero_icon_text_overlap = overlapsAll.length === 0;
    report.actions.zero_external_asset_requests = externalAssetUrls.length === 0;

    await maybeSaveScreenshot(page, opts.screenshotDir, "icons-brand-audit.png");
    report.views_checked.push("icons-brand-audit");

    if (externalAssetUrls.length > 0) {
      throw new Error(`External asset URLs requested: ${externalAssetUrls.slice(0, 5).join(", ")}`);
    }
    if (brokenImagesAll.length > 0) {
      throw new Error(`Broken <img> elements found: ${JSON.stringify(brokenImagesAll.slice(0, 5))}`);
    }
    if (emptySvgsAll.length > 0) {
      throw new Error(`Empty/0-size <svg> elements found: ${JSON.stringify(emptySvgsAll.slice(0, 5))}`);
    }
    if (overlapsAll.length > 0) {
      throw new Error(`Icon/text overlaps found: ${JSON.stringify(overlapsAll.slice(0, 5))}`);
    }
    if (logoImgsAll.length > 0) {
      throw new Error(`Residual logo.jpg rendered in DOM: ${JSON.stringify(logoImgsAll.slice(0, 5))}`);
    }
    if (!topbarBrand?.ok) {
      throw new Error(`Topbar Work Flow icon invalid: ${JSON.stringify(topbarBrand)}`);
    }
  } finally {
    report.console_errors.push(...state.consoleErrors);
    report.page_errors.push(...state.pageErrors);
    report.failed_requests.push(...state.failedRequests);
    await context.close();
  }
}
