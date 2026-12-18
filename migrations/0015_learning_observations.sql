-- Text-free interaction snapshots. Not authoritative grades; expires after 90 days.
CREATE TABLE IF NOT EXISTS learning_observations (
    id TEXT PRIMARY KEY,
    created_at TEXT NOT NULL,
    revision INTEGER NOT NULL,
    kind TEXT NOT NULL,
    skill_id TEXT,
    exercise_id TEXT,
    active_ms INTEGER NOT NULL DEFAULT 0,
    hint_ms INTEGER NOT NULL DEFAULT 0,
    feedback_ms INTEGER NOT NULL DEFAULT 0,
    revisions INTEGER NOT NULL DEFAULT 0,
    replays INTEGER NOT NULL DEFAULT 0,
    choice TEXT,
    detail TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_learning_observations_created ON learning_observations(created_at, kind);
-- Pre-attempt memory prediction; observation only, never feeds FSRS scheduling.
ALTER TABLE practice_attempts ADD COLUMN predicted_retention REAL;
