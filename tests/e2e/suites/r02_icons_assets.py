"""Requirement-driven Tier 1 & Tier 2 E2E suites for R02 (Work Flow Icon Unification & OSS UI Icons)."""

from __future__ import annotations

import json
import re
import struct
import xml.etree.ElementTree as ET
import zlib
from pathlib import Path
from typing import TYPE_CHECKING

from lib.clients import HttpClient
from lib.config import TestCase
from lib.usage_fixtures import seed_full_usage_sandbox

from .common import create_project, ensure_sandbox_hub, run_ui_smoke

if TYPE_CHECKING:
    from lib.sandbox import TestContext

PNG_SIG = b"\x89PNG\r\n\x1a\n"
WORKFLOW_BLUE = (37, 99, 235)  # #2563EB


def _paeth(a: int, b: int, c: int) -> int:
    p = a + b - c
    pa = abs(p - a)
    pb = abs(p - b)
    pc = abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    if pb <= pc:
        return b
    return c


def _decode_png_rgba(data: bytes) -> tuple[int, int, list[tuple[int, int, int, int]]]:
    if not data.startswith(PNG_SIG):
        raise AssertionError("Invalid PNG signature")
    pos = len(PNG_SIG)
    width = height = bit_depth = color_type = 0
    palette: list[tuple[int, int, int]] = []
    trns: bytes = b""
    idat_chunks: list[bytes] = []

    while pos + 8 <= len(data):
        length, ctype = struct.unpack(">I4s", data[pos : pos + 8])
        pos += 8
        chunk = data[pos : pos + length]
        pos += length + 4  # skip CRC
        if ctype == b"IHDR":
            width, height, bit_depth, color_type, comp, flt, interlace = struct.unpack(
                ">IIBBBBB", chunk
            )
            assert comp == 0 and flt == 0, f"Unsupported PNG compression/filter: {comp}/{flt}"
            assert interlace == 0, f"Interlaced PNG not supported in stdlib check: {interlace}"
            assert bit_depth == 8, f"Expected 8-bit PNG, got {bit_depth}-bit"
        elif ctype == b"PLTE":
            palette = [
                (chunk[i], chunk[i + 1], chunk[i + 2])
                for i in range(0, len(chunk) - 2, 3)
            ]
        elif ctype == b"tRNS":
            trns = chunk
        elif ctype == b"IDAT":
            idat_chunks.append(chunk)
        elif ctype == b"IEND":
            break

    bpp_map = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}
    assert color_type in bpp_map, f"Unsupported PNG color_type={color_type}"
    bpp = bpp_map[color_type]
    raw = zlib.decompress(b"".join(idat_chunks))
    stride = width * bpp
    expected_len = height * (1 + stride)
    assert len(raw) == expected_len, f"PNG IDAT length {len(raw)} != {expected_len}"

    prev_row = bytearray(stride)
    pixels: list[tuple[int, int, int, int]] = []
    offset = 0
    for _y in range(height):
        flt_type = raw[offset]
        offset += 1
        row = bytearray(raw[offset : offset + stride])
        offset += stride
        if flt_type == 1:
            for i in range(bpp, stride):
                row[i] = (row[i] + row[i - bpp]) & 0xFF
        elif flt_type == 2:
            for i in range(stride):
                row[i] = (row[i] + prev_row[i]) & 0xFF
        elif flt_type == 3:
            for i in range(stride):
                left = row[i - bpp] if i >= bpp else 0
                row[i] = (row[i] + ((left + prev_row[i]) >> 1)) & 0xFF
        elif flt_type == 4:
            for i in range(stride):
                left = row[i - bpp] if i >= bpp else 0
                up = prev_row[i]
                up_left = prev_row[i - bpp] if i >= bpp else 0
                row[i] = (row[i] + _paeth(left, up, up_left)) & 0xFF
        elif flt_type != 0:
            raise AssertionError(f"Unknown PNG scanline filter: {flt_type}")

        prev_row = row
        if color_type == 6:
            for i in range(0, stride, 4):
                pixels.append((row[i], row[i + 1], row[i + 2], row[i + 3]))
        elif color_type == 2:
            for i in range(0, stride, 3):
                pixels.append((row[i], row[i + 1], row[i + 2], 255))
        elif color_type == 3:
            for i in range(stride):
                idx = row[i]
                r, g, b = palette[idx]
                a = trns[idx] if idx < len(trns) else 255
                pixels.append((r, g, b, a))
        elif color_type == 4:
            for i in range(0, stride, 2):
                v = row[i]
                pixels.append((v, v, v, row[i + 1]))
        else:  # color_type == 0
            for i in range(stride):
                v = row[i]
                pixels.append((v, v, v, 255))

    return width, height, pixels


