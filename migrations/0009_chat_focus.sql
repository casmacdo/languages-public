-- One live learning request per target. No conversation text or AI-generated keys.
CREATE TABLE IF NOT EXISTS chat_focus (
    exercise_id TEXT PRIMARY KEY,
    skill_id TEXT NOT NULL,
    asked_at TEXT NOT NULL,
    due_at TEXT NOT NULL,
    requests INTEGER NOT NULL DEFAULT 1,
    checks INTEGER NOT NULL DEFAULT 0,
    last_checked_at TEXT,
    recalled_at TEXT
);
CREATE INDEX IF NOT EXISTS chat_focus_due ON chat_focus(recalled_at, due_at);
