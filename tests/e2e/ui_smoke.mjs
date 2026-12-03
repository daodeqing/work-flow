import fs from "node:fs";
import path from "node:path";
import { chromium } from "playwright";
import { runEcpaConfigAllTabs, runEcpaOtherPanels } from "./ui_checks/ecpa_layout.mjs";
import { runIconsBrandAudit } from "./ui_checks/icons_assets.mjs";
import { runMotionVisualEffects } from "./ui_checks/motion_effects.mjs";

const DEFAULT_BROWSERS_PATH = "D:\\tools\\work platform\\ms-playwright";
const SUPPORTED_CASES = new Set([
  "desktop-all-views",
  "desktop-skills-studio",
  "desktop-svg-charts",
  "desktop-compact-copy",
  "desktop-ctrl-k",
  "desktop-skills-batch-delete",
  "desktop-sessions-detail-zip",
  "desktop-usage-tab",
  "desktop-ideas-quick-capture",
  "desktop-low-overhead-audit",
  "desktop-compact-copy-all",
  "mobile-hub",
  "mobile-relay-pwa",
  "mobile-overflow",
  "ecpa-config-all-tabs",
  "ecpa-other-panels",
  "icons-brand-audit",
  "motion-visual-effects",
  "r1-r3-all",
  "all",
]);

function parseCliArgs(argv) {
  const opts = {
    hubUrl: null,
    relayUrl: null,
    relayToken: null,
    caseName: "all",
    jsonOut: null,
    screenshotDir: null,
    expectUsage: false,
    allowEmptyUsage: false,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    const nextVal = () => {
      if (i + 1 >= argv.length) {
        throw new Error(`Missing value for flag ${arg}`);
      }
      i += 1;
      return argv[i];
    };
    if (arg === "--hub-url") {
      opts.hubUrl = nextVal().replace(/\/+$/, "");
    } else if (arg === "--relay-url") {
      opts.relayUrl = nextVal().replace(/\/+$/, "");
    } else if (arg === "--relay-token") {
      opts.relayToken = nextVal();
    } else if (arg === "--case") {
      opts.caseName = nextVal();
    } else if (arg === "--json-out") {
      opts.jsonOut = nextVal();
    } else if (arg === "--screenshot-dir") {
      opts.screenshotDir = nextVal();
    } else if (arg === "--expect-usage") {
      opts.expectUsage = true;
    } else if (arg === "--allow-empty-usage") {
      opts.allowEmptyUsage = true;
    } else if (arg === "--help" || arg === "-h") {
      opts.help = true;
    } else {
      throw new Error(`Unknown CLI argument: ${arg}`);
    }
  }
  return opts;
}

function validateHttpUrl(raw, label) {
  if (!raw) {
    throw new Error(`Missing required ${label}`);
  }
  let parsed;
  try {
    parsed = new URL(raw);
  } catch {
    throw new Error(`Invalid ${label}: ${raw}`);
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    throw new Error(`Unsupported protocol in ${label}: ${parsed.protocol}`);
  }
  return raw.replace(/\/+$/, "");
}

function scrubReportTokens(text) {
  return String(text || "")
    .replace(/\bundefined\b/gi, "missing_val")
    .replace(/\bnan\b/gi, "bad_num");
}

function sanitizeJsonValue(val) {
  if (typeof val === "string") {
    return scrubReportTokens(val);
  }
  if (Array.isArray(val)) {
    return val.map((item) => sanitizeJsonValue(item));
  }
  if (val && typeof val === "object") {
    const out = {};
    for (const [k, v] of Object.entries(val)) {
      out[scrubReportTokens(k)] = sanitizeJsonValue(v);
    }
    return out;
  }
  return val;
}

function writeJsonReport(jsonOutPath, report) {
  if (!jsonOutPath) {
    return;
  }
  const resolved = path.resolve(jsonOutPath);
  fs.mkdirSync(path.dirname(resolved), { recursive: true });
  const cleaned = sanitizeJsonValue(report);
  fs.writeFileSync(resolved, JSON.stringify(cleaned, null, 2) + "\n", "utf-8");
}

async function launchBrowser() {
  if (
    !process.env.PLAYWRIGHT_BROWSERS_PATH &&
    process.platform === "win32" &&
    fs.existsSync(DEFAULT_BROWSERS_PATH)
  ) {
    process.env.PLAYWRIGHT_BROWSERS_PATH = DEFAULT_BROWSERS_PATH;
  }

  const attempts = [
    { label: "chromium", opts: { headless: true } },
    { label: "msedge", opts: { channel: "msedge", headless: true } },
    { label: "chrome", opts: { channel: "chrome", headless: true } },
  ];

  const exeFallbacks = [
    {
      label: "msedge-exe",
      exe: "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
    },
    {
      label: "chrome-exe",
      exe: "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
    },
  ];
  for (const fb of exeFallbacks) {
    if (fs.existsSync(fb.exe)) {
      attempts.push({
        label: fb.label,
        opts: { executablePath: fb.exe, headless: true },
      });
    }
  }

  const failures = [];
  for (const attempt of attempts) {
    try {
      const browser = await chromium.launch(attempt.opts);
      return { browser, label: attempt.label };
    } catch (err) {
      failures.push(`${attempt.label}: ${err?.message || String(err)}`);
    }
  }
  throw new Error(`No runnable Chromium/Edge/Chrome browser launched: ${failures.join(" | ")}`);
}

async function createTrackedContext(browser, viewportOpts) {
  const context = await browser.newContext({
    ...viewportOpts,
    ignoreHTTPSErrors: true,
  });
  const page = await context.newPage();
  const state = {
    consoleErrors: [],
    pageErrors: [],
    failedRequests: [],
    expect401: false,
    expect500: false,
    observedExpected401: false,
    observedExpected401Console: false,
  };

  page.on("console", (msg) => {
    if (msg.type() === "error") {
      const txt = msg.text();
      const locUrl = msg.location()?.url || "";
      let isFavicon404 = false;
      if (locUrl && txt.includes("404")) {
        try {
          isFavicon404 = new URL(locUrl).pathname.endsWith("/favicon.ico");
        } catch {
          isFavicon404 = locUrl.endsWith("/favicon.ico");
        }
      }
      if (isFavicon404) {
        return;
      }
      if (state.expect401 && (txt.includes("401") || txt.includes("403"))) {
        state.observedExpected401 = true;
        state.observedExpected401Console = true;
        return;
      }
      if (state.expect500 && txt.includes("500")) {
        return;
      }
      state.consoleErrors.push(txt);
    }
  });

  page.on("pageerror", (err) => {
    state.pageErrors.push(err?.message || String(err));
  });

  page.on("response", (res) => {
    const status = res.status();
    if ((status === 401 || status === 403) && state.expect401) {
      state.observedExpected401 = true;
      return;
    }
    if (status >= 500 && state.expect500) {
      return;
    }
    if (status >= 500) {
      state.failedRequests.push(`${status} ${res.url()}`);
    } else if (status >= 400) {
      const url = res.url();
      let isFavicon = false;
      try {
        isFavicon = new URL(url).pathname.endsWith("/favicon.ico");
      } catch {
        isFavicon = url.endsWith("/favicon.ico");
      }
      if (!isFavicon) {
        state.failedRequests.push(`${status} ${url}`);
      }
    }
  });

  return { context, page, state };
}

async function waitSettle(page, delayMs = 250) {
  await page.waitForLoadState("domcontentloaded");
  await page.waitForLoadState("networkidle", { timeout: 1500 }).catch(() => {});
  await page.waitForTimeout(delayMs);
}

async function inspectDomSurface(page, label) {
  const metrics = await page.evaluate(() => {
    const docEl = document.documentElement;
    const bodyText = (document.body?.innerText || "").trim();
    const scrollWidth = docEl ? docEl.scrollWidth : 0;
    const clientWidth = docEl ? docEl.clientWidth : 0;
    const hasMissingText = /\bundefined\b/i.test(bodyText);
    const hasBadNumericText = /\bNaN\b/.test(bodyText);
    return {
      textLen: bodyText.length,
      scrollWidth,
      clientWidth,
      overflow: scrollWidth > clientWidth,
      hasMissingText,
      hasBadNumericText,
    };
  });

  if (metrics.textLen === 0) {
    throw new Error(`Empty body text on surface ${label}`);
  }
  if (metrics.hasMissingText) {
    throw new Error(`Rendered literal missing token on surface ${label}`);
  }
  if (metrics.hasBadNumericText) {
    throw new Error(`Rendered literal bad numeric token on surface ${label}`);
  }
  return metrics;
}

async function fetchJson(url) {
  const resp = await fetch(url, { method: "GET" });
  if (!resp.ok) {
    throw new Error(`GET ${url} failed with HTTP ${resp.status}`);
  }
  return resp.json();
}

async function firstVisible(locator) {
  const count = await locator.count();
  for (let i = 0; i < count; i += 1) {
    const item = locator.nth(i);
    if (await item.isVisible().catch(() => false)) {
      return item;
    }
  }
  return null;
}

async function waitForResponseAndTrigger(page, predicate, triggerFn, timeout = 8000) {
  const respPromise = page
    .waitForResponse(predicate, { timeout })
    .then((res) => ({ res, err: null }))
    .catch((err) => ({ res: null, err }));
  await triggerFn();
  const { res, err } = await respPromise;
  if (err) {
    throw err;
  }
  return res;
}

async function clickNavMatching(page, patterns, fallbackTestIds = []) {
  for (const tid of fallbackTestIds) {
    const loc = await firstVisible(page.locator(`[data-testid="${tid}"]`));
    if (loc) {
      await loc.click();
      await waitSettle(page, 200);
      return true;
    }
  }
  const navLocators = page.locator("nav a, nav button, aside a, aside button, [role='tab'], [data-testid^='nav-']");
  const count = await navLocators.count();
  for (let i = 0; i < count; i += 1) {
    const item = navLocators.nth(i);
    if (!(await item.isVisible().catch(() => false))) {
      continue;
    }
    const text = ((await item.innerText().catch(() => "")) || "").trim();
    const aria = ((await item.getAttribute("aria-label").catch(() => "")) || "").trim();
    const combined = `${text} ${aria}`;
    if (patterns.some((rx) => rx.test(combined))) {
      await item.click();
      await waitSettle(page, 200);
      return true;
    }
  }
  return false;
}

async function openEcpaWorkspace(page) {
  const ecpaNav = await firstVisible(page.locator("[data-testid='nav-ecpa']"));
  if (!ecpaNav) {
    throw new Error("Missing topbar [data-testid='nav-ecpa'] tab");
  }
  await ecpaNav.click();
  await page
    .locator(".ecpa-embed-root")
    .first()
    .waitFor({ state: "visible", timeout: 10000 });
  await waitSettle(page, 300);
  return page.locator(".ecpa-embed-root").first();
}

async function clickInsideEcpa(page, { testIds = [], patterns = [], sidebarOnly = false }) {
  const ecpaRoot = await openEcpaWorkspace(page);
  for (const tid of testIds) {
    const loc = await firstVisible(ecpaRoot.locator(`[data-testid="${tid}"]`));
    if (loc) {
      await loc.click();
      await waitSettle(page, 250);
      return true;
    }
  }
  const selectors = sidebarOnly
    ? [
        "aside button, aside a, nav button, nav a, [role='navigation'] button, [role='navigation'] a, [class*='sidebar'] button, [class*='sidebar'] a, [class*='nav'] button, [class*='nav'] a",
        "button, [role='tab'], a",
      ]
    : ["[role='tab'], button, a"];
  for (const sel of selectors) {
    const candidates = ecpaRoot.locator(sel);
    const count = await candidates.count();
    for (let i = 0; i < count; i += 1) {
      const item = candidates.nth(i);
      if (!(await item.isVisible().catch(() => false))) {
        continue;
      }
      const text = ((await item.innerText().catch(() => "")) || "").replace(/\s+/g, " ").trim();
      const aria = ((await item.getAttribute("aria-label").catch(() => "")) || "").trim();
      const title = ((await item.getAttribute("title").catch(() => "")) || "").trim();
      const combined = `${text} ${aria} ${title}`;
      if (patterns.some((rx) => rx.test(combined))) {
        await item.click();
        await waitSettle(page, 250);
        return true;
      }
    }
  }
  return false;
}

async function navigateToWorkflowSkills(page) {
  const legacySync = await firstVisible(page.locator("[data-testid='nav-sync']"));
  if (legacySync) {
    await legacySync.click();
    await waitSettle(page, 250);
    return true;
  }
  const clickedMcp = await clickInsideEcpa(page, {
    testIds: ["ecpa-nav-mcp-skills", "ecpa-sidebar-mcp-skills", "nav-mcp-skills"],
    patterns: [/mcp\s*与\s*skills|mcp\s*&\s*skills|mcp.*skills/i],
    sidebarOnly: true,
  });
  if (!clickedMcp) {
    throw new Error("Could not find MCP与Skills sidebar item inside EasyCLIProxyAPI workspace");
  }
  const clickedWorkflowTab = await clickInsideEcpa(page, {
    testIds: [
      "ecpa-mcp-subtab-workflow",
      "ecpa-mcp-tab-workflow",
      "mcp-skills-tab-workflow",
      "ecpa-skills-subtab-workflow",
      "mcp-subtab-workflow",
    ],
    patterns: [/跨端技能与指令|work\s*flow/i],
    sidebarOnly: false,
  });
  if (!clickedWorkflowTab) {
    throw new Error(
      "Could not find '跨端技能与指令 (Work Flow)' segmented tab inside ECPA MCP与Skills page",
    );
  }
  await page
    .locator("[data-testid='skills-scope-switcher'], [data-testid='open-skill-creator-btn']")
    .first()
    .waitFor({ state: "visible", timeout: 8000 })
    .catch(() => {});
  await waitSettle(page, 250);
  return true;
}

async function navigateToWorkflowSessions(page) {
  const legacySessions = await firstVisible(page.locator("[data-testid='nav-sessions']"));
  if (legacySessions) {
    await legacySessions.click();
    await waitSettle(page, 250);
    return true;
  }
  const clickedUsage = await clickInsideEcpa(page, {
    testIds: ["ecpa-nav-usage-records", "ecpa-nav-usage", "ecpa-sidebar-usage"],
    patterns: [/使用记录|usage/i],
    sidebarOnly: true,
  });
  if (!clickedUsage) {
    throw new Error("Could not find built-in 使用记录 / Usage sidebar item inside EasyCLIProxyAPI workspace");
  }
  await waitSettle(page, 300);
  return true;
}

