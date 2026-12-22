# Unified content registry & ingestion pipeline

Local, provenance-tracked SQLite registry (`data/private/content_registry.sqlite3`) and deterministic ingestion pipeline (`scripts/content_registry.py`) that keeps educational content **outside repository source code**, verifies every file against publisher originals, and indexes verified French into Morphalou + FLELex **building blocks** for multi-context retrieval practice.

## Commands

Run with `pymupdf` available (via `uv` offline cache) so dual independent PDF extraction (`pdftotext` + `pymupdf`) is active:

```sh
# 1. Verify and register all inbox batches (hashes, headers, terms, level claims)
UV_OFFLINE=1 uv run --no-project --with pymupdf python3 scripts/content_registry.py register

# 2. Seed official human expert competencies (Programme-cadre, MEQ FGA DDEs, EAQUALS)
UV_OFFLINE=1 uv run --no-project --with pymupdf python3 scripts/content_registry.py seed-competencies

# 3. Run deterministic source adapters (Netquiz, Marqueurs, CCDMD Prononciation & Expressions, MIFI dual-PDF & orange-ink Q&A, MIFI Cours publics, OQLF Vitrine, SOFAD, Francolab .docx/PDF, Francium, Ulaval)
UV_OFFLINE=1 uv run --no-project --with pymupdf python3 scripts/content_registry.py extract --adapter all

# 3b. Generate labeled triple-unique Morphalou verb-cloze derivatives from verified dialogues
UV_OFFLINE=1 uv run --no-project --with pymupdf python3 scripts/content_registry.py derive-drills

# 4. Build the MWE-first + POS-disambiguated Morphalou + FLELex building-block index
UV_OFFLINE=1 uv run --no-project --with pymupdf python3 scripts/content_registry.py index-blocks

# 5. Measure verified strict-eligible coverage and open ContentGaps against official Québec competencies
UV_OFFLINE=1 uv run --no-project --with pymupdf python3 scripts/content_registry.py gaps --qc qc3

# 6. Export an immutable, digest-addressed strict publisher-only release (holdout separated)
UV_OFFLINE=1 uv run --no-project --with pymupdf python3 scripts/content_registry.py export-release

# 7. Run anti-poisoning integrity checks and print counts
UV_OFFLINE=1 uv run --no-project --with pymupdf python3 scripts/content_registry.py status

# 8. Query verified multi-context publisher occurrences of any lemma/verb
UV_OFFLINE=1 uv run --no-project --with pymupdf python3 scripts/content_registry.py transfer-query --lemma prendre
```

## Anti-poisoning invariants (enforced in code + SQLite `CHECK` constraints)

1. **Mandatory provenance at intake:** Batches without `batch.toml` (`publisher`, `collected_at`/`retrieved_at`) are refused.
2. **Byte integrity & executable quarantine:** Every file is re-hashed on ingest; SHA-256 mismatches and executable extensions (`.exe`, `.msi`, `.dll`, `.bat`, `.sh`, etc.) are automatically rejected into `quarantine_log` and never enter `source_files`.
3. **Separated provenance axes:** `origin` (`publisher_original`, `publisher_recording`, `deterministic_derivative`, `human_adaptation`, `ai_draft`, `unknown`), `extraction_method` (`dual_pdf_text`, `single_pdf_text`, `netquiz_js`, `html_dom`, `h5p_json`, `ccdmd_jeu_json`, `deterministic_derivative`, `publisher_audio`, `asr`, `tts`, `ai`), `validity` (`source_matched`, `key_matched`, `needs_check`, `excluded`), and `assessment_role` (`practice`, `holdout`) are independent columns.
4. **Database-level immutability locks:** SQLite and D1 `BEFORE UPDATE` and `BEFORE DELETE` triggers block in-place modification or deletion of `source_blobs`, `content_items`, `answer_keys`, and `verified_cards`. Fixes must update the deterministic parser and publish a new content-hashed release; `status` verifies that all triggers remain intact.
4. **Multi-evidence level claims:** Course section, title, filename, metadata, and frequency are stored separately in `level_claims`. Frequency (`flelex_frequency`) has `can_gate = 0` and can **never** assign or gate a level. Conflicting publisher claims are routed to `parse_review_queue` and resolve to `NULL` instead of guessing.
5. **Dual-extractor PDF copy check:** PDFs are extracted independently with Poppler `pdftotext` and PyMuPDF `pymupdf`. Only lossless typography normalization (NFC + ligatures + whitespace; never accents or punctuation) is applied before comparing. Exact agreement earns `validity = 'source_matched'`; disagreements are logged to `parse_review_queue` with both raw texts and are never repaired by AI.
6. **Strict release gate (`strict_eligible_items` view):** Admits only `assessment_role = 'practice'` and publisher/deterministic origins where every question has at least one row in `answer_keys` (citing its publisher locator & blob SHA-256) and every passage/transcript/recording is `source_matched` or `key_matched`.

## Building-block transfer without AI hallucination

Instead of storing exercises as isolated flashcards or asking an LLM to invent unverified French sentences:

- `building_blocks` stores canonical lemmas/expressions/phonemes linked to `data/private/lexical/inventory.sqlite3` (Morphalou 3.1's 977K inflected forms + FLELex).
- `block_occurrences` maps every inflected verb form, noun, and adjective in every `strict_eligible_items` sentence back to its `lemma_key`, morphological features (tense, person, number, gender), publisher, and exact `item_id@version`.
- When a word/verb is due for spaced retrieval, the adaptive planner can surface a **different verified publisher sentence or quiz** using that same verb in a new tense, person, or situation — giving genuine retrieval transfer with zero invented French.
- Compiled, policy-filtered releases flow into Cloudflare D1 (`source_cards` / `source_active`) and R2 audio (keyed by SHA-256), keeping the Worker `< 10 ms` CPU while keeping the full provenance & building-block graph local.
