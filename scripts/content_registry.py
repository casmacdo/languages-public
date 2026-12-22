#!/usr/bin/env python3
"""Unified, provenance-tracked content registry & ingestion pipeline.

Keeps publisher originals, multi-evidence level claims, deterministic
extractions, dual-PDF verification, parse-review queues, and a Morphalou/FLELex
building-block index in one local SQLite database (`data/private/content_registry.sqlite3`)
outside repository source code.

Zero LLM tokens are spent per item. Anti-poisoning invariants are enforced in
both Python and SQLite CHECK constraints.
"""

from __future__ import annotations

import argparse
import csv
import hashlib
import html
import json
import re
import sqlite3
import subprocess
import sys
import tomllib
import unicodedata
import xml.etree.ElementTree as ET
import zipfile
from collections import Counter, defaultdict
from contextlib import closing
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_INBOX = ROOT / "data/private/inbox"
DEFAULT_DB = ROOT / "data/private/content_registry.sqlite3"
DEFAULT_LEXICAL_DB = ROOT / "data/private/lexical/inventory.sqlite3"

BLOCKED_EXTENSIONS = frozenset({
    ".exe", ".msi", ".bat", ".cmd", ".com", ".dll", ".scr", ".ps1", ".vbs", ".sh", ".appimage",
})

# Precedence order for level claims (lower number = higher authority).
# Frequency estimates can NEVER gate or assign a level (rank 99, non-authoritative).
LEVEL_EVIDENCE_PRECEDENCE = {
    "publisher_course_section": 1,
    "programme_cadre_dde": 2,
    "publisher_title": 3,
    "publisher_filename": 4,
    "publisher_metadata": 5,
    "eaquals": 6,
    "assumed_mapping": 50,
    "flelex_frequency": 99,
}

# Deterministic, lossless typography normalization used ONLY for dual-extractor
# comparison (never alters accents, apostrophes, or punctuation).
LIGATURE_MAP = str.maketrans({
    "\ufb00": "ff",
    "\ufb01": "fi",
    "\ufb02": "fl",
    "\ufb03": "ffi",
    "\ufb04": "ffl",
    "\u00a0": " ",
    "\u202f": " ",
})

WORD_RE = re.compile(r"[A-Za-zÀ-ÖØ-öø-ÿŒœÆæ]+(?:[-'][A-Za-zÀ-ÖØ-öø-ÿŒœÆæ]+)*")
SENTENCE_SPLIT_RE = re.compile(r"(?<=[.!?…])\s+")

SCHEMA = """
PRAGMA foreign_keys = ON;
PRAGMA user_version = 1;

CREATE TABLE IF NOT EXISTS batches (
    batch_id TEXT PRIMARY KEY,
    inbox_path TEXT NOT NULL,
    publisher TEXT NOT NULL,
    work TEXT NOT NULL,
    edition TEXT NOT NULL,
    url TEXT NOT NULL,
    collected_at TEXT NOT NULL,
    collector TEXT NOT NULL,
    collector_version TEXT NOT NULL,
    tool TEXT NOT NULL,
    access TEXT NOT NULL,
    rights TEXT NOT NULL,
    terms_url TEXT NOT NULL,
    terms_sha256 TEXT NOT NULL,
    attribution TEXT NOT NULL,
    authorship TEXT NOT NULL CHECK(authorship IN (
        'publisher', 'publisher_recording', 'mixed', 'unknown'
    )),
    adapter TEXT NOT NULL,
    assessment_role TEXT NOT NULL DEFAULT 'practice' CHECK(assessment_role IN ('practice', 'holdout')),
    notes TEXT NOT NULL,
    registered_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS source_blobs (
    sha256 TEXT PRIMARY KEY CHECK(length(sha256) = 64),
    bytes INTEGER NOT NULL CHECK(bytes >= 0),
    media_type TEXT NOT NULL,
    first_seen_path TEXT NOT NULL,
    registered_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS source_files (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    batch_id TEXT NOT NULL REFERENCES batches(batch_id) ON DELETE CASCADE,
    rel_path TEXT NOT NULL,
    blob_sha256 TEXT NOT NULL REFERENCES source_blobs(sha256),
    item_id TEXT NOT NULL,
    title_verbatim TEXT NOT NULL,
    doc_type TEXT NOT NULL,
    skill TEXT NOT NULL,
    source_page TEXT NOT NULL,
    file_url TEXT NOT NULL,
    final_url TEXT NOT NULL,
    downloaded_at TEXT NOT NULL,
    downloaded_at_source TEXT NOT NULL,
    last_modified TEXT NOT NULL,
    etag TEXT NOT NULL,
    content_type TEXT NOT NULL,
    publication_date TEXT NOT NULL,
    license_text TEXT NOT NULL,
    candidate_answer_key TEXT NOT NULL,
    answer_status TEXT NOT NULL,
    raw_metadata_json TEXT NOT NULL CHECK(json_valid(raw_metadata_json)),
    UNIQUE(batch_id, rel_path)
);

CREATE TABLE IF NOT EXISTS quarantine_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    batch_id TEXT NOT NULL,
    rel_path TEXT NOT NULL,
    reason TEXT NOT NULL,
    declared_sha256 TEXT,
    actual_sha256 TEXT,
    source_url TEXT,
    logged_at TEXT NOT NULL,
    UNIQUE(batch_id, rel_path, reason)
);

CREATE TABLE IF NOT EXISTS level_claims (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    subject_type TEXT NOT NULL CHECK(subject_type IN ('source_file', 'content_item')),
    subject_id TEXT NOT NULL,
    evidence_source TEXT NOT NULL CHECK(evidence_source IN (
        'publisher_course_section', 'programme_cadre_dde', 'publisher_title',
        'publisher_filename', 'publisher_metadata', 'eaquals',
        'assumed_mapping', 'flelex_frequency'
    )),
    scale TEXT NOT NULL,
    label_verbatim TEXT NOT NULL,
    normalized_qc TEXT,
    modality TEXT NOT NULL DEFAULT 'unspecified',
    can_gate INTEGER NOT NULL CHECK(can_gate IN (0, 1)),
    notes TEXT NOT NULL DEFAULT '',
    UNIQUE(subject_type, subject_id, evidence_source, scale, label_verbatim)
);

CREATE TABLE IF NOT EXISTS extraction_runs (
    run_id INTEGER PRIMARY KEY AUTOINCREMENT,
    adapter TEXT NOT NULL,
    adapter_version TEXT NOT NULL,
    batch_id TEXT NOT NULL REFERENCES batches(batch_id),
    tool_versions_json TEXT NOT NULL CHECK(json_valid(tool_versions_json)),
    started_at TEXT NOT NULL,
    finished_at TEXT,
    items_written INTEGER NOT NULL DEFAULT 0,
    queued_for_review INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS content_items (
    item_id TEXT NOT NULL,
    version TEXT NOT NULL CHECK(length(version) = 64),
    batch_id TEXT NOT NULL REFERENCES batches(batch_id),
    source_file_id INTEGER REFERENCES source_files(id),
    source_blob_sha256 TEXT NOT NULL REFERENCES source_blobs(sha256),
    run_id INTEGER NOT NULL REFERENCES extraction_runs(run_id),
    kind TEXT NOT NULL CHECK(kind IN (
        'question', 'cloze', 'multiple_choice', 'multiple_answer', 'short_text',
        'passage', 'transcript', 'audio_clip', 'vocab', 'grammar_note', 'phonetics_pair'
    )),
    skill TEXT NOT NULL,
    resolved_qc_level TEXT,
    locator_json TEXT NOT NULL CHECK(json_valid(locator_json)),
    instructions_fr TEXT NOT NULL DEFAULT '',
    prompt_fr TEXT NOT NULL DEFAULT '',
    body_fr TEXT NOT NULL DEFAULT '',
    options_json TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(options_json)),
    feedback_fr TEXT NOT NULL DEFAULT '',
    origin TEXT NOT NULL CHECK(origin IN (
        'publisher_original', 'publisher_recording', 'deterministic_derivative',
        'human_adaptation', 'ai_draft', 'unknown'
    )),
    extraction_method TEXT NOT NULL CHECK(extraction_method IN (
        'dual_pdf_text', 'single_pdf_text', 'netquiz_js', 'html_dom',
        'h5p_json', 'ccdmd_jeu_json', 'deterministic_derivative',
        'publisher_audio', 'asr', 'tts', 'ai', 'manual_capture'
    )),
    validity TEXT NOT NULL CHECK(validity IN (
        'source_matched', 'key_matched', 'needs_check', 'excluded'
    )),
    assessment_role TEXT NOT NULL DEFAULT 'practice' CHECK(assessment_role IN ('practice', 'holdout')),
    created_at TEXT NOT NULL,
    PRIMARY KEY(item_id, version)
);

CREATE TABLE IF NOT EXISTS answer_keys (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    item_id TEXT NOT NULL,
    item_version TEXT NOT NULL,
    slot_index INTEGER NOT NULL DEFAULT 0,
    accepted_text TEXT NOT NULL,
    normalized_text TEXT NOT NULL,
    evidence_kind TEXT NOT NULL CHECK(evidence_kind IN (
        'publisher_embedded_key', 'publisher_teacher_guide',
        'deterministic_rule', 'human_verified'
    )),
    evidence_locator TEXT NOT NULL,
    source_blob_sha256 TEXT NOT NULL REFERENCES source_blobs(sha256),
    feedback_fr TEXT NOT NULL DEFAULT '',
    FOREIGN KEY(item_id, item_version) REFERENCES content_items(item_id, version) ON DELETE CASCADE,
    UNIQUE(item_id, item_version, slot_index, accepted_text)
);

CREATE TABLE IF NOT EXISTS item_links (
    from_item_id TEXT NOT NULL,
    from_version TEXT NOT NULL,
    to_item_id TEXT NOT NULL,
    to_version TEXT NOT NULL,
    relation TEXT NOT NULL CHECK(relation IN (
        'has_audio', 'has_transcript', 'has_teacher_guide', 'derived_from', 'same_activity'
    )),
    PRIMARY KEY(from_item_id, from_version, to_item_id, to_version, relation),
    FOREIGN KEY(from_item_id, from_version) REFERENCES content_items(item_id, version) ON DELETE CASCADE,
    FOREIGN KEY(to_item_id, to_version) REFERENCES content_items(item_id, version) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS parse_review_queue (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    batch_id TEXT NOT NULL,
    subject_id TEXT NOT NULL,
    reason TEXT NOT NULL,
    locator_json TEXT NOT NULL CHECK(json_valid(locator_json)),
    raw_a TEXT NOT NULL,
    raw_b TEXT NOT NULL DEFAULT '',
    priority_score REAL NOT NULL DEFAULT 0.0,
    status TEXT NOT NULL DEFAULT 'open' CHECK(status IN ('open', 'copy_confirmed', 'rejected', 'superseded')),
    created_at TEXT NOT NULL,
    UNIQUE(batch_id, subject_id, reason)
);

CREATE TABLE IF NOT EXISTS building_blocks (
    block_id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK(kind IN ('lemma', 'expression', 'phoneme', 'grammar')),
    canonical_text TEXT NOT NULL,
    lemma_key TEXT NOT NULL,
    pos TEXT NOT NULL,
    flelex_min_cefr TEXT,
    flelex_total_pm REAL,
    lexical_source TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS block_occurrences (
    block_id TEXT NOT NULL REFERENCES building_blocks(block_id) ON DELETE CASCADE,
    item_id TEXT NOT NULL,
    item_version TEXT NOT NULL,
    surface TEXT NOT NULL,
    morph_features TEXT NOT NULL,
    context_sentence TEXT NOT NULL,
    resolved_qc_level TEXT,
    PRIMARY KEY(block_id, item_id, item_version, surface, context_sentence),
    FOREIGN KEY(item_id, item_version) REFERENCES content_items(item_id, version) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS competencies (
    comp_id TEXT PRIMARY KEY,
    framework TEXT NOT NULL CHECK(framework IN ('programme_cadre', 'meq_fga_dde', 'eaquals')),
    qc_level TEXT,
    cefr_band TEXT,
    modality TEXT NOT NULL,
    kind TEXT NOT NULL,
    title_fr TEXT NOT NULL,
    source_ref TEXT NOT NULL,
    source_sha256 TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS competency_links (
    comp_id TEXT NOT NULL REFERENCES competencies(comp_id) ON DELETE CASCADE,
    item_id TEXT NOT NULL,
    item_version TEXT NOT NULL,
    link_source TEXT NOT NULL CHECK(link_source IN (
        'publisher_explicit', 'deterministic_band_skill', 'human_verified', 'ai_candidate'
    )),
    PRIMARY KEY(comp_id, item_id, item_version, link_source),
    FOREIGN KEY(item_id, item_version) REFERENCES content_items(item_id, version) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_sf_batch ON source_files(batch_id, doc_type);
CREATE INDEX IF NOT EXISTS idx_sf_blob ON source_files(blob_sha256);
CREATE INDEX IF NOT EXISTS idx_claims_subject ON level_claims(subject_type, subject_id);
CREATE INDEX IF NOT EXISTS idx_items_policy ON content_items(validity, origin, assessment_role, resolved_qc_level);
CREATE INDEX IF NOT EXISTS idx_occ_block ON block_occurrences(block_id, resolved_qc_level);
CREATE INDEX IF NOT EXISTS idx_occ_item ON block_occurrences(item_id, item_version);
CREATE INDEX IF NOT EXISTS idx_comp_qc ON competencies(qc_level, framework, modality);

-- Database-level immutability locks: existing content versions can never be
-- hand-edited or deleted; fixes must update the adapter and re-ingest a new version.
CREATE TRIGGER IF NOT EXISTS immutable_source_blobs_update
BEFORE UPDATE ON source_blobs
BEGIN
    SELECT RAISE(ABORT, 'source_blobs is immutable');
END;

CREATE TRIGGER IF NOT EXISTS immutable_source_blobs_delete
BEFORE DELETE ON source_blobs
BEGIN
    SELECT RAISE(ABORT, 'source_blobs is append-only');
END;

CREATE TRIGGER IF NOT EXISTS immutable_content_items_update
BEFORE UPDATE ON content_items
BEGIN
    SELECT RAISE(ABORT, 'content_items is immutable: fix the adapter and re-ingest a new version');
END;

CREATE TRIGGER IF NOT EXISTS immutable_content_items_delete
BEFORE DELETE ON content_items
BEGIN
    SELECT RAISE(ABORT, 'content_items is append-only: supersede via release pointer');
END;

CREATE TRIGGER IF NOT EXISTS immutable_answer_keys_update
BEFORE UPDATE ON answer_keys
BEGIN
    SELECT RAISE(ABORT, 'answer_keys is immutable: fix the adapter and re-ingest a new version');
END;

CREATE TRIGGER IF NOT EXISTS immutable_answer_keys_delete
BEFORE DELETE ON answer_keys
BEGIN
    SELECT RAISE(ABORT, 'answer_keys is append-only');
END;

-- Strict publisher-only eligibility view: enforces zero AI/unknown/holdout/unverified leakage.
CREATE VIEW IF NOT EXISTS strict_eligible_items AS
SELECT ci.*
FROM content_items ci
WHERE ci.assessment_role = 'practice'
  AND ci.origin IN ('publisher_original', 'publisher_recording', 'deterministic_derivative')
  AND (
      (ci.kind IN ('question', 'cloze', 'multiple_choice', 'multiple_answer', 'short_text')
       AND ci.validity = 'key_matched'
       AND EXISTS (
           SELECT 1 FROM answer_keys ak
           WHERE ak.item_id = ci.item_id AND ak.item_version = ci.version
       ))
      OR
      (ci.kind IN ('passage', 'transcript', 'audio_clip', 'vocab', 'grammar_note', 'phonetics_pair')
       AND ci.validity IN ('source_matched', 'key_matched'))
  );
"""


def now_iso() -> str:
    return datetime.now(UTC).isoformat()


def canonical_json(obj: Any) -> str:
    return json.dumps(obj, sort_keys=True, ensure_ascii=False, separators=(",", ":"))


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def normalize_for_copy_check(text: str) -> str:
    """Lossless deterministic normalization for comparing two PDF extractors.
    Never modifies accents, apostrophes, or punctuation."""
    t = unicodedata.normalize("NFC", text).translate(LIGATURE_MAP)
    t = t.replace("\r\n", "\n").replace("\r", "\n")
    lines = [re.sub(r"[ \t]+", " ", ln).strip() for ln in t.split("\n")]
    return "\n".join(ln for ln in lines if ln)


def normalize_french_key(text: str) -> str:
    t = unicodedata.normalize("NFC", text).strip().lower()
    t = t.replace("\u2019", "'").replace("\u2018", "'")
    return re.sub(r"\s+", " ", t)


def strip_html(raw: str) -> str:
    if not raw:
        return ""
    t = re.sub(r"<br\s*/?>", "\n", raw, flags=re.IGNORECASE)
    t = re.sub(r"</p\s*>", "\n", t, flags=re.IGNORECASE)
    t = re.sub(r"<[^>]+>", "", t)
    t = html.unescape(t)
    t = re.sub(r"[ \t]+", " ", t)
    t = re.sub(r"\n{3,}", "\n\n", t)
    return t.strip()


def parse_qc_level(label: str) -> str | None:
    if not label:
        return None
    low = label.strip().lower()
    if low in ("not_stated", "none", "unknown", ""):
        return None
    m = re.search(r"\b(?:qc|niveau|n)\s*[-_:]?\s*(1[0-2]|[1-9])\b", low)
    if m:
        return f"qc{m.group(1)}"
    m2 = re.match(r"^(1[0-2]|[1-9])$", low)
    if m2:
        return f"qc{m2.group(1)}"
    return None


def connect_db(db_path: Path) -> sqlite3.Connection:
    db_path.parent.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(db_path)
    conn.row_factory = sqlite3.Row
    conn.execute("PRAGMA foreign_keys = ON")
    conn.executescript(SCHEMA)
    return conn


def detect_media_type(path: Path, header_ct: str = "") -> str:
    if header_ct:
        return header_ct.split(";")[0].strip().lower()
    ext = path.suffix.lower()
    return {
        ".pdf": "application/pdf",
        ".mp3": "audio/mpeg",
        ".ogg": "audio/ogg",
        ".wav": "audio/wav",
        ".mp4": "video/mp4",
        ".html": "text/html",
        ".htm": "text/html",
        ".js": "application/javascript",
        ".json": "application/json",
        ".docx": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ".pptx": "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        ".zip": "application/zip",
    }.get(ext, "application/octet-stream")


# ---------------------------------------------------------------------------
# Dual independent PDF extraction (Poppler pdftotext + PyMuPDF)
# ---------------------------------------------------------------------------

def _extract_pdftotext(pdf_path: Path) -> list[str] | None:
    try:
        res = subprocess.run(
            ["pdftotext", "-enc", "UTF-8", str(pdf_path), "-"],
            capture_output=True, text=True, timeout=30, check=True,
        )
        pages = res.stdout.split("\x0c")
        if pages and pages[-1] == "":
            pages.pop()
        return pages
    except (OSError, subprocess.SubprocessError):
        return None