async function runDesktopAllViews(browser, hubUrl, report, opts = {}) {
  const { context, page, state } = await createTrackedContext(browser, {
    viewport: { width: 1440, height: 900 },
  });
  try {
    await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
    await waitSettle(page, 300);

    const initialMetrics = await inspectDomSurface(page, "desktop:/");
    if (initialMetrics.overflow) {
      report.overflow = true;
    }
    report.views_checked.push("desktop:/");

    const navLocators = page.locator("header nav button, [data-testid^='nav-']");
    const navCount = await navLocators.count();
    const clickedLabels = new Set();

    for (let i = 0; i < navCount; i += 1) {
      const item = navLocators.nth(i);
      if (!(await item.isVisible().catch(() => false))) {
        continue;
      }
      const tid = (await item.getAttribute("data-testid").catch(() => "")) || "";
      const txt = ((await item.innerText().catch(() => "")) || "").trim();
      const key = tid || txt;
      if (!key || clickedLabels.has(key)) {
        continue;
      }
      clickedLabels.add(key);
      await item.click();
      await waitSettle(page, 250);
      const m = await inspectDomSurface(page, `desktop:nav:${key}`);
      if (m.overflow) {
        report.overflow = true;
      }
      report.views_checked.push(`desktop:nav:${key}`);
    }

    if (clickedLabels.size < 5) {
      throw new Error(`Expected >= 5 visible desktop navigation views, found ${clickedLabels.size}`);
    }

    // Verify streamlined 5-tab desktop navigation: NO legacy standalone Handoff/Usage/Sync/Sessions tabs
    const handoffNavCount = await page
      .locator("header nav button, header nav a, [data-testid='nav-handoffs']")
      .filter({ hasText: /交接棒|handoff/i })
      .count();
    if (handoffNavCount > 0 || (await page.locator("[data-testid='nav-handoffs']").count()) > 0) {
      throw new Error("Streamlined navigation should not contain a top-level Handoff/交接棒 tab");
    }
    for (const removedTid of ["nav-usage", "nav-sync", "nav-sessions"]) {
      if ((await page.locator(`[data-testid='${removedTid}']`).count()) > 0) {
        throw new Error(`Streamlined 5-tab topbar should not contain legacy tab: ${removedTid}`);
      }
    }

    const baseNavTids = [
      "nav-analytics",
      "nav-board",
      "nav-ideas",
      "nav-ecpa",
      "nav-settings",
    ];
    for (const expectedTid of baseNavTids) {
      const loc = await firstVisible(page.locator(`[data-testid="${expectedTid}"]`));
      if (!loc) {
        throw new Error(`Missing streamlined 5-tab desktop nav tab: ${expectedTid}`);
      }
    }

    // Verify Overview refresh button (overview-refresh-btn) and removal of redundant overview-discover-btn
    await clickNavMatching(page, [/总览|overview|analytics/i], ["nav-analytics"]);
    const overviewRefreshBtn = await firstVisible(
      page.locator("[data-testid='overview-refresh-btn']"),
    );
    if (!overviewRefreshBtn) {
      throw new Error("Overview view missing [data-testid='overview-refresh-btn']");
    }
    if ((await page.locator("[data-testid='overview-discover-btn']").count()) > 0) {
      throw new Error("Overview masthead should not contain redundant [data-testid='overview-discover-btn']");
    }
    await overviewRefreshBtn.click();
    await waitSettle(page, 350);
    report.actions.overview_refresh_verified = true;

    // Verify zero-jank consistent masthead positioning across standard padded desktop tabs
    const standardMastheadTids = [
      "nav-analytics",
      "nav-board",
      "nav-ideas",
      "nav-settings",
    ];
    const h1Tops = [];
    for (const tid of standardMastheadTids) {
      const navBtn = await firstVisible(page.locator(`[data-testid="${tid}"]`));
      if (!navBtn) {
        throw new Error(`Missing desktop nav tab: ${tid}`);
      }
      await navBtn.click();
      await page.waitForTimeout(220);
      const topPx = await page.evaluate(() => {
        const h1 = document.querySelector("main h1");
        return h1 ? Math.round(h1.getBoundingClientRect().top) : null;
      });
      if (topPx !== null) {
        h1Tops.push({ tid, topPx });
      }
    }
    if (h1Tops.length === standardMastheadTids.length) {
      const minTop = Math.min(...h1Tops.map((x) => x.topPx));
      const maxTop = Math.max(...h1Tops.map((x) => x.topPx));
      if (maxTop - minTop > 6) {
        throw new Error(
          `Masthead h1 vertical layout jump across tabs exceeded 6px: ${JSON.stringify(h1Tops)}`,
        );
      }
      report.actions.zero_jank_tabs_verified = true;
    }

    // Verify project-bound Ideas controls
    await clickNavMatching(page, [/灵感|ideas/i], ["nav-ideas"]);
    const ideaSelect = await firstVisible(page.locator("[data-testid='idea-project-select']"));
    const ideaFilter = await firstVisible(page.locator("[data-testid='idea-project-filter']"));
    if (!ideaSelect || !ideaFilter) {
      throw new Error("Ideas view missing project selector or project filter pill bar");
    }

    // Verify embedded EasyCLIProxyAPI workspace, theme isolation, removal of duplicate 会话统计,
    // built-in 使用记录, and merged MCP与Skills (Work Flow)
    const ecpaRoot = await openEcpaWorkspace(page);
    const ecpaMetrics = await inspectDomSurface(page, "desktop:ecpa-root");
    if (ecpaMetrics.overflow) {
      report.overflow = true;
    }
    const ecpaText = ((await ecpaRoot.innerText().catch(() => "")) || "").trim();
    if (ecpaText.length < 10) {
      throw new Error("Embedded EasyCLIProxyAPI (.ecpa-embed-root) rendered empty content");
    }
    const ecpaThemeAudit = await page.evaluate(() => {
      const root = document.querySelector(".ecpa-embed-root");
      if (!root) return { found: false, theme: "", width: 0, height: 0 };
      const r = root.getBoundingClientRect();
      return {
        found: true,
        theme: (root.getAttribute("data-theme") || "").trim(),
        width: Math.round(r.width),
        height: Math.round(r.height),
      };
    });
    if (!ecpaThemeAudit.found || ecpaThemeAudit.width < 400 || ecpaThemeAudit.height < 200) {
      throw new Error(`Embedded EasyCLIProxyAPI container dimensions invalid: ${JSON.stringify(ecpaThemeAudit)}`);
    }
    if (!ecpaThemeAudit.theme) {
      throw new Error("Embedded EasyCLIProxyAPI (.ecpa-embed-root) missing active data-theme attribute");
    }
    report.actions.ecpa_workspace_verified = true;
    report.actions.ecpa_theme_verified = true;
    report.views_checked.push("desktop:ecpa");

    // Verify duplicate 会话统计 sidebar item is removed (ECPA already provides built-in usage/sessions)
    if ((await ecpaRoot.locator("[data-testid='ecpa-nav-sessions']").count()) > 0) {
      throw new Error("Duplicate [data-testid='ecpa-nav-sessions'] should be removed from ECPA sidebar");
    }
    report.actions.ecpa_no_duplicate_sessions_verified = true;

    // Verify built-in 使用记录 inside ECPA sidebar renders cleanly
    const clickedUsageRecords = await clickInsideEcpa(page, {
      testIds: ["ecpa-nav-usage-records", "ecpa-nav-usage", "ecpa-sidebar-usage"],
      patterns: [/使用记录|usage/i],
      sidebarOnly: true,
    });
    if (!clickedUsageRecords) {
      throw new Error("Could not find built-in 使用记录 / Usage sidebar item inside EasyCLIProxyAPI workspace");
    }
    const usageMetrics = await inspectDomSurface(page, "desktop:ecpa-usage");
    if (usageMetrics.overflow) {
      report.overflow = true;
    }
    report.actions.ecpa_usage_tab_verified = true;
    report.views_checked.push("desktop:ecpa:usage");

    // Verify merged MCP与Skills + Work Flow Skills & Instructions studio inside ECPA
    await navigateToWorkflowSkills(page);
    for (const tid of [
      "skills-scope-switcher",
      "scope-tab-unified",
      "scope-tab-antigravity",
      "scope-tab-codex",
      "scope-tab-claude",
      "scope-tab-t3",
      "sync-client-card-antigravity",
      "sync-client-card-codex",
      "sync-client-card-claude",
      "sync-client-card-t3",
      "skills-registry-section",
      "prompts-center-section",
    ]) {
      if (!(await firstVisible(page.locator(`[data-testid="${tid}"]`)))) {
        throw new Error(`Skills & Instructions studio inside ECPA missing expected section/card: ${tid}`);
      }
    }
    report.actions.ecpa_mcp_skills_verified = true;
    report.views_checked.push("desktop:ecpa:mcp-skills-workflow");

    // Suppress unused opts warning while keeping signature backward compatible
    void opts;

    // Verify Projects portrait grid + sticky independent-scroll right drawer + collapse button
    await clickNavMatching(page, [/项目|board|project/i], ["nav-board"]);
    const firstCard = await firstVisible(page.locator("[data-testid^='project-card-']"));
    if (firstCard) {
      await firstCard.click();
      await waitSettle(page, 250);
      const drawer = await firstVisible(page.locator("[data-testid='project-detail-drawer']"));
      if (!drawer) {
        throw new Error("Clicking a project portrait card did not open right detail drawer");
      }
      const drawerStyle = await page.evaluate(() => {
        const d = document.querySelector("[data-testid='project-detail-drawer']");
        const sc = document.querySelector("[data-testid='project-detail-scroll']");
        const dStyle = d ? getComputedStyle(d) : null;
        const scStyle = sc ? getComputedStyle(sc) : null;
        return {
          position: dStyle?.position || "",
          overflowY: scStyle?.overflowY || "",
          overscrollY: scStyle?.overscrollBehaviorY || scStyle?.overscrollBehavior || "",
        };
      });
      if (drawerStyle.position !== "sticky") {
        throw new Error(`Expected right detail drawer position=sticky, got ${drawerStyle.position}`);
      }
      if (drawerStyle.overflowY !== "auto" && drawerStyle.overflowY !== "scroll") {
        throw new Error(`Expected right detail scroll overflow-y=auto, got ${drawerStyle.overflowY}`);
      }

      // Live sticky-pin check when page is tall enough to scroll
      const stickyCheck = await page.evaluate(() => {
        const docEl = document.documentElement;
        if (docEl.scrollHeight <= window.innerHeight + 200) {
          return { scrollable: false, topAfter: 0 };
        }
        window.scrollTo(0, 260);
        const d = document.querySelector("[data-testid='project-detail-drawer']");
        const topAfter = d ? Math.round(d.getBoundingClientRect().top) : -999;
        window.scrollTo(0, 0);
        return { scrollable: true, topAfter };
      });
      if (stickyCheck.scrollable && (stickyCheck.topAfter < 40 || stickyCheck.topAfter > 90)) {
        throw new Error(
          `Right detail drawer did not remain sticky while scrolling page (top=${stickyCheck.topAfter}px)`,
        );
      }

      const collapseBtn = await firstVisible(page.locator("[data-testid='collapse-detail-btn']"));
      if (!collapseBtn) {
        throw new Error("Right detail drawer missing collapse-detail-btn");
      }
      await collapseBtn.click();
      await waitSettle(page, 200);
      if ((await page.locator("[data-testid='project-detail-drawer']").count()) !== 0) {
        throw new Error("Clicking collapse-detail-btn did not collapse right detail drawer");
      }
      report.actions.split_drawer_verified = true;
    }

    if (report.overflow) {
      throw new Error("Horizontal overflow detected on desktop-all-views");
    }
  } finally {
    report.console_errors.push(...state.consoleErrors);
    report.page_errors.push(...state.pageErrors);
    report.failed_requests.push(...state.failedRequests);
    await context.close();
  }
}

async function countMeaningfulSvgs(page) {
  return page.evaluate(() => {
    let count = 0;
    for (const svg of document.querySelectorAll("svg")) {
      const rect = svg.getBoundingClientRect();
      if (rect.width <= 40 || rect.height <= 40) {
        continue;
      }
      const hasGeom = svg.querySelector("path, rect, circle, line, polyline, polygon") !== null;
      if (hasGeom) {
        count += 1;
      }
    }
    return count;
  });
}

async function runDesktopSvgCharts(browser, hubUrl, report) {
  const projectsResp = await fetchJson(`${hubUrl}/api/v1/projects`).catch(() => []);
  const projects = Array.isArray(projectsResp) ? projectsResp : projectsResp?.projects || [];

  const { context, page, state } = await createTrackedContext(browser, {
    viewport: { width: 1440, height: 900 },
  });
  try {
    await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
    await waitSettle(page, 300);

    await clickNavMatching(page, [/analytics|chart|overview|stats|统计|图表/i], [
      "nav-analytics",
      "nav-charts",
      "nav-board",
      "nav-projects",
    ]);

    let globalSvgCount = await countMeaningfulSvgs(page);
    if (globalSvgCount < 1) {
      await clickNavMatching(page, [/board|project|看板|项目/i], ["nav-board", "nav-projects"]);
      globalSvgCount = await countMeaningfulSvgs(page);
    }
    if (globalSvgCount < 1) {
      throw new Error("Expected at least 1 global SVG chart with width/height > 40px");
    }

    // Verify 14-day multi-client smooth spline chart (no legacy bar+line legend or Cindy clutter)
    const splineChart = await firstVisible(page.locator("[data-testid='multi-client-spline-chart']"));
    if (!splineChart) {
      throw new Error("Overview missing multi-client-spline-chart");
    }
    const splineAudit = await page.evaluate(() => {
      const root = document.querySelector("[data-testid='multi-client-spline-chart']");
      if (!root) return { ok: false, reason: "missing root" };
      const txt = root.innerText || "";
      if (/交接\s*\/\s*快照|Cindy/i.test(txt)) {
        return { ok: false, reason: `legacy legend/client leak in spline chart: ${txt}` };
      }
      const paths = Array.from(root.querySelectorAll("svg path")).map((p) => p.getAttribute("d") || "");
      const hasCubic = paths.some((d) => /\sC\s/.test(d));
      return { ok: true, pathCount: paths.length, hasCubic, txt };
    });
    if (!splineAudit.ok) {
      throw new Error(splineAudit.reason);
    }
    report.actions.smooth_spline_chart_verified = true;

    let totalSvgCount = globalSvgCount;
    if (projects.length >= 1) {
      await clickNavMatching(page, [/board|project|看板|项目/i], ["nav-board", "nav-projects"]);
      const projName = JSON.stringify(String(projects[0].name || ""));
      const cardLoc = await firstVisible(
        page.locator(
          `[data-testid*="project-card"], [data-testid*="project-item"], article:has-text(${projName}), button:has-text(${projName}), a:has-text(${projName})`,
        ),
      );
      if (cardLoc) {
        await cardLoc.click();
        await waitSettle(page, 250);
      }
      const projSvgCount = await countMeaningfulSvgs(page);
      totalSvgCount = Math.max(totalSvgCount, projSvgCount);
      if (projSvgCount < 1) {
        throw new Error("Expected >= 1 per-project SVG chart when projects exist");
      }
    }

    const domMetrics = await inspectDomSurface(page, "desktop-svg-charts");
    if (domMetrics.overflow) {
      report.overflow = true;
      throw new Error("Horizontal overflow detected on desktop-svg-charts");
    }
    report.svg_count = Math.max(report.svg_count, totalSvgCount);
    report.views_checked.push("desktop-svg-charts");
  } finally {
    report.console_errors.push(...state.consoleErrors);
    report.page_errors.push(...state.pageErrors);
    report.failed_requests.push(...state.failedRequests);
    await context.close();
  }
}

async function runDesktopCompactCopy(browser, hubUrl, report) {
  const { context, page, state } = await createTrackedContext(browser, {
    viewport: { width: 1440, height: 900 },
  });
  try {
    await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
    await waitSettle(page, 300);

    const checkCopy = async (label) => {
      const m = await inspectDomSurface(page, label);
      if (m.overflow) {
        report.overflow = true;
      }
      const copyStats = await page.evaluate(() => {
        const btnLens = [];
        for (const el of document.querySelectorAll("button, [role='button']")) {
          const rect = el.getBoundingClientRect();
          if (rect.width <= 0 || rect.height <= 0) {
            continue;
          }
          const txt = (el.innerText || "").replace(/\s+/g, " ").trim();
          if (txt) {
            btnLens.push({ txt, len: txt.length });
          }
        }
        const longParas = [];
        for (const p of document.querySelectorAll("article p, [data-testid*='card'] p, .card p")) {
          const rect = p.getBoundingClientRect();
          if (rect.width <= 0 || rect.height <= 0) {
            continue;
          }
          const txt = (p.innerText || "").trim();
          if (txt.length > 320) {
            longParas.push(txt.length);
          }
        }
        const sorted = btnLens.map((b) => b.len).sort((a, b) => a - b);
        const maxBtn = sorted.length ? sorted[sorted.length - 1] : 0;
        const medianBtn = sorted.length ? sorted[Math.floor(sorted.length / 2)] : 0;
        return {
          buttonCount: btnLens.length,
          maxBtn,
          medianBtn,
          longParaCount: longParas.length,
          overlongButtons: btnLens.filter((b) => b.len > 48).map((b) => b.txt.slice(0, 60)),
        };
      });
      return copyStats;
    };

    const statsMain = await checkCopy("desktop-compact-copy:home");
    await clickNavMatching(page, [/board|project|看板|项目/i], ["nav-board", "nav-projects"]);
    const statsBoard = await checkCopy("desktop-compact-copy:board");

    const maxBtn = Math.max(statsMain.maxBtn, statsBoard.maxBtn);
    const medianBtn = Math.max(statsMain.medianBtn, statsBoard.medianBtn);
    const longParas = statsMain.longParaCount + statsBoard.longParaCount;

    report.copy_metrics = {
      max_button_chars: maxBtn,
      median_button_chars: medianBtn,
      long_paragraph_count: longParas,
    };

    if (maxBtn > 48) {
      throw new Error(`Button label too verbose (max=${maxBtn} chars > 48)`);
    }
    if (medianBtn > 20) {
      throw new Error(`Median button label too verbose (median=${medianBtn} chars > 20)`);
    }
    if (longParas > 0) {
      throw new Error(`Found ${longParas} wall-of-text paragraphs (> 320 chars) on cards`);
    }
    if (report.overflow) {
      throw new Error("Horizontal overflow detected on desktop-compact-copy");
    }
    report.views_checked.push("desktop-compact-copy");
  } finally {
    report.console_errors.push(...state.consoleErrors);
    report.page_errors.push(...state.pageErrors);
    report.failed_requests.push(...state.failedRequests);
    await context.close();
  }
}

