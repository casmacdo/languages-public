"""Reusable browser layout checks for UI components.

Use `collect_issues(page)` from Playwright flows, or audit a local Wrangler
instance:

  LANGUAGES_TEST_PASSPHRASE=test-pass uv run --with playwright \
    python3 scripts/ui_quality.py --url http://127.0.0.1:8787/player

Checks stay geometry-based: horizontal overflow, controls outside the viewport,
light-mode metadata, and knowledge-map SVG label collisions with nodes, the
center badge, and each other. No learner text is read or logged.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import sys
from pathlib import Path

KNOWLEDGE_MAP_AUDIT_JS = r"""() => {
  const svg = document.querySelector('#knowledge-map-card svg.knowledge-map-svg');
  if (!svg || svg.getClientRects().length === 0) {
    return {present: false, hidden: true, labels: 0, issues: []};
  }
  const issues = [];
  const labels = [...svg.querySelectorAll('.knowledge-node-label')].map((el) => ({
    text: (el.textContent || '').trim(),
    box: el.getBBox(),
  }));
  const circles = [...svg.querySelectorAll('.knowledge-node > circle:not(.knowledge-halo)')]
    .map((c) => ({
      x: Number(c.getAttribute('cx')),
      y: Number(c.getAttribute('cy')),
      r: Number(c.getAttribute('r')),
    }));
  const center = svg.querySelector('.knowledge-center');
  if (center) {
    circles.push({
      x: Number(center.getAttribute('cx')),
      y: Number(center.getAttribute('cy')),
      r: Number(center.getAttribute('r')) + 0.4,
    });
  }
  const vb = svg.viewBox && svg.viewBox.baseVal && svg.viewBox.baseVal.width
    ? svg.viewBox.baseVal
    : {x: 0, y: 0, width: 380, height: 336};
  const pad = 0.35;
  labels.forEach(({text, box}, i) => {
    if (box.x < vb.x + pad || box.y < vb.y + pad
        || box.x + box.width > vb.x + vb.width - pad
        || box.y + box.height > vb.y + vb.height - pad) {
      issues.push(`label outside map bounds: "${text}"`);
    }
    labels.slice(i + 1).forEach(({text: other, box: ob}) => {
      const ix = Math.min(box.x + box.width, ob.x + ob.width) - Math.max(box.x, ob.x);
      const iy = Math.min(box.y + box.height, ob.y + ob.height) - Math.max(box.y, ob.y);
      if (ix > -0.4 && iy > -0.4) issues.push(`labels overlap: "${text}" / "${other}"`);
    });
    circles.forEach((c) => {
      const nx = Math.max(box.x, Math.min(c.x, box.x + box.width));
      const ny = Math.max(box.y, Math.min(c.y, box.y + box.height));
      const dist = Math.hypot(c.x - nx, c.y - ny);
      if (dist < c.r + 0.4) issues.push(`label overlaps node/center: "${text}"`);
    });
  });
  return {present: true, labels: labels.length, labelTexts: labels.map((l) => l.text), issues};
}"""

LAYOUT_AUDIT_JS = r"""() => {
  const issues = [];
  const vw = window.innerWidth;
  if (document.documentElement.scrollWidth > vw + 1) {
    issues.push(`horizontal overflow: ${document.documentElement.scrollWidth}px > ${vw}px`);
  }
  const meta = document.querySelector('meta[name="color-scheme"]');
  if (!meta || meta.getAttribute('content')?.trim().toLowerCase() !== 'light only') {
    issues.push('missing light-only color-scheme meta');
  }
  for (const el of document.querySelectorAll('button, a.btn, input, select, textarea')) {
    if (el.closest('[hidden]') || el.hidden) continue;
    // Descendants of closed <details> retain layout boxes in Chromium even
    // though they are not rendered or actionable. Only audit them when open.
    if (el.closest('details:not([open])') && !el.closest('summary')) continue;
    const style = getComputedStyle(el);
    if (style.display === 'none' || style.visibility === 'hidden') continue;
    const r = el.getBoundingClientRect();
    if (r.width <= 0 || r.height <= 0) continue;
    const label = el.id || el.getAttribute('data-view') || el.tagName.toLowerCase();
    if (r.left < -1 || r.right > vw + 1) {
      issues.push(`control outside viewport: ${label}`);
    }
  }
  return issues;
}"""


def knowledge_map_audit(page):
    """Return the knowledge-map geometry audit for the current page."""
    return page.evaluate(KNOWLEDGE_MAP_AUDIT_JS)


def collect_issues(page, require_knowledge_map=False):
    """Collect layout/component issues for the current page as strings."""
    issues = list(page.evaluate(LAYOUT_AUDIT_JS))
    map_audit = knowledge_map_audit(page)
    if require_knowledge_map and not map_audit.get("present"):
        issues.append("knowledge map is not rendered")
    issues.extend(map_audit.get("issues") or [])
    return issues


def parse_viewport(value):
    width, height = value.lower().split("x", 1)
    return int(width), int(height)


def run_audit(url, passphrase, viewports, screenshots_dir=None):
    from playwright.sync_api import sync_playwright

    browser_path = shutil.which("google-chrome") or shutil.which("chromium")
    results = []
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(executable_path=browser_path)
        try:
            for width, height in viewports:
                context = browser.new_context(
                    viewport={"width": width, "height": height},
                    is_mobile=width <= 390,
                )
                page = context.new_page()
                errors = []
                page.on("pageerror", lambda error, sink=errors: sink.append(str(error)))
                page.goto(url, wait_until="domcontentloaded")
                overlay = page.locator("#login-overlay")
                if overlay.count() and page.locator("#passphrase-input").is_visible():
                    page.fill("#passphrase-input", passphrase)
                    page.click("#login-form button[type=submit]")
                page.wait_for_selector("#btn-practice-continue:not([disabled])", timeout=30000)
                page.wait_for_timeout(500)
                issues = list(page.evaluate(LAYOUT_AUDIT_JS))
                if screenshots_dir:
                    Path(screenshots_dir).mkdir(parents=True, exist_ok=True)
                    page.screenshot(
                        path=str(Path(screenshots_dir) / f"home_{width}x{height}.png"),
                        full_page=True,
                    )
                page.click("#ph-plan summary")
                issues.extend(collect_issues(page, require_knowledge_map=True))
                issues.extend(f"page error: {error}" for error in errors)
                map_audit = knowledge_map_audit(page)
                results.append({
                    "viewport": f"{width}x{height}",
                    "labels": map_audit.get("labelTexts", []),
                    "issues": issues,
                })
                context.close()
        finally:
            browser.close()
    return results


def main(argv=None):
    parser = argparse.ArgumentParser(description="Audit local UI layout geometry.")
    parser.add_argument("--url", default="http://127.0.0.1:8787/player")
    parser.add_argument("--passphrase-env", default="LANGUAGES_TEST_PASSPHRASE")
    parser.add_argument(
        "--viewports",
        default="1440x900,1280x800,768x1024,390x844,320x640",
        help="Comma-separated WIDTHxHEIGHT list.",
    )
    parser.add_argument("--screenshots-dir", default="")
    args = parser.parse_args(argv)
    passphrase = os.environ.get(args.passphrase_env, "")
    if not passphrase:
        parser.error(f"set {args.passphrase_env} to the local test passphrase")
    viewports = [parse_viewport(item) for item in args.viewports.split(",") if item.strip()]
    results = run_audit(args.url, passphrase, viewports, args.screenshots_dir or None)
    print(json.dumps(results, ensure_ascii=False, indent=2))
    if any(item["issues"] for item in results):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
