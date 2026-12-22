# Adaptive Learning Platform — Sanitized Public Infrastructure & Blueprint

A sanitized public snapshot of a single-learner adaptive learning infrastructure built on **Rust (`crates/core`) + Thin Cloudflare Worker (`< 10 ms` CPU) + Cloudflare D1/R2 + Local Immutable Provenance Registry (Python/SQLite) + Remote MCP Firewall**.

> **Start here if you are an AI agent or engineer applying these patterns to another domain:**
> Read **[`docs/ARCHITECTURE_BLUEPRINT.md`](docs/ARCHITECTURE_BLUEPRINT.md)** and **[`AGENTS.md`](AGENTS.md)** first. They distill the domain-agnostic architecture, database immutability locks, multi-context building-block transfer, single unified attention stream, two-way MCP anti-poisoning firewall, and continuous learning-efficiency loop.

> **Data boundary:** This is a generated public snapshot with a small original MIT-licensed demo fixture. The private working repository retains private learner logs, audio recordings, and licensed course materials. No commercial textbook content, copyrighted media, personal URLs, or secrets are included here.

## Core Design Patterns Included

1. **North Star (`docs/OPTIMIZATION_LOOP.md`, `docs/ATTENTION_SYSTEMS.md`):** Optimize **durable, unaided delayed recall and real-world transfer per active minute**, pruning any UX or content tactic that increases clicks without improving retention per minute.
2. **Immutable Provenance-Tracked Ingestion (`scripts/content_registry.py`, `docs/CONTENT_REGISTRY.md`):**
   - Mandatory intake metadata, SHA-256 source blobs, executable quarantine, and separated `origin` / `extraction_method` / `validity` / `assessment_role` axes.
   - Dual-extractor PDF copy checks routing disagreements to `parse_review_queue` (never AI-repaired).
   - Database-level `BEFORE UPDATE` / `BEFORE DELETE` immutability triggers in both local SQLite and edge Cloudflare D1 (`migrations/0023`–`0024`), with atomic `verified_active.release_id` pointer switches (`scripts/publish_strict_release.py`).
3. **Competency Spine, Multi-Context Building-Block Transfer & Holdout Isolation (`crates/core/src/registry_practice.rs`, `crates/core/src/curriculum_graph.rs`):**
   - Expert-first competency spine + atomic building blocks indexed across multiple verified source contexts so per-`(building_block, modality)` FSRS rotates each review into a fresh verified context.
   - Permanent `assessment_role = 'holdout'` isolation for honest external transfer calibration.
4. **Single Unified Attention Stream UX (`web/index.html`, `web/app/03_home_stream.js`):**
   - One optimal next action per screen, interleaving due verified retrieval, unseen holdout checks, and modality reps.
   - Inline zero-penalty session modality mute (e.g., skipping speaking in public), strict publisher-only toggle, searchable verified reference notes, Enter-driven error-correction rehearsal logged separately from first attempts, and automated light-mode UI geometry checks (`scripts/ui_quality.py`).
5. **Two-Way AI Conversation / MCP Firewall (`crates/core/src/speaking_focus.rs`, `crates/worker/src/mcp.rs`):**
   - Targeted read-only focus briefs + batched end-of-session observations with idempotency, error caps, avoidance detection (`elicited - produced`), short TTL decay, and priority-boost-only isolation.
6. **External Immersion Tracking (`crates/core/src/immersion.rs`, `crates/worker/src/immersion.rs`, `migrations/0022`):**
   - OAuth-based external listening/immersion tracking paired with 1-tap manual logging.
7. **Continuous Optimization Skills (`.agents/skills/*/SKILL.md`):**
   - Six specialized domain loops (`learning-loop`, `ui-loop`, `integration-loop`, `content-loop`, `system-loop`, `platform-critic`) operating on objective delayed-recall telemetry and bounded stop rules.

## Verification

```bash
scripts/verify.sh
```

Runs `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test -p core --test demo_smoke`, `wasm32` checks for `core` and `french-worker`, `scripts/test_public_demo.py`, `scripts/test_content_registry.py`, and `ml/test_acoustic.py`.

## Quick Local Start

```bash
cp .dev.vars.example .dev.vars
# Set strong local-only values in .dev.vars
wrangler d1 migrations apply languages-db --local
wrangler dev --local --port 8787
```

## License

- Code, architecture blueprint, and original demo fixtures are **MIT** licensed (see [`LICENSE`](LICENSE) and [`CONTENT_LICENSE.md`](CONTENT_LICENSE.md)).