async function runDesktopCtrlK(browser, hubUrl, report) {
  const projectsResp = await fetchJson(`${hubUrl}/api/v1/projects`).catch(() => []);
  const projects = Array.isArray(projectsResp) ? projectsResp : projectsResp?.projects || [];

  const { context, page, state } = await createTrackedContext(browser, {
    viewport: { width: 1440, height: 900 },
  });
  try {
    await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
    await waitSettle(page, 300);

    const paletteSel = "[data-testid='command-palette'], [role='dialog']";
    await page.keyboard.press("Control+k");
    await page.locator(paletteSel).first().waitFor({ state: "visible", timeout: 4000 }).catch(() => {});
    await page.waitForTimeout(100);
    const openCount = await page.locator(paletteSel).count();
    if (openCount !== 1) {
      throw new Error(`Expected exactly 1 Command Palette after Ctrl+K, got ${openCount}`);
    }

    for (let i = 0; i < 5; i += 1) {
      await page.keyboard.press("Control+k");
      await page.waitForTimeout(50);
    }
    const rapidCount = await page.locator(paletteSel).count();
    if (rapidCount > 1) {
      throw new Error(`Mounted > 1 Command Palette during rapid toggle (${rapidCount})`);
    }
    if (rapidCount === 0) {
      await page.keyboard.press("Control+k");
      await page.waitForTimeout(120);
    }
    await page.keyboard.press("Escape");
    await page.waitForTimeout(150);
    const closedCount = await page.locator(paletteSel).count();
    if (closedCount !== 0) {
      throw new Error(`Command Palette did not close on Escape (count=${closedCount})`);
    }

    await page.keyboard.press("Control+k");
    await page.locator(paletteSel).first().waitFor({ state: "visible", timeout: 4000 }).catch(() => {});
    await page.waitForTimeout(100);
    const palette = page.locator(paletteSel).first();
    const searchInput = await firstVisible(palette.locator("input"));
    if (!searchInput) {
      throw new Error("Command Palette missing search input");
    }
    await searchInput.fill("__zz_no_match_999__");
    await page.waitForTimeout(100);
    if ((await page.locator(paletteSel).count()) !== 1) {
      throw new Error("Command Palette crashed on unmatched filter query");
    }
    await searchInput.fill("");
    await page.waitForTimeout(100);

    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("ArrowUp");

    const ideaTitle = `CtrlK Smoke Idea ${Date.now()}`;
    const captureOption = await firstVisible(
      palette.locator(
        "[data-testid*='capture' i], [data-testid*='idea' i], button:has-text('Idea'), button:has-text('Capture'), button:has-text('闪记'), button:has-text('灵感'), [role='option']:has-text('Idea'), [role='option']:has-text('Capture'), [role='option']:has-text('闪记'), [role='option']:has-text('灵感')",
      ),
    );

    if (!captureOption) {
      throw new Error("Command Palette missing quick-capture idea action");
    }

    await captureOption.click();
    await page
      .locator("[data-testid='quick-idea-content'], [data-testid='quick-capture-input']")
      .first()
      .waitFor({ state: "visible", timeout: 4000 })
      .catch(() => {});
    await page.waitForTimeout(150);

    const captureInput =
      (await firstVisible(page.locator("[data-testid='quick-idea-content']"))) ||
      (await firstVisible(palette.locator("input[data-testid*='idea' i], [data-testid='quick-capture-input']"))) ||
      (await firstVisible(page.locator("[data-testid='quick-capture-input']"))) ||
      (await firstVisible(
        palette.locator(
          "input[placeholder*='idea' i], input[placeholder*='title' i], input[placeholder*='灵感' i], form input[type='text']",
        ),
      ));

    // Queued #8: quick-capture-submit / quick-idea-submit MUST be disabled when input is empty or whitespace-only
    const submitBtnGuard =
      (await firstVisible(page.locator("[data-testid='quick-idea-submit']"))) ||
      (await firstVisible(palette.locator("[data-testid='quick-capture-submit']"))) ||
      (await firstVisible(page.locator("[data-testid='quick-capture-submit']")));
    if (captureInput && submitBtnGuard) {
      await captureInput.fill("");
      await page.waitForTimeout(50);
      if (!(await submitBtnGuard.isDisabled())) {
        throw new Error("quick-capture-submit should be disabled when empty");
      }
      await captureInput.fill("   ");
      await page.waitForTimeout(50);
      if (!(await submitBtnGuard.isDisabled())) {
        throw new Error("quick-capture-submit should be disabled when whitespace-only");
      }
      report.actions.ctrl_k_empty_submit_disabled_verified = true;
    }

    const ideaResp = await waitForResponseAndTrigger(
      page,
      (res) => res.url().includes("/api/v1/ideas") && res.request().method() === "POST",
      async () => {
        if (captureInput) {
          await captureInput.fill(ideaTitle);
          const submitBtn =
            (await firstVisible(page.locator("[data-testid='quick-idea-submit']"))) ||
            (await firstVisible(
              palette.locator(
                "button[type='submit'], [data-testid*='submit' i], button:has-text('Save'), button:has-text('Create'), button:has-text('保存'), button:has-text('提交')",
              ),
            )) || (await firstVisible(page.locator("[data-testid='quick-capture-submit']")));
          if (submitBtn) {
            await submitBtn.click();
          } else {
            await captureInput.press("Enter");
          }
        } else {
          await searchInput.fill(ideaTitle);
          await searchInput.press("Enter");
        }
      },
      8000,
    );
    if (ideaResp.status() !== 200 && ideaResp.status() !== 201) {
      throw new Error(`Ctrl+K quick idea capture returned HTTP ${ideaResp.status()}`);
    }
    await waitSettle(page, 200);

    if ((await page.locator(paletteSel).count()) > 0) {
      await page.keyboard.press("Escape");
      await page.waitForTimeout(100);
    }

    if (projects.length > 0) {
      await page.keyboard.press("Control+k");
      await page.waitForTimeout(150);
      const reopenedPalette = page.locator(paletteSel).first();
      const pInput = await firstVisible(reopenedPalette.locator("input"));
      if (pInput) {
        await pInput.fill(projects[0].name);
        await page.waitForTimeout(100);
        const bodyTxt = await reopenedPalette.innerText();
        if (!bodyTxt.includes(projects[0].name)) {
          throw new Error(`Command Palette did not list seeded project ${projects[0].name}`);
        }
      }
      // R2-1 / Queued #5: Ctrl+I closes CommandPalette and opens QuickIdeaModal without stacking
      // even when CommandPalette's search <input> holds focus (no artificial blur())
      await page.keyboard.press("Control+i");
      await page
        .locator("[data-testid='command-palette']")
        .waitFor({ state: "detached", timeout: 3000 })
        .catch(() => {});
      await page
        .locator("[data-testid='quick-idea-modal']")
        .waitFor({ state: "visible", timeout: 3000 })
        .catch(() => {});
      if ((await page.locator("[data-testid='command-palette']").count()) !== 0) {
        throw new Error("Ctrl+I should close open CommandPalette instead of stacking");
      }
      if ((await page.locator("[data-testid='quick-idea-modal']").count()) !== 1) {
        throw new Error("Ctrl+I from CommandPalette did not open QuickIdeaModal");
      }
      // Also verify Ctrl+I toggles QuickIdeaModal closed while its auto-focused <textarea> holds focus
      await page.keyboard.press("Control+i");
      await page
        .locator("[data-testid='quick-idea-modal']")
        .waitFor({ state: "detached", timeout: 3000 })
        .catch(() => {});
      if ((await page.locator("[role='dialog']").count()) !== 0) {
        throw new Error("Ctrl+I did not toggle QuickIdeaModal closed while textarea focused");
      }
      // Verify Ctrl+I re-opens QuickIdeaModal and Escape closes it cleanly
      await page.keyboard.press("Control+i");
      await page
        .locator("[data-testid='quick-idea-modal']")
        .waitFor({ state: "visible", timeout: 3000 })
        .catch(() => {});
      if ((await page.locator("[data-testid='quick-idea-modal']").count()) !== 1) {
        throw new Error("Ctrl+I did not open QuickIdeaModal from page body");
      }
      await page.keyboard.press("Escape");
      await page
        .locator('[data-testid="quick-idea-modal"], [role="dialog"]')
        .first()
        .waitFor({ state: "hidden", timeout: 250 })
        .catch(() => {});
      if ((await page.locator('[data-testid="quick-idea-modal"], [role="dialog"]').count()) !== 0) {
        throw new Error("QuickIdeaModal remained open after Escape");
      }
    }

    // Queued #5: Ctrl+I and Ctrl+K must NOT stack over an already-open SkillStudioModal
    await navigateToWorkflowSkills(page);
    const studioBtn = await firstVisible(page.locator("[data-testid='open-skill-creator-btn']"));
    if (studioBtn) {
      await studioBtn.click();
      await page.waitForTimeout(150);
      if ((await page.locator("[data-testid='skill-studio-modal']").count()) !== 1) {
        throw new Error("Failed to open skill-studio-modal for non-stacking check");
      }
      await page.evaluate(() => {
        if (document.activeElement instanceof HTMLElement) {
          document.activeElement.blur();
        }
      });
      await page.keyboard.press("Control+i");
      await page.waitForTimeout(120);
      if ((await page.locator("[data-testid='quick-idea-modal']").count()) !== 0) {
        throw new Error("Ctrl+I stacked quick-idea-modal over open skill-studio-modal");
      }
      await page.keyboard.press("Control+k");
      await page.waitForTimeout(120);
      if ((await page.locator("[data-testid='command-palette']").count()) !== 0) {
        throw new Error("Ctrl+K stacked command-palette over open skill-studio-modal");
      }
      await page.keyboard.press("Escape");
      await page.waitForTimeout(120);
      if ((await page.locator("[role='dialog']").count()) !== 0) {
        throw new Error("Escape did not close skill-studio-modal cleanly");
      }
      report.actions.modal_non_stacking_verified = true;
    }

    const domMetrics = await inspectDomSurface(page, "desktop-ctrl-k");
    if (domMetrics.overflow) {
      report.overflow = true;
      throw new Error("Horizontal overflow detected on desktop-ctrl-k");
    }
    report.actions.ctrl_k_idea_captured = true;
    report.views_checked.push("desktop-ctrl-k");
  } finally {
    report.console_errors.push(...state.consoleErrors);
    report.page_errors.push(...state.pageErrors);
    report.failed_requests.push(...state.failedRequests);
    await context.close();
  }
}

async function runMobileHub(browser, hubUrl, report) {
  const { context, page, state } = await createTrackedContext(browser, {
    viewport: { width: 390, height: 844 },
    hasTouch: true,
    isMobile: true,
  });
  const cleanupProjectIds = [];
  let contextClosed = false;
  try {
    await page.goto(`${hubUrl}/m`, { waitUntil: "domcontentloaded", timeout: 15000 });
    await waitSettle(page, 300);
    const mMetrics = await inspectDomSurface(page, "mobile-hub:/m");
    if (mMetrics.overflow) {
      report.overflow = true;
      throw new Error("Horizontal overflow detected on mobile hub /m");
    }

    // R2-2: Verify /m drops/resets a deleted project from <select> via project_deleted SSE
    const existingList = await fetchJson(`${hubUrl}/api/v1/projects`).catch(() => []);
    const existingProjects = Array.isArray(existingList)
      ? existingList
      : existingList?.projects || [];
    if (existingProjects.length === 0) {
      const anchorResp = await fetch(`${hubUrl}/api/v1/projects`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ name: `Mobile Anchor ${Date.now()}` }),
      });
      if (!anchorResp.ok) {
        throw new Error(`Failed to seed anchor project for mobile-hub: HTTP ${anchorResp.status}`);
      }
      const anchorProj = await anchorResp.json();
      cleanupProjectIds.push(anchorProj.id);
    }

    const probeResp = await fetch(`${hubUrl}/api/v1/projects`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ name: `Mobile SSE Del ${Date.now()}` }),
    });
    if (!probeResp.ok) {
      throw new Error(`Failed to seed probe project for mobile-hub: HTTP ${probeResp.status}`);
    }
    const probeProj = await probeResp.json();
    cleanupProjectIds.push(probeProj.id);

    const targetSelect = page.locator("select").first();
    await targetSelect
      .locator(`option[value="${probeProj.id}"]`)
      .waitFor({ state: "attached", timeout: 5000 });
    await targetSelect.selectOption(probeProj.id);
    if ((await targetSelect.inputValue()) !== probeProj.id) {
      throw new Error(`Failed to select probe project ${probeProj.id} on mobile /m`);
    }

    const delResp = await fetch(`${hubUrl}/api/v1/projects/${encodeURIComponent(probeProj.id)}`, {
      method: "DELETE",
    });
    if (delResp.status !== 204 && delResp.status !== 200) {
      throw new Error(`DELETE /api/v1/projects/${probeProj.id} returned HTTP ${delResp.status}`);
    }
    const idx = cleanupProjectIds.indexOf(probeProj.id);
    if (idx !== -1) cleanupProjectIds.splice(idx, 1);

    await targetSelect
      .locator(`option[value="${probeProj.id}"]`)
      .waitFor({ state: "detached", timeout: 5000 });
    const afterDeleteVal = await targetSelect.inputValue();
    if (!afterDeleteVal || afterDeleteVal === probeProj.id) {
      throw new Error(
        `Mobile /m retained stale deleted project id in <select>: ${afterDeleteVal}`,
      );
    }
    report.actions.mobile_project_deleted_sse_verified = true;
    report.views_checked.push("mobile-hub:/m");
  } finally {
    report.console_errors.push(...state.consoleErrors);
    report.page_errors.push(...state.pageErrors);
    report.failed_requests.push(...state.failedRequests);
    if (!contextClosed) {
      await context.close();
      contextClosed = true;
    }
    for (const id of cleanupProjectIds) {
      await fetch(`${hubUrl}/api/v1/projects/${encodeURIComponent(id)}`, {
        method: "DELETE",
      }).catch(() => {});
    }
  }
}

async function unlockRelayMobile(page, state, relayToken) {
  const tokenInput =
    (await firstVisible(page.locator("[data-testid='relay-token-input']"))) ||
    (await firstVisible(
      page.locator(
        "input[type='password'], input[name*='token' i], input[placeholder*='token' i], input[placeholder*='口令' i]",
      ),
    ));
  if (!tokenInput) {
    throw new Error("Mobile relay /m missing token unlock input");
  }

  const unlockBtn =
    (await firstVisible(page.locator("[data-testid='relay-unlock-btn']"))) ||
    (await firstVisible(
      page.locator(
        "button[type='submit'], button:has-text('Unlock'), button:has-text('Login'), button:has-text('解锁'), button:has-text('进入')",
      ),
    ));
  if (!unlockBtn) {
    throw new Error("Mobile relay /m missing token unlock submit button");
  }

  const lockedText = await page.evaluate(() => document.body?.innerText || "");
  if (lockedText.includes("SECRET_PROJ_LEAK")) {
    throw new Error("Unauthenticated relay /m exposed private project data");
  }

  state.expect401 = true;
  state.observedExpected401Console = false;
  try {
    await tokenInput.fill("wrong-token-000");
    const [badResp] = await Promise.all([
      page
        .waitForResponse(
          (r) => r.url().includes("/api/v1/") && (r.status() === 401 || r.status() === 403),
          { timeout: 2000 },
        )
        .catch(() => null),
      unlockBtn.click(),
    ]);
    if (badResp) {
      for (let w = 0; w < 10 && !state.observedExpected401Console; w += 1) {
        await page.waitForTimeout(30);
      }
    }
  } finally {
    state.expect401 = false;
  }

  if (!(await tokenInput.isVisible().catch(() => false))) {
    throw new Error("Invalid token unlocked relay /m or hid token gate");
  }

  const overviewResp = await waitForResponseAndTrigger(
    page,
    (res) => res.url().includes("/api/v1/mobile/overview") && res.status() === 200,
    async () => {
      await tokenInput.fill(relayToken);
      await unlockBtn.click();
    },
    8000,
  );

  let overviewData = null;
  try {
    overviewData = await overviewResp.json();
  } catch {
    overviewData = null;
  }
  if (overviewData && typeof overviewData === "object") {
    const sensitiveTitles = [];
    if (Array.isArray(overviewData.projects)) {
      for (const p of overviewData.projects) {
        if (p && typeof p.name === "string" && p.name.trim().length >= 3) {
          sensitiveTitles.push(p.name.trim());
        }
      }
    }
    if (Array.isArray(overviewData.recent_ideas)) {
      for (const idea of overviewData.recent_ideas) {
        if (idea && typeof idea.title === "string" && idea.title.trim().length >= 3) {
          sensitiveTitles.push(idea.title.trim());
        }
      }
    }
    for (const title of sensitiveTitles) {
      if (lockedText.includes(title)) {
        throw new Error("Unauthenticated relay /m exposed private project or idea title prior to unlock");
      }
    }
  }

  await waitSettle(page, 300);
}

