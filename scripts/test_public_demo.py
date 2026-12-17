#!/usr/bin/env python3
"""Validate the public repository demo fixture and boundary checks."""
from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def main() -> None:
    pack_path = ROOT / "crates/core/data/practice_pack.json"
    graph_path = ROOT / "crates/core/data/curriculum_graph.json"
    rust_graph_path = ROOT / "crates/core/src/curriculum_graph_data.rs"

    pack = json.loads(pack_path.read_text())
    assert pack["skills"], "demo pack has no skills"
    skill_ids = [skill["id"] for skill in pack["skills"]]
    assert all(skill_id.startswith("demo_") for skill_id in skill_ids), skill_ids
    exercises = [ex for skill in pack["skills"] for ex in skill["exercises"]]
    assert len(exercises) >= 4, "demo pack should include several exercise types"
    assert all(ex["id"].startswith("demo_") for ex in exercises)
    assert all(ex.get("prompt_fr") for ex in exercises), "demo exercises need FR prompts"

    graph = json.loads(graph_path.read_text())
    assert graph["schema_version"] == 1
    graph_skill_ids = {
        skill_id for objective in graph["objectives"] for skill_id in objective["skill_ids"]
    }
    assert set(skill_ids).issubset(graph_skill_ids), "graph must link every demo skill"
    assert "demo_greetings" in graph_path.read_text()
    assert "demo_greetings" in rust_graph_path.read_text()

    forbidden = [
        "data/private",
        "data/par-ici-private",
        "data/francium",
        "data/curriculum_spine.json",
        "web/audio/practice",
        "crates/core/data/practice_a2_ep1_4.json",
        "wrangler.local.toml",
        ".dev.vars",
    ]
    present = [path for path in forbidden if (ROOT / path).exists()]
    assert not present, f"private/restricted paths present in public: {present}"
    skip_dirs = {".git", "target", "build", ".wrangler", "__pycache__", ".ruff_cache"}
    large = []
    for path in ROOT.rglob("*"):
        if not path.is_file() or any(part in skip_dirs for part in path.parts):
            continue
        if path.stat().st_size > 2 * 1024 * 1024:
            large.append(str(path.relative_to(ROOT)))
    assert not large, f"unexpected large files in public: {large}"
    print(f"Public demo fixture OK: {len(skill_ids)} skills, {len(exercises)} exercises, "
          f"{len(graph['objectives'])} graph objectives")


if __name__ == "__main__":
    main()
