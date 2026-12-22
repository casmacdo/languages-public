---
name: system-loop
description: Optimize architecture, Worker CPU and payload size, D1 query shape, build/verification speed and duplication in this Québec French platform; use for performance probes, architecture refactors and development-process improvements.
---

# System Optimization Loop

North star: maximize durable learning per minute by keeping the system fast,
cheap and easy to change (`docs/OPTIMIZATION_LOOP.md`). System optimization is a
valid intervention when it increases the reliability or speed of the learning
loop; keep changes narrow and measured.

## Scope

- `crates/core` shared logic and data loaders
- `crates/worker` I/O shell, D1 queries, JSON payloads, route behavior
- `crates/cli`, `ml/analyze.py`, scripts, migrations
- `scripts/verify.sh`, CI/local verification speed and test reliability

## Pass procedure

1. **Baseline before editing.**
   - Run `scripts/verify.sh` (or `--all` when content/UI touched) and note
     duration/failures.
   - For Worker routes, start a disposable local Wrangler server (never mutate
     production D1/R2) and warm then measure representative responses:
     `/health`, `/player`, `/api/practice/home`, `/api/curriculum/next-chunks`,
     audio HEAD/range, plus response byte size and approximate CPU/query count.
   - Check architecture invariants in `AGENTS.md`: shared DTO/grading/FSRS/planner
     logic belongs in `crates/core`; Worker stays thin (<10 ms CPU), no heavy
     parsing/ffmpeg/Whisper in Worker; secrets never tracked.
2. **Find one bottleneck.** Common candidates:
   - large hot payloads (e.g. `/api/practice/home` returning full curriculum graph
     and embedded skill/exercise data every request);
   - repeated JSON parsing of embedded curricula or graph data;
   - serial D1 queries that can be batched or pre-staged;
   - duplicated planner/scheduling/grading logic outside `crates/core`;
   - slow or flaky verification gates.
   Report exact route/file/function, measured metric and threshold.
3. **Decision frame.** State intervention, expected metric (payload bytes, p50/p95
   latency, CPU ms, query count, verify seconds, duplicate test count), baseline,
   target, risk and rollback/stop rule.
4. **Implement TDD.** Add a failing regression or benchmark assertion first. Make
   the smallest architectural change; preserve public API shapes and offline
   behavior; keep computation in `crates/core` and Worker as I/O. Watch that no
   private data or learner text leaks into logs/tests.
5. **Verify.** Run `cargo fmt --check`, `cargo clippy --workspace --all-targets --
   -D warnings`, `cargo test --workspace`, both wasm checks, then
   `scripts/verify.sh --all` once the change is settled. Re-measure the same
   metric. Deploy only after green and only when asked/required.
6. **Re-observe.** Keep/adjust/rollback based on the pre-declared metric; if
   verification became faster, check it did not drop coverage.

## Guardrails

- Do not move scheduling/grading/FLAGS/planner logic out of `crates/core`.
- No heavy compute or private content in tracked assets; no secrets in logs.
- Keep light-mode-only HTML/Worker HTML policy intact.
- Prefer deleting duplication and redundant queries over adding abstractions.
- Do not add speculative infrastructure; optimize a measured path.

## Read-only review output

Return: **Bottleneck** (file/route/function), **Measurement** (command + observed
value), **Smallest intervention**, **Expected metric + stop rule**, **Risk /
invariants**, and **Verification command**.