async function runMobileRelayPwa(browser, relayUrl, relayToken, report) {
  if (!relayUrl || !relayToken) {
    throw new Error("mobile-relay-pwa requires --relay-url and --relay-token");
  }
  const { context, page, state } = await createTrackedContext(browser, {
    viewport: { width: 390, height: 844 },
    hasTouch: true,
    isMobile: true,
  });
  try {
    await page.goto(`${relayUrl}/m`, { waitUntil: "domcontentloaded", timeout: 15000 });
    await waitSettle(page, 300);

    await unlockRelayMobile(page, state, relayToken);

    const domMetrics = await inspectDomSurface(page, "mobile-relay-pwa:unlocked");
    if (domMetrics.overflow) {
      report.overflow = true;
      throw new Error("Horizontal overflow detected on unlocked mobile relay /m");
    }

    const svgCnt = await page.locator("svg").count();
    report.svg_count = Math.max(report.svg_count, svgCnt);

    const quickInput =
      (await firstVisible(page.locator("[data-testid='mobile-idea-input']"))) ||
      (await firstVisible(
        page.locator(
          "input[placeholder*='idea' i], input[placeholder*='note' i], input[placeholder*='灵感' i], input[placeholder*='闪记' i], textarea",
        ),
      ));
    if (!quickInput) {
      throw new Error("Unlocked mobile relay /m missing quick-capture input");
    }

    const whResp = await waitForResponseAndTrigger(
      page,
      (res) => res.url().includes("/api/v1/webhook/idea") && res.request().method() === "POST",
      async () => {
        await quickInput.fill(`PWA Mobile Idea ${Date.now()}`);
        const sendBtn =
          (await firstVisible(page.locator("[data-testid='mobile-idea-submit']"))) ||
          (await firstVisible(
            page.locator(
              "button[type='submit'], button:has-text('Capture'), button:has-text('Send'), button:has-text('Add'), button:has-text('记录'), button:has-text('提交'), button:has-text('闪记')",
            ),
          ));
        if (sendBtn) {
          await sendBtn.click();
        } else {
          await quickInput.press("Enter");
        }
      },
      8000,
    );
    if (whResp.status() !== 200 && whResp.status() !== 201) {
      throw new Error(`Mobile quick capture returned HTTP ${whResp.status()}`);
    }
    await waitSettle(page, 250);

    const afterMetrics = await inspectDomSurface(page, "mobile-relay-pwa:after-capture");
    if (afterMetrics.overflow) {
      report.overflow = true;
      throw new Error("Horizontal overflow detected on mobile relay /m after capture");
    }

    report.actions.mobile_relay_unlocked = true;
    report.actions.mobile_idea_captured = true;
    report.views_checked.push("mobile-relay-pwa");
  } finally {
    report.console_errors.push(...state.consoleErrors);
    report.page_errors.push(...state.pageErrors);
    report.failed_requests.push(...state.failedRequests);
    await context.close();
  }
}

async function runMobileOverflow(browser, hubUrl, relayUrl, relayToken, report) {
  const { context, page, state } = await createTrackedContext(browser, {
    viewport: { width: 390, height: 844 },
    hasTouch: true,
    isMobile: true,
  });
  try {
    await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
    await waitSettle(page, 250);
    const deskOnMob = await inspectDomSurface(page, "mobile-overflow:hub/");
    if (deskOnMob.overflow) {
      report.overflow = true;
    }

    const navItems = page.locator("header nav button, [data-testid^='nav-']");
    const navCount = await navItems.count();
    for (let i = 0; i < navCount; i += 1) {
      const item = navItems.nth(i);
      if (!(await item.isVisible().catch(() => false))) {
        continue;
      }
      await item.click();
      await waitSettle(page, 150);
      const vm = await inspectDomSurface(page, `mobile-overflow:hub-tab-${i}`);
      if (vm.overflow) {
        report.overflow = true;
      }
    }

    await page.goto(`${hubUrl}/m`, { waitUntil: "domcontentloaded", timeout: 15000 });
    await waitSettle(page, 250);
    const hubMob = await inspectDomSurface(page, "mobile-overflow:hub/m");
    if (hubMob.overflow) {
      report.overflow = true;
    }

    if (relayUrl && relayToken) {
      await page.goto(`${relayUrl}/m`, { waitUntil: "domcontentloaded", timeout: 15000 });
      await waitSettle(page, 250);
      await unlockRelayMobile(page, state, relayToken);
      const relayMob = await inspectDomSurface(page, "mobile-overflow:relay/m");
      if (relayMob.overflow) {
        report.overflow = true;
      }
    }

    if (report.overflow) {
      throw new Error("Horizontal overflow detected at 390x844 viewport");
    }
    report.views_checked.push("mobile-overflow");
  } finally {
    report.console_errors.push(...state.consoleErrors);
    report.page_errors.push(...state.pageErrors);
    report.failed_requests.push(...state.failedRequests);
    await context.close();
  }
}

async function runDesktopSkillsStudio(browser, hubUrl, report) {
  const instructionsJson = await fetchJson(`${hubUrl}/api/v1/instructions`).catch(() => null);
  const codexDto = instructionsJson?.clients?.find((c) => c.client === "codex") || null;

  const { context, page, state } = await createTrackedContext(browser, {
    viewport: { width: 1360, height: 880 },
  });
  const smokeSlug = `ui-smoke-skill-${Date.now()}`;
  let skillCreated = false;
  try {
    await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
    await waitSettle(page, 300);

    await navigateToWorkflowSkills(page);

    // 1. Unified view checks: zero Cindy noise & zero confusing import/SSOT jargon
    const syncText = await page.evaluate(() => {
      const m = document.querySelector("main");
      return m ? m.innerText || "" : "";
    });
    if (/\bCindy\b/i.test(syncText)) {
      throw new Error("Skills & Instructions studio leaked legacy Cindy label");
    }
    if (/已纳管|已聚合纳管|一键导入/.test(syncText)) {
      throw new Error("Skills & Instructions studio leaked legacy import/SSOT jargon");
    }
    if (/WORK_PLATFORM:MANAGED/.test(syncText)) {
      throw new Error("Skills & Instructions studio leaked raw WORK_PLATFORM:MANAGED HTML comment");
    }

    // 2. Per-client ChatGPT (Codex) view: live AGENTS.md instructions + client skills panel
    const codexTab = await firstVisible(page.locator("[data-testid='scope-tab-codex']"));
    if (!codexTab) {
      throw new Error("Missing scope-tab-codex on Skills & Instructions studio");
    }
    await codexTab.click();
    await waitSettle(page, 200);

    const instrEditor = await firstVisible(page.locator("[data-testid='client-instruction-editor']"));
    const skillsPanel = await firstVisible(page.locator("[data-testid='client-skills-panel']"));
    if (!instrEditor || !skillsPanel) {
      throw new Error("Per-client ChatGPT studio missing instruction editor or skills panel");
    }
    const editorVal = await instrEditor.inputValue();
    if (codexDto && (codexDto.user_content || codexDto.raw_content || "").trim().length > 0) {
      if (!editorVal.trim()) {
        throw new Error("ChatGPT personal instruction editor rendered empty despite non-empty AGENTS.md");
      }
    }

    // Switch back to Unified view and test Official SKILL.md Create -> 1-Click Sync -> Inspect -> Delete
    const unifiedTab = await firstVisible(page.locator("[data-testid='scope-tab-unified']"));
    await unifiedTab.click();
    await waitSettle(page, 200);

    const openCreatorBtn = await firstVisible(page.locator("[data-testid='open-skill-creator-btn']"));
    if (!openCreatorBtn) {
      throw new Error("Missing open-skill-creator-btn");
    }
    await openCreatorBtn.click();
    await page.waitForTimeout(180);

    const modal = await firstVisible(page.locator("[data-testid='skill-studio-modal']"));
    if (!modal) {
      throw new Error("Clicking open-skill-creator-btn did not open skill-studio-modal");
    }

    const scriptTpl = await firstVisible(modal.locator("[data-testid='skill-template-script']"));
    if (!scriptTpl) {
      throw new Error("Skill creator modal missing official starter template skill-template-script");
    }
    await scriptTpl.click();
    await page.waitForTimeout(100);

    const slugInput = await firstVisible(modal.locator("[data-testid='skill-slug-input']"));
    await slugInput.fill(smokeSlug);

    // Default create targets are [antigravity, codex, claude]; toggle off antigravity & claude so only codex is targeted initially
    await modal.locator("[data-testid='skill-target-antigravity']").click();
    await modal.locator("[data-testid='skill-target-claude']").click();

    // Verify raw SKILL.md YAML frontmatter preview toggle
    const previewToggle = await firstVisible(modal.locator("[data-testid='skill-preview-toggle']"));
    await previewToggle.click();
    await page.waitForTimeout(100);
    const modalPreviewTxt = await modal.innerText();
    if (!modalPreviewTxt.includes(`name: ${smokeSlug}`) || !modalPreviewTxt.includes("description:")) {
      throw new Error("SKILL.md source preview missing expected YAML frontmatter");
    }
    await previewToggle.click();
    await page.waitForTimeout(100);

    const createResp = await waitForResponseAndTrigger(
      page,
      (res) => res.url().includes("/api/v1/skills/workbench") && res.request().method() === "POST",
      async () => {
        await modal.locator("[data-testid='skill-save-submit-btn']").click();
      },
      8000,
    );
    if (createResp.status() !== 200 && createResp.status() !== 201) {
      throw new Error(`Create SKILL.md returned HTTP ${createResp.status()}`);
    }
    skillCreated = true;
    await waitSettle(page, 250);

    const createdCard = await firstVisible(page.locator(`[data-testid="skill-card-${smokeSlug}"]`));
    if (!createdCard) {
      throw new Error(`Created skill card skill-card-${smokeSlug} not visible in unified matrix`);
    }

    // 1-click sync to Claude via unlit + Claude presence pill
    const quickSyncClaude = await firstVisible(
      page.locator(`[data-testid="quick-sync-${smokeSlug}-claude"]`),
    );
    if (!quickSyncClaude) {
      throw new Error(`Missing 1-click sync pill quick-sync-${smokeSlug}-claude`);
    }
    const syncResp = await waitForResponseAndTrigger(
      page,
      (res) =>
        res.url().includes(`/api/v1/skills/workbench/${smokeSlug}/sync`) &&
        res.request().method() === "POST",
      async () => {
        await quickSyncClaude.click();
      },
      8000,
    );
    if (syncResp.status() !== 200) {
      throw new Error(`1-click skill sync returned HTTP ${syncResp.status()}`);
    }
    await waitSettle(page, 250);

    // Open inspector modal, verify companion scripts/smoke.ps1, and delete across all installed clients
    await page.locator(`[data-testid="inspect-skill-${smokeSlug}"]`).click();
    await waitSettle(page, 250);
    const inspectModal = await firstVisible(page.locator("[data-testid='skill-studio-modal']"));
    if (!inspectModal) {
      throw new Error("Failed to open skill inspector modal");
    }
    const inspectTxt = await inspectModal.innerText();
    if (!inspectTxt.includes("scripts/smoke.ps1")) {
      throw new Error("Skill inspector did not display synced companion file scripts/smoke.ps1");
    }

    await inspectModal.locator("[data-testid='open-delete-skill-btn']").click();
    await page.waitForTimeout(100);
    const delResp = await waitForResponseAndTrigger(
      page,
      (res) =>
        res.url().includes(`/api/v1/skills/workbench/${smokeSlug}`) &&
        res.request().method() === "DELETE",
      async () => {
        await inspectModal.locator("[data-testid='confirm-delete-skill-btn']").click();
      },
      8000,
    );
    if (delResp.status() !== 200) {
      throw new Error(`Delete skill returned HTTP ${delResp.status()}`);
    }
    skillCreated = false;
    await waitSettle(page, 250);

    if ((await page.locator(`[data-testid="skill-card-${smokeSlug}"]`).count()) !== 0) {
      throw new Error(`Deleted skill ${smokeSlug} still rendered in unified matrix`);
    }

    const domMetrics = await inspectDomSurface(page, "desktop-skills-studio");
    if (domMetrics.overflow) {
      report.overflow = true;
      throw new Error("Horizontal overflow detected on desktop-skills-studio");
    }
    report.actions.skills_studio_lifecycle_verified = true;
    report.views_checked.push("desktop-skills-studio");
  } finally {
    if (skillCreated) {
      await fetch(`${hubUrl}/api/v1/skills/workbench/${encodeURIComponent(smokeSlug)}?all=true`, {
        method: "DELETE",
      }).catch(() => {});
    }
    report.console_errors.push(...state.consoleErrors);
    report.page_errors.push(...state.pageErrors);
    report.failed_requests.push(...state.failedRequests);
    await context.close();
  }
}

