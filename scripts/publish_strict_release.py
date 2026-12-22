#!/usr/bin/env python3
"""Publish an immutable strict release bundle from `content_registry.py export-release`
into Cloudflare D1 (`verified_cards` + atomic `verified_active` flip) and private R2 audio."""

from __future__ import annotations

import argparse
import concurrent.futures
import json
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_RELEASES = ROOT / "data/private/strict-releases"
DEFAULT_INBOX = ROOT / "data/private/inbox"
DEFAULT_WRANGLER_CFG = ROOT / "wrangler.local.toml"
DEFAULT_R2_CACHE = ROOT / "data/private/r2_uploaded_shas.json"


def sql_quote(val: str | None) -> str:
    if val is None:
        return "NULL"
    return "'" + val.replace("'", "''") + "'"


def latest_release_dir(releases_dir: Path) -> Path:
    manifests = sorted(
        releases_dir.glob("*/manifest.json"),
        key=lambda p: p.stat().st_mtime,
        reverse=True,
    )
    if not manifests:
        raise FileNotFoundError(f"No strict release manifest found under {releases_dir}")
    return manifests[0].parent


def upload_r2_audio(
    cards: list[dict], inbox: Path, cfg: Path, bucket: str, max_audio: int
) -> dict[str, str]:
    """Upload digest-addressed MP3 clips to private R2 (`verified/<sha256>.mp3`),
    interleaving evenly across audio source batches (e.g. Université Laval + CCDMD Prononciation)."""
    by_batch: dict[str, list[dict]] = {}
    for card in cards:
        if card["kind"] not in ("phonetics_pair", "audio_clip"):
            continue
        prov = card.get("provenance") or {}
        rel = prov.get("rel_path") or ""
        batch_id = prov.get("batch_id") or ""
        sha = prov.get("source_blob_sha256") or ""
        if not rel.lower().endswith(".mp3") or len(sha) != 64:
            continue
        by_batch.setdefault(batch_id, []).append(card)

    interleaved: list[dict] = []
    batch_lists = [by_batch[k] for k in sorted(by_batch)]
    idx = 0
    while batch_lists:
        added = False
        for lst in batch_lists:
            if idx < len(lst):
                interleaved.append(lst[idx])
                added = True
        if not added:
            break
        idx += 1

    cached: set[str] = set()
    if DEFAULT_R2_CACHE.is_file():
        try:
            cached = set(json.loads(DEFAULT_R2_CACHE.read_text(encoding="utf-8")))
        except (OSError, json.JSONDecodeError):
            cached = set()

    uploaded: dict[str, str] = {}
    to_upload: list[tuple[str, str, Path]] = []
    for card in interleaved:
        prov = card.get("provenance") or {}
        rel = prov.get("rel_path") or ""
        batch_id = prov.get("batch_id") or ""
        sha = prov.get("source_blob_sha256") or ""
        if sha in uploaded:
            continue
        if max_audio and len(uploaded) >= max_audio:
            break
        local_path = inbox / batch_id / rel
        if not local_path.is_file():
            continue
        r2_key = f"{sha}.mp3"
        uploaded[sha] = r2_key
        if sha not in cached:
            to_upload.append((sha, r2_key, local_path))

    def _put(job: tuple[str, str, Path]) -> str:
        sha, r2_key, local_path = job
        subprocess.run(
            [
                "wrangler", "r2", "object", "put",
                f"{bucket}/verified/{r2_key}",
                "--file", str(local_path),
                "--content-type", "audio/mpeg",
                "--remote", "-c", str(cfg),
            ],
            check=True,
            capture_output=True,
        )
        return sha

    if to_upload:
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as ex:
            for done_sha in ex.map(_put, to_upload):
                cached.add(done_sha)
        DEFAULT_R2_CACHE.parent.mkdir(parents=True, exist_ok=True)
        DEFAULT_R2_CACHE.write_text(json.dumps(sorted(cached), indent=2), encoding="utf-8")
    return uploaded


