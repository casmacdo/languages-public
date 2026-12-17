-- Placement estimates for existing recordings, not curriculum keys. Keep the
-- index empty until local review of the transcript, target and audio bounds.
CREATE TABLE podcast_path_clips (
    clip_id TEXT PRIMARY KEY REFERENCES media_clips(id) ON DELETE CASCADE,
    band TEXT NOT NULL CHECK (band IN ('A1','A2')),
    target_start_ms INTEGER NOT NULL,
    target_end_ms INTEGER NOT NULL CHECK (target_end_ms > target_start_ms)
);
ALTER TABLE podcast_attempts ADD COLUMN path_skill TEXT;
ALTER TABLE podcast_attempts ADD COLUMN path_reason TEXT;
CREATE INDEX podcast_path_history ON podcast_attempts(created_at DESC) WHERE path_skill IS NOT NULL;

CREATE VIEW podcast_path_pool AS
SELECT c.id,c.source_id,c.start_ms,c.end_ms,c.play_count,c.created_at,c.transcript,c.word_timestamps_json,c.wpm,
       s.title AS source_title, s.dialect AS source_dialect, coalesce(f.name,s.title) AS feed_name,
       p.band,p.target_start_ms,p.target_end_ms,a.next_review_at
FROM podcast_path_clips p
JOIN published_media_clips c ON c.id=p.clip_id
JOIN media_sources s ON s.id=c.source_id
LEFT JOIN podcast_feeds f ON f.id=s.feed_id
LEFT JOIN podcast_attempts a ON a.id=(
    SELECT id FROM podcast_attempts WHERE clip_id=p.clip_id ORDER BY created_at DESC,id DESC LIMIT 1)
WHERE s.dialect='fr-QC' AND c.byte_size>0 AND c.end_ms-c.start_ms>=p.target_end_ms
  AND (a.id IS NULL OR (unixepoch(a.next_review_at)<=unixepoch('now')
       AND unixepoch(a.created_at)<=unixepoch('now','-1 day')))
  AND NOT EXISTS (SELECT 1 FROM learner_feedback WHERE clip_id=c.id AND resolved_at IS NULL
                  AND category IN ('audio','content','grading'))
  AND NOT EXISTS (SELECT 1 FROM podcast_attempts WHERE path_skill IS NOT NULL
                  AND unixepoch(created_at)>unixepoch('now','-1 day'));