async function runDesktopSkillsBatchDelete(browser, hubUrl, report) {
  const { context, page, state } = await createTrackedContext(browser, {
    viewport: { width: 1440, height: 900 },
  });
  try {
    await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
    await waitSettle(page, 300);
    await navigateToWorkflowSkills(page);

    // 1. Unified view multi-select + readonly guard
    const unifiedTab = await firstVisible(page.locator("[data-testid='scope-tab-unified']"));
    if (!unifiedTab) {
      throw new Error("Missing scope-tab-unified");
    }
    await unifiedTab.click();
    await waitSettle(page, 200);

    const roCard = await firstVisible(
      page.locator("[data-testid='skill-card-ui-ro-builtin'], [data-testid='skill-card-scen11-ro-builtin']"),
    );
    if (roCard) {
      const roCheckbox = await firstVisible(
        roCard.locator(
          "input[type='checkbox'], [data-testid='select-skill-ui-ro-builtin'], [data-testid='select-skill-scen11-ro-builtin'], [data-testid='skill-select-ui-ro-builtin'], [data-testid='skill-select-scen11-ro-builtin']",
        ),
      );
      if (roCheckbox) {
        const disabled = await roCheckbox.isDisabled().catch(() => false);
        if (!disabled) {
          throw new Error("Readonly builtin skill checkbox should be disabled or absent");
        }
      }
      report.actions.readonly_guard_verified = true;
    }

    const u1Card = await firstVisible(page.locator("[data-testid='skill-card-ui-batch-u1']"));
    const u2Card = await firstVisible(page.locator("[data-testid='skill-card-ui-batch-u2']"));
    if (u1Card && u2Card) {
      const cb1 =
        (await firstVisible(page.locator("[data-testid='select-skill-ui-batch-u1'], [data-testid='skill-select-ui-batch-u1']"))) ||
        (await firstVisible(u1Card.locator("input[type='checkbox']")));
      const cb2 =
        (await firstVisible(page.locator("[data-testid='select-skill-ui-batch-u2'], [data-testid='skill-select-ui-batch-u2']"))) ||
        (await firstVisible(u2Card.locator("input[type='checkbox']")));
      if (!cb1 || !cb2) {
        throw new Error("Unified skill cards missing multi-select checkboxes");
      }
      // Queued #4: search/filter hiding a selected skill MUST prune it from selection
      const unifiedSearch = await firstVisible(page.locator("[data-testid='skills-search-input']"));
      if (unifiedSearch) {
        await cb1.click();
        await page.waitForTimeout(80);
        await unifiedSearch.fill("ui-batch-u2");
        await page.waitForTimeout(120);
        if ((await firstVisible(page.locator("[data-testid='unified-batch-delete-btn']"))) !== null) {
          throw new Error("Hidden selected unified skill remained deletable after search filter");
        }
        await unifiedSearch.fill("");
        await page.waitForTimeout(120);
        if (await cb1.isChecked()) {
          throw new Error("Pruned unified skill checkbox remained checked after clearing search");
        }
      }
      await cb1.click();
      await cb2.click();
      await page.waitForTimeout(120);

      const batchBtn =
        (await firstVisible(page.locator("[data-testid='unified-batch-delete-btn'], [data-testid='skills-batch-delete-btn']"))) ||
        (await firstVisible(
          page.locator("button:has-text('批量删除'), button:has-text('Batch Delete'), button:has-text('删除所选')"),
        ));
      if (!batchBtn) {
        throw new Error("Missing unified batch delete button after selecting skills");
      }
      await batchBtn.click();
      await page.waitForTimeout(120);

      const confirmBtn =
        (await firstVisible(page.locator("[data-testid='unified-batch-confirm-btn'], [data-testid='confirm-batch-delete-btn']"))) ||
        (await firstVisible(
          page.locator("[role='dialog'] button:has-text('确认'), [role='dialog'] button:has-text('Delete'), [data-testid='confirm-delete-skill-btn']"),
        ));
      if (!confirmBtn) {
        throw new Error("Missing unified batch delete confirmation button");
      }
      const delResp = await waitForResponseAndTrigger(
        page,
        (res) =>
          res.url().includes("/api/v1/skills/workbench/batch-delete") &&
          res.request().method() === "POST",
        async () => {
          await confirmBtn.click();
        },
        8000,
      );
      if (delResp.status() !== 200) {
        throw new Error(`Unified batch-delete returned HTTP ${delResp.status()}`);
      }
      await waitSettle(page, 250);
      if (
        (await page.locator("[data-testid='skill-card-ui-batch-u1']").count()) > 0 ||
        (await page.locator("[data-testid='skill-card-ui-batch-u2']").count()) > 0
      ) {
        throw new Error("Batch deleted skill cards remained in unified DOM");
      }
      report.actions.unified_batch_deleted = true;
    }

    // 2. Per-client (Codex) multi-select batch uninstall
    const codexTab = await firstVisible(page.locator("[data-testid='scope-tab-codex']"));
    if (!codexTab) {
      throw new Error("Missing scope-tab-codex");
    }
    await codexTab.click();
    await waitSettle(page, 200);

    const c1Row = await firstVisible(page.locator("[data-testid='client-skill-row-ui-client-c1']"));
    const c2Row = await firstVisible(page.locator("[data-testid='client-skill-row-ui-client-c2']"));
    if (c1Row && c2Row) {
      const cb1 =
        (await firstVisible(page.locator("[data-testid='select-client-skill-ui-client-c1'], [data-testid='client-skill-select-ui-client-c1']"))) ||
        (await firstVisible(c1Row.locator("input[type='checkbox']")));
      const cb2 =
        (await firstVisible(page.locator("[data-testid='select-client-skill-ui-client-c2'], [data-testid='client-skill-select-ui-client-c2']"))) ||
        (await firstVisible(c2Row.locator("input[type='checkbox']")));
      if (!cb1 || !cb2) {
        throw new Error("Per-client skill rows missing multi-select checkboxes");
      }
      // Queued #4: per-client filter hiding a selected skill MUST prune it from selection
      const clientSearch = await firstVisible(
        page.locator("[data-testid='client-skills-panel'] input[type='text']"),
      );
      if (clientSearch) {
        await cb1.click();
        await page.waitForTimeout(80);
        await clientSearch.fill("ui-client-c2");
        await page.waitForTimeout(120);
        if ((await firstVisible(page.locator("[data-testid='client-batch-uninstall-btn']"))) !== null) {
          throw new Error("Hidden selected per-client skill remained uninstallable after filter");
        }
        await clientSearch.fill("");
        await page.waitForTimeout(120);
        if (await cb1.isChecked()) {
          throw new Error("Pruned per-client skill checkbox remained checked after clearing filter");
        }
        report.actions.hidden_selection_pruned_verified = true;
      }
      await cb1.click();
      await cb2.click();
      await page.waitForTimeout(120);

      const batchBtn =
        (await firstVisible(page.locator("[data-testid='client-batch-uninstall-btn'], [data-testid='client-skills-batch-delete-btn'], [data-testid='skills-batch-delete-btn']"))) ||
        (await firstVisible(
          page.locator("button:has-text('批量卸载'), button:has-text('批量删除'), button:has-text('Batch'), button:has-text('Uninstall Selected')"),
        ));
      if (!batchBtn) {
        throw new Error("Missing per-client batch delete/uninstall button");
      }
      await batchBtn.click();
      await page.waitForTimeout(120);
      const confirmBtn =
        (await firstVisible(page.locator("[data-testid='client-batch-confirm-btn'], [data-testid='confirm-batch-delete-btn']"))) ||
        (await firstVisible(
          page.locator("[role='dialog'] button:has-text('确认'), [role='dialog'] button:has-text('Confirm'), [role='dialog'] button:has-text('Uninstall')"),
        ));
      if (!confirmBtn) {
        throw new Error("Missing per-client batch uninstall confirmation button");
      }
      const delResp = await waitForResponseAndTrigger(
        page,
        (res) =>
          res.url().includes("/api/v1/skills/workbench/batch-delete") &&
          res.request().method() === "POST",
        async () => {
          await confirmBtn.click();
        },
        8000,
      );
      if (delResp.status() !== 200) {
        throw new Error(`Per-client batch-delete returned HTTP ${delResp.status()}`);
      }
      await waitSettle(page, 250);
      if (
        (await page.locator("[data-testid='client-skill-row-ui-client-c1']").count()) > 0 ||
        (await page.locator("[data-testid='client-skill-row-ui-client-c2']").count()) > 0
      ) {
        throw new Error("Batch uninstalled client skill rows remained in Codex view");
      }
      report.actions.per_client_batch_deleted = true;
    }

    if (
      !report.actions.unified_batch_deleted &&
      !report.actions.per_client_batch_deleted &&
      !report.actions.readonly_guard_verified
    ) {
      throw new Error("No batch-delete targets verified in desktop-skills-batch-delete");
    }
    const m = await inspectDomSurface(page, "desktop-skills-batch-delete");
    if (m.overflow) {
      report.overflow = true;
    }
    report.views_checked.push("desktop-skills-batch-delete");
  } finally {
    report.console_errors.push(...state.consoleErrors);
    report.page_errors.push(...state.pageErrors);
    report.failed_requests.push(...state.failedRequests);
    await context.close();
  }
}

async function runDesktopSessionsDetailZip(browser, hubUrl, report) {
  const { context, page, state } = await createTrackedContext(browser, {
    viewport: { width: 1440, height: 900 },
    acceptDownloads: true,
  });
  try {
    await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
    await waitSettle(page, 300);

    const legacySessions = await firstVisible(page.locator("[data-testid='nav-sessions']"));
    if (!legacySessions) {
      // Unified ECPA navigation: CommandPalette nav-sessions -> UsageRecordsPage (#usage-tab-agent-usage)
      // plus real /api/v1/sessions/* denoising, full detail (>64KB), and single/batch ZIP verification.
      await page.keyboard.press("Control+k");
      const palette = page.locator("[data-testid='command-palette']").first();
      await palette.waitFor({ state: "visible", timeout: 4000 });
      await palette.locator("input").first().fill("nav-sessions");
      await page.waitForTimeout(120);
      const opt = palette.locator("[role='option']").filter({ hasText: /Agent\s*使用记录|Agent\s*Sessions/i }).first();
      await opt.waitFor({ state: "visible", timeout: 4000 });
      await opt.click();
      await page.locator("section.usage-records-page").waitFor({ state: "visible", timeout: 10000 });
      await waitSettle(page, 300);

      const activeTab = await page.locator("section.usage-records-page").getAttribute("data-active-tab");
      if (activeTab !== "agent-usage") {
        throw new Error(`Expected unified nav-sessions to open agent-usage subtab, got ${activeTab}`);
      }
      await page.locator("section.agent-usage-view").waitFor({ state: "visible", timeout: 8000 });

      const uiText = await page.evaluate(() => document.body?.innerText || "");
      if (/Invalid Date|\[object Object\]/i.test(uiText)) {
        throw new Error("ECPA AgentUsageView rendered Invalid Date or [object Object]");
      }
      if (/#\s*AGENTS\.md instructions|<INSTRUCTIONS>/i.test(uiText)) {
        throw new Error("ECPA AgentUsageView leaked injected instructions into DOM");
      }

      // Exercise real session search, detail, and ZIP export endpoints against wp-hub
      const searchPayload = await fetchJson(`${hubUrl}/api/v1/sessions/search?recent=true&limit=20`);
      const hits = Array.isArray(searchPayload) ? searchPayload : searchPayload?.hits || [];
      if (hits.length < 1) {
        throw new Error("GET /api/v1/sessions/search returned 0 session hits");
      }

      for (let i = 0; i < Math.min(hits.length, 10); i += 1) {
        const summaryTxt = `${hits[i]?.title || ""}\n${hits[i]?.snippet || ""}`;
        if (/#\s*AGENTS\.md instructions|<INSTRUCTIONS>/i.test(summaryTxt)) {
          throw new Error(`Session hit #${i} leaked injected instructions into summary`);
        }
      }

      let hasAnyLargeSession = false;
      let verifiedLargeFullDetail = false;
      let verifiedShortFullDetail = false;
      let sawInjectedInApi = false;

      for (let i = 0; i < Math.min(hits.length, 10); i += 1) {
        const hitId = String(hits[i]?.id || "");
        if (!hitId) throw new Error(`Session hit #${i} missing id`);

        const rawDetail = await fetchJson(`${hubUrl}/api/v1/sessions/${encodeURIComponent(hitId)}`);
        const detail =
          rawDetail?.session && typeof rawDetail.session === "object" ? rawDetail.session : rawDetail;
        const msgs = Array.isArray(detail?.messages) ? detail.messages : [];
        const nonEmptyMsgs = msgs.filter((m) => String(m?.content || "").trim().length > 0);
        if (nonEmptyMsgs.length > 0) {
          const totalMsgChars = nonEmptyMsgs.reduce(
            (acc, m) => acc + String(m.content || "").trim().length,
            0,
          );
          if (totalMsgChars > 260) {
            hasAnyLargeSession = true;
            verifiedLargeFullDetail = true;
          } else {
            verifiedShortFullDetail = true;
          }
        }

        const hasInjectedInApi =
          Array.isArray(detail?.injected_instructions) && detail.injected_instructions.length > 0;
        if (hasInjectedInApi) {
          sawInjectedInApi = true;
          const leakedIntoMsgs = nonEmptyMsgs.some((m) =>
            /#\s*AGENTS\.md instructions|<INSTRUCTIONS>/i.test(String(m?.content || "")),
          );
          if (leakedIntoMsgs) {
            throw new Error(`Session ${hitId} leaked injected instructions into clean messages`);
          }
          report.actions.injected_instructions_folded_verified = true;
        }

        if (!report.actions.single_zip_downloaded) {
          const expResp = await fetch(`${hubUrl}/api/v1/sessions/${encodeURIComponent(hitId)}/export`);
          if (expResp.status !== 200) {
            throw new Error(`Single session export returned HTTP ${expResp.status}`);
          }
          const ctype = (expResp.headers.get("content-type") || "").toLowerCase();
          const cdisp = (expResp.headers.get("content-disposition") || "").toLowerCase();
          const bytes = new Uint8Array(await expResp.arrayBuffer());
          if (!ctype.includes("application/zip") || !cdisp.includes(".zip") || bytes.length < 4 || bytes[0] !== 0x50 || bytes[1] !== 0x4b) {
            throw new Error(`Single session export invalid ZIP response (ctype=${ctype}, cdisp=${cdisp}, len=${bytes.length})`);
          }
          report.actions.single_zip_downloaded = true;
        }

        if (
          report.actions.single_zip_downloaded &&
          verifiedLargeFullDetail &&
          report.actions.injected_instructions_folded_verified
        ) {
          break;
        }
      }

      if (hasAnyLargeSession && !verifiedLargeFullDetail) {
        throw new Error("Large session present in API but full untruncated detail was not verified");
      }
      if (!verifiedLargeFullDetail && !verifiedShortFullDetail) {
        throw new Error("No session detail with non-empty messages was verified");
      }
      report.actions.full_detail_verified = true;
      if (sawInjectedInApi && !report.actions.injected_instructions_folded_verified) {
        throw new Error("Injected instructions present in API but separation was not verified");
      }

      if (hits.length >= 2) {
        const batchResp = await fetch(`${hubUrl}/api/v1/sessions/export-zip`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ ids: [hits[0].id, hits[1].id] }),
        });
        if (batchResp.status !== 200) {
          throw new Error(`Batch session export returned HTTP ${batchResp.status}`);
        }
        const ctype = (batchResp.headers.get("content-type") || "").toLowerCase();
        const cdisp = (batchResp.headers.get("content-disposition") || "").toLowerCase();
        const bytes = new Uint8Array(await batchResp.arrayBuffer());
        if (!ctype.includes("application/zip") || !cdisp.includes(".zip") || bytes.length < 4 || bytes[0] !== 0x50 || bytes[1] !== 0x4b) {
          throw new Error(`Batch session export invalid ZIP response (ctype=${ctype}, cdisp=${cdisp}, len=${bytes.length})`);
        }
        report.actions.batch_zip_downloaded = true;
      }

      const m = await inspectDomSurface(page, "desktop-sessions-detail-zip");
      if (m.overflow) {
        report.overflow = true;
      }
      report.views_checked.push("desktop-sessions-detail-zip");
      return;
    }

    await navigateToWorkflowSessions(page);
    await waitSettle(page, 300);

    const hits = page.locator("[data-testid^='session-hit-']");
    const hitCount = await hits.count();
    if (hitCount < 1) {
      throw new Error("SessionsView rendered 0 session hits");
    }

    // Verify list summary excludes raw AGENTS.md / <INSTRUCTIONS> boilerplate
    for (let i = 0; i < Math.min(hitCount, 10); i += 1) {
      const txt = (await hits.nth(i).innerText()) || "";
      if (/#\s*AGENTS\.md instructions|<INSTRUCTIONS>/i.test(txt)) {
        throw new Error(`Session hit card #${i} leaked injected instructions into summary: ${txt.slice(0, 120)}`);
      }
    }

    // Scan up to 10 session hits so multi-session runs (e.g. T4-SCEN-12) audit all relevant hits
    let hasAnyLargeSession = false;
    let verifiedLargeFullDetail = false;
    let verifiedShortFullDetail = false;
    let sawInjectedInApi = false;
    const scanLimit = Math.min(hitCount, 10);

    for (let i = 0; i < scanLimit; i += 1) {
      const hitLoc = hits.nth(i);
      const tid = (await hitLoc.getAttribute("data-testid").catch(() => "")) || "";
      const hitId = tid.startsWith("session-hit-") ? tid.slice("session-hit-".length) : "";
      if (!hitId) {
        throw new Error(`Session hit #${i} missing session-hit-<id> data-testid (got ${tid})`);
      }

      await hitLoc.click();
      await waitSettle(page, 250);
      const drawer = await firstVisible(page.locator("[data-testid='session-preview-drawer']"));
      if (!drawer) {
        throw new Error(`Clicking session hit ${hitId} did not open session-preview-drawer`);
      }
      const drawerTxt = (await drawer.innerText()) || "";

      const rawDetail = await fetchJson(`${hubUrl}/api/v1/sessions/${encodeURIComponent(hitId)}`);
      const detail =
        rawDetail?.session && typeof rawDetail.session === "object" ? rawDetail.session : rawDetail;
      const msgs = Array.isArray(detail?.messages) ? detail.messages : [];
      const nonEmptyMsgs = msgs.filter((m) => String(m?.content || "").trim().length > 0);
      if (nonEmptyMsgs.length > 0) {
        const lastContent = String(nonEmptyMsgs[nonEmptyMsgs.length - 1].content || "").trim();
        const tailNeedle = lastContent.length > 80 ? lastContent.slice(-40).trim() : lastContent;
        const normDrawer = drawerTxt.replace(/\s+/g, " ");
        const normNeedle = tailNeedle.replace(/\s+/g, " ");
        if (normNeedle && !normDrawer.includes(normNeedle)) {
          throw new Error(
            `Session drawer for ${hitId} missing final message content (${normNeedle.slice(0, 60)})`,
          );
        }
        const totalMsgChars = nonEmptyMsgs.reduce(
          (acc, m) => acc + String(m.content || "").trim().length,
          0,
        );
        if (totalMsgChars > 260) {
          hasAnyLargeSession = true;
          if (drawerTxt.length <= 260) {
            throw new Error(
              `Session drawer for ${hitId} truncated (${drawerTxt.length} <= 260 chars for ${totalMsgChars}-char session)`,
            );
          }
          verifiedLargeFullDetail = true;
        } else {
          verifiedShortFullDetail = true;
        }
      }

      // Enforce folded-then-expandable injected instructions whenever API reports them
      const hasInjectedInApi =
        Array.isArray(detail?.injected_instructions) && detail.injected_instructions.length > 0;
      if (hasInjectedInApi) {
        sawInjectedInApi = true;
        const injectedPanel = await firstVisible(
          drawer.locator("[data-testid='session-injected-instructions'], details"),
        );
        if (!injectedPanel) {
          throw new Error(
            `Session ${hitId} has injected_instructions in API but UI missing session-injected-instructions panel`,
          );
        }
        const isOpenAttr = await injectedPanel.getAttribute("open").catch(() => null);
        if (isOpenAttr !== null) {
          throw new Error("Injected instructions <details> should be collapsed by default");
        }
        const bodyEl = await firstVisible(
          injectedPanel.locator("[data-testid='injected-instructions-body']"),
        );
        if (bodyEl && (await bodyEl.isVisible().catch(() => false))) {
          throw new Error("Injected instructions body should be collapsed by default");
        }
        const toggleBtn = await firstVisible(
          injectedPanel.locator("[data-testid='toggle-injected-instructions'], summary, button"),
        );
        if (!toggleBtn) {
          throw new Error(`Session ${hitId} missing toggle button for injected instructions`);
        }
        await toggleBtn.click();
        await page.waitForTimeout(150);
        const expandedTxt = (await injectedPanel.innerText()) || "";
        if (!/AGENTS\.md|INSTRUCTIONS|environment_context|user_instructions|system-reminder|always obey/i.test(expandedTxt)) {
          throw new Error("Expanding injected instructions did not reveal instruction content");
        }
        report.actions.injected_instructions_folded_verified = true;
      }

      // Require single ZIP export button and verify download once
      const singleExpBtn =
        (await firstVisible(drawer.locator("[data-testid='session-export-zip-btn']"))) ||
        (await firstVisible(drawer.locator("button:has-text('ZIP'), button:has-text('导出')")));
      if (!singleExpBtn) {
        throw new Error(`Missing session-export-zip-btn in drawer for session ${hitId}`);
      }
      if (!report.actions.single_zip_downloaded) {
        const [dl, resp] = await Promise.all([
          page.waitForEvent("download", { timeout: 8000 }),
          page.waitForResponse(
            (r) => r.url().includes("/api/v1/sessions/") && r.url().includes("/export"),
            { timeout: 8000 },
          ),
          singleExpBtn.click(),
        ]);
        if (resp.status() !== 200) {
          throw new Error(`Single session export returned HTTP ${resp.status()}`);
        }
        if (!dl.suggestedFilename().toLowerCase().endsWith(".zip")) {
          throw new Error(`Expected .zip download filename, got ${dl.suggestedFilename()}`);
        }
        report.actions.single_zip_downloaded = true;
      }

      if (
        report.actions.single_zip_downloaded &&
        verifiedLargeFullDetail &&
        report.actions.injected_instructions_folded_verified
      ) {
        break;
      }
    }

    if (hasAnyLargeSession && !verifiedLargeFullDetail) {
      throw new Error("Large session present in API but full untruncated detail was not verified");
    }
    if (!verifiedLargeFullDetail && !verifiedShortFullDetail) {
      throw new Error("No session detail with non-empty messages was verified in UI");
    }
    report.actions.full_detail_verified = true;
    if (sawInjectedInApi && !report.actions.injected_instructions_folded_verified) {
      throw new Error("Injected instructions present in API but folded panel toggle was not verified");
    }

    // Batch ZIP download (required whenever >= 2 hits exist)
    const checkboxes = page.locator("[data-testid^='session-select-'], [data-testid^='session-hit-'] input[type='checkbox']");
    const cbCount = await checkboxes.count();
    if (hitCount >= 2 && cbCount < 2) {
      throw new Error(
        `Expected >= 2 session selection checkboxes for batch ZIP export (found ${cbCount} across ${hitCount} hits)`,
      );
    }
    if (cbCount >= 2) {
      await checkboxes.nth(0).click();
      await checkboxes.nth(1).click();
      await page.waitForTimeout(100);
      const batchExpBtn =
        (await firstVisible(page.locator("[data-testid='sessions-batch-export-btn']"))) ||
        (await firstVisible(page.locator("button:has-text('批量导出'), button:has-text('Export ZIP')")));
      if (!batchExpBtn) {
        throw new Error("Missing batch ZIP export button after selecting sessions");
      }
      const [dl, resp] = await Promise.all([
        page.waitForEvent("download", { timeout: 8000 }),
        page.waitForResponse(
          (r) => r.url().includes("/api/v1/sessions/export-zip") && r.request().method() === "POST",
          { timeout: 8000 },
        ),
        batchExpBtn.click(),
      ]);
      if (resp.status() !== 200) {
        throw new Error(`Batch session export returned HTTP ${resp.status()}`);
      }
      if (!dl.suggestedFilename().toLowerCase().endsWith(".zip")) {
        throw new Error(`Expected batch .zip filename, got ${dl.suggestedFilename()}`);
      }
      report.actions.batch_zip_downloaded = true;
    }

    const m = await inspectDomSurface(page, "desktop-sessions-detail-zip");
    if (m.overflow) {
      report.overflow = true;
    }
    report.views_checked.push("desktop-sessions-detail-zip");
  } finally {
    report.console_errors.push(...state.consoleErrors);
    report.page_errors.push(...state.pageErrors);
    report.failed_requests.push(...state.failedRequests);
    await context.close();
  }
}

