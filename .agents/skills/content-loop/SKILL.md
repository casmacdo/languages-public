---
name: content-loop
description: Optimize learning content coverage, quality, audio, lexeme alignment, content-recall yield and provenance hygiene for this Québec French platform; use for content audits, imports, audio fills and corpus gap reviews.
---

# Content Optimization Loop

North star: maximize durable, unaided recall per minute. Content exists to feed
system experiments (`docs/OPTIMIZATION_LOOP.md`); prefer the smallest content
change that closes a measured learning or path bottleneck. Always follow
`.agents/skills/quebec-provenance-guard/SKILL.md`.

## Scope

- Public practice pack: `crates/core/data/practice_a2_ep1_4.json`, `crates/core/src/practice/`
- Curriculum graph: `crates/core/src/curriculum_graph_data.rs`, `scripts/build_curriculum_graph.py`
- Private SOFAD readings/packs and audio metadata in private D1/R2; local work
  under ignored `data/private/` or `data/par-ici-private/`
- Media/podcast path pool and annotations; content-recall items
- Ingestion/review scripts in `scripts/`

## Pass procedure

1. **Faults first.** Read aggregate signals:
   `python3 scripts/learning_review.py --signals-only` (add `--remote` only for an
   authorized live review; never paste raw answers/comments/private text into
   tracked files or external prompts). Triage open feedback, disputed audio or
   grading, parse-review queue and content gaps before adding new material.
2. **Measure coverage against the path.** Use deterministic local checks:
   - path skills with human audio / authentic media / linked source tasks;
   - podcast path pool size, band coverage and topic/lexeme annotations
     (`podcast_path_clips`, `content_annotations`);
   - readings/workbook coverage and content-recall scheduling;
   - graph lexeme/expression gaps for current-band skills.
   Prefer aggregate counts and IDs over dumping private content.
3. **Choose one bottleneck.** Examples: A2 skill without human audio; path clip
   feed diversity too narrow; reading has no verbatim recall item; missing
   explanation for a repeated error category. State baseline, expected metric
   (coverage count, delayed recall, first-try unaided accuracy, path completion),
   denominator/items, and stop rule.
4. **Use existing tooling.** Check before regenerating:
   - `scripts/fetch_human_speech.py` (adds missing human recordings; preserve
     existing IDs/attributions);
   - `scripts/generate_private_tts.py` (private answer audio only; fills missing
     `answer_audio`, preserves human recordings, keeps provider metadata explicit);
   - `scripts/review_podcast_path.py` + `french-cli podcast-path-review`
     (explicit approval before generating/applying path SQL);
   - `scripts/build_curriculum_graph.py` for graph changes;
   - `scripts/ingest_sofad_textbook.py` / `sofad_workbook.py` for private course
     imports (work-dir/private upload rules in `scripts/sofad-rollout.md`).
5. **Never invent keys.** Every stored French item/task/phrase/clip keeps human
   provenance (`external_human` / `tutor_verified`) where required; missing
   official keys become `ContentGap` or `parse_review_queue`, not LLM repairs.
   TTS/AI drafts stay distinguishable from human verification.
6. **Test and verify.** Add/update offline Python or Rust regressions first;
   run the focused suite, then `scripts/verify.sh --all` (includes UI, PDF and
   private-content checks). For remote D1/R2 mutations, use only explicit
   authorized steps and verify counts/attribution afterwards. Do not print secrets.

## Guardrails

- Non-open/commercial material stays in private R2/D1 or ignored `data/private/`
  / `data/par-ici-private/`; never commit private sources or derivatives to
  tracked public assets.
- Keep public `web/` audio and `data/francium/` attribution/license checks intact.
- Do not bulk-import or regenerate content just to raise counts; one measured
  bottleneck per pass.
- Keep shared grading/scheduling/selection logic in `crates/core`.
- Light-mode-only HTML invariant remains unchanged.

## Read-only review output

Return: **Bottleneck** (skill/modality/coverage gap), **Evidence** (counts,
denominators, IDs/categories), **Smallest content/intervention change**,
**Expected metric + stop rule**, **Provenance/private-media check**, and
**Verification command**.
