---
name: ui-loop
description: Optimize learner-visible UI friction, responsiveness, accessibility, state integrity and interaction speed in this Québec French platform; use for UI reviews, flow simplifications and frontend performance passes.
---

# UI Optimization Loop

North star: maximize durable learning per minute. UI work is worth doing when
it removes friction between the learner and the next retrieval opportunity
(`docs/OPTIMIZATION_LOOP.md`). Keep the zero-build static app (`web/index.html`,
`web/styles.css`, `web/app/*.js`) and light-mode policy; do not redesign for
aesthetics alone.

## Scope

- `web/index.html`, `web/styles.css`, `web/app/*.js`, `scripts/test_practice_ui.py`, `scripts/ui_tests/`
- API shapes consumed by the UI when they cause rendering/state friction
- `docs/STYLE_GUIDE.md` and `AGENTS.md` UI invariants

## Pass procedure

1. **Baseline.** Run `uv run --with playwright python3 scripts/test_practice_ui.py`
   or `scripts/verify.sh --ui`. For a live-flow audit, follow the disposable local
   Wrangler setup in `.agents/skills/platform-critic/SKILL.md` (desktop `1280x800`
   and mobile `390x844`). Never use production learner data for reviews.
2. **Observe one flow.** Trace the learner's next action from load: Learn →
   Learning path → practice/recall/listening/reader. Note exact steps, clicks,
   keyboard traps, stale state after reload, console/network errors, audio
   playback races and horizontal overflow. Useful checks:
   - next action is obvious and one click/keypress away;
   - `Enter`/`Escape`/accent bar/choice keys do not conflict;
   - loading a large home/path payload does not block interaction;
   - persisted progress (`reviewed`, workbook viewed, speaking context) survives reload;
   - all HTML surfaces keep `<meta name="color-scheme" content="light only" />`
     and `:root { color-scheme: light; }`;
   - no duplicate controls for the same action (e.g. old Next Chunk vs unified path).
3. **Choose one bottleneck.** State the flow, friction evidence, expected metric
   (clicks/time-to-next-action/error rate/layout failures), denominator/items,
   and a stop/rollback rule. If evidence is mostly taste, stop and ask.
4. **Implement TDD.** Add or extend a Playwright regression first; watch it fail;
   make the narrowest change in `web/index.html` (or Worker response only if
   needed); keep all existing flows green. Update mocks in
   `scripts/test_practice_ui.py` when API shape changes.
5. **Verify.** Run `scripts/verify.sh --ui` for frontend-only changes and
   `scripts/verify.sh --all` when content, Worker, migrations or assets changed.
   Check desktop and mobile. Do not claim success without fresh output.
6. **Re-observe.** Compare the flow and metric; record keep/adjust/rollback.

## Guardrails

- No dark mode, dark theme toggle or `prefers-color-scheme: dark`; light-mode
  tests in `crates/worker/src/oauth.rs` must stay green.
- Keep the unified learning path as the primary navigation; do not resurrect
  duplicate Next Chunk planners.
- Do not add frameworks/build steps to `web/` unless explicitly asked.
- Keep private learner text/media out of tracked tests, prompts and fixtures.
- Preserve keyboard/audio behaviour and existing Playwright assertions unless the
  intended UX change requires updating them.

## Read-only review output

Return: **Flow + friction evidence** (exact step/selector/console error or
metric), **Smallest intervention**, **Expected metric + stop rule**, **What not
to change**, and **Verification command**.
