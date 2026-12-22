# Adaptive Learning Infrastructure Blueprint (Domain-Agnostic Guide for AI Agents)

This document distills the architectural principles, database schemas, anti-poisoning invariants, UX stream mechanics, and continuous optimization loops developed in this repository so an AI agent can **apply the exact same infrastructure to a completely different learning domain** (e.g., mathematics, finance, software engineering, medicine, law, music, or another language).

---

## 1. The North Star (Overriding Optimization Objective)

> **Maximize durable, unaided delayed recall and real-world transfer per active minute of learner time** — and iterate continuously on both the learning mechanics and the engineering loop using objective evidence.

Key implications:
- **Retention per active minute outranks everything else.** Engagement metrics (sessions, streaks, time spent) are diagnostic leading indicators, *never* the objective. If an intervention raises session length or clicks while delayed recall per active minute stagnates or drops, prune it.
- **Separate first-attempt memory from assisted rehearsal.** In-session retries, hints, reveals, and guided reconstructions are valuable learning scaffolds, but they must be logged separately so they never inflate first-attempt accuracy or FSRS retention scores.
- **No artificial burnout throttling.** Push high engagement, clarity, and interaction density; keep sessions well-bounded and easy to exit rather than artificially capping a motivated learner.
- **Measure real transfer, not flashcard memorization.** Never judge mastery solely by repeating the exact same card text; rotate concepts across *different* verified contexts and periodically calibrate against permanently **held-out** unseen material.

---

## 2. Three-Layer System Architecture

```mermaid
flowchart TB
  subgraph Local["Layer 1: Local Immutable Provenance & Ingestion (Python + SQLite)"]
    Inbox["Raw Source Batches<br/>batch.toml · inventory.csv · terms/"] --> Reg["content_registry.sqlite3<br/>SHA-256 blobs · Quarantine · Dual-Extractor Checks<br/>BEFORE UPDATE/DELETE Immutability Triggers"]
    Standards["Official Human Standards<br/>Competency Spine (Expert Frameworks)"] --> Reg
    Blocks["Domain Building-Block Index<br/>Atomic Concepts / Rules / Lexemes / Patterns"] --> Reg
  end

  Reg -->|"Compiled policy-filtered release<br/>(practice vs. permanent holdout)"| Edge["Layer 2: Thin Edge Runtime (< 10 ms CPU)<br/>Cloudflare Worker (Rust/Wasm) + D1 + R2<br/>verified_cards · verified_active pointer · block_memory FSRS"]

  Edge --> Web["Layer 3: Single Unified Attention Stream (Web UI)<br/>One optimal next action · Enter-driven correction loop<br/>Strict verified-only mode · Context-aware modality mute"]

  Edge <-->|"MCP Anti-Poisoning Firewall<br/>Read focus brief · Batched end-of-session observations"| AI["Conversational AI / Voice Practice<br/>(Priority boost only — never mutates verified data)"]

  Web -->|"Active-ms telemetry + delayed recall + feedback"| Loops["Continuous Optimization Loop<br/>.agents/skills/* + optimization-ledger.jsonl"]
  Loops -->|"One bounded hypothesis + stop rule"| Web
```

### Why this split matters
1. **Zero LLM tokens per content item:** Heavy collection, PDF/HTML/XML parsing, dual-extractor copy checks, and building-block indexing run locally in deterministic Python (`scripts/content_registry.py`).
2. **Thin Edge (`< 10 ms` CPU):** The production Cloudflare Worker (`crates/worker`) is a pure I/O shell serving pre-staged D1 rows and digest-addressed R2 media. All shared domain logic, DTOs, FSRS-6 inference, grading, and priority selection live in one platform-independent Rust crate (`crates/core`).
3. **Content lives in an immutable database, never hardcoded in application code.**

---

## 3. Provenance & Database-Enforced Immutability

The single biggest failure mode in AI-assisted learning apps is **silent corpus poisoning**: invented answer keys, OCR/PDF extraction shifts, stale transcript/audio pairs, or ad-hoc AI edits that break reproducibility.

### Seven non-negotiable invariants (implemented in `scripts/content_registry.py` and `migrations/0023`–`0024`)
1. **Mandatory provenance at intake:** Every source batch requires a manifest (`batch.toml` with publisher, work, URL, `collected_at`, rights, terms snapshot SHA-256) and per-file `inventory.csv` with cryptographic SHA-256 digests. Batches missing provenance are refused.
2. **Byte integrity & executable quarantine:** Every file is re-hashed on ingest. SHA-256 mismatches or executable extensions (`.exe`, `.msi`, `.dll`, `.bat`, `.sh`, etc.) are automatically rejected into `quarantine_log`.
3. **Four independent provenance axes (never conflated):**
   - `origin`: `publisher_original` | `publisher_recording` | `deterministic_derivative` | `human_adaptation` | `ai_draft` | `unknown`
   - `extraction_method`: `dual_pdf_text` | `netquiz_js` | `html_dom` | `deterministic_derivative` | `publisher_audio` | `asr` | `tts` | `ai` | ...
   - `validity`: `source_matched` | `key_matched` | `needs_check` | `excluded`
   - `assessment_role`: `practice` | `holdout`