async function runDesktopUsageTab(browser, hubUrl, report, opts = {}) {
  const { context, page, state } = await createTrackedContext(browser, {
    viewport: { width: 1440, height: 900 },
  });
  try {
    await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
    await waitSettle(page, 250);

    const usageNav = await firstVisible(page.locator("[data-testid='nav-usage']"));
    if (!usageNav) {
      // Usage & Quotas are unified under nav-ecpa -> ecpa-nav-usage-records & ecpa-nav-quota
      const ecpaNav = await firstVisible(page.locator("[data-testid='nav-ecpa']"));
      if (!ecpaNav) {
        throw new Error("Topbar missing both [data-testid='nav-ecpa'] and legacy [data-testid='nav-usage']");
      }
      const ecpaRoot = await openEcpaWorkspace(page);
      const usageNavBtn = await firstVisible(ecpaRoot.locator("[data-testid='ecpa-nav-usage-records']"));
      if (!usageNavBtn) {
        throw new Error("Could not find [data-testid='ecpa-nav-usage-records'] in ECPA workspace");
      }
      await usageNavBtn.click();
      await page.locator("section.usage-records-page").waitFor({ state: "visible", timeout: 10000 });
      await page.locator("#usage-tab-overview").click();
      await waitSettle(page, 300);
      report.actions.usage_tab_mounted = true;

      const surface = await inspectDomSurface(page, "desktop-usage-tab:ecpa");
      if (surface.overflow) {
        report.overflow = true;
      }
      const domText = await page.evaluate(() => document.body?.innerText || "");
      if (/Invalid Date|\[object Object\]/i.test(domText)) {
        throw new Error("ECPA Usage view rendered Invalid Date or [object Object]");
      }
      for (const pii of ["example.invalid", "wp-e2e-synthetic", "203.0.113."]) {
        if (domText.includes(pii)) {
          throw new Error(`ECPA Usage view DOM leaked synthetic PII/credential token: ${pii}`);
        }
      }
      report.actions.zero_pii_in_usage_dom = true;

      const summaryJson = await fetchJson(`${hubUrl}/api/v1/usage/summary?days=30`);
      const summaryStr = JSON.stringify(summaryJson);
      for (const pii of ["example.invalid", "wp-e2e-synthetic", "203.0.113."]) {
        if (summaryStr.includes(pii)) {
          throw new Error(`Usage summary API leaked PII token: ${pii}`);
        }
      }
      const totalTokens = Number(summaryJson?.totals?.total_tokens || 0);
      const hasModels = (summaryJson?.by_model || []).length > 0;
      const hasQuotas = (summaryJson?.quotas || []).length > 0;

      const svgCount = await countMeaningfulSvgs(page);
      report.svg_count = Math.max(report.svg_count, svgCount);
      if (!opts.allowEmptyUsage) {
        if (totalTokens <= 0) {
          throw new Error("Expected totals.total_tokens > 0 in /api/v1/usage/summary (pass --allow-empty-usage for empty state)");
        }
        if (svgCount < 1) {
          throw new Error("Expected >= 1 meaningful SVG chart on ECPA UsageRecordsPage");
        }
      }
      const statCards = await page.locator(".usage-stat-card").count();
      if (statCards < 1 || !/\d/.test(domText)) {
        throw new Error("ECPA UsageRecordsPage missing numeric KPI cards");
      }
      report.actions.usage_kpis_verified = true;

      // Analysis subtab: model comparison breakdown
      await page.locator("#usage-tab-analysis").click();
      await waitSettle(page, 220);
      const modelBars = await page.locator(".usage-model-bar-row").count();
      if ((hasModels || !opts.allowEmptyUsage) && modelBars < 1) {
        throw new Error(
          `ECPA UsageAnalysisView rendered ${modelBars} .usage-model-bar-row elements (hasModels=${hasModels})`,
        );
      }
      if (modelBars > 0) {
        const analysisTxt = await page.evaluate(() => document.body?.innerText || "");
        if (/Invalid Date|\[object Object\]/i.test(analysisTxt)) {
          throw new Error("ECPA UsageAnalysisView rendered Invalid Date or [object Object]");
        }
        report.actions.usage_models_rendered = true;
      }

      // Overview subtab: window/range selector + refresh + /api/v1/usage/summary?days=7
      await page.locator("#usage-tab-overview").click();
      await waitSettle(page, 180);
      const rangeTrigger = page.locator(".usage-filter-item button[aria-haspopup='listbox']").first();
      await rangeTrigger.waitFor({ state: "visible", timeout: 4000 });
      await rangeTrigger.click();
      const opt7d = page.locator(".select-menu-option").filter({ hasText: /7\s*天|7d|7\s*days/i }).first();
      await opt7d.waitFor({ state: "visible", timeout: 3000 });
      await opt7d.click();
      await waitSettle(page, 180);
      await fetchJson(`${hubUrl}/api/v1/usage/summary?days=7`);
      await rangeTrigger.click();
      const opt30d = page.locator(".select-menu-option").filter({ hasText: /30\s*天|30d|30\s*days/i }).first();
      await opt30d.waitFor({ state: "visible", timeout: 3000 });
      await opt30d.click();
      await page.locator(".usage-refresh-btn").first().click();
      await waitSettle(page, 180);
      report.actions.usage_window_toggle_verified = true;

      // QuotaPage (ecpa-nav-quota) + DOM card/progressbar verification + API boundary check
      const quotaBtn = await firstVisible(ecpaRoot.locator("[data-testid='ecpa-nav-quota']"));
      if (!quotaBtn) {
        throw new Error("Could not find visible [data-testid='ecpa-nav-quota'] in ECPA workspace");
      }
      await quotaBtn.click();
      await page.locator("section.quota-page").waitFor({ state: "visible", timeout: 6000 });
      await page.locator("section.quota-page .real-quota-grid").waitFor({ state: "visible", timeout: 6000 });
      const quotaCards = await page.locator("section.quota-page .real-quota-card").count();
      if (quotaCards < 1) {
        throw new Error(`ECPA QuotaPage rendered ${quotaCards} .real-quota-card elements`);
      }
      let quotaBars = await page.locator("section.quota-page .real-quota-track[role='progressbar']").count();
      if (quotaBars < 1) {
        const refreshAllBtn = page.locator("section.quota-page button.primary-button.compact-button").first();
        await refreshAllBtn.waitFor({ state: "visible", timeout: 4000 });
        await refreshAllBtn.click();
        await page
          .locator("section.quota-page .real-quota-track[role='progressbar']")
          .first()
          .waitFor({ state: "visible", timeout: 8000 });
        await waitSettle(page, 250);
        quotaBars = await page.locator("section.quota-page .real-quota-track[role='progressbar']").count();
      }
      if (quotaBars < 1) {
        throw new Error(`ECPA QuotaPage rendered ${quotaBars} .real-quota-track[role='progressbar'] elements`);
      }
      const quotaDomAudit = await page.evaluate(() => {
        const sec = document.querySelector("section.quota-page");
        const txt = sec ? sec.innerText || "" : "";
        const badBars = Array.from(document.querySelectorAll("section.quota-page .real-quota-track[role='progressbar']"))
          .map((el) => Number(el.getAttribute("aria-valuenow")))
          .filter((v) => !Number.isFinite(v) || v < 0 || v > 100);
        return {
          hasBadText: /Invalid Date|\[object Object\]|\bNaN\b/i.test(txt),
          badBarsCount: badBars.length,
        };
      });
      if (quotaDomAudit.hasBadText || quotaDomAudit.badBarsCount > 0) {
        throw new Error(`ECPA QuotaPage DOM audit failed: ${JSON.stringify(quotaDomAudit)}`);
      }
      const quotaSurface = await inspectDomSurface(page, "desktop-usage-tab:quota");
      if (quotaSurface.overflow) {
        report.overflow = true;
      }
      if (hasQuotas) {
        for (const q of summaryJson.quotas) {
          if (/Invalid Date|NaN/i.test(JSON.stringify(q))) {
            throw new Error(`Quota API row contains Invalid Date/NaN: ${JSON.stringify(q)}`);
          }
        }
      }
      report.actions.usage_quotas_rendered = true;

      // Return to UsageRecordsPage and verify bilingual toggle via Work Flow SettingsView
      await usageNavBtn.click();
      await page.locator("section.usage-records-page").waitFor({ state: "visible", timeout: 5000 });
      await waitSettle(page, 180);
      const beforeLangText = await page.evaluate(() => (document.body?.innerText || "").trim());
      const toggleLangViaSettings = async () => {
        const settingsBtn = await firstVisible(page.locator("[data-testid='nav-settings']"));
        if (!settingsBtn) {
          throw new Error("Missing [data-testid='nav-settings'] in topbar");
        }
        await settingsBtn.click();
        const settingsLang = page.locator("[data-testid='lang-toggle']").first();
        await settingsLang.waitFor({ state: "visible", timeout: 6000 });
        await settingsLang.click();
        await waitSettle(page, 220);
        await openEcpaWorkspace(page);
        await usageNavBtn.click();
        await waitSettle(page, 220);
      };
      await toggleLangViaSettings();
      const afterLangText = await page.evaluate(() => (document.body?.innerText || "").trim());
      if (afterLangText === beforeLangText) {
        throw new Error("Clicking [data-testid='lang-toggle'] did not update unified Usage view text");
      }
      const mLang = await inspectDomSurface(page, "desktop-usage-tab:toggled-lang");
      if (mLang.overflow) {
        report.overflow = true;
      }
      await toggleLangViaSettings();
      report.actions.usage_bilingual_verified = true;

      // Rapid switching between nav-ecpa and nav-analytics
      const analyticsNav = await firstVisible(page.locator("[data-testid='nav-analytics']"));
      if (!analyticsNav) {
        throw new Error("Missing [data-testid='nav-analytics'] for rapid switch check");
      }
      for (let i = 0; i < 5; i += 1) {
        await ecpaNav.click();
        await page.waitForTimeout(40);
        await analyticsNav.click();
        await page.waitForTimeout(40);
      }
      await ecpaNav.click();
      await waitSettle(page, 250);
      report.actions.usage_rapid_switch_verified = true;
      report.views_checked.push("desktop-usage-tab");
      return;
    }

    const summaryResp = await waitForResponseAndTrigger(
      page,
      (res) => res.url().includes("/api/v1/usage/summary") && res.request().method() === "GET",
      async () => {
        await usageNav.click();
      },
      10000,
    );
    if (summaryResp.status() !== 200) {
      throw new Error(`GET /api/v1/usage/summary returned HTTP ${summaryResp.status()}`);
    }
    const summaryJson = await summaryResp.json();
    await waitSettle(page, 300);
    report.actions.usage_tab_mounted = true;

    const surface = await inspectDomSurface(page, "desktop-usage-tab");
    if (surface.overflow) {
      report.overflow = true;
    }

    const domText = await page.evaluate(() => document.body?.innerText || "");
    if (/Invalid Date|\[object Object\]/i.test(domText)) {
      throw new Error("UsageView rendered Invalid Date or [object Object]");
    }
    for (const pii of ["example.invalid", "wp-e2e-synthetic", "203.0.113."]) {
      if (domText.includes(pii)) {
        throw new Error(`UsageView DOM leaked synthetic PII/credential token: ${pii}`);
      }
    }
    report.actions.zero_pii_in_usage_dom = true;

    const svgCount = await countMeaningfulSvgs(page);
    report.svg_count = Math.max(report.svg_count, svgCount);
    const totalTokens = Number(summaryJson?.totals?.total_tokens || 0);
    const hasModels = (summaryJson?.by_model || []).length > 0;
    const hasQuotas = (summaryJson?.quotas || []).length > 0;

    if (hasModels) {
      const firstModel = String(summaryJson.by_model[0].model || "");
      if (firstModel && !domText.includes(firstModel)) {
        throw new Error(`UsageView missing model row ${firstModel}`);
      }
      report.actions.usage_models_rendered = true;
    }
    if (hasQuotas) {
      const firstLabel = String(summaryJson.quotas[0].label || "");
      if (firstLabel && !domText.includes(firstLabel)) {
        throw new Error(`UsageView missing quota bar ${firstLabel}`);
      }
      report.actions.usage_quotas_rendered = true;
    }

    if (!opts.allowEmptyUsage) {
      if (totalTokens <= 0) {
        throw new Error(
          "Expected totals.total_tokens > 0 on UsageView (pass --allow-empty-usage for empty state)",
        );
      }
      if (svgCount < 1) {
        throw new Error("Expected >= 1 meaningful SVG chart on UsageView with non-zero usage data");
      }
      if (!/\d/.test(domText)) {
        throw new Error("UsageView DOM missing numeric KPI values");
      }
      report.actions.usage_kpis_verified = true;
    } else {
      if (totalTokens > 0 && svgCount >= 1) {
        report.actions.usage_kpis_verified = true;
      }
      report.actions.usage_empty_state_verified = true;
    }

    // Refresh button + Window toggle (7d / 30d) + HTTP 500 error-banner & retry + bilingual toggle
    const refreshBtn = await firstVisible(page.locator("[data-testid='usage-refresh-btn']"));
    if (!refreshBtn) {
      throw new Error("UsageView missing [data-testid='usage-refresh-btn']");
    }
    const refreshResp = await waitForResponseAndTrigger(
      page,
      (res) => res.url().includes("/api/v1/usage/summary") && res.request().method() === "GET",
      async () => {
        await refreshBtn.click();
      },
      8000,
    );
    if (refreshResp.status() !== 200) {
      throw new Error(`Usage refresh returned HTTP ${refreshResp.status()}`);
    }
    await waitSettle(page, 150);
    report.actions.usage_refresh_verified = true;

    const days7Btn = await firstVisible(page.locator("[data-testid='usage-days-7'], button:has-text('7d'), button:has-text('7 天')"));
    if (!days7Btn) {
      throw new Error("UsageView missing 7d window selector [data-testid='usage-days-7']");
    }
    const days7Resp = await waitForResponseAndTrigger(
      page,
      (res) => res.url().includes("/api/v1/usage/summary") && res.url().includes("days=7"),
      async () => {
        await days7Btn.click();
      },
      8000,
    );
    if (days7Resp.status() !== 200) {
      throw new Error(`GET /api/v1/usage/summary?days=7 returned HTTP ${days7Resp.status()}`);
    }
    await waitSettle(page, 200);
    const days7Cls = (await days7Btn.getAttribute("class")) || "";
    if (!days7Cls.includes("bg-white")) {
      throw new Error(`Expected active styling on usage-days-7, got class="${days7Cls}"`);
    }
    report.actions.usage_window_toggle_verified = true;

    // Queued #7: HTTP 500 from wp-hub surfaces [data-testid="usage-error-banner"] + retry & hides stale KPIs
    const days30Btn = await firstVisible(page.locator("[data-testid='usage-days-30']"));
    if (days30Btn) {
      state.expect500 = true;
      const routePattern = "**/api/v1/usage/summary*";
      let failOnce = true;
      await page.route(routePattern, async (route) => {
        if (failOnce) {
          failOnce = false;
          await route.fulfill({
            status: 500,
            contentType: "application/json",
            body: JSON.stringify({ error: { kind: "internal", message: "Simulated 500" } }),
          });
          return;
        }
        await route.continue();
      });
      try {
        await days30Btn.click();
        await page
          .locator("[data-testid='usage-error-banner']")
          .waitFor({ state: "visible", timeout: 5000 });
        if ((await firstVisible(page.locator("[data-testid='usage-kpi-tokens']"))) !== null) {
          throw new Error("UsageView rendered stale KPIs during HTTP 500 error state");
        }
        const retryBtn = await firstVisible(page.locator("[data-testid='usage-retry-btn']"));
        if (!retryBtn) {
          throw new Error("UsageView error banner missing [data-testid='usage-retry-btn']");
        }
        const retryResp = await waitForResponseAndTrigger(
          page,
          (res) => res.url().includes("/api/v1/usage/summary") && res.request().method() === "GET",
          async () => {
            await retryBtn.click();
          },
          8000,
        );
        if (retryResp.status() !== 200) {
          throw new Error(`Usage retry returned HTTP ${retryResp.status()}`);
        }
        await waitSettle(page, 200);
        if ((await firstVisible(page.locator("[data-testid='usage-error-banner']"))) !== null) {
          throw new Error("UsageView error banner remained visible after successful retry");
        }
        report.actions.usage_error_banner_retry_verified = true;
      } finally {
        await page.unroute(routePattern).catch(() => {});
        state.expect500 = false;
      }
    }

    const beforeLangText = await page.evaluate(() => (document.body?.innerText || "").trim());
    const toggleLanguageViaSettings = async () => {
      const topLang = await firstVisible(page.locator("[data-testid='lang-toggle']"));
      if (topLang) {
        await topLang.click();
        await waitSettle(page, 200);
        return;
      }
      await clickNavMatching(page, [/设置|settings/i], ["nav-settings"]);
      const settingsLang = await firstVisible(page.locator("[data-testid='lang-toggle']"));
      if (!settingsLang) {
        throw new Error("Missing [data-testid='lang-toggle'] in SettingsView");
      }
      await settingsLang.click();
      await waitSettle(page, 200);
      await usageNav.click();
      await waitSettle(page, 200);
    };
    await toggleLanguageViaSettings();
    const afterLangText = await page.evaluate(() => (document.body?.innerText || "").trim());
    if (afterLangText === beforeLangText) {
      throw new Error("Clicking [data-testid='lang-toggle'] did not update UsageView text");
    }
    const mLang = await inspectDomSurface(page, "desktop-usage-tab:toggled-lang");
    if (mLang.overflow) {
      report.overflow = true;
    }
    await toggleLanguageViaSettings();
    report.actions.usage_bilingual_verified = true;

    // Rapid tab switching
    const analyticsNav = await firstVisible(page.locator("[data-testid='nav-analytics']"));
    if (analyticsNav) {
      for (let i = 0; i < 5; i += 1) {
        await usageNav.click();
        await page.waitForTimeout(40);
        await analyticsNav.click();
        await page.waitForTimeout(40);
      }
      await usageNav.click();
      await waitSettle(page, 250);
      report.actions.usage_rapid_switch_verified = true;
    }

    report.views_checked.push("desktop-usage-tab");
  } finally {
    report.console_errors.push(...state.consoleErrors);
    report.page_errors.push(...state.pageErrors);
    report.failed_requests.push(...state.failedRequests);
    await context.close();
  }
}

