-- Migration 0024: Strict publisher-only toggle, legacy-to-verified content_alias,
-- and immutable verified grammar reference notes (OQLF Vitrine + SOFAD Grammaire simplifiée).

ALTER TABLE learner_profile ADD COLUMN strict_publisher_only INTEGER NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS content_alias (
    legacy_id TEXT PRIMARY KEY,
    item_id TEXT NOT NULL,
    item_version TEXT NOT NULL,
    mapped_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_content_alias_item ON content_alias(item_id, item_version);

CREATE TABLE IF NOT EXISTS verified_reference_notes (
    release_id TEXT NOT NULL,
    id TEXT NOT NULL,
    version TEXT NOT NULL,
    qc_level TEXT,
    title_fr TEXT NOT NULL,
    body_fr TEXT NOT NULL,
    provenance_json TEXT NOT NULL,
    PRIMARY KEY (release_id, id)
);

CREATE INDEX IF NOT EXISTS idx_verified_notes_release_qc
    ON verified_reference_notes(release_id, qc_level);

CREATE TRIGGER IF NOT EXISTS immutable_verified_notes_update
BEFORE UPDATE ON verified_reference_notes
BEGIN
    SELECT RAISE(ABORT, 'verified_reference_notes is immutable: publish a new release_id instead');
END;

CREATE TRIGGER IF NOT EXISTS immutable_verified_notes_delete
BEFORE DELETE ON verified_reference_notes
BEGIN
    SELECT RAISE(ABORT, 'verified_reference_notes is append-only: flip verified_active to supersede');
END;
