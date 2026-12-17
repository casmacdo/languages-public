-- Migration 0003: Effortless Practice Engine (Par ici A2 Ep. 1-4 + Francium)

CREATE TABLE IF NOT EXISTS practice_skill_state (
    skill_id TEXT PRIMARY KEY,
    status TEXT NOT NULL DEFAULT 'not_started' CHECK(status IN ('not_started','in_progress','mastered','skipped')),
    sets_completed INTEGER NOT NULL DEFAULT 0,
    last_independent_score INTEGER NOT NULL DEFAULT 0,
    last_set_total INTEGER NOT NULL DEFAULT 0,
    best_independent_score INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS practice_active_set (
    id INTEGER PRIMARY KEY CHECK(id = 1),
    skill_id TEXT NOT NULL,
    mode TEXT NOT NULL,
    state_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS practice_memory (
    exercise_id TEXT PRIMARY KEY,
    skill_id TEXT NOT NULL,
    stability REAL NOT NULL DEFAULT 0.0,
    difficulty REAL NOT NULL DEFAULT 5.0,
    reps INTEGER NOT NULL DEFAULT 0,
    lapses INTEGER NOT NULL DEFAULT 0,
    state TEXT NOT NULL DEFAULT 'new' CHECK(state IN ('new','learning','review','relearning')),
    last_review_at TEXT,
    next_review_at TEXT,
    last_set_id TEXT
);

CREATE TABLE IF NOT EXISTS practice_attempts (
    id TEXT PRIMARY KEY,
    set_id TEXT NOT NULL,
    exercise_id TEXT NOT NULL,
    skill_id TEXT NOT NULL,
    response_text TEXT NOT NULL,
    is_first_attempt INTEGER NOT NULL,
    used_hint INTEGER NOT NULL,
    is_correct INTEGER NOT NULL,
    is_fresh_production INTEGER NOT NULL,
    is_review INTEGER NOT NULL,
    error_category TEXT,
    computed_grade INTEGER,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_practice_memory_due ON practice_memory(next_review_at);
CREATE INDEX IF NOT EXISTS idx_practice_memory_skill ON practice_memory(skill_id);
CREATE INDEX IF NOT EXISTS idx_practice_attempts_skill ON practice_attempts(skill_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_practice_attempts_set ON practice_attempts(set_id);
