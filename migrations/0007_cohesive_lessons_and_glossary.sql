-- Additive migration for private textbook/magazine readings and French-only glossary cache.
-- Private course materials live strictly in authenticated D1/R2 and git-ignored data/private/.

CREATE TABLE IF NOT EXISTS private_lesson_readings (
  id TEXT PRIMARY KEY,
  cefr_band TEXT NOT NULL,
  qc_level TEXT NOT NULL,
  course_id TEXT NOT NULL,
  episode INTEGER NOT NULL,
  section_kind TEXT NOT NULL, -- 'dialogue' | 'savoirs' | 'culture' | 'vocab' | 'magazine'
  order_in_episode INTEGER NOT NULL DEFAULT 0,
  title TEXT NOT NULL,
  body_fr TEXT NOT NULL,
  audio_clip_id TEXT,
  source_ref TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_private_readings_lookup
  ON private_lesson_readings (course_id, episode, order_in_episode);

CREATE TABLE IF NOT EXISTS french_glossary_cache (
  lemma_key TEXT PRIMARY KEY,
  word_display TEXT NOT NULL,
  pos TEXT,
  definition_fr TEXT NOT NULL,
  example_fr TEXT,
  quebec_note TEXT,
  source TEXT NOT NULL, -- 'builtin_qc' | 'ai_fr'
  updated_at TEXT NOT NULL
);
