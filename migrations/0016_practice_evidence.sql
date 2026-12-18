-- The review-mode flag describes the set, not the actual spacing. Measure
-- from the last exposure, including retries, reveals and assisted answers.
CREATE INDEX practice_item_time ON practice_attempts(exercise_id, julianday(created_at), id);
CREATE INDEX observation_exposure ON learning_observations(skill_id, exercise_id, julianday(created_at));
ALTER TABLE practice_active_set ADD COLUMN presented_at TEXT;
ALTER TABLE practice_attempts ADD COLUMN presented_at TEXT;
ALTER TABLE practice_attempts ADD COLUMN last_exposure_at TEXT;
ALTER TABLE practice_attempts ADD COLUMN primed INTEGER NOT NULL DEFAULT 0;
ALTER TABLE content_recall_attempts ADD COLUMN source_exposed_at TEXT;

-- When an unfinished snapshot expires, keep only the evidence exclusions,
-- not its ID, timings or interactions. 1 = same skill, 2 = same item.
CREATE TABLE previously_shown (
    skill_id TEXT NOT NULL, exercise_id TEXT NOT NULL, PRIMARY KEY(skill_id, exercise_id)
);
CREATE TRIGGER preserve_practice_exclusions BEFORE DELETE ON learning_observations
WHEN OLD.kind='exercise' AND json_extract(OLD.detail,'$.status') IN ('open','abandoned')
BEGIN
    UPDATE practice_attempts
    SET primed=max(primed, CASE WHEN exercise_id=OLD.exercise_id THEN 2 ELSE 1 END)
    WHERE skill_id=OLD.skill_id AND julianday(created_at)>=julianday(OLD.created_at)
      AND julianday(coalesce(presented_at,created_at))<julianday(OLD.created_at)+1
      AND OLD.id IS NOT CASE WHEN json_valid(assistance_detail_json)
                            THEN json_extract(assistance_detail_json,'$.observation_id') END;
    INSERT OR IGNORE INTO previously_shown(skill_id, exercise_id)
    SELECT OLD.skill_id, OLD.exercise_id
    WHERE OLD.skill_id IS NOT NULL AND OLD.exercise_id IS NOT NULL
      AND NOT EXISTS (SELECT 1 FROM practice_attempts a WHERE a.exercise_id=OLD.exercise_id
          AND (julianday(a.created_at)<julianday(OLD.created_at)
            OR (json_valid(a.assistance_detail_json) AND
                json_extract(a.assistance_detail_json,'$.observation_id')=OLD.id)));
END;

CREATE VIEW practice_evidence AS
WITH history AS (
    SELECT id, exercise_id, skill_id, set_id, created_at, is_first_attempt, assisted,
           is_correct, verdict, task_type, feature_tag, expected_bucket, is_fresh_production,
           predicted_retention, primed, coalesce(presented_at,created_at) AS shown_at,
           coalesce(last_exposure_at,created_at) AS exposed_at,
           CASE WHEN json_valid(assistance_detail_json) THEN assistance_detail_json ELSE '{}' END AS meta,
           lag(id) OVER item AS prior_id, lag(set_id) OVER item AS prior_set,
           lag(assisted) OVER item AS previous_assisted, lag(is_correct) OVER item AS previous_correct,
           round((julianday(coalesce(presented_at,created_at)) -
                  lag(julianday(coalesce(last_exposure_at,created_at))) OVER item)*86400000)/1000 AS gap_seconds
    FROM practice_attempts
    WINDOW item AS (PARTITION BY exercise_id ORDER BY julianday(created_at), id)
)
SELECT h.*,
       (is_first_attempt=1 AND assisted IN (0,1) AND is_correct IN (0,1)
        AND verdict IN ('exact','quebec_variant','minor_accent','unmet_requested_form','grammar_error')
        AND coalesce(task_type,'') <> 'self_assessed_open'
        AND coalesce(json_extract(meta,'$.remedial'),0)=0
        AND unixepoch(created_at) IS NOT NULL
        AND NOT EXISTS (
            SELECT 1 FROM learner_feedback f WHERE f.exercise_id=h.exercise_id
              AND f.category IN ('grading','audio','content')
              AND (f.resolved_at IS NULL OR julianday(h.created_at)<=julianday(f.resolved_at))
        )) AS valid,
       (gap_seconds >= 86400 AND prior_set <> set_id AND primed<2
        AND julianday(created_at)-julianday(shown_at) BETWEEN 0 AND 1 AND NOT EXISTS (
           SELECT 1 FROM learning_observations o
           WHERE o.skill_id=h.skill_id AND o.exercise_id=h.exercise_id AND o.kind='exercise'
              AND julianday(o.created_at)>julianday(h.shown_at)-1
             AND julianday(o.created_at)<=julianday(h.created_at)
             AND o.id IS NOT json_extract(h.meta,'$.observation_id')
             AND json_extract(o.detail,'$.status') IN ('open','abandoned')
       )) AS delayed,
       json_extract(meta,'$.observation_id') AS observation_id
