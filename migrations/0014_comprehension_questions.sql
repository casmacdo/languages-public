-- Migration 0014: Grounded podcast comprehension questions (AI drafts or
-- deterministic self-check fallbacks) and self-assessed recall attempts.

CREATE TABLE IF NOT EXISTS clip_comprehension (
    clip_id TEXT PRIMARY KEY REFERENCES media_clips(id) ON DELETE CASCADE,
    clip_title TEXT NOT NULL,
    source_ref TEXT NOT NULL,
    questions_json TEXT NOT NULL,
    origin TEXT NOT NULL CHECK(origin IN ('ai_generated','deterministic_fallback')),
    model TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS clip_comprehension_attempts (
    id TEXT PRIMARY KEY,
    clip_id TEXT NOT NULL REFERENCES clip_comprehension(clip_id) ON DELETE CASCADE,
    question_id TEXT NOT NULL,
    response_text TEXT NOT NULL DEFAULT '',
    revealed_key_ideas INTEGER NOT NULL DEFAULT 0,
    grade INTEGER NOT NULL CHECK(grade BETWEEN 1 AND 4),
    verdict TEXT NOT NULL,
    is_delayed_first INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_comprehension_attempts_item
    ON clip_comprehension_attempts(clip_id, question_id, created_at DESC);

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
    UNION ALL
    SELECT 'comprehension' AS source, a.clip_id || ':' || a.question_id,
           'podcast_comprehension', NULL,
           a.created_at, a.id, a.response_text, 'comprehension_self_check', 1,
           a.revealed_key_ideas, NULL,
           CASE WHEN a.grade >= 3 THEN 1 ELSE 0 END,
           CASE WHEN a.grade >= 3 THEN 'self_assessed_pass' ELSE 'self_assessed_retry' END,
           NULL, a.grade, 'comprehension', 'sentence'
    FROM clip_comprehension_attempts a
)
SELECT *,
       row_number() OVER item AS repetition,
       unixepoch(created_at) - unixepoch(lag(created_at) OVER item) AS gap_seconds,
       lag(assisted) OVER item AS previous_assisted,
       lag(is_correct) OVER item AS previous_correct
FROM events
WINDOW item AS (PARTITION BY source, item_id ORDER BY julianday(created_at), id);
