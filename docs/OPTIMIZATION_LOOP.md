# Optimization Loop & Development System

**North star:** maximize durable, unaided recall and transfer **per minute of
learner time** (efficiency), learning velocity, and long-term retention. Improve
the learning system and the development process iteratively, with evidence,
measurements, and stop rules. **System optimization is the first priority:**
improving the adaptive loop, feedback/evidence quality, verification speed, and
development process outranks collecting content or license bureaucracy; content
exists to feed system experiments. This objective is project policy; it does not
need to be restated in every request.

Process improvements are in scope whenever they increase the chance of reaching
that goal: better instrumentation, faster verification, content-ingestion
tooling, clearer review prompts, lower-friction UX, and removal of architectural
duplication. Personal-use content may come from any accessible source when kept
in private R2/D1 or ignored `data/private/` / `data/par-ici-private/`; open
licenses/attribution apply to tracked public repo assets and distributed output.

## Where this lives

- This document: north star, loop, metrics, decision gates, guardrails.
- `.agents/skills/learning-loop/SKILL.md`: learning-system optimization loop
  (evidence, delayed recall, intervention frames).
- `.agents/skills/integration-loop/SKILL.md`: integration, unification, and
  attention-budget loop (recursive pruning to the optimal next interaction).
- `.agents/skills/ui-loop/SKILL.md`: learner UI/friction/accessibility loop
  (Playwright desktop/mobile, light-mode, state integrity).
- `docs/ATTENTION_SYSTEMS.md`: attention/retention evidence review, pruning
  heuristic, experiment backlog, and vector-DB decision.
- `docs/CONTENT_STRATEGY.md`: content inventory/gaps and purchase guidance.
- `docs/PUBLIC_REPO_READINESS.md`: license/provenance checklist before opening
  the repo publicly.
- `.agents/skills/content-loop/SKILL.md`: content/audio/lexeme/provenance loop
  (coverage, gap triage, path content, private-media hygiene).
- `.agents/skills/system-loop/SKILL.md`: architecture/Worker/payload/query/
  verification-speed loop.
- `.agents/skills/platform-critic/SKILL.md`: deeper two-agent fresh-context
  read-only audit (Live UX/State + French/SOFAD Textbook & Audio) after major
  changes or periodically.
- `.agents/skills/quebec-provenance-guard/SKILL.md`: provenance, private content
  and attribution rules used by content passes.
- The scheduled OpenChamber task **Weekly Québec French optimization review**
  (Sundays 10:00 America/Toronto, read-only): aggregate signals only, returns
  one evidence-based optimization brief or one evidence-collection step.
- `scripts/learning_review.py --signals-only`: aggregate learner signals.
- `scripts/verify.sh`: repeatable verification gates (`--ui` adds Playwright,
  `--all` adds PDF/content suites).

## Domain passes

Run one domain pass at a time; each pass produces one measurable intervention
or one evidence-collection step, not a broad rewrite.

| Domain | Skill | Read-only evidence | Verification | Typical output |
| --- | --- | --- | --- | --- |
| Learning system | `learning-loop` | `learning_review.py --signals-only`, feedback/gap queues | `scripts/verify.sh` | skill/grading/scheduling bottleneck |
| UI | `ui-loop` | Playwright desktop/mobile flow trace, console/network, timing | `scripts/verify.sh --ui` or `--all` | friction + flow intervention |
| Integration & attention | `integration-loop` | ownership map, competing actions, surface duplication, time-to-next-action | `scripts/verify.sh --all` | single next action, pruning, truthful attention loop |
| Content | `content-loop` | coverage/audio/lexeme/path queries + content scripts | `scripts/verify.sh --all` | gap/content/audio intervention |
| System | `system-loop` | local Wrangler response size/timing/query count, verify duration | `scripts/verify.sh` + wasm/clippy | payload/query/process bottleneck |
| Deep audit | `platform-critic` | two read-only critics (UX + French/audio) | focused regressions after fixes | ranked findings + top refinements |

New domain passes should reuse `scripts/verify.sh`, keep shared logic in
`crates/core`, preserve private content boundaries and never create a second
scheduler/planner or verification harness.

## Iteration loop

1. **Observe.** Run `python3 scripts/learning_review.py --signals-only` locally
   or with `--remote --signals-only` for authorized live reviews. Never put raw
   answers, comments, audio paths, private feedback text, or credentials in
   tracked files, CI, or external prompts.
2. **Triage faults first.** Check open feedback, audio/transcript mismatches,
   grading/source errors, stale active sets, and profile-band alignment before
   attributing misses to the learner. Reproduce suspected defects with a
   synthetic fixture.
