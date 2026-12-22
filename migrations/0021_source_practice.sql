-- Publication switches one pointer after all dependencies are staged.
CREATE TABLE source_active (
    singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
    release_id TEXT NOT NULL
);
CREATE TABLE source_cards (
    release_id TEXT NOT NULL,
    id TEXT NOT NULL,
    mode TEXT NOT NULL CHECK(mode IN ('dictation','cloze')),
    version TEXT NOT NULL,
    qc_level TEXT NOT NULL,
    origin TEXT NOT NULL CHECK(origin IN ('human_original','reviewed_adaptation','source_matched')),
    audio_origin TEXT NOT NULL CHECK(audio_origin IN ('human','attributed','tts')),
    audio_sha256 TEXT NOT NULL CHECK(length(audio_sha256)=64),
    payload TEXT NOT NULL CHECK(json_valid(payload)),
    PRIMARY KEY(release_id,id,mode)
);
CREATE INDEX source_band ON source_cards(release_id,qc_level,mode);
-- History is independent of release membership. Different modes never share grades.
CREATE TABLE source_attempts (
    id TEXT NOT NULL,
    mode TEXT NOT NULL,
    attempt INTEGER NOT NULL,
    release_id TEXT NOT NULL,
    version TEXT NOT NULL,
    matched INTEGER NOT NULL,
    revealed INTEGER NOT NULL DEFAULT 0,
    due INTEGER NOT NULL,
    transition_json TEXT NOT NULL,
    PRIMARY KEY(id,mode,attempt)
);
CREATE INDEX source_version_history ON source_attempts(id,mode,version,attempt);
CREATE VIEW current_source_cards AS
SELECT c.*,coalesce((SELECT MAX(n.attempt) FROM source_attempts n
    WHERE n.id=c.id AND n.mode=c.mode),0) attempts, a.due,a.transition_json
FROM source_active r JOIN source_cards c USING(release_id)
LEFT JOIN source_attempts a ON a.id=c.id AND a.mode=c.mode
    AND a.attempt=(SELECT MAX(h.attempt) FROM source_attempts h
                   WHERE h.id=c.id AND h.mode=c.mode AND h.version=c.version);
