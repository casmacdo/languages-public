-- Server-owned presentation and exposure identities. Client telemetry never
-- establishes objective cold-recall eligibility.
DROP VIEW IF EXISTS delayed_skill_evidence;
DROP VIEW IF EXISTS delayed_checks;
DROP VIEW IF EXISTS practice_recall_evidence;
DROP VIEW IF EXISTS practice_evidence;
DROP VIEW IF EXISTS passage_evidence;

ALTER TABLE practice_active_set ADD COLUMN presentation_id TEXT;
ALTER TABLE practice_attempts ADD COLUMN presentation_id TEXT;
ALTER TABLE learning_observations ADD COLUMN updated_at TEXT;
ALTER TABLE podcast_attempts ADD COLUMN encounter_id TEXT;
ALTER TABLE podcast_attempts ADD COLUMN is_first_attempt INTEGER NOT NULL DEFAULT 1;
ALTER TABLE podcast_attempts ADD COLUMN primed INTEGER NOT NULL DEFAULT 0;
ALTER TABLE content_recall_attempts ADD COLUMN encounter_id TEXT;
ALTER TABLE content_recall_attempts ADD COLUMN primed INTEGER NOT NULL DEFAULT 0;
UPDATE learning_observations SET updated_at=created_at WHERE updated_at IS NULL;

CREATE TABLE practice_exposures (
    id TEXT PRIMARY KEY,
    presentation_id TEXT,
    kind TEXT NOT NULL CHECK(kind IN ('presentation','help','source','reveal','audio')),
    set_id TEXT NOT NULL,
    slot_id INTEGER NOT NULL,
    slot_index INTEGER NOT NULL,
    exercise_id TEXT NOT NULL,
    skill_id TEXT NOT NULL,
    occurred_at TEXT NOT NULL
);
CREATE INDEX practice_exposure_item ON practice_exposures(exercise_id, julianday(occurred_at), id);
CREATE INDEX practice_exposure_presentation ON practice_exposures(presentation_id, julianday(occurred_at));
CREATE UNIQUE INDEX practice_one_first_attempt_per_presentation
    ON practice_attempts(presentation_id)
    WHERE presentation_id IS NOT NULL AND is_first_attempt=1;

CREATE TABLE passage_encounters (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK(kind IN ('podcast_drill','content_recall','content_encoding','source_read')),
    source_type TEXT NOT NULL,
    source_id TEXT NOT NULL,
    exercise_id TEXT,
    skill_id TEXT NOT NULL,
    occurred_at TEXT NOT NULL
);
CREATE INDEX passage_encounter_source ON passage_encounters(source_type, source_id, julianday(occurred_at), id);
CREATE INDEX passage_encounter_item ON passage_encounters(exercise_id, kind, julianday(occurred_at));
CREATE UNIQUE INDEX podcast_one_first_attempt_per_encounter
    ON podcast_attempts(encounter_id)
    WHERE encounter_id IS NOT NULL AND is_first_attempt=1;
CREATE UNIQUE INDEX content_one_first_attempt_per_encounter
    ON content_recall_attempts(encounter_id)
    WHERE encounter_id IS NOT NULL AND is_first_attempt=1;

CREATE VIEW practice_observation_exposures AS
SELECT o.id AS event_id,o.skill_id,o.exercise_id,o.created_at AS first_seen_at,
       coalesce(o.updated_at,o.created_at) AS last_seen_at,
       json_extract(o.detail,'$.status') AS status,
       EXISTS (SELECT 1 FROM practice_exposures p
               WHERE p.id=o.id AND p.kind='presentation') AS bound
FROM learning_observations o WHERE o.kind='exercise';

DROP TRIGGER IF EXISTS preserve_practice_exclusions;
CREATE TRIGGER preserve_practice_exclusions BEFORE DELETE ON learning_observations
WHEN OLD.kind='exercise' AND (
    json_extract(OLD.detail,'$.status') IN ('open','abandoned')
    OR NOT EXISTS (SELECT 1 FROM practice_exposures p
                   WHERE p.id=OLD.id AND p.kind='presentation')
)
BEGIN
    UPDATE practice_attempts
    SET primed=max(primed,CASE WHEN exercise_id=OLD.exercise_id THEN 2 ELSE 1 END)
    WHERE skill_id=OLD.skill_id
      AND julianday(OLD.created_at)<=julianday(created_at)
      AND julianday(coalesce(OLD.updated_at,OLD.created_at))>
          julianday(coalesce(presented_at,created_at))-1
      AND OLD.id IS NOT presentation_id;
    INSERT OR IGNORE INTO previously_shown(skill_id,exercise_id)
    SELECT OLD.skill_id,OLD.exercise_id
    WHERE OLD.skill_id IS NOT NULL AND OLD.exercise_id IS NOT NULL
      AND NOT EXISTS (SELECT 1 FROM practice_attempts a WHERE a.exercise_id=OLD.exercise_id
        AND (julianday(a.created_at)<julianday(OLD.created_at)
          OR a.presentation_id=OLD.id
          OR (a.presentation_id IS NULL AND json_valid(a.assistance_detail_json)
              AND json_extract(a.assistance_detail_json,'$.observation_id')=OLD.id)));
