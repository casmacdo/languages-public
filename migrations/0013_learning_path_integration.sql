-- Migration 0013: Unified learning path, persisted content progress,
-- deterministic content recall items and graph content annotations.

CREATE TABLE IF NOT EXISTS content_progress (
    content_type TEXT NOT NULL CHECK(content_type IN ('reading','workbook_page','podcast_clip','authentic_media','speaking_prompt')),
    content_id TEXT NOT NULL,
    skill_id TEXT,
    episode INTEGER,
    status TEXT NOT NULL DEFAULT 'viewed' CHECK(status IN ('viewed','reviewed','completed')),
    source_ref TEXT,
    metadata_json TEXT NOT NULL DEFAULT '{}',
    completed_at TEXT,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (content_type, content_id)
);
CREATE INDEX IF NOT EXISTS idx_content_progress_skill
    ON content_progress(skill_id, content_type, status);

-- One deterministic verbatim cloze per reading/clip. The target word is copied
-- from the human-authored source text, never invented by the model.
CREATE TABLE IF NOT EXISTS content_recall_items (
    exercise_id TEXT PRIMARY KEY,
    skill_id TEXT NOT NULL,
    source_type TEXT NOT NULL CHECK(source_type IN ('reading','podcast_clip','authentic_media')),
    source_id TEXT NOT NULL,
    title TEXT NOT NULL,
    source_ref TEXT NOT NULL,
    body_text TEXT NOT NULL,
    before_text TEXT NOT NULL,
    after_text TEXT NOT NULL,
    target_word TEXT NOT NULL,
    hint TEXT NOT NULL,
    target_len INTEGER NOT NULL,
    expected_bucket TEXT NOT NULL DEFAULT 'short',
    audio_url TEXT,
    clip_id TEXT,
    created_at TEXT NOT NULL,
    UNIQUE(source_type, source_id)
);

CREATE TABLE IF NOT EXISTS content_recall_attempts (
    id TEXT PRIMARY KEY,
    exercise_id TEXT NOT NULL REFERENCES content_recall_items(exercise_id) ON DELETE CASCADE,
    skill_id TEXT NOT NULL,
    response_text TEXT NOT NULL,
    is_first_attempt INTEGER NOT NULL DEFAULT 1,
    used_hint INTEGER NOT NULL DEFAULT 0,
    assisted INTEGER NOT NULL DEFAULT 0,
    is_correct INTEGER NOT NULL DEFAULT 0,
    verdict TEXT NOT NULL,
    computed_grade INTEGER NOT NULL,
    is_delayed_first INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_content_recall_attempts_item
    ON content_recall_attempts(exercise_id, created_at DESC);

CREATE TABLE IF NOT EXISTS content_annotations (
    content_type TEXT NOT NULL,
    content_id TEXT NOT NULL,
    topic_tags_json TEXT NOT NULL DEFAULT '[]',
    skill_ids_json TEXT NOT NULL DEFAULT '[]',
    objective_ids_json TEXT NOT NULL DEFAULT '[]',
    lexeme_tags_json TEXT NOT NULL DEFAULT '[]',
    updated_at TEXT NOT NULL,
    PRIMARY KEY (content_type, content_id)
);

ALTER TABLE speaking_attempts ADD COLUMN objective_id TEXT;
ALTER TABLE speaking_attempts ADD COLUMN content_ref TEXT;
ALTER TABLE speaking_attempts ADD COLUMN content_type TEXT;
ALTER TABLE speaking_attempts ADD COLUMN skill_id TEXT;

DROP VIEW IF EXISTS learning_history;
CREATE VIEW learning_history AS
WITH events AS (
    SELECT 'practice' AS source, exercise_id AS item_id, skill_id, set_id,
           created_at, id, response_text, task_type, is_first_attempt, assisted,
           assistance_detail_json, is_correct, verdict, error_category, computed_grade,
           feature_tag, expected_bucket
    FROM practice_attempts
    UNION ALL
    SELECT 'podcast' AS source, clip_id, 'podcast_active_listening', NULL,
           created_at, id, response_text, 'listening_cloze', 1, assisted,
           NULL, is_correct, verdict, NULL, computed_grade,
           NULL, NULL
    FROM podcast_attempts
    UNION ALL
    -- Encoding exposure at content completion; assisted=1 so it is never
    -- counted as a successful unaided delayed recall itself.
    SELECT 'content' AS source, c.exercise_id, c.skill_id, NULL,
           c.created_at, 'enc_' || c.exercise_id, '', 'content_cloze', 1, 1,
           NULL, 0, 'encoding', NULL, NULL,
           'content_recall', c.expected_bucket
    FROM content_recall_items c
    UNION ALL
    SELECT 'content' AS source, a.exercise_id, a.skill_id, NULL,
           a.created_at, a.id, a.response_text, 'content_cloze', a.is_first_attempt, a.assisted,
           NULL, a.is_correct, a.verdict, NULL, a.computed_grade,
           'content_recall', c.expected_bucket
    FROM content_recall_attempts a
    JOIN content_recall_items c ON c.exercise_id = a.exercise_id
)
SELECT *,
       row_number() OVER item AS repetition,
       unixepoch(created_at) - unixepoch(lag(created_at) OVER item) AS gap_seconds,
       lag(assisted) OVER item AS previous_assisted,
       lag(is_correct) OVER item AS previous_correct
FROM events
WINDOW item AS (PARTITION BY source, item_id ORDER BY julianday(created_at), id);