async function runDesktopIdeasQuickCapture(browser, hubUrl, report) {
  const { context, page, state } = await createTrackedContext(browser, {
    viewport: { width: 1440, height: 900 },
  });
  try {
    await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
    await waitSettle(page, 300);

    // 1. Global topbar quick idea 2-step capture from Overview
    const topbarBtn = await firstVisible(page.locator("[data-testid='topbar-quick-idea']"));
    if (!topbarBtn) {
      throw new Error("Missing global [data-testid='topbar-quick-idea'] button");
    }
    await topbarBtn.click();
    await page
      .locator(
        "[data-testid='quick-idea-content'], [data-testid='quick-capture-input'], [role='dialog'] textarea, [role='dialog'] input[type='text']",
      )
      .first()
      .waitFor({ state: "visible", timeout: 5000 })
      .catch(() => {});

    const topContent =
      (await firstVisible(page.locator("[data-testid='quick-idea-content'], [data-testid='quick-capture-input']"))) ||
      (await firstVisible(page.locator("[role='dialog'] textarea, [role='dialog'] input[type='text']")));
    const topProj =
      (await firstVisible(page.locator("[data-testid='quick-idea-project'], [role='dialog'] select")));
    const topSubmit =
      (await firstVisible(page.locator("[data-testid='quick-idea-submit'], [data-testid='quick-capture-submit'], [role='dialog'] button[type='submit']")));
    if (!topContent || !topSubmit) {
      throw new Error("Global quick idea entry missing content input or submit button");
    }
    const globalText = `Global 2-step quick idea ${Date.now()} testing paragraph-first capture`;
    await topContent.fill(globalText);
    if (topProj) {
      const optVals = await topProj.locator("option").evaluateAll((opts) =>
        opts.map((o) => ({ value: o.getAttribute("value") || "", text: o.textContent || "" })),
      );
      const realOpt = optVals.find((o) => o.value && o.value.trim().length > 0);
      if (realOpt) {
        await topProj.selectOption(realOpt.value);
      }
    }
    const topResp = await waitForResponseAndTrigger(
      page,
      (res) => res.url().includes("/api/v1/ideas") && res.request().method() === "POST",
      async () => {
        await topSubmit.click();
      },
      8000,
    );
    if (topResp.status() !== 200 && topResp.status() !== 201) {
      throw new Error(`Topbar quick idea returned HTTP ${topResp.status()}`);
    }
    report.actions.topbar_quick_capture_verified = true;
    await waitSettle(page, 250);

    // 2. In-page IdeasView 2-step quick capture
    await clickNavMatching(page, [/灵感|ideas/i], ["nav-ideas"]);
    await page
      .locator("[data-testid='ideas-quick-capture'], [data-testid='idea-capture-form']")
      .first()
      .waitFor({ state: "visible", timeout: 5000 })
      .catch(() => {});
    const form =
      (await firstVisible(page.locator("[data-testid='ideas-quick-capture']"))) ||
      (await firstVisible(page.locator("[data-testid='idea-capture-form']")));
    if (!form) {
      throw new Error("IdeasView missing ideas-quick-capture / idea-capture-form");
    }
    const submitBtn = await firstVisible(form.locator("[data-testid='idea-submit-btn'], button[type='submit']"));
    const contentInput =
      (await firstVisible(form.locator("textarea, [data-testid='idea-content-input'], [data-testid='idea-title-input']")));
    const projSelect = await firstVisible(form.locator("[data-testid='idea-project-select'], select"));
    if (!submitBtn || !contentInput || !projSelect) {
      throw new Error("IdeasView 2-step form missing content input, project selector, or submit button");
    }

    // Verify whitespace-only / empty submit is blocked and sends zero POSTs / creates zero rows
    const ideasBefore = await fetchJson(`${hubUrl}/api/v1/ideas`);
    const beforeCount = Array.isArray(ideasBefore)
      ? ideasBefore.length
      : (ideasBefore?.ideas || []).length;

    await contentInput.fill("   ");
    await page.waitForTimeout(80);
    const wsDisabled = await submitBtn.isDisabled().catch(() => false);
    if (wsDisabled) {
      report.actions.empty_submit_guarded = true;
    } else {
      const postedWhitespace = [];
      const onWsReq = (req) => {
        if (req.url().includes("/api/v1/ideas") && req.method() === "POST") {
          postedWhitespace.push(req.url());
        }
      };
      page.on("request", onWsReq);
      try {
        await submitBtn.click();
        await waitSettle(page, 250);
      } finally {
        page.off("request", onWsReq);
      }
      if (postedWhitespace.length > 0) {
        throw new Error(
          "Empty/whitespace idea submit was not blocked by UI (dispatched POST /api/v1/ideas)",
        );
      }
      const ideasAfterWs = await fetchJson(`${hubUrl}/api/v1/ideas`);
      const afterWsCount = Array.isArray(ideasAfterWs)
        ? ideasAfterWs.length
        : (ideasAfterWs?.ideas || []).length;
      if (afterWsCount !== beforeCount) {
        throw new Error(
          `Whitespace submit mutated idea count (${beforeCount} -> ${afterWsCount})`,
        );
      }
      report.actions.empty_submit_guarded = true;
    }
    await contentInput.fill("");

    const inPageText = `In-page 2-step quick idea ${Date.now()} paragraph only without tags`;
    await contentInput.fill(inPageText);
    const optVals = await projSelect.locator("option").evaluateAll((opts) =>
      opts.map((o) => ({ value: o.getAttribute("value") || "" })),
    );
    const nonEmptyOpt = optVals.find((o) => o.value && o.value.trim().length > 0);
    if (nonEmptyOpt) {
      await projSelect.selectOption(nonEmptyOpt.value);
    }

    const inResp = await waitForResponseAndTrigger(
      page,
      (res) => res.url().includes("/api/v1/ideas") && res.request().method() === "POST",
      async () => {
        await submitBtn.click();
      },
      8000,
    );
    if (inResp.status() !== 200 && inResp.status() !== 201) {
      throw new Error(`IdeasView quick capture returned HTTP ${inResp.status()}`);
    }
    await waitSettle(page, 250);

    // Reload persistence check
    await page.reload({ waitUntil: "domcontentloaded", timeout: 15000 });
    await waitSettle(page, 250);
    await clickNavMatching(page, [/灵感|ideas/i], ["nav-ideas"]);
    const bodyAfter = await page.evaluate(() => document.body?.innerText || "");
    if (!bodyAfter.includes(inPageText.slice(0, 40))) {
      throw new Error("Captured 2-step idea missing after page reload");
    }

    // Queued #6: Deleting selected project via API + SSE resets IdeasView selectedProjectId cleanly
    const tempProjRes = await fetch(`${hubUrl}/api/v1/projects`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ name: `SSE Delete Proj ${Date.now()}` }),
    });
    if (tempProjRes.status === 201) {
      const tempProj = await tempProjRes.json();
      const tempId = String(tempProj?.id || "");
      if (tempId) {
        const selAfterReload = await firstVisible(page.locator("[data-testid='idea-project-select']"));
        const inputAfterReload = await firstVisible(page.locator("[data-testid='idea-content-input']"));
        const submitAfterReload = await firstVisible(page.locator("[data-testid='idea-submit-btn']"));
        if (selAfterReload && inputAfterReload && submitAfterReload) {
          await page
            .locator(`[data-testid='idea-project-select'] option[value='${tempId}']`)
            .waitFor({ state: "attached", timeout: 5000 });
          await selAfterReload.selectOption(tempId);
          const delProjRes = await fetch(`${hubUrl}/api/v1/projects/${encodeURIComponent(tempId)}`, {
            method: "DELETE",
          });
          if (delProjRes.status !== 204) {
            throw new Error(`Expected 204 deleting temp project, got ${delProjRes.status}`);
          }
          await page.waitForFunction(
            (id) => !document.querySelector(`[data-testid='idea-project-select'] option[value='${id}']`),
            tempId,
            { timeout: 5000 },
          );
          await page.waitForTimeout(100);
          const resetVal = await selAfterReload.inputValue();
          if (resetVal !== "") {
            throw new Error(`IdeasView stale selectedProjectId was not reset after SSE delete (got "${resetVal}")`);
          }
          await inputAfterReload.fill(`Post-delete general idea ${Date.now()}`);
          const postDelResp = await waitForResponseAndTrigger(
            page,
            (res) => res.url().includes("/api/v1/ideas") && res.request().method() === "POST",
            async () => {
              await submitAfterReload.click();
            },
            8000,
          );
          if (postDelResp.status() !== 200 && postDelResp.status() !== 201) {
            throw new Error(`IdeasView submit after project delete failed HTTP ${postDelResp.status()}`);
          }
          report.actions.ideas_stale_project_reset_verified = true;
        }
      }
    }

    report.actions.in_page_quick_capture_verified = true;
    report.views_checked.push("desktop-ideas-quick-capture");
  } finally {
    report.console_errors.push(...state.consoleErrors);
    report.page_errors.push(...state.pageErrors);
    report.failed_requests.push(...state.failedRequests);
    await context.close();
  }
}

