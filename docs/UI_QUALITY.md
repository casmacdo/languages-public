# UI component quality gate

Build components so geometry and state are verified on the first pass, not after
a screenshot review. The app is a zero-build static light-mode UI (`web/index.html`,
`web/styles.css`, `web/app/*.js`) with Playwright regressions (`scripts/ui_tests/`);
reuse that stack rather than adding a bundler or framework.

## Before shipping any component or chart

1. **Pick a realistic worst-case fixture.** For a dense visualization, use the
   production scale (for the knowledge map: 100 skills, long labels, current and
   recommended nodes near each other, weak nodes). Do not test only a 2-node
   mock.
2. **Define what must never overlap.** For the map, labels cannot intersect
   other labels, node circles, the center badge, or the SVG bounds. For other
   components, check controls outside the viewport, clipped text, and
   horizontal overflow.
3. **Run the geometry matrix.** Desktop `1440×900`, laptop `1280×800`, tablet
   `768×1024`, mobile `390×844`, and narrow mobile `320×640`.
4. **Keep component logic in zero-build `web/app/*.js`.** When labels can collide,
   compute placement with the actual rendered text width and collision scoring
   before inserting markup; do not rely on a viewport width guess or a
   `display: none` fallback.
5. **Add the regression first.** `scripts/test_practice_ui.py` includes
   `map_layout_ui`, which asserts collision-free SVG labels, visible markers,
   no horizontal overflow, and no page errors at every viewport above.
6. **Re-observe in a real local browser.** Use `scripts/ui_quality.py` against
   disposable local Wrangler state with a fresh test passphrase, and inspect the
   screenshots it writes. Never use production learner data.

## Automated checks

`scripts/ui_quality.py` is importable from Playwright tests and runnable as a
small local audit. It checks:

- horizontal overflow (`scrollWidth > innerWidth`);
- controls or inputs outside the viewport;
- light-only `<meta name="color-scheme">`;
- knowledge-map label collisions against other labels, node circles, the
  center badge, and SVG bounds;
- hidden map sections are skipped instead of producing false positives when a
  view is not active.

Run the offline component matrix and the reusable audit:

```bash
uv run --with playwright python3 scripts/test_practice_ui.py
scripts/verify.sh --ui
# focused iteration (all normal viewport sizes for those flows)
uv run --with playwright python3 scripts/test_practice_ui.py --flow stream passage
```

`--flow` runs only the selected flows (`boot`, `exercise`, `stream`, `passage`,
`map`); the default remains the full desktop/mobile and five-viewport matrix
required before shipping. `scripts/verify.sh --compact --all` summarises each
gate while keeping full logs for failures.

Against a disposable local server (see `.agents/skills/platform-critic/SKILL.md`
for the isolated `wrangler dev --persist-to /tmp/...` setup):

```bash
# Use a test-only passphrase passed to the disposable local Worker, not production secrets.
LANGUAGES_TEST_PASSPHRASE="local-test-pass" \
  uv run --with playwright python3 scripts/ui_quality.py \
  --url http://127.0.0.1:8787/player \
  --screenshots-dir /tmp/opencode/ui-audit
```

Do not commit screenshots, local passphrases, or private UI content.

## Knowledge-map label rules

- Only the recommended/current node labels are shown; recommended is placed
  first, current is placed only if it fits without overlap.
- Candidate boxes are scored against every node, the center circle, other
  placed labels, and the map bounds. Close placements win when collision-free;
  otherwise the label moves farther out with a subtle leader line.
- Long labels wrap to two lines if needed; labels use an SVG paint-order halo
  and `pointer-events: none` so they stay readable and never block node taps.
- Weak nodes stay marked by dashed red rings and legend counts; they are not
  labeled automatically.

## Checklist for future components

- [ ] Worst-case data fixture, not just the happy path
- [ ] Geometry checked at all five viewport widths
- [ ] No horizontal overflow or clipped controls
- [ ] Labels/controls use real text width and collision avoidance
- [ ] Light-mode-only metadata intact
- [ ] Keyboard/focus and touch target behavior preserved
- [ ] No JS errors, failed requests, or console errors after the expected
      unauthenticated boot probe
- [ ] Screenshot reviewed locally and kept out of Git
