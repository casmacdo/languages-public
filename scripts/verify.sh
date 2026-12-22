#!/usr/bin/env bash
# Public repository verification: compile/clippy/wasm + demo fixture smoke.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.local/bin:$PATH"

run() {
  echo "+ $*"
  "$@"
}

run cargo fmt --check
run cargo clippy --workspace --all-targets -- -D warnings
run cargo test -p core --test demo_smoke
run cargo check -p core --target wasm32-unknown-unknown
run cargo check -p french-worker --target wasm32-unknown-unknown
run python3 scripts/test_public_demo.py
run python3 scripts/test_content_registry.py
run python3 ml/test_acoustic.py
echo "Public repository verification passed."