def _extract_pymupdf(pdf_path: Path) -> list[str] | None:
    try:
        import pymupdf  # type: ignore
        with pymupdf.open(str(pdf_path)) as doc:
            pages: list[str] = []
            for page in doc:
                # Column-aware block extraction prevents two-column dialogue tables
                # (like MIFI L1/L2 transcripts) from interleaving speakers across lines.
                blocks = [b for b in page.get_text("blocks") if b[6] == 0 and str(b[4]).strip()]
                if not blocks:
                    pages.append("")
                    continue
                mid_x = page.rect.width * 0.5
                narrow = [b for b in blocks if (b[2] - b[0]) < page.rect.width * 0.52]
                left_n = [b for b in narrow if b[2] <= mid_x + 25]
                right_n = [b for b in narrow if b[0] >= mid_x - 25]
                if len(left_n) >= 2 and len(right_n) >= 2:
                    wide = [b for b in blocks if b not in left_n and b not in right_n]
                    ordered = (
                        sorted(wide, key=lambda b: (round(b[1], 1), round(b[0], 1)))
                        + sorted(left_n, key=lambda b: (round(b[1], 1), round(b[0], 1)))
                        + sorted(right_n, key=lambda b: (round(b[1], 1), round(b[0], 1)))
                    )
                    pages.append("\n".join(str(b[4]).strip() for b in ordered))
                else:
                    pages.append(page.get_text("text", sort=True))
            return pages
    except (ImportError, OSError, RuntimeError):
        return None


MIFI_HEADER_RE = re.compile(
    r"^(?:TRANSCRIPTION|COMPRÉHENSION ORALE|COMPRÉHENSION ÉCRITE|Domaine\b.*|Situation\b.*|"
    r"Stade\s+\d.*|Niveau\s+\d.*|Dernière modification\s*:.*|©\s*Gouvernement du Québec.*|"
    r"Page\s+\d+\s+de\s+\d+)\s*$",
    re.IGNORECASE,
)


def strip_mifi_boilerplate(text: str) -> str:
    lines = [ln for ln in text.splitlines() if not MIFI_HEADER_RE.match(ln.strip())]
    return "\n".join(lines).strip()


def pages_match_strict(text_a: str, text_b: str) -> bool:
    """True only when both extractors agree on every token (accents, hyphens,
    apostrophes, punctuation, capitalization). Tolerates only PDF header/footer
    stream reordering and TOC dotted leaders ('.....') when every French word
    and punctuation multiset is 100% identical."""
    na = re.sub(r"\.{3,}", " ", normalize_for_copy_check(text_a))
    nb = re.sub(r"\.{3,}", " ", normalize_for_copy_check(text_b))
    if na == nb:
        return True
    ta = [t for t in na.split() if t != "."]
    tb = [t for t in nb.split() if t != "."]
    return bool(ta) and Counter(ta) == Counter(tb)


def dual_extract_pdf(pdf_path: Path) -> dict[str, Any]:
    """Run two independent PDF text extractors and compare per page.
    Returns 'source_matched' ONLY when both succeed and every token matches
    character-for-character (preserving accents, hyphens, and punctuation)."""
    a = _extract_pdftotext(pdf_path)
    b = _extract_pymupdf(pdf_path)
    if a is None and b is None:
        return {"status": "failed", "method": "single_pdf_text", "pages": [], "mismatches": []}
    if a is not None and b is None:
        return {
            "status": "single_extractor_only",
            "method": "single_pdf_text",
            "pages": [normalize_for_copy_check(p) for p in a],
            "mismatches": [],
        }
    if b is not None and a is None:
        return {
            "status": "single_extractor_only",
            "method": "single_pdf_text",
            "pages": [normalize_for_copy_check(p) for p in b],
            "mismatches": [],
        }
    assert a is not None and b is not None
    n = max(len(a), len(b))
    matched_pages: list[str] = []
    mismatches: list[dict[str, Any]] = []
    for i in range(n):
        pa = normalize_for_copy_check(a[i]) if i < len(a) else ""
        pb = normalize_for_copy_check(b[i]) if i < len(b) else ""
        if pages_match_strict(pa, pb):
            # Prefer PyMuPDF visual reading-order output when exact token multiset agrees
            matched_pages.append(pb)
        else:
            matched_pages.append("")
            mismatches.append({"page": i + 1, "pdftotext": pa, "pymupdf": pb})
    status = "source_matched" if not mismatches and any(matched_pages) else "needs_check"
    return {
        "status": status,
        "method": "dual_pdf_text",
        "pages": matched_pages,
        "mismatches": mismatches,
    }


# ---------------------------------------------------------------------------
# Stage 1: REGISTER inbox batches with anti-poisoning checks
# ---------------------------------------------------------------------------

def register_batch(conn: sqlite3.Connection, batch_dir: Path) -> dict[str, int]:
    batch_id = batch_dir.name
    toml_path = batch_dir / "batch.toml"
    if not toml_path.exists():
        raise ValueError(f"Refused batch {batch_id}: missing batch.toml")
    meta = tomllib.loads(toml_path.read_text(encoding="utf-8"))

    publisher = str(meta.get("publisher", "")).strip()
    if not publisher:
        raise ValueError(f"Refused batch {batch_id}: missing required 'publisher' in batch.toml")
    collected_at = str(meta.get("collected_at") or meta.get("retrieved_at") or "").strip()
    if not collected_at:
        raise ValueError(f"Refused batch {batch_id}: missing 'collected_at'/'retrieved_at'")

    # Detect terms snapshot on disk if terms_sha256 not explicitly set
    terms_sha = str(meta.get("terms_sha256", "")).strip()
    terms_dir = batch_dir / "terms"
    if not terms_sha and terms_dir.is_dir():
        tfiles = sorted(p for p in terms_dir.iterdir() if p.is_file())
        if tfiles:
            terms_sha = sha256_file(tfiles[0])

    notes = str(meta.get("notes", "")).strip()
    assessment_role = "holdout" if "assessment_holdout" in notes.lower() else "practice"
    authorship = str(meta.get("authorship", "publisher")).strip()
    if authorship not in ("publisher", "publisher_recording", "mixed", "unknown"):
        authorship = "publisher"

    url = str(meta.get("url") or (meta.get("source_pages") or [""])[0] or "").strip()
    ts = now_iso()

    conn.execute(
        """INSERT INTO batches(
            batch_id, inbox_path, publisher, work, edition, url, collected_at,
            collector, collector_version, tool, access, rights, terms_url,
            terms_sha256, attribution, authorship, adapter, assessment_role, notes, registered_at
        ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
        ON CONFLICT(batch_id) DO UPDATE SET
            publisher=excluded.publisher, work=excluded.work, edition=excluded.edition,
            url=excluded.url, collected_at=excluded.collected_at, collector=excluded.collector,
            rights=excluded.rights, terms_url=excluded.terms_url, terms_sha256=excluded.terms_sha256,
            attribution=excluded.attribution, authorship=excluded.authorship,
            adapter=excluded.adapter, assessment_role=excluded.assessment_role,
            notes=excluded.notes, registered_at=excluded.registered_at""",
        (
            batch_id, str(batch_dir.relative_to(ROOT)) if batch_dir.is_relative_to(ROOT) else str(batch_dir),
            publisher,
            str(meta.get("work") or meta.get("id") or batch_id),
            str(meta.get("edition") or "not_stated"),
            url, collected_at,
            str(meta.get("collector") or "unknown"),
            str(meta.get("collector_version") or "unknown"),
            str(meta.get("tool") or "unknown"),
            str(meta.get("access") or "unspecified"),
            str(meta.get("rights") or "private_use"),
            str(meta.get("terms_url") or ""),
            terms_sha,
            str(meta.get("attribution") or publisher),
            authorship,
            str(meta.get("adapter") or "generic"),
            assessment_role,
            notes, ts,
        ),
    )

    stats = {"registered": 0, "quarantined": 0, "claims": 0, "conflicts": 0}
    inv_path = batch_dir / "inventory.csv"
    if not inv_path.exists():
        return stats

    with inv_path.open("r", encoding="utf-8", newline="") as f:
        rows = list(csv.DictReader(f))

    for idx, row in enumerate(rows):
        rel = (row.get("file") or row.get("files") or "").strip()
        if not rel or ";" in rel:
            # Take primary path if semicolon-separated
            rel = rel.split(";")[0].strip() if rel else ""
        if not rel:
            continue
        full_path = batch_dir / rel
        ext = Path(rel).suffix.lower()
        src_url = row.get("file_url") or row.get("url") or row.get("source_page") or ""

        # Anti-poisoning gate 1: refuse executable binaries
        if ext in BLOCKED_EXTENSIONS:
            conn.execute(
                """INSERT OR IGNORE INTO quarantine_log
                   (batch_id, rel_path, reason, declared_sha256, actual_sha256, source_url, logged_at)
                   VALUES (?,?,?,?,?,?,?)""",
                (batch_id, rel, f"blocked_executable:{ext}", row.get("sha256", ""), "", src_url, ts),
            )
            stats["quarantined"] += 1
            continue

        # Anti-poisoning gate 2: file must exist and match declared SHA-256
        if not full_path.is_file():
            conn.execute(
                """INSERT OR IGNORE INTO quarantine_log
                   (batch_id, rel_path, reason, declared_sha256, actual_sha256, source_url, logged_at)
                   VALUES (?,?,?,?,?,?,?)""",
                (batch_id, rel, "missing_file_on_disk", row.get("sha256", ""), "", src_url, ts),
            )
            stats["quarantined"] += 1
            continue

        actual_sha = sha256_file(full_path)
        declared_sha = (row.get("sha256") or "").strip().lower()
        if declared_sha and declared_sha != actual_sha:
            conn.execute(
                """INSERT OR IGNORE INTO quarantine_log
                   (batch_id, rel_path, reason, declared_sha256, actual_sha256, source_url, logged_at)
                   VALUES (?,?,?,?,?,?,?)""",
                (batch_id, rel, "sha256_mismatch", declared_sha, actual_sha, src_url, ts),
            )
            stats["quarantined"] += 1
            continue

        size_bytes = full_path.stat().st_size
        media_type = detect_media_type(full_path, row.get("content_type", ""))
        conn.execute(
            """INSERT OR IGNORE INTO source_blobs(sha256, bytes, media_type, first_seen_path, registered_at)
               VALUES (?,?,?,?,?)""",
            (actual_sha, size_bytes, media_type, f"{batch_id}/{rel}", ts),
        )

        item_id = (row.get("item_id") or row.get("lesson_id") or f"{batch_id}:row_{idx}").strip()
        cur = conn.execute(
            """INSERT INTO source_files(
                batch_id, rel_path, blob_sha256, item_id, title_verbatim, doc_type,
                skill, source_page, file_url, final_url, downloaded_at,
                downloaded_at_source, last_modified, etag, content_type,
                publication_date, license_text, candidate_answer_key, answer_status,
                raw_metadata_json
            ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
            ON CONFLICT(batch_id, rel_path) DO UPDATE SET
                blob_sha256=excluded.blob_sha256, item_id=excluded.item_id,
                title_verbatim=excluded.title_verbatim, doc_type=excluded.doc_type,
                skill=excluded.skill, source_page=excluded.source_page,
                file_url=excluded.file_url, final_url=excluded.final_url,
                downloaded_at=excluded.downloaded_at, last_modified=excluded.last_modified,
                etag=excluded.etag, content_type=excluded.content_type,
                candidate_answer_key=excluded.candidate_answer_key,
                answer_status=excluded.answer_status, raw_metadata_json=excluded.raw_metadata_json
            RETURNING id""",
            (
                batch_id, rel, actual_sha, item_id,
                (row.get("title_verbatim") or row.get("title") or Path(rel).name).strip(),
                (row.get("doc_type") or row.get("role") or row.get("activity_type") or "file").strip(),
                (row.get("skill") or "not_stated").strip(),
                (row.get("source_page") or row.get("source_url") or row.get("url") or "").strip(),
                src_url.strip(),
                (row.get("final_url") or src_url).strip(),
                (row.get("downloaded_at") or collected_at).strip(),
                (row.get("downloaded_at_source") or "batch_collected_at").strip(),
                (row.get("last_modified") or "").strip(),
                (row.get("etag") or "").strip(),
                (row.get("content_type") or media_type).strip(),
                (row.get("publication_date") or "not_stated").strip(),
                (row.get("license") or meta.get("rights") or "private_use").strip(),
                (row.get("answer_key") or row.get("candidate_teacher_guide") or row.get("answer_key_location") or "").strip(),
                (row.get("answer_status") or "not_shown").strip(),
                canonical_json(row),
            ),
        )
        sf_id = cur.fetchone()[0]
        stats["registered"] += 1

        # Record multi-evidence level claims (never conflating them)
        c_added, has_conflict = _record_level_claims_for_row(conn, batch_id, sf_id, rel, row, ts)
        stats["claims"] += c_added
        if has_conflict:
            stats["conflicts"] += 1

    return stats


def _record_level_claims_for_row(
    conn: sqlite3.Connection, batch_id: str, sf_id: int, rel: str, row: dict[str, str], ts: str
) -> tuple[int, bool]:
    subject_id = str(sf_id)
    claims: list[tuple[str, str, str, str | None, int]] = []

    # Parse structured level_evidence JSON if present (e.g. MIFI Agir)
    ev_raw = row.get("level_evidence", "").strip()
    if ev_raw.startswith("{"):
        try:
            ev = json.loads(ev_raw)
            for key, src_name in (
                ("course_section", "publisher_course_section"),
                ("resolved_course_section", "publisher_course_section"),
                ("title", "publisher_title"),
                ("filename", "publisher_filename"),
                ("resolved_filename_level", "publisher_filename"),
            ):
                val = str(ev.get(key) or "").strip()
                if val and val not in ("not_stated", "not_checked", "not_in_section1"):
                    claims.append((src_name, "publisher", val, parse_qc_level(val), 1))
        except json.JSONDecodeError:
            pass

    # Fallback: plain level column
    for col in ("level_label_verbatim", "level"):
        val = (row.get(col) or "").strip()
        if val and val not in ("not_stated", "none", ""):
            scale = (row.get("level_scale") or "publisher").strip() or "publisher"
            claims.append(("publisher_metadata", scale, val, parse_qc_level(val), 1))
            break

    # Explicit conflict check among authoritative publisher claims
    pub_qc_vals = {
        qc for src, _, _, qc, can_gate in claims
        if can_gate and qc is not None and src in (
            "publisher_course_section", "publisher_title", "publisher_filename"
        )
    }
    conflict = len(pub_qc_vals) > 1 or (row.get("level_evidence_conflict") == "yes")
    if conflict:
        conn.execute(
            """INSERT OR IGNORE INTO parse_review_queue
               (batch_id, subject_id, reason, locator_json, raw_a, raw_b, priority_score, created_at)
               VALUES (?,?,?,?,?,?,?,?)""",
            (
                batch_id, f"source_file:{sf_id}", "level_evidence_conflict",
                canonical_json({"rel_path": rel}), ev_raw or str(row.get("level", "")),
                canonical_json(sorted(pub_qc_vals)), 10.0, ts,
            ),
        )

    added = 0
    for src_name, scale, lbl, norm_qc, can_gate in claims:
        conn.execute(
            """INSERT OR IGNORE INTO level_claims
               (subject_type, subject_id, evidence_source, scale, label_verbatim, normalized_qc, can_gate)
               VALUES ('source_file',?,?,?,?,?,?)""",
            (subject_id, src_name, scale, lbl, norm_qc, can_gate),
        )
        added += 1
    return added, conflict


def resolve_best_qc_level(conn: sqlite3.Connection, subject_type: str, subject_id: str) -> str | None:
    """Resolve level by fixed precedence; frequency claims are NEVER eligible to gate."""
    rows = conn.execute(
        """SELECT evidence_source, normalized_qc, can_gate FROM level_claims
           WHERE subject_type=? AND subject_id=? AND normalized_qc IS NOT NULL AND can_gate=1""",
        (subject_type, subject_id),
    ).fetchall()
    if not rows:
        return None
    # If publisher sources disagree, return None (blocked in parse_review_queue)
    pub_set = {
        r["normalized_qc"] for r in rows
        if r["evidence_source"] in ("publisher_course_section", "publisher_title", "publisher_filename")
    }
    if len(pub_set) > 1:
        return None
    ranked = sorted(rows, key=lambda r: LEVEL_EVIDENCE_PRECEDENCE.get(r["evidence_source"], 90))
    return ranked[0]["normalized_qc"]


# ---------------------------------------------------------------------------
# Stage 2: DETERMINISTIC ADAPTERS
# ---------------------------------------------------------------------------

def _unescape_js_single(s: str) -> str:
    return (
        s.replace("\\'", "'")
        .replace('\\"', '"')
        .replace("\\n", "\n")
        .replace("\\r", "")
        .replace("\\t", "\t")
        .replace("\\\\", "\\")
    )


def _extract_js_string_args(arg_str: str) -> list[str]:
    """Parse single-quoted JS string literals / booleans / ints from a Netquiz call."""
    out: list[str] = []
    i, n = 0, len(arg_str)
    while i < n:
        while i < n and arg_str[i] in " \t\r\n,":
            i += 1
        if i >= n:
            break
        if arg_str[i] == "'":
            i += 1
            buf = []
            while i < n:
                if arg_str[i] == "\\" and i + 1 < n:
                    buf.append(arg_str[i:i + 2])
                    i += 2
                elif arg_str[i] == "'":
                    i += 1
                    break
                else:
                    buf.append(arg_str[i])
                    i += 1
            out.append(_unescape_js_single("".join(buf)))
        else:
            j = i
            while j < n and arg_str[j] != ",":
                j += 1
            out.append(arg_str[i:j].strip())
            i = j
    return out


