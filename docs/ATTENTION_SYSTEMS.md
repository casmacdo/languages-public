# Attention Systems & Learning-Loop Experiments

North star: maximize durable unaided recall and transfer per minute of learner
attention. Attention mechanics are worth adopting only when they serve that
goal. Engagement (opens, time on platform, streak length) is a leading indicator,
never the outcome; delayed recall, transfer, and retention per minute are the
judges.

## Research synthesis (what to keep, prune, or test)

| Mechanism | Evidence | Decision for this platform |
| --- | --- | --- |
| Variable reward / intermittent reinforcement | High response persistence in conditioning studies; no durable-learning evidence | **Prune** slot-machine reward loops. Interleave *content* and retrieval, not random reward drops. |
| Streaks / loss aversion | Large student RCT: streak highlighting raised use and math scores, but not clearly above other arms | **Keep with slack**: count retrieval days, no guilt or loss threats; display current + 7-day days, repair/grace allowed. |
| Progress / endowed progress / Zeigarnik | Endowed progress improves persistence; memory advantage of unfinished tasks is unreliable | **Keep truthful mastery progress** and resume state; no fake XP or obligation loops. |
| Personalization / ranking | Personalized retrieval improved delayed exam performance in classroom RCT (+10–16% over comparison) | **Keep** path ranking by interests/lexemes/feeds and due-memory priority; measure retention/min. |
| Choice/friction reduction | Choice-overload average effect is near zero; effort during retrieval is desirable | **Keep one next action**; reduce navigation/state friction without removing retrieval effort. |
| Curiosity / information gaps | Gaps drive curiosity; curiosity enhances encoding; prequestions help even when guesses fail | **Test** a small prequestion/retrieval opener that is always resolved in-session. |
| Timely triggers | Batching/notifications affect attention; personalized reminders raise use | **Test** one learner-chosen daily reminder; cap at one/day, no drip spam. |
| Social comparison | Relative-rank feedback can reduce short-term outcomes | **Prune** leaderboards/social proof; compare only to the learner's past self. |
| Infinite feeds | Associated with regretful longer sessions and external stopping | **Keep hard stops** and bounded sessions; never infinite-scroll the queue. |
| Micro-commitments / if-then plans | If-then planning improves goal attainment across many tests (d≈0.65) | **Keep optional** "after X, I do one recall set" cue; no escalating commitments. |

Key research anchors: Ferster & Skinner (1957) https://doi.org/10.1037/10627-000;
Fitz et al. (2019) https://doi.org/10.1016/j.chb.2019.07.016; Aulagnon et al.
(2025) https://www.nber.org/papers/w34173 and
https://publications.iadb.org/en/streaking-success-effects-highlighting-streaks-student-effort-and-achievement;
Hillegass et al. (2025) https://ssrn.com/abstract=5934555; Nunes & Drèze (2006)
https://doi.org/10.1086/500480; Ghibellini & Meier (2025)
https://www.nature.com/articles/s41599-025-05000-w; Lindsey et al. (2014)
https://pubmed.ncbi.nlm.nih.gov/24444515/; Scheibehenne et al. (2010)
https://doi.org/10.1086/651235; Soderstrom & Bjork (2015)
https://doi.org/10.1177/1745691615569000; Loewenstein (1994)
https://doi.org/10.1037/0033-2909.116.1.75; Kang et al. (2009)
https://pubmed.ncbi.nlm.nih.gov/19619181/; Richland et al. (2009)
https://pubmed.ncbi.nlm.nih.gov/19751074/; Azmat et al. (2019)
https://doi.org/10.1287/mnsc.2018.3131; Rixen et al. (2023)
https://doi.org/10.1145/3604275; Gollwitzer & Sheeran (2006)
https://doi.org/10.1016/S0065-2601(06)38002-1; Mathur et al. (2019) dark
patterns https://doi.org/10.1145/3359183.

## Pruning rule (recursive)

Keep a mechanism only while it passes all gates: (1) it makes the next learning
interaction more likely or better; (2) it does not duplicate a surface/planner;
(3) it is available at the right moment or behind disclosure; (4) it improves
delayed recall/transfer per minute or adherence to retrieval; (5) it is truthful,
soft, capped, and easy to exit. Re-run the rule after every change. When
engagement rises but retention/efficiency falls, remove the tactic.

## Experiment backlog