FROM history h;

-- At most one vote per set. Contradictory evidence within a set is not
-- independent evidence of a lapse.
CREATE VIEW practice_recall_evidence AS
WITH votes AS (
    SELECT exercise_id, set_id, max(is_correct) AS recalled
    FROM practice_evidence
    WHERE valid AND delayed AND assisted=0
    GROUP BY exercise_id, set_id
)
SELECT exercise_id, count(*) AS samples, sum(recalled) AS recalled
FROM votes GROUP BY exercise_id HAVING count(*) >= 5 AND 2*sum(recalled) < count(*);

-- An audio drill and its transcript cloze expose the same passage.
-- Measure from the latest exposure across both, including initial encoding,
-- but require an earlier check of the same drill (or cloze encoding).
CREATE VIEW passage_evidence AS
WITH events AS (
    SELECT 'podcast' AS source, clip_id AS item_id, 'podcast_clip' AS source_type,
           clip_id AS source_id, 'podcast_active_listening' AS skill_id, 'listening_cloze' AS task_type,
           NULL AS feature_tag, NULL AS expected_bucket, id, created_at, NULL AS source_exposed_at,
           1 AS is_first_attempt, assisted, is_correct, verdict, 0 AS position
    FROM podcast_attempts
    UNION ALL
    SELECT 'content', exercise_id, source_type, source_id, skill_id, 'content_cloze',
           'content_recall', expected_bucket, exercise_id, created_at, NULL, 0, 1, 0, 'encoding', 1
    FROM content_recall_items
    UNION ALL
    SELECT 'content', a.exercise_id, c.source_type, c.source_id, a.skill_id, 'content_cloze',
           'content_recall', c.expected_bucket, a.id, a.created_at, a.source_exposed_at,
           a.is_first_attempt, a.assisted, a.is_correct, a.verdict, 2
    FROM content_recall_attempts a JOIN content_recall_items c USING (exercise_id)
), history AS (
    SELECT *, lag(assisted) OVER passage AS previous_assisted,
           lag(is_correct) OVER passage AS previous_correct,
           lag(julianday(created_at)) OVER passage AS prior_time,
           lag(id) OVER (PARTITION BY source,item_id ORDER BY julianday(created_at),position,id) AS prior_id
    FROM events
    WINDOW passage AS (PARTITION BY source_type,source_id ORDER BY julianday(created_at),position,id)
)
SELECT *, round((julianday(created_at)-max(prior_time,coalesce(julianday(source_exposed_at),0)))*86400000)/1000 AS gap_seconds
FROM history WHERE prior_id IS NOT NULL;

-- The progress label and the review use the same denominator.
CREATE VIEW delayed_checks AS
SELECT 'practice' AS source, exercise_id AS item_id, skill_id, task_type, feature_tag,
       expected_bucket, previous_assisted, previous_correct, gap_seconds, is_correct,
       valid AND assisted=0 AS objective,
       verdict IN ('uncertain_wording','needs_self_check') AS uncertain
FROM practice_evidence WHERE delayed AND is_first_attempt=1
UNION ALL
SELECT source, item_id, skill_id, task_type, feature_tag, expected_bucket,
       previous_assisted, previous_correct, gap_seconds, is_correct, 1, 0
FROM passage_evidence h
WHERE gap_seconds>=86400 AND is_first_attempt=1 AND assisted=0 AND is_correct IN (0,1)
  AND verdict IN ('exact','quebec_variant','minor_accent','unmet_requested_form','grammar_error')
  AND NOT EXISTS (
      SELECT 1 FROM learner_feedback f WHERE f.category IN ('grading','audio','content')
        AND (f.resolved_at IS NULL OR julianday(h.created_at)<=julianday(f.resolved_at))
        AND ((h.source_type='podcast_clip' AND f.clip_id=h.source_id)
          OR (h.source='content' AND f.exercise_id=h.item_id))
  );

CREATE VIEW delayed_skill_evidence AS
SELECT count(DISTINCT CASE WHEN objective THEN skill_id END) AS assessed_skills,
       count(DISTINCT CASE WHEN objective AND is_correct=1 THEN skill_id END) AS succeeded_unaided_skills,
       coalesce(sum(uncertain),0) AS uncertain_observations,
       count(CASE WHEN objective THEN 1 END) AS observations,
       count(CASE WHEN objective AND is_correct=1 THEN 1 END) AS recalled
FROM delayed_checks;
