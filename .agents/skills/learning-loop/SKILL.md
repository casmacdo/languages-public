---
name: learning-loop
description: Review real learner outcomes, diagnose friction and prioritize a measurable improvement to this Québec French platform. Use for practice optimization, chat follow-up analysis and learning progress reviews.
---

North star: maximize durable, unaided recall and transfer per minute of learner
time (efficiency), learning velocity, and retention, while iteratively improving
the learning system and development process. See `docs/OPTIMIZATION_LOOP.md`;
the goal is project policy and does not need to be repeated in every request.

Optimize for durable, unaided retrieval and transfer. A fast retry or an easier
set can inflate scores without improving learning. Process/development
improvements (instrumentation, verification speed, ingestion tooling, review
prompts, UX friction) are valid interventions when they increase the chance of
reaching the goal.

1. Start with `python3 scripts/learning_review.py --signals-only`. For authorized
   live reviews use `WRANGLER_HIDE_BANNER=true python3 scripts/learning_review.py --remote --signals-only`.
   This is read-only. For an uncertainty- and gap-aware summary use
   `python3 scripts/learning_review.py --remote --intelligence`. Treat client
   observation timings as estimates, not proof of attention or causality.
   Never put production credentials, raw answers, conversation text, media
   or reports into CI, tracked files or prompts for external tools.
2. Prioritize unresolved audio, content or grading faults before attributing
   failures to the learner. Treat repeated long answers on short tasks as a
   possible input/feedback mismatch. Reproduce with a synthetic fixture.
3. Compare first attempts with unaided recall at 1–3, 3–7 and 7+ days by skill,
   task type, feature_tag and expected_bucket. Separate dictation, composition,
   immediate retries and recognition. Check profile/active_set/skill_states band
   alignment. Use `first_try_total` and `delayed_total` for denominators and
   distinct items; never sum group-level distinct counts. For `practice_timing`,
   compare like task/feature/bucket and assistance strata, weight check means
   by `timed` and hint means by `hinted`. Missing timing is not zero. Faster
   checks alone are not evidence of learning. `chat_recall` counts active
   or retired targets, not independent experiments. Do not infer causality.
4. Choose one bottleneck. If evidence is sparse, state what observations to
   collect next. Otherwise propose one small intervention, expected metric,
   risk and a stop rule. Prefer another verified example or improved cue over
   generating keys. Follow `quebec-provenance-guard`.
5. In implementation mode, add a failing regression, make the narrow change,
   and rerun `scripts/verify.sh` (add `--all` for UI/content changes). Before
   deployment also run `scripts/verify.sh --sim`. For a changed practice loop,
   test the handoff after completion with more items still due and after reload.
   Include signed-out page errors; only the 401 home probe is expected. Review
   again after at least five new delayed observations across multiple items.
   A review alone does not authorize edits, deployment or feedback resolution.
   Protect provenance, private media, light-mode-only HTML and the shared core.
6. **Loop health (meta-loop, not a recursive agent):** after every 5 shipped
   interventions or monthly, run the retrospective in
   `docs/OPTIMIZATION_LOOP.md` → Loop-health retrospective. Check evidence
   density across 1–3 / 3–7 / 7+ day windows, decision latency, hit/rework
   rate, verification cost, stale baseline/docs and open faults. Choose one
   measured friction in the loop or development process to simplify/automate;
   do not add process or scheduled runs unless they close a measured gap.
   Update the private intervention ledger and report one loop-improvement brief.
