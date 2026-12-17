-- Additive migration for independent French practice evidence, assistance tracking,
-- idempotent submissions, and delayed-retention reporting.
-- Legacy rows keep assisted = NULL so past attempts are never guessed.

ALTER TABLE practice_skill_state ADD COLUMN advanced INTEGER NOT NULL DEFAULT 0;
ALTER TABLE practice_skill_state ADD COLUMN verified_mastery INTEGER NOT NULL DEFAULT 0;
ALTER TABLE practice_skill_state ADD COLUMN independent_production_status TEXT NOT NULL DEFAULT 'pending';

ALTER TABLE practice_attempts ADD COLUMN request_id TEXT;
ALTER TABLE practice_attempts ADD COLUMN task_type TEXT;
ALTER TABLE practice_attempts ADD COLUMN assisted INTEGER;
ALTER TABLE practice_attempts ADD COLUMN assistance_detail_json TEXT;
ALTER TABLE practice_attempts ADD COLUMN verdict TEXT;
ALTER TABLE practice_attempts ADD COLUMN is_delayed_first INTEGER NOT NULL DEFAULT 0;
ALTER TABLE practice_attempts ADD COLUMN initial_draft TEXT;

CREATE UNIQUE INDEX IF NOT EXISTS idx_practice_attempts_request_id
    ON practice_attempts (request_id)
    WHERE request_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_practice_attempts_delayed_first
    ON practice_attempts (is_delayed_first, skill_id, created_at);