def extract_ccdmd_netquiz(conn: sqlite3.Connection, inbox: Path, batch_id: str) -> tuple[int, int]:
    """Deterministic adapter for CCDMD La piqûre du français Netquiz 4 main.js payloads."""
    ts = now_iso()
    cur = conn.execute(
        """INSERT INTO extraction_runs(adapter, adapter_version, batch_id, tool_versions_json, started_at)
           VALUES ('ccdmd_netquiz', '1.0', ?, ?, ?)""",
        (batch_id, canonical_json({"python": sys.version.split()[0]}), ts),
    )
    run_id = cur.lastrowid

    sf_rows = conn.execute(
        "SELECT * FROM source_files WHERE batch_id=? AND rel_path LIKE '%_main.js' ORDER BY rel_path",
        (batch_id,),
    ).fetchall()

    written = 0
    queued = 0
    for sf in sf_rows:
        path = inbox / batch_id / sf["rel_path"]
        if not path.is_file():
            continue
        raw = path.read_bytes().decode("latin-1", "ignore")
        m_qt = re.search(r"gNQ4\.quizTitle\s*=\s*'((?:\\'|[^'])*)';", raw)
        quiz_title = strip_html(_unescape_js_single(m_qt.group(1))) if m_qt else sf["title_verbatim"]

        # Split into pages
        pages = raw.split("page = gNQ4.newPage();")[1:]
        ex_slug = Path(sf["rel_path"]).stem  # e.g. ex_327_main
        for p_idx, pblock in enumerate(pages, start=1):
            m_type = re.search(r"page\.initQuestion(\w+)\((\d*)\);", pblock)
            if not m_type:
                continue
            qtype = m_type.group(1)
            m_pt = re.search(r"page\.title\s*=\s*'((?:\\'|[^'])*)';", pblock)
            m_st = re.search(r"page\.statement\s*=\s*'((?:\\'|[^'])*)';", pblock)
            m_co = re.search(r"page\.consigne\s*=\s*'((?:\\'|[^'])*)';", pblock)

            page_title = strip_html(_unescape_js_single(m_pt.group(1))) if m_pt else ""
            stmt = strip_html(_unescape_js_single(m_st.group(1))) if m_st else ""
            consigne = strip_html(_unescape_js_single(m_co.group(1))) if m_co else ""
            qc_level = parse_qc_level(page_title) or parse_qc_level(quiz_title)

            options: list[str] = []
            answers: list[tuple[int, str, str]] = []  # (slot_index, answer_text, feedback)
            body_text = ""

            if qtype in ("MultipleChoices", "MultipleAnswers"):
                kind = "multiple_choice" if qtype == "MultipleChoices" else "multiple_answer"
                for m_ch in re.finditer(r"page\.question\.addChoice\(([^\n;]+)\);", pblock):
                    args = _extract_js_string_args(m_ch.group(1))
                    if len(args) >= 4:
                        choice_txt = strip_html(args[0])
                        fb_txt = strip_html(args[2])
                        is_good = args[3].lower() == "true"
                        options.append(choice_txt)
                        if is_good and choice_txt:
                            answers.append((0, choice_txt, fb_txt))
            elif qtype == "BlankText":
                kind = "cloze"
                m_bt = re.search(r"page\.question\.mainText\s*=\s*'((?:\\'|[^'])*)';", pblock)
                if m_bt:
                    body_text = strip_html(_unescape_js_single(m_bt.group(1)))
                for m_ga in re.finditer(r"page\.question\.addGoodAnswer\(([^\n;]+)\);", pblock):
                    args = _extract_js_string_args(m_ga.group(1))
                    if len(args) >= 3:
                        ans_txt = strip_html(args[0])
                        fb_txt = strip_html(args[1])
                        slot = int(args[2]) if args[2].isdigit() else 0
                        if ans_txt:
                            answers.append((slot, ans_txt, fb_txt))
            else:
                # Non-text / drag-drop types (Association, Marquage, ImagePart, etc.) -> skip cleanly
                continue

            if not stmt and not body_text:
                continue
            item_id = f"ccdmd:piqure:{ex_slug}:p{p_idx}"
            locator = {"file": sf["rel_path"], "page": p_idx, "netquiz_type": qtype, "quiz_title": quiz_title}
            validity = "key_matched" if answers else "needs_check"
            payload = {
                "item_id": item_id, "kind": kind, "instructions_fr": consigne,
                "prompt_fr": stmt, "body_fr": body_text, "options": options,
                "answers": [a[1] for a in answers], "blob": sf["blob_sha256"],
            }
            version = sha256_bytes(canonical_json(payload).encode("utf-8"))

            conn.execute(
                """INSERT OR IGNORE INTO content_items(
                    item_id, version, batch_id, source_file_id, source_blob_sha256, run_id,
                    kind, skill, resolved_qc_level, locator_json, instructions_fr, prompt_fr,
                    body_fr, options_json, feedback_fr, origin, extraction_method, validity,
                    assessment_role, created_at
                ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
                (
                    item_id, version, batch_id, sf["id"], sf["blob_sha256"], run_id,
                    kind, "grammar,vocab", qc_level, canonical_json(locator),
                    consigne, stmt, body_text, canonical_json(options),
                    " | ".join(a[2] for a in answers if a[2]),
                    "publisher_original", "netquiz_js", validity, "practice", ts,
                ),
            )
            for slot, ans_txt, fb_txt in answers:
                conn.execute(
                    """INSERT OR IGNORE INTO answer_keys(
                        item_id, item_version, slot_index, accepted_text, normalized_text,
                        evidence_kind, evidence_locator, source_blob_sha256, feedback_fr
                    ) VALUES (?,?,?,?,?,?,?,?,?)""",
                    (
                        item_id, version, slot, ans_txt, normalize_french_key(ans_txt),
                        "publisher_embedded_key", f"{sf['rel_path']}#page={p_idx}:slot={slot}",
                        sf["blob_sha256"], fb_txt,
                    ),
                )
            if page_title and qc_level:
                conn.execute(
                    """INSERT OR IGNORE INTO level_claims
                       (subject_type, subject_id, evidence_source, scale, label_verbatim, normalized_qc, can_gate)
                       VALUES ('content_item', ?, 'publisher_title', 'publisher', ?, ?, 1)""",
                    (item_id, page_title, qc_level),
                )
            written += 1

    conn.execute(
        "UPDATE extraction_runs SET finished_at=?, items_written=?, queued_for_review=? WHERE run_id=?",
        (now_iso(), written, queued, run_id),
    )
    return written, queued


def extract_mifi_transcripts(
    conn: sqlite3.Connection, inbox: Path, batch_id: str, qc_filter: str | None = None, limit: int = 0
) -> tuple[int, int]:
    """Dual-PDF extraction for MIFI Agir pour interagir transcripts, linked to
    unmodified publisher audio/video blobs by activity code."""
    ts = now_iso()
    cur = conn.execute(
        """INSERT INTO extraction_runs(adapter, adapter_version, batch_id, tool_versions_json, started_at)
           VALUES ('mifi_agir_transcripts', '1.0', ?, ?, ?)""",
        (batch_id, canonical_json({"pdftotext": True, "pymupdf": _has_pymupdf()}), ts),
    )
    run_id = cur.lastrowid

    # Index publisher media files by activity code stem (e.g. N3_CO_S-01)
    media_rows = conn.execute(
        "SELECT * FROM source_files WHERE batch_id=? AND doc_type IN ('audio','listening_video','video')",
        (batch_id,),
    ).fetchall()
    media_by_code: dict[str, list[sqlite3.Row]] = defaultdict(list)
    for mr in media_rows:
        stem = Path(mr["rel_path"]).stem
        code = re.sub(r"(_Audio|_Media|_Video|_Média).*$", "", stem, flags=re.IGNORECASE).lower()
        media_by_code[code].append(mr)

    tr_rows = conn.execute(
        "SELECT * FROM source_files WHERE batch_id=? AND doc_type='transcript' ORDER BY rel_path",
        (batch_id,),
    ).fetchall()

    written = 0
    queued = 0
    processed = 0
    for sf in tr_rows:
        qc_level = resolve_best_qc_level(conn, "source_file", str(sf["id"]))
        if qc_filter and qc_level != qc_filter:
            continue
        if limit and processed >= limit:
            break
        pdf_path = inbox / batch_id / sf["rel_path"]
        if not pdf_path.is_file():
            continue
        processed += 1
        res = dual_extract_pdf(pdf_path)
        stem = Path(sf["rel_path"]).stem
        code = re.sub(r"(_Trans(?:cription)?|_Script).*$", "", stem, flags=re.IGNORECASE)

        if res["mismatches"]:
            for mm in res["mismatches"]:
                conn.execute(
                    """INSERT OR IGNORE INTO parse_review_queue
                       (batch_id, subject_id, reason, locator_json, raw_a, raw_b, priority_score, created_at)
                       VALUES (?,?,?,?,?,?,?,?)""",
                    (
                        batch_id, f"mifi:agir:{code}:p{mm['page']}", "dual_pdf_extractor_mismatch",
                        canonical_json({"file": sf["rel_path"], "page": mm["page"]}),
                        mm["pdftotext"][:4000], mm["pymupdf"][:4000],
                        10.0 if qc_level == "qc3" else 5.0, ts,
                    ),
                )
                queued += 1

        matched_text = strip_mifi_boilerplate("\n\n".join(p for p in res["pages"] if p).strip())
        if not matched_text:
            continue

        item_id = f"mifi:agir:transcript:{code.lower()}"
        validity = "source_matched" if res["status"] == "source_matched" else "needs_check"
        locator = {"file": sf["rel_path"], "pages": len(res["pages"]), "mismatched_pages": len(res["mismatches"])}
        payload = {"item_id": item_id, "body_fr": matched_text, "blob": sf["blob_sha256"]}
        version = sha256_bytes(canonical_json(payload).encode("utf-8"))

        conn.execute(
            """INSERT OR IGNORE INTO content_items(
                item_id, version, batch_id, source_file_id, source_blob_sha256, run_id,
                kind, skill, resolved_qc_level, locator_json, instructions_fr, prompt_fr,
                body_fr, options_json, feedback_fr, origin, extraction_method, validity,
                assessment_role, created_at
            ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
            (
                item_id, version, batch_id, sf["id"], sf["blob_sha256"], run_id,
                "transcript", sf["skill"] or "CO", qc_level, canonical_json(locator),
                "", sf["title_verbatim"], matched_text, "[]", "",
                "publisher_original", res["method"], validity, "practice", ts,
            ),
        )
        written += 1

        # Link matching unmodified publisher audio/video clips
        for mr in media_by_code.get(code.lower(), []):
            a_id = f"mifi:agir:media:{Path(mr['rel_path']).stem.lower()}"
            a_ver = mr["blob_sha256"]
            conn.execute(
                """INSERT OR IGNORE INTO content_items(
                    item_id, version, batch_id, source_file_id, source_blob_sha256, run_id,
                    kind, skill, resolved_qc_level, locator_json, instructions_fr, prompt_fr,
                    body_fr, options_json, feedback_fr, origin, extraction_method, validity,
                    assessment_role, created_at
                ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
                (
                    a_id, a_ver, batch_id, mr["id"], mr["blob_sha256"], run_id,
                    "audio_clip", mr["skill"] or "CO", qc_level,
                    canonical_json({"file": mr["rel_path"]}),
                    "", mr["title_verbatim"], "", "[]", "",
                    "publisher_recording", "publisher_audio", "source_matched", "practice", ts,
                ),
            )
            conn.execute(
                """INSERT OR IGNORE INTO item_links(from_item_id, from_version, to_item_id, to_version, relation)
                   VALUES (?,?,?,?, 'has_audio')""",
                (item_id, version, a_id, a_ver),
            )
            written += 1

    conn.execute(
        "UPDATE extraction_runs SET finished_at=?, items_written=?, queued_for_review=? WHERE run_id=?",
        (now_iso(), written, queued, run_id),
    )
    return written, queued


def extract_mifi_teacher_guides(
    conn: sqlite3.Connection, inbox: Path, batch_id: str, qc_filter: str | None = "qc3", limit: int = 0
) -> tuple[int, int]:
    """Dual-PDF extraction for MIFI Agir pour interagir teacher guides (_Ens/_Enseignement),
    covering CO, CE, PO, and PE and linking guides back to matching transcripts."""
    ts = now_iso()
    cur = conn.execute(
        """INSERT INTO extraction_runs(adapter, adapter_version, batch_id, tool_versions_json, started_at)
           VALUES ('mifi_teacher_guides', '1.0', ?, ?, ?)""",
        (batch_id, canonical_json({"pdftotext": True, "pymupdf": _has_pymupdf()}), ts),
    )
    run_id = cur.lastrowid

    rows = conn.execute(
        "SELECT * FROM source_files WHERE batch_id=? AND doc_type='teacher_guide' ORDER BY rel_path",
        (batch_id,),
    ).fetchall()
    written = 0
    queued = 0
    processed = 0
    for sf in rows:
        qc_level = resolve_best_qc_level(conn, "source_file", str(sf["id"]))
        if qc_filter and qc_level != qc_filter:
            continue
        if limit and processed >= limit:
            break
        pdf_path = inbox / batch_id / sf["rel_path"]
        if not pdf_path.is_file():
            continue
        processed += 1
        res = dual_extract_pdf(pdf_path)
        stem = Path(sf["rel_path"]).stem
        code = re.sub(r"(_Ens(?:eignement)?)$", "", stem, flags=re.IGNORECASE)
        for mm in res["mismatches"]:
            conn.execute(
                """INSERT OR IGNORE INTO parse_review_queue
                   (batch_id, subject_id, reason, locator_json, raw_a, raw_b, priority_score, created_at)
                   VALUES (?,?,?,?,?,?,?,?)""",
                (
                    batch_id, f"mifi:guide:{code}:p{mm['page']}", "dual_pdf_extractor_mismatch",
                    canonical_json({"file": sf["rel_path"], "page": mm["page"]}),
                    mm["pdftotext"][:4000], mm["pymupdf"][:4000],
                    9.5 if qc_level == "qc3" else 5.0, ts,
                ),
            )
            queued += 1

        # Store every verified page (dual-matched pages) even if 1 layout/table page is queued
        matched_pages = [strip_mifi_boilerplate(p) for p in res["pages"] if p]
        matched_text = "\n\n".join(p for p in matched_pages if p).strip()
        if not matched_text:
            continue

        item_id = f"mifi:agir:guide:{code.lower()}"
        validity = "source_matched" if matched_pages and res["method"] == "dual_pdf_text" else "needs_check"
        locator = {
            "file": sf["rel_path"],
            "total_pages": len(res["pages"]),
            "verified_pages": len(matched_pages),
            "mismatched_pages": len(res["mismatches"]),
        }
        version = sha256_bytes(canonical_json({"item_id": item_id, "body_fr": matched_text, "blob": sf["blob_sha256"]}).encode())
        conn.execute(
            """INSERT OR IGNORE INTO content_items(
                item_id, version, batch_id, source_file_id, source_blob_sha256, run_id,
                kind, skill, resolved_qc_level, locator_json, instructions_fr, prompt_fr,
                body_fr, options_json, feedback_fr, origin, extraction_method, validity,
                assessment_role, created_at
            ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
            (
                item_id, version, batch_id, sf["id"], sf["blob_sha256"], run_id,
                "passage" if sf["skill"] in ("CE", "PE") else "grammar_note",
                sf["skill"] or "CO", qc_level, canonical_json(locator),
                "", sf["title_verbatim"], matched_text, "[]", "",
                "publisher_original", res["method"], validity, "practice", ts,
            ),
        )
        tr = conn.execute(
            "SELECT item_id, version FROM content_items WHERE item_id=? LIMIT 1",
            (f"mifi:agir:transcript:{code.lower()}",),
        ).fetchone()
        if tr:
            conn.execute(
                """INSERT OR IGNORE INTO item_links(from_item_id, from_version, to_item_id, to_version, relation)
                   VALUES (?,?,?,?, 'has_teacher_guide')""",
                (tr["item_id"], tr["version"], item_id, version),
            )
        written += 1

    conn.execute(
        "UPDATE extraction_runs SET finished_at=?, items_written=?, queued_for_review=? WHERE run_id=?",
        (now_iso(), written, queued, run_id),
    )
    return written, queued


def extract_sofad_transcript(conn: sqlite3.Connection, inbox: Path, batch_id: str) -> tuple[int, int]:
    """Dual-PDF extraction for SOFAD LAN-2029-4 publisher recordings transcript."""
    ts = now_iso()
    cur = conn.execute(
        """INSERT INTO extraction_runs(adapter, adapter_version, batch_id, tool_versions_json, started_at)
           VALUES ('sofad_transcript', '1.0', ?, ?, ?)""",
        (batch_id, canonical_json({"pdftotext": True, "pymupdf": _has_pymupdf()}), ts),
    )
    run_id = cur.lastrowid

    sf = conn.execute(
        "SELECT * FROM source_files WHERE batch_id=? AND rel_path LIKE '%Transcription%' LIMIT 1",
        (batch_id,),
    ).fetchone()
    if not sf:
        conn.execute("UPDATE extraction_runs SET finished_at=? WHERE run_id=?", (now_iso(), run_id))
        return 0, 0

    pdf_path = inbox / batch_id / sf["rel_path"]
    res = dual_extract_pdf(pdf_path)
    written = 0
    queued = 0
    for mm in res["mismatches"]:
        conn.execute(
            """INSERT OR IGNORE INTO parse_review_queue
               (batch_id, subject_id, reason, locator_json, raw_a, raw_b, priority_score, created_at)
               VALUES (?,?,?,?,?,?,?,?)""",
            (
                batch_id, f"sofad:lan2029:transcript:p{mm['page']}", "dual_pdf_extractor_mismatch",
                canonical_json({"file": sf["rel_path"], "page": mm["page"]}),
                mm["pdftotext"][:4000], mm["pymupdf"][:4000], 9.0, ts,
            ),
        )
        queued += 1

    for idx, page_txt in enumerate(res["pages"], start=1):
        if not page_txt or len(page_txt) < 40:
            continue
        item_id = f"sofad:lan2029:transcript:p{idx:02d}"
        validity = "source_matched" if res["method"] == "dual_pdf_text" else "needs_check"
        payload = {"item_id": item_id, "body_fr": page_txt, "blob": sf["blob_sha256"]}
        version = sha256_bytes(canonical_json(payload).encode("utf-8"))
        conn.execute(
            """INSERT OR IGNORE INTO content_items(
                item_id, version, batch_id, source_file_id, source_blob_sha256, run_id,
                kind, skill, resolved_qc_level, locator_json, instructions_fr, prompt_fr,
                body_fr, options_json, feedback_fr, origin, extraction_method, validity,
                assessment_role, created_at
            ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
            (
                item_id, version, batch_id, sf["id"], sf["blob_sha256"], run_id,
                "transcript", "CO", "qc2", canonical_json({"file": sf["rel_path"], "page": idx}),
                "", f"SOFAD Connexion 2 (LAN-2029-4) — Transcription p. {idx}",
                page_txt, "[]", "",
                "publisher_original", res["method"], validity, "practice", ts,
            ),
        )
        written += 1

    conn.execute(
        "UPDATE extraction_runs SET finished_at=?, items_written=?, queued_for_review=? WHERE run_id=?",
        (now_iso(), written, queued, run_id),
    )
    return written, queued


def extract_ulaval_phonetics(conn: sqlite3.Connection, inbox: Path, batch_id: str) -> tuple[int, int]:
    """Deterministic adapter for Université Laval authentic Québec phonetics MP3s."""
    ts = now_iso()
    cur = conn.execute(
        """INSERT INTO extraction_runs(adapter, adapter_version, batch_id, tool_versions_json, started_at)
           VALUES ('ulaval_phonetique', '1.0', ?, ?, ?)""",
        (batch_id, canonical_json({"python": sys.version.split()[0]}), ts),
    )
    run_id = cur.lastrowid

    sf_rows = conn.execute(
        "SELECT * FROM source_files WHERE batch_id=? AND doc_type='audio' ORDER BY rel_path",
        (batch_id,),
    ).fetchall()
    written = 0
    for sf in sf_rows:
        stem = Path(sf["rel_path"]).stem
        item_id = f"ulaval:phonetique:audio:{stem.lower()}"
        version = sf["blob_sha256"]
        conn.execute(
            """INSERT OR IGNORE INTO content_items(
                item_id, version, batch_id, source_file_id, source_blob_sha256, run_id,
                kind, skill, resolved_qc_level, locator_json, instructions_fr, prompt_fr,
                body_fr, options_json, feedback_fr, origin, extraction_method, validity,
                assessment_role, created_at
            ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
            (
                item_id, version, batch_id, sf["id"], sf["blob_sha256"], run_id,
                "phonetics_pair", "phonetics", None,
                canonical_json({"file": sf["rel_path"], "source_url": sf["file_url"]}),
                "", sf["title_verbatim"], "", "[]", "",
                "publisher_recording", "publisher_audio", "source_matched", "practice", ts,
            ),
        )
        written += 1

    conn.execute(
        "UPDATE extraction_runs SET finished_at=?, items_written=?, queued_for_review=0 WHERE run_id=?",
        (now_iso(), written, run_id),
    )
    return written, 0


def extract_ccdmd_marqueurs(conn: sqlite3.Connection, inbox: Path, batch_id: str) -> tuple[int, int]:
    """Deterministic adapter for CCDMD Introduction aux marqueurs de relation HTML quizzes."""
    ts = now_iso()
    cur = conn.execute(
        """INSERT INTO extraction_runs(adapter, adapter_version, batch_id, tool_versions_json, started_at)
           VALUES ('ccdmd_marqueurs', '1.0', ?, ?, ?)""",
        (batch_id, canonical_json({"python": sys.version.split()[0]}), ts),
    )
    run_id = cur.lastrowid

    sf_rows = conn.execute(
        "SELECT * FROM source_files WHERE batch_id=? AND rel_path LIKE '%marqueurs_%.html' ORDER BY rel_path",
        (batch_id,),
    ).fetchall()
    written = 0
    for sf in sf_rows:
        path = inbox / batch_id / sf["rel_path"]
        if not path.is_file():
            continue
        raw = path.read_bytes().decode("utf-8", "ignore")
        m_h1 = re.search(r"<h1[^>]*>(.*?)</h1>", raw, re.IGNORECASE | re.DOTALL)
        m_art = re.search(r"<div[^>]+id=['\"]contenu['\"][^>]*>(.*?)</div>\s*</article>", raw, re.IGNORECASE | re.DOTALL)
        if not m_art:
            m_art = re.search(r"<div[^>]+id=['\"]contenu['\"][^>]*>(.*)</article>", raw, re.IGNORECASE | re.DOTALL)
        if not m_art:
            continue
        contenu = m_art.group(1)
        markers = [
            strip_html(m.group(1))
            for m in re.finditer(r"<button[^>]+id=['\"]mot\d+['\"][^>]*>(.*?)</button>", contenu, re.IGNORECASE | re.DOTALL)
        ]
        markers = [mk for mk in markers if mk]
        if not markers:
            continue
        body_fr = strip_html(contenu)
        instructions = strip_html(m_h1.group(1)) if m_h1 else "Repérez tous les marqueurs de relation dans ce texte."
        stem = Path(sf["rel_path"]).stem
        item_id = f"ccdmd:marqueurs:{stem}"
        payload = {"item_id": item_id, "body_fr": body_fr, "markers": markers, "blob": sf["blob_sha256"]}
        version = sha256_bytes(canonical_json(payload).encode("utf-8"))

        conn.execute(
            """INSERT OR IGNORE INTO content_items(
                item_id, version, batch_id, source_file_id, source_blob_sha256, run_id,
                kind, skill, resolved_qc_level, locator_json, instructions_fr, prompt_fr,
                body_fr, options_json, feedback_fr, origin, extraction_method, validity,
                assessment_role, created_at
            ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
            (
                item_id, version, batch_id, sf["id"], sf["blob_sha256"], run_id,
                "multiple_answer", "grammar,discourse", None,
                canonical_json({"file": sf["rel_path"], "marker_count": len(markers)}),
                instructions, sf["title_verbatim"], body_fr, canonical_json(markers), "",
                "publisher_original", "html_dom", "key_matched", "practice", ts,
            ),
        )
        for idx, mk in enumerate(markers):
            conn.execute(
                """INSERT OR IGNORE INTO answer_keys(
                    item_id, item_version, slot_index, accepted_text, normalized_text,
                    evidence_kind, evidence_locator, source_blob_sha256, feedback_fr
                ) VALUES (?,?,?,?,?,?,?,?,?)""",
                (
                    item_id, version, idx, mk, normalize_french_key(mk),
                    "publisher_embedded_key", f"{sf['rel_path']}#mot{idx + 1:03d}",
                    sf["blob_sha256"], "",
                ),
            )
        written += 1

    conn.execute(
        "UPDATE extraction_runs SET finished_at=?, items_written=?, queued_for_review=0 WHERE run_id=?",
        (now_iso(), written, run_id),
    )
    return written, 0


OPEN_ENDED_TEACHER_NOTE_RE = re.compile(
    r"réponses?\s+(?:personnelles?|variées?|libres?|ouvertes?)|au\s+choix|"
    r"à\s+titre\s+d[’']exemples?|selon\s+les?\s+(?:élèves?|apprenants?)|"
    r"plusieurs\s+réponses\s+possibles|exemples?\s+de\s+réponses?",
    re.IGNORECASE,
)


def is_open_ended_teacher_note(text: str) -> bool:
    return bool(OPEN_ENDED_TEACHER_NOTE_RE.search(text))


def assign_deterministic_holdout(item_id: str, qc_level: str | None) -> str:
    """Deterministically reserve ~10% of unseen QC 3 keyed publisher items as permanent
    assessment holdout (never enters daily practice) to defeat Goodhart's Law."""
    if qc_level == "qc3" and int(hashlib.sha256(item_id.encode()).hexdigest()[:4], 16) % 10 == 0:
        return "holdout"
    return "practice"


def extract_francolab_docx_qa(conn: sqlite3.Connection, inbox: Path, batch_id: str) -> tuple[int, int]:
    """Deterministic student-vs-teacher DOCX parser for Francolab teacher fiches.
    Extracts cloze items where TV5 explicitly marks official answers in non-heading bold."""
    ts = now_iso()
    cur = conn.execute(
        """INSERT INTO extraction_runs(adapter, adapter_version, batch_id, tool_versions_json, started_at)
           VALUES ('francolab_docx_qa', '1.0', ?, ?, ?)""",
        (batch_id, canonical_json({"python": sys.version.split()[0]}), ts),
    )
    run_id = cur.lastrowid

    ns = {"w": "http://schemas.openxmlformats.org/wordprocessingml/2006/main"}
    w_val = f"{{{ns['w']}}}val"

    def read_docx_paras(path: Path) -> list[tuple[str, list[tuple[str, bool, str | None]]]]:
        out = []
        with zipfile.ZipFile(path) as zf:
            if "word/document.xml" not in zf.namelist():
                return out
            root = ET.fromstring(zf.read("word/document.xml"))
        for p in root.findall(".//w:p", ns):
            runs: list[tuple[str, bool, str | None]] = []
            for r in p.findall(".//w:r", ns):
                txt = "".join(t.text or "" for t in r.findall(".//w:t", ns))
                if not txt:
                    continue
                rpr = r.find("w:rPr", ns)
                b_el = rpr.find("w:b", ns) if rpr is not None else None
                is_bold = b_el is not None and b_el.get(w_val, "1") not in ("0", "false")
                c_el = rpr.find("w:color", ns) if rpr is not None else None
                color = c_el.get(w_val) if c_el is not None else None
                runs.append((txt, is_bold, color))
            full = "".join(x[0] for x in runs).strip()
            if full:
                out.append((full, runs))
        return out

    tea_rows = conn.execute(
        "SELECT * FROM source_files WHERE batch_id=? AND rel_path LIKE 'files/fiche-enseignant-%.docx' ORDER BY rel_path",
        (batch_id,),
    ).fetchall()
    written = 0
    for sf in tea_rows:
        t_path = inbox / batch_id / sf["rel_path"]
        if not t_path.is_file():
            continue
        slug = Path(sf["rel_path"]).stem.replace("fiche-enseignant-", "", 1)
        stu_path = inbox / batch_id / f"files/fiche-apprenant-{slug}.docx"
        stu_texts = {p[0] for p in read_docx_paras(stu_path)} if stu_path.is_file() else set()
        qc_level = resolve_best_qc_level(conn, "source_file", str(sf["id"]))

        q_idx = 0
        for p_idx, (full, runs) in enumerate(read_docx_paras(t_path), start=1):
            if full in stu_texts or len(full) < 20 or len(full) > 260:
                continue
            low = full.lower()
            if "en caractères gras" in low or "en gras dans les activités" in low or "pistes de correction" in low:
                continue
            # Merge adjacent bold non-navy runs; accept clean single-answer cloze sentences
            # where surrounding non-bold text provides real sentence context.
            bold_spans: list[str] = []
            non_bold_chars = 0
            cur_bold: list[str] = []
            prompt_parts: list[str] = []
            for txt, is_bold, color in runs:
                is_ans_bold = is_bold and (color not in ("000D59", "000d59"))
                if is_ans_bold:
                    cur_bold.append(txt)
                else:
                    if cur_bold:
                        joined = "".join(cur_bold).strip()
                        if joined:
                            bold_spans.append(joined)
                            prompt_parts.append("___")
                        cur_bold = []
                    non_bold_chars += len(txt.strip())
                    prompt_parts.append(txt)
            if cur_bold:
                joined = "".join(cur_bold).strip()
                if joined:
                    bold_spans.append(joined)
                    prompt_parts.append("___")

            # Require real sentence context around 1 clean bold answer (not a bold heading)
            if len(bold_spans) != 1 or non_bold_chars < 15:
                continue
            ans = re.sub(r"\s+", " ", bold_spans[0]).strip(" .;:!?")
            if len(ans) < 2 or len(ans) > 45:
                continue
            if is_open_ended_teacher_note(ans) or is_open_ended_teacher_note(full):
                continue
            prompt_fr = re.sub(r"\s+", " ", "".join(prompt_parts)).strip()
            if "___" not in prompt_fr:
                continue

            q_idx += 1
            item_id = f"francolab:docx_cloze:{slug}:q{q_idx:02d}"
            locator = {
                "file": sf["rel_path"],
                "paragraph": p_idx,
                "student_diff_verified": bool(stu_texts),
            }
            payload = {"item_id": item_id, "prompt_fr": prompt_fr, "answer": ans, "blob": sf["blob_sha256"]}
            version = sha256_bytes(canonical_json(payload).encode())
            conn.execute(
                """INSERT OR IGNORE INTO content_items(
                    item_id, version, batch_id, source_file_id, source_blob_sha256, run_id,
                    kind, skill, resolved_qc_level, locator_json, instructions_fr, prompt_fr,
                    body_fr, options_json, feedback_fr, origin, extraction_method, validity,
                    assessment_role, created_at
                ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
                (
                    item_id, version, batch_id, sf["id"], sf["blob_sha256"], run_id,
                    "cloze", "CE,vocab", qc_level, canonical_json(locator),
                    "Complétez la phrase avec le mot qui convient.", prompt_fr, full, "[]", "",
                    "publisher_original", "html_dom", "key_matched", "practice", ts,
                ),
            )
            conn.execute(
                """INSERT OR IGNORE INTO answer_keys(
                    item_id, item_version, slot_index, accepted_text, normalized_text,
                    evidence_kind, evidence_locator, source_blob_sha256, feedback_fr
                ) VALUES (?,?,0,?,?,'publisher_teacher_guide',?,?, '')""",
                (
                    item_id, version, ans, normalize_french_key(ans),
                    f"{sf['rel_path']}#p={p_idx}", sf["blob_sha256"],
                ),
            )
            written += 1

    conn.execute(
        "UPDATE extraction_runs SET finished_at=?, items_written=?, queued_for_review=0 WHERE run_id=?",
        (now_iso(), written, run_id),
    )
    return written, 0


def extract_mifi_orange_qa(
    conn: sqlite3.Connection, inbox: Path, batch_id: str, qc_filter: str | None = "qc3", limit: int = 0
) -> tuple[int, int]:
    """Deterministic MIFI Agir pour interagir Q&A corrigé extractor.
    Extracts exact publisher answers printed in MIFI orange ink (0xf6861f)
    paired with their preceding black question line (0x231f20), cross-checked
    against the student workbook (_app.pdf) when present."""
    ts = now_iso()
    cur = conn.execute(
        """INSERT INTO extraction_runs(adapter, adapter_version, batch_id, tool_versions_json, started_at)
           VALUES ('mifi_orange_qa', '1.0', ?, ?, ?)""",
        (batch_id, canonical_json({"pymupdf": _has_pymupdf()}), ts),
    )
    run_id = cur.lastrowid

    try:
        import pymupdf  # type: ignore
    except ImportError:
        conn.execute("UPDATE extraction_runs SET finished_at=? WHERE run_id=?", (now_iso(), run_id))
        return 0, 0

    rows = conn.execute(
        "SELECT * FROM source_files WHERE batch_id=? AND doc_type='teacher_guide' ORDER BY rel_path",
        (batch_id,),
    ).fetchall()
    written = 0
    processed = 0
    for sf in rows:
        qc_level = resolve_best_qc_level(conn, "source_file", str(sf["id"]))
        if qc_filter and qc_level != qc_filter:
            continue
        if limit and processed >= limit:
            break
        pdf_path = inbox / batch_id / sf["rel_path"]
        if not pdf_path.is_file():
            continue
        processed += 1
        stem = Path(sf["rel_path"]).stem
        code = re.sub(r"(_Ens(?:eignement)?)$", "", stem, flags=re.IGNORECASE)

        # Cross-check against student workbook if present so answer is verified teacher-only
        stu_text = ""
        for cand_suffix in ("_app.pdf", "_App.pdf", "_Apprentissage.pdf"):
            cand = pdf_path.with_name(code + cand_suffix)
            if cand.is_file():
                with pymupdf.open(str(cand)) as sdoc:
                    stu_text = normalize_french_key(" ".join(p.get_text("text") for p in sdoc))
                break

        q_idx = 0
        with pymupdf.open(str(pdf_path)) as doc:
            for p_no, page in enumerate(doc, start=1):
                lines_data: list[tuple[float, str, bool]] = []
                for blk in page.get_text("dict")["blocks"]:
                    for ln in blk.get("lines", []):
                        y0 = float(ln["bbox"][1])
                        black_parts, orange_parts = [], []
                        for sp in ln.get("spans", []):
                            t = sp["text"].strip()
                            if not t:
                                continue
                            if sp["color"] == 0xF6861F:
                                orange_parts.append(t)
                            elif sp["color"] == 0x231F20:
                                black_parts.append(t)
                        if black_parts:
                            lines_data.append((y0, " ".join(black_parts), False))
                        if orange_parts:
                            lines_data.append((y0, " ".join(orange_parts), True))
                lines_data.sort(key=lambda x: x[0])

                last_question = ""
                for y0, txt, is_orange in lines_data:
                    if not is_orange:
                        if "?" in txt or re.match(r"^(?:\d+[.)]|[a-z][.)])\s+", txt, re.IGNORECASE):
                            last_question = txt
                        continue
                    ans = re.sub(r"\s+", " ", txt).strip()
                    if not last_question or len(ans) < 2 or len(ans) > 160 or len(last_question) < 10:
                        continue
                    # Skip generic single-letter grid labels without full context unless explicit choice
                    if len(ans) <= 2 and ans.lower() not in ("oui", "non"):
                        continue
                    # Skip open-ended discussion prompts / teacher-only example hints
                    if is_open_ended_teacher_note(ans) or is_open_ended_teacher_note(last_question):
                        continue
                    # Verify answer isn't already printed verbatim in student workbook (when available)
                    if stu_text and len(ans) >= 8 and normalize_french_key(ans) in stu_text:
                        continue
                    q_idx += 1
                    item_id = f"mifi:agir:qa:{code.lower()}:p{p_no}_q{q_idx:02d}"
                    role = assign_deterministic_holdout(item_id, qc_level)
                    locator = {
                        "file": sf["rel_path"],
                        "page": p_no,
                        "y": round(y0, 1),
                        "color": "0xf6861f",
                        "student_workbook_checked": bool(stu_text),
                    }
                    payload = {"item_id": item_id, "prompt_fr": last_question, "answer": ans, "blob": sf["blob_sha256"]}
                    version = sha256_bytes(canonical_json(payload).encode())
                    conn.execute(
                        """INSERT OR IGNORE INTO content_items(
                            item_id, version, batch_id, source_file_id, source_blob_sha256, run_id,
                            kind, skill, resolved_qc_level, locator_json, instructions_fr, prompt_fr,
                            body_fr, options_json, feedback_fr, origin, extraction_method, validity,
                            assessment_role, created_at
                        ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
                        (
                            item_id, version, batch_id, sf["id"], sf["blob_sha256"], run_id,
                            "short_text", sf["skill"] or "CO", qc_level, canonical_json(locator),
                            "Répondez à la question selon le document.", last_question, "", "[]", "",
                            "publisher_original", "dual_pdf_text", "key_matched", role, ts,
                        ),
                    )
                    conn.execute(
                        """INSERT OR IGNORE INTO answer_keys(
                            item_id, item_version, slot_index, accepted_text, normalized_text,
                            evidence_kind, evidence_locator, source_blob_sha256, feedback_fr
                        ) VALUES (?,?,0,?,?,'publisher_teacher_guide',?,?, '')""",
                        (
                            item_id, version, ans, normalize_french_key(ans),
                            f"{sf['rel_path']}#page={p_no}:y={round(y0, 1)}", sf["blob_sha256"],
                        ),
                    )
                    last_question = ""
                    written += 1

    conn.execute(
        "UPDATE extraction_runs SET finished_at=?, items_written=?, queued_for_review=0 WHERE run_id=?",
        (now_iso(), written, run_id),
    )
    return written, 0


def extract_francolab(conn: sqlite3.Connection, inbox: Path, batch_id: str) -> tuple[int, int]:
    """Dual-PDF extraction for TV5 Québec Canada Francolab transcripts + teacher-guide links."""
    ts = now_iso()
    cur = conn.execute(
        """INSERT INTO extraction_runs(adapter, adapter_version, batch_id, tool_versions_json, started_at)
           VALUES ('francolab_transcripts', '1.0', ?, ?, ?)""",
        (batch_id, canonical_json({"pdftotext": True, "pymupdf": _has_pymupdf()}), ts),
    )
    run_id = cur.lastrowid

    tr_rows = conn.execute(
        "SELECT * FROM source_files WHERE batch_id=? AND rel_path LIKE 'files/transcription-%.pdf' ORDER BY rel_path",
        (batch_id,),
    ).fetchall()
    written = 0
    queued = 0
    for sf in tr_rows:
        pdf_path = inbox / batch_id / sf["rel_path"]
        if not pdf_path.is_file():
            continue
        res = dual_extract_pdf(pdf_path)
        slug = Path(sf["rel_path"]).stem.replace("transcription-", "", 1)
        qc_level = resolve_best_qc_level(conn, "source_file", str(sf["id"]))
        for mm in res["mismatches"]:
            conn.execute(
                """INSERT OR IGNORE INTO parse_review_queue
                   (batch_id, subject_id, reason, locator_json, raw_a, raw_b, priority_score, created_at)
                   VALUES (?,?,?,?,?,?,?,?)""",
                (
                    batch_id, f"francolab:{slug}:p{mm['page']}", "dual_pdf_extractor_mismatch",
                    canonical_json({"file": sf["rel_path"], "page": mm["page"]}),
                    mm["pdftotext"][:4000], mm["pymupdf"][:4000], 7.0, ts,
                ),
            )
            queued += 1
        matched_text = "\n\n".join(p for p in res["pages"] if p).strip()
        if not matched_text:
            continue
        item_id = f"francolab:transcript:{slug}"
        validity = "source_matched" if res["status"] == "source_matched" else "needs_check"
        version = sha256_bytes(canonical_json({"item_id": item_id, "body_fr": matched_text, "blob": sf["blob_sha256"]}).encode("utf-8"))
        conn.execute(
            """INSERT OR IGNORE INTO content_items(
                item_id, version, batch_id, source_file_id, source_blob_sha256, run_id,
                kind, skill, resolved_qc_level, locator_json, instructions_fr, prompt_fr,
                body_fr, options_json, feedback_fr, origin, extraction_method, validity,
                assessment_role, created_at
            ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
            (
                item_id, version, batch_id, sf["id"], sf["blob_sha256"], run_id,
                "transcript", "CO,CE", qc_level,
                canonical_json({"file": sf["rel_path"], "candidate_teacher_guide": sf["candidate_answer_key"]}),
                "", sf["title_verbatim"], matched_text, "[]", "",
                "publisher_original", res["method"], validity, "practice", ts,
            ),
        )
        written += 1

    conn.execute(
        "UPDATE extraction_runs SET finished_at=?, items_written=?, queued_for_review=? WHERE run_id=?",
        (now_iso(), written, queued, run_id),
    )
    return written, queued


FRANCIUM_QC_RE = re.compile(r"échelle\s+québécoise\s*:\s*(1[0-2]|[1-9])\b|\bniveau\s*(1[0-2]|[1-9])\b", re.IGNORECASE)


def extract_francium(conn: sqlite3.Connection, inbox: Path, batch_id: str, limit: int = 0) -> tuple[int, int]:
    """Dual-PDF extraction for UdeM Francium Fiches and Guides separately (no 2,000-char truncation)."""
    ts = now_iso()
    cur = conn.execute(
        """INSERT INTO extraction_runs(adapter, adapter_version, batch_id, tool_versions_json, started_at)
           VALUES ('francium_pdfs', '1.0', ?, ?, ?)""",
        (batch_id, canonical_json({"pdftotext": True, "pymupdf": _has_pymupdf()}), ts),
    )
    run_id = cur.lastrowid

    rows = conn.execute(
        "SELECT * FROM source_files WHERE batch_id=? AND rel_path LIKE '%.pdf' ORDER BY rel_path",
        (batch_id,),
    ).fetchall()
    written = 0
    queued = 0
    by_slug: dict[str, dict[str, tuple[str, str]]] = defaultdict(dict)
    for idx, sf in enumerate(rows):
        if limit and idx >= limit:
            break
        pdf_path = inbox / batch_id / sf["rel_path"]
        if not pdf_path.is_file():
            continue
        fname = Path(sf["rel_path"]).name
        role = "guide" if "guide" in fname.lower() else "fiche"
        slug = re.sub(r"^[A-C][12][-_](?:Fiche|Guide)[-_]", "", Path(sf["rel_path"]).stem, flags=re.IGNORECASE).lower()
        res = dual_extract_pdf(pdf_path)
        for mm in res["mismatches"]:
            conn.execute(
                """INSERT OR IGNORE INTO parse_review_queue
                   (batch_id, subject_id, reason, locator_json, raw_a, raw_b, priority_score, created_at)
                   VALUES (?,?,?,?,?,?,?,?)""",
                (
                    batch_id, f"francium:{role}:{slug}:p{mm['page']}", "dual_pdf_extractor_mismatch",
                    canonical_json({"file": sf["rel_path"], "page": mm["page"]}),
                    mm["pdftotext"][:4000], mm["pymupdf"][:4000], 6.0, ts,
                ),
            )
            queued += 1
        matched_text = "\n\n".join(p for p in res["pages"] if p).strip()
        if not matched_text:
            continue
        m_qc = FRANCIUM_QC_RE.search(matched_text[:1200])
        qc_level = f"qc{m_qc.group(1) or m_qc.group(2)}" if m_qc else None
        item_id = f"francium:{role}:{slug}"
        kind = "grammar_note" if role == "guide" else "passage"
        validity = "source_matched" if res["status"] == "source_matched" else "needs_check"
        version = sha256_bytes(canonical_json({"item_id": item_id, "body_fr": matched_text, "blob": sf["blob_sha256"]}).encode("utf-8"))
        conn.execute(
            """INSERT OR IGNORE INTO content_items(
                item_id, version, batch_id, source_file_id, source_blob_sha256, run_id,
                kind, skill, resolved_qc_level, locator_json, instructions_fr, prompt_fr,
                body_fr, options_json, feedback_fr, origin, extraction_method, validity,
                assessment_role, created_at
            ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
            (
                item_id, version, batch_id, sf["id"], sf["blob_sha256"], run_id,
                kind, sf["skill"] or "CO,PO,CE,PE", qc_level,
                canonical_json({"file": sf["rel_path"], "role": role, "full_char_count": len(matched_text)}),
                "", sf["title_verbatim"], matched_text, "[]", "",
                "publisher_original", res["method"], validity, "practice", ts,
            ),
        )
        if qc_level:
            conn.execute(
                """INSERT OR IGNORE INTO level_claims
                   (subject_type, subject_id, evidence_source, scale, label_verbatim, normalized_qc, can_gate)
                   VALUES ('content_item', ?, 'publisher_title', 'qc', ?, ?, 1)""",
                (item_id, m_qc.group(0) if m_qc else qc_level, qc_level),
            )
        by_slug[slug][role] = (item_id, version)
        written += 1

    # Link each Francium activity Fiche to its separate pedagogical Guide
    for roles in by_slug.values():
        if "fiche" in roles and "guide" in roles:
            f_id, f_ver = roles["fiche"]
            g_id, g_ver = roles["guide"]
            conn.execute(
                """INSERT OR IGNORE INTO item_links(from_item_id, from_version, to_item_id, to_version, relation)
                   VALUES (?,?,?,?, 'has_teacher_guide')""",
                (f_id, f_ver, g_id, g_ver),
            )

    conn.execute(
        "UPDATE extraction_runs SET finished_at=?, items_written=?, queued_for_review=? WHERE run_id=?",
        (now_iso(), written, queued, run_id),
    )
    return written, queued


def extract_ccdmd_jeu_json(conn: sqlite3.Connection, inbox: Path, batch_id: str) -> tuple[int, int]:
    """Deterministic extractor for CCDMD Québec Vite jeux JSON payloads
    (Prononciation: 140 items + linked Québec audio MP3s; Expressions usuelles: 100 items)."""
    ts = now_iso()
    cur = conn.execute(
        """INSERT INTO extraction_runs(adapter, adapter_version, batch_id, tool_versions_json, started_at)
           VALUES ('ccdmd_jeu_json', '1.0', ?, '{}', ?)""",
        (batch_id, ts),
    )
    run_id = cur.lastrowid

    json_rows = conn.execute(
        "SELECT * FROM source_files WHERE batch_id=? AND rel_path LIKE '%.json' ORDER BY rel_path",
        (batch_id,),
    ).fetchall()
    audio_by_name: dict[str, sqlite3.Row] = {
        Path(r["rel_path"]).name: r
        for r in conn.execute(
            "SELECT * FROM source_files WHERE batch_id=? AND rel_path LIKE '%.mp3'",
            (batch_id,),
        ).fetchall()
    }

    written = 0
    queued = 0
    is_pron = "prononciation" in batch_id.lower()
    skill = "CO,PO" if is_pron else "CE"
    default_instr = (
        "Choisissez la prononciation correcte du mot mis en évidence."
        if is_pron
        else "Choisissez la signification correcte de l’expression mise en évidence."
    )

    for sf in json_rows:
        p = inbox / batch_id / sf["rel_path"]
        if not p.is_file():
            continue
        data = json.loads(p.read_text(encoding="utf-8"))
        for mod in data.get("modules", []):
            mod_name = str(mod.get("nom") or "a")
            for q in mod.get("questions", []):
                qid = str(q.get("id") or "")
                raw_phrase = str(q.get("phrase") or "")
                phrase_marked = re.sub(
                    r"<span[^>]*>(.*?)</span>",
                    r"« \1 »",
                    raw_phrase,
                    flags=re.IGNORECASE | re.DOTALL,
                )
                prompt = strip_html(phrase_marked)
                options: list[str] = []
                for idx in (1, 2, 3, 4):
                    opt = strip_html(str(q.get(f"choix{idx}") or ""))
                    if opt:
                        options.append(opt)
                rep_raw = str(q.get("reponse") or "").strip()
                rep_indices = [int(ch) for ch in rep_raw if ch.isdigit() and 1 <= int(ch) <= len(options)]
                remarque = strip_html(str(q.get("remarque") or ""))
                if not prompt or not options or not rep_indices:
                    conn.execute(
                        """INSERT OR IGNORE INTO parse_review_queue
                           (batch_id, subject_id, reason, locator_json, raw_a, raw_b, priority_score, created_at)
                           VALUES (?,?,?,?,?,?,?,?)""",
                        (
                            batch_id, f"ccdmd_jeu:{batch_id}:{qid}", "missing_prompt_or_key",
                            canonical_json({"file": sf["rel_path"], "module": mod_name, "id": qid}),
                            canonical_json(q)[:2000], "", 5.0, ts,
                        ),
                    )
                    queued += 1
                    continue

                item_id = f"ccdmd_jeu:{'pron' if is_pron else 'expr'}:{qid}"
                version = sha256_bytes(
                    canonical_json({
                        "item_id": item_id, "prompt": prompt, "options": options,
                        "rep": rep_raw, "blob": sf["blob_sha256"],
                    }).encode("utf-8")
                )
                conn.execute(
                    """INSERT OR IGNORE INTO content_items(
                        item_id, version, batch_id, source_file_id, source_blob_sha256, run_id,
                        kind, skill, resolved_qc_level, locator_json, instructions_fr, prompt_fr,
                        body_fr, options_json, feedback_fr, origin, extraction_method, validity,
                        assessment_role, created_at
                    ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
                    (
                        item_id, version, batch_id, sf["id"], sf["blob_sha256"], run_id,
                        "multiple_choice", skill, None,
                        canonical_json({"file": sf["rel_path"], "module": mod_name, "question_id": qid}),
                        default_instr, prompt, "", canonical_json(options), remarque,
                        "publisher_original", "ccdmd_jeu_json", "key_matched", "practice", ts,
                    ),
                )
                for r_idx in rep_indices:
                    acc = options[r_idx - 1]
                    conn.execute(
                        """INSERT OR IGNORE INTO answer_keys
                           (item_id, item_version, slot_index, accepted_text, normalized_text,
                            evidence_kind, evidence_locator, source_blob_sha256, feedback_fr)
                           VALUES (?,?,0,?,?,'publisher_embedded_key',?,?,?)""",
                        (
                            item_id, version, acc, normalize_french_key(acc),
                            f"{sf['rel_path']}#{qid}:choix{r_idx}", sf["blob_sha256"], remarque,
                        ),
                    )
                written += 1

                son = str(q.get("son") or "").strip()
                if is_pron and son:
                    for r_idx in rep_indices:
                        mp3_name = f"{son}_{r_idx}.mp3"
                        asf = audio_by_name.get(mp3_name)
                        if not asf:
                            continue
                        a_item_id = f"ccdmd_pron:audio:{qid}:v{r_idx}"
                        a_ver = sha256_bytes(
                            canonical_json({"item_id": a_item_id, "blob": asf["blob_sha256"]}).encode("utf-8")
                        )
                        conn.execute(
                            """INSERT OR IGNORE INTO content_items(
                                item_id, version, batch_id, source_file_id, source_blob_sha256, run_id,
                                kind, skill, resolved_qc_level, locator_json, instructions_fr, prompt_fr,
                                body_fr, options_json, feedback_fr, origin, extraction_method, validity,
                                assessment_role, created_at
                            ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
                            (
                                a_item_id, a_ver, batch_id, asf["id"], asf["blob_sha256"], run_id,
                                "phonetics_pair", "CO,PO", None,
                                canonical_json({"file": asf["rel_path"], "question_id": qid, "choice_index": r_idx}),
                                "Écoutez la prononciation québécoise et répétez à voix haute.",
                                f"{options[r_idx - 1]} — {prompt}", remarque, "[]", "",
                                "publisher_recording", "publisher_audio", "source_matched", "practice", ts,
                            ),
                        )
                        conn.execute(
                            """INSERT OR IGNORE INTO item_links
                               (from_item_id, from_version, to_item_id, to_version, relation)
                               VALUES (?,?,?,?, 'has_audio')""",
                            (item_id, version, a_item_id, a_ver),
                        )
                        written += 1

    conn.execute(
        "UPDATE extraction_runs SET finished_at=?, items_written=?, queued_for_review=? WHERE run_id=?",
        (now_iso(), written, queued, run_id),
    )
    return written, queued


def extract_oqlf_vitrine(conn: sqlite3.Connection, inbox: Path, batch_id: str, limit: int = 0) -> tuple[int, int]:
    """Dual-PDF extractor for OQLF Vitrine linguistique grammar capsules, solutions,
    and Québec French reference guides (zero LLM tokens)."""
    ts = now_iso()
    cur = conn.execute(
        """INSERT INTO extraction_runs(adapter, adapter_version, batch_id, tool_versions_json, started_at)
           VALUES ('oqlf_vitrine', '1.0', ?, ?, ?)""",
        (batch_id, canonical_json({"pdftotext": True, "pymupdf": _has_pymupdf()}), ts),
    )
    run_id = cur.lastrowid

    rows = conn.execute(
        "SELECT * FROM source_files WHERE batch_id=? AND rel_path LIKE '%.pdf' ORDER BY rel_path",
        (batch_id,),
    ).fetchall()
    written = 0
    queued = 0
    for idx, sf in enumerate(rows):
        if limit and idx >= limit:
            break
        pdf_path = inbox / batch_id / sf["rel_path"]
        if not pdf_path.is_file():
            continue
        # Focus on OQLF grammar capsules, ateliers/solutions, and concise Québec usage guides
        # (skip huge multi-page technical/medical dictionaries like oncology/surgery/geomatics).
        fname_l = pdf_path.name.lower()
        if not any(
            k in fname_l
            for k in (
                "capsule", "atelier", "solution", "redaction", "rediger",
                "lettres", "affichage", "affiche", "infographie", "info_",
            )
        ):
            continue
        res = dual_extract_pdf(pdf_path)
        for mm in res["mismatches"]:
            conn.execute(
                """INSERT OR IGNORE INTO parse_review_queue
                   (batch_id, subject_id, reason, locator_json, raw_a, raw_b, priority_score, created_at)
                   VALUES (?,?,?,?,?,?,?,?)""",
                (
                    batch_id, f"oqlf:{Path(sf['rel_path']).stem}:p{mm['page']}", "dual_pdf_extractor_mismatch",
                    canonical_json({"file": sf["rel_path"], "page": mm["page"]}),
                    mm["pdftotext"][:4000], mm["pymupdf"][:4000], 4.0, ts,
                ),
            )
            queued += 1
        matched_text = "\n\n".join(p for p in res["pages"] if p).strip()
        if not matched_text:
            continue
        slug = re.sub(r"[^a-z0-9_-]+", "_", Path(sf["rel_path"]).stem.lower()).strip("_")
        item_id = f"oqlf:note:{slug}"
        validity = "source_matched" if res["status"] == "source_matched" else "needs_check"
        version = sha256_bytes(
            canonical_json({"item_id": item_id, "body_fr": matched_text, "blob": sf["blob_sha256"]}).encode("utf-8")
        )
        conn.execute(
            """INSERT OR IGNORE INTO content_items(
                item_id, version, batch_id, source_file_id, source_blob_sha256, run_id,
                kind, skill, resolved_qc_level, locator_json, instructions_fr, prompt_fr,
                body_fr, options_json, feedback_fr, origin, extraction_method, validity,
                assessment_role, created_at
            ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
            (
                item_id, version, batch_id, sf["id"], sf["blob_sha256"], run_id,
                "grammar_note", "CE,PE", None,
                canonical_json({"file": sf["rel_path"], "pages": len(res["pages"])}),
                "", sf["title_verbatim"], matched_text, "[]", "",
                "publisher_original", res["method"], validity, "practice", ts,
            ),
        )
        written += 1

    conn.execute(
        "UPDATE extraction_runs SET finished_at=?, items_written=?, queued_for_review=? WHERE run_id=?",
        (now_iso(), written, queued, run_id),
    )
    return written, queued


def extract_mifi_cours_publics(conn: sqlite3.Connection, inbox: Path, batch_id: str, limit: int = 0) -> tuple[int, int]:
    """Dual-PDF extractor for MIFI Cours publics transcripts, workplace French auto-learning
    corrigés, and the official Échelle québécoise presentation."""
    ts = now_iso()
    cur = conn.execute(
        """INSERT INTO extraction_runs(adapter, adapter_version, batch_id, tool_versions_json, started_at)
           VALUES ('mifi_cours_publics', '1.0', ?, ?, ?)""",
        (batch_id, canonical_json({"pdftotext": True, "pymupdf": _has_pymupdf()}), ts),
    )
    run_id = cur.lastrowid

    rows = conn.execute(
        """SELECT * FROM source_files
           WHERE batch_id=? AND lower(rel_path) LIKE '%.pdf'
             AND (
               lower(rel_path) LIKE '%transcrip%'
               OR lower(rel_path) LIKE '%autoapprentissage%'
               OR lower(rel_path) LIKE '%cahier_prof_corrige%'
               OR lower(rel_path) LIKE '%test-classement%'
             )
           ORDER BY rel_path""",
        (batch_id,),
    ).fetchall()
    written = 0
    queued = 0
    for idx, sf in enumerate(rows):
        if limit and idx >= limit:
            break
        pdf_path = inbox / batch_id / sf["rel_path"]
        if not pdf_path.is_file():
            continue
        res = dual_extract_pdf(pdf_path)
        for mm in res["mismatches"]:
            conn.execute(
                """INSERT OR IGNORE INTO parse_review_queue
                   (batch_id, subject_id, reason, locator_json, raw_a, raw_b, priority_score, created_at)
                   VALUES (?,?,?,?,?,?,?,?)""",
                (
                    batch_id, f"mifi_cp:{Path(sf['rel_path']).stem}:p{mm['page']}", "dual_pdf_extractor_mismatch",
                    canonical_json({"file": sf["rel_path"], "page": mm["page"]}),
                    mm["pdftotext"][:4000], mm["pymupdf"][:4000], 5.0, ts,
                ),
            )
            queued += 1
        matched_text = "\n\n".join(p for p in res["pages"] if p).strip()
        if not matched_text:
            continue
        rl = sf["rel_path"].lower()
        kind = "transcript" if "transcrip" in rl else ("grammar_note" if "echelle" in rl or "autoapprentissage" in rl else "passage")
        slug = re.sub(r"[^a-z0-9_-]+", "_", Path(sf["rel_path"]).stem.lower()).strip("_")
        item_id = f"mifi_cp:{kind}:{slug}"
        qc_level = resolve_best_qc_level(conn, "source_file", str(sf["id"]))
        validity = "source_matched" if res["status"] == "source_matched" else "needs_check"
        version = sha256_bytes(
            canonical_json({"item_id": item_id, "body_fr": matched_text, "blob": sf["blob_sha256"]}).encode("utf-8")
        )
        conn.execute(
            """INSERT OR IGNORE INTO content_items(
                item_id, version, batch_id, source_file_id, source_blob_sha256, run_id,
                kind, skill, resolved_qc_level, locator_json, instructions_fr, prompt_fr,
                body_fr, options_json, feedback_fr, origin, extraction_method, validity,
                assessment_role, created_at
            ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
            (
                item_id, version, batch_id, sf["id"], sf["blob_sha256"], run_id,
                kind, sf["skill"] or "CO,CE", qc_level,
                canonical_json({"file": sf["rel_path"], "pages": len(res["pages"])}),
                "", sf["title_verbatim"], matched_text, "[]", "",
                "publisher_original", res["method"], validity, "practice", ts,
            ),
        )
        written += 1

    conn.execute(
        "UPDATE extraction_runs SET finished_at=?, items_written=?, queued_for_review=? WHERE run_id=?",
        (now_iso(), written, queued, run_id),
    )
    return written, queued


SUBJECT_PRONOUN_PERSON: dict[str, tuple[str, str]] = {
    "je": ("firstPerson", "singular"),
    "j'": ("firstPerson", "singular"),
    "tu": ("secondPerson", "singular"),
    "il": ("thirdPerson", "singular"),
    "elle": ("thirdPerson", "singular"),
    "on": ("thirdPerson", "singular"),
    "nous": ("firstPerson", "plural"),
    "vous": ("secondPerson", "plural"),
    "ils": ("thirdPerson", "plural"),
    "elles": ("thirdPerson", "plural"),
}

TENSE_LABEL_FR: dict[tuple[str, str], str] = {
    ("indicative", "present"): "présent de l’indicatif",
    ("indicative", "imperfect"): "imparfait",
    ("indicative", "future"): "futur simple",
    ("conditional", "present"): "conditionnel présent",
}

SUBJECT_VERB_RE = re.compile(
    r"\b(j'|je|tu|il|elle|on|nous|vous|ils|elles)\s*([a-zà-öø-ÿœæ]{4,})\b",
    re.IGNORECASE,
)


def generate_deterministic_derivatives(
    conn: sqlite3.Connection,
    lexical_db: Path,
    qc_levels: tuple[str, ...] = ("qc2", "qc3", "qc4"),
    max_per_lemma: int = 4,
    max_total: int = 180,
) -> dict[str, int]:
    """Build-time deterministic derivative generator:
    Creates explicitly labeled `origin = 'deterministic_derivative'` morphological verb
    cloze exercises from `source_matched` publisher_original MIFI dialogues ONLY when
    Morphalou guarantees triple uniqueness (single lemma, single tense/mood for that
    person/number, single surface spelling). Zero AI invention."""
    if not lexical_db.is_file():
        raise FileNotFoundError(f"Lexical inventory not found: {lexical_db}")

    lex = sqlite3.connect(f"file:{lexical_db}?mode=ro", uri=True)
    lex.row_factory = sqlite3.Row

    surf_pn_to_analyses: dict[tuple[str, str, str], set[tuple[str, str, str]]] = defaultdict(set)
    paradigm_to_surfs: dict[tuple[str, str, str, str, str], set[str]] = defaultdict(set)
    surf_all_lemmas: dict[tuple[str, str, str], set[str]] = defaultdict(set)

    for r in lex.execute(
        """SELECT e.lemma, f.surface, f.surface_key, f.features
           FROM forms f JOIN entries e ON e.id = f.entry_id
           WHERE e.pos = 'verb'"""
    ):
        try:
            feats = json.loads(r["features"])
        except json.JSONDecodeError:
            continue
        moods = feats.get("grammaticalMood") or []
        tenses = feats.get("grammaticalTense") or []
        persons = feats.get("grammaticalPerson") or []
        numbers = feats.get("grammaticalNumber") or []
        sk = r["surface_key"]
        surf = r["surface"]
        lemma = r["lemma"]
        for p in persons:
            for n in numbers:
                surf_all_lemmas[(sk, p, n)].add(lemma)
                for m in moods:
                    for t in tenses:
                        if (m, t) in TENSE_LABEL_FR:
                            surf_pn_to_analyses[(sk, p, n)].add((lemma, m, t))
                            paradigm_to_surfs[(lemma, m, t, p, n)].add(surf.lower())
    lex.close()

    placeholders = ",".join("?" for _ in qc_levels)
    parents = conn.execute(
        f"""SELECT item_id, version, batch_id, source_file_id, source_blob_sha256,
                   resolved_qc_level, body_fr
            FROM strict_eligible_items
            WHERE origin = 'publisher_original'
              AND validity = 'source_matched'
              AND kind IN ('transcript', 'passage')
              AND resolved_qc_level IN ({placeholders})
            ORDER BY resolved_qc_level, item_id""",
        qc_levels,
    ).fetchall()

    ts = now_iso()
    run_by_batch: dict[str, int] = {}
    lemma_counts: Counter[str] = Counter()
    seen_prompts: set[str] = set()
    written = 0
    skipped_ambiguous = 0

    for parent in parents:
        if written >= max_total:
            break
        bid = parent["batch_id"]
        if bid not in run_by_batch:
            cur = conn.execute(
                """INSERT INTO extraction_runs(adapter, adapter_version, batch_id, tool_versions_json, started_at)
                   VALUES ('deterministic_verb_cloze', '1.0', ?, '{}', ?)""",
                (bid, ts),
            )
            run_by_batch[bid] = cur.lastrowid
        run_id = run_by_batch[bid]

        # Rejoin wrapped PDF lines inside each paragraph so sentences never start mid-clause
        paragraphs = re.split(r"\n\s*\n+", parent["body_fr"] or "")
        for para in paragraphs:
            joined = re.sub(r"\s+", " ", para).strip()
            for sent in SENTENCE_SPLIT_RE.split(joined):
                if written >= max_total:
                    break
                sent = sent.strip()
                # Require a complete standalone sentence starting with an uppercase letter
                # (reject lowercase fragments, speaker tags, and numbered exercise headings)
                if len(sent) < 24 or len(sent) > 160 or ":" in sent[:28]:
                    continue
                if not sent[0].isupper() or re.match(r"^(?:[A-Za-z0-9]{1,2}[.)]\s)", sent):
                    continue
                words = sent.split()
                if len(words) < 5 or len(words) > 22:
                    continue
                if not sent.endswith((".", "?", "!")):
                    continue

                for m in SUBJECT_VERB_RE.finditer(sent):
                    pron = m.group(1).lower()
                    if not pron.endswith("'") and m.start(2) == m.end(1):
                        continue
                    verb_surface = m.group(2)
                    person, number = SUBJECT_PRONOUN_PERSON[pron]
                    sk = normalize_french_key(verb_surface)
                    if len(surf_all_lemmas.get((sk, person, number), ())) != 1:
                        skipped_ambiguous += 1
                        continue
                    analyses = surf_pn_to_analyses.get((sk, person, number), set())
                    if len(analyses) != 1:
                        skipped_ambiguous += 1
                        continue
                    lemma, mood, tense = next(iter(analyses))
                    if len(paradigm_to_surfs.get((lemma, mood, tense, person, number), ())) != 1:
                        skipped_ambiguous += 1
                        continue
                    if lemma_counts[lemma] >= max_per_lemma:
                        continue
                    occ = re.findall(rf"\b{re.escape(verb_surface)}\b", sent)
                    if len(occ) != 1:
                        continue

                    tense_label = TENSE_LABEL_FR[(mood, tense)]
                    cloze_prompt = (
                        sent[: m.start(2)]
                        + f"_____ ({lemma}, {tense_label})"
                        + sent[m.end(2) :]
                    )
                    if cloze_prompt in seen_prompts:
                        continue
                    seen_prompts.add(cloze_prompt)

                    digest = sha256_bytes(f"{parent['item_id']}|{cloze_prompt}".encode())[:12]
                    item_id = f"deriv:verb_cloze:{parent['resolved_qc_level']}:{digest}"
                    version = sha256_bytes(
                        canonical_json({
                            "item_id": item_id, "prompt": cloze_prompt,
                            "answer": verb_surface, "parent": parent["version"],
                        }).encode("utf-8")
                    )
                    conn.execute(
                        """INSERT OR IGNORE INTO content_items(
                            item_id, version, batch_id, source_file_id, source_blob_sha256, run_id,
                            kind, skill, resolved_qc_level, locator_json, instructions_fr, prompt_fr,
                            body_fr, options_json, feedback_fr, origin, extraction_method, validity,
                            assessment_role, created_at
                        ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
                        (
                            item_id, version, bid, parent["source_file_id"], parent["source_blob_sha256"], run_id,
                            "cloze", "PE", parent["resolved_qc_level"],
                            canonical_json({
                                "derived_from": parent["item_id"],
                                "lemma": lemma, "mood": mood, "tense": tense,
                                "person": person, "number": number,
                            }),
                            "Conjuguez le verbe entre parenthèses au temps demandé (dérivé mécaniquement d’un dialogue vérifié).",
                            cloze_prompt, "", "[]",
                            f"Forme attestée dans le dialogue source : « {sent} »",
                            "deterministic_derivative", "deterministic_derivative", "key_matched",
                            "practice", ts,
                        ),
                    )
                    conn.execute(
                        """INSERT OR IGNORE INTO answer_keys
                           (item_id, item_version, slot_index, accepted_text, normalized_text,
                            evidence_kind, evidence_locator, source_blob_sha256, feedback_fr)
                           VALUES (?,?,0,?,?,'deterministic_rule',?,?,?)""",
                        (
                            item_id, version, verb_surface, normalize_french_key(verb_surface),
                            f"morphalou:{lemma}:{mood}:{tense}:{person}:{number}",
                            parent["source_blob_sha256"],
                            f"Phrase originale vérifiée : {sent}",
                        ),
                    )
                    conn.execute(
                        """INSERT OR IGNORE INTO item_links
                           (from_item_id, from_version, to_item_id, to_version, relation)
                           VALUES (?,?,?,?, 'derived_from')""",
                        (item_id, version, parent["item_id"], parent["version"]),
                    )
                    lemma_counts[lemma] += 1
                    written += 1
                    break

    for rid in run_by_batch.values():
        conn.execute(
            "UPDATE extraction_runs SET finished_at=?, items_written=? WHERE run_id=?",
            (now_iso(), written, rid),
        )
    return {"written": written, "skipped_ambiguous": skipped_ambiguous, "unique_lemmas": len(lemma_counts)}


def _normalize_fel_title(s: str) -> str:
    s = unicodedata.normalize("NFC", s).replace("\u2009", " ").replace("\u00a0", " ")
    return re.sub(r"\s+", " ", s).strip().lower()


def extract_sofad_fel_grammaire(conn: sqlite3.Connection, inbox: Path, batch_id: str) -> tuple[int, int]:
    """Deterministic extractor for SOFAD / Francisation Québec 'Grammaire simplifiée'
    interactive workbooks (Niveaux 1-3):
      1) Grammar lesson pages ('Comprendre') -> dual-PDF verified `grammar_note` items.
      2) Paired EXERCICE + Solution pages -> emerald-green (0x3d8154) publisher answers
         plus ComboBox widget choices -> `key_matched` publisher_original exercises."""
    ts = now_iso()
    cur = conn.execute(
        """INSERT INTO extraction_runs(adapter, adapter_version, batch_id, tool_versions_json, started_at)
           VALUES ('sofad_fel_grammaire', '1.0', ?, ?, ?)""",
        (batch_id, canonical_json({"pdftotext": True, "pymupdf": _has_pymupdf()}), ts),
    )
    run_id = cur.lastrowid
    if not _has_pymupdf():
        return 0, 0
    import pymupdf  # type: ignore

    rows = conn.execute(
        """SELECT * FROM source_files
           WHERE batch_id=? AND rel_path LIKE 'files/Grammaire_simplifiee_%.pdf'
             AND rel_path NOT LIKE '%_Solutions.pdf'
           ORDER BY rel_path""",
        (batch_id,),
    ).fetchall()

    written = 0
    queued = 0
    GREEN_INK = 0x3D8154

    for sf in rows:
        pdf_path = inbox / batch_id / sf["rel_path"]
        if not pdf_path.is_file():
            continue
        m_lvl = re.search(r"Grammaire_simplifiee_(\d)", pdf_path.name)
        qc_level = f"qc{m_lvl.group(1)}" if m_lvl else resolve_best_qc_level(conn, "source_file", str(sf["id"]))
        lvl_tag = qc_level or "qc"

        doc = pymupdf.open(pdf_path)
        ex_pages: dict[str, tuple[int, str, list[tuple[float, list[str]]], dict[int, str]]] = {}
        sol_pages: dict[str, int] = {}
        first_ex_idx = len(doc)

        for idx, page in enumerate(doc):
            txt = page.get_text()
            m_ex = re.search(r"EXERCICE\s+([^\n]+)", txt)
            if m_ex and "Solution" in txt:
                sol_pages[_normalize_fel_title(m_ex.group(1))] = idx
            elif m_ex and "Voir la solution" in txt:
                first_ex_idx = min(first_ex_idx, idx)
                title_clean = re.sub(r"\s+", " ", m_ex.group(1).replace("\u2009", " ").replace("\u00a0", " ")).strip()
                # Extract instruction line (first non-empty line after EXERCICE title)
                lines = [ln.strip() for ln in txt.splitlines() if ln.strip()]
                instr = ""
                for li, ln in enumerate(lines):
                    if ln.startswith("EXERCICE"):
                        for nxt in lines[li + 1 : li + 5]:
                            if nxt.startswith(("1.", "Exemple", "Voir la solution", "Table des")):
                                break
                            if len(nxt) >= 12 and not nxt.startswith("©"):
                                instr = nxt
                                break
                        break
                # Collect ComboBox choices with vertical position
                combos: list[tuple[float, list[str]]] = []
                for w in list(page.widgets() or []):
                    vals = [str(v).strip() for v in (w.choice_values or []) if str(v).strip()]
                    if vals:
                        y_mid = (w.rect.y0 + w.rect.y1) / 2.0
                        combos.append((y_mid, vals))
                # Collect numbered prompt lines on exercise page
                ex_prompts: dict[int, str] = {}
                for ln in lines:
                    m_num = re.match(r"^(\d{1,2})\.\s*(.+)$", ln)
                    if m_num:
                        ex_prompts[int(m_num.group(1))] = m_num.group(2).strip()
                ex_pages[_normalize_fel_title(title_clean)] = (idx, f"{title_clean} — {instr}".strip(" —"), combos, ex_prompts)

        # 1. Extract grammar lesson pages (pages 2..first_ex_idx) via dual-PDF
        res = dual_extract_pdf(pdf_path)
        for p_idx in range(1, min(first_ex_idx, len(res["pages"]))):
            ptxt = (res["pages"][p_idx] or "").strip()
            if len(ptxt) < 80:
                continue
            # Clean title from first heading line
            heading = f"Grammaire simplifiée ({lvl_tag.upper()}) — page {p_idx + 1}"
            for ln in ptxt.splitlines():
                lnc = ln.strip()
                if len(lnc) >= 6 and not lnc.startswith(("©", "Table des", "Comprendre", "Exercice", "LES ")) and not lnc.isdigit():
                    heading = f"SOFAD {lvl_tag.upper()} · {lnc[:90]}"
                    break
            item_id = f"sofad_fel:grammar:{lvl_tag}:p{p_idx + 1}"
            version = sha256_bytes(
                canonical_json({"item_id": item_id, "body": ptxt, "blob": sf["blob_sha256"]}).encode()
            )
            conn.execute(
                """INSERT OR IGNORE INTO content_items(
                    item_id, version, batch_id, source_file_id, source_blob_sha256, run_id,
                    kind, skill, resolved_qc_level, locator_json, instructions_fr, prompt_fr,
                    body_fr, options_json, feedback_fr, origin, extraction_method, validity,
                    assessment_role, created_at
                ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
                (
                    item_id, version, batch_id, sf["id"], sf["blob_sha256"], run_id,
                    "grammar_note", "CE,PE", qc_level,
                    canonical_json({"file": sf["rel_path"], "page": p_idx + 1}),
                    "", heading, ptxt, "[]", "",
                    "publisher_original", "dual_pdf_text", "source_matched", "practice", ts,
                ),
            )
            written += 1

        # 2. Extract paired EXERCICE <-> Solution emerald-green (0x3d8154) publisher answers
        for norm_title, (ex_idx, instr_full, combos, ex_prompts) in ex_pages.items():
            sol_idx = sol_pages.get(norm_title)
            if sol_idx is None:
                continue
            sol_page = doc[sol_idx]
            if "(Au choix)" in sol_page.get_text():
                continue

            # Walk lines on solution page collecting numbered items with emerald-green spans
            q_num = 0
            for b in sol_page.get_text("dict")["blocks"]:
                if b.get("type") != 0:
                    continue
                for ln in b["lines"]:
                    spans = ln.get("spans") or []
                    full_line = "".join(s["text"] for s in spans)
                    full_clean = re.sub(r"\s+", " ", full_line.replace("\u00a0", " ")).strip()
                    if not full_clean or full_clean.startswith(("©", "Table des", "EXERCICE", "Solution", "Retour")):
                        continue
                    m_num = re.match(r"^(\d{1,2})\.\s*(.+)$", full_clean)
                    if m_num:
                        q_num = int(m_num.group(1))
                    green_spans = [
                        re.sub(r"\s+", " ", s["text"].replace("\u00a0", " ")).strip()
                        for s in spans
                        if s.get("color") == GREEN_INK and s["text"].strip()
                    ]
                    if not green_spans or q_num == 0:
                        continue
                    # Skip open-ended teacher notes
                    if any(is_open_ended_teacher_note(g) for g in green_spans):
                        continue

                    # Build cloze sentence by replacing emerald-green span(s) with _____
                    parts: list[str] = []
                    for s in spans:
                        st = s["text"]
                        if s.get("color") == GREEN_INK and st.strip():
                            lead = " " if st[:1].isspace() else ""
                            trail = " " if st[-1:].isspace() else ""
                            parts.append(f"{lead}_____{trail}")
                        else:
                            parts.append(st)
                    cloze_raw = re.sub(r"\s+", " ", "".join(parts).replace("\u00a0", " ")).strip()
                    cloze_prompt = re.sub(r"^\d{1,2}\.\s*", "", cloze_raw).strip()
                    sol_sentence = re.sub(r"^\d{1,2}\.\s*", "", full_clean).strip()
                    if len(cloze_prompt) < 10 or "_____" not in cloze_prompt:
                        continue

                    # Only emit single-target unambiguous answers (1 green span) OR full-sentence transformation
                    accepted: list[str] = []
                    options: list[str] = []
                    kind = "cloze"
                    prompt_final = cloze_prompt

                    if len(green_spans) == 1:
                        ans = green_spans[0]
                        accepted.append(ans)
                        # Check if a ComboBox on the exercise page matches this answer
                        for _, cvals in combos:
                            if any(normalize_french_key(cv) == normalize_french_key(ans) for cv in cvals):
                                options = cvals
                                kind = "multiple_choice"
                                break
                        # If exercise page has a complete transformation prompt (no blank, differs from solution)
                        ex_p = ex_prompts.get(q_num, "")
                        if not options and ex_p and len(ex_p) >= 12 and normalize_french_key(ex_p) != normalize_french_key(sol_sentence):
                            prompt_final = ex_p
                            kind = "short_text"
                            accepted = [sol_sentence, ans]
                    else:
                        # Multiple green words in one line (e.g. "sérieux" et "actif") -> accept full sentence
                        ex_p = ex_prompts.get(q_num, "")
                        prompt_final = ex_p if ex_p and len(ex_p) >= 12 else cloze_prompt
                        kind = "short_text"
                        accepted = [sol_sentence]

                    slug = re.sub(r"[^a-z0-9]+", "_", norm_title).strip("_")[:36]
                    item_id = f"sofad_fel:gram:{lvl_tag}:{slug}:q{q_num}"
                    version = sha256_bytes(
                        canonical_json({
                            "item_id": item_id, "prompt": prompt_final,
                            "accepted": accepted, "blob": sf["blob_sha256"],
                        }).encode()
                    )
                    conn.execute(
                        """INSERT OR IGNORE INTO content_items(
                            item_id, version, batch_id, source_file_id, source_blob_sha256, run_id,
                            kind, skill, resolved_qc_level, locator_json, instructions_fr, prompt_fr,
                            body_fr, options_json, feedback_fr, origin, extraction_method, validity,
                            assessment_role, created_at
                        ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
                        (
                            item_id, version, batch_id, sf["id"], sf["blob_sha256"], run_id,
                            kind, "CE,PE", qc_level,
                            canonical_json({
                                "file": sf["rel_path"], "exercise_page": ex_idx + 1,
                                "solution_page": sol_idx + 1, "question": q_num,
                            }),
                            instr_full, prompt_final, "", canonical_json(options),
                            f"Solution officielle : {sol_sentence}",
                            "publisher_original", "dual_pdf_text", "key_matched", "practice", ts,
                        ),
                    )
                    for acc in accepted:
                        conn.execute(
                            """INSERT OR IGNORE INTO answer_keys
                               (item_id, item_version, slot_index, accepted_text, normalized_text,
                                evidence_kind, evidence_locator, source_blob_sha256, feedback_fr)
                               VALUES (?,?,0,?,?,'publisher_teacher_guide',?,?,?)""",
                            (
                                item_id, version, acc, normalize_french_key(acc),
                                f"{sf['rel_path']}#p{sol_idx + 1}:q{q_num}:green_0x3d8154",
                                sf["blob_sha256"], f"Solution officielle : {sol_sentence}",
                            ),
                        )
                    written += 1
        doc.close()

    conn.execute(
        "UPDATE extraction_runs SET finished_at=?, items_written=?, queued_for_review=? WHERE run_id=?",
        (now_iso(), written, queued, run_id),
    )
    return written, queued


def _has_pymupdf() -> bool:
    try:
        import pymupdf  # type: ignore  # noqa: F401
        return True
    except ImportError:
        return False


# ---------------------------------------------------------------------------
# Stage 2.5: EXPERT COMPETENCY SPINE (Programme-cadre, MEQ DDEs, EAQUALS)
# ---------------------------------------------------------------------------

MEQ_DDE_SPECS = [
    ("meq:dde:LAN-1019-2", "qc1", "A1", "CO,PO,CE,PE", "LAN-1019-2 : Des mots pour se présenter", "DDE-francisation-LAN-1019-2-mots-pour-presenter.pdf"),
    ("meq:dde:LAN-2029-4", "qc2", "A1", "CO,PO,CE,PE", "LAN-2029-4 : Des mots de tous les jours", "DDE-francisation-LAN-2029-4-mots-tous-jours.pdf"),
    ("meq:dde:LAN-3039-6", "qc3", "A2", "CO,PO,CE,PE", "LAN-3039-6 : Des propos au quotidien", "DDE-francisation-LAN-3039-6-propos-quotidien.pdf"),
    ("meq:dde:LAN-4049-8", "qc4", "A2", "CO,PO,CE,PE", "LAN-4049-8 : Des propos sur des thèmes familiers", "DDE-francisation-LAN-4049-8-propos-themes-familiers.pdf"),
    ("meq:dde:LAN-4059-8", "qc4", "B1", "CO,PO,CE,PE", "LAN-4059-8 : Des discours simples et organisés", "DDE-francisation-LAN-4059-8-discours-simples-organises.pdf"),
    ("meq:dde:LAN-5069-8", "qc5", "B1", "CO,PO,CE,PE", "LAN-5069-8 : Des discours détaillés et structurés", "DDE-francisation-LAN-5069-8-discours-detailles-structures.pdf"),
    ("meq:dde:LAN-5079-10", "qc5", "B2", "CO,PO,CE,PE", "LAN-5079-10 : Des communications sur des thèmes concrets", "DDE-francisation-LAN-5079-10-communications-themes-concrets.pdf"),
    ("meq:dde:LAN-5089-10", "qc5", "B2", "CO,PO,CE,PE", "LAN-5089-10 : Des communications complexes", "DDE-francisation-LAN-5089-10-communications-complexes.pdf"),
]


def seed_competencies(conn: sqlite3.Connection, graph_path: Path) -> dict[str, int]:
    """Seed official expert human competencies from Programme-cadre, EAQUALS, and MEQ FGA DDEs."""
    counts = Counter()

    # 1. MEQ FGA DDE official evaluation specifications (anchored to registered PDF blobs)
    for comp_id, qc, cefr, mod, title, fname in MEQ_DDE_SPECS:
        row = conn.execute(
            "SELECT blob_sha256 FROM source_files WHERE rel_path LIKE ? LIMIT 1",
            (f"%{fname}",),
        ).fetchone()
        sha = row["blob_sha256"] if row else ""
        conn.execute(
            """INSERT OR REPLACE INTO competencies
               (comp_id, framework, qc_level, cefr_band, modality, kind, title_fr, source_ref, source_sha256)
               VALUES (?, 'meq_fga_dde', ?, ?, ?, 'evaluation_spec', ?, ?, ?)""",
            (comp_id, qc, cefr, mod, title, fname, sha),
        )
        counts["meq_fga_dde"] += 1

    # 2. Québec Programme-cadre & EAQUALS from tracked curriculum_graph.json (expert frameworks only)
    if graph_path.is_file():
        cg = json.loads(graph_path.read_text(encoding="utf-8"))
        for obj in cg.get("objectives", []):
            prov = obj.get("provenance") or {}
            src_url = str(prov.get("source_url") or "")
            src_ref = str(prov.get("source_ref") or src_url)
            kind = str(obj.get("kind") or "")
            if "quebec.ca" in src_url.lower() or "programme-cadre" in src_ref.lower():
                fw = "programme_cadre"
            elif "eaquals" in src_url.lower() or "eaquals" in src_ref.lower():
                fw = "eaquals"
            else:
                # Skip synthetic/legacy practice competencies and frequency-derived lexemes
                continue
            qc = parse_qc_level(str(obj.get("qc_level") or ""))
            conn.execute(
                """INSERT OR REPLACE INTO competencies
                   (comp_id, framework, qc_level, cefr_band, modality, kind, title_fr, source_ref, source_sha256)
                   VALUES (?,?,?,?,?,?,?,?,?)""",
                (
                    str(obj["id"]), fw, qc, str(obj.get("cefr_band") or ""),
                    str(obj.get("modality") or "unspecified"), kind,
                    str(obj.get("title_fr") or obj.get("title") or obj["id"]),
                    src_ref, str(prov.get("checksum_sha256") or ""),
                ),
            )
            counts[fw] += 1

    return dict(counts)


def compute_content_gaps(conn: sqlite3.Connection, qc_level: str | None = None) -> dict[str, Any]:
    """Measure verified strict-eligible content against official Québec competencies."""
    where_c = "WHERE qc_level = ?" if qc_level else ""
    params_c = [qc_level] if qc_level else []
    comp_by_fw = dict(conn.execute(
        f"SELECT framework, count(*) FROM competencies {where_c} GROUP BY framework", params_c
    ).fetchall())
    comp_by_kind = dict(conn.execute(
        f"SELECT kind, count(*) FROM competencies {where_c} GROUP BY kind", params_c
    ).fetchall())

    where_i = "WHERE resolved_qc_level = ?" if qc_level else ""
    items_by_kind = dict(conn.execute(
        f"SELECT kind, count(*) FROM strict_eligible_items {where_i} GROUP BY kind", params_c
    ).fetchall())
    items_by_skill = dict(conn.execute(
        f"SELECT skill, count(*) FROM strict_eligible_items {where_i} GROUP BY skill", params_c
    ).fetchall())
    keyed_questions = conn.execute(
        f"""SELECT count(*) FROM strict_eligible_items
            {where_i} {'AND' if where_i else 'WHERE'} kind IN ('question','cloze','multiple_choice','multiple_answer','short_text')""",
        params_c,
    ).fetchone()[0]
    gaps = []
    for mod in ("CO", "CE", "PO", "PE"):
        n_mod = sum(cnt for sk, cnt in items_by_skill.items() if mod in sk.upper().split(","))
        if n_mod == 0:
            gaps.append({"qc_level": qc_level or "all", "modality": mod, "status": "zero_strict_eligible_items"})
    if keyed_questions == 0:
        gaps.append({"qc_level": qc_level or "all", "modality": "keyed_exercises", "status": "zero_key_matched_questions_tagged_to_level"})
    return {
        "qc_level": qc_level or "all",
        "expert_competencies_by_framework": comp_by_fw,
        "expert_competencies_by_kind": comp_by_kind,
        "strict_eligible_by_kind": items_by_kind,
        "strict_eligible_by_skill": items_by_skill,
        "strict_keyed_questions": keyed_questions,
        "open_gaps": gaps,
    }


# ---------------------------------------------------------------------------
# Stage 3: BUILDING-BLOCK INDEXING (MWE-first + POS-disambiguated Morphalou/FLELex)
# ---------------------------------------------------------------------------

NOUN_CUES = frozenset({
    "le", "la", "les", "un", "une", "des", "du", "au", "aux",
    "mon", "ma", "mes", "ton", "ta", "tes", "son", "sa", "ses",
    "notre", "nos", "votre", "vos", "leur", "leurs", "ce", "cet", "cette", "ces",
    "chaque", "quelque", "quelques", "plusieurs", "tout", "toute", "tous", "toutes",
})
VERB_CUES = frozenset({
    "je", "tu", "il", "elle", "on", "nous", "vous", "ils", "elles",
    "ne", "se", "me", "te", "lui", "y", "en", "qui", "faut", "peut", "doit", "va", "vais", "allez",
})


def choose_pos_candidate(
    candidates: list[tuple[str, str, str, str]], prev_word: str
) -> tuple[str, str, str, str]:
    """Deterministic lightweight French POS disambiguation using preceding cue words.
    Fixes homographs like 'la porte' (noun) vs 'il porte' (verb)."""
    if len(candidates) == 1:
        return candidates[0]
    pw = prev_word.lower()
    if pw in NOUN_CUES or pw.endswith(("l'", "d'")):
        for c in candidates:
            if c[2] in ("noun", "commonNoun", "adjective"):
                return c
    if pw in VERB_CUES or pw.endswith(("j'", "n'", "s'", "m'", "t'", "qu'")):
        for c in candidates:
            if c[2] == "verb":
                return c
    # Default deterministic preference: verb > noun > adjective > first
    for pref in ("verb", "noun", "commonNoun", "adjective"):
        for c in candidates:
            if c[2] == pref:
                return c
    return candidates[0]


def index_building_blocks(conn: sqlite3.Connection, lexical_db: Path) -> dict[str, int]:
    """Deterministically index every verified publisher text item into:
    1) FLELex multiword expressions (MWEs) FIRST (so idioms stay intact), and
    2) POS-disambiguated Morphalou + FLELex lemmas."""
    if not lexical_db.is_file():
        raise FileNotFoundError(f"Lexical inventory not found: {lexical_db}")

    lex = sqlite3.connect(f"file:{lexical_db}?mode=ro", uri=True)
    lex.row_factory = sqlite3.Row

    flelex_info: dict[str, tuple[str | None, float | None]] = {}
    cefr_order = {"A1": 1, "A2": 2, "B1": 3, "B2": 4, "C1": 5, "C2": 6}
    mwe_phrases: dict[str, tuple[str, str]] = {}  # normalized phrase -> (canonical, pos)
    for r in lex.execute(
        """SELECT e.lemma_key, e.lemma, e.pos, e.total_per_million, lv.level
           FROM entries e LEFT JOIN level_evidence lv ON lv.entry_id=e.id AND lv.scale='CEFR'
           WHERE e.source_id IN ('beacco', 'crf')"""
    ):
        lk = r["lemma_key"]
        lvl = r["level"]
        pm = r["total_per_million"]
        cur = flelex_info.get(lk)
        if cur is None:
            flelex_info[lk] = (lvl, pm)
        else:
            best_lvl = cur[0]
            if lvl and (not best_lvl or cefr_order.get(lvl, 99) < cefr_order.get(best_lvl, 99)):
                best_lvl = lvl
            best_pm = max(cur[1] or 0.0, pm or 0.0) or None
            flelex_info[lk] = (best_lvl, best_pm)
        if " " in lk and len(lk) >= 5:
            mwe_phrases[lk] = (r["lemma"], r["pos"])

    # Keep ALL POS candidates per surface_key for deterministic context disambiguation
    surface_map: dict[str, list[tuple[str, str, str, str]]] = defaultdict(list)
    seen_sk_pos: set[tuple[str, str, str]] = set()
    for r in lex.execute(
        """SELECT f.surface_key, e.lemma_key, e.lemma, e.pos, f.features
           FROM forms f JOIN entries e ON e.id = f.entry_id"""
    ):
        sk = r["surface_key"]
        key3 = (sk, r["lemma_key"], r["pos"])
        if key3 not in seen_sk_pos:
            seen_sk_pos.add(key3)
            surface_map[sk].append((r["lemma_key"], r["lemma"], r["pos"], r["features"]))
    for r in lex.execute("SELECT lemma_key, lemma, pos FROM entries"):
        sk = r["lemma_key"]
        if " " in sk:
            continue
        key3 = (sk, r["lemma_key"], r["pos"])
        if key3 not in seen_sk_pos:
            seen_sk_pos.add(key3)
            surface_map[sk].append((r["lemma_key"], r["lemma"], r["pos"], "{}"))
    lex.close()

    # Build fast first-word index for MWE matching (longest-first)
    mwe_by_first: dict[str, list[tuple[str, str, str]]] = defaultdict(list)
    for lk, (canon, pos) in sorted(mwe_phrases.items(), key=lambda kv: -len(kv[0])):
        first = lk.split(" ", 1)[0]
        mwe_by_first[first].append((lk, canon, pos))

    items = conn.execute(
        """SELECT item_id, version, prompt_fr, body_fr, resolved_qc_level
           FROM strict_eligible_items
           WHERE length(prompt_fr) > 0 OR length(body_fr) > 0"""
    ).fetchall()

    blocks_seen: set[str] = set()
    occ_count = 0
    mwe_occ_count = 0
    for it in items:
        combined = "\n".join(x for x in (it["prompt_fr"], it["body_fr"]) if x)
        for sent in SENTENCE_SPLIT_RE.split(combined):
            sent = re.sub(r"\s+", " ", sent).strip()
            if len(sent) < 12 or len(sent) > 400:
                continue
            sent_norm = normalize_french_key(sent)
            words = list(WORD_RE.finditer(sent))
            # 1) Match multiword expressions (MWEs) first
            seen_mwe_in_sent: set[str] = set()
            for wm in words:
                w0 = normalize_french_key(wm.group(0))
                for lk, canon, pos in mwe_by_first.get(w0, ()):
                    if lk in seen_mwe_in_sent:
                        continue
                    if f" {lk} " in f" {sent_norm} ":
                        seen_mwe_in_sent.add(lk)
                        block_id = f"expr:{lk}"
                        if block_id not in blocks_seen:
                            min_cefr, pm = flelex_info.get(lk, (None, None))
                            conn.execute(
                                """INSERT OR IGNORE INTO building_blocks
                                   (block_id, kind, canonical_text, lemma_key, pos, flelex_min_cefr, flelex_total_pm, lexical_source)
                                   VALUES (?, 'expression', ?, ?, ?, ?, ?, 'flelex_mwe')""",
                                (block_id, canon, lk, pos, min_cefr, pm),
                            )
                            blocks_seen.add(block_id)
                        conn.execute(
                            """INSERT OR IGNORE INTO block_occurrences
                               (block_id, item_id, item_version, surface, morph_features, context_sentence, resolved_qc_level)
                               VALUES (?,?,?,?, '{}', ?,?)""",
                            (block_id, it["item_id"], it["version"], canon, sent, it["resolved_qc_level"]),
                        )
                        mwe_occ_count += 1
                        occ_count += 1

            # 2) Match POS-disambiguated single-word lemmas
            prev_word = ""
            for wm in words:
                surface = wm.group(0)
                sk = normalize_french_key(surface)
                # Handle French elision prefixes like l'porte -> cue l', stem porte
                cue = prev_word
                lookup_sk = sk
                if "'" in sk and sk not in surface_map:
                    pfx, stem = sk.split("'", 1)
                    if stem in surface_map:
                        cue = pfx + "'"
                        lookup_sk = stem
                prev_word = sk
                if len(lookup_sk) < 3:
                    continue
                cands = surface_map.get(lookup_sk)
                if not cands:
                    continue
                lemma_key, lemma, pos, features = choose_pos_candidate(cands, cue)
                block_id = f"lemma:{pos}:{lemma_key}"
                if block_id not in blocks_seen:
                    min_cefr, pm = flelex_info.get(lemma_key, (None, None))
                    conn.execute(
                        """INSERT OR IGNORE INTO building_blocks
                           (block_id, kind, canonical_text, lemma_key, pos, flelex_min_cefr, flelex_total_pm, lexical_source)
                           VALUES (?, 'lemma', ?, ?, ?, ?, ?, 'morphalou+flelex')""",
                        (block_id, lemma, lemma_key, pos, min_cefr, pm),
                    )
                    blocks_seen.add(block_id)
                conn.execute(
                    """INSERT OR IGNORE INTO block_occurrences
                       (block_id, item_id, item_version, surface, morph_features, context_sentence, resolved_qc_level)
                       VALUES (?,?,?,?,?,?,?)""",
                    (block_id, it["item_id"], it["version"], surface, features, sent, it["resolved_qc_level"]),
                )
                occ_count += 1

    return {
        "items_indexed": len(items),
        "unique_blocks": len(blocks_seen),
        "mwe_occurrences": mwe_occ_count,
        "occurrences": occ_count,
    }


def export_strict_release(conn: sqlite3.Connection, out_dir: Path, qc_level: str | None = None) -> dict[str, Any]:
    """Export an immutable, digest-addressed strict publisher-only release bundle
    (plus a separate holdout manifest that can never enter daily practice)."""
    check = run_integrity_checks(conn)
    if not check["ok"]:
        raise RuntimeError(f"Release blocked by integrity failure: {check['issues']}")

    where = "WHERE ci.resolved_qc_level = ?" if qc_level else ""
    params = [qc_level] if qc_level else []
    rows = conn.execute(
        f"""SELECT ci.*, b.publisher, b.work, b.rights, b.attribution, b.terms_sha256,
                   sf.rel_path, sf.file_url, sf.downloaded_at
            FROM strict_eligible_items ci
            JOIN batches b ON b.batch_id = ci.batch_id
            LEFT JOIN source_files sf ON sf.id = ci.source_file_id
            {where}
            ORDER BY ci.item_id, ci.version""",
        params,
    ).fetchall()

    cards = []
    for r in rows:
        keys = [
            dict(k) for k in conn.execute(
                """SELECT slot_index, accepted_text, normalized_text, evidence_kind, evidence_locator, feedback_fr
                   FROM answer_keys WHERE item_id=? AND item_version=? ORDER BY slot_index, id""",
                (r["item_id"], r["version"]),
            ).fetchall()
        ]
        links = [
            dict(lk) for lk in conn.execute(
                """SELECT to_item_id, to_version, relation FROM item_links
                   WHERE from_item_id=? AND from_version=? ORDER BY relation, to_item_id""",
                (r["item_id"], r["version"]),
            ).fetchall()
        ]
        blocks = [
            b_row[0] for b_row in conn.execute(
                """SELECT DISTINCT block_id FROM block_occurrences
                   WHERE item_id=? AND item_version=? ORDER BY block_id LIMIT 12""",
                (r["item_id"], r["version"]),
            ).fetchall()
        ]
        cards.append({
            "id": r["item_id"],
            "version": r["version"],
            "kind": r["kind"],
            "skill": r["skill"],
            "qc_level": r["resolved_qc_level"],
            "origin": r["origin"],
            "extraction_method": r["extraction_method"],
            "validity": r["validity"],
            "instructions_fr": r["instructions_fr"],
            "prompt_fr": r["prompt_fr"],
            "body_fr": r["body_fr"],
            "options": json.loads(r["options_json"]),
            "feedback_fr": r["feedback_fr"],
            "answer_keys": keys,
            "blocks": blocks,
            "links": links,
            "provenance": {
                "batch_id": r["batch_id"],
                "publisher": r["publisher"],
                "work": r["work"],
                "rights": r["rights"],
                "attribution": r["attribution"],
                "terms_sha256": r["terms_sha256"],
                "source_blob_sha256": r["source_blob_sha256"],
                "rel_path": r["rel_path"],
                "file_url": r["file_url"],
                "downloaded_at": r["downloaded_at"],
                "locator": json.loads(r["locator_json"]),
            },
        })

    # Holdout items exported separately with full keys so calibration UI can grade them
    # while keeping them permanently excluded from practice cards.
    holdout_rows = conn.execute(
        """SELECT ci.*, b.publisher, b.work, b.rights, b.attribution, b.terms_sha256,
                  sf.rel_path, sf.file_url, sf.downloaded_at
           FROM content_items ci
           JOIN batches b ON b.batch_id = ci.batch_id
           LEFT JOIN source_files sf ON sf.id = ci.source_file_id
           WHERE ci.assessment_role='holdout' AND ci.validity IN ('key_matched','source_matched')
           ORDER BY ci.item_id, ci.version"""
    ).fetchall()
    holdout = []
    for h in holdout_rows:
        hkeys = [
            dict(k) for k in conn.execute(
                """SELECT slot_index, accepted_text, normalized_text, evidence_kind, evidence_locator, feedback_fr
                   FROM answer_keys WHERE item_id=? AND item_version=? ORDER BY slot_index, id""",
                (h["item_id"], h["version"]),
            ).fetchall()
        ]
        holdout.append({
            "id": h["item_id"],
            "version": h["version"],
            "kind": h["kind"],
            "skill": h["skill"],
            "qc_level": h["resolved_qc_level"],
            "origin": h["origin"],
            "extraction_method": h["extraction_method"],
            "validity": h["validity"],
            "instructions_fr": h["instructions_fr"],
            "prompt_fr": h["prompt_fr"],
            "body_fr": h["body_fr"],
            "options": json.loads(h["options_json"]),
            "answer_keys": hkeys,
            "provenance": {
                "batch_id": h["batch_id"],
                "publisher": h["publisher"],
                "work": h["work"],
                "rights": h["rights"],
                "attribution": h["attribution"],
                "source_blob_sha256": h["source_blob_sha256"],
                "rel_path": h["rel_path"],
                "locator": json.loads(h["locator_json"]),
            },
        })

    release_digest = sha256_bytes(canonical_json(cards).encode("utf-8"))
    release_dir = out_dir / release_digest[:16]
    release_dir.mkdir(parents=True, exist_ok=True)
    manifest = {
        "schema_version": "strict-release-v1",
        "release_id": release_digest,
        "qc_filter": qc_level or "all",
        "policy": "strict_publisher_only",
        "card_count": len(cards),
        "holdout_count": len(holdout),
        "built_at": now_iso(),
    }
    (release_dir / "manifest.json").write_text(json.dumps(manifest, indent=2, ensure_ascii=False), encoding="utf-8")
    (release_dir / "cards.json").write_text(json.dumps(cards, ensure_ascii=False), encoding="utf-8")
    (release_dir / "holdout.json").write_text(json.dumps(holdout, indent=2, ensure_ascii=False), encoding="utf-8")
    return {**manifest, "output_dir": str(release_dir)}


# ---------------------------------------------------------------------------
# Stage 4: INTEGRITY CHECKS, STATUS & BUILDING-BLOCK TRANSFER QUERY
# ---------------------------------------------------------------------------

def run_integrity_checks(conn: sqlite3.Connection) -> dict[str, Any]:
    issues: list[str] = []
    # 1. No blocked executables in source_files
    execs = conn.execute("SELECT rel_path FROM source_files").fetchall()
    bad_execs = [r["rel_path"] for r in execs if Path(r["rel_path"]).suffix.lower() in BLOCKED_EXTENSIONS]
    if bad_execs:
        issues.append(f"Blocked executables found in source_files: {bad_execs}")

    # 2. No AI/unknown/holdout items in strict_eligible_items
    bad_strict = conn.execute(
        """SELECT count(*) FROM strict_eligible_items
           WHERE origin IN ('ai_draft','unknown','human_adaptation') OR assessment_role != 'practice'"""
    ).fetchone()[0]
    if bad_strict:
        issues.append(f"Policy breach: {bad_strict} non-publisher/holdout rows in strict_eligible_items")

    # 3. No frequency claim marked can_gate=1
    freq_gate = conn.execute(
        "SELECT count(*) FROM level_claims WHERE evidence_source='flelex_frequency' AND can_gate=1"
    ).fetchone()[0]
    if freq_gate:
        issues.append(f"Policy breach: {freq_gate} frequency claims marked can_gate=1")

    # 4. Verify database-level immutability triggers remain intact
    expected_triggers = {
        "immutable_source_blobs_update",
        "immutable_source_blobs_delete",
        "immutable_content_items_update",
        "immutable_content_items_delete",
        "immutable_answer_keys_update",
        "immutable_answer_keys_delete",
    }
    present = {
        r[0]
        for r in conn.execute("SELECT name FROM sqlite_master WHERE type='trigger'").fetchall()
    }
    missing = sorted(expected_triggers - present)
    if missing:
        issues.append(f"Immutability breach: missing triggers {missing}")

    return {"ok": not issues, "issues": issues}


def build_status(conn: sqlite3.Connection) -> dict[str, Any]:
    batches = conn.execute("SELECT count(*) FROM batches").fetchone()[0]
    blobs = conn.execute("SELECT count(*), coalesce(sum(bytes),0) FROM source_blobs").fetchone()
    files = conn.execute("SELECT count(*) FROM source_files").fetchone()[0]
    quarantined = conn.execute("SELECT count(*) FROM quarantine_log").fetchone()[0]
    claims = conn.execute("SELECT count(*) FROM level_claims").fetchone()[0]
    items_by_validity = dict(conn.execute("SELECT validity, count(*) FROM content_items GROUP BY validity").fetchall())
    items_by_kind = dict(conn.execute("SELECT kind, count(*) FROM content_items GROUP BY kind").fetchall())
    strict_total = conn.execute("SELECT count(*) FROM strict_eligible_items").fetchone()[0]
    strict_by_qc = dict(conn.execute(
        "SELECT coalesce(resolved_qc_level, 'unassigned'), count(*) FROM strict_eligible_items GROUP BY resolved_qc_level"
    ).fetchall())
    keys_total = conn.execute("SELECT count(*) FROM answer_keys").fetchone()[0]
    queue_open = conn.execute("SELECT count(*) FROM parse_review_queue WHERE status='open'").fetchone()[0]
    blocks = conn.execute("SELECT count(*) FROM building_blocks").fetchone()[0]
    mwe_blocks = conn.execute("SELECT count(*) FROM building_blocks WHERE kind='expression'").fetchone()[0]
    occs = conn.execute("SELECT count(*) FROM block_occurrences").fetchone()[0]
    comps = conn.execute("SELECT count(*) FROM competencies").fetchone()[0]
    integrity = run_integrity_checks(conn)
    return {
        "batches": batches,
        "unique_source_blobs": blobs[0],
        "unique_blob_bytes": blobs[1],
        "source_file_placements": files,
        "quarantined_files": quarantined,
        "level_claims": claims,
        "expert_competencies": comps,
        "content_items_by_validity": items_by_validity,
        "content_items_by_kind": items_by_kind,
        "strict_eligible_total": strict_total,
        "strict_eligible_by_qc": strict_by_qc,
        "publisher_answer_keys": keys_total,
        "parse_review_queue_open": queue_open,
        "building_blocks": blocks,
        "building_block_mwes": mwe_blocks,
        "block_occurrences": occs,
        "integrity": integrity,
    }


def transfer_query(conn: sqlite3.Connection, lemma: str, qc_level: str | None = None, limit: int = 12) -> list[dict[str, Any]]:
    lk = normalize_french_key(lemma)
    sql = """
        SELECT bo.surface, bo.morph_features, bo.context_sentence, bo.resolved_qc_level,
               ci.item_id, ci.kind, ci.validity, b.publisher, b.work, sf.rel_path
        FROM block_occurrences bo
        JOIN building_blocks bb ON bb.block_id = bo.block_id
        JOIN strict_eligible_items ci ON ci.item_id = bo.item_id AND ci.version = bo.item_version
        JOIN batches b ON b.batch_id = ci.batch_id
        LEFT JOIN source_files sf ON sf.id = ci.source_file_id
        WHERE bb.lemma_key = ?
    """
    params: list[Any] = [lk]
    if qc_level:
        sql += " AND bo.resolved_qc_level = ?"
        params.append(qc_level)
    sql += " ORDER BY bo.surface, b.publisher, ci.item_id LIMIT ?"
    params.append(limit)
    return [dict(r) for r in conn.execute(sql, params).fetchall()]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--db", type=Path, default=DEFAULT_DB)
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_reg = sub.add_parser("register", help="Register and verify inbox batches")
    p_reg.add_argument("--inbox", type=Path, default=DEFAULT_INBOX)
    p_reg.add_argument("--batch", help="Single batch directory name")

    p_ext = sub.add_parser("extract", help="Run deterministic source adapters")
    p_ext.add_argument("--inbox", type=Path, default=DEFAULT_INBOX)
    p_ext.add_argument(
        "--adapter",
        default="all",
        choices=(
            "all", "ccdmd_netquiz", "ccdmd_marqueurs", "ccdmd_jeu_json",
            "mifi_agir", "mifi_guides", "mifi_orange_qa", "mifi_cours_publics",
            "oqlf_vitrine", "sofad_transcript", "sofad_fel_grammaire",
            "francolab", "francolab_docx_qa", "francium", "ulaval_phonetique",
        ),
    )
    p_ext.add_argument("--qc", help="Optional QC filter (e.g. qc3) for heavy PDF adapters")
    p_ext.add_argument("--limit", type=int, default=0)

    p_der = sub.add_parser("derive-drills", help="Generate labeled deterministic verb cloze derivatives from verified dialogues")
    p_der.add_argument("--lexical-db", type=Path, default=DEFAULT_LEXICAL_DB)
    p_der.add_argument("--max-total", type=int, default=180)

    p_comp = sub.add_parser("seed-competencies", help="Seed official Québec & EAQUALS expert competencies")
    p_comp.add_argument("--graph", type=Path, default=ROOT / "crates/core/data/curriculum_graph.json")

    p_gaps = sub.add_parser("gaps", help="Measure verified strict-eligible coverage against official competencies")
    p_gaps.add_argument("--qc", help="Optional QC filter (e.g. qc3)")

    p_idx = sub.add_parser("index-blocks", help="Index verified content into Morphalou+FLELex building blocks")
    p_idx.add_argument("--lexical-db", type=Path, default=DEFAULT_LEXICAL_DB)

    p_rel = sub.add_parser("export-release", help="Compile an immutable strict publisher-only release bundle")
    p_rel.add_argument("--out", type=Path, default=ROOT / "data/private/strict-releases")
    p_rel.add_argument("--qc", help="Optional QC filter (e.g. qc3)")

    sub.add_parser("status", help="Print registry counts and integrity checks")

    p_tq = sub.add_parser("transfer-query", help="Find verified multi-context publisher occurrences of a lemma")
    p_tq.add_argument("--lemma", required=True)
    p_tq.add_argument("--qc")
    p_tq.add_argument("--limit", type=int, default=12)

    args = parser.parse_args(argv)
    with closing(connect_db(args.db)) as conn:
        if args.cmd == "register":
            targets = [args.inbox / args.batch] if args.batch else sorted(
                p for p in args.inbox.iterdir() if p.is_dir() and (p / "batch.toml").exists()
            )
            totals = Counter()
            for bdir in targets:
                st = register_batch(conn, bdir)
                totals.update(st)
                print(f"registered {bdir.name}: {st}")
            conn.commit()
            print("TOTAL:", dict(totals))
        elif args.cmd == "extract":
            results = {}
            if args.adapter in ("all", "ccdmd_netquiz"):
                b = "2026-12-21-ccdmd-piqure-du-francais"
                if conn.execute("SELECT 1 FROM batches WHERE batch_id=?", (b,)).fetchone():
                    results["ccdmd_netquiz"] = extract_ccdmd_netquiz(conn, args.inbox, b)
            if args.adapter in ("all", "ccdmd_marqueurs"):
                b = "2026-12-21-ccdmd-marqueurs-de-relation"
                if conn.execute("SELECT 1 FROM batches WHERE batch_id=?", (b,)).fetchone():
                    results["ccdmd_marqueurs"] = extract_ccdmd_marqueurs(conn, args.inbox, b)
            if args.adapter in ("all", "ccdmd_jeu_json"):
                for b in ("2026-12-21-ccdmd-prononciation", "2026-12-21-ccdmd-expressions-usuelles"):
                    if conn.execute("SELECT 1 FROM batches WHERE batch_id=?", (b,)).fetchone():
                        results[f"ccdmd_jeu_json:{b}"] = extract_ccdmd_jeu_json(conn, args.inbox, b)
            if args.adapter in ("all", "mifi_agir"):
                b = "2026-12-21-mifi-agir-pour-interagir"
                if conn.execute("SELECT 1 FROM batches WHERE batch_id=?", (b,)).fetchone():
                    results["mifi_agir"] = extract_mifi_transcripts(conn, args.inbox, b, args.qc, args.limit)
            if args.adapter in ("all", "mifi_guides"):
                b = "2026-12-21-mifi-agir-pour-interagir"
                if conn.execute("SELECT 1 FROM batches WHERE batch_id=?", (b,)).fetchone():
                    results["mifi_guides"] = extract_mifi_teacher_guides(conn, args.inbox, b, args.qc or "qc3", args.limit)
            if args.adapter in ("all", "mifi_orange_qa"):
                b = "2026-12-21-mifi-agir-pour-interagir"
                if conn.execute("SELECT 1 FROM batches WHERE batch_id=?", (b,)).fetchone():
                    results["mifi_orange_qa"] = extract_mifi_orange_qa(conn, args.inbox, b, args.qc, args.limit)
            if args.adapter in ("all", "mifi_cours_publics"):
                b = "2026-12-21-mifi-cours-publics"
                if conn.execute("SELECT 1 FROM batches WHERE batch_id=?", (b,)).fetchone():
                    results["mifi_cours_publics"] = extract_mifi_cours_publics(conn, args.inbox, b, args.limit)
            if args.adapter in ("all", "oqlf_vitrine"):
                b = "2026-12-21-oqlf-vitrine-linguistique"
                if conn.execute("SELECT 1 FROM batches WHERE batch_id=?", (b,)).fetchone():
                    results["oqlf_vitrine"] = extract_oqlf_vitrine(conn, args.inbox, b, args.limit)
            if args.adapter in ("all", "sofad_transcript"):
                b = "2026-12-21-sofad-lan-2029-4"
                if conn.execute("SELECT 1 FROM batches WHERE batch_id=?", (b,)).fetchone():
                    results["sofad_transcript"] = extract_sofad_transcript(conn, args.inbox, b)
            if args.adapter in ("all", "sofad_fel_grammaire"):
                b = "2026-12-22-sofad-fel-niveaux-1-a-3"
                if conn.execute("SELECT 1 FROM batches WHERE batch_id=?", (b,)).fetchone():
                    results["sofad_fel_grammaire"] = extract_sofad_fel_grammaire(conn, args.inbox, b)
            if args.adapter in ("all", "francolab"):
                b = "2026-12-21-francolab-tv5"
                if conn.execute("SELECT 1 FROM batches WHERE batch_id=?", (b,)).fetchone():
                    results["francolab"] = extract_francolab(conn, args.inbox, b)
            if args.adapter in ("all", "francolab_docx_qa"):
                b = "2026-12-21-francolab-tv5"
                if conn.execute("SELECT 1 FROM batches WHERE batch_id=?", (b,)).fetchone():
                    results["francolab_docx_qa"] = extract_francolab_docx_qa(conn, args.inbox, b)
            if args.adapter in ("all", "francium"):
                b = "2026-12-21-francium"
                if conn.execute("SELECT 1 FROM batches WHERE batch_id=?", (b,)).fetchone():
                    results["francium"] = extract_francium(conn, args.inbox, b, args.limit)
            if args.adapter in ("all", "ulaval_phonetique"):
                b = "2026-12-21-ulaval-phonetique-quebec"
                if conn.execute("SELECT 1 FROM batches WHERE batch_id=?", (b,)).fetchone():
                    results["ulaval_phonetique"] = extract_ulaval_phonetics(conn, args.inbox, b)
            conn.commit()
            print(json.dumps(results, indent=2))
        elif args.cmd == "derive-drills":
            res = generate_deterministic_derivatives(conn, args.lexical_db, max_total=args.max_total)
            conn.commit()
            print(json.dumps(res, indent=2))
        elif args.cmd == "seed-competencies":
            res = seed_competencies(conn, args.graph)
            conn.commit()
            print(json.dumps(res, indent=2))
        elif args.cmd == "gaps":
            print(json.dumps(compute_content_gaps(conn, args.qc), indent=2, ensure_ascii=False))
        elif args.cmd == "index-blocks":
            res = index_building_blocks(conn, args.lexical_db)
            conn.commit()
            print(json.dumps(res, indent=2))
        elif args.cmd == "export-release":
            print(json.dumps(export_strict_release(conn, args.out, args.qc), indent=2, ensure_ascii=False))
        elif args.cmd == "status":
            st = build_status(conn)
            print(json.dumps(st, indent=2, ensure_ascii=False))
            return 0 if st["integrity"]["ok"] else 1
        elif args.cmd == "transfer-query":
            hits = transfer_query(conn, args.lemma, args.qc, args.limit)
            print(json.dumps(hits, indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
