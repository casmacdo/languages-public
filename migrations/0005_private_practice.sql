-- Additive migration for authenticated private practice packs (e.g. personal SOFAD Connexion 2).
-- Keeps copyrighted/personal course materials out of Git and public static assets.

CREATE TABLE IF NOT EXISTS private_practice_packs (
  pack_id TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  episodes_json TEXT NOT NULL,
  skills_json TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
