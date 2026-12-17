-- Languages initial D1 schema

CREATE TABLE IF NOT EXISTS items (
    id TEXT PRIMARY KEY,
    type TEXT NOT NULL CHECK(type IN ('word', 'chunk', 'grammar')),
    french TEXT NOT NULL,
    lemma_key TEXT NOT NULL,
    spoken_form TEXT,
    english TEXT NOT NULL,
    register TEXT NOT NULL DEFAULT 'neutral' CHECK(register IN ('formal', 'neutral', 'spoken', 'quebec')),
    cefr_band TEXT NOT NULL CHECK(cefr_band IN ('A1', 'A2', 'B1', 'B2', 'C1')),
    grammar_cluster TEXT,
    frequency_rank INTEGER
);

CREATE TABLE IF NOT EXISTS user_progress (
    item_id TEXT NOT NULL REFERENCES items(id),
    modality TEXT NOT NULL CHECK(modality IN ('reading', 'listening', 'production')),
    stability REAL NOT NULL DEFAULT 0.0,
    difficulty REAL NOT NULL DEFAULT 5.0,
    reps INTEGER NOT NULL DEFAULT 0,
    lapses INTEGER NOT NULL DEFAULT 0,
    state TEXT NOT NULL DEFAULT 'new' CHECK(state IN ('new', 'learning', 'review', 'relearning')),
    last_review_at TEXT,
    next_review_at TEXT,
    PRIMARY KEY (item_id, modality)
);

CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY,
    started_at TEXT NOT NULL,
    ended_at TEXT,
    focus TEXT,
    target_minutes INTEGER NOT NULL,
    summary TEXT,
    status TEXT NOT NULL DEFAULT 'active' CHECK(status IN ('active', 'completed', 'abandoned'))
);

CREATE TABLE IF NOT EXISTS turn_logs (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL REFERENCES sessions(id),
    item_id TEXT NOT NULL REFERENCES items(id),
    modality TEXT NOT NULL CHECK(modality IN ('reading', 'listening', 'production')),
    recalled INTEGER NOT NULL,
    needed_hint INTEGER NOT NULL,
    primed_in_prompt INTEGER NOT NULL,
    error_severity TEXT NOT NULL CHECK(error_severity IN ('none', 'minor', 'major')),
    computed_grade INTEGER NOT NULL CHECK(computed_grade IN (1, 2, 3, 4)),
    elapsed_days REAL NOT NULL DEFAULT 0.0,
    context_snippet TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS error_log (
    id TEXT PRIMARY KEY,
    session_id TEXT REFERENCES sessions(id),
    category TEXT NOT NULL,
    prompt TEXT NOT NULL,
    user_answer TEXT NOT NULL,
    correction TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS learner_profile (
    id INTEGER PRIMARY KEY CHECK(id = 1),
    target_dialect TEXT NOT NULL DEFAULT 'fr-QC',
    cefr_estimate TEXT NOT NULL DEFAULT 'B1',
    topics_json TEXT NOT NULL DEFAULT '["markets","finance","everyday conversation"]',
    daily_minutes INTEGER NOT NULL DEFAULT 20,
    fsrs_weights_json TEXT,
    desired_retention REAL NOT NULL DEFAULT 0.90,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS podcast_feeds (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    rss_url TEXT NOT NULL UNIQUE,
    dialect TEXT NOT NULL DEFAULT 'fr-QC',
    enabled INTEGER NOT NULL DEFAULT 1,
    last_polled_at TEXT
);

CREATE TABLE IF NOT EXISTS media_sources (
    id TEXT PRIMARY KEY,
    feed_id TEXT REFERENCES podcast_feeds(id),
    guid TEXT UNIQUE,
    title TEXT NOT NULL,
    published_at TEXT,
    dialect TEXT NOT NULL,
    source_url TEXT,
    ingested_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS media_clips (
    id TEXT PRIMARY KEY,
    source_id TEXT NOT NULL REFERENCES media_sources(id),
    start_ms INTEGER NOT NULL,
    end_ms INTEGER NOT NULL,
    r2_audio_key TEXT NOT NULL UNIQUE,
    byte_size INTEGER NOT NULL,
    transcript TEXT NOT NULL,
    word_timestamps_json TEXT NOT NULL,
    wpm REAL NOT NULL,
    play_count INTEGER NOT NULL DEFAULT 0,
    last_played_at TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS clip_items (
    clip_id TEXT NOT NULL REFERENCES media_clips(id) ON DELETE CASCADE,
    item_id TEXT NOT NULL REFERENCES items(id),
    PRIMARY KEY (clip_id, item_id)
);

CREATE TABLE IF NOT EXISTS daily_plans (
    plan_date TEXT PRIMARY KEY,
    plan_json TEXT NOT NULL,
    generated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS oauth_clients (
    client_id TEXT PRIMARY KEY,
    redirect_uris_json TEXT NOT NULL,
    client_name TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS oauth_codes (
    code TEXT PRIMARY KEY,
    client_id TEXT NOT NULL REFERENCES oauth_clients(client_id) ON DELETE CASCADE,
    code_challenge TEXT NOT NULL,
    code_challenge_method TEXT NOT NULL DEFAULT 'S256',
    redirect_uri TEXT NOT NULL,
    scope TEXT,
    resource TEXT,
    expires_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS oauth_tokens (
    token_hash TEXT PRIMARY KEY,
    client_id TEXT NOT NULL,
    scope TEXT,
    expires_at TEXT NOT NULL,
    revoked_at TEXT
);

-- Required indexes
CREATE INDEX IF NOT EXISTS idx_user_progress_next_review_at ON user_progress(next_review_at);
CREATE INDEX IF NOT EXISTS idx_error_log_category_created_at ON error_log(category, created_at);
CREATE INDEX IF NOT EXISTS idx_turn_logs_item_id_created_at ON turn_logs(item_id, created_at);
CREATE INDEX IF NOT EXISTS idx_clip_items_item_id ON clip_items(item_id);
CREATE INDEX IF NOT EXISTS idx_media_clips_created_at ON media_clips(created_at);
CREATE INDEX IF NOT EXISTS idx_oauth_tokens_expires_at ON oauth_tokens(expires_at);
CREATE INDEX IF NOT EXISTS idx_oauth_codes_expires_at ON oauth_codes(expires_at);
