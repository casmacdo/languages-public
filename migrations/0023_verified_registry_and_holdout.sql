-- Immutable verified publisher releases, per-building-block FSRS memory,
-- and hard-isolated assessment holdout checks.

CREATE TABLE IF NOT EXISTS verified_active (
    singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
    release_id TEXT NOT NULL CHECK(length(release_id) = 64),
    published_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS verified_cards (
    release_id TEXT NOT NULL CHECK(length(release_id) = 64),
    id TEXT NOT NULL,
    version TEXT NOT NULL CHECK(length(version) = 64),
    kind TEXT NOT NULL,
    skill TEXT NOT NULL,
    qc_level TEXT,
    origin TEXT NOT NULL CHECK(origin IN (
        'publisher_original', 'publisher_recording', 'deterministic_derivative'
    )),
    extraction_method TEXT NOT NULL,
    validity TEXT NOT NULL CHECK(validity IN ('source_matched', 'key_matched')),
    assessment_role TEXT NOT NULL DEFAULT 'practice' CHECK(assessment_role IN ('practice', 'holdout')),
    instructions_fr TEXT NOT NULL DEFAULT '',
    prompt_fr TEXT NOT NULL DEFAULT '',
    body_fr TEXT NOT NULL DEFAULT '',
    options_json TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(options_json)),
    answer_keys_json TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(answer_keys_json)),
    blocks_json TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(blocks_json)),
    provenance_json TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(provenance_json)),
    audio_r2_key TEXT,
    PRIMARY KEY(release_id, id, version)
);

CREATE INDEX IF NOT EXISTS idx_vc_lookup
    ON verified_cards(release_id, assessment_role, qc_level, kind);

-- Database-level immutability in D1: verified_cards can only be staged under a new
-- release_id and flipped via verified_active; existing rows can never be mutated.
CREATE TRIGGER IF NOT EXISTS immutable_verified_cards_update
BEFORE UPDATE ON verified_cards
BEGIN
    SELECT RAISE(ABORT, 'verified_cards is immutable: publish a new release_id instead');
END;

CREATE TRIGGER IF NOT EXISTS immutable_verified_cards_delete
BEFORE DELETE ON verified_cards
BEGIN
    SELECT RAISE(ABORT, 'verified_cards is append-only: flip verified_active to roll back');
END;

-- Per-(building_block, modality) FSRS memory so mastery follows the linguistic
-- concept across rotating verified publisher contexts.
CREATE TABLE IF NOT EXISTS block_memory (
    block_id TEXT NOT NULL,
    modality TEXT NOT NULL,
    stability REAL NOT NULL DEFAULT 0.0,
    difficulty REAL NOT NULL DEFAULT 5.0,
    reps INTEGER NOT NULL DEFAULT 0,
    lapses INTEGER NOT NULL DEFAULT 0,
    state TEXT NOT NULL DEFAULT 'new',
    last_review_at TEXT,
    due_at TEXT NOT NULL,
    PRIMARY KEY(block_id, modality)
);

CREATE INDEX IF NOT EXISTS idx_block_memory_due ON block_memory(modality, due_at);

-- Append-only verified attempt history keeping practice, holdout, and shadowing separate.
CREATE TABLE IF NOT EXISTS verified_attempts (
    id TEXT PRIMARY KEY,
    card_id TEXT NOT NULL,
    card_version TEXT NOT NULL,
    release_id TEXT NOT NULL,
    assessment_role TEXT NOT NULL CHECK(assessment_role IN ('practice', 'holdout', 'shadowing')),
    outcome TEXT NOT NULL CHECK(outcome IN ('matched', 'unverified_alternative', 'missed', 'shadowed')),
    elapsed_ms INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_va_recent ON verified_attempts(assessment_role, created_at DESC);