def _is_workflow_blue(r: int, g: int, b: int) -> bool:
    dist_sq = (
        (r - WORKFLOW_BLUE[0]) ** 2
        + (g - WORKFLOW_BLUE[1]) ** 2
        + (b - WORKFLOW_BLUE[2]) ** 2
    )
    if dist_sq <= 22 * 22:
        return True
    # Work Flow cobalt gradient (#4274ec -> #163da4)
    return b >= 140 and (b - g) >= 40 and (b - r) >= 70 and r <= 110 and g <= 165


def _assert_workflow_palette(pixels: list[tuple[int, int, int, int]], label: str) -> None:
    blue_hits = 0
    white_hits = 0
    opaque_hits = 0
    for r, g, b, a in pixels:
        if a < 180:
            continue
        opaque_hits += 1
        if _is_workflow_blue(r, g, b):
            blue_hits += 1
        if r >= 220 and g >= 220 and b >= 220:
            white_hits += 1

    assert opaque_hits > 0, f"{label}: icon has zero opaque pixels"
    assert blue_hits >= max(8, int(opaque_hits * 0.15)), (
        f"{label}: missing Work Flow cobalt/#2563EB brand color (blue_hits={blue_hits}, opaque={opaque_hits})"
    )
    assert white_hits >= max(4, int(opaque_hits * 0.04)), (
        f"{label}: missing white foreground glyph pixels (white_hits={white_hits}, opaque={opaque_hits})"
    )


def _verify_ico_file(path: Path) -> None:
    raw = path.read_bytes()
    assert len(raw) >= 22, f"{path}: ICO too small ({len(raw)} B)"
    reserved, img_type, count = struct.unpack("<HHH", raw[:6])
    assert reserved == 0 and img_type == 1 and count >= 1, (
        f"{path}: invalid ICO header ({reserved}, {img_type}, {count})"
    )
    found_workflow_palette = False
    for idx in range(count):
        off = 6 + idx * 16
        w_byte, h_byte, _cc, _res, _planes, _bpp, size, img_off = struct.unpack(
            "<BBBBHHII", raw[off : off + 16]
        )
        assert img_off + size <= len(raw), f"{path}: ICO entry {idx} out of bounds"
        blob = raw[img_off : img_off + size]
        if blob.startswith(PNG_SIG):
            _pw, _ph, pixels = _decode_png_rgba(blob)
            _assert_workflow_palette(pixels, f"{path.name}[{idx}]")
            found_workflow_palette = True
        else:
            # Classic BMP DIB inside ICO (header >= 40 bytes, 32bpp BGRA or indexed)
            assert len(blob) >= 40, f"{path}: ICO DIB entry {idx} invalid size {len(blob)}"
            hdr_sz, _bw, _bh2, _bp, bit_count = struct.unpack("<IiiHH", blob[:16])
            assert hdr_sz == 40, f"{path}: unexpected ICO DIB header size {hdr_sz}"
            if bit_count == 32:
                w = w_byte or 256
                h = h_byte or 256
                xor_len = w * h * 4
                xor_bytes = blob[hdr_sz : hdr_sz + xor_len]
                pixels = [
                    (xor_bytes[i + 2], xor_bytes[i + 1], xor_bytes[i], xor_bytes[i + 3])
                    for i in range(0, min(len(xor_bytes), xor_len) - 3, 4)
                ]
                _assert_workflow_palette(pixels, f"{path.name}[{idx}:dib32]")
                found_workflow_palette = True
            elif bit_count == 8:
                # 256-color palette DIB: 256*4 BGRA palette entries follow header
                pal_off = hdr_sz
                pal_end = pal_off + 256 * 4
                pal = blob[pal_off:pal_end]
                for p in range(0, len(pal) - 3, 4):
                    b, g, r, _ = pal[p : p + 4]
                    if _is_workflow_blue(r, g, b):
                        found_workflow_palette = True
                        break
    assert found_workflow_palette, f"{path}: no ICO frame matched Work Flow #2563EB palette"