def build_sql_batches(
    release_id: str,
    published_at: str,
    practice_cards: list[dict],
    holdout_cards: list[dict],
    audio_map: dict[str, str],
    chunk_size: int = 80,
) -> list[str]:
    """Generate idempotent chunked SQL files that stage verified_cards first and
    atomically flip verified_active only in the final batch."""
    rows_sql: list[str] = []
    for role, group in (("practice", practice_cards), ("holdout", holdout_cards)):
        for c in group:
            # Stage all keyed exercises + uploaded audio shadowing clips
            has_keys = bool(c.get("answer_keys"))
            sha = (c.get("provenance") or {}).get("source_blob_sha256", "")
            audio_key = audio_map.get(sha)
            if not has_keys and not audio_key:
                continue
            prov_compact = {
                "publisher": (c.get("provenance") or {}).get("publisher", ""),
                "work": (c.get("provenance") or {}).get("work", ""),
                "batch_id": (c.get("provenance") or {}).get("batch_id", ""),
                "rel_path": (c.get("provenance") or {}).get("rel_path", ""),
                "sha256": sha[:16],
                "locator": (c.get("provenance") or {}).get("locator", {}),
            }
            rows_sql.append(
                "INSERT OR IGNORE INTO verified_cards "
                "(release_id,id,version,kind,skill,qc_level,origin,extraction_method,validity,"
                "assessment_role,instructions_fr,prompt_fr,body_fr,options_json,answer_keys_json,"
                "blocks_json,provenance_json,audio_r2_key) VALUES ("
                f"{sql_quote(release_id)},{sql_quote(c['id'])},{sql_quote(c['version'])},"
                f"{sql_quote(c['kind'])},{sql_quote(c['skill'])},{sql_quote(c.get('qc_level'))},"
                f"{sql_quote(c['origin'])},{sql_quote(c['extraction_method'])},{sql_quote(c['validity'])},"
                f"{sql_quote(role)},{sql_quote(c.get('instructions_fr', ''))},"
                f"{sql_quote(c.get('prompt_fr', ''))},{sql_quote((c.get('body_fr') or '')[:1200])},"
                f"{sql_quote(json.dumps(c.get('options') or [], ensure_ascii=False))},"
                f"{sql_quote(json.dumps(c.get('answer_keys') or [], ensure_ascii=False))},"
                f"{sql_quote(json.dumps(c.get('blocks') or [], ensure_ascii=False))},"
                f"{sql_quote(json.dumps(prov_compact, ensure_ascii=False))},"
                f"{sql_quote(audio_key)});"
            )

    # Stage verified OQLF & SOFAD Grammaire simplifiée reference notes into verified_reference_notes
    for c in practice_cards:
        if c.get("kind") != "grammar_note":
            continue
        prov = c.get("provenance") or {}
        bid = prov.get("batch_id") or ""
        if not ("oqlf" in bid or "sofad-fel" in bid):
            continue
        body = (c.get("body_fr") or "").strip()
        if len(body) < 60:
            continue
        sha = prov.get("source_blob_sha256", "")
        prov_compact = {
            "publisher": prov.get("publisher", ""),
            "work": prov.get("work", ""),
            "batch_id": bid,
            "rel_path": prov.get("rel_path", ""),
            "sha256": sha[:16],
            "locator": prov.get("locator", {}),
        }
        rows_sql.append(
            "INSERT OR IGNORE INTO verified_reference_notes "
            "(release_id,id,version,qc_level,title_fr,body_fr,provenance_json) VALUES ("
            f"{sql_quote(release_id)},{sql_quote(c['id'])},{sql_quote(c['version'])},"
            f"{sql_quote(c.get('qc_level'))},{sql_quote((c.get('prompt_fr') or c['id'])[:160])},"
            f"{sql_quote(body[:3500])},{sql_quote(json.dumps(prov_compact, ensure_ascii=False))});"
        )

    chunks = [
        "\n".join(rows_sql[i : i + chunk_size])
        for i in range(0, len(rows_sql), chunk_size)
    ]
    # Final atomic pointer switch ONLY after all rows are staged
    chunks.append(
        "INSERT OR REPLACE INTO verified_active (singleton, release_id, published_at) "
        f"VALUES (1, {sql_quote(release_id)}, {sql_quote(published_at)});"
    )
    return chunks


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release-dir", type=Path)
    parser.add_argument("--releases-root", type=Path, default=DEFAULT_RELEASES)
    parser.add_argument("--inbox", type=Path, default=DEFAULT_INBOX)
    parser.add_argument("--config", type=Path, default=DEFAULT_WRANGLER_CFG)
    parser.add_argument("--db-name", default="languages-db")
    parser.add_argument("--bucket", default="languages-clips")
    parser.add_argument("--max-audio", type=int, default=24, help="Max Québec phonetics MP3s to upload to R2")
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()

    rdir = args.release_dir or latest_release_dir(args.releases_root)
    manifest = json.loads((rdir / "manifest.json").read_text(encoding="utf-8"))
    practice = json.loads((rdir / "cards.json").read_text(encoding="utf-8"))
    holdout = json.loads((rdir / "holdout.json").read_text(encoding="utf-8"))

    audio_map: dict[str, str] = {}
    if not args.dry_run and args.max_audio > 0:
        audio_map = upload_r2_audio(practice, args.inbox, args.config, args.bucket, args.max_audio)
    else:
        for c in practice:
            if c["kind"] == "phonetics_pair":
                sha = (c.get("provenance") or {}).get("source_blob_sha256", "")
                if len(sha) == 64 and len(audio_map) < args.max_audio:
                    audio_map[sha] = f"{sha}.mp3"

    batches = build_sql_batches(
        manifest["release_id"], manifest["built_at"], practice, holdout, audio_map
    )
    staged_rows = sum(b.count("INSERT OR IGNORE INTO verified_cards") for b in batches)
    print(json.dumps({
        "release_id": manifest["release_id"],
        "staged_cards": staged_rows,
        "practice_source_count": len(practice),
        "holdout_source_count": len(holdout),
        "r2_audio_uploaded": len(audio_map),
        "sql_batches": len(batches),
        "dry_run": args.dry_run,
    }, indent=2))

    if args.dry_run:
        return 0

    with tempfile.TemporaryDirectory() as tmp:
        for idx, sql in enumerate(batches, start=1):
            fp = Path(tmp) / f"batch_{idx:03d}.sql"
            fp.write_text(sql, encoding="utf-8")
            subprocess.run(
                [
                    "wrangler", "d1", "execute", args.db_name,
                    "--remote", "-c", str(args.config),
                    "--file", str(fp), "-y",
                ],
                check=True,
                capture_output=True,
            )
            print(f"applied batch {idx}/{len(batches)}")
    print("Published verified_active ->", manifest["release_id"])
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
