-- Single-learner, private operational data. Never import learner text as curriculum.
CREATE TABLE learner_feedback (
    id TEXT PRIMARY KEY,
    created_at TEXT NOT NULL,
    surface TEXT NOT NULL,
    category TEXT NOT NULL,
    comment TEXT NOT NULL,
    set_id TEXT,
    skill_id TEXT,
    exercise_id TEXT,
    clip_id TEXT,
    audio_path TEXT,
    position_ms INTEGER,
    resolved_at TEXT
);
CREATE INDEX feedback_queue ON learner_feedback(resolved_at, created_at);

CREATE TABLE podcast_attempts (
    id TEXT PRIMARY KEY,
    created_at TEXT NOT NULL,
    clip_id TEXT NOT NULL,
    response_text TEXT NOT NULL,
    assisted INTEGER,
    is_correct INTEGER NOT NULL,
    verdict TEXT NOT NULL,
    computed_grade INTEGER NOT NULL,
    memory_json TEXT NOT NULL,
    next_review_at TEXT NOT NULL
);
CREATE INDEX podcast_history ON podcast_attempts(clip_id, created_at DESC);
CREATE INDEX practice_recency ON practice_attempts(created_at DESC);
CREATE INDEX feedback_exercise ON learner_feedback(exercise_id, resolved_at);

-- Repeated independent misses, not repairs, reveals, uncertain wording or disputed items.
CREATE VIEW recurring_misses AS
WITH recent AS (
    SELECT * FROM practice_attempts
    WHERE created_at >= strftime('%Y-%m-%dT%H:%M:%S','now','-30 days')
    ORDER BY created_at DESC LIMIT 500
), misses AS (
    SELECT *, row_number() OVER (
        PARTITION BY skill_id, error_category, set_id ORDER BY created_at DESC, id
    ) AS in_set
    FROM recent r
    WHERE is_first_attempt = 1 AND assisted = 0 AND is_correct = 0
      AND verdict IN ('grammar_error','unmet_requested_form','minor_accent')
      AND response_text <> '' AND error_category IS NOT NULL
      AND NOT EXISTS (SELECT 1 FROM learner_feedback f
                      WHERE f.exercise_id = r.exercise_id
                        AND (f.resolved_at IS NULL OR julianday(r.created_at) <= julianday(f.resolved_at))
                        AND f.category IN ('audio','grading','content'))
)
SELECT skill_id, error_category, count(*) AS missed_sets, max(created_at) AS last_miss,
       json_group_array(json_object('exercise',exercise_id,'answer',response_text,
                                    'time',created_at)) AS examples
FROM misses WHERE in_set = 1
GROUP BY skill_id, error_category HAVING count(*) >= 2;

-- Count every graded exposure (including repairs) before filtering for delayed recall.
CREATE VIEW learning_history AS
WITH events AS (
    SELECT 'practice' AS source, exercise_id AS item_id, skill_id, set_id,
           created_at, id, response_text, task_type, is_first_attempt, assisted,
           assistance_detail_json, is_correct, verdict, error_category, computed_grade
    FROM practice_attempts
    UNION ALL
    SELECT 'podcast', clip_id, 'podcast_active_listening', NULL,
           created_at, id, response_text, 'listening_cloze', 1, assisted,
           NULL, is_correct, verdict, NULL, computed_grade
    FROM podcast_attempts
)
SELECT *,
       row_number() OVER item AS repetition,
       unixepoch(created_at) - unixepoch(lag(created_at) OVER item) AS gap_seconds,
       lag(assisted) OVER item AS previous_assisted,
       lag(is_correct) OVER item AS previous_correct
FROM events
WINDOW item AS (PARTITION BY source, item_id ORDER BY julianday(created_at), id);