3. **Read the evidence by denominator.** Compare first-try unaided accuracy and
   delayed recall at 1–3, 3–7, and 7+ days by skill, task type, `feature_tag`,
   and `expected_bucket` (for example dictation vs one-word listen-gap). Report
   batch denominators, distinct items, assistance state, and feedback counts.
   Do not infer causality from sparse observations.
4. **Choose one bottleneck.** Prefer the smallest change with the largest
   expected gain in durable recall per minute. If evidence is insufficient,
   choose one concrete evidence-collection step.
5. **Write the decision frame.** Before coding: baseline, target metric,
   denominator/items, expected observation window, risk, and stop/rollback rule.
6. **Implement TDD.** Add a failing regression first; keep shared logic in
   `crates/core`, keep the Worker thin (<10 ms CPU), preserve provenance and
   private-media boundaries, and keep all HTML light-mode only.
7. **Verify and ship.** Run `scripts/verify.sh` (and `--all` for UI/content
   changes), review the full diff, deploy only after green, then re-observe.
8. **Recheck and decide.** Recheck after at least five new delayed observations
   across multiple items. Keep, adjust, or roll back based on the pre-declared
   stop rule. Record the decision privately under `data/private/` (git-ignored).

## Live aggregate signals

`learning_review.py --signals-only` exposes:

- `profile`: target dialect, CEFR estimate, `active_qc_level`, daily budget,
  topic count.
- `active_set`: unfinished set skill/mode/slot position (no answers).
- `skill_states`: latest skill status and scores (no answers).
- `first_try`: first unaided attempts in the last 14 days grouped by skill,
  `task_type`, `feature_tag`, and `expected_bucket`; includes long-miss count.
- `first_try_total` and `delayed_total`: deduplicated item counts across groups.
  Historical first-try summaries through Dec 17 used only the 30 most frequent
  groups. Recompute before comparing. Group-level item counts overlap.
- `practice_timing`: first-check and first hint/example elapsed milliseconds by
  task, feature, expected length and assistance over 14 days. Only sampled
  submissions count. Hidden tabs, feedback interruptions, resumed drafts,
  requeues, remediation and checks over 180 seconds are omitted. These are
  elapsed times, not active study minutes. No timing affects grades or FSRS.
- `delayed_recall`: repeat observations after at least 24 hours grouped by
  skill, task, feature/bucket, prior assistance/correctness, and 1–3 / 3–7 / 7+
  day window.
- `recurring_misses`, `podcast_path`, `chat_recall`, and `open_feedback`
  category counts.

## Metrics and guardrails

- **Retention:** unaided delayed recall rate by window and item count; count
  distinct items, not just attempts.
- **Efficiency:** first-try unaided recall after reading/guided practice;
  avoid inflated retry/rehearsal scores.
- **Velocity/coverage:** bottleneck clearance (e.g. reviewed listening clips,
  human/Québec audio slots), time-to-next-quality activity, stale-set rate.
- **Fault rate:** open feedback by category and age; disputed items excluded
  from recommendations and metrics.
- **Guardrails:** never invent official answer keys; keep verified human
  provenance. Personal-use content (text, PDFs, H5P, non-open human recordings,
  commercial course files, credit-limited/free TTS) may be used for private
  study in private R2/D1 or ignored `data/private/` / `data/par-ici-private/`;
  do not commit non-open or commercial content to tracked public assets, and
  keep open-license attribution for distributed repo assets. Never commit
  secrets; no dark mode; no duplicate grading/scheduling logic outside
  `crates/core`.

## Decision gates

- Do not tune FSRS or broaden grading keys while delayed-recall evidence has
  fewer than 5 observations across at least 2 items in the relevant window, or
  while an unresolved audio/content/grading fault could explain the misses.
- Any learner-facing change names one intervention, one expected metric, a
  denominator, and a stop/rollback rule.
- Prefer another verified example or better cue over generating answer keys;
  emit `ContentGap` / `parse_review_queue` for missing official material.
- A read-only review never edits files, deploys, mutates D1/R2, or resolves
  feedback; implementation needs its own verification.

## Ranked stream experiment (updated 2026-12-19)

Home offers a single next action. Keep the map, navigation and aggregate
progress available on request. The short opener takes the first eligible
entry in core order: either one capped practice set, or up to five single
recalls. Chat follow-ups join practice. The map supports inspection and
return to the recommendation. Home, handoffs and the end of a set use one
selector, with a specific missed-pattern repair taking precedence on the summary.

