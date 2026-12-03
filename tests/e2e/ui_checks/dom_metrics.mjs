import fs from "node:fs";
import path from "node:path";

export function rectsOverlap(a, b, tolerance = 1) {
  if (!a || !b) return false;
  if (a.width <= 0 || a.height <= 0 || b.width <= 0 || b.height <= 0) return false;
  const overlapX = Math.min(a.right, b.right) - Math.max(a.left, b.left);
  const overlapY = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
  return overlapX > tolerance && overlapY > tolerance;
}

export async function measureHorizontalOverflow(page) {
  return page.evaluate(() => {
    const docEl = document.documentElement;
    const scrollWidth = docEl ? docEl.scrollWidth : 0;
    const clientWidth = docEl ? docEl.clientWidth : 0;
    return {
      scrollWidth,
      clientWidth,
      overflow: scrollWidth > clientWidth,
    };
  });
}

export async function assertNoHorizontalOverflow(page, label, report = null) {
  const m = await measureHorizontalOverflow(page);
  if (m.overflow) {
    if (report) report.overflow = true;
    throw new Error(
      `Horizontal overflow on ${label}: scrollWidth=${m.scrollWidth} > clientWidth=${m.clientWidth}`,
    );
  }
  return m;
}

export async function collectImagesAndSvgsHealth(page, scopeSelector = "body") {
  return page.evaluate((sel) => {
    const root = document.querySelector(sel) || document.body;
    if (!root) {
      return {
        imgCount: 0,
        brokenImgs: [],
        logoImgs: [],
        svgCount: 0,
        emptySvgs: [],
      };
    }

    const isVisibleInTree = (el) => {
      if (typeof el.checkVisibility === "function") {
        if (!el.checkVisibility({ checkOpacity: false, checkVisibilityCSS: true })) {
          return false;
        }
      }
      let cur = el;
      while (cur && cur !== document.documentElement) {
        if (cur.hasAttribute("hidden")) return false;
        const hiddenAttr = cur.getAttribute("aria-hidden");
        if (hiddenAttr === "true" && cur.dataset && cur.dataset.ecpaActive === "false") {
          return false;
        }
        const cs = getComputedStyle(cur);
        if (cs.display === "none" || cs.visibility === "hidden") return false;
        if (cs.clipPath === "inset(50%)" || cs.clip === "rect(0px, 0px, 0px, 0px)") return false;
        cur = cur.parentElement;
      }
      return true;
    };

    const brokenImgs = [];
    const logoImgs = [];
    const imgs = Array.from(root.querySelectorAll("img")).filter(isVisibleInTree);
    for (const img of imgs) {
      const src = img.getAttribute("src") || img.currentSrc || "";
      if (/logo\.jpg|logo-/i.test(src)) {
        logoImgs.push({ src, alt: img.getAttribute("alt") || "" });
      }
      const r = img.getBoundingClientRect();
      if (!img.complete || img.naturalWidth === 0 || r.width <= 0 || r.height <= 0) {
        brokenImgs.push({
          src: src.slice(0, 120),
          complete: img.complete,
          naturalWidth: img.naturalWidth,
          width: Math.round(r.width),
          height: Math.round(r.height),
        });
      }
    }

    const emptySvgs = [];
    const svgs = Array.from(root.querySelectorAll("svg")).filter(isVisibleInTree);
    for (const svg of svgs) {
      const r = svg.getBoundingClientRect();
      const shapeCount = svg.querySelectorAll(
        "path, circle, rect, line, polyline, polygon, ellipse, use, text",
      ).length;
      if (r.width <= 0 || r.height <= 0 || shapeCount === 0) {
        emptySvgs.push({
          cls: String(svg.getAttribute("class") || "").slice(0, 80),
          width: Math.round(r.width),
          height: Math.round(r.height),
          shapeCount,
        });
      }
    }

    return {
      imgCount: imgs.length,
      brokenImgs,
      logoImgs,
      svgCount: svgs.length,
      emptySvgs,
    };
  }, scopeSelector);
}

