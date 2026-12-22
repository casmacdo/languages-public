-- Scaffolded attempts are practice exposures, not independent recurring misses.
DROP VIEW IF EXISTS recurring_misses;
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
      AND CASE WHEN json_valid(r.assistance_detail_json)
               THEN coalesce(json_extract(r.assistance_detail_json,'$.remedial'),0)
               ELSE 0 END = 0
      AND NOT EXISTS (SELECT 1 FROM learner_feedback f
                      WHERE f.exercise_id = r.exercise_id
                        AND (f.resolved_at IS NULL OR julianday(r.created_at)<=julianday(f.resolved_at))
                        AND f.category IN ('audio','grading','content'))
)
SELECT skill_id, error_category, count(*) AS missed_sets, max(created_at) AS last_miss,
       json_group_array(json_object('exercise',exercise_id,'answer',response_text,
                                    'time',created_at)) AS examples
FROM misses WHERE in_set = 1
GROUP BY skill_id, error_category HAVING count(*) >= 2;
