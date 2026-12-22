-- One opaque reference per role, even when prompt and answer share a file.
-- Only the server knows the mapping; an installed pack can change later.
CREATE TABLE practice_presentation_audio (
    presentation_id TEXT NOT NULL,
    role TEXT NOT NULL CHECK(role IN ('prompt','answer')),
    asset_ref TEXT NOT NULL UNIQUE CHECK(length(asset_ref)=32),
    clip_id TEXT CHECK(clip_id IS NULL OR length(clip_id) BETWEEN 1 AND 96),
    origin TEXT NOT NULL CHECK(origin IN
        ('human_quebec','human_french','neural_tts_fr_ca','neural_tts_french')),
    asset_url TEXT NOT NULL,
    classification TEXT NOT NULL CHECK(classification IN ('classified','unclassified')),
    created_at TEXT NOT NULL,
    PRIMARY KEY(presentation_id,role),
    CHECK ((classification='classified')=(clip_id IS NOT NULL))
);
CREATE INDEX practice_audio_offer_age ON practice_presentation_audio(created_at);
CREATE TRIGGER practice_audio_immutable_offer BEFORE UPDATE ON practice_presentation_audio
BEGIN
    SELECT RAISE(ABORT,'immutable presentation audio');
END;

CREATE TABLE practice_audio_plays (
    id TEXT PRIMARY KEY NOT NULL CHECK(length(id)=32),
    asset_ref TEXT NOT NULL,
    trigger TEXT NOT NULL CHECK(trigger IN ('auto','manual')),
    status TEXT NOT NULL DEFAULT 'started' CHECK(status IN ('started','ended','interrupted','failed')),
    stale INTEGER NOT NULL DEFAULT 0 CHECK(stale IN (0,1)),
    duration_ms INTEGER NOT NULL DEFAULT 0 CHECK(duration_ms BETWEEN 0 AND 3600000),
    coverage_ms INTEGER NOT NULL DEFAULT 0 CHECK(coverage_ms BETWEEN 0 AND duration_ms),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    CHECK (status<>'started' OR (duration_ms=0 AND stale=0)),
    CHECK (status<>'ended' OR duration_ms>0)
);
CREATE INDEX practice_audio_play_asset ON practice_audio_plays(asset_ref,created_at);
CREATE INDEX practice_audio_play_age ON practice_audio_plays(created_at);

-- Preserve the cue distinction even after the 90-day receipts expire.
ALTER TABLE practice_exposures ADD COLUMN prompt_cue INTEGER NOT NULL DEFAULT 0
    CHECK(prompt_cue IN (0,1));

-- Only insertion creates an exposure. A duplicate delivery, terminal update,
-- or expiry of a play cannot change the spacing clock or assistance history.
CREATE TRIGGER practice_audio_start AFTER INSERT ON practice_audio_plays
BEGIN
    SELECT CASE WHEN NEW.status<>'started' OR NOT EXISTS (
        SELECT 1 FROM practice_presentation_audio a JOIN practice_exposures p
        ON p.id=a.presentation_id AND p.kind='presentation' WHERE a.asset_ref=NEW.asset_ref
    ) THEN RAISE(ABORT,'missing audio presentation') END;
    INSERT INTO practice_exposures
        (id,presentation_id,kind,set_id,slot_id,slot_index,exercise_id,skill_id,occurred_at,prompt_cue)
    SELECT NEW.id,p.id,'audio',p.set_id,p.slot_id,p.slot_index,p.exercise_id,p.skill_id,NEW.created_at,
           a.role='prompt' AND NOT EXISTS (
               SELECT 1 FROM practice_attempts t WHERE t.presentation_id=p.id AND t.is_first_attempt=1
                   AND julianday(t.created_at)<=julianday(NEW.created_at))
    FROM practice_presentation_audio a JOIN practice_exposures p ON p.id=a.presentation_id
    WHERE a.asset_ref=NEW.asset_ref;
END;

-- A prompt heard as part of retrieval is covered by that presentation and
-- its later submission. Unfinished listening and post-check replays still
-- independently reset spacing. Keep all other 0017 stream events verbatim.
DROP VIEW practice_exposure_stream;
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
FROM practice_exposures e
WHERE NOT e.prompt_cue OR NOT EXISTS (
    SELECT 1 FROM practice_attempts t WHERE t.presentation_id=e.presentation_id
        AND t.is_first_attempt=1 AND t.exercise_id=e.exercise_id AND t.set_id=e.set_id
        AND julianday(t.created_at)>=julianday(e.occurred_at)
);

CREATE TRIGGER practice_audio_terminal BEFORE UPDATE ON practice_audio_plays
WHEN OLD.status<>'started' OR NEW.status='started' OR NEW.id<>OLD.id
  OR NEW.asset_ref<>OLD.asset_ref OR NEW.trigger<>OLD.trigger OR NEW.created_at<>OLD.created_at
BEGIN
    SELECT RAISE(ABORT,'invalid audio transition');
END;

-- Client-reported media coverage is a proxy, never a grade. Count only a
-- natural end with >=90% unique coverage of one current, versioned asset.
CREATE VIEW practice_audio_observations AS
SELECT b.id,a.presentation_id,a.role,b.trigger,a.clip_id,a.origin,
       CASE WHEN b.stale THEN 'unclassified' ELSE a.classification END AS classification,
       b.status,b.stale,3 AS version,CASE WHEN b.status='started' THEN 1 ELSE 2 END AS revision,
       (b.status='ended' AND NOT b.stale AND a.clip_id IS NOT NULL
        AND b.coverage_ms*10>=b.duration_ms*9) AS completed,
       p.skill_id,p.exercise_id,p.set_id,p.slot_id,p.slot_index,
       b.duration_ms,b.coverage_ms,b.created_at,b.updated_at
FROM practice_audio_plays b JOIN practice_presentation_audio a ON a.asset_ref=b.asset_ref
JOIN practice_exposures p ON p.id=b.id AND p.kind='audio' AND p.presentation_id=a.presentation_id;