export async function checkIconTextOverlap(page, scopeSelector = "body") {
  return page.evaluate((sel) => {
    const root = document.querySelector(sel) || document.body;
    if (!root) return [];

    const isVisibleInTree = (el) => {
      if (typeof el.checkVisibility === "function") {
        if (!el.checkVisibility({ checkOpacity: false, checkVisibilityCSS: true })) {
          return false;
        }
      }
      const cs = getComputedStyle(el);
      if (cs.display === "none" || cs.visibility === "hidden") return false;
      const r = el.getBoundingClientRect();
      return r.width > 0 && r.height > 0;
    };

    const isVisuallyHiddenBetween = (el, stopAt) => {
      let cur = el;
      while (cur && cur !== stopAt) {
        const cs = getComputedStyle(cur);
        if (cs.display === "none" || cs.visibility === "hidden" || cs.opacity === "0") {
          return true;
        }
        if (cs.clipPath === "inset(50%)" || cs.clip === "rect(0px, 0px, 0px, 0px)") {
          return true;
        }
        const r = cur.getBoundingClientRect();
        if (cs.overflow === "hidden" && (r.width <= 2 || r.height <= 2)) {
          return true;
        }
        cur = cur.parentElement;
      }
      return false;
    };

    const overlaps = [];
    const controls = Array.from(
      root.querySelectorAll("button, a, [role='tab'], [role='menuitem'], label, summary, h1, h2, h3"),
    ).filter(isVisibleInTree);

    for (const ctrl of controls) {
      const isHeadingOrLabel = ctrl.matches("label, summary, h1, h2, h3");
      const icons = isHeadingOrLabel
        ? Array.from(ctrl.children).filter(
            (ch) => (ch.tagName.toLowerCase() === "svg" || ch.tagName.toLowerCase() === "img") && isVisibleInTree(ch),
          )
        : Array.from(ctrl.querySelectorAll("svg, img")).filter(isVisibleInTree);
      if (icons.length === 0) continue;

      const walker = document.createTreeWalker(ctrl, NodeFilter.SHOW_TEXT, null);
      const textRects = [];
      let node;
      while ((node = walker.nextNode())) {
        if (!node.nodeValue || !node.nodeValue.trim()) continue;
        const parentEl = node.parentElement;
        if (!parentEl || !isVisibleInTree(parentEl) || isVisuallyHiddenBetween(parentEl, ctrl)) {
          continue;
        }
        // Collect painted clip bounds from any overflow: hidden|clip ancestor up to ctrl
        const clipBounds = [];
        let anc = parentEl;
        while (anc && anc !== ctrl.parentElement) {
          const acs = getComputedStyle(anc);
          if (
            acs.overflow === "hidden" ||
            acs.overflow === "clip" ||
            acs.overflowX === "hidden" ||
            acs.overflowX === "clip"
          ) {
            clipBounds.push(anc.getBoundingClientRect());
          }
          anc = anc.parentElement;
        }
        const range = document.createRange();
        range.selectNodeContents(node);
        for (const rawTr of range.getClientRects()) {
          let left = rawTr.left;
          let right = rawTr.right;
          let top = rawTr.top;
          let bottom = rawTr.bottom;
          for (const cb of clipBounds) {
            left = Math.max(left, cb.left);
            right = Math.min(right, cb.right);
            top = Math.max(top, cb.top);
            bottom = Math.min(bottom, cb.bottom);
          }
          const width = right - left;
          const height = bottom - top;
          if (width > 1 && height > 1) {
            textRects.push({
              text: node.nodeValue.trim().slice(0, 32),
              container: parentEl,
              left,
              right,
              top,
              bottom,
              width,
              height,
            });
          }
        }
      }
      if (textRects.length === 0) continue;

      for (const icon of icons) {
        if (isVisuallyHiddenBetween(icon, ctrl)) continue;
        const ir = icon.getBoundingClientRect();
        if (ir.width <= 0 || ir.height <= 0) continue;
        for (const tr of textRects) {
          if (icon.contains(tr.container)) continue;
          const ox = Math.min(ir.right, tr.right) - Math.max(ir.left, tr.left);
          const oy = Math.min(ir.bottom, tr.bottom) - Math.max(ir.top, tr.top);
          if (ox > 2.5 && oy > 2.5) {
            overlaps.push({
              control: (ctrl.innerText || "").replace(/\s+/g, " ").trim().slice(0, 40),
              text: tr.text,
              overlapX: Math.round(ox),
              overlapY: Math.round(oy),
            });
          }
        }
      }
    }

    // Check <input> / <textarea> addon icons overlapping the input's text content box
    const skipInputTypes = new Set([
      "checkbox",
      "radio",
      "hidden",
      "range",
      "color",
      "file",
      "button",
      "submit",
      "reset",
      "image",
    ]);
    const inputs = Array.from(root.querySelectorAll("input, textarea")).filter((el) => {
      if (!isVisibleInTree(el)) return false;
      if ((el.getAttribute("role") || "").toLowerCase() === "switch") return false;
      if (el.tagName.toLowerCase() === "input") {
        const t = (el.getAttribute("type") || "text").toLowerCase();
        if (skipInputTypes.has(t)) return false;
      }
      const cs = getComputedStyle(el);
      return Number.parseFloat(cs.opacity || "1") > 0;
    });

    for (const inp of inputs) {
      let container = inp.parentElement;
      if (!container) continue;
      if (container.children.length === 1 && container.parentElement && container.parentElement !== root) {
        container = container.parentElement;
      }
      const addonIcons = Array.from(container.querySelectorAll("svg, img")).filter(
        (ic) => isVisibleInTree(ic) && !isVisuallyHiddenBetween(ic, container),
      );
      if (addonIcons.length === 0) continue;

      const cs = getComputedStyle(inp);
      const ir = inp.getBoundingClientRect();
      const padL = Number.parseFloat(cs.paddingLeft || "0") || 0;
      const padR = Number.parseFloat(cs.paddingRight || "0") || 0;
      const padT = Number.parseFloat(cs.paddingTop || "0") || 0;
      const padB = Number.parseFloat(cs.paddingBottom || "0") || 0;
      const contentBox = {
        left: ir.left + padL,
        right: ir.right - padR,
        top: ir.top + padT,
        bottom: ir.bottom - padB,
      };
      if (contentBox.right - contentBox.left <= 4 || contentBox.bottom - contentBox.top <= 4) {
        continue;
      }

      for (const icon of addonIcons) {
        const icr = icon.getBoundingClientRect();
        if (icr.width <= 0 || icr.height <= 0) continue;
        const ox = Math.min(icr.right, contentBox.right) - Math.max(icr.left, contentBox.left);
        const oy = Math.min(icr.bottom, contentBox.bottom) - Math.max(icr.top, contentBox.top);
        if (ox > 2.5 && oy > 2.5) {
          overlaps.push({
            control: (
              inp.getAttribute("aria-label") ||
              inp.getAttribute("placeholder") ||
              inp.id ||
              inp.tagName.toLowerCase()
            ).slice(0, 40),
            text: (inp.getAttribute("placeholder") || inp.value || "<input>").slice(0, 32),
            overlapX: Math.round(ox),
            overlapY: Math.round(oy),
          });
        }
      }
    }
    return overlaps;
  }, scopeSelector);
}