4. **Database-level immutability triggers:** Both local SQLite (`source_blobs`, `content_items`, `answer_keys`) and edge Cloudflare D1 (`verified_cards`, `verified_reference_notes`) install `BEFORE UPDATE` and `BEFORE DELETE` triggers calling `RAISE(ABORT, ...)`.
   - **Operational protocol when a bug is spotted:** *Never hand-patch a database row.* Query the affected batch, fix the deterministic parser rule once, re-run the adapter locally (inserting fresh content-hashed versions), verify, and atomically flip `verified_active.release_id`. Past learner attempts remain permanently linked to the exact immutable version they saw, and rollback is a single pointer update.
   - `status` / `export-release` programmatically verify that all immutability triggers remain intact and fail the build if any are missing.
5. **Dual-extractor copy checks & `parse_review_queue`:** For lossy formats (like PDFs), extract text with two independent extractors (`pdftotext` + `pymupdf` column-aware blocks). Compare with lossless typography normalization only (never stripping domain-meaningful symbols/accents/punctuation). Exact agreement earns `source_matched`; disagreements route both raw texts to `parse_review_queue` — **never repaired by an LLM**.
6. **Multi-evidence level claims (heuristics cannot gate):** Store authoritative publisher level labels separately from automated frequency/difficulty estimates (`can_gate = 0`). Conflicting authoritative claims resolve to `NULL` and queue for review instead of guessing.
7. **Deterministic derivatives must be triple-unique and explicitly labeled:** Mechanically derived exercises (e.g., morphological cloze derived from verified source passages) are emitted only when an authoritative reference table guarantees a unique answer, linked via `item_links(relation='derived_from')` to the immutable parent blob, and labeled `origin = 'deterministic_derivative'` in both the database and UI.

---

## 4. Competency Spine, Building Blocks & Multi-Context Transfer

