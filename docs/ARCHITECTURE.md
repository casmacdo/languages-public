# Architecture Notes

See [OVERVIEW.md](../OVERVIEW.md) for the complete map and data boundary.

## Core engine loop

1. Auth gate (`oauth::authenticate_player`) supplies a single learner identity.
2. Practice state lives in D1 (`practice_active_set`, `practice_memory`,
   `practice_skill_state`, `practice_attempts`, content progress/recall tables).
3. `practice::handle_practice_home` merges persisted state with the shared
   curriculum graph evaluation to produce one optimal next action, path,
   recall queue, and knowledge-map snapshot.
4. `/api/practice/check` grades deterministically, records attempts/assistance,
   updates FSRS-6 scheduling on first attempts, emits repair clues, and can
   insert feature remediation before returning to the missed sentence.
5. `/api/practice/advance` closes sets and renders the explicit session summary.
6. `/api/content/progress` + `/api/recall/content/check` schedule and grade
   passage/clip recall; `/api/podcasts/*` handle listening drills and
   comprehension self-checks.
7. `/api/curriculum/map` serves the compact projected graph by band.

## Studio boundaries

- `crates/core` is platform-independent and holds all shared DTOs and rules.
- `crates/worker` is intentionally thin: request validation, D1/R2 access, AI
  fallback calls, headers and serialization.
- `crates/cli` and `ml/analyze.py` run locally for ingestion/analysis and write
  staged records to D1/R2.
- `web/index.html` is a zero-build single-file client; the public demo omits
  private audio assets and uses the original demo fixture.