def _verify_icns_file(path: Path) -> None:
    icns = path.read_bytes()
    assert len(icns) >= 8 and icns[:4] == b"icns", f"{path}: invalid ICNS magic"
    total_len = struct.unpack(">I", icns[4:8])[0]
    assert total_len == len(icns), f"{path}: ICNS length {total_len} != {len(icns)}"

    pos = 8
    decoded_png_chunks = 0
    while pos + 8 <= len(icns):
        tag = icns[pos : pos + 4]
        chunk_len = struct.unpack(">I", icns[pos + 4 : pos + 8])[0]
        assert chunk_len >= 8 and pos + chunk_len <= len(icns), (
            f"{path}: invalid ICNS chunk {tag!r} length={chunk_len} at offset {pos}"
        )
        payload = icns[pos + 8 : pos + chunk_len]
        if payload.startswith(PNG_SIG):
            _pw, _ph, pixels = _decode_png_rgba(payload)
            tag_label = tag.decode("ascii", errors="replace")
            _assert_workflow_palette(pixels, f"{path.name}[{tag_label}]")
            decoded_png_chunks += 1
        pos += chunk_len

    assert pos == len(icns), f"{path}: trailing bytes after ICNS chunks ({pos} != {len(icns)})"
    assert decoded_png_chunks >= 1, f"{path}: no embedded Work Flow PNG chunks decoded in ICNS"


def _seed_project(ctx: TestContext) -> str:
    ws = ctx.clone_workspace(init_git=False)
    seed_full_usage_sandbox(ws.cpa_data_dir, ws.cockpit_tools_dir, mirrored_dedup=True)
    hub_url = ensure_sandbox_hub(ctx, ws)
    hub = HttpClient(hub_url, timeout=ctx.config.timeout_s)
    create_project(hub, "R02 Icon Project", local_path=str(ws.project_dir), next_action="Verify icons")
    return hub_url


def t1_r02_01(ctx: TestContext) -> None:
    """Zero logo.jpg in web/src/**, web/dist/assets/**, and runtime DOM."""
    root = ctx.config.repo_root
    legacy_logo = root / "web" / "src" / "ecpa" / "assets" / "logo.jpg"
    assert not legacy_logo.exists(), f"Residual brand logo file still exists: {legacy_logo}"

    src_hits = []
    for p in (root / "web" / "src").rglob("*"):
        if p.is_file() and p.suffix.lower() in {".ts", ".tsx", ".js", ".jsx", ".css", ".scss"}:
            txt = p.read_text(encoding="utf-8", errors="replace")
            if "logo.jpg" in txt:
                src_hits.append(p.relative_to(root).as_posix())
    assert not src_hits, f"Residual logo.jpg imports in web/src: {src_hits}"

    dist_assets = root / "web" / "dist" / "assets"
    if dist_assets.is_dir():
        dist_logos = [p.name for p in dist_assets.iterdir() if "logo" in p.name.lower() and p.suffix.lower() == ".jpg"]
        assert not dist_logos, f"Residual logo jpg in web/dist/assets: {dist_logos}"

    hub_url = _seed_project(ctx)
    rep = run_ui_smoke(ctx, hub_url, "icons-brand-audit", timeout_s=120.0)
    assert rep.get("actions", {}).get("zero_dom_logo_jpg") is True


