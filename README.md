# Languages — Public Repository

A public snapshot of a single-learner adaptive French (`fr-QC`) learning
system built for the Cloudflare Free Tier.

> **This is a generated public snapshot.** The full private working repo keeps
> the complete licensed practice corpus, audio, curriculum graph, learner data
> and corpus-specific regression suite. This repository exposes the software
> architecture and a small original demo fixture so you can inspect and run the
> structure without redistributing private or third-party course content.

## What is here

- **Shared Rust core** — DTOs, FSRS-6 inference and deterministic flag-to-grade
  mapping, planner, grading/diff/repair logic, practice-set engine, recall queue,
  provenance checks, and curriculum-graph evaluation.
- **Thin Cloudflare Worker** — OAuth 2.1 + PKCE + DCR, Remote MCP, ingest API,
  D1 persistence, R2 audio streaming, and static `/player` serving.
- **Zero-build Shadowing PWA UI** — single-file `web/index.html` with warm
  forest palette, home-first navigation, knowledge map, practice runner,
  listening/reading surfaces, and review queues.
- **Local ML sidecar** — `ml/analyze.py` PEP 723 script for WhisperX alignment
  and spaCy analysis.
- **Schema and migrations** — D1 SQL migrations and demo fixtures showing the
  practice-pack and curriculum-graph formats.
- **Focused public tests** — `crates/core/tests/demo_smoke.rs` and
  `scripts/test_public_demo.py` validate the architecture against the demo
  fixture; full corpus tests stay private.

See [OVERVIEW.md](OVERVIEW.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
for architecture, data-boundary, and extension notes.

## Demo fixture

The public demo uses small original content authored for this repository:

- `crates/core/data/practice_pack.json` — two A2/QC3 skills, eight exercises,
  and localized instruction fields using the full practice schema.
- `crates/core/data/curriculum_graph.json` and
  `crates/core/src/curriculum_graph_data.rs` — three demo objectives showing
  competency and lexical links, provenance, prerequisites, and priority inputs.
- No audio files are included; the demo works with typed practice. Add your own
  licensed audio to `web/audio/practice/` and reference it from an exercise
  `audio` field to enable listening practice.

## Quick local start

```bash
cp .dev.vars.example .dev.vars
# Set strong values in .dev.vars for local use only.
wrangler d1 migrations apply languages-db --local
wrangler dev --local --port 8787
```

Open `http://127.0.0.1:8787/player` and unlock with your local
`USER_PASSPHRASE`.

## Verification

```bash
scripts/verify.sh
```

Or run the same steps as CI:

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p core --test demo_smoke
cargo check -p core --target wasm32-unknown-unknown
cargo check -p french-worker --target wasm32-unknown-unknown
python3 scripts/test_public_demo.py
python3 ml/test_acoustic.py
```

## Data boundary & licenses

- Code and the original demo fixtures are **MIT** licensed (see `LICENSE`).
- No commercial textbook content, course audio, private learner data, or
  restricted curriculum-inventory labels are included.
- The legacy field names `par_ici_*` / `francium_ref` in the practice-pack schema
  are compatibility names; the demo values are original fixture data.
- See [CONTENT_LICENSE.md](CONTENT_LICENSE.md) and [OVERVIEW.md](OVERVIEW.md).

## Bring your own content

A private deployment can load additional licensed packs without changing the
public source tree:

1. Replace the demo fixture with a pack matching the existing schema (or keep it
   private and use the Worker's private-practice ingestion path).
2. Generate your own curriculum graph from sources you may use and replace the
   demo graph/data file.
3. Add licensed audio under `web/audio/practice/` or stream from private R2.

The full private implementation also keeps its corpus-specific tests, ingestion
scripts, audio tooling, and optimization ledgers out of this repository.