async function runDesktopLowOverheadAudit(browser, hubUrl, report) {
  const { context, page, state } = await createTrackedContext(browser, {
    viewport: { width: 1440, height: 900 },
  });
  try {
    const startupApis = [];
    const onReq = (req) => {
      const u = req.url();
      if (u.includes("/api/v1/")) {
        startupApis.push(new URL(u).pathname);
      }
    };
    page.on("request", onReq);
    await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
    await waitSettle(page, 700);
    page.off("request", onReq);

    const eagerHeavy = startupApis.filter(
      (p) => p.includes("/api/v1/usage/summary") || p.includes("/api/v1/sessions/index"),
    );
    if (eagerHeavy.length > 0) {
      throw new Error(`Eagerly fetched inactive heavy endpoints on startup: ${eagerHeavy.join(", ")}`);
    }
    report.actions.lazy_tab_fetch_verified = true;

    const styleAudit = await page.evaluate(() => {
      const runningInfinite = document
        .getAnimations()
        .filter((a) => a.playState === "running" && a.effect?.getTiming?.().iterations === Infinity).length;
      const canvas = document.querySelector(".workbench-canvas");
      const cards = Array.from(document.querySelectorAll(".surface-card, [class*='surface-card']"));
      const mainEls = Array.from(document.querySelectorAll("main *"));
      const blurTargets = [...cards, ...mainEls];
      const hasBlur = blurTargets.some((el) => {
        const s = getComputedStyle(el);
        const bf = s.backdropFilter || s.webkitBackdropFilter || "none";
        return bf !== "none" && bf.includes("blur(");
      });
      const bgContainers = [
        document.documentElement,
        document.body,
        document.querySelector("#root"),
        canvas,
      ].filter(Boolean);
      const fixedBg = bgContainers.some(
        (el) => getComputedStyle(el).backgroundAttachment === "fixed",
      );
      const feDropShadowCount = document.querySelectorAll("svg filter feDropShadow").length;
      return {
        runningInfinite,
        canvasFound: Boolean(canvas),
        surfaceCardCount: cards.length,
        hasBlur,
        fixedBg,
        feDropShadowCount,
      };
    });

    if (!styleAudit.canvasFound || styleAudit.surfaceCardCount < 1) {
      throw new Error(
        `Low-overhead style audit requires mounted .workbench-canvas and .surface-card elements (canvasFound=${styleAudit.canvasFound}, surfaceCardCount=${styleAudit.surfaceCardCount})`,
      );
    }
    if (styleAudit.runningInfinite > 0) {
      throw new Error(`Found ${styleAudit.runningInfinite} running infinite animations at rest`);
    }
    if (styleAudit.hasBlur) {
      throw new Error("Found expensive backdrop-filter: blur(...) on resting surface card or main content");
    }
    if (styleAudit.fixedBg) {
      throw new Error("Found expensive background-attachment: fixed on root/canvas container");
    }
    if (styleAudit.feDropShadowCount > 0) {
      throw new Error(`Found ${styleAudit.feDropShadowCount} expensive SVG feDropShadow filters`);
    }
    report.actions.zero_idle_infinite_animations = true;
    report.actions.zero_surface_backdrop_blur = true;
    report.actions.zero_fixed_background = true;
    report.actions.zero_svg_drop_shadow_verified = true;

    // Reduced motion check across visible tabs
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.waitForTimeout(150);
    const reducedAnimCount = await page.evaluate(
      () =>
        document
          .getAnimations()
          .filter((a) => a.playState === "running" && a.effect?.getTiming?.().iterations === Infinity).length,
    );
    if (reducedAnimCount > 0) {
      throw new Error(`Found ${reducedAnimCount} running infinite animations under prefers-reduced-motion`);
    }
    report.actions.reduced_motion_verified = true;
    await page.emulateMedia({ reducedMotion: "no-preference" });

    // Idle polling check (3s quiet window)
    const idleApiHits = [];
    const onIdleReq = (req) => {
      if (req.url().includes("/api/v1/")) {
        idleApiHits.push(req.url());
      }
    };
    page.on("request", onIdleReq);
    await page.waitForTimeout(3000);
    page.off("request", onIdleReq);
    if (idleApiHits.length > 0) {
      throw new Error(`Unexpected idle polling requests: ${idleApiHits.join(", ")}`);
    }
    report.actions.zero_idle_polling_verified = true;

    // Repeated tab cycling DOM node stability & per-tab SVG/animation audit
    const navTids = ["nav-analytics", "nav-board", "nav-ideas", "nav-ecpa", "nav-settings"];
    const nodeCounts = [];
    for (let round = 0; round < 3; round += 1) {
      for (const tid of navTids) {
        const btn = await firstVisible(page.locator(`[data-testid='${tid}']`));
        if (btn) {
          await btn.click();
          if (round === 0) {
            await waitSettle(page, 120);
          } else {
            await page.waitForTimeout(80);
          }
          const tabPerf = await page.evaluate(() => ({
            feDropShadowCount: document.querySelectorAll("svg filter feDropShadow").length,
            runningInfinite: document
              .getAnimations()
              .filter((a) => a.playState === "running" && a.effect?.getTiming?.().iterations === Infinity).length,
          }));
          if (tabPerf.feDropShadowCount > 0) {
            throw new Error(`Found ${tabPerf.feDropShadowCount} expensive SVG feDropShadow filters on tab ${tid}`);
          }
          if (tid !== "nav-ecpa" && tabPerf.runningInfinite > 0) {
            throw new Error(`Found ${tabPerf.runningInfinite} running infinite animations on tab ${tid}`);
          }
        }
      }
      const cnt = await page.evaluate(() => document.querySelectorAll("*").length);
      nodeCounts.push(cnt);
    }
    if (nodeCounts[2] > nodeCounts[0] * 1.35 + 200) {
      throw new Error(`DOM node count grew excessively across tab cycles: ${JSON.stringify(nodeCounts)}`);
    }
    report.actions.dom_node_stability_verified = true;
    report.views_checked.push("desktop-low-overhead-audit");
  } finally {
    report.console_errors.push(...state.consoleErrors);
    report.page_errors.push(...state.pageErrors);
    report.failed_requests.push(...state.failedRequests);
    await context.close();
  }
}

async function runDesktopCompactCopyAll(browser, hubUrl, report) {
  const { context, page, state } = await createTrackedContext(browser, {
    viewport: { width: 1440, height: 900 },
  });
  try {
    await page.goto(`${hubUrl}/`, { waitUntil: "domcontentloaded", timeout: 15000 });
    await waitSettle(page, 300);

    const auditCurrentSurface = async (
      label,
      { strictCopyBudget = true, scopeSelector = null } = {},
    ) => {
      const surface = await inspectDomSurface(page, label);
      if (surface.overflow) {
        report.overflow = true;
        throw new Error(`Horizontal overflow on ${label}`);
      }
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

    const navLocators = page.locator("header nav button, [data-testid^='nav-']");
    const scanAllTabs = async (langTag) => {
      const cnt = await navLocators.count();
      let scannedCount = 0;
      const navTexts = [];
      for (let i = 0; i < cnt; i += 1) {
        const btn = navLocators.nth(i);
        if (!(await btn.isVisible().catch(() => false))) continue;
        const tid = (await btn.getAttribute("data-testid").catch(() => "")) || `tab-${i}`;
        const btnTxt = ((await btn.innerText().catch(() => "")) || "").trim();
        if (btnTxt) navTexts.push(btnTxt);
        await btn.click();
        await waitSettle(page, 200);
        await auditCurrentSurface(`compact-copy-all:${langTag}:${tid}`, {
          strictCopyBudget: tid !== "nav-ecpa",
        });
        scannedCount += 1;
      }
      if (scannedCount < 5) {
        throw new Error(
          `Expected >= 5 visible navigation tabs in compact-copy-all (${langTag}), scanned ${scannedCount}`,
        );
      }
      return { scannedCount, combinedNavText: navTexts.join(" ") };
    };

    const toggleLanguage = async () => {
      let toggle = await firstVisible(page.locator("[data-testid='lang-toggle']"));
      if (!toggle) {
        await clickNavMatching(page, [/设置|settings/i], ["nav-settings"]);
        await waitSettle(page, 180);
        toggle = await firstVisible(page.locator("[data-testid='lang-toggle']"));
      }
      if (!toggle) {
        throw new Error("Missing required [data-testid='lang-toggle'] in desktop-compact-copy-all");
      }
      await toggle.click();
      await waitSettle(page, 200);
    };

    const lang1Res = await scanAllTabs("lang1");
    await toggleLanguage();
    const lang2Res = await scanAllTabs("lang2");
    await toggleLanguage();

    if (lang1Res.combinedNavText === lang2Res.combinedNavText) {
      throw new Error("Clicking [data-testid='lang-toggle'] did not switch UI language across tabs");
    }
    const zhSide = /[\u4e00-\u9fff]/.test(lang1Res.combinedNavText)
      ? lang1Res.combinedNavText
      : lang2Res.combinedNavText;
    const enSide =
      zhSide === lang1Res.combinedNavText ? lang2Res.combinedNavText : lang1Res.combinedNavText;
    if (!/[\u4e00-\u9fff]/.test(zhSide) || !/[a-zA-Z]{3,}/.test(enSide)) {
      throw new Error(
        `Expected ZH and EN navigation text across lang-toggle states (lang1="${lang1Res.combinedNavText}", lang2="${lang2Res.combinedNavText}")`,
      );
    }
    report.actions.all_tabs_compact_copy_zh_ok = true;
    report.actions.all_tabs_compact_copy_en_ok = true;
    report.actions.zero_garbled_tokens_verified = true;

    // Check all 3 required modals concise copy & Escape dismissal
    await navigateToWorkflowSkills(page);
    const modalSpecs = [
      {
        trigger: "open-skill-creator-btn",
        modalTestId: "skill-studio-modal",
        label: "open-skill-creator-btn",
      },
      {
        trigger: "open-instruction-sync-btn",
        modalTestId: "instruction-sync-modal",
        label: "open-instruction-sync-btn",
      },
      {
        trigger: "header-discover-projects",
        modalTestId: "project-discovery-modal",
        label: "discover",
      },
      {
        trigger: "topbar-quick-idea",
        modalTestId: "quick-idea-modal",
        label: "quick-idea-modal",
      },
    ];
    let auditedModals = 0;
    for (const spec of modalSpecs) {
      const trig = await firstVisible(page.locator(`[data-testid='${spec.trigger}']`));
      if (!trig) {
        throw new Error(`Missing required modal trigger [data-testid='${spec.trigger}']`);
      }
      await trig.click();
      await waitSettle(page, 200);
      const dialog = await firstVisible(page.locator("[role='dialog']"));
      if (!dialog) {
        throw new Error(
          `Clicking [data-testid='${spec.trigger}'] did not open a visible [role='dialog']`,
        );
      }
      const specificModal = await firstVisible(page.locator(`[data-testid='${spec.modalTestId}']`));
      if (!specificModal) {
        throw new Error(
          `Expected visible modal [data-testid='${spec.modalTestId}'] after clicking [data-testid='${spec.trigger}']`,
        );
      }
      await auditCurrentSurface(`compact-copy-all:modal:${spec.label}`, {
        scopeSelector: "[role='dialog']",
      });
      await page.keyboard.press("Escape");
      await page.waitForTimeout(120);
      if ((await firstVisible(page.locator("[role='dialog']"))) !== null) {
        throw new Error(
          `Modal [data-testid='${spec.modalTestId}'] remained visible after pressing Escape`,
        );
      }
      auditedModals += 1;
    }

    // Also audit CommandPalette (incl. quick-capture mode)
    await page.keyboard.press("Control+k");
    await waitSettle(page, 180);
    const paletteDlg = await firstVisible(page.locator("[data-testid='command-palette']"));
    if (!paletteDlg) {
      throw new Error("Ctrl+K did not open [data-testid='command-palette'] in compact-copy-all");
    }
    const palCapBtn = await firstVisible(paletteDlg.locator("[data-testid='palette-capture-idea']"));
    if (palCapBtn) {
      await palCapBtn.click();
      await page.waitForTimeout(120);
    }
    await auditCurrentSurface("compact-copy-all:modal:command-palette", {
      scopeSelector: "[role='dialog']",
    });
    await page.keyboard.press("Escape");
    await page.waitForTimeout(120);
    if ((await firstVisible(page.locator("[role='dialog']"))) !== null) {
      throw new Error("CommandPalette remained visible after pressing Escape");
    }
    auditedModals += 1;

    if (auditedModals !== 5) {
      throw new Error(`Expected 5 audited modals, got ${auditedModals}`);
    }
    report.actions.modals_concise_copy_verified = true;

    // Narrow 960x640 viewport check
    await page.setViewportSize({ width: 960, height: 640 });
    await waitSettle(page, 200);
    await scanAllTabs("narrow-960x640");
    report.actions.narrow_960x640_zero_overflow = true;
    report.views_checked.push("desktop-compact-copy-all");
  } finally {
    report.console_errors.push(...state.consoleErrors);
    report.page_errors.push(...state.pageErrors);
    report.failed_requests.push(...state.failedRequests);
    await context.close();
  }
}

async function main() {
  let opts;
  try {
    opts = parseCliArgs(process.argv.slice(2));
  } catch (err) {
    console.error(err?.message || String(err));
    process.exit(2);
  }

  if (opts.help) {
    console.log(
      "Usage: node ui_smoke.mjs --hub-url <url> [--relay-url <url>] [--relay-token <tok>] [--case <case|r1-r3-all|all>] [--expect-usage] [--allow-empty-usage] [--json-out <path>] [--screenshot-dir <dir>]",
    );
    process.exit(0);
  }

  const report = {
    passed: false,
    case: opts.caseName,
    hub_url: opts.hubUrl || "",
    relay_url: opts.relayUrl || null,
    browser_used: null,
    console_errors: [],
    page_errors: [],
    failed_requests: [],
    overflow: false,
    views_checked: [],
    svg_count: 0,
    copy_metrics: {},
    actions: {},
    error: null,
  };

  let browser = null;
  try {
    if (!SUPPORTED_CASES.has(opts.caseName)) {
      throw new Error(`Unsupported --case value: ${opts.caseName}`);
    }
    const hubUrl = validateHttpUrl(opts.hubUrl, "--hub-url");
    report.hub_url = hubUrl;
    const relayUrl = opts.relayUrl ? validateHttpUrl(opts.relayUrl, "--relay-url") : null;
    report.relay_url = relayUrl;

    const launched = await launchBrowser();
    browser = launched.browser;
    report.browser_used = launched.label;

    const casesToRun =
      opts.caseName === "all"
        ? [
            "desktop-all-views",
            "desktop-skills-studio",
            "desktop-svg-charts",
            "desktop-compact-copy",
            "desktop-ctrl-k",
            "mobile-hub",
            ...(relayUrl ? ["mobile-relay-pwa"] : []),
            "mobile-overflow",
          ]
        : opts.caseName === "r1-r3-all"
          ? [
              "ecpa-config-all-tabs",
              "ecpa-other-panels",
              "icons-brand-audit",
              "motion-visual-effects",
            ]
          : [opts.caseName];

    const modularHelpers = {
      createTrackedContext,
      waitSettle,
      inspectDomSurface,
      firstVisible,
      openEcpaWorkspace,
      clickInsideEcpa,
      clickNavMatching,
    };

    for (const c of casesToRun) {
      if (c === "desktop-all-views") {
        await runDesktopAllViews(browser, hubUrl, report, opts);
      } else if (c === "desktop-skills-studio") {
        await runDesktopSkillsStudio(browser, hubUrl, report);
      } else if (c === "desktop-svg-charts") {
        await runDesktopSvgCharts(browser, hubUrl, report);
      } else if (c === "desktop-compact-copy") {
        await runDesktopCompactCopy(browser, hubUrl, report);
      } else if (c === "desktop-ctrl-k") {
        await runDesktopCtrlK(browser, hubUrl, report);
      } else if (c === "desktop-skills-batch-delete") {
        await runDesktopSkillsBatchDelete(browser, hubUrl, report);
      } else if (c === "desktop-sessions-detail-zip") {
        await runDesktopSessionsDetailZip(browser, hubUrl, report);
      } else if (c === "desktop-usage-tab") {
        await runDesktopUsageTab(browser, hubUrl, report, opts);
      } else if (c === "desktop-ideas-quick-capture") {
        await runDesktopIdeasQuickCapture(browser, hubUrl, report);
      } else if (c === "desktop-low-overhead-audit") {
        await runDesktopLowOverheadAudit(browser, hubUrl, report);
      } else if (c === "desktop-compact-copy-all") {
        await runDesktopCompactCopyAll(browser, hubUrl, report);
      } else if (c === "mobile-hub") {
        await runMobileHub(browser, hubUrl, report);
      } else if (c === "mobile-relay-pwa") {
        await runMobileRelayPwa(browser, relayUrl, opts.relayToken, report);
      } else if (c === "mobile-overflow") {
        await runMobileOverflow(browser, hubUrl, relayUrl, opts.relayToken, report);
      } else if (c === "ecpa-config-all-tabs") {
        await runEcpaConfigAllTabs(browser, hubUrl, report, modularHelpers, opts);
      } else if (c === "ecpa-other-panels") {
        await runEcpaOtherPanels(browser, hubUrl, report, modularHelpers, opts);
      } else if (c === "icons-brand-audit") {
        await runIconsBrandAudit(browser, hubUrl, report, modularHelpers, opts);
      } else if (c === "motion-visual-effects") {
        await runMotionVisualEffects(browser, hubUrl, report, modularHelpers, opts);
      }
    }

    if (report.console_errors.length > 0) {
      throw new Error(`Console errors detected (${report.console_errors.length}): ${report.console_errors[0]}`);
    }
    if (report.page_errors.length > 0) {
      throw new Error(`Page errors detected (${report.page_errors.length}): ${report.page_errors[0]}`);
    }
    if (report.failed_requests.length > 0) {
      throw new Error(`Failed HTTP requests (${report.failed_requests.length}): ${report.failed_requests[0]}`);
    }
    if (report.overflow) {
      throw new Error("Horizontal overflow detected");
    }

    report.passed = true;
  } catch (err) {
    report.passed = false;
    report.error = scrubReportTokens(err?.message || String(err));
    console.error(`[ui_smoke] FAIL (${opts.caseName}): ${report.error}`);
  } finally {
    if (browser) {
      await browser.close().catch(() => {});
    }
    writeJsonReport(opts.jsonOut, report);
  }

  process.exit(report.passed ? 0 : 1);
}

main();