def t1_r02_02(ctx: TestContext) -> None:
    """Work Flow /icon.svg (#2563EB) rendered in topbar, ECPA sidebar, EasyModePage & PWA manifest/index.html."""
    root = ctx.config.repo_root
    icon_svg = (root / "web" / "public" / "icon.svg").read_text(encoding="utf-8")
    icon_svg_lower = icon_svg.lower()
    assert ("#2563eb" in icon_svg_lower or "#4274ec" in icon_svg_lower) and "<svg" in icon_svg_lower
    manifest = json.loads((root / "web" / "public" / "manifest.webmanifest").read_text(encoding="utf-8"))
    assert manifest.get("name") == "Work Flow"
    assert any(ic.get("src") == "/icon.svg" for ic in manifest.get("icons", []))
    index_html = (root / "web" / "index.html").read_text(encoding="utf-8")
    assert 'href="/icon.svg"' in index_html and "<title>Work Flow</title>" in index_html

    hub_url = _seed_project(ctx)
    rep = run_ui_smoke(ctx, hub_url, "icons-brand-audit", timeout_s=120.0)
    acts = rep.get("actions", {})
    assert acts.get("topbar_workflow_icon_ok") is True
    assert acts.get("ecpa_brand_uses_workflow_icon") is True
    assert acts.get("easymode_brand_uses_workflow_icon") is True


def t1_r02_03(ctx: TestContext) -> None:
    """Desktop bundle icons (crates/wp-desktop/icons/* & assets/*) match Work Flow #2563EB icon."""
    desk = ctx.config.repo_root / "crates" / "wp-desktop"
    rgba = (desk / "assets" / "icon_32.rgba").read_bytes()
    assert len(rgba) == 4096, f"Expected 4096 bytes for icon_32.rgba, got {len(rgba)}"
    rgba_pixels = [tuple(rgba[i : i + 4]) for i in range(0, 4096, 4)]
    assert (37, 99, 235, 255) in rgba_pixels and (255, 255, 255, 255) in rgba_pixels

    for fname in ("32x32.png", "128x128.png", "128x128@2x.png", "icon.png"):
        fpath = desk / "icons" / fname
        assert fpath.is_file(), f"Missing desktop icon {fpath}"
        _w, _h, pixels = _decode_png_rgba(fpath.read_bytes())
        _assert_workflow_palette(pixels, fname)

    _verify_ico_file(desk / "icons" / "icon.ico")
    _verify_ico_file(desk / "assets" / "icon.ico")
    _verify_icns_file(desk / "icons" / "icon.icns")


def t1_r02_04(ctx: TestContext) -> None:
    """Tray tooltips & Tauri config brand as 'Work Flow' with zero 'EasyCLIProxyAPI' tray tooltip leaks."""
    desk = ctx.config.repo_root / "crates" / "wp-desktop"
    tauri_cfg = json.loads((desk / "tauri.conf.json").read_text(encoding="utf-8"))
    assert tauri_cfg.get("productName") == "Work Flow"
    assert tauri_cfg.get("app", {}).get("windows", [{}])[0].get("title") == "Work Flow"

    tray_rs = (desk / "src" / "tray.rs").read_text(encoding="utf-8")
    assert '.tooltip("Work Flow")' in tray_rs, "tray.rs missing .tooltip(\"Work Flow\")"
    assert '.tooltip("EasyCLIProxyAPI")' not in tray_rs, "tray.rs still has .tooltip(\"EasyCLIProxyAPI\")"

    i18n_rs = (desk / "src" / "native_i18n.rs").read_text(encoding="utf-8")
    tooltip_lines = re.findall(r'NativeText::TooltipCore\w+\s*=>\s*"([^"]+)"', i18n_rs)
    assert len(tooltip_lines) >= 25, f"Expected >= 25 TooltipCore variants across 5 locales, got {len(tooltip_lines)}"
    bad = [line for line in tooltip_lines if "EasyCLIProxyAPI" in line or not line.startswith("Work Flow")]
    assert not bad, f"Tray tooltip strings still leak non-Work-Flow branding: {bad}"