| # | Experiment | Learning metric | Stop / guardrail | Cost | Status |
| --- | --- | --- | --- | --- | --- |
| 1 | **Daily retrieval opener:** due/weak items first, 3–5 min, immediate feedback | 7-day unaided recall of opener items; retention/min | Stop if completion rises without delayed recall/transfer gains | Low | **Implemented:** default Home action when no active set; 5 items / 3 min cap; progress + end summary; immediate recall feedback; delayed-review sets capped at 5 items |
| 2 | **Retrieval-day streak without guilt:** count days with graded retrieval; 7-day view; grace/repair | 14/30-day retrieval days + delayed recall | Stop if streak/open rate rises while recall or retention/min falls; no red loss alerts | Low | **Implemented** (`retrieval_streak` in `/api/practice/home` + Learn badge) |
| 3 | **Bounded session loop:** warm-up recall → practice/content → short recap → explicit end | Delayed recall + speaking/reading transfer per minute; next-day return | Stop if session length rises with no retention/min or transfer gains | Medium-low | **Implemented (v1):** bounded recall warm-up → focused set → spoken/sentence recap cue → explicit **Finish session**; continuation moves behind Other options; reading/clip handoffs trigger immediate recall |
| 4 | **Next-best-content ranking:** rank queue by urgency/gain + interest; keep exploration floor | Delayed recall/min and transfer vs fixed order | Stop if clicks rise without recall/min; identity-preserving experiments | Medium | Existing path ranking; refine after content usage |
| 5 | **Knowledge-map progress:** real mastery/status map, not XP | Calibration (predicted vs probe), delayed retention, speaking probe | Stop if self-rated mastery rises without probe/calibration gains | Medium | **Implemented & expanded:** large two-column inspection map inside Home → **Map & progress**, recommended/current labels, status counts, “Next up” reset, and recurring weak-skill outlines; no XP |
| 6 | **Learner-chosen if-then cue:** one daily reminder/implementation intention | Retrieval sessions/week and retention/min | Cap one/day; stop if ignores/opt-outs rise or opens rise without completed retrieval | Low-medium | Planned (PWA notification only if requested) |
| 8 | **Post-error scaffold + return to missed item:** micro-reps on the missed pattern, then the authentic sentence returns | First-attempt recoveries on the original item; delayed recall/min | Stop if sessions lengthen without original-item recovery or transfer | Low | **Implemented:** deterministic feature-targeted micro-reps then requeued missed sentence; standalone long-sentence feedback used actual differences and chunked parts |
| 9 | **Truthful practice targets & advancement rule:** next-dose guidance, 4-of-7 retrieval-day consistency target with slack, visible 80% unaided + 2 independent-sentence advancement rule and last result | Retrieval days/week, delayed recall, advancement without inflated self-rating, time-to-next-action | Stop if targets increase guilt/opens without retrieval or delayed recall/min gains; no predicted mastery timelines or XP | Low | **Implemented:** Home targets strip (Today / Last 7 days / To advance) and per-skill map-detail advancement guidance; no red loss alerts or synthetic progression forecasts |
| 7 | **Curiosity prequestion before reading/listening** | Immediate comprehension and delayed recall vs no-prequestion | No clickbait; always resolve in-session; stop if time-to-answer rises without retention | Low | Planned |
| 10 | **Practice lab toggles (feedback-derived):** self-check word diff, automatic part-by-part repair, prompt hide while typing, extra spelling recall loop, rule scaffold on miss, speak-aloud gate before retry | First-check and delayed recall/time by flag; delayed writing evidence where relevant | Self-selected local trial only until server-balanced; stop if exits/time rise without durable recall gain | Low-medium | **Implemented (opt-in/off by default):** plan in `docs/PLAN_CONTENT_STUDIO_AND_PRACTICE_LAB.md` |

## Vector databases and retrieval systems

A dedicated vector DB is **not the current bottleneck**. The corpus is small and
structured (~80 practice skills, 3,183 curriculum objectives, 106 readings, 18
reviewed path clips, 1,365 exercises, 124 content annotations). Deterministic
graph links, lexeme annotations, D1 queries, and Worker-side ranking already
provide semantic alignment at near-zero latency/cost with no index drift or
embedding service dependency. Revisit embeddings/FTS only when a measured
retrieval failure appears (e.g. >10k content chunks, cross-source paraphrase
search, or accuracy drop in path/recall selection). If needed, prefer a small
cacheable embedding index or D1 FTS over a separate vector service; measure
latency, cost, and retrieval precision per minute.

## Attention budget invariants

- One primary action per screen; secondary surfaces collapsed or clearly
  subordinate.
- No duplicate planner, recall queue, saved-phrases editor, or course library.
- Truthful status/progress only; no fake urgency, random rewards, or shaming.
- Keep hard session/subtask boundaries; avoid infinite scroll.
- Re-observe after every intervention: wins are judged by delayed recall,
  transfer, and retention per minute, with engagement as a diagnostic.
