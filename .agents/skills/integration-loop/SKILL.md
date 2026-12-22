---
name: integration-loop
description: Review and optimize integration, unification, and attention across the Québec French platform. Use when adding or moving surfaces, features, content, or automation; when navigation/state feels fragmented; or when deciding what the learner should see or do next.
---

# Integration, Unification & Attention Loop

North star: **maximal durable learning velocity, efficiency, and retention per
minute of attention.** The platform is a meditation on attention: recursively
search for, refine, and surface the *most optimal next information/interaction*
and prune everything else. Usage is valuable only when it converts attention
into unaided recall, transfer, or reliable adherence to retrieval.

## The recursive pruning heuristic

Before keeping any screen element, surface, route, notification, content item,
or metric, pass it through this loop until no further element can be removed
without reducing learning:

1. **Next-interaction test.** Does it change what the learner does next toward a
   verified learning objective? If not, remove or defer it.
2. **Uniqueness test.** Is there already one surface, planner, queue, or action
   for this? If yes, unify into one source of truth; never duplicate state or
   render the same decision twice.
3. **Timing test.** Does it belong *now*, or behind a disclosure / just-in-time
   cue? Show only what is optimal for this moment; collapse browsing, settings,
   export, and long explanations.
4. **Attention-efficiency test.** Does it reduce time-to-next-retrieval or
   increase delayed recall per minute? Good candidates: one next action,
   retrieval openers, interleaving, curiosity prequestions, truthful progress,
   retrieval-day streaks, timely cues, knowledge maps.
5. **Retention-before-engagement test.** Prefer mechanisms with learning
   evidence; reject variable-ratio slot-machine rewards, infinite feeds,
   leaderboards/social comparison, fake progress, forced guilt, and dark
   patterns that displace retrieval or trust. Optimize usage aggressively, but
   only through tactics that still improve retention per minute.

Repeat until the surface is no larger than the optimal next interaction.

## Scope

- `web/index.html` navigation, surfaces, disclosures, state sync, visual maps
- `/api/practice/home`, `/api/curriculum/*`, payload shape and shared DTOs
- `scripts/verify.sh`, `scripts/test_practice_ui.py`, docs and loop notes
- Cross-surface ownership: Learn, Learning path, Listen & Read, More

## Surface ownership contract

- **Home:** no tab bar. One fully visible primary action, a retrieval cue,
  and one **Map & progress** disclosure containing stats, path links and the
  knowledge map. Preserve core recall order across grouping and launch.
  Verify that returning from exploration restores focus to the
  recommendation and that the active skill resumes without starting a new set.
- **Learning path:** band/track controls, band mastery progress, and course library disclosure; reachable from Home → **Map & progress** → **Reference & settings** with a single Back to Home link.
- **Listen & Read:** all listening/reading/speaking practice and saved phrases.
- **Progress & tools:** disclosure sections (Progress & speaking notes,
  Curriculum map & objectives with pagination, Content gaps & review queue), not
  tabs; never duplicate the path, knowledge map, or practice queue.

## Pass procedure

1. **Observe.** Run `scripts/verify.sh --ui`/playwright checks and a live local
   Wrangler smoke at desktop + mobile + 320px. List every visible action and
   data source on each surface; find duplicates, stale state, and competing
   primary actions.
2. **Choose one bottleneck.** State the flow, friction/attention cost, expected
   metric (time-to-next-action, clicks, delayed recall per minute, completion,
   retention-day streak), denominator, and stop/rollback rule.
3. **Write the attention budget.** Define the single primary action and what is
   removed, collapsed, or unified. Prefer deleting duplication over adding
   configuration.
4. **Implement TDD.** Add/extend Playwright and core/Worker regressions; verify
   desktop/mobile/320px, keyboard focus, light-mode-only HTML, payload size,
   and state persistence.
5. **Verify.** Run `scripts/verify.sh --all` for UI/content/Worker changes.
6. **Re-observe.** Keep only if the metric or learning hypothesis improved;
   record the decision in `docs/OPTIMIZATION_LOOP.md` and the private ledger.

## Guardrails

- Shared logic lives in `crates/core`; Worker stays thin.
- Never surface raw learner text/feedback in tracked files, prompts, or reports.
- Preserve private-media boundaries, provenance, light-mode-only, and
  single-next-action invariants.
- Usage tactics must remain opt-in/soft, capped, truthful, and easy to exit;
  remove any tactic that raises opens without improving retrieval.