END;

-- Expiry retains only opaque item exclusions, never learner text or timing
-- needed to reconstruct an interaction.
CREATE TRIGGER preserve_practice_exposure_exclusions BEFORE DELETE ON practice_exposures
BEGIN
    INSERT OR IGNORE INTO previously_shown(skill_id,exercise_id)
    SELECT OLD.skill_id,OLD.exercise_id
    WHERE NOT EXISTS (SELECT 1 FROM practice_attempts a WHERE a.exercise_id=OLD.exercise_id
      AND (julianday(a.created_at)<julianday(OLD.occurred_at)
        OR a.presentation_id=OLD.id OR a.presentation_id=OLD.presentation_id));
    UPDATE practice_attempts
    SET primed=max(primed,CASE WHEN exercise_id=OLD.exercise_id THEN 2 ELSE 1 END)
    WHERE skill_id=OLD.skill_id
      AND julianday(created_at)>=julianday(OLD.occurred_at)
      AND (OLD.kind<>'presentation' OR OLD.id IS NOT presentation_id);
END;
CREATE TRIGGER preserve_passage_exposure_exclusions BEFORE DELETE ON passage_encounters
BEGIN
    INSERT OR IGNORE INTO previously_shown(skill_id,exercise_id)
    VALUES (OLD.skill_id,coalesce(OLD.exercise_id,OLD.source_type||':'||OLD.source_id));
    UPDATE podcast_attempts SET primed=2
    WHERE clip_id=OLD.source_id AND OLD.source_type='podcast_clip'
      AND julianday(created_at)>=julianday(OLD.occurred_at)
      AND (OLD.kind<>'podcast_drill' OR OLD.id IS NOT encounter_id);
    UPDATE content_recall_attempts SET primed=2
    WHERE exercise_id IN (SELECT exercise_id FROM content_recall_items
                          WHERE source_type=OLD.source_type AND source_id=OLD.source_id)
      AND julianday(created_at)>=julianday(OLD.occurred_at)
      AND (OLD.kind NOT IN ('podcast_drill','content_recall') OR OLD.id IS NOT encounter_id);
END;

CREATE VIEW practice_exposure_stream AS
SELECT 'attempt' AS kind,'attempt:'||id AS event_id,presentation_id,set_id,
       NULL AS slot_id,exercise_id,skill_id,created_at AS occurred_at,2 AS position
FROM practice_attempts
UNION ALL
SELECT 'attempt_exposure','exposure:'||id,presentation_id,set_id,NULL,
       exercise_id,skill_id,last_exposure_at,3
FROM practice_attempts WHERE last_exposure_at IS NOT NULL
UNION ALL
SELECT kind,id,presentation_id,set_id,slot_id,exercise_id,skill_id,occurred_at,
       CASE WHEN kind='presentation' THEN 0 ELSE 1 END
FROM practice_exposures;