export async function waitUntilOpaque(page, selector, { timeoutMs = 1500, minOpacity = 0.9 } = {}) {
  const loc = page.locator(selector).first();
  await loc.waitFor({ state: "visible", timeout: timeoutMs });
  const deadline = Date.now() + timeoutMs;
  let lastOpacity = 0;
  while (Date.now() < deadline) {
    lastOpacity = await loc
      .evaluate((el) => Number.parseFloat(getComputedStyle(el).opacity || "1"))
      .catch(() => 0);
    if (lastOpacity >= minOpacity) {
      return lastOpacity;
    }
    await page.waitForTimeout(40);
  }
  throw new Error(
    `Element ${selector} did not reach opacity >= ${minOpacity} within ${timeoutMs}ms (got ${lastOpacity})`,
  );
}

export async function dismissModalWithEscape(page, modalSelector, maxMs = 400) {
  const modal = page.locator(modalSelector).first();
  await modal.waitFor({ state: "visible", timeout: 3000 });
  const t0 = Date.now();
  await page.keyboard.press("Escape");
  await modal.waitFor({ state: "hidden", timeout: Math.max(maxMs + 250, 650) });
  const elapsed = Date.now() - t0;
  if (elapsed > maxMs) {
    throw new Error(
      `Modal ${modalSelector} took ${elapsed}ms to dismiss via Escape (limit ${maxMs}ms)`,
    );
  }
  return elapsed;
}

export async function maybeSaveScreenshot(page, screenshotDir, filename) {
  if (!screenshotDir) return null;
  fs.mkdirSync(screenshotDir, { recursive: true });
  const out = path.join(screenshotDir, filename);
  await page.screenshot({ path: out, fullPage: false });
  return out;
}
