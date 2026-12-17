-- Preserve the exact positional exercises in D1, never infer equivalence
-- from order, prompt or audio. Only saved slots and FSRS may retrieve them.
CREATE TABLE sofad_legacy_exercises (
    exercise_id TEXT PRIMARY KEY,
    exercise_json TEXT NOT NULL
);

CREATE TRIGGER archive_sofad_positional_exercises
BEFORE UPDATE OF skills_json ON private_practice_packs
WHEN OLD.pack_id GLOB 'sofad_cxn2_sa[1-9]' OR OLD.pack_id = 'sofad_cxn2_sa10'
BEGIN
    INSERT INTO sofad_legacy_exercises (exercise_id, exercise_json)
    SELECT json_extract(e.value, '$.id'), e.value
    FROM json_each(OLD.skills_json) s, json_each(s.value, '$.exercises') e
    WHERE json_extract(s.value, '$.id') IN (OLD.pack_id, OLD.pack_id || '_savoirs')
      AND json_extract(e.value, '$.skill_id') = json_extract(s.value, '$.id')
      AND json_extract(e.value, '$.id') GLOB json_extract(s.value, '$.id') || '_[0-9][0-9]'
    ON CONFLICT(exercise_id) DO NOTHING;
END;

-- Keep original text, word timings, review records, play history and R2
-- intact. A later human transcript can replace the marked draft in place.
CREATE VIEW published_media_clips AS
SELECT * FROM media_clips
WHERE NOT (id GLOB 'sofad_cxn2_*' AND transcript LIKE '[STT Whisper %');