CREATE VIEW practice_evidence AS
WITH attempt_history AS (
    SELECT a.*,
           CASE WHEN json_valid(assistance_detail_json) THEN assistance_detail_json ELSE '{}' END AS meta,
           lag(id) OVER item AS prior_id,
           lag(assisted) OVER item AS previous_assisted,
           lag(is_correct) OVER item AS previous_correct
    FROM practice_attempts a
    WINDOW item AS (PARTITION BY exercise_id ORDER BY julianday(created_at),id)
), presentation_history AS (
    SELECT s.*,
           lag(set_id) OVER item AS prior_set,
           lag(occurred_at) OVER item AS prior_exposure,
           lag(event_id) OVER item AS prior_event,
           lead(event_id) OVER item AS next_event,
           lead(occurred_at) OVER item AS next_exposure
    FROM practice_exposure_stream s
    WINDOW item AS (PARTITION BY exercise_id ORDER BY julianday(occurred_at),position,event_id)
), history AS (
    SELECT h.*,cur.occurred_at AS shown_at,p.prior_set,p.prior_exposure,p.prior_event,
           p.next_event,p.next_exposure,
           round((julianday(cur.occurred_at)-julianday(p.prior_exposure))*86400000)/1000 AS gap_seconds,
           coalesce(h.last_exposure_at,h.created_at) AS exposed_at,
           h.presentation_id AS observation_id
    FROM attempt_history h
    LEFT JOIN practice_exposures cur ON cur.id=h.presentation_id AND cur.kind='presentation'
    LEFT JOIN presentation_history p ON p.event_id=cur.id AND p.kind='presentation'
)
SELECT h.*,
       (is_first_attempt=1 AND assisted IN (0,1) AND is_correct IN (0,1)
        AND h.skill_id<>'' AND length(h.skill_id)<=96
        AND h.skill_id NOT GLOB '*[^A-Za-z0-9_.:-]*'
        AND verdict IN ('exact','quebec_variant','minor_accent','unmet_requested_form','grammar_error')
        AND coalesce(task_type,'')<>'self_assessed_open'
        AND coalesce(json_extract(meta,'$.remedial'),0)=0
        AND unixepoch(created_at) IS NOT NULL
        AND NOT EXISTS (
            SELECT 1 FROM learner_feedback f WHERE f.exercise_id=h.exercise_id
              AND f.category IN ('grading','audio','content')
              AND (f.resolved_at IS NULL OR julianday(h.created_at)<=julianday(f.resolved_at))
        )) AS valid,
       (h.presentation_id IS NOT NULL AND h.shown_at IS NOT NULL
        AND unixepoch(h.shown_at) IS NOT NULL
        AND h.prior_event IS NOT NULL AND h.prior_set IS NOT NULL AND h.prior_set<>h.set_id
        AND julianday(h.shown_at)-julianday(h.prior_exposure)>=1
        AND h.primed<2
        AND julianday(h.created_at)-julianday(h.shown_at) BETWEEN 0 AND 1
        AND (h.next_exposure IS NULL OR julianday(h.next_exposure)>julianday(h.created_at)
             OR h.next_event IN ('attempt:'||h.id,'exposure:'||h.id))
        AND NOT EXISTS (
            SELECT 1 FROM practice_observation_exposures o
            WHERE o.skill_id=h.skill_id AND o.exercise_id=h.exercise_id
              AND o.event_id IS NOT h.presentation_id
              AND julianday(o.first_seen_at)<=julianday(h.created_at)
              AND julianday(o.last_seen_at)>julianday(h.shown_at)-1
              AND (o.status IN ('open','abandoned') OR o.bound=0)
        )) AS delayed
FROM history h;

CREATE VIEW practice_recall_evidence AS
WITH votes AS (
    SELECT exercise_id,set_id,max(is_correct) AS recalled
    FROM practice_evidence
    WHERE valid AND delayed AND assisted=0
    GROUP BY exercise_id,set_id
)
SELECT exercise_id,count(*) AS samples,sum(recalled) AS recalled
FROM votes GROUP BY exercise_id HAVING count(*)>=5 AND 2*sum(recalled)<count(*);

CREATE VIEW passage_exposure_stream AS
SELECT 'attempt' AS kind,'attempt:'||a.id AS event_id,a.encounter_id,
       'podcast' AS source,a.clip_id AS item_id,'podcast_clip' AS source_type,a.clip_id AS source_id,
       coalesce(enc.skill_id,'podcast_active_listening') AS skill_id,'listening_cloze' AS task_type,
       NULL AS feature_tag,NULL AS expected_bucket,a.created_at AS occurred_at,2 AS position,
       a.assisted,a.is_correct,a.verdict,a.is_first_attempt
FROM podcast_attempts a
LEFT JOIN passage_encounters enc ON enc.id=a.encounter_id AND enc.kind='podcast_drill'
UNION ALL
SELECT 'attempt','attempt:'||a.id,a.encounter_id,'content',a.exercise_id,c.source_type,c.source_id,
       a.skill_id,'content_cloze','content_recall',c.expected_bucket,a.created_at,2,
       a.assisted,a.is_correct,a.verdict,a.is_first_attempt
FROM content_recall_attempts a JOIN content_recall_items c USING(exercise_id)
UNION ALL
SELECT 'content_encoding','legacy_encoding:'||c.exercise_id,NULL,'content',c.exercise_id,
       c.source_type,c.source_id,c.skill_id,'content_cloze','content_recall',c.expected_bucket,
       c.created_at,1,1,0,'encoding',1
FROM content_recall_items c
WHERE NOT EXISTS (SELECT 1 FROM passage_encounters e
                  WHERE e.kind='content_encoding' AND e.exercise_id=c.exercise_id)
UNION ALL
SELECT 'source_read','legacy_source:'||a.id,NULL,'content',a.exercise_id,c.source_type,c.source_id,
       a.skill_id,'content_cloze','content_recall',c.expected_bucket,a.source_exposed_at,0,
       NULL,NULL,NULL,0
