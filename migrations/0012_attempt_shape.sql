-- Additive derived shape metadata for separating full-sentence dictation from short recall.
-- NULL on legacy rows; never contains learner response text.
ALTER TABLE practice_attempts ADD COLUMN feature_tag TEXT;
ALTER TABLE practice_attempts ADD COLUMN expected_bucket TEXT;

DROP VIEW learning_history;
CREATE VIEW learning_history AS
WITH events AS (
    SELECT 'practice' AS source, exercise_id AS item_id, skill_id, set_id,
           created_at, id, response_text, task_type, is_first_attempt, assisted,
           assistance_detail_json, is_correct, verdict, error_category, computed_grade,
           feature_tag, expected_bucket
    FROM practice_attempts
    UNION ALL
    SELECT 'podcast', clip_id, 'podcast_active_listening', NULL,
           created_at, id, response_text, 'listening_cloze', 1, assisted,
           NULL, is_correct, verdict, NULL, computed_grade,
           NULL, NULL
    FROM podcast_attempts
)
SELECT *,
       row_number() OVER item AS repetition,
       unixepoch(created_at) - unixepoch(lag(created_at) OVER item) AS gap_seconds,
       lag(assisted) OVER item AS previous_assisted,
       lag(is_correct) OVER item AS previous_correct
FROM events
WINDOW item AS (PARTITION BY source, item_id ORDER BY julianday(created_at), id);