Instead of storing isolated flashcards:
1. **Expert-first competency spine (`competencies`):** Seed official human curriculum frameworks at the top of the database before hunting for content. Every outcome exists even with zero exercises, making `ContentGap`s immediately measurable. AI never invents a curriculum.
2. **Atomic building blocks (`building_blocks` + `block_occurrences`):** Index every verified source item into atomic reusable concepts/rules/patterns (matching multi-part expressions/idioms *before* atomic tokens, with context disambiguation so homographs don't collide).
3. **Per-`(building_block, modality)` FSRS scheduling (`block_memory`):** Track spaced-repetition memory on the *underlying concept + skill modality*, not on one static prompt string.
4. **Multi-context rotation (`crates/core/src/registry_practice.rs`):** When a building block is due for review, the selector scores candidate verified cards by:
   - Due building-block urgency (`block_memory`),
   - Active personal-relevance signals (profile topics, due missed items, recent conversational avoidance targets),
   - **Recency penalty on exact `card_id`s** so the learner encounters the same concept in a **different verified source context** each time.
5. **Permanent holdout isolation (`assessment_role = 'holdout'`):** Reserve a deterministic slice (~10%) of unseen authoritative tasks plus external exam benchmarks permanently outside `strict_eligible_items`. Surface them periodically as short **Unseen Transfer Checks** to measure honest external transfer and defeat Goodhart's Law.
6. **History continuity (`content_alias`):** Map legacy item IDs to content-hashed `(item_id, version)` pairs so parser upgrades preserve learner memory state.

---

## 5. Single Unified Attention Stream UX

Reference: `docs/ATTENTION_SYSTEMS.md` and `web/app/03_home_stream.js` (`nextPractice()`).

1. **One primary action per screen:** Do not build competing dashboards, multiple queues, or gamified slot-machine rewards. Compute one ranked next action (`nextPractice()`) that automatically interleaves:
   - Due verified building-block retrieval,
   - Modality-specific active reps (e.g., listening / oral shadowing),
   - Periodic unseen holdout calibration checks,
   - Bounded retrieval warm-ups.
2. **Context-aware zero-penalty modality toggles:** When a modality isn't feasible in the user's current environment (e.g., speaking aloud in public), surface an inline session toggle (`sessionStorage`) right in the stream to defer that modality for the session and immediately shift to the next silent high-value action.
3. **Strict verified-only mode switch (`learner_profile.strict_publisher_only`):** Allow switching the entire Home stream to serve *only* verified immutable publisher cards and deterministic derivatives, hiding any legacy or exploratory material.
4. **Fast keyboard/Enter-driven error correction loop:** On a mistake, run a frictionless Enter-driven cycle (`review correction -> hide answer -> rewrite from memory -> retry until correct -> continue`), with part-by-part scaffolding on long responses — logging every subsequent attempt explicitly as assisted practice so first-attempt metrics stay uncorrupted.
5. **Authoritative in-app reference notes (`verified_reference_notes`):** Replace AI-generated explanations with searchable, provenance-tagged official reference guides.
6. **Automated UI geometry & light-mode gates (`scripts/ui_quality.py`, `docs/UI_QUALITY.md`):** Verify horizontal overflow, clipped controls, label collisions, and desktop/tablet/mobile viewports programmatically in CI, not only visually.

---

## 6. Two-Way Conversational AI / MCP Anti-Poisoning Firewall

Reference: `crates/core/src/speaking_focus.rs` and `crates/worker/src/mcp.rs`.

Allowing an external chat/voice LLM to freely write evaluations directly into a learning database creates six failure modes: speech/ASR mishears, dialect/domain bias, **avoidance blindness** (learners avoid weak concepts in open chat), echo-chamber reinforcement, duplicate flooding, and per-turn token/latency drag.

**The firewall pattern:**
1. **Read (`get_speaking_focus`):** Single `< 10 ms` D1 query returning a compact targeted brief before a conversation starts: 1–2 weak active-band competencies, 3–5 due production building blocks, recurring error categories, verified anchor examples, and domain guardrails.
2. **Write (`log_speaking_observation`):** One batched structured write at session end (never per turn), enforcing:
   - Mandatory `session_id` (idempotent) and `model_id` (`evidence_origin = 'ai_conversation_observation'`),
   - Explicit `avoided_targets = elicited_targets - produced_targets` (catching avoidance blindness),
   - Hard per-session error cap (e.g. max 5) and `asr_uncertain` flag,
   - Short TTL decay (14 days) on unconfirmed AI observations,
   - **Priority-boost-only isolation:** `authoritative_grade_impact = false`, `priority_boost_only = true`. Conversational observations elevate verified drills for those building blocks in the main app; verified drills confirm mastery before updating permanent FSRS records.

---

## 7. Continuous Optimization Loop & Agent Skills

Reference: `docs/OPTIMIZATION_LOOP.md` and `.agents/skills/*/SKILL.md`.

Instead of ad-hoc tweaks, run bounded single-domain passes backed by real telemetry (`v2` active-ms timing, first-input/reveal latency, retry sequences, 24h+/7d+ delayed recall):

| Domain | Skill | Primary focus |
| --- | --- | --- |
| Learning mechanics | `learning-loop` | Delayed recall/min, scheduling, grading & correction sequences |
| Interface ergonomics | `ui-loop` | Interaction speed, keyboard loops, geometry, accessibility |
| Attention & pruning | `integration-loop` | Keep one highest-value next action; prune competing surfaces |
| Corpus & provenance | `content-loop` | Close competency `ContentGap`s, audio/media alignment, provenance hygiene |
| Architecture & speed | `system-loop` | Worker `< 10 ms` CPU, D1 query shape, compact verification speed |
| Independent audit | `platform-critic` | Periodic fresh-context two-agent read-only review |

Every change declares a **decision frame** (baseline, target metric, denominator, observation window, stop/rollback rule), records outcomes in a private `optimization-ledger.jsonl`, and uses compact verification (`scripts/verify.sh --compact`) to minimize token burn (~95% reduction vs verbose test output).

---

## 8. Porting Checklist for Another Domain

To apply this architecture to a new domain (e.g., finance, math, engineering, medicine):

1. **Reuse verbatim (domain-agnostic infrastructure):**
   - `crates/core/src/fsrs.rs` (FSRS-6 scheduling & deterministic flag-to-grade mapping)
   - `crates/core/src/registry_practice.rs` (multi-context building-block selector, holdout isolation, strict key grading)
   - `crates/core/src/curriculum_graph.rs` (prerequisite graph & personal-relevance priority scoring)
   - `crates/core/src/speaking_focus.rs` (two-way MCP anti-poisoning firewall)
   - `migrations/0023_verified_registry_and_holdout.sql` & `0024_strict_mode_and_reference_notes.sql` (immutable D1 release schema + triggers)
   - `scripts/content_registry.py` core schema, intake gates, dual-PDF copy check, immutability triggers, and `export-release`
   - `scripts/publish_strict_release.py` (concurrent R2 digest upload + staged D1 batches + atomic `verified_active` flip)
   - `scripts/ui_quality.py` + `docs/OPTIMIZATION_LOOP.md` + `docs/ATTENTION_SYSTEMS.md` + `.agents/skills/*`
2. **Swap only four domain-specific modules:**
   - **Competency spine:** seed your domain's authoritative syllabus/exam/standard into `competencies`.
   - **Source adapters:** write deterministic Python adapters for your domain's authoritative textbooks, problem sets, APIs, or reference manuals (routing ambiguity to `parse_review_queue`).
   - **Building-block indexer:** replace the lexical/Morphalou indexer with your domain's concept/formula/API/theorem tagger.
   - **Deterministic grader & derivative rules:** replace French normalization/conjugation rules with your domain's exact equivalence rules (e.g., symbolic math equivalence, unit conversion, code test runner, multiple-choice key matching).