FROM content_recall_attempts a JOIN content_recall_items c USING(exercise_id)
WHERE a.source_exposed_at IS NOT NULL
UNION ALL
SELECT e.kind,e.id,
       CASE WHEN e.kind IN ('podcast_drill','content_recall','content_encoding') THEN e.id ELSE NULL END,
       CASE WHEN e.kind='podcast_drill' THEN 'podcast' ELSE 'content' END,
       coalesce(e.exercise_id,e.source_id),e.source_type,e.source_id,e.skill_id,
       CASE WHEN e.kind='podcast_drill' THEN 'listening_cloze' ELSE 'content_cloze' END,
       CASE WHEN e.kind='podcast_drill' THEN NULL ELSE 'content_recall' END,
       NULL,e.occurred_at,CASE WHEN e.kind='content_encoding' THEN 1 ELSE 0 END,
       CASE WHEN e.kind='content_encoding' THEN 1 ELSE NULL END,
       CASE WHEN e.kind='content_encoding' THEN 0 ELSE NULL END,
       CASE WHEN e.kind='content_encoding' THEN 'encoding' ELSE NULL END,
       CASE WHEN e.kind='content_encoding' THEN 1 ELSE 0 END
FROM passage_encounters e;

CREATE VIEW passage_evidence AS
WITH gradable_history AS (
    SELECT g.*,
           lag(encounter_id) OVER passage AS prior_encounter_id,
           lag(event_id) OVER passage AS prior_gradable_event,
           lag(assisted) OVER passage AS previous_assisted,
           lag(is_correct) OVER passage AS previous_correct
    FROM passage_exposure_stream g
    WHERE g.kind IN ('attempt','content_encoding')
    WINDOW passage AS (
        PARTITION BY source_type,source_id
        ORDER BY julianday(occurred_at),position,event_id
    )
), presentation_history AS (
    SELECT s.*,lag(occurred_at) OVER passage AS prior_exposure,
           lag(event_id) OVER passage AS prior_event,
           lead(event_id) OVER passage AS next_event,
           lead(occurred_at) OVER passage AS next_exposure
    FROM passage_exposure_stream s
    WINDOW passage AS (
        PARTITION BY source_type,source_id ORDER BY julianday(occurred_at),position,event_id
    )
), history AS (
    SELECT g.*,substr(g.event_id,9) AS id,g.occurred_at AS created_at,
           coalesce(pa.primed,ca.primed,0) AS primed,
           cur.occurred_at AS shown_at,p.prior_exposure,p.prior_event,p.next_event,p.next_exposure,
           round((julianday(cur.occurred_at)-julianday(p.prior_exposure))*86400000)/1000 AS gap_seconds
    FROM gradable_history g
    LEFT JOIN podcast_attempts pa ON g.source='podcast' AND pa.id=substr(g.event_id,9)
    LEFT JOIN content_recall_attempts ca ON g.source='content' AND ca.id=substr(g.event_id,9)
    LEFT JOIN passage_encounters cur ON cur.id=g.encounter_id
      AND cur.kind IN ('podcast_drill','content_recall')
    LEFT JOIN presentation_history p ON p.event_id=cur.id
    WHERE g.kind='attempt'
)
SELECT h.*,
       (h.encounter_id IS NOT NULL AND h.shown_at IS NOT NULL AND h.primed<2
        AND h.skill_id<>'' AND length(h.skill_id)<=96
        AND h.skill_id NOT GLOB '*[^A-Za-z0-9_.:-]*'
        AND unixepoch(h.shown_at) IS NOT NULL
        AND h.prior_gradable_event IS NOT NULL AND h.prior_encounter_id IS NOT NULL
        AND h.prior_encounter_id<>h.encounter_id
        AND julianday(h.shown_at)-julianday(h.prior_exposure)>=1
        AND julianday(h.created_at)-julianday(h.shown_at) BETWEEN 0 AND 1
        AND (h.next_exposure IS NULL OR julianday(h.next_exposure)>julianday(h.created_at)
             OR h.next_event='attempt:'||h.id)) AS delayed
FROM history h;

CREATE VIEW delayed_checks AS
SELECT 'practice' AS source,exercise_id AS item_id,skill_id,task_type,feature_tag,
       expected_bucket,previous_assisted,previous_correct,gap_seconds,is_correct,
       valid AND assisted=0 AS objective,
       verdict IN ('uncertain_wording','needs_self_check') AS uncertain
FROM practice_evidence WHERE delayed AND is_first_attempt=1
UNION ALL
SELECT source,item_id,skill_id,task_type,feature_tag,expected_bucket,
       previous_assisted,previous_correct,gap_seconds,is_correct,1,0
FROM passage_evidence h
WHERE delayed AND is_first_attempt=1 AND assisted=0 AND is_correct IN (0,1)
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
