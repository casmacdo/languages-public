-- Migration 0002: Full A1-C2 (QC 1-12) Montréal Québec-French Curriculum Engine

ALTER TABLE learner_profile ADD COLUMN active_qc_level TEXT NOT NULL DEFAULT 'qc3';
ALTER TABLE learner_profile ADD COLUMN track_mode TEXT NOT NULL DEFAULT 'two_week_trial';
ALTER TABLE learner_profile ADD COLUMN daily_chunk_budget INTEGER NOT NULL DEFAULT 3;

CREATE TABLE IF NOT EXISTS curriculum_nodes (
    id TEXT PRIMARY KEY,
    track_source TEXT NOT NULL,
    title TEXT NOT NULL,
    module_name TEXT,
    qc_level TEXT NOT NULL CHECK(qc_level IN ('qc1','qc2','qc3','qc4','qc5','qc6','qc7','qc8','qc9','qc10','qc11','qc12')),
    cefr_band TEXT NOT NULL CHECK(cefr_band IN ('A1','A2','B1','B2','C1','C2')),
    csps_level TEXT CHECK(csps_level IN ('csps_a','csps_b','csps_c')),
    skill_modalities_json TEXT NOT NULL DEFAULT '[]',
    order_index INTEGER NOT NULL DEFAULT 0,
    summary TEXT NOT NULL,
    target_goals_json TEXT NOT NULL DEFAULT '[]',
    authorship TEXT NOT NULL CHECK(authorship IN ('external_human','tutor_verified','task_prompt_en')),
    source_ref TEXT NOT NULL,
    source_url TEXT,
    license TEXT NOT NULL,
    attribution TEXT NOT NULL,
    checksum_sha256 TEXT,
    distribution_scope TEXT NOT NULL CHECK(distribution_scope IN ('repo_open','private_local','external_link'))
);

