# Repository Guidelines (Public Architecture & Infrastructure Blueprint)

If you are an AI agent studying this repository to apply its infrastructure to another learning domain, start with:
1. [`docs/ARCHITECTURE_BLUEPRINT.md`](docs/ARCHITECTURE_BLUEPRINT.md) — complete domain-agnostic architecture, schemas, anti-poisoning invariants, MCP firewall, unified stream UX, and porting checklist.
2. [`docs/OPTIMIZATION_LOOP.md`](docs/OPTIMIZATION_LOOP.md) & [`docs/ATTENTION_SYSTEMS.md`](docs/ATTENTION_SYSTEMS.md) — north-star metric (durable unaided delayed recall & transfer per active minute) and recursive pruning rules.
3. [`docs/CONTENT_REGISTRY.md`](docs/CONTENT_REGISTRY.md) & [`scripts/content_registry.py`](scripts/content_registry.py) — immutable provenance-tracked ingestion pipeline, dual-extractor copy checks, and building-block indexing.
4. `.agents/skills/*/SKILL.md` — reusable optimization workflows (`learning-loop`, `ui-loop`, `integration-loop`, `content-loop`, `system-loop`, `platform-critic`).

## Core Architecture Invariants

- **Single source of truth:** Keep shared DTOs, FSRS-6 inference, deterministic grading/selection, and graph scoring exclusively in `crates/core`.
- **Thin edge runtime (`< 10 ms` CPU):** Keep `crates/worker` an I/O shell serving pre-staged immutable D1 releases (`verified_cards` + atomic `verified_active` pointer) and digest-addressed R2 media. Keep heavy parsing/indexing local in deterministic Python/CLI scripts.
- **Database-enforced immutability:** Never hand-patch ingested content rows; fix the deterministic parser, re-ingest a new content-hashed version, verify, and flip `verified_active.release_id`.
- **Anti-poisoning boundaries:** Never invent official answer keys; route ambiguous parses to `parse_review_queue`; keep permanent `holdout` sets isolated from practice; keep conversational AI/MCP observations priority-boost-only with short TTL.
- **Light mode only:** Every HTML surface declares `<meta name="color-scheme" content="light only" />` and `:root { color-scheme: light; }`.
- **Secrets & private content:** Never commit `.dev.vars`, `wrangler.local.toml`, credentials, private learner logs, or non-open course files.
