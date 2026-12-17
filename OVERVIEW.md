# Architecture & Public Notes

## System shape

```
web/index.html (zero-build Shadowing PWA)
        │  HTTP /api/* + static assets
        ▼
crates/worker (Cloudflare Worker: OAuth/MCP/ingest/API/player)
        │  calls shared Rust core + D1 + R2 + Workers AI
        ▼
crates/core (tutor_core: DTOs, FSRS-6, planner, grader, practice engine, graph)
        ▲
crates/cli + ml/analyze.py (local RSS/ingest/alignment/plan tooling)
```

Primary module map:

| Path | Role |
| --- | --- |
| `crates/core/src/practice/` | Practice-pack schema, grader, diff/repair clues, practice-set engine, focus remediation, recall ordering, attention streak, podcast drills, comprehension scheduling |
| `crates/core/src/planner.rs` | Daily chunk planning and oral schedule transitions |
| `crates/core/src/fsrs.rs` | Pure-Rust FSRS-6 inference and deterministic behavioral flag mapping |
| `crates/core/src/curriculum_graph.rs` | Objective graph evaluation, priority scoring, mastery states, compact band exports |
| `crates/core/src/provenance.rs` | Hard human-provenance gate and structured content-gap emission |
| `crates/worker/src/practice.rs` | Practice APIs, auth checks, AI self-check/chat, glossary |
| `crates/worker/src/learning_path.rs` | Unified path/recall queue and content-recall endpoints |
| `crates/worker/src/db.rs` | D1 row types and queries |
| `crates/worker/src/oauth.rs` | OAuth 2.1/PKCE/DCR and cookie-only player auth |
| `crates/worker/src/player.rs` | Media player, comprehension, gaps review, feedback |
| `migrations/` | D1 schema history |
| `web/index.html` | Single-file learner UI |
| `ml/analyze.py` | Stateless audio analysis sidecar |

## Data boundary

**Included in the public repository**

- Rust/Python/JS application source.
- SQL migrations.
- Original demo practice pack and demo graph fixture.
- Focused demo smoke test and CI workflow.

**Intentionally private (not in this repo or its history)**

- Full commercial/third-party-derived practice corpus (text, answer keys,
  translations, diagnostics).
- Practice audio clips and TTS output.
- Full curriculum inventory graph and generated static graph data.
- Private course material, imported textbooks, workbook pages, and learner
  databases.
- Corpus-specific ingestion scripts, private experiment ledgers, and full
  regression suites that depend on the above.

## Loading private content in a deployment

The public source already includes the Worker ingestion routes and D1 private
pack tables used by a private deployment. A full deployment keeps its corpus in
private D1/R2 or ignored local storage and can merge private practice packs at
runtime; the public demo fixture is only the default compile-time seed.

For a private fork:

1. Keep your licensed pack in a private path or private D1/R2.
2. Replace or extend the compile-time demo fixture using the same JSON schema.
3. Regenerate or replace the static graph data with objectives you are allowed
   to use.
4. Keep audio files in a private/ignored or private R2 location, or add licensed
   audio under `web/audio/practice/` with attribution.
5. Run your own corpus-specific verification suite.

## Updating this public repository

This repository is generated from a private working repository by an allowlisted
export. The exporter copies application source and public template files,
strips private test modules, replaces corpus files with demo fixtures, and runs
forbidden-path checks before publishing. Private content changes never enter
the public history.

## Design principles

- One primary next action on Home; no tab hunting.
- Warm forest light-only palette, accessible contrast, responsive layout.
- Shared core owns grading, FSRS, planner, provenance, and curriculum logic;
  the Worker stays an I/O shell.
- Deterministic fallbacks where an AI helper is unavailable.
- Provenance and content gaps are explicit; the app never invents official
  answer keys.
