-- Private Spotify OAuth state for French podcast/audio immersion tracking.
-- Single-learner singleton row; deduplicated listening sessions are written to external_media_logs.
CREATE TABLE IF NOT EXISTS spotify_connection (
    singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
    refresh_token TEXT NOT NULL,
    access_token TEXT NOT NULL DEFAULT '',
    expires_at TEXT NOT NULL DEFAULT '',
    account_label TEXT NOT NULL DEFAULT '',
    tracked_show_ids_json TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(tracked_show_ids_json)),
    last_sync_at TEXT,
    last_sync_summary_json TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(last_sync_summary_json)),
    updated_at TEXT NOT NULL
);
