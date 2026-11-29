import {
  assertNoHorizontalOverflow,
  checkIconTextOverlap,
  collectImagesAndSvgsHealth,
  maybeSaveScreenshot,
} from "./dom_metrics.mjs";

async function inspectLogoAndBrand(page, ecpaRoot) {
  return page.evaluate(async () => {
    const checkIsWorkflowIconSrc = async (imgEl) => {
      if (!imgEl) return { present: false, ok: false, reason: "missing img" };
      const rawSrc = imgEl.getAttribute("src") || imgEl.currentSrc || "";
      const absSrc = imgEl.currentSrc || imgEl.src || rawSrc;
      const isLogo = /logo\.jpg|logo-/i.test(rawSrc) || /logo\.jpg|logo-/i.test(absSrc);
      const loaded = imgEl.complete && imgEl.naturalWidth > 0;
      let hasWorkflowBlue = false;
      try {
        if (absSrc.startsWith("data:image/svg+xml")) {
          hasWorkflowBlue = decodeURIComponent(absSrc).toLowerCase().includes("#2563eb");
        } else if (absSrc) {
          const resp = await fetch(absSrc);
          if (resp.ok) {
            const ctype = (resp.headers.get("content-type") || "").toLowerCase();
            if (ctype.includes("svg") || absSrc.toLowerCase().includes(".svg")) {
              const txt = await resp.text();
              hasWorkflowBlue = txt.toLowerCase().includes("#2563eb");
            }
          }
        }
      } catch {
        hasWorkflowBlue = false;
      }
      return {
        present: true,
        src: rawSrc.slice(0, 120),
        loaded,
        isLogo,
        hasWorkflowBlue,
        ok: loaded && !isLogo && hasWorkflowBlue,
      };
    };

    const topbarImg = document.querySelector('header img[src="/icon.svg"], header img');
    const ecpaBrandImg = document.querySelector(
      ".ecpa-embed-root .sidebar-brand img, .ecpa-embed-root .brand-logo",
    );
    const easyBrandImg = document.querySelector(
      ".ecpa-embed-root .simple-mode-brand img",
    );

    return {
      topbar: await checkIsWorkflowIconSrc(topbarImg),
      ecpaBrand: await checkIsWorkflowIconSrc(ecpaBrandImg),
      easyBrand: easyBrandImg ? await checkIsWorkflowIconSrc(easyBrandImg) : null,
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

    // 1. Audit all Work Flow top-level views
    for (const navId of ["nav-analytics", "nav-board", "nav-ideas", "nav-settings"]) {
      const btn = await helpers.firstVisible(page.locator(`[data-testid="${navId}"]`));
      if (!btn) {
        throw new Error(`Missing or invisible Work Flow nav item: ${navId}`);
      }
      await btn.click();
      await helpers.waitSettle(page, 220);
      await auditCurrentView(`workflow:${navId}`);
    }

    // 2. Audit ECPA workspace views
    const ecpaRoot = await helpers.openEcpaWorkspace(page);
    await ecpaRoot
      .locator(".ecpa-embed-loading")
      .waitFor({ state: "detached", timeout: 15000 })
      .catch(() => {});
    await helpers.waitSettle(page, 250);

    const ecpaPages = [
      "ecpa-nav-home",
      "ecpa-nav-config-management",
      "ecpa-nav-agents",
      "ecpa-nav-routing",
      "ecpa-nav-usage-records",
      "ecpa-nav-mcp-skills",
    ];
    for (const eid of ecpaPages) {
      const btn = await helpers.firstVisible(ecpaRoot.locator(`[data-testid="${eid}"]`));
      if (!btn) {
        throw new Error(`Missing or invisible ECPA nav item: ${eid}`);
      }
      await btn.click();
      await helpers.waitSettle(page, 220);
      await auditCurrentView(`ecpa:${eid}`);
    }

    // Check EasyModePage brand mark too
    const easyEntry = ecpaRoot.locator(".sidebar-easy-entry").first();
    if (!(await easyEntry.isVisible().catch(() => false))) {
      throw new Error("Missing or invisible .sidebar-easy-entry in ECPA sidebar");
    }
    await easyEntry.click();
    await page.locator("section.simple-mode-page").waitFor({ state: "visible", timeout: 4000 });
    await helpers.waitSettle(page, 200);
    await auditCurrentView("ecpa:easy-mode");
    const easyBrandRes = (await inspectLogoAndBrand(page, ecpaRoot)).easyBrand;
    if (!easyBrandRes) {
      throw new Error("Missing EasyMode brand <img> (.simple-mode-brand img)");
    }
    const exitBtn = page.locator(".simple-mode-exit-btn").first();
    if (!(await exitBtn.isVisible().catch(() => false))) {
      throw new Error("Missing or invisible .simple-mode-exit-btn in EasyModePage");
    }
    await exitBtn.click();
    await helpers.waitSettle(page, 200);

    const brandRes = await inspectLogoAndBrand(page, ecpaRoot);
    brandRes.easyBrand = easyBrandRes;

    // 3. Dark theme icon visibility & overlap audit across ECPA subpages
    const darkMobileMatrix = [
      "ecpa-nav-home",
      "ecpa-nav-config-management",
      "ecpa-nav-routing",
      "ecpa-nav-agents",
      "ecpa-nav-mcp-skills",
    ];
    const switchTheme = async (themeId) => {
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
      await helpers.waitSettle(page, 180);
    };

    await switchTheme("dark");
    for (const eid of darkMobileMatrix) {
      const btn = await helpers.firstVisible(ecpaRoot.locator(`[data-testid="${eid}"]`));
      if (!btn) {
        throw new Error(`Missing ECPA nav item in dark mode: ${eid}`);
      }
      await btn.click();
      await helpers.waitSettle(page, 180);
      await assertNoHorizontalOverflow(page, `ecpa:dark:${eid}`, report);
      await auditCurrentView(`ecpa:dark:${eid}`);
    }
    const darkBroken = brokenImagesAll.length;
    const darkEmpty = emptySvgsAll.length;
    report.actions.dark_theme_icons_ok = darkBroken === 0 && darkEmpty === 0;

    // Restore light theme
    await switchTheme("light");

    // 4. Multi-viewport check (960x640 and 390x844 across ECPA subpages in light & mobile dark)
    for (const vp of [
      { width: 960, height: 640 },
      { width: 390, height: 844 },
    ]) {
      await page.setViewportSize(vp);
      await helpers.waitSettle(page, 180);
      for (const eid of darkMobileMatrix) {
        const btn = await helpers.firstVisible(ecpaRoot.locator(`[data-testid="${eid}"]`));
        if (!btn) {
          throw new Error(`Missing ECPA nav item at ${vp.width}x${vp.height}: ${eid}`);
        }
        await btn.click();
        await helpers.waitSettle(page, 160);
        await assertNoHorizontalOverflow(page, `icons:${vp.width}x${vp.height}:${eid}`, report);
        await auditCurrentView(`icons:${vp.width}x${vp.height}:${eid}`);
      }
      if (vp.width === 390) {
        await switchTheme("dark");
        for (const eid of darkMobileMatrix) {
          const btn = await helpers.firstVisible(ecpaRoot.locator(`[data-testid="${eid}"]`));
          if (!btn) {
            throw new Error(`Missing ECPA nav item in dark mobile ${vp.width}x${vp.height}: ${eid}`);
          }
          await btn.click();
          await helpers.waitSettle(page, 160);
          await assertNoHorizontalOverflow(page, `icons:dark:${vp.width}x${vp.height}:${eid}`, report);
          await auditCurrentView(`icons:dark:${vp.width}x${vp.height}:${eid}`);
        }
        await switchTheme("light");
      }
    }
    await page.setViewportSize({ width: 1440, height: 900 });
    await helpers.waitSettle(page, 160);
    report.actions.multiviewport_icons_ok =
      brokenImagesAll.length === 0 && emptySvgsAll.length === 0;

    report.actions.topbar_workflow_icon_ok = Boolean(brandRes.topbar?.ok);
    report.actions.ecpa_brand_uses_workflow_icon = Boolean(brandRes.ecpaBrand?.ok);
    report.actions.easymode_brand_uses_workflow_icon = Boolean(brandRes.easyBrand?.ok);
    report.actions.zero_dom_logo_jpg = logoImgsAll.length === 0;
    report.actions.zero_broken_images_or_empty_svgs =
      brokenImagesAll.length === 0 && emptySvgsAll.length === 0;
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
    if (!brandRes.topbar?.ok) {
      throw new Error(`Topbar Work Flow icon invalid: ${JSON.stringify(brandRes.topbar)}`);
    }
    if (!brandRes.ecpaBrand?.ok) {
      throw new Error(`ECPA sidebar brand icon is not Work Flow /icon.svg: ${JSON.stringify(brandRes.ecpaBrand)}`);
    }
    if (!brandRes.easyBrand?.ok) {
      throw new Error(`EasyMode brand icon is not Work Flow /icon.svg: ${JSON.stringify(brandRes.easyBrand)}`);
    }
  } finally {
    report.console_errors.push(...state.consoleErrors);
    report.page_errors.push(...state.pageErrors);
    report.failed_requests.push(...state.failedRequests);
    await context.close();
  }
}