Priority: a local spelling revisit when it cannot interrupt a draft or repair;
resume; due recall; due or segmentation listening; a speaking prompt about a
reviewed passage or clip; an unread linked passage; a directly linked source
task (one per sequence per 24 h); ordinary listening; practice. A weak previous
set moves focused practice ahead of new material. These are hypotheses. Inspect
the offered → started → completed funnel per choice alongside unaided delayed
recalls per active practice minute, transfer and missing follow-up. Revisit
priorities if a modality crowds out due work or abandonment rises. The
[retry pilot](LEARNING_INTELLIGENCE.md#review-and-decision-rules) tests one
correction against immediate scaffolding without a learner preference.

Rank already-due entries by elapsed overdue time, plus up to 9 hours for
prior lapses (3 per lapse), 4 hours for the current skill and up to 8 hours
for overdue time relative to memory stability (one stability interval earns
the full bonus). Missing memory earns no memory bonus. These are bounded
trial weights, not retention estimates. No changes to FSRS dates or grading.

Baseline: 25/56 delayed unaided on 46 items. After at least five more
observations across multiple items, inspect delayed recall by task and
delay, content recall participation and overdue backlog. Treat this as an
early check, not evidence of a causal effect. Revisit ranking if one format
crowds out the others or backlog grows while delayed recall stagnates.
First-check latency measures response time, not total active minutes.

## Development loop token cost (2026-12-19)

Measured with `o200k_base` against the final gate: the old
`scripts/verify.sh --all` stdout was 5,760 tokens (323 lines, 22,528 bytes),
and a full simulation stdout was 10,001 tokens (1,216 lines, 41,033 bytes).
The new `scripts/verify.sh --compact --all --sim` — all 16 gates including
all 13 simulation scenarios — emitted 699 tokens (45 lines, 2,138 bytes), a
**95.6% reduction** against the 15,789-token old workflow. Compact mode prints
one line per gate plus test counts/warnings, writes full per-command logs to a
private temporary directory, and on failure prints the log path and last 40
lines while preserving the exit status. `scripts/simulate_learners.py
--summary` prints counts and failed check names while `--json-out` keeps the
full report; `scripts/test_practice_ui.py --flow ...` runs selected
desktop/mobile flows during iteration. No default gate, failure diagnostic or
test assertion was removed.

## Baseline snapshot & loop-health brief

- Public practice: 80 skills / 1,365 exercises across A2–B2 (plus 10 private SOFAD CXN-2 packs, 313 exercises); curriculum graph 3,183 objectives.
- Latest tracked aggregate baseline (2026-12-19): 25/56 delayed unaided recall across 46 distinct items (concentrated in 1–3 day spacing; 3–7 and 7+ day human evidence remains sparse).
- Pre-deploy verification uses `scripts/verify.sh --compact --all --sim` (all Rust/Python/Playwright/layout-geometry/simulated-learner gates; 95.6% token reduction vs verbose logs) plus targeted flags (`--rust`, `--py`, `--ui-only --flow <name>`) during iteration.
- Update this snapshot after each weekly review via `learning_review.py --signals-only` / `--intelligence`; keep raw learner text and detailed intervention history in git-ignored `data/private/`.

## Loop-health retrospective (meta-loop)

Do not add a recursive agent loop for its own sake. Optimize the learning system
loop itself with a lightweight retrospective after every **5 shipped
interventions** or **monthly**, folded into the `learning-loop` review. Keep the
ledger private (`data/private/optimization-ledger.jsonl` or equivalent).

Record per intervention:

- domain + one bottleneck; baseline/expected metric, denominator/items, window;
- implementation/verify time, files touched, verification gate used;
- outcome at recheck: improved / unchanged / reverted + stop/rollback decision;
- whether the intervention produced new delayed-recall observations.

Retrospective questions:

1. **Evidence density:** are we getting delayed observations in 1–3, 3–7 and 7+
   day windows, or mostly rehearsal noise? What one evidence-collection step
   closes the gap (without adding friction)?
2. **Decision latency:** how long from signal/feedback to a verified change?
   Which recurring manual step (review prompt, query, script, test fixture) can
   be shortened or automated once?
3. **Hit rate / rework:** how many interventions changed their target metric,
   and how many were reverted or had to be redone? Prefer one smaller next
   change when hit rate is low.
4. **Loop cost:** verification time, missing/flaky gates, duplicated planners
   or duplicated tests. Optimize the verification/development pass if it is
   slowing useful iteration.
5. **Feedback/guardrails:** unresolved faults, stale baseline snapshot, stale
   skills/docs or drift from light-mode/private-media/core invariants.

Output exactly one **loop-improvement** brief: friction evidence, smallest
process change, expected effect (e.g. verify seconds, observations/week,
rework rate), stop rule, and what not to automate yet. Process changes still
need their own verification.
