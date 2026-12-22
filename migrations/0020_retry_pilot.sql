-- Only a server-assigned first miss belongs to the pilot. Keep the boundary
-- independent of optional, expiring browser observations and malformed history.
CREATE INDEX IF NOT EXISTS practice_retry_pilot ON practice_attempts(created_at)
WHERE CASE WHEN json_valid(assistance_detail_json)
           THEN json_extract(assistance_detail_json,'$.retry_arm') END IS NOT NULL;

CREATE VIEW retry_pilot_origins AS
SELECT id, created_at, json_extract(assistance_detail_json,'$.retry_arm') AS arm
FROM practice_attempts
WHERE CASE WHEN json_valid(assistance_detail_json)
           THEN json_extract(assistance_detail_json,'$.retry_arm') END IN ('retry_first','reveal_first')
  AND is_first_attempt=1 AND is_correct=0;