def t1_r02_05(ctx: TestContext) -> None:
    """Zero broken <img>/empty <svg>, zero icon/text overlap, and BrandIcon covers all 5 new providers."""
    brand_tsx = (ctx.config.repo_root / "web" / "src" / "ecpa" / "components" / "BrandIcon.tsx").read_text(
        encoding="utf-8"
    )
    for provider_asset in ("grok.svg", "openclaw.svg", "hermes.png", "workbuddy.png", "zai.svg"):
        assert provider_asset in brand_tsx, f"BrandIcon.tsx missing provider asset import {provider_asset}"

    hub_url = _seed_project(ctx)
    rep = run_ui_smoke(ctx, hub_url, "icons-brand-audit", timeout_s=120.0)
    acts = rep.get("actions", {})
    assert acts.get("zero_broken_images_or_empty_svgs") is True
    assert acts.get("zero_icon_text_overlap") is True


def t2_r02_01(ctx: TestContext) -> None:
    """Multi-viewport (1440x900, 960x640, 390x844) icon & brand logo rendering without clipping or distortion."""
    hub_url = _seed_project(ctx)
    rep = run_ui_smoke(ctx, hub_url, "icons-brand-audit", timeout_s=120.0)
    assert rep.get("actions", {}).get("multiviewport_icons_ok") is True
    assert rep.get("overflow") is False


def t2_r02_02(ctx: TestContext) -> None:
    """All provider/client icons & OSS SVG icons have valid headers/shapes and zero external http(s) fetches."""
    root = ctx.config.repo_root
    oss_dir = root / "web" / "src" / "assets" / "oss-icons"
    assert oss_dir.is_dir(), f"Missing OSS icons directory: {oss_dir}"
    icon_dirs = [root / "web" / "src" / "ecpa" / "assets" / "icons", oss_dir]

    total_checked = 0
    oss_svg_checked = 0
    for idir in icon_dirs:
        assert idir.is_dir(), f"Missing icon directory: {idir}"
        for fpath in sorted(idir.iterdir()):
            if not fpath.is_file():
                continue
            ext = fpath.suffix.lower()
            if ext == ".svg":
                txt = fpath.read_text(encoding="utf-8")
                non_ns = re.sub(
                    r'xmlns(?::\w+)?=["\']https?://www\.w3\.org/[^"\']+["\']',
                    "",
                    txt,
                )
                assert "http://" not in non_ns and "https://" not in non_ns, (
                    f"Unexpected external URL inside SVG icon {fpath}"
                )
                tree = ET.fromstring(txt)
                assert tree.tag.endswith("svg"), f"Invalid root tag in {fpath}"
                total_checked += 1
                if idir == oss_dir:
                    oss_svg_checked += 1
            elif ext == ".png":
                w, h, _px = _decode_png_rgba(fpath.read_bytes())
                assert w > 0 and h > 0, f"Zero-dim PNG {fpath}"
                total_checked += 1
    assert oss_svg_checked >= 1, f"Expected >= 1 valid .svg icon in {oss_dir}, found {oss_svg_checked}"
    assert total_checked >= 24, f"Expected >= 24 provider/OSS icons, found {total_checked}"


def t2_r02_03(ctx: TestContext) -> None:
    """Desktop icon multi-size boundary validation (32x32, 128x128, 256x256, ICO, ICNS, RGBA)."""
    desk = ctx.config.repo_root / "crates" / "wp-desktop"
    expected_dims = {
        "32x32.png": (32, 32),
        "128x128.png": (128, 128),
        "128x128@2x.png": (256, 256),
    }
    for fname, (ew, eh) in expected_dims.items():
        w, h, pixels = _decode_png_rgba((desk / "icons" / fname).read_bytes())
        assert (w, h) == (ew, eh), f"{fname}: expected {(ew, eh)}, got {(w, h)}"
        _assert_workflow_palette(pixels, fname)

    w_main, h_main, px_main = _decode_png_rgba((desk / "icons" / "icon.png").read_bytes())
    assert w_main >= 256 and h_main >= 256, f"icon.png too small: {(w_main, h_main)}"
    _assert_workflow_palette(px_main, "icon.png")
    _verify_ico_file(desk / "icons" / "icon.ico")
    _verify_ico_file(desk / "assets" / "icon.ico")
    _verify_icns_file(desk / "icons" / "icon.icns")