CREATE TABLE IF NOT EXISTS task_sequences (
    id TEXT PRIMARY KEY,
    node_id TEXT NOT NULL REFERENCES curriculum_nodes(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    qc_level TEXT NOT NULL CHECK(qc_level IN ('qc1','qc2','qc3','qc4','qc5','qc6','qc7','qc8','qc9','qc10','qc11','qc12')),
    cefr_band TEXT NOT NULL CHECK(cefr_band IN ('A1','A2','B1','B2','C1','C2')),
    register TEXT NOT NULL CHECK(register IN ('tu','vous','mixed','workplace','academic_rhetoric')),
    communicative_goals_json TEXT NOT NULL DEFAULT '[]',
    linguistic_targets_json TEXT NOT NULL DEFAULT '[]',
    scenario_overlay_en TEXT,
    overlay_provenance_json TEXT,
    activity_pdf_url TEXT,
    guide_pdf_url TEXT,
    authorship TEXT NOT NULL CHECK(authorship IN ('external_human','tutor_verified')),
    source_ref TEXT NOT NULL,
    source_url TEXT,
    license TEXT NOT NULL,
    attribution TEXT NOT NULL,
    checksum_sha256 TEXT,
    distribution_scope TEXT NOT NULL CHECK(distribution_scope IN ('repo_open','private_local','external_link'))
);

CREATE TABLE IF NOT EXISTS task_items (
    id TEXT PRIMARY KEY,
    sequence_id TEXT NOT NULL REFERENCES task_sequences(id) ON DELETE CASCADE,
    item_order INTEGER NOT NULL DEFAULT 0,
    title TEXT NOT NULL,
    skill_modality TEXT NOT NULL CHECK(skill_modality IN ('CO','PO','CE','PE')),
    scoring_mode TEXT NOT NULL CHECK(scoring_mode IN ('fixed_answer','model_compared')),
    register TEXT NOT NULL CHECK(register IN ('tu','vous','mixed','workplace','academic_rhetoric')),
    activity_payload TEXT NOT NULL,
    guide_payload TEXT,
    expected_answer_keys_json TEXT NOT NULL DEFAULT '[]',
    deterministic_check TEXT,
    authorship TEXT NOT NULL CHECK(authorship IN ('external_human','tutor_verified')),
    source_ref TEXT NOT NULL,
    source_url TEXT,
    license TEXT NOT NULL,
    attribution TEXT NOT NULL,
    checksum_sha256 TEXT,
    distribution_scope TEXT NOT NULL CHECK(distribution_scope IN ('repo_open','private_local','external_link'))
);

CREATE TABLE IF NOT EXISTS task_attempts (
    id TEXT PRIMARY KEY,
    task_item_id TEXT NOT NULL REFERENCES task_items(id) ON DELETE CASCADE,
    response_text TEXT NOT NULL,
    is_correct INTEGER,
    deterministic_notes_json TEXT NOT NULL DEFAULT '[]',
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS verified_model_answers (
    id TEXT PRIMARY KEY,
    task_item_id TEXT NOT NULL REFERENCES task_items(id) ON DELETE CASCADE,
    answer_text TEXT NOT NULL,
    notes TEXT,
    authorship TEXT NOT NULL CHECK(authorship IN ('external_human','tutor_verified')),
    source_ref TEXT NOT NULL,
    source_url TEXT,
    license TEXT NOT NULL,
    attribution TEXT NOT NULL,
    checksum_sha256 TEXT,
    distribution_scope TEXT NOT NULL CHECK(distribution_scope IN ('repo_open','private_local','external_link')),
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS missed_phrases (
    id TEXT PRIMARY KEY,
    french_phrase TEXT NOT NULL,
    spoken_form TEXT,
    english_gloss TEXT NOT NULL,
    qc_level TEXT NOT NULL CHECK(qc_level IN ('qc1','qc2','qc3','qc4','qc5','qc6','qc7','qc8','qc9','qc10','qc11','qc12')),
    audio_clip_ref TEXT,
    loop_start_ms INTEGER,
    loop_end_ms INTEGER,
    stability REAL NOT NULL DEFAULT 0.0,
    difficulty REAL NOT NULL DEFAULT 5.0,
    reps INTEGER NOT NULL DEFAULT 0,
    lapses INTEGER NOT NULL DEFAULT 0,
    state TEXT NOT NULL DEFAULT 'new' CHECK(state IN ('new','learning','review','relearning')),
    last_review_at TEXT,
    next_review_at TEXT,
    authorship TEXT NOT NULL CHECK(authorship IN ('external_human','tutor_verified')),
    source_ref TEXT NOT NULL,
    source_url TEXT,
    license TEXT NOT NULL,
    attribution TEXT NOT NULL,
    checksum_sha256 TEXT,
    distribution_scope TEXT NOT NULL CHECK(distribution_scope IN ('repo_open','private_local','external_link')),
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS speaking_attempts (
    id TEXT PRIMARY KEY,
    sequence_id TEXT REFERENCES task_sequences(id) ON DELETE SET NULL,
    qc_level TEXT NOT NULL CHECK(qc_level IN ('qc1','qc2','qc3','qc4','qc5','qc6','qc7','qc8','qc9','qc10','qc11','qc12')),
    sprint_round TEXT NOT NULL CHECK(sprint_round IN ('90s','60s','45s','baseline_day0','eval_day14','c1_c2_expose','30s_unscripted')),
    duration_secs REAL NOT NULL DEFAULT 0.0,
    audio_r2_key TEXT,
    self_transcript TEXT,
    hesitation_notes TEXT,
    conflict_explained INTEGER NOT NULL DEFAULT 0,
    specific_alternative INTEGER NOT NULL DEFAULT 0,
    followup_answered INTEGER NOT NULL DEFAULT 0,
    plan_confirmed INTEGER NOT NULL DEFAULT 0,
    acoustic_metrics_json TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS oral_schedule_state (
    sequence_id TEXT PRIMARY KEY REFERENCES task_sequences(id) ON DELETE CASCADE,
    qc_level TEXT NOT NULL CHECK(qc_level IN ('qc1','qc2','qc3','qc4','qc5','qc6','qc7','qc8','qc9','qc10','qc11','qc12')),
    stage INTEGER NOT NULL DEFAULT 0,
    last_practiced_at TEXT,
    next_due_at TEXT NOT NULL,
    reps INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS external_media_logs (
    id TEXT PRIMARY KEY,
    platform TEXT NOT NULL,
    title TEXT NOT NULL,
    url TEXT NOT NULL,
    qc_level TEXT NOT NULL CHECK(qc_level IN ('qc1','qc2','qc3','qc4','qc5','qc6','qc7','qc8','qc9','qc10','qc11','qc12')),
    csps_level TEXT CHECK(csps_level IN ('csps_a','csps_b','csps_c')),
    minutes_spent INTEGER NOT NULL DEFAULT 0,
    double_listen_done INTEGER NOT NULL DEFAULT 0,
    notes TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS content_gaps (
    id TEXT PRIMARY KEY,
    missing_competency TEXT NOT NULL,
    qc_level TEXT NOT NULL CHECK(qc_level IN ('qc1','qc2','qc3','qc4','qc5','qc6','qc7','qc8','qc9','qc10','qc11','qc12')),
    skill_modality TEXT NOT NULL CHECK(skill_modality IN ('CO','PO','CE','PE')),
    suggested_human_source TEXT NOT NULL,
    reason TEXT NOT NULL,
    resolved INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS parse_review_queue (
    id TEXT PRIMARY KEY,
    source_name TEXT NOT NULL,
    source_url TEXT NOT NULL,
    checksum_sha256 TEXT,
    reason TEXT NOT NULL,
    raw_extracted_text TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_curriculum_nodes_qc ON curriculum_nodes(qc_level, order_index);
CREATE INDEX IF NOT EXISTS idx_task_sequences_qc ON task_sequences(qc_level);
CREATE INDEX IF NOT EXISTS idx_task_items_seq ON task_items(sequence_id, item_order);
CREATE INDEX IF NOT EXISTS idx_task_attempts_item ON task_attempts(task_item_id, created_at);
CREATE INDEX IF NOT EXISTS idx_missed_phrases_due ON missed_phrases(qc_level, next_review_at);
CREATE INDEX IF NOT EXISTS idx_speaking_attempts_created ON speaking_attempts(created_at DESC);
CREATE INDEX IF NOT EXISTS idx_content_gaps_open ON content_gaps(resolved, qc_level);