def t2_r02_04(ctx: TestContext) -> None:
    """Tray i18n boundary check across all 5 locales (zh-CN, zh-TW, ja, ru, en)."""
    i18n_rs = (ctx.config.repo_root / "crates" / "wp-desktop" / "src" / "native_i18n.rs").read_text(
        encoding="utf-8"
    )
    for locale_arm in ('"zh-CN"', '"zh-TW"', '"ja"', '"ru"', "_ =>"):
        assert locale_arm in i18n_rs, f"Missing locale arm {locale_arm} in native_i18n.rs"
    variants = re.findall(r'NativeText::(TooltipCore\w+)\s*=>\s*"([^"]+)"', i18n_rs)
    assert len(variants) == 25, f"Expected 5x5=25 TooltipCore strings, got {len(variants)}"
    for variant, text in variants:
        assert text.startswith("Work Flow · "), (
            f"{variant} must start with 'Work Flow · ', got {text!r}"
        )
        assert "EasyCLIProxyAPI" not in text, f"{variant} leaked EasyCLIProxyAPI: {text!r}"


def t2_r02_05(ctx: TestContext) -> None:
    """Dark/light theme-switch icon visibility & BrandIcon.tsx pattern coverage boundary."""
    brand_tsx = (ctx.config.repo_root / "web" / "src" / "ecpa" / "components" / "BrandIcon.tsx").read_text(
        encoding="utf-8"
    )
    for token in ("grok", "openclaw", "hermes", "workbuddy", "zai", "Boxes"):
        assert re.search(token, brand_tsx, re.IGNORECASE), (
            f"BrandIcon.tsx missing pattern/fallback token {token!r}"
        )
    hub_url = _seed_project(ctx)
    rep = run_ui_smoke(ctx, hub_url, "icons-brand-audit", timeout_s=120.0)
    acts = rep.get("actions", {})
    assert acts.get("dark_theme_icons_ok") is True
    assert acts.get("zero_external_asset_requests") is True


def get_tier1_tests() -> list[TestCase]:
    return [
        TestCase("T1-R02-01", 1, "R02", "Zero logo.jpg in web/src, web/dist, and runtime DOM", ["hub", "ui", "playwright", "workspace"], t1_r02_01),
        TestCase("T1-R02-02", 1, "R02", "Work Flow /icon.svg rendered across topbar, ECPA sidebar, EasyMode & PWA manifest", ["hub", "ui", "playwright", "workspace"], t1_r02_02),
        TestCase("T1-R02-03", 1, "R02", "Desktop icons/* & assets/* regenerated from Work Flow #2563EB icon", [], t1_r02_03),
        TestCase("T1-R02-04", 1, "R02", "Native tray tooltips & tauri.conf.json brand as 'Work Flow' across locales", [], t1_r02_04),
        TestCase("T1-R02-05", 1, "R02", "Zero broken img/svg, zero icon/text overlap & BrandIcon 5-provider coverage", ["hub", "ui", "playwright", "workspace"], t1_r02_05),
    ]


def get_tier2_tests() -> list[TestCase]:
    return [
        TestCase("T2-R02-01", 2, "R02", "Multi-viewport (1440x900, 960x640, 390x844) icon & logo rendering", ["hub", "ui", "playwright", "workspace"], t2_r02_01),
        TestCase("T2-R02-02", 2, "R02", "All provider & OSS SVG/PNG icons have valid headers and zero external fetches", [], t2_r02_02),
        TestCase("T2-R02-03", 2, "R02", "Desktop icon multi-size pixel dimensions (32, 128, 256, ICO) & #2563EB match", [], t2_r02_03),
        TestCase("T2-R02-04", 2, "R02", "Tray i18n 5-locale TooltipCore* formatting boundary without ECPA leak", [], t2_r02_04),
        TestCase("T2-R02-05", 2, "R02", "ECPA light/dark icon visibility & BrandIcon fallback boundary", ["hub", "ui", "playwright", "workspace"], t2_r02_05),
    ]
