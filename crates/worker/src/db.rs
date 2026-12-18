use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use tutor_core::fsrs::{CardState, ErrorSeverity, ReviewTransition};
use tutor_core::models::{
    CefrBand, ClipItemLink, CommunicativeRubric, ContentGap, CurriculumIngestBatch, CurriculumNode,
    DailyPlanRecord, DeterministicCheckKind, ErrorLogEntry, ExternalMediaLog, IngestClipInput,
    IngestStateResponse, Item, ItemType, LearnerProfile, MediaClip, MediaSource, MissedPhrase,
    Modality, OralScheduleState, ParseReviewEntry, PodcastFeed, Provenance, Register, Session,
    SessionStatus, SpeakingAttempt, SpeakingSprintRound, TaskAttempt, TaskItem, TaskSequence,
    TurnLog, UserProgress, VerifiedModelAnswer,
};
use tutor_core::planner::PlannerInput;
use tutor_core::provenance::{validate_human_provenance, validate_or_build_gap};
use tutor_core::taxonomy::{
    Authorship, CspsLevel, CurriculumRegister, DistributionScope, ErrorCategory, QcLevel,
    ScoringMode, SkillModality, TrackMode,
};
use wasm_bindgen::JsValue;
use worker::{D1Database, D1PreparedStatement, Error, Result};

const BATCH_CHUNK_SIZE: usize = 45;

pub fn js_str(s: &str) -> JsValue {
    JsValue::from_str(s)
}

pub fn js_opt_str(s: Option<&str>) -> JsValue {
    match s {
        Some(v) => JsValue::from_str(v),
        None => JsValue::NULL,
    }
}

pub fn js_i64(n: i64) -> JsValue {
    JsValue::from_f64(n as f64)
}

pub fn js_u64(n: u64) -> JsValue {
    JsValue::from_f64(n as f64)
}

pub fn js_opt_i64(n: Option<i64>) -> JsValue {
    match n {
        Some(v) => JsValue::from_f64(v as f64),
        None => JsValue::NULL,
    }
}

pub fn js_f64(n: f64) -> JsValue {
    JsValue::from_f64(n)
}

pub fn js_bool(b: bool) -> JsValue {
    JsValue::from_f64(if b { 1.0 } else { 0.0 })
}

pub async fn run_batched(db: &D1Database, stmts: Vec<D1PreparedStatement>) -> Result<()> {
    for chunk in stmts.chunks(BATCH_CHUNK_SIZE) {
        if !chunk.is_empty() {
            db.batch(chunk.to_vec()).await?;
        }
    }
    Ok(())
}

pub fn parse_rfc3339(s: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| Error::RustError(format!("invalid timestamp '{s}': {e}")))
}

pub fn parse_opt_rfc3339(s: Option<String>) -> Result<Option<DateTime<Utc>>> {
    s.as_deref().map(parse_rfc3339).transpose()
}

// --- Row structs for D1 deserialization ---

#[derive(Deserialize)]
struct ItemRow {
    id: String,
    #[serde(rename = "type")]
    item_type: String,
    french: String,
    lemma_key: String,
    spoken_form: Option<String>,
    english: String,
    register: String,
    cefr_band: String,
    grammar_cluster: Option<String>,
    frequency_rank: Option<i64>,
}

impl TryFrom<ItemRow> for Item {
    type Error = Error;
    fn try_from(r: ItemRow) -> Result<Self> {
        Ok(Self {
            id: r.id,
            item_type: r.item_type.parse::<ItemType>().map_err(Error::RustError)?,
            french: r.french,
            lemma_key: r.lemma_key,
            spoken_form: r.spoken_form,
            english: r.english,
            register: r.register.parse::<Register>().map_err(Error::RustError)?,
            cefr_band: r.cefr_band.parse::<CefrBand>().map_err(Error::RustError)?,
            grammar_cluster: r.grammar_cluster,
            frequency_rank: r.frequency_rank,
        })
    }
}

#[derive(Deserialize)]
struct ProgressRow {
    item_id: String,
    modality: String,
    stability: f64,
    difficulty: f64,
    reps: u32,
    lapses: u32,
    state: String,
    last_review_at: Option<String>,
    next_review_at: Option<String>,
}

impl TryFrom<ProgressRow> for UserProgress {
    type Error = Error;
    fn try_from(r: ProgressRow) -> Result<Self> {
        Ok(Self {
            item_id: r.item_id,
            modality: r.modality.parse::<Modality>().map_err(Error::RustError)?,
            stability: r.stability,
            difficulty: r.difficulty,
            reps: r.reps,
            lapses: r.lapses,
            state: r.state.parse::<CardState>().map_err(Error::RustError)?,
            last_review_at: parse_opt_rfc3339(r.last_review_at)?,
            next_review_at: parse_opt_rfc3339(r.next_review_at)?,
        })
    }
}

#[derive(Deserialize)]
struct ProfileRow {
    target_dialect: String,
    cefr_estimate: String,
    topics_json: String,
    daily_minutes: u32,
    fsrs_weights_json: Option<String>,
    desired_retention: f64,
    active_qc_level: Option<String>,
    track_mode: Option<String>,
    daily_chunk_budget: Option<u32>,
    updated_at: String,
}

impl TryFrom<ProfileRow> for LearnerProfile {
    type Error = Error;
    fn try_from(r: ProfileRow) -> Result<Self> {
        let topics: Vec<String> = serde_json::from_str(&r.topics_json).unwrap_or_default();
        let active_qc_level = r
            .active_qc_level
            .as_deref()
            .and_then(|s| s.parse::<QcLevel>().ok())
            .unwrap_or(QcLevel::Qc3);
        let track_mode = r
            .track_mode
            .as_deref()
            .and_then(|s| s.parse::<TrackMode>().ok())
            .unwrap_or(TrackMode::TwoWeekTrial);
        Ok(Self {
            target_dialect: r.target_dialect,
            cefr_estimate: r
                .cefr_estimate
                .parse::<CefrBand>()
                .map_err(Error::RustError)?,
            topics,
            daily_minutes: r.daily_minutes,
            fsrs_weights_json: r.fsrs_weights_json,
            desired_retention: r.desired_retention,
            active_qc_level,
            track_mode,
            daily_chunk_budget: r.daily_chunk_budget.unwrap_or(3),
            updated_at: parse_rfc3339(&r.updated_at)?,
        })
    }
}

#[derive(Deserialize)]
struct FeedRow {
    id: String,
    name: String,
    rss_url: String,
    dialect: String,
    enabled: i64,
    last_polled_at: Option<String>,
}

impl TryFrom<FeedRow> for PodcastFeed {
    type Error = Error;
    fn try_from(r: FeedRow) -> Result<Self> {
        Ok(Self {
            id: r.id,
            name: r.name,
            rss_url: r.rss_url,
            dialect: r.dialect,
            enabled: r.enabled != 0,
            last_polled_at: parse_opt_rfc3339(r.last_polled_at)?,
        })
    }
}

#[derive(Deserialize)]
struct SourceRow {
    id: String,
    feed_id: Option<String>,
    guid: String,
    title: String,
    published_at: Option<String>,
    dialect: String,
    source_url: Option<String>,
    ingested_at: String,
}

impl TryFrom<SourceRow> for MediaSource {
    type Error = Error;
    fn try_from(r: SourceRow) -> Result<Self> {
        Ok(Self {
            id: r.id,
            feed_id: r.feed_id,
            guid: r.guid,
            title: r.title,
            published_at: parse_opt_rfc3339(r.published_at)?,
            dialect: r.dialect,
            source_url: r.source_url,
            ingested_at: parse_rfc3339(&r.ingested_at)?,
        })
    }
}

#[derive(Deserialize)]
struct ClipRow {
    id: String,
    source_id: String,
    start_ms: u64,
    end_ms: u64,
    r2_audio_key: String,
    byte_size: u64,
    transcript: String,
    word_timestamps_json: String,
    wpm: f64,
    play_count: u32,
    last_played_at: Option<String>,
    created_at: String,
}

impl TryFrom<ClipRow> for MediaClip {
    type Error = Error;
    fn try_from(r: ClipRow) -> Result<Self> {
        Ok(Self {
            id: r.id,
            source_id: r.source_id,
            start_ms: r.start_ms,
            end_ms: r.end_ms,
            r2_audio_key: r.r2_audio_key,
            byte_size: r.byte_size,
            transcript: r.transcript,
            word_timestamps_json: r.word_timestamps_json,
            wpm: r.wpm,
            play_count: r.play_count,
            last_played_at: parse_opt_rfc3339(r.last_played_at)?,
            created_at: parse_rfc3339(&r.created_at)?,
        })
    }
}

#[derive(Deserialize)]
struct TurnLogRow {
    id: String,
    session_id: String,
    item_id: String,
    modality: String,
    recalled: i64,
    needed_hint: i64,
    primed_in_prompt: i64,
    error_severity: String,
    computed_grade: u8,
    elapsed_days: f64,
    context_snippet: Option<String>,
    created_at: String,
}

impl TryFrom<TurnLogRow> for TurnLog {
    type Error = Error;
    fn try_from(r: TurnLogRow) -> Result<Self> {
        Ok(Self {
            id: r.id,
            session_id: r.session_id,
            item_id: r.item_id,
            modality: r.modality.parse::<Modality>().map_err(Error::RustError)?,
            recalled: r.recalled != 0,
            needed_hint: r.needed_hint != 0,
            primed_in_prompt: r.primed_in_prompt != 0,
            error_severity: r
                .error_severity
                .parse::<ErrorSeverity>()
                .map_err(Error::RustError)?,
            computed_grade: r.computed_grade,
            elapsed_days: r.elapsed_days,
            context_snippet: r.context_snippet,
            created_at: parse_rfc3339(&r.created_at)?,
        })
    }
}

#[derive(Deserialize)]
struct ErrorLogRow {
    id: String,
    session_id: Option<String>,
    category: String,
    prompt: String,
    user_answer: String,
    correction: String,
    created_at: String,
}

impl TryFrom<ErrorLogRow> for ErrorLogEntry {
    type Error = Error;
    fn try_from(r: ErrorLogRow) -> Result<Self> {
        Ok(Self {
            id: r.id,
            session_id: r.session_id,
            category: r
                .category
                .parse::<ErrorCategory>()
                .map_err(Error::RustError)?,
            prompt: r.prompt,
            user_answer: r.user_answer,
            correction: r.correction,
            created_at: parse_rfc3339(&r.created_at)?,
        })
    }
}

#[derive(Deserialize)]
struct DailyPlanRow {
    plan_date: String,
    plan_json: String,
    generated_at: String,
}

#[derive(Deserialize)]
struct SessionRow {
    id: String,
    started_at: String,
    ended_at: Option<String>,
    focus: Option<String>,
    target_minutes: u32,
    summary: Option<String>,
    status: String,
}

#[derive(Deserialize)]
pub struct OAuthClientRow {
    pub redirect_uris_json: String,
    pub client_name: Option<String>,
}

#[derive(Deserialize)]
pub struct OAuthCodeRow {
    pub client_id: String,
    pub code_challenge: String,
    pub redirect_uri: String,
    pub scope: Option<String>,
    pub expires_at: String,
}

// --- Profile ---

pub fn default_profile(now: DateTime<Utc>) -> LearnerProfile {
    LearnerProfile {
        target_dialect: "fr-QC".to_string(),
        cefr_estimate: CefrBand::A2,
        topics: vec![
            "markets".to_string(),
            "finance".to_string(),
            "everyday conversation".to_string(),
        ],
        daily_minutes: 20,
        fsrs_weights_json: None,
        desired_retention: 0.90,
        active_qc_level: QcLevel::Qc3,
        track_mode: TrackMode::TwoWeekTrial,
        daily_chunk_budget: 3,
        updated_at: now,
    }
}

pub async fn get_profile(db: &D1Database) -> Result<Option<LearnerProfile>> {
    let row: Option<ProfileRow> = db
        .prepare(
            "SELECT target_dialect, cefr_estimate, topics_json, daily_minutes, \
             fsrs_weights_json, desired_retention, active_qc_level, track_mode, \
             daily_chunk_budget, updated_at \
             FROM learner_profile WHERE id = 1",
        )
        .first(None)
        .await?;
    row.map(LearnerProfile::try_from).transpose()
}

pub async fn upsert_profile(db: &D1Database, profile: &LearnerProfile) -> Result<()> {
    let topics_json = serde_json::to_string(&profile.topics)
        .map_err(|e| Error::RustError(format!("serialize topics: {e}")))?;
    db.prepare(
        "INSERT INTO learner_profile \
         (id, target_dialect, cefr_estimate, topics_json, daily_minutes, fsrs_weights_json, desired_retention, active_qc_level, track_mode, daily_chunk_budget, updated_at) \
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
         ON CONFLICT(id) DO UPDATE SET \
         target_dialect = excluded.target_dialect, \
         cefr_estimate = excluded.cefr_estimate, \
         topics_json = excluded.topics_json, \
         daily_minutes = excluded.daily_minutes, \
         fsrs_weights_json = COALESCE(excluded.fsrs_weights_json, learner_profile.fsrs_weights_json), \
         desired_retention = excluded.desired_retention, \
         active_qc_level = excluded.active_qc_level, \
         track_mode = excluded.track_mode, \
         daily_chunk_budget = excluded.daily_chunk_budget, \
         updated_at = excluded.updated_at",
    )
    .bind(&[
        js_str(&profile.target_dialect),
        js_str(profile.cefr_estimate.as_str()),
        js_str(&topics_json),
        js_i64(profile.daily_minutes as i64),
        js_opt_str(profile.fsrs_weights_json.as_deref()),
        js_f64(profile.desired_retention),
        js_str(profile.active_qc_level.as_str()),
        js_str(profile.track_mode.as_str()),
        js_i64(profile.daily_chunk_budget as i64),
        js_str(&profile.updated_at.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn update_fsrs_weights(
    db: &D1Database,
    weights_json: &str,
    now: DateTime<Utc>,
) -> Result<()> {
    if get_profile(db).await?.is_none() {
        let mut p = default_profile(now);
        p.fsrs_weights_json = Some(weights_json.to_string());
        return upsert_profile(db, &p).await;
    }
    db.prepare("UPDATE learner_profile SET fsrs_weights_json = ?1, updated_at = ?2 WHERE id = 1")
        .bind(&[js_str(weights_json), js_str(&now.to_rfc3339())])?
        .run()
        .await?;
    Ok(())
}

// --- Daily plans ---

pub async fn get_daily_plan_record(
    db: &D1Database,
    plan_date: &str,
) -> Result<Option<DailyPlanRecord>> {
    let row: Option<DailyPlanRow> = db
        .prepare("SELECT plan_date, plan_json, generated_at FROM daily_plans WHERE plan_date = ?1")
        .bind(&[js_str(plan_date)])?
        .first(None)
        .await?;
    row.map(|r| {
        Ok(DailyPlanRecord {
            plan_date: r.plan_date,
            plan_json: r.plan_json,
            generated_at: parse_rfc3339(&r.generated_at)?,
        })
    })
    .transpose()
}

pub async fn upsert_daily_plan(
    db: &D1Database,
    plan_date: &str,
    plan_json: &str,
    generated_at: DateTime<Utc>,
) -> Result<()> {
    db.prepare(
        "INSERT INTO daily_plans (plan_date, plan_json, generated_at) \
         VALUES (?1, ?2, ?3) \
         ON CONFLICT(plan_date) DO UPDATE SET \
         plan_json = excluded.plan_json, \
         generated_at = excluded.generated_at",
    )
    .bind(&[
        js_str(plan_date),
        js_str(plan_json),
        js_str(&generated_at.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}

// --- Progress & Sessions ---

pub async fn get_progress(
    db: &D1Database,
    item_id: &str,
    modality: Modality,
) -> Result<Option<UserProgress>> {
    let row: Option<ProgressRow> = db
        .prepare(
            "SELECT item_id, modality, stability, difficulty, reps, lapses, state, \
             last_review_at, next_review_at \
             FROM user_progress WHERE item_id = ?1 AND modality = ?2",
        )
        .bind(&[js_str(item_id), js_str(modality.as_str())])?
        .first(None)
        .await?;
    row.map(UserProgress::try_from).transpose()
}

pub fn prepare_upsert_progress(db: &D1Database, p: &UserProgress) -> Result<D1PreparedStatement> {
    db.prepare(
        "INSERT INTO user_progress \
         (item_id, modality, stability, difficulty, reps, lapses, state, last_review_at, next_review_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) \
         ON CONFLICT(item_id, modality) DO UPDATE SET \
         stability = excluded.stability, \
         difficulty = excluded.difficulty, \
         reps = excluded.reps, \
         lapses = excluded.lapses, \
         state = excluded.state, \
         last_review_at = excluded.last_review_at, \
         next_review_at = excluded.next_review_at",
    )
    .bind(&[
        js_str(&p.item_id),
        js_str(p.modality.as_str()),
        js_f64(p.stability),
        js_f64(p.difficulty),
        js_i64(p.reps as i64),
        js_i64(p.lapses as i64),
        js_str(p.state.as_str()),
        js_opt_str(p.last_review_at.map(|d| d.to_rfc3339()).as_deref()),
        js_opt_str(p.next_review_at.map(|d| d.to_rfc3339()).as_deref()),
    ])
}

pub fn prepare_insert_turn_log(db: &D1Database, t: &TurnLog) -> Result<D1PreparedStatement> {
    db.prepare(
        "INSERT INTO turn_logs \
         (id, session_id, item_id, modality, recalled, needed_hint, primed_in_prompt, \
          error_severity, computed_grade, elapsed_days, context_snippet, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )
    .bind(&[
        js_str(&t.id),
        js_str(&t.session_id),
        js_str(&t.item_id),
        js_str(t.modality.as_str()),
        js_bool(t.recalled),
        js_bool(t.needed_hint),
        js_bool(t.primed_in_prompt),
        js_str(t.error_severity.as_str()),
        js_i64(t.computed_grade as i64),
        js_f64(t.elapsed_days),
        js_opt_str(t.context_snippet.as_deref()),
        js_str(&t.created_at.to_rfc3339()),
    ])
}

pub fn prepare_insert_error_log(db: &D1Database, e: &ErrorLogEntry) -> Result<D1PreparedStatement> {
    db.prepare(
        "INSERT INTO error_log \
         (id, session_id, category, prompt, user_answer, correction, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )
    .bind(&[
        js_str(&e.id),
        js_opt_str(e.session_id.as_deref()),
        js_str(e.category.as_str()),
        js_str(&e.prompt),
        js_str(&e.user_answer),
        js_str(&e.correction),
        js_str(&e.created_at.to_rfc3339()),
    ])
}

pub async fn insert_session(db: &D1Database, s: &Session) -> Result<()> {
    db.prepare(
        "INSERT INTO sessions (id, started_at, ended_at, focus, target_minutes, summary, status) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )
    .bind(&[
        js_str(&s.id),
        js_str(&s.started_at.to_rfc3339()),
        js_opt_str(s.ended_at.map(|d| d.to_rfc3339()).as_deref()),
        js_opt_str(s.focus.as_deref()),
        js_i64(s.target_minutes as i64),
        js_opt_str(s.summary.as_deref()),
        js_str(s.status.as_str()),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn ensure_player_session(db: &D1Database, now: DateTime<Utc>) -> Result<String> {
    let session_id = format!("player_{}", now.format("%Y-%m-%d"));
    db.prepare(
        "INSERT OR IGNORE INTO sessions \
         (id, started_at, focus, target_minutes, status) \
         VALUES (?1, ?2, 'shadowing_player', 10, 'completed')",
    )
    .bind(&[js_str(&session_id), js_str(&now.to_rfc3339())])?
    .run()
    .await?;
    Ok(session_id)
}

pub async fn get_session(db: &D1Database, session_id: &str) -> Result<Option<Session>> {
    let row: Option<SessionRow> = db
        .prepare(
            "SELECT id, started_at, ended_at, focus, target_minutes, summary, status \
             FROM sessions WHERE id = ?1",
        )
        .bind(&[js_str(session_id)])?
        .first(None)
        .await?;
    row.map(|r| {
        let status = match r.status.as_str() {
            "active" => SessionStatus::Active,
            "completed" => SessionStatus::Completed,
            "abandoned" => SessionStatus::Abandoned,
            other => return Err(Error::RustError(format!("invalid session status: {other}"))),
        };
        Ok(Session {
            id: r.id,
            started_at: parse_rfc3339(&r.started_at)?,
            ended_at: parse_opt_rfc3339(r.ended_at)?,
            focus: r.focus,
            target_minutes: r.target_minutes,
            summary: r.summary,
            status,
        })
    })
    .transpose()
}

pub async fn complete_session(
    db: &D1Database,
    session_id: &str,
    summary: Option<&str>,
    now: DateTime<Utc>,
) -> Result<()> {
    db.prepare(
        "UPDATE sessions SET status = 'completed', ended_at = ?1, \
         summary = COALESCE(?2, summary) WHERE id = ?3",
    )
    .bind(&[
        js_str(&now.to_rfc3339()),
        js_opt_str(summary),
        js_str(session_id),
    ])?
    .run()
    .await?;
    Ok(())
}

#[derive(Deserialize)]
pub struct GradeCountRow {
    pub computed_grade: u8,
    pub cnt: u32,
}

pub async fn session_recap_counts(
    db: &D1Database,
    session_id: &str,
) -> Result<(Vec<GradeCountRow>, u32)> {
    let grades: Vec<GradeCountRow> = db
        .prepare(
            "SELECT computed_grade, COUNT(*) AS cnt FROM turn_logs \
             WHERE session_id = ?1 GROUP BY computed_grade",
        )
        .bind(&[js_str(session_id)])?
        .all()
        .await?
        .results()?;
    let mistakes: Option<u32> = db
        .prepare("SELECT COUNT(*) AS cnt FROM error_log WHERE session_id = ?1")
        .bind(&[js_str(session_id)])?
        .first(Some("cnt"))
        .await?;
    Ok((grades, mistakes.unwrap_or(0)))
}

// --- Feeds ---

pub async fn list_feeds(db: &D1Database) -> Result<Vec<PodcastFeed>> {
    let rows: Vec<FeedRow> = db
        .prepare(
            "SELECT id, name, rss_url, dialect, enabled, last_polled_at \
             FROM podcast_feeds ORDER BY name ASC",
        )
        .all()
        .await?
        .results()?;
    rows.into_iter().map(PodcastFeed::try_from).collect()
}

pub async fn upsert_feed(db: &D1Database, feed: &PodcastFeed) -> Result<()> {
    db.prepare(
        "INSERT INTO podcast_feeds (id, name, rss_url, dialect, enabled, last_polled_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         ON CONFLICT(id) DO UPDATE SET \
         name = excluded.name, \
         rss_url = excluded.rss_url, \
         dialect = excluded.dialect",
    )
    .bind(&[
        js_str(&feed.id),
        js_str(&feed.name),
        js_str(&feed.rss_url),
        js_str(&feed.dialect),
        js_bool(feed.enabled),
        js_opt_str(feed.last_polled_at.map(|d| d.to_rfc3339()).as_deref()),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn set_feed_enabled(db: &D1Database, feed_id: &str, enabled: bool) -> Result<bool> {
    let res = db
        .prepare("UPDATE podcast_feeds SET enabled = ?1 WHERE id = ?2")
        .bind(&[js_bool(enabled), js_str(feed_id)])?
        .run()
        .await?;
    let changed = res.meta()?.and_then(|m| m.changes).unwrap_or(0);
    Ok(changed > 0)
}

// --- Items & Clips ---

pub async fn upsert_items(db: &D1Database, items: &[Item]) -> Result<()> {
    let mut stmts = Vec::with_capacity(items.len());
    for item in items {
        let stmt = db
            .prepare(
                "INSERT INTO items \
                 (id, type, french, lemma_key, spoken_form, english, register, cefr_band, grammar_cluster, frequency_rank) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
                 ON CONFLICT(id) DO UPDATE SET \
                 type = excluded.type, \
                 french = excluded.french, \
                 lemma_key = excluded.lemma_key, \
                 spoken_form = excluded.spoken_form, \
                 english = excluded.english, \
                 register = excluded.register, \
                 cefr_band = excluded.cefr_band, \
                 grammar_cluster = excluded.grammar_cluster, \
                 frequency_rank = excluded.frequency_rank",
            )
            .bind(&[
                js_str(&item.id),
                js_str(item.item_type.as_str()),
                js_str(&item.french),
                js_str(&item.lemma_key),
                js_opt_str(item.spoken_form.as_deref()),
                js_str(&item.english),
                js_str(item.register.as_str()),
                js_str(item.cefr_band.as_str()),
                js_opt_str(item.grammar_cluster.as_deref()),
                js_opt_i64(item.frequency_rank),
            ])?;
        stmts.push(stmt);
    }
    run_batched(db, stmts).await
}

pub async fn upsert_episode_batch(
    db: &D1Database,
    source: &MediaSource,
    clips: &[IngestClipInput],
    clip_items: &[ClipItemLink],
) -> Result<()> {
    let mut stmts = Vec::with_capacity(1 + clips.len() + clip_items.len() + 1);
    stmts.push(
        db.prepare(
            "INSERT INTO media_sources \
             (id, feed_id, guid, title, published_at, dialect, source_url, ingested_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
             ON CONFLICT(id) DO UPDATE SET \
             feed_id = excluded.feed_id, \
             title = excluded.title, \
             published_at = excluded.published_at, \
             dialect = excluded.dialect, \
             source_url = excluded.source_url, \
             ingested_at = excluded.ingested_at",
        )
        .bind(&[
            js_str(&source.id),
            js_opt_str(source.feed_id.as_deref()),
            js_str(&source.guid),
            js_str(&source.title),
            js_opt_str(source.published_at.map(|d| d.to_rfc3339()).as_deref()),
            js_str(&source.dialect),
            js_opt_str(source.source_url.as_deref()),
            js_str(&source.ingested_at.to_rfc3339()),
        ])?,
    );

    for clip in clips {
        stmts.push(
            db.prepare(
                "INSERT INTO media_clips \
                 (id, source_id, start_ms, end_ms, r2_audio_key, byte_size, transcript, \
                  word_timestamps_json, wpm, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
                 ON CONFLICT(id) DO UPDATE SET \
                 source_id = excluded.source_id, \
                 start_ms = excluded.start_ms, \
                 end_ms = excluded.end_ms, \
                 r2_audio_key = excluded.r2_audio_key, \
                 byte_size = excluded.byte_size, \
                 transcript = excluded.transcript, \
                 word_timestamps_json = excluded.word_timestamps_json, \
                 wpm = excluded.wpm",
            )
            .bind(&[
                js_str(&clip.id),
                js_str(&source.id),
                js_u64(clip.start_ms),
                js_u64(clip.end_ms),
                js_str(&clip.r2_audio_key),
                js_u64(clip.byte_size),
                js_str(&clip.transcript),
                js_str(&clip.word_timestamps_json),
                js_f64(clip.wpm),
                js_str(&clip.created_at.to_rfc3339()),
            ])?,
        );
    }

    for link in clip_items {
        stmts.push(
            db.prepare("INSERT OR IGNORE INTO clip_items (clip_id, item_id) VALUES (?1, ?2)")
                .bind(&[js_str(&link.clip_id), js_str(&link.item_id)])?,
        );
    }

    if let Some(feed_id) = source.feed_id.as_deref() {
        stmts.push(
            db.prepare("UPDATE podcast_feeds SET last_polled_at = ?1 WHERE id = ?2")
                .bind(&[js_str(&source.ingested_at.to_rfc3339()), js_str(feed_id)])?,
        );
    }

    run_batched(db, stmts).await
}

pub async fn get_clip_by_id(db: &D1Database, clip_id: &str) -> Result<Option<MediaClip>> {
    let row: Option<ClipRow> = db
        .prepare(
            "SELECT id, source_id, start_ms, end_ms, r2_audio_key, byte_size, transcript, \
             word_timestamps_json, wpm, play_count, last_played_at, created_at \
             FROM published_media_clips WHERE id = ?1",
        )
        .bind(&[js_str(clip_id)])?
        .first(None)
        .await?;
    row.map(MediaClip::try_from).transpose()
}

pub async fn get_clip_item_ids(db: &D1Database, clip_id: &str) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct IdRow {
        item_id: String,
    }
    let rows: Vec<IdRow> = db
        .prepare("SELECT item_id FROM clip_items WHERE clip_id = ?1")
        .bind(&[js_str(clip_id)])?
        .all()
        .await?
        .results()?;
    Ok(rows.into_iter().map(|r| r.item_id).collect())
}

pub async fn get_items_for_clip(db: &D1Database, clip_id: &str) -> Result<Vec<Item>> {
    let rows: Vec<ItemRow> = db
        .prepare(
            "SELECT i.id, i.type, i.french, i.lemma_key, i.spoken_form, i.english, \
             i.register, i.cefr_band, i.grammar_cluster, i.frequency_rank \
             FROM items i INNER JOIN clip_items ci ON ci.item_id = i.id \
             WHERE ci.clip_id = ?1 ORDER BY i.frequency_rank ASC",
        )
        .bind(&[js_str(clip_id)])?
        .all()
        .await?
        .results()?;
    rows.into_iter().map(Item::try_from).collect()
}

pub async fn get_source_by_id(db: &D1Database, source_id: &str) -> Result<Option<MediaSource>> {
    let row: Option<SourceRow> = db
        .prepare(
            "SELECT id, feed_id, guid, title, published_at, dialect, source_url, ingested_at \
             FROM media_sources WHERE id = ?1",
        )
        .bind(&[js_str(source_id)])?
        .first(None)
        .await?;
    row.map(MediaSource::try_from).transpose()
}

pub async fn get_diverse_recent_clips(
    db: &D1Database,
    per_source: i64,
    limit: i64,
) -> Result<Vec<MediaClip>> {
    let rows: Vec<ClipRow> = db
        .prepare(
            "SELECT id, source_id, start_ms, end_ms, r2_audio_key, byte_size, transcript, \
             word_timestamps_json, wpm, play_count, last_played_at, created_at \
             FROM ( \
               SELECT *, ROW_NUMBER() OVER ( \
                 PARTITION BY source_id \
                 ORDER BY play_count ASC, ABS(wpm - 130.0) ASC, created_at DESC \
               ) AS rn \
               FROM published_media_clips \
             ) \
             WHERE rn <= ?1 \
             ORDER BY rn ASC, created_at DESC \
             LIMIT ?2",
        )
        .bind(&[js_i64(per_source), js_i64(limit)])?
        .all()
        .await?
        .results()?;
    rows.into_iter().map(MediaClip::try_from).collect()
}

pub async fn delete_clips(db: &D1Database, clip_ids: &[String]) -> Result<u64> {
    if clip_ids.is_empty() {
        return Ok(0);
    }
    let mut freed_bytes: u64 = 0;
    let mut stmts = Vec::with_capacity(clip_ids.len());
    for cid in clip_ids {
        if let Some(c) = get_clip_by_id(db, cid).await? {
            freed_bytes = freed_bytes.saturating_add(c.byte_size);
        }
        stmts.push(
            db.prepare("DELETE FROM media_clips WHERE id = ?1")
                .bind(&[js_str(cid)])?,
        );
    }
    run_batched(db, stmts).await?;
    Ok(freed_bytes)
}

// --- Full Ingest State & Bounded On-Demand Planner Input ---

pub async fn load_ingest_state(db: &D1Database, now: DateTime<Utc>) -> Result<IngestStateResponse> {
    let profile = get_profile(db).await?;
    let podcast_feeds = list_feeds(db).await?;

    let source_rows: Vec<SourceRow> = db
        .prepare(
            "SELECT id, feed_id, guid, title, published_at, dialect, source_url, ingested_at \
             FROM media_sources ORDER BY ingested_at DESC",
        )
        .all()
        .await?
        .results()?;
    let media_sources: Vec<MediaSource> = source_rows
        .into_iter()
        .map(MediaSource::try_from)
        .collect::<Result<_>>()?;
    let known_guids: Vec<String> = media_sources.iter().map(|s| s.guid.clone()).collect();

    let item_rows: Vec<ItemRow> = db
        .prepare(
            "SELECT id, type, french, lemma_key, spoken_form, english, register, \
             cefr_band, grammar_cluster, frequency_rank FROM items ORDER BY id ASC",
        )
        .all()
        .await?
        .results()?;
    let items: Vec<Item> = item_rows
        .into_iter()
        .map(Item::try_from)
        .collect::<Result<_>>()?;

    let progress_rows: Vec<ProgressRow> = db
        .prepare(
            "SELECT item_id, modality, stability, difficulty, reps, lapses, state, \
             last_review_at, next_review_at FROM user_progress",
        )
        .all()
        .await?
        .results()?;
    let user_progress: Vec<UserProgress> = progress_rows
        .into_iter()
        .map(UserProgress::try_from)
        .collect::<Result<_>>()?;

    let cutoff_30d = (now - Duration::days(30)).to_rfc3339();
    let error_rows: Vec<ErrorLogRow> = db
        .prepare(
            "SELECT id, session_id, category, prompt, user_answer, correction, created_at \
             FROM error_log WHERE created_at >= ?1 ORDER BY created_at DESC",
        )
        .bind(&[js_str(&cutoff_30d)])?
        .all()
        .await?
        .results()?;
    let recent_error_log: Vec<ErrorLogEntry> = error_rows
        .into_iter()
        .map(ErrorLogEntry::try_from)
        .collect::<Result<_>>()?;

    let turn_rows: Vec<TurnLogRow> = db
        .prepare(
            "SELECT id, session_id, item_id, modality, recalled, needed_hint, primed_in_prompt, \
             error_severity, computed_grade, elapsed_days, context_snippet, created_at \
             FROM turn_logs ORDER BY item_id ASC, modality ASC, created_at ASC",
        )
        .all()
        .await?
        .results()?;
    let turn_logs: Vec<TurnLog> = turn_rows
        .into_iter()
        .map(TurnLog::try_from)
        .collect::<Result<_>>()?;

    let clip_rows: Vec<ClipRow> = db
        .prepare(
            "SELECT id, source_id, start_ms, end_ms, r2_audio_key, byte_size, transcript, \
             word_timestamps_json, wpm, play_count, last_played_at, created_at \
             FROM published_media_clips ORDER BY created_at ASC",
        )
        .all()
        .await?
        .results()?;
    let media_clips: Vec<MediaClip> = clip_rows
        .into_iter()
        .map(MediaClip::try_from)
        .collect::<Result<_>>()?;

    let total_r2_bytes: u64 = media_clips.iter().map(|c| c.byte_size).sum();

    let clip_items: Vec<ClipItemLink> = db
        .prepare(
            "SELECT clip_id, item_id FROM clip_items JOIN published_media_clips ON clip_id = id",
        )
        .all()
        .await?
        .results()?;

    Ok(IngestStateResponse {
        profile,
        podcast_feeds,
        known_guids,
        items,
        user_progress,
        recent_error_log,
        turn_logs,
        media_sources,
        media_clips,
        clip_items,
        total_r2_bytes,
    })
}

/// Lightweight indexed loader for on-demand fallback / override planning in Worker.
pub async fn load_planner_input(
    db: &D1Database,
    now: DateTime<Utc>,
    minutes_override: Option<u32>,
    focus_override: Option<String>,
) -> Result<PlannerInput> {
    let profile = get_profile(db)
        .await?
        .unwrap_or_else(|| default_profile(now));

    let item_rows: Vec<ItemRow> = db
        .prepare(
            "SELECT id, type, french, lemma_key, spoken_form, english, register, \
             cefr_band, grammar_cluster, frequency_rank FROM items LIMIT 500",
        )
        .all()
        .await?
        .results()?;
    let items: Vec<Item> = item_rows
        .into_iter()
        .map(Item::try_from)
        .collect::<Result<_>>()?;

    let progress_rows: Vec<ProgressRow> = db
        .prepare(
            "SELECT item_id, modality, stability, difficulty, reps, lapses, state, \
             last_review_at, next_review_at FROM user_progress \
             ORDER BY next_review_at ASC LIMIT 300",
        )
        .all()
        .await?
        .results()?;
    let progress: Vec<UserProgress> = progress_rows
        .into_iter()
        .map(UserProgress::try_from)
        .collect::<Result<_>>()?;

    let cutoff_30d = (now - Duration::days(30)).to_rfc3339();
    let error_rows: Vec<ErrorLogRow> = db
        .prepare(
            "SELECT id, session_id, category, prompt, user_answer, correction, created_at \
             FROM error_log WHERE created_at >= ?1 ORDER BY created_at DESC LIMIT 100",
        )
        .bind(&[js_str(&cutoff_30d)])?
        .all()
        .await?
        .results()?;
    let recent_error_logs: Vec<ErrorLogEntry> = error_rows
        .into_iter()
        .map(ErrorLogEntry::try_from)
        .collect::<Result<_>>()?;

    let turn_rows: Vec<TurnLogRow> = db
        .prepare(
            "SELECT id, session_id, item_id, modality, recalled, needed_hint, primed_in_prompt, \
             error_severity, computed_grade, elapsed_days, context_snippet, created_at \
             FROM turn_logs ORDER BY created_at DESC LIMIT 150",
        )
        .all()
        .await?
        .results()?;
    let recent_turn_logs: Vec<TurnLog> = turn_rows
        .into_iter()
        .map(TurnLog::try_from)
        .collect::<Result<_>>()?;

    let clip_rows: Vec<ClipRow> = db
        .prepare(
            "SELECT id, source_id, start_ms, end_ms, r2_audio_key, byte_size, transcript, \
             word_timestamps_json, wpm, play_count, last_played_at, created_at \
             FROM published_media_clips ORDER BY created_at DESC LIMIT 60",
        )
        .all()
        .await?
        .results()?;
    let clips: Vec<MediaClip> = clip_rows
        .into_iter()
        .map(MediaClip::try_from)
        .collect::<Result<_>>()?;

    let clip_items: Vec<ClipItemLink> = db
        .prepare(
            "SELECT ci.clip_id, ci.item_id FROM clip_items ci \
             INNER JOIN (SELECT id FROM published_media_clips ORDER BY created_at DESC LIMIT 60) mc \
             ON ci.clip_id = mc.id",
        )
        .all()
        .await?
        .results()?;

    let source_rows: Vec<SourceRow> = db
        .prepare(
            "SELECT id, feed_id, guid, title, published_at, dialect, source_url, ingested_at \
             FROM media_sources ORDER BY ingested_at DESC LIMIT 40",
        )
        .all()
        .await?
        .results()?;
    let sources: Vec<MediaSource> = source_rows
        .into_iter()
        .map(MediaSource::try_from)
        .collect::<Result<_>>()?;

    Ok(PlannerInput {
        profile,
        items,
        progress,
        recent_turn_logs,
        recent_error_logs,
        clips,
        clip_items,
        sources,
        now,
        minutes_override,
        focus_override,
    })
}

// --- OAuth tables ---

pub async fn insert_oauth_client(
    db: &D1Database,
    client_id: &str,
    redirect_uris_json: &str,
    client_name: Option<&str>,
    created_at: DateTime<Utc>,
) -> Result<()> {
    db.prepare(
        "INSERT INTO oauth_clients (client_id, redirect_uris_json, client_name, created_at) \
         VALUES (?1, ?2, ?3, ?4)",
    )
    .bind(&[
        js_str(client_id),
        js_str(redirect_uris_json),
        js_opt_str(client_name),
        js_str(&created_at.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn get_oauth_client(db: &D1Database, client_id: &str) -> Result<Option<OAuthClientRow>> {
    db.prepare(
        "SELECT client_id, redirect_uris_json, client_name, created_at \
         FROM oauth_clients WHERE client_id = ?1",
    )
    .bind(&[js_str(client_id)])?
    .first(None)
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_oauth_code(
    db: &D1Database,
    code: &str,
    client_id: &str,
    code_challenge: &str,
    code_challenge_method: &str,
    redirect_uri: &str,
    scope: Option<&str>,
    resource: Option<&str>,
    expires_at: DateTime<Utc>,
) -> Result<()> {
    db.prepare(
        "INSERT INTO oauth_codes \
         (code, client_id, code_challenge, code_challenge_method, redirect_uri, scope, resource, expires_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )
    .bind(&[
        js_str(code),
        js_str(client_id),
        js_str(code_challenge),
        js_str(code_challenge_method),
        js_str(redirect_uri),
        js_opt_str(scope),
        js_opt_str(resource),
        js_str(&expires_at.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn consume_oauth_code(db: &D1Database, code: &str) -> Result<Option<OAuthCodeRow>> {
    let row: Option<OAuthCodeRow> = db
        .prepare(
            "SELECT code, client_id, code_challenge, code_challenge_method, redirect_uri, \
             scope, resource, expires_at FROM oauth_codes WHERE code = ?1",
        )
        .bind(&[js_str(code)])?
        .first(None)
        .await?;
    if row.is_some() {
        db.prepare("DELETE FROM oauth_codes WHERE code = ?1")
            .bind(&[js_str(code)])?
            .run()
            .await?;
    }
    Ok(row)
}

pub async fn record_oauth_token(
    db: &D1Database,
    token_hash: &str,
    client_id: &str,
    scope: Option<&str>,
    expires_at: DateTime<Utc>,
) -> Result<()> {
    db.prepare(
        "INSERT OR REPLACE INTO oauth_tokens (token_hash, client_id, scope, expires_at, revoked_at) \
         VALUES (?1, ?2, ?3, ?4, NULL)",
    )
    .bind(&[
        js_str(token_hash),
        js_str(client_id),
        js_opt_str(scope),
        js_str(&expires_at.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}

// --- A1-C2 Montréal Curriculum, Provenance-Gated Writes & Practice Tables ---

fn row_provenance(
    authorship: &str,
    source_ref: String,
    source_url: Option<String>,
    license: String,
    attribution: String,
    checksum_sha256: Option<String>,
    distribution_scope: &str,
) -> Result<Provenance> {
    Ok(Provenance {
        authorship: authorship.parse::<Authorship>().map_err(Error::RustError)?,
        source_ref,
        source_url,
        license,
        attribution,
        checksum_sha256,
        distribution_scope: distribution_scope
            .parse::<DistributionScope>()
            .map_err(Error::RustError)?,
    })
}

#[derive(Deserialize)]
struct NodeRow {
    id: String,
    track_source: String,
    title: String,
    module_name: Option<String>,
    qc_level: String,
    cefr_band: String,
    csps_level: Option<String>,
    skill_modalities_json: String,
    order_index: i64,
    summary: String,
    target_goals_json: String,
    authorship: String,
    source_ref: String,
    source_url: Option<String>,
    license: String,
    attribution: String,
    checksum_sha256: Option<String>,
    distribution_scope: String,
}

impl TryFrom<NodeRow> for CurriculumNode {
    type Error = Error;
    fn try_from(r: NodeRow) -> Result<Self> {
        let skill_modalities: Vec<SkillModality> =
            serde_json::from_str(&r.skill_modalities_json).unwrap_or_default();
        let target_goals: Vec<String> =
            serde_json::from_str(&r.target_goals_json).unwrap_or_default();
        Ok(Self {
            id: r.id,
            track_source: r.track_source,
            title: r.title,
            module_name: r.module_name,
            qc_level: r.qc_level.parse::<QcLevel>().map_err(Error::RustError)?,
            cefr_band: r.cefr_band.parse::<CefrBand>().map_err(Error::RustError)?,
            csps_level: r
                .csps_level
                .as_deref()
                .map(|s| s.parse::<CspsLevel>().map_err(Error::RustError))
                .transpose()?,
            skill_modalities,
            order_index: r.order_index,
            summary: r.summary,
            target_goals,
            provenance: row_provenance(
                &r.authorship,
                r.source_ref,
                r.source_url,
                r.license,
                r.attribution,
                r.checksum_sha256,
                &r.distribution_scope,
            )?,
        })
    }
}

#[derive(Deserialize)]
struct SequenceRow {
    id: String,
    node_id: String,
    title: String,
    qc_level: String,
    cefr_band: String,
    register: String,
    communicative_goals_json: String,
    linguistic_targets_json: String,
    scenario_overlay_en: Option<String>,
    overlay_provenance_json: Option<String>,
    activity_pdf_url: Option<String>,
    guide_pdf_url: Option<String>,
    authorship: String,
    source_ref: String,
    source_url: Option<String>,
    license: String,
    attribution: String,
    checksum_sha256: Option<String>,
    distribution_scope: String,
}

impl TryFrom<SequenceRow> for TaskSequence {
    type Error = Error;
    fn try_from(r: SequenceRow) -> Result<Self> {
        Ok(Self {
            id: r.id,
            node_id: r.node_id,
            title: r.title,
            qc_level: r.qc_level.parse::<QcLevel>().map_err(Error::RustError)?,
            cefr_band: r.cefr_band.parse::<CefrBand>().map_err(Error::RustError)?,
            register: r
                .register
                .parse::<CurriculumRegister>()
                .map_err(Error::RustError)?,
            communicative_goals: serde_json::from_str(&r.communicative_goals_json)
                .unwrap_or_default(),
            linguistic_targets: serde_json::from_str(&r.linguistic_targets_json)
                .unwrap_or_default(),
            scenario_overlay_en: r.scenario_overlay_en,
            overlay_provenance: r
                .overlay_provenance_json
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok()),
            activity_pdf_url: r.activity_pdf_url,
            guide_pdf_url: r.guide_pdf_url,
            provenance: row_provenance(
                &r.authorship,
                r.source_ref,
                r.source_url,
                r.license,
                r.attribution,
                r.checksum_sha256,
                &r.distribution_scope,
            )?,
        })
    }
}

#[derive(Deserialize)]
struct TaskItemRow {
    id: String,
    sequence_id: String,
    item_order: i64,
    title: String,
    skill_modality: String,
    scoring_mode: String,
    register: String,
    activity_payload: String,
    guide_payload: Option<String>,
    expected_answer_keys_json: String,
    deterministic_check: Option<String>,
    authorship: String,
    source_ref: String,
    source_url: Option<String>,
    license: String,
    attribution: String,
    checksum_sha256: Option<String>,
    distribution_scope: String,
}

impl TryFrom<TaskItemRow> for TaskItem {
    type Error = Error;
    fn try_from(r: TaskItemRow) -> Result<Self> {
        // Legacy Francium imports treated individual subanswers as alternatives.
        let guide_only = r.sequence_id.starts_with("seq_francium_") && r.guide_payload.is_some();
        Ok(Self {
            id: r.id,
            sequence_id: r.sequence_id,
            item_order: r.item_order,
            title: r.title,
            skill_modality: r
                .skill_modality
                .parse::<SkillModality>()
                .map_err(Error::RustError)?,
            scoring_mode: if guide_only {
                ScoringMode::ModelCompared
            } else {
                r.scoring_mode
                    .parse::<ScoringMode>()
                    .map_err(Error::RustError)?
            },
            register: r
                .register
                .parse::<CurriculumRegister>()
                .map_err(Error::RustError)?,
            activity_payload: r.activity_payload,
            guide_payload: r.guide_payload,
            expected_answer_keys: if guide_only {
                vec![]
            } else {
                serde_json::from_str(&r.expected_answer_keys_json).unwrap_or_default()
            },
            deterministic_check: r
                .deterministic_check
                .as_deref()
                .map(|s| {
                    s.parse::<DeterministicCheckKind>()
                        .map_err(Error::RustError)
                })
                .transpose()?,
            provenance: row_provenance(
                &r.authorship,
                r.source_ref,
                r.source_url,
                r.license,
                r.attribution,
                r.checksum_sha256,
                &r.distribution_scope,
            )?,
        })
    }
}

#[derive(Deserialize)]
struct VerifiedModelAnswerRow {
    id: String,
    task_item_id: String,
    answer_text: String,
    notes: Option<String>,
    authorship: String,
    source_ref: String,
    source_url: Option<String>,
    license: String,
    attribution: String,
    checksum_sha256: Option<String>,
    distribution_scope: String,
    created_at: String,
}

impl TryFrom<VerifiedModelAnswerRow> for VerifiedModelAnswer {
    type Error = Error;
    fn try_from(r: VerifiedModelAnswerRow) -> Result<Self> {
        Ok(Self {
            id: r.id,
            task_item_id: r.task_item_id,
            answer_text: r.answer_text,
            notes: r.notes,
            provenance: row_provenance(
                &r.authorship,
                r.source_ref,
                r.source_url,
                r.license,
                r.attribution,
                r.checksum_sha256,
                &r.distribution_scope,
            )?,
            created_at: parse_rfc3339(&r.created_at)?,
        })
    }
}

#[derive(Deserialize)]
struct MissedPhraseRow {
    id: String,
    french_phrase: String,
    spoken_form: Option<String>,
    english_gloss: String,
    qc_level: String,
    audio_clip_ref: Option<String>,
    loop_start_ms: Option<u64>,
    loop_end_ms: Option<u64>,
    stability: f64,
    difficulty: f64,
    reps: u32,
    lapses: u32,
    state: String,
    last_review_at: Option<String>,
    next_review_at: Option<String>,
    authorship: String,
    source_ref: String,
    source_url: Option<String>,
    license: String,
    attribution: String,
    checksum_sha256: Option<String>,
    distribution_scope: String,
    created_at: String,
}

impl TryFrom<MissedPhraseRow> for MissedPhrase {
    type Error = Error;
    fn try_from(r: MissedPhraseRow) -> Result<Self> {
        Ok(Self {
            id: r.id,
            french_phrase: r.french_phrase,
            spoken_form: r.spoken_form,
            english_gloss: r.english_gloss,
            qc_level: r.qc_level.parse::<QcLevel>().map_err(Error::RustError)?,
            audio_clip_ref: r.audio_clip_ref,
            loop_start_ms: r.loop_start_ms,
            loop_end_ms: r.loop_end_ms,
            stability: r.stability,
            difficulty: r.difficulty,
            reps: r.reps,
            lapses: r.lapses,
            state: r.state.parse::<CardState>().map_err(Error::RustError)?,
            last_review_at: parse_opt_rfc3339(r.last_review_at)?,
            next_review_at: parse_opt_rfc3339(r.next_review_at)?,
            provenance: row_provenance(
                &r.authorship,
                r.source_ref,
                r.source_url,
                r.license,
                r.attribution,
                r.checksum_sha256,
                &r.distribution_scope,
            )?,
            created_at: parse_rfc3339(&r.created_at)?,
        })
    }
}

#[derive(Deserialize)]
struct SpeakingAttemptRow {
    id: String,
    sequence_id: Option<String>,
    qc_level: String,
    sprint_round: String,
    duration_secs: f64,
    audio_r2_key: Option<String>,
    self_transcript: Option<String>,
    hesitation_notes: Option<String>,
    conflict_explained: i64,
    specific_alternative: i64,
    followup_answered: i64,
    plan_confirmed: i64,
    acoustic_metrics_json: Option<String>,
    #[serde(default)]
    objective_id: Option<String>,
    #[serde(default)]
    content_ref: Option<String>,
    #[serde(default)]
    content_type: Option<String>,
    #[serde(default)]
    skill_id: Option<String>,
    created_at: String,
}

impl TryFrom<SpeakingAttemptRow> for SpeakingAttempt {
    type Error = Error;
    fn try_from(r: SpeakingAttemptRow) -> Result<Self> {
        Ok(Self {
            id: r.id,
            sequence_id: r.sequence_id,
            qc_level: r.qc_level.parse::<QcLevel>().map_err(Error::RustError)?,
            sprint_round: r
                .sprint_round
                .parse::<SpeakingSprintRound>()
                .map_err(Error::RustError)?,
            duration_secs: r.duration_secs,
            audio_r2_key: r.audio_r2_key,
            self_transcript: r.self_transcript,
            hesitation_notes: r.hesitation_notes,
            rubric: CommunicativeRubric {
                conflict_explained: r.conflict_explained != 0,
                specific_alternative: r.specific_alternative != 0,
                followup_answered: r.followup_answered != 0,
                plan_confirmed: r.plan_confirmed != 0,
            },
            acoustic_metrics_json: r.acoustic_metrics_json,
            objective_id: r.objective_id,
            content_ref: r.content_ref,
            content_type: r.content_type,
            skill_id: r.skill_id,
            created_at: parse_rfc3339(&r.created_at)?,
        })
    }
}

#[derive(Deserialize)]
struct OralScheduleRow {
    sequence_id: String,
    qc_level: String,
    stage: u8,
    last_practiced_at: Option<String>,
    next_due_at: String,
    reps: u32,
}

impl TryFrom<OralScheduleRow> for OralScheduleState {
    type Error = Error;
    fn try_from(r: OralScheduleRow) -> Result<Self> {
        Ok(Self {
            sequence_id: r.sequence_id,
            qc_level: r.qc_level.parse::<QcLevel>().map_err(Error::RustError)?,
            stage: r.stage,
            last_practiced_at: parse_opt_rfc3339(r.last_practiced_at)?,
            next_due_at: parse_rfc3339(&r.next_due_at)?,
            reps: r.reps,
        })
    }
}

#[derive(Deserialize)]
struct ContentGapRow {
    id: String,
    missing_competency: String,
    qc_level: String,
    skill_modality: String,
    suggested_human_source: String,
    reason: String,
    resolved: i64,
    created_at: String,
}

impl TryFrom<ContentGapRow> for ContentGap {
    type Error = Error;
    fn try_from(r: ContentGapRow) -> Result<Self> {
        Ok(Self {
            id: r.id,
            missing_competency: r.missing_competency,
            qc_level: r.qc_level.parse::<QcLevel>().map_err(Error::RustError)?,
            skill_modality: r
                .skill_modality
                .parse::<SkillModality>()
                .map_err(Error::RustError)?,
            suggested_human_source: r.suggested_human_source,
            reason: r.reason,
            resolved: r.resolved != 0,
            created_at: parse_rfc3339(&r.created_at)?,
        })
    }
}

#[derive(Deserialize)]
struct ParseReviewRow {
    id: String,
    source_name: String,
    source_url: String,
    checksum_sha256: Option<String>,
    reason: String,
    raw_extracted_text: String,
    status: String,
    created_at: String,
}

impl TryFrom<ParseReviewRow> for ParseReviewEntry {
    type Error = Error;
    fn try_from(r: ParseReviewRow) -> Result<Self> {
        Ok(Self {
            id: r.id,
            source_name: r.source_name,
            source_url: r.source_url,
            checksum_sha256: r.checksum_sha256,
            reason: r.reason,
            raw_extracted_text: r.raw_extracted_text,
            status: r.status,
            created_at: parse_rfc3339(&r.created_at)?,
        })
    }
}

pub async fn insert_content_gap(db: &D1Database, gap: &ContentGap) -> Result<()> {
    db.prepare(
        "INSERT OR REPLACE INTO content_gaps \
         (id, missing_competency, qc_level, skill_modality, suggested_human_source, reason, resolved, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )
    .bind(&[
        js_str(&gap.id),
        js_str(&gap.missing_competency),
        js_str(gap.qc_level.as_str()),
        js_str(gap.skill_modality.as_str()),
        js_str(&gap.suggested_human_source),
        js_str(&gap.reason),
        js_bool(gap.resolved),
        js_str(&gap.created_at.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn upsert_curriculum_batch(
    db: &D1Database,
    batch: &CurriculumIngestBatch,
    now: DateTime<Utc>,
) -> Result<()> {
    // Hard provenance gate BEFORE any write
    for seq in &batch.sequences {
        if let Err((err, gap)) = validate_or_build_gap(
            &seq.title,
            &seq.provenance,
            format!("gap_prov_{}", seq.id),
            format!("Task sequence '{}'", seq.title),
            seq.qc_level,
            SkillModality::PO,
            seq.provenance.source_ref.clone(),
            now,
        ) {
            let _ = insert_content_gap(db, &gap).await;
            return Err(Error::RustError(format!(
                "Provenance rejected for sequence {}: {err}",
                seq.id
            )));
        }
    }
    for item in &batch.task_items {
        if let Err((err, gap)) = validate_or_build_gap(
            &item.activity_payload,
            &item.provenance,
            format!("gap_prov_{}", item.id),
            format!("Task item '{}'", item.title),
            QcLevel::Qc3,
            item.skill_modality,
            item.provenance.source_ref.clone(),
            now,
        ) {
            let _ = insert_content_gap(db, &gap).await;
            return Err(Error::RustError(format!(
                "Provenance rejected for task_item {}: {err}",
                item.id
            )));
        }
        if let Some(guide) = item.guide_payload.as_deref() {
            if let Err(err) = validate_human_provenance(guide, &item.provenance) {
                return Err(Error::RustError(format!(
                    "Provenance rejected for guide_payload {}: {err}",
                    item.id
                )));
            }
        }
    }
    for ans in &batch.verified_answers {
        if let Err(err) = validate_human_provenance(&ans.answer_text, &ans.provenance) {
            return Err(Error::RustError(format!(
                "Provenance rejected for verified_answer {}: {err}",
                ans.id
            )));
        }
    }

    // REPLACE deletes the parent first, cascading through schedules,
    // task attempts and answers even when re-importing the same course.
    let mut stmts = Vec::new();
    for n in &batch.nodes {
        let mod_json = serde_json::to_string(&n.skill_modalities).unwrap_or_else(|_| "[]".into());
        let goals_json = serde_json::to_string(&n.target_goals).unwrap_or_else(|_| "[]".into());
        stmts.push(
            db.prepare(
                "INSERT INTO curriculum_nodes \
                 (id, track_source, title, module_name, qc_level, cefr_band, csps_level, skill_modalities_json, \
                  order_index, summary, target_goals_json, authorship, source_ref, source_url, license, attribution, \
                  checksum_sha256, distribution_scope) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18) \
                 ON CONFLICT(id) DO UPDATE SET \
                 (track_source,title,module_name,qc_level,cefr_band,csps_level,skill_modalities_json, \
                  order_index,summary,target_goals_json,authorship,source_ref,source_url,license, \
                  attribution,checksum_sha256,distribution_scope) = \
                 (?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
            )
            .bind(&[
                js_str(&n.id),
                js_str(&n.track_source),
                js_str(&n.title),
                js_opt_str(n.module_name.as_deref()),
                js_str(n.qc_level.as_str()),
                js_str(n.cefr_band.as_str()),
                js_opt_str(n.csps_level.map(|c| c.as_str())),
                js_str(&mod_json),
                js_i64(n.order_index),
                js_str(&n.summary),
                js_str(&goals_json),
                js_str(n.provenance.authorship.as_str()),
                js_str(&n.provenance.source_ref),
                js_opt_str(n.provenance.source_url.as_deref()),
                js_str(&n.provenance.license),
                js_str(&n.provenance.attribution),
                js_opt_str(n.provenance.checksum_sha256.as_deref()),
                js_str(n.provenance.distribution_scope.as_str()),
            ])?,
        );
    }

    for s in &batch.sequences {
        let cg = serde_json::to_string(&s.communicative_goals).unwrap_or_else(|_| "[]".into());
        let lt = serde_json::to_string(&s.linguistic_targets).unwrap_or_else(|_| "[]".into());
        let ov_prov = s
            .overlay_provenance
            .as_ref()
            .and_then(|p| serde_json::to_string(p).ok());
        stmts.push(
            db.prepare(
                "INSERT INTO task_sequences \
                 (id, node_id, title, qc_level, cefr_band, register, communicative_goals_json, linguistic_targets_json, \
                  scenario_overlay_en, overlay_provenance_json, activity_pdf_url, guide_pdf_url, authorship, source_ref, \
                  source_url, license, attribution, checksum_sha256, distribution_scope) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19) \
                 ON CONFLICT(id) DO UPDATE SET \
                 (node_id,title,qc_level,cefr_band,register,communicative_goals_json,linguistic_targets_json, \
                  scenario_overlay_en,overlay_provenance_json,activity_pdf_url,guide_pdf_url,authorship, \
                  source_ref,source_url,license,attribution,checksum_sha256,distribution_scope) = \
                 (?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",
            )
            .bind(&[
                js_str(&s.id),
                js_str(&s.node_id),
                js_str(&s.title),
                js_str(s.qc_level.as_str()),
                js_str(s.cefr_band.as_str()),
                js_str(s.register.as_str()),
                js_str(&cg),
                js_str(&lt),
                js_opt_str(s.scenario_overlay_en.as_deref()),
                js_opt_str(ov_prov.as_deref()),
                js_opt_str(s.activity_pdf_url.as_deref()),
                js_opt_str(s.guide_pdf_url.as_deref()),
                js_str(s.provenance.authorship.as_str()),
                js_str(&s.provenance.source_ref),
                js_opt_str(s.provenance.source_url.as_deref()),
                js_str(&s.provenance.license),
                js_str(&s.provenance.attribution),
                js_opt_str(s.provenance.checksum_sha256.as_deref()),
                js_str(s.provenance.distribution_scope.as_str()),
            ])?,
        );
    }

    for ti in &batch.task_items {
        let keys_json =
            serde_json::to_string(&ti.expected_answer_keys).unwrap_or_else(|_| "[]".into());
        stmts.push(
            db.prepare(
                "INSERT INTO task_items \
                 (id, sequence_id, item_order, title, skill_modality, scoring_mode, register, activity_payload, \
                  guide_payload, expected_answer_keys_json, deterministic_check, authorship, source_ref, source_url, \
                  license, attribution, checksum_sha256, distribution_scope) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18) \
                 ON CONFLICT(id) DO UPDATE SET \
                 (sequence_id,item_order,title,skill_modality,scoring_mode,register,activity_payload, \
                  guide_payload,expected_answer_keys_json,deterministic_check,authorship,source_ref, \
                  source_url,license,attribution,checksum_sha256,distribution_scope) = \
                 (?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
            )
            .bind(&[
                js_str(&ti.id),
                js_str(&ti.sequence_id),
                js_i64(ti.item_order),
                js_str(&ti.title),
                js_str(ti.skill_modality.as_str()),
                js_str(ti.scoring_mode.as_str()),
                js_str(ti.register.as_str()),
                js_str(&ti.activity_payload),
                js_opt_str(ti.guide_payload.as_deref()),
                js_str(&keys_json),
                js_opt_str(ti.deterministic_check.map(|d| d.as_str())),
                js_str(ti.provenance.authorship.as_str()),
                js_str(&ti.provenance.source_ref),
                js_opt_str(ti.provenance.source_url.as_deref()),
                js_str(&ti.provenance.license),
                js_str(&ti.provenance.attribution),
                js_opt_str(ti.provenance.checksum_sha256.as_deref()),
                js_str(ti.provenance.distribution_scope.as_str()),
            ])?,
        );
    }

    for v in &batch.verified_answers {
        stmts.push(
            db.prepare(
                "INSERT OR REPLACE INTO verified_model_answers \
                 (id, task_item_id, answer_text, notes, authorship, source_ref, source_url, license, attribution, \
                  checksum_sha256, distribution_scope, created_at) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            )
            .bind(&[
                js_str(&v.id),
                js_str(&v.task_item_id),
                js_str(&v.answer_text),
                js_opt_str(v.notes.as_deref()),
                js_str(v.provenance.authorship.as_str()),
                js_str(&v.provenance.source_ref),
                js_opt_str(v.provenance.source_url.as_deref()),
                js_str(&v.provenance.license),
                js_str(&v.provenance.attribution),
                js_opt_str(v.provenance.checksum_sha256.as_deref()),
                js_str(v.provenance.distribution_scope.as_str()),
                js_str(&v.created_at.to_rfc3339()),
            ])?,
        );
    }

    for g in &batch.content_gaps {
        stmts.push(
            db.prepare(
                "INSERT INTO content_gaps \
                 (id, missing_competency, qc_level, skill_modality, suggested_human_source, reason, resolved, created_at) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8) \
                 ON CONFLICT(id) DO UPDATE SET \
                 (missing_competency,qc_level,skill_modality,suggested_human_source,reason,resolved) = \
                 (?2,?3,?4,?5,?6,?7) WHERE NOT (id GLOB 'gap_sofad_*' AND resolved = 1)",
            )
            .bind(&[
                js_str(&g.id),
                js_str(&g.missing_competency),
                js_str(g.qc_level.as_str()),
                js_str(g.skill_modality.as_str()),
                js_str(&g.suggested_human_source),
                js_str(&g.reason),
                js_bool(g.resolved),
                js_str(&g.created_at.to_rfc3339()),
            ])?,
        );
    }

    for r in &batch.parse_review_entries {
        stmts.push(
            db.prepare(
                "INSERT INTO parse_review_queue \
                 (id, source_name, source_url, checksum_sha256, reason, raw_extracted_text, status, created_at) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8) \
                 ON CONFLICT(id) DO UPDATE SET \
                 (source_name,source_url,checksum_sha256,reason,raw_extracted_text,status) = \
                 (?2,?3,?4,?5,?6,?7) WHERE NOT (id GLOB 'pr_sofad_*' AND status NOT IN ('pending','pending_review'))",
            )
            .bind(&[
                js_str(&r.id),
                js_str(&r.source_name),
                js_str(&r.source_url),
                js_opt_str(r.checksum_sha256.as_deref()),
                js_str(&r.reason),
                js_str(&r.raw_extracted_text),
                js_str(&r.status),
                js_str(&r.created_at.to_rfc3339()),
            ])?,
        );
    }

    run_batched(db, stmts).await
}

pub async fn list_curriculum_nodes(db: &D1Database) -> Result<Vec<CurriculumNode>> {
    let rows: Vec<NodeRow> = db
        .prepare("SELECT * FROM curriculum_nodes ORDER BY order_index ASC, qc_level ASC")
        .all()
        .await?
        .results()?;
    rows.into_iter().map(CurriculumNode::try_from).collect()
}

pub async fn list_task_sequences(
    db: &D1Database,
    qc_filter: Option<QcLevel>,
) -> Result<Vec<TaskSequence>> {
    let rows: Vec<SequenceRow> = if let Some(qc) = qc_filter {
        db.prepare("SELECT * FROM task_sequences WHERE qc_level = ?1 ORDER BY title ASC")
            .bind(&[js_str(qc.as_str())])?
            .all()
            .await?
            .results()?
    } else {
        db.prepare("SELECT * FROM task_sequences ORDER BY qc_level ASC, title ASC")
            .all()
            .await?
            .results()?
    };
    rows.into_iter().map(TaskSequence::try_from).collect()
}

pub async fn get_task_sequence(db: &D1Database, seq_id: &str) -> Result<Option<TaskSequence>> {
    let row: Option<SequenceRow> = db
        .prepare("SELECT * FROM task_sequences WHERE id = ?1")
        .bind(&[js_str(seq_id)])?
        .first(None)
        .await?;
    row.map(TaskSequence::try_from).transpose()
}

pub async fn list_task_items_for_sequence(db: &D1Database, seq_id: &str) -> Result<Vec<TaskItem>> {
    let rows: Vec<TaskItemRow> = db
        .prepare("SELECT * FROM task_items WHERE sequence_id = ?1 ORDER BY item_order ASC")
        .bind(&[js_str(seq_id)])?
        .all()
        .await?
        .results()?;
    rows.into_iter().map(TaskItem::try_from).collect()
}

pub async fn get_task_item(db: &D1Database, item_id: &str) -> Result<Option<TaskItem>> {
    let row: Option<TaskItemRow> = db
        .prepare("SELECT * FROM task_items WHERE id = ?1")
        .bind(&[js_str(item_id)])?
        .first(None)
        .await?;
    row.map(TaskItem::try_from).transpose()
}

pub async fn count_task_attempts(db: &D1Database, item_id: &str) -> Result<usize> {
    let cnt: Option<u32> = db
        .prepare("SELECT COUNT(*) AS cnt FROM task_attempts WHERE task_item_id = ?1")
        .bind(&[js_str(item_id)])?
        .first(Some("cnt"))
        .await?;
    Ok(cnt.unwrap_or(0) as usize)
}

pub async fn insert_task_attempt(db: &D1Database, a: &TaskAttempt) -> Result<()> {
    let notes_json = serde_json::to_string(&a.deterministic_notes).unwrap_or_else(|_| "[]".into());
    db.prepare(
        "INSERT INTO task_attempts (id, task_item_id, response_text, is_correct, deterministic_notes_json, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )
    .bind(&[
        js_str(&a.id),
        js_str(&a.task_item_id),
        js_str(&a.response_text),
        match a.is_correct {
            Some(b) => js_bool(b),
            None => JsValue::NULL,
        },
        js_str(&notes_json),
        js_str(&a.created_at.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn list_verified_answers_for_item(
    db: &D1Database,
    item_id: &str,
) -> Result<Vec<VerifiedModelAnswer>> {
    let rows: Vec<VerifiedModelAnswerRow> = db
        .prepare(
            "SELECT * FROM verified_model_answers WHERE task_item_id = ?1 \
             AND NOT (id = 'vma_' || task_item_id AND notes IS 'Verbatim UdeM Guide pédagogique') ORDER BY created_at ASC",
        )
        .bind(&[js_str(item_id)])?
        .all()
        .await?
        .results()?;
    rows.into_iter()
        .map(VerifiedModelAnswer::try_from)
        .collect()
}

pub async fn insert_verified_model_answer(
    db: &D1Database,
    ans: &VerifiedModelAnswer,
    now: DateTime<Utc>,
) -> Result<()> {
    if let Err((err, gap)) = validate_or_build_gap(
        &ans.answer_text,
        &ans.provenance,
        format!("gap_vma_{}", ans.id),
        format!("Verified model answer for {}", ans.task_item_id),
        QcLevel::Qc3,
        SkillModality::PO,
        ans.provenance.source_ref.clone(),
        now,
    ) {
        let _ = insert_content_gap(db, &gap).await;
        return Err(Error::RustError(format!("Provenance rejected: {err}")));
    }
    db.prepare(
        "INSERT OR REPLACE INTO verified_model_answers \
         (id, task_item_id, answer_text, notes, authorship, source_ref, source_url, license, attribution, \
          checksum_sha256, distribution_scope, created_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
    )
    .bind(&[
        js_str(&ans.id),
        js_str(&ans.task_item_id),
        js_str(&ans.answer_text),
        js_opt_str(ans.notes.as_deref()),
        js_str(ans.provenance.authorship.as_str()),
        js_str(&ans.provenance.source_ref),
        js_opt_str(ans.provenance.source_url.as_deref()),
        js_str(&ans.provenance.license),
        js_str(&ans.provenance.attribution),
        js_opt_str(ans.provenance.checksum_sha256.as_deref()),
        js_str(ans.provenance.distribution_scope.as_str()),
        js_str(&ans.created_at.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn list_missed_phrases(db: &D1Database) -> Result<Vec<MissedPhrase>> {
    let rows: Vec<MissedPhraseRow> = db
        .prepare(
            "SELECT * FROM missed_phrases ORDER BY next_review_at ASC, created_at DESC LIMIT 200",
        )
        .all()
        .await?
        .results()?;
    rows.into_iter().map(MissedPhrase::try_from).collect()
}

pub async fn get_missed_phrase(db: &D1Database, id: &str) -> Result<Option<MissedPhrase>> {
    let row: Option<MissedPhraseRow> = db
        .prepare("SELECT * FROM missed_phrases WHERE id = ?1")
        .bind(&[js_str(id)])?
        .first(None)
        .await?;
    row.map(MissedPhrase::try_from).transpose()
}

pub async fn upsert_missed_phrase(
    db: &D1Database,
    p: &MissedPhrase,
    now: DateTime<Utc>,
) -> Result<()> {
    if let Err((err, gap)) = validate_or_build_gap(
        &p.french_phrase,
        &p.provenance,
        format!("gap_mp_{}", p.id),
        format!("Missed phrase '{}'", p.english_gloss),
        p.qc_level,
        SkillModality::PO,
        p.provenance.source_ref.clone(),
        now,
    ) {
        let _ = insert_content_gap(db, &gap).await;
        return Err(Error::RustError(format!("Provenance rejected: {err}")));
    }
    db.prepare(
        "INSERT OR REPLACE INTO missed_phrases \
         (id, french_phrase, spoken_form, english_gloss, qc_level, audio_clip_ref, loop_start_ms, loop_end_ms, \
          stability, difficulty, reps, lapses, state, last_review_at, next_review_at, authorship, source_ref, \
          source_url, license, attribution, checksum_sha256, distribution_scope, created_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23)",
    )
    .bind(&[
        js_str(&p.id),
        js_str(&p.french_phrase),
        js_opt_str(p.spoken_form.as_deref()),
        js_str(&p.english_gloss),
        js_str(p.qc_level.as_str()),
        js_opt_str(p.audio_clip_ref.as_deref()),
        p.loop_start_ms.map(js_u64).unwrap_or(JsValue::NULL),
        p.loop_end_ms.map(js_u64).unwrap_or(JsValue::NULL),
        js_f64(p.stability),
        js_f64(p.difficulty),
        js_i64(p.reps as i64),
        js_i64(p.lapses as i64),
        js_str(p.state.as_str()),
        js_opt_str(p.last_review_at.map(|d| d.to_rfc3339()).as_deref()),
        js_opt_str(p.next_review_at.map(|d| d.to_rfc3339()).as_deref()),
        js_str(p.provenance.authorship.as_str()),
        js_str(&p.provenance.source_ref),
        js_opt_str(p.provenance.source_url.as_deref()),
        js_str(&p.provenance.license),
        js_str(&p.provenance.attribution),
        js_opt_str(p.provenance.checksum_sha256.as_deref()),
        js_str(p.provenance.distribution_scope.as_str()),
        js_str(&p.created_at.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn list_speaking_attempts(db: &D1Database) -> Result<Vec<SpeakingAttempt>> {
    let rows: Vec<SpeakingAttemptRow> = db
        .prepare("SELECT * FROM speaking_attempts ORDER BY created_at DESC LIMIT 50")
        .all()
        .await?
        .results()?;
    rows.into_iter().map(SpeakingAttempt::try_from).collect()
}

pub async fn get_speaking_attempt(db: &D1Database, id: &str) -> Result<Option<SpeakingAttempt>> {
    let row: Option<SpeakingAttemptRow> = db
        .prepare("SELECT * FROM speaking_attempts WHERE id = ?1")
        .bind(&[js_str(id)])?
        .first(None)
        .await?;
    row.map(SpeakingAttempt::try_from).transpose()
}

pub async fn upsert_speaking_attempt(db: &D1Database, a: &SpeakingAttempt) -> Result<()> {
    db.prepare(
        "INSERT OR REPLACE INTO speaking_attempts \
         (id, sequence_id, qc_level, sprint_round, duration_secs, audio_r2_key, self_transcript, \
          hesitation_notes, conflict_explained, specific_alternative, followup_answered, plan_confirmed, \
          acoustic_metrics_json, objective_id, content_ref, content_type, skill_id, created_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
    )
    .bind(&[
        js_str(&a.id),
        js_opt_str(a.sequence_id.as_deref()),
        js_str(a.qc_level.as_str()),
        js_str(a.sprint_round.as_str()),
        js_f64(a.duration_secs),
        js_opt_str(a.audio_r2_key.as_deref()),
        js_opt_str(a.self_transcript.as_deref()),
        js_opt_str(a.hesitation_notes.as_deref()),
        js_bool(a.rubric.conflict_explained),
        js_bool(a.rubric.specific_alternative),
        js_bool(a.rubric.followup_answered),
        js_bool(a.rubric.plan_confirmed),
        js_opt_str(a.acoustic_metrics_json.as_deref()),
        js_opt_str(a.objective_id.as_deref()),
        js_opt_str(a.content_ref.as_deref()),
        js_opt_str(a.content_type.as_deref()),
        js_opt_str(a.skill_id.as_deref()),
        js_str(&a.created_at.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn list_oral_schedule(db: &D1Database) -> Result<Vec<OralScheduleState>> {
    let rows: Vec<OralScheduleRow> = db
        .prepare("SELECT * FROM oral_schedule_state")
        .all()
        .await?
        .results()?;
    rows.into_iter().map(OralScheduleState::try_from).collect()
}

pub async fn get_oral_schedule(db: &D1Database, seq_id: &str) -> Result<Option<OralScheduleState>> {
    let row: Option<OralScheduleRow> = db
        .prepare("SELECT * FROM oral_schedule_state WHERE sequence_id = ?1")
        .bind(&[js_str(seq_id)])?
        .first(None)
        .await?;
    row.map(OralScheduleState::try_from).transpose()
}

pub async fn upsert_oral_schedule(db: &D1Database, st: &OralScheduleState) -> Result<()> {
    db.prepare(
        "INSERT OR REPLACE INTO oral_schedule_state \
         (sequence_id, qc_level, stage, last_practiced_at, next_due_at, reps) \
         VALUES (?1,?2,?3,?4,?5,?6)",
    )
    .bind(&[
        js_str(&st.sequence_id),
        js_str(st.qc_level.as_str()),
        js_i64(st.stage as i64),
        js_opt_str(st.last_practiced_at.map(|d| d.to_rfc3339()).as_deref()),
        js_str(&st.next_due_at.to_rfc3339()),
        js_i64(st.reps as i64),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn insert_external_media_log(db: &D1Database, m: &ExternalMediaLog) -> Result<()> {
    db.prepare(
        "INSERT INTO external_media_logs \
         (id, platform, title, url, qc_level, csps_level, minutes_spent, double_listen_done, notes, created_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
    )
    .bind(&[
        js_str(&m.id),
        js_str(&m.platform),
        js_str(&m.title),
        js_str(&m.url),
        js_str(m.qc_level.as_str()),
        js_opt_str(m.csps_level.map(|c| c.as_str())),
        js_i64(m.minutes_spent as i64),
        js_bool(m.double_listen_done),
        js_opt_str(m.notes.as_deref()),
        js_str(&m.created_at.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn list_content_gaps(db: &D1Database) -> Result<Vec<ContentGap>> {
    let rows: Vec<ContentGapRow> = db
        .prepare("SELECT * FROM content_gaps WHERE resolved = 0 ORDER BY created_at DESC, id")
        .all()
        .await?
        .results()?;
    rows.into_iter().map(ContentGap::try_from).collect()
}

pub async fn list_parse_review_queue(db: &D1Database) -> Result<Vec<ParseReviewEntry>> {
    let rows: Vec<ParseReviewRow> = db
        .prepare(
            "SELECT * FROM parse_review_queue WHERE status != 'resolved' ORDER BY created_at DESC, id",
        )
        .all()
        .await?
        .results()?;
    rows.into_iter().map(ParseReviewEntry::try_from).collect()
}

pub async fn resolve_content_gaps(db: &D1Database, ids: &[String]) -> Result<usize> {
    let mut resolved = 0usize;
    for id in ids {
        if id.trim().is_empty() {
            continue;
        }
        db.prepare("UPDATE content_gaps SET resolved = 1 WHERE id = ?1")
            .bind(&[id.as_str().into()])?
            .run()
            .await?;
        resolved += 1;
    }
    Ok(resolved)
}

pub async fn resolve_parse_review_entries(db: &D1Database, ids: &[String]) -> Result<usize> {
    let mut resolved = 0usize;
    for id in ids {
        if id.trim().is_empty() {
            continue;
        }
        db.prepare("UPDATE parse_review_queue SET status = 'resolved' WHERE id = ?1")
            .bind(&[id.as_str().into()])?
            .run()
            .await?;
        resolved += 1;
    }
    Ok(resolved)
}

// --- Practice Engine D1 Persistence ---

fn default_pending_status() -> String {
    "pending".to_string()
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct PracticeSkillStateRow {
    pub skill_id: String,
    pub status: String,
    pub sets_completed: u32,
    pub last_independent_score: u32,
    pub last_set_total: u32,
    pub best_independent_score: u32,
    pub updated_at: String,
    #[serde(default)]
    pub advanced: i64,
    #[serde(default)]
    pub verified_mastery: i64,
    #[serde(default = "default_pending_status")]
    pub independent_production_status: String,
}

#[derive(Debug, Clone, Deserialize)]
struct PracticeActiveSetRow {
    #[allow(dead_code)]
    id: i64,
    #[allow(dead_code)]
    skill_id: String,
    #[allow(dead_code)]
    mode: String,
    state_json: String,
    #[allow(dead_code)]
    updated_at: String,
    #[allow(dead_code)]
    presented_at: Option<String>,
    presentation_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PresentationIdRow {
    presentation_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct PracticeMemoryRow {
    exercise_id: String,
    skill_id: String,
    stability: f64,
    difficulty: f64,
    reps: u32,
    lapses: u32,
    state: String,
    last_review_at: Option<String>,
    next_review_at: Option<String>,
    last_set_id: Option<String>,
}

impl TryFrom<PracticeMemoryRow> for tutor_core::practice::engine::PracticeMemoryRecord {
    type Error = Error;
    fn try_from(r: PracticeMemoryRow) -> Result<Self> {
        Ok(Self {
            exercise_id: r.exercise_id,
            skill_id: r.skill_id,
            stability: r.stability,
            difficulty: r.difficulty,
            reps: r.reps,
            lapses: r.lapses,
            state: r.state.parse::<CardState>().map_err(Error::RustError)?,
            last_review_at: parse_opt_rfc3339(r.last_review_at)?,
            next_review_at: parse_opt_rfc3339(r.next_review_at)?,
            last_set_id: r.last_set_id,
        })
    }
}

pub async fn list_practice_skill_states(db: &D1Database) -> Result<Vec<PracticeSkillStateRow>> {
    let rows: Vec<PracticeSkillStateRow> = db
        .prepare("SELECT * FROM practice_skill_state")
        .all()
        .await?
        .results()?;
    Ok(rows)
}

pub async fn get_practice_skill_state(
    db: &D1Database,
    skill_id: &str,
) -> Result<Option<PracticeSkillStateRow>> {
    db.prepare("SELECT * FROM practice_skill_state WHERE skill_id = ?1")
        .bind(&[js_str(skill_id)])?
        .first(None)
        .await
}

pub async fn upsert_practice_skill_state(
    db: &D1Database,
    st: &PracticeSkillStateRow,
) -> Result<()> {
    prepare_practice_skill_state(db, st, None)?.run().await?;
    Ok(())
}

pub fn prepare_practice_skill_state(
    db: &D1Database,
    st: &PracticeSkillStateRow,
    snapshot: Option<&str>,
) -> Result<D1PreparedStatement> {
    db.prepare(
        "INSERT OR REPLACE INTO practice_skill_state \
         (skill_id, status, sets_completed, last_independent_score, last_set_total, best_independent_score, updated_at, advanced, verified_mastery, independent_production_status) \
         SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10 \
         WHERE ?11 IS NULL OR EXISTS (SELECT 1 FROM practice_active_set WHERE id=1 AND state_json=?11)",
    )
    .bind(&[
        js_str(&st.skill_id),
        js_str(&st.status),
        js_i64(st.sets_completed as i64),
        js_i64(st.last_independent_score as i64),
        js_i64(st.last_set_total as i64),
        js_i64(st.best_independent_score as i64),
        js_str(&st.updated_at),
        js_i64(st.advanced),
        js_i64(st.verified_mastery),
        js_str(&st.independent_production_status),
        js_opt_str(snapshot),
    ])
}

pub async fn due_chat_focus(db: &D1Database, now: DateTime<Utc>) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct Row {
        exercise_id: String,
    }
    let rows = db
        .prepare(
            "SELECT exercise_id FROM chat_focus c WHERE recalled_at IS NULL AND due_at<=?1 \
         AND NOT EXISTS (SELECT 1 FROM learner_feedback f WHERE f.exercise_id=c.exercise_id \
           AND f.resolved_at IS NULL AND f.category IN ('grading','content','audio')) \
         ORDER BY due_at LIMIT 32",
        )
        .bind(&[js_str(&now.to_rfc3339())])?
        .all()
        .await?
        .results::<Row>()?;
    Ok(rows.into_iter().map(|r| r.exercise_id).collect())
}

pub fn prepare_chat_focus(
    db: &D1Database,
    snapshot: &str,
    ex: &tutor_core::practice::PracticeExercise,
    now: DateTime<Utc>,
) -> Result<D1PreparedStatement> {
    db.prepare(
        "INSERT INTO chat_focus(exercise_id, skill_id, asked_at, due_at) \
         SELECT ?1,?2,?3,?4 WHERE EXISTS(SELECT 1 FROM practice_active_set WHERE id=1 AND state_json=?5) \
         ON CONFLICT(exercise_id) DO UPDATE SET asked_at=excluded.asked_at, due_at=excluded.due_at, \
         requests=requests+1, recalled_at=NULL"
    ).bind(&[js_str(&ex.id), js_str(&ex.skill_id), js_str(&now.to_rfc3339()),
        js_str(&tutor_core::practice::focus::next_check(now).to_rfc3339()), js_str(snapshot)])
}

/// Any exposure resets the delay. Only an independent, delayed first try
/// can end extra practice. Ordinary FSRS reviews continue after that.
pub fn prepare_focus_attempt(
    db: &D1Database,
    snapshot: &str,
    exercise_id: &str,
    unaided_pass: bool,
    now: DateTime<Utc>,
) -> Result<D1PreparedStatement> {
    db.prepare(
        "UPDATE chat_focus SET checks=checks+(due_at<=?2), \
         last_checked_at=CASE WHEN due_at<=?2 THEN ?2 ELSE last_checked_at END, \
         recalled_at=CASE WHEN due_at<=?2 AND ?3=1 THEN ?2 END, due_at=?4 \
         WHERE exercise_id=?1 AND recalled_at IS NULL AND EXISTS \
         (SELECT 1 FROM practice_active_set WHERE id=1 AND state_json=?5)",
    )
    .bind(&[
        js_str(exercise_id),
        js_str(&now.to_rfc3339()),
        js_bool(unaided_pass),
        js_str(&tutor_core::practice::focus::next_check(now).to_rfc3339()),
        js_str(snapshot),
    ])
}

pub async fn get_practice_active_set(
    db: &D1Database,
) -> Result<Option<tutor_core::practice::engine::ActivePracticeSet>> {
    Ok(practice_snapshot(db).await?.map(|(set, _, _)| set))
}

pub async fn get_practice_presentation_id(db: &D1Database) -> Result<Option<String>> {
    Ok(db
        .prepare("SELECT presentation_id FROM practice_active_set WHERE id=1")
        .first::<PresentationIdRow>(None)
        .await?
        .and_then(|row| row.presentation_id))
}

pub async fn practice_snapshot(
    db: &D1Database,
) -> Result<
    Option<(
        tutor_core::practice::engine::ActivePracticeSet,
        String,
        Option<String>,
    )>,
> {
    let row: Option<PracticeActiveSetRow> = db
        .prepare("SELECT * FROM practice_active_set WHERE id = 1")
        .first(None)
        .await?;
    let Some(r) = row else {
        return Ok(None);
    };
    let mut set: tutor_core::practice::engine::ActivePracticeSet =
        serde_json::from_str(&r.state_json).map_err(|e| Error::RustError(e.to_string()))?;
    tutor_core::practice::engine::normalize_saved_dictation(&mut set);
    Ok(Some((set, r.state_json, r.presentation_id)))
}

pub fn prepare_practice_exposure_event(
    db: &D1Database,
    set: &tutor_core::practice::engine::ActivePracticeSet,
    presentation_id: Option<&str>,
    kind: &str,
    event_id: &str,
    now: DateTime<Utc>,
    snapshot: Option<&str>,
) -> Result<D1PreparedStatement> {
    let slot = set
        .slots
        .get(set.current_idx)
        .ok_or_else(|| Error::RustError("Practice set has no current slot".into()))?;
    db.prepare(
        "INSERT INTO practice_exposures \
         (id,presentation_id,kind,set_id,slot_id,slot_index,exercise_id,skill_id,occurred_at) \
         SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9 \
         WHERE ?10 IS NULL OR EXISTS (SELECT 1 FROM practice_active_set WHERE id=1 AND state_json=?10)",
    )
    .bind(&[
        js_str(event_id),
        js_opt_str(presentation_id),
        js_str(kind),
        js_str(&set.set_id),
        js_i64(slot.slot_id as i64),
        js_i64(set.current_idx as i64),
        js_str(&slot.exercise_id),
        js_str(&slot.skill_id),
        js_str(&now.to_rfc3339()),
        js_opt_str(snapshot),
    ])
}

/// Every statement in this D1 transaction checks the same original snapshot.
/// Update (or remove) it last so a racing retry cannot write any evidence.
async fn commit_practice_step_inner(
    db: &D1Database,
    snapshot: &str,
    set: &tutor_core::practice::engine::ActivePracticeSet,
    now: DateTime<Utc>,
    mut writes: Vec<D1PreparedStatement>,
    new_presentation: Option<&str>,
) -> Result<bool> {
    if let Some(id) = new_presentation.filter(|_| !set.finished) {
        writes.push(prepare_practice_exposure_event(
            db,
            set,
            None,
            "presentation",
            id,
            now,
            Some(snapshot),
        )?);
    }
    writes.push(if set.finished {
        db.prepare("DELETE FROM practice_active_set WHERE id=1 AND state_json=?1")
            .bind(&[js_str(snapshot)])?
    } else {
        let json = serde_json::to_string(set).map_err(|e| Error::RustError(e.to_string()))?;
        db.prepare(
            "UPDATE practice_active_set SET state_json=?1,updated_at=?2, \
             presented_at=CASE WHEN ?4 IS NOT NULL THEN ?2 ELSE presented_at END, \
             presentation_id=coalesce(?4,presentation_id) \
             WHERE id=1 AND state_json=?3",
        )
        .bind(&[
            js_str(&json),
            js_str(&now.to_rfc3339()),
            js_str(snapshot),
            js_opt_str(new_presentation),
        ])?
    });
    let results = db.batch(writes).await?;
    let last = results
        .last()
        .ok_or_else(|| Error::RustError("Missing practice write result".into()))?;
    Ok(last.meta()?.and_then(|m| m.changes) == Some(1))
}

pub async fn commit_practice_step(
    db: &D1Database,
    snapshot: &str,
    set: &tutor_core::practice::engine::ActivePracticeSet,
    now: DateTime<Utc>,
    writes: Vec<D1PreparedStatement>,
) -> Result<bool> {
    commit_practice_step_inner(db, snapshot, set, now, writes, None).await
}

pub async fn commit_practice_presentation(
    db: &D1Database,
    snapshot: &str,
    set: &tutor_core::practice::engine::ActivePracticeSet,
    now: DateTime<Utc>,
    writes: Vec<D1PreparedStatement>,
    presentation_id: &str,
) -> Result<bool> {
    commit_practice_step_inner(db, snapshot, set, now, writes, Some(presentation_id)).await
}

pub async fn save_practice_active_set(
    db: &D1Database,
    set: &tutor_core::practice::engine::ActivePracticeSet,
    presentation_id: Option<&str>,
    now: DateTime<Utc>,
) -> Result<()> {
    let json = serde_json::to_string(set).map_err(|e| Error::RustError(e.to_string()))?;
    let mut writes = Vec::new();
    if let Some(id) = presentation_id {
        writes.push(prepare_practice_exposure_event(
            db,
            set,
            None,
            "presentation",
            id,
            now,
            None,
        )?);
    }
    writes.push(
        db.prepare(
            "INSERT OR REPLACE INTO practice_active_set \
             (id,skill_id,mode,state_json,updated_at,presented_at,presentation_id) \
             VALUES (1,?1,?2,?3,?4,CASE WHEN ?5 IS NOT NULL THEN ?4 ELSE NULL END,?5)",
        )
        .bind(&[
            js_str(&set.skill_id),
            js_str(set.mode.as_str()),
            js_str(&json),
            js_str(&now.to_rfc3339()),
            js_opt_str(presentation_id),
        ])?,
    );
    db.batch(writes).await?;
    Ok(())
}

pub async fn clear_practice_active_set(db: &D1Database) -> Result<()> {
    db.prepare("DELETE FROM practice_active_set WHERE id = 1")
        .run()
        .await?;
    Ok(())
}

pub fn prepare_learning_observation(
    db: &D1Database,
    clean: &serde_json::Value,
    now: &str,
) -> Result<D1PreparedStatement> {
    let text = |key: &str| clean.get(key).and_then(serde_json::Value::as_str);
    let number = |key: &str| clean.get(key).and_then(serde_json::Value::as_i64);
    db.prepare(
        "INSERT INTO learning_observations \
         (id,created_at,revision,kind,skill_id,exercise_id,active_ms,hint_ms,feedback_ms,revisions,replays,choice,detail,updated_at) \
         SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?2 \
         WHERE (?4='decision' OR EXISTS (SELECT 1 FROM practice_exposures p \
                   WHERE p.id=?1 AND p.kind='presentation' AND p.skill_id=?5 AND p.exercise_id=?6)) \
           AND (?4='decision' OR json_extract(?13,'$.status') NOT IN ('checked','completed') \
                OR EXISTS (SELECT 1 FROM practice_attempts a WHERE a.presentation_id=?1)) \
         ON CONFLICT(id) DO UPDATE SET revision=excluded.revision, active_ms=excluded.active_ms, \
         hint_ms=excluded.hint_ms, feedback_ms=excluded.feedback_ms, revisions=excluded.revisions, \
         replays=excluded.replays, detail=excluded.detail,updated_at=excluded.updated_at \
         WHERE excluded.revision > revision AND excluded.kind=kind \
           AND excluded.skill_id IS skill_id AND excluded.exercise_id IS exercise_id AND excluded.choice IS choice \
           AND excluded.active_ms>=active_ms AND excluded.feedback_ms>=feedback_ms \
           AND excluded.revisions>=revisions AND excluded.replays>=replays \
           AND json_extract(excluded.detail,'$.version','$.surface','$.eligible','$.decision_id') \
               IS json_extract(detail,'$.version','$.surface','$.eligible','$.decision_id') \
           AND coalesce(json_extract(excluded.detail,'$.interruptions'),0)>=coalesce(json_extract(detail,'$.interruptions'),0) \
           AND NOT EXISTS (SELECT 1 FROM json_each(learning_observations.detail) AS old \
             WHERE old.key IN ('cue_arm','cue_ms','first_input_ms','hint_ms','assistance_ms', \
                               'help_kind','repair_action','repair_ms','hide_ms','check_edits') \
               AND json_extract(excluded.detail,'$.' || old.key) IS NOT old.value) \
           AND (?4='decision' OR json_extract(excluded.detail,'$.status') NOT IN ('checked','completed') \
                OR EXISTS (SELECT 1 FROM practice_attempts a WHERE a.presentation_id=?1)) \
           AND CASE json_extract(detail,'$.status') \
             WHEN 'open' THEN json_extract(excluded.detail,'$.status') IN ('open','abandoned','checked','completed') \
             WHEN 'checked' THEN json_extract(excluded.detail,'$.status') IN ('checked','completed') \
             WHEN 'offered' THEN json_extract(excluded.detail,'$.status') IN ('selected','started','completed','abandoned') \
             WHEN 'selected' THEN json_extract(excluded.detail,'$.status') IN ('started','completed','abandoned') \
             WHEN 'started' THEN json_extract(excluded.detail,'$.status') IN ('completed','abandoned') \
             ELSE 0 END",
    )
    .bind(&[
        js_str(text("id").unwrap_or("")),
        js_str(now),
        js_i64(number("revision").unwrap_or(0)),
        js_str(text("kind").unwrap_or("")),
        js_opt_str(text("skill_id")),
        js_opt_str(text("exercise_id")),
        js_i64(number("active_ms").unwrap_or(0)),
        js_i64(number("hint_ms").unwrap_or(0)),
        js_i64(number("feedback_ms").unwrap_or(0)),
        js_i64(number("revisions").unwrap_or(0)),
        js_i64(number("replays").unwrap_or(0)),
        js_opt_str(text("choice")),
        js_str(&clean.to_string()),
    ])
}

pub async fn list_recall_evidence(
    db: &D1Database,
) -> Result<std::collections::HashMap<String, i64>> {
    #[derive(Deserialize)]
    struct Row {
        exercise_id: String,
        samples: i64,
        recalled: i64,
    }
    let rows: Vec<Row> = db
        .prepare("SELECT exercise_id,samples,recalled FROM practice_recall_evidence")
        .all()
        .await?
        .results()?;
    Ok(rows
        .into_iter()
        .filter_map(|r| {
            let boost = tutor_core::practice::path::evidence_boost(
                r.samples.max(0) as u32,
                r.recalled.max(0) as u32,
            );
            (boost > 0).then_some((r.exercise_id, boost))
        })
        .collect())
}

pub async fn list_practice_memory(
    db: &D1Database,
) -> Result<Vec<tutor_core::practice::engine::PracticeMemoryRecord>> {
    let rows: Vec<PracticeMemoryRow> = db
        .prepare("SELECT * FROM practice_memory")
        .all()
        .await?
        .results()?;
    rows.into_iter()
        .map(tutor_core::practice::engine::PracticeMemoryRecord::try_from)
        .collect()
}

pub async fn get_practice_memory(
    db: &D1Database,
    exercise_id: &str,
) -> Result<Option<tutor_core::practice::engine::PracticeMemoryRecord>> {
    let row: Option<PracticeMemoryRow> = db
        .prepare("SELECT * FROM practice_memory WHERE exercise_id = ?1")
        .bind(&[js_str(exercise_id)])?
        .first(None)
        .await?;
    row.map(tutor_core::practice::engine::PracticeMemoryRecord::try_from)
        .transpose()
}

pub fn prepare_practice_memory(
    db: &D1Database,
    m: &tutor_core::practice::engine::FsrsUpdatePlan,
    set_id: &str,
    snapshot: &str,
) -> Result<D1PreparedStatement> {
    db.prepare(
        "INSERT OR REPLACE INTO practice_memory \
         (exercise_id, skill_id, stability, difficulty, reps, lapses, state, last_review_at, next_review_at, last_set_id) \
         SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10 FROM practice_active_set WHERE id=1 AND state_json=?11",
    )
    .bind(&[
        js_str(&m.exercise_id),
        js_str(&m.skill_id),
        js_f64(m.stability),
        js_f64(m.difficulty),
        js_i64(m.reps as i64),
        js_i64(m.lapses as i64),
        js_str(m.state.as_str()),
        js_str(&m.last_review_at.to_rfc3339()),
        js_str(&m.next_review_at.to_rfc3339()),
        js_str(set_id),
        js_str(snapshot),
    ])
}

#[allow(clippy::too_many_arguments)]
pub fn prepare_practice_attempt(
    db: &D1Database,
    snapshot: &str,
    id: &str,
    set_id: &str,
    exercise_id: &str,
    skill_id: &str,
    response_text: &str,
    is_first_attempt: bool,
    used_hint: bool,
    is_correct: bool,
    is_fresh_production: bool,
    is_review: bool,
    error_category: Option<ErrorCategory>,
    computed_grade: Option<u8>,
    request_id: Option<&str>,
    task_type: Option<&str>,
    assisted: Option<bool>,
    assistance_detail_json: Option<&str>,
    verdict: Option<&str>,
    is_delayed_first: bool,
    initial_draft: Option<&str>,
    feature_tag: Option<&str>,
    expected_bucket: Option<&str>,
    predicted_retention: Option<f64>,
    now: DateTime<Utc>,
) -> Result<D1PreparedStatement> {
    db.prepare(
        "INSERT INTO practice_attempts \
         (id, set_id, exercise_id, skill_id, response_text, is_first_attempt, used_hint, is_correct, is_fresh_production, is_review, error_category, computed_grade, created_at, request_id, task_type, assisted, assistance_detail_json, verdict, is_delayed_first, initial_draft, feature_tag, expected_bucket, predicted_retention, presented_at, presentation_id) \
         SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23, \
                presented_at,presentation_id \
         FROM practice_active_set WHERE id=1 AND state_json=?24",
    )
    .bind(&[
        js_str(id),
        js_str(set_id),
        js_str(exercise_id),
        js_str(skill_id),
        js_str(response_text),
        js_bool(is_first_attempt),
        js_bool(used_hint),
        js_bool(is_correct),
        js_bool(is_fresh_production),
        js_bool(is_review),
        js_opt_str(error_category.map(|c| c.as_str())),
        js_opt_i64(computed_grade.map(|g| g as i64)),
        js_str(&now.to_rfc3339()),
        js_opt_str(request_id),
        js_opt_str(task_type),
        js_opt_i64(assisted.map(|b| if b { 1 } else { 0 })),
        js_opt_str(assistance_detail_json),
        js_opt_str(verdict),
        js_bool(is_delayed_first),
        js_opt_str(initial_draft),
        js_opt_str(feature_tag),
        js_opt_str(expected_bucket),
        predicted_retention.map_or(JsValue::NULL, js_f64),
        js_str(snapshot),
    ])
}

/// Extend exposure without changing the original grade or FSRS transition.
pub fn prepare_post_check_exposure(
    db: &D1Database,
    snapshot: &str,
    presentation_id: Option<&str>,
    set_id: &str,
    exercise_id: &str,
    now: DateTime<Utc>,
) -> Result<D1PreparedStatement> {
    db.prepare(
        "UPDATE practice_attempts SET last_exposure_at= \
         CASE WHEN julianday(?1)>julianday(coalesce(last_exposure_at,created_at)) \
              THEN ?1 ELSE coalesce(last_exposure_at,created_at) END \
         WHERE ((?2 IS NOT NULL AND presentation_id=?2) \
                OR (?2 IS NULL AND set_id=?3 AND exercise_id=?4)) \
           AND EXISTS (SELECT 1 FROM practice_active_set WHERE id=1 AND state_json=?5)",
    )
    .bind(&[
        js_str(&now.to_rfc3339()),
        js_opt_str(presentation_id),
        js_str(set_id),
        js_str(exercise_id),
        js_str(snapshot),
    ])
}

pub async fn post_check_exposure_exists(
    db: &D1Database,
    presentation_id: Option<&str>,
    set_id: &str,
    exercise_id: &str,
) -> Result<bool> {
    #[derive(Deserialize)]
    struct One {
        one: i64,
    }
    Ok(db
        .prepare(
            "SELECT 1 AS one FROM practice_attempts \
             WHERE ((?1 IS NOT NULL AND presentation_id=?1) \
                    OR (?1 IS NULL AND set_id=?2 AND exercise_id=?3)) LIMIT 1",
        )
        .bind(&[
            js_opt_str(presentation_id),
            js_str(set_id),
            js_str(exercise_id),
        ])?
        .first::<One>(None)
        .await?
        .map(|row| row.one == 1)
        .unwrap_or(false))
}

#[derive(Debug, Deserialize)]
struct ExerciseIdRow {
    exercise_id: String,
    latest: Option<i64>,
    attempted: i64,
}

pub async fn practice_exposure_history(
    db: &D1Database,
    skill_id: &str,
    now: DateTime<Utc>,
) -> Result<(Vec<String>, bool)> {
    let rows: Vec<ExerciseIdRow> = db
        .prepare(
            "SELECT exercise_id, max(seen) AS latest, max(attempted) AS attempted FROM ( \
               SELECT exercise_id, unixepoch(coalesce(last_exposure_at,created_at)) AS seen, 1 AS attempted \
                 FROM practice_attempts WHERE skill_id=?1 \
               UNION ALL SELECT exercise_id, NULL, 0 FROM previously_shown WHERE skill_id=?1 \
               UNION ALL SELECT exercise_id, unixepoch(occurred_at), 0 FROM practice_exposures \
                 WHERE skill_id=?1 \
               UNION ALL SELECT exercise_id, unixepoch(coalesce(updated_at,created_at)), 0 FROM learning_observations \
                 WHERE kind='exercise' AND skill_id=?1 AND exercise_id IS NOT NULL \
               UNION ALL SELECT exercise_id, NULL, 0 FROM learner_feedback \
                 WHERE skill_id=?1 AND exercise_id IS NOT NULL AND category IN ('grading','content','audio') \
             ) GROUP BY exercise_id",
        )
        .bind(&[js_str(skill_id)])?
        .all()
        .await?
        .results()?;
    let probe_due = rows.iter().any(|r| r.attempted == 1)
        && rows
            .iter()
            .filter_map(|r| r.latest)
            .max()
            .is_some_and(|ts| now.timestamp() - ts >= 86_400);
    Ok((rows.into_iter().map(|r| r.exercise_id).collect(), probe_due))
}

#[derive(Debug, Clone, Default, serde::Serialize, Deserialize)]
pub struct DelayedRetentionStats {
    pub observations: usize,
    pub recalled: usize,
    pub assessed_skills: usize,
    pub succeeded_unaided_skills: usize,
    pub uncertain_observations: usize,
    pub percentage: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct RetrievalDayRow {
    day: String,
}

/// Distinct calendar days (UTC) with at least one graded retrieval attempt.
pub async fn list_retrieval_days(db: &D1Database) -> Result<Vec<String>> {
    let rows: Vec<RetrievalDayRow> = db
        .prepare(
            "SELECT DISTINCT substr(created_at, 1, 10) AS day FROM ( \
                SELECT created_at FROM practice_attempts \
                UNION ALL SELECT created_at FROM podcast_attempts \
                UNION ALL SELECT created_at FROM content_recall_attempts \
                UNION ALL SELECT created_at FROM clip_comprehension_attempts \
             ) ORDER BY day DESC LIMIT 120",
        )
        .all()
        .await?
        .results()?;
    Ok(rows.into_iter().map(|row| row.day).collect())
}

pub async fn compute_delayed_retention_stats(db: &D1Database) -> Result<DelayedRetentionStats> {
    let mut stats = db
        .prepare("SELECT * FROM delayed_skill_evidence")
        .first::<DelayedRetentionStats>(None)
        .await?
        .unwrap_or_default();
    if stats.assessed_skills > 0 {
        stats.percentage = Some(
            (100.0 * stats.succeeded_unaided_skills as f64 / stats.assessed_skills as f64).round()
                as u32,
        );
    }
    Ok(stats)
}

#[derive(Debug, Deserialize)]
struct ErrCatRow {
    error_category: Option<String>,
}

pub async fn list_recent_error_categories_for_skill(
    db: &D1Database,
    skill_id: &str,
) -> Result<Vec<ErrorCategory>> {
    let rows: Vec<ErrCatRow> = db
        .prepare(
            "SELECT error_category FROM practice_attempts \
             WHERE skill_id = ?1 AND is_first_attempt = 1 AND is_correct = 0 AND error_category IS NOT NULL \
             ORDER BY created_at DESC LIMIT 20",
        )
        .bind(&[js_str(skill_id)])?
        .all()
        .await?
        .results()?;
    Ok(rows
        .into_iter()
        .filter_map(|r| {
            r.error_category
                .and_then(|s| s.parse::<ErrorCategory>().ok())
        })
        .collect())
}

#[allow(clippy::too_many_arguments)]
pub fn prepare_practice_error_log(
    db: &D1Database,
    snapshot: &str,
    id: &str,
    category: ErrorCategory,
    prompt: &str,
    user_answer: &str,
    correction: &str,
    now: DateTime<Utc>,
) -> Result<D1PreparedStatement> {
    db.prepare(
        "INSERT INTO error_log (id, session_id, category, prompt, user_answer, correction, created_at) \
         SELECT ?1, NULL, ?2, ?3, ?4, ?5, ?6 FROM practice_active_set WHERE id=1 AND state_json=?7",
    )
    .bind(&[
        js_str(id),
        js_str(category.as_str()),
        js_str(prompt),
        js_str(user_answer),
        js_str(correction),
        js_str(&now.to_rfc3339()),
        js_str(snapshot),
    ])
}

#[derive(Debug, Deserialize)]
pub struct PrivatePracticePackRow {
    pub episodes_json: String,
    pub skills_json: String,
}

pub async fn saved_sofad_exercises(
    db: &D1Database,
) -> Result<Vec<tutor_core::practice::PracticeExercise>> {
    #[derive(Deserialize)]
    struct Archived {
        exercise_json: String,
    }
    let rows: Vec<Archived> = db
        .prepare(
            "SELECT exercise_json FROM sofad_legacy_exercises WHERE exercise_id IN (\
                 SELECT exercise_id FROM practice_memory WHERE exercise_id GLOB 'sofad_cxn2_*' \
                 UNION SELECT json_extract(slot.value, '$.exercise_id') \
                 FROM practice_active_set, json_each(state_json, '$.slots') slot)",
        )
        .all()
        .await?
        .results()?;
    rows.into_iter()
        .map(|r| {
            serde_json::from_str(&r.exercise_json).map_err(|e| Error::RustError(e.to_string()))
        })
        .collect()
}

pub async fn upsert_private_practice_pack(
    db: &D1Database,
    pack_id: &str,
    title: &str,
    episodes_json: &str,
    skills_json: &str,
    now: DateTime<Utc>,
) -> Result<()> {
    db.prepare(
        "INSERT INTO private_practice_packs (pack_id, title, episodes_json, skills_json, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5) \
         ON CONFLICT(pack_id) DO UPDATE SET \
         title = excluded.title, \
         episodes_json = excluded.episodes_json, \
         skills_json = excluded.skills_json, \
         updated_at = excluded.updated_at",
    )
    .bind(&[
        js_str(pack_id),
        js_str(title),
        js_str(episodes_json),
        js_str(skills_json),
        js_str(&now.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn list_private_practice_packs(db: &D1Database) -> Result<Vec<PrivatePracticePackRow>> {
    match db
        .prepare(
            "SELECT episodes_json, skills_json \
             FROM private_practice_packs ORDER BY pack_id ASC",
        )
        .all()
        .await
    {
        Ok(res) => res.results(),
        Err(_) => Ok(Vec::new()),
    }
}

// --- Private Textbook/Magazine Lesson Readings, Glossary Cache & Immersion Clips ---

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct PrivateLessonReadingRow {
    pub id: String,
    pub cefr_band: String,
    pub qc_level: String,
    pub course_id: String,
    pub episode: i64,
    pub section_kind: String,
    pub order_in_episode: i64,
    pub title: String,
    pub body_fr: String,
    #[serde(default)]
    pub audio_clip_id: Option<String>,
    pub source_ref: String,
    #[serde(default)]
    pub updated_at: String,
}

pub async fn upsert_private_lesson_readings(
    db: &D1Database,
    readings: &[PrivateLessonReadingRow],
    now: DateTime<Utc>,
) -> Result<usize> {
    let ts = now.to_rfc3339();
    for r in readings {
        let updated = if r.updated_at.trim().is_empty() {
            ts.as_str()
        } else {
            r.updated_at.as_str()
        };
        db.prepare(
            "INSERT INTO private_lesson_readings \
             (id, cefr_band, qc_level, course_id, episode, section_kind, order_in_episode, \
              title, body_fr, audio_clip_id, source_ref, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
             ON CONFLICT(id) DO UPDATE SET \
             cefr_band = excluded.cefr_band, qc_level = excluded.qc_level, \
             course_id = excluded.course_id, episode = excluded.episode, \
             section_kind = excluded.section_kind, order_in_episode = excluded.order_in_episode, \
             title = excluded.title, body_fr = excluded.body_fr, \
             audio_clip_id = excluded.audio_clip_id, source_ref = excluded.source_ref, \
             updated_at = excluded.updated_at",
        )
        .bind(&[
            js_str(&r.id),
            js_str(&r.cefr_band),
            js_str(&r.qc_level),
            js_str(&r.course_id),
            js_i64(r.episode),
            js_str(&r.section_kind),
            js_i64(r.order_in_episode),
            js_str(&r.title),
            js_str(&r.body_fr),
            js_opt_str(r.audio_clip_id.as_deref()),
            js_str(&r.source_ref),
            js_str(updated),
        ])?
        .run()
        .await?;
    }
    Ok(readings.len())
}

pub async fn list_private_lesson_readings(
    db: &D1Database,
    course_id: Option<&str>,
    episode: Option<i64>,
    section_kind: Option<&str>,
) -> Result<Vec<PrivateLessonReadingRow>> {
    let mut sql = String::from(
        "SELECT id, cefr_band, qc_level, course_id, episode, section_kind, order_in_episode, \
         title, body_fr, audio_clip_id, source_ref, updated_at \
         FROM private_lesson_readings WHERE 1=1",
    );
    let mut binds: Vec<JsValue> = Vec::new();
    let mut idx = 1;
    if let Some(cid) = course_id {
        sql.push_str(&format!(" AND course_id = ?{idx}"));
        binds.push(js_str(cid));
        idx += 1;
    }
    if let Some(ep) = episode {
        sql.push_str(&format!(" AND episode = ?{idx}"));
        binds.push(js_i64(ep));
        idx += 1;
    }
    if let Some(kind) = section_kind {
        sql.push_str(&format!(" AND section_kind = ?{idx}"));
        binds.push(js_str(kind));
    }
    sql.push_str(" ORDER BY course_id ASC, episode ASC, order_in_episode ASC, id ASC");
    let stmt = match db.prepare(&sql).bind(&binds) {
        Ok(s) => s,
        Err(_) => return Ok(Vec::new()),
    };
    match stmt.all().await {
        Ok(res) => res.results(),
        Err(_) => Ok(Vec::new()),
    }
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct GlossaryEntryRow {
    pub lemma_key: String,
    pub word_display: String,
    #[serde(default)]
    pub pos: Option<String>,
    pub definition_fr: String,
    #[serde(default)]
    pub example_fr: Option<String>,
    #[serde(default)]
    pub quebec_note: Option<String>,
    pub source: String,
    pub updated_at: String,
}

pub async fn get_glossary_entry(
    db: &D1Database,
    lemma_key: &str,
) -> Result<Option<GlossaryEntryRow>> {
    match db
        .prepare(
            "SELECT lemma_key, word_display, pos, definition_fr, example_fr, quebec_note, source, updated_at \
             FROM french_glossary_cache WHERE lemma_key = ?1",
        )
        .bind(&[js_str(lemma_key)])?
        .first::<GlossaryEntryRow>(None)
        .await
    {
        Ok(v) => Ok(v),
        Err(_) => Ok(None),
    }
}

pub async fn upsert_glossary_entry(db: &D1Database, entry: &GlossaryEntryRow) -> Result<()> {
    let _ = db
        .prepare(
            "INSERT INTO french_glossary_cache \
             (lemma_key, word_display, pos, definition_fr, example_fr, quebec_note, source, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
             ON CONFLICT(lemma_key) DO UPDATE SET \
             word_display = excluded.word_display, pos = excluded.pos, \
             definition_fr = excluded.definition_fr, example_fr = excluded.example_fr, \
             quebec_note = excluded.quebec_note, source = excluded.source, \
             updated_at = excluded.updated_at",
        )
        .bind(&[
            js_str(&entry.lemma_key),
            js_str(&entry.word_display),
            js_opt_str(entry.pos.as_deref()),
            js_str(&entry.definition_fr),
            js_opt_str(entry.example_fr.as_deref()),
            js_opt_str(entry.quebec_note.as_deref()),
            js_str(&entry.source),
            js_str(&entry.updated_at),
        ])?
        .run()
        .await;
    Ok(())
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct ImmersionClipRow {
    #[serde(default)]
    pub band: Option<String>,
    #[serde(default)]
    pub target_start_ms: Option<u64>,
    #[serde(default)]
    pub target_end_ms: Option<u64>,
    #[serde(default)]
    pub next_review_at: Option<String>,
    pub id: String,
    pub source_id: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub transcript: String,
    pub word_timestamps_json: String,
    pub wpm: f64,
    pub play_count: i64,
    pub created_at: String,
    pub source_title: String,
    pub source_dialect: String,
    #[serde(default)]
    pub source_url: Option<String>,
    pub feed_name: String,
}

/// Load one exact clip for a server-owned podcast presentation.
pub async fn get_drill_clip_by_id(
    db: &D1Database,
    clip_id: &str,
) -> Result<Option<ImmersionClipRow>> {
    db.prepare(
        "SELECT c.id,c.source_id,c.start_ms,c.end_ms,c.transcript,c.word_timestamps_json, \
         c.wpm,c.play_count,c.created_at,s.title AS source_title,s.dialect AS source_dialect, \
         s.source_url AS source_url,COALESCE(f.name,s.title) AS feed_name, \
         NULL AS band,NULL AS target_start_ms,NULL AS target_end_ms,NULL AS next_review_at \
         FROM published_media_clips c \
         JOIN media_sources s ON s.id=c.source_id \
         LEFT JOIN podcast_feeds f ON f.id=s.feed_id \
         WHERE c.id=?1",
    )
    .bind(&[js_str(clip_id)])?
    .first::<ImmersionClipRow>(None)
    .await
}

pub async fn list_immersion_clips(
    db: &D1Database,
    kind: &str,
    limit: usize,
) -> Result<Vec<ImmersionClipRow>> {
    let where_clause = match kind {
        "sofad" => "WHERE c.id GLOB 'sofad_cxn2_*'",
        "podcast" | "drill" => "WHERE NOT (c.id GLOB 'sofad_cxn2_*')",
        _ => "",
    };
    let (review_join, priority) = if kind == "drill" {
        ("LEFT JOIN podcast_attempts a ON a.id = (SELECT id FROM podcast_attempts WHERE clip_id=c.id ORDER BY created_at DESC LIMIT 1)",
         "CASE WHEN julianday(a.next_review_at)<=julianday('now') THEN 0 WHEN a.id IS NULL THEN 1 ELSE 2 END, a.next_review_at,")
    } else {
        ("", "")
    };
    let sql = format!(
        "SELECT c.id, c.source_id, c.start_ms, c.end_ms, c.transcript, c.word_timestamps_json, \
         c.wpm, c.play_count, c.created_at, \
         s.title AS source_title, s.dialect AS source_dialect, s.source_url AS source_url, \
         COALESCE(f.name, s.title) AS feed_name \
         FROM published_media_clips c \
         JOIN media_sources s ON s.id = c.source_id \
         LEFT JOIN podcast_feeds f ON f.id = s.feed_id \
         {review_join} {where_clause} \
         ORDER BY {priority} c.play_count ASC, c.created_at DESC, c.start_ms ASC \
         LIMIT ?1"
    );
    let rows: Vec<ImmersionClipRow> = db
        .prepare(&sql)
        .bind(&[js_i64(limit.clamp(1, 250) as i64)])?
        .all()
        .await?
        .results()?;
    Ok(rows)
}

pub async fn increment_clip_play_count(
    db: &D1Database,
    clip_id: &str,
    now: DateTime<Utc>,
) -> Result<()> {
    let _ = db
        .prepare(
            "UPDATE media_clips SET play_count = play_count + 1, last_played_at = ?1 WHERE id = ?2",
        )
        .bind(&[js_str(&now.to_rfc3339()), js_str(clip_id)])?
        .run()
        .await;
    Ok(())
}

// --- Unified learning path: content progress, recall, annotations ---

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct ContentProgressRow {
    pub content_type: String,
    pub content_id: String,
    #[serde(default)]
    pub skill_id: Option<String>,
    #[serde(default)]
    pub episode: Option<i64>,
    pub status: String,
    #[serde(default)]
    pub source_ref: Option<String>,
    #[serde(default)]
    pub metadata_json: String,
    #[serde(default)]
    pub completed_at: Option<String>,
    pub updated_at: String,
}

pub async fn list_content_progress(db: &D1Database) -> Result<Vec<ContentProgressRow>> {
    match db
        .prepare(
            "SELECT * FROM content_progress ORDER BY updated_at DESC, content_id ASC LIMIT 400",
        )
        .all()
        .await
    {
        Ok(res) => Ok(res.results()?),
        Err(_) => Ok(Vec::new()),
    }
}

pub async fn upsert_content_progress(db: &D1Database, row: &ContentProgressRow) -> Result<()> {
    db.prepare(
        "INSERT INTO content_progress \
         (content_type, content_id, skill_id, episode, status, source_ref, metadata_json, completed_at, updated_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9) \
         ON CONFLICT(content_type, content_id) DO UPDATE SET \
         skill_id = excluded.skill_id, episode = excluded.episode, status = excluded.status, \
         source_ref = excluded.source_ref, metadata_json = excluded.metadata_json, \
         completed_at = excluded.completed_at, updated_at = excluded.updated_at",
    )
    .bind(&[
        js_str(&row.content_type),
        js_str(&row.content_id),
        js_opt_str(row.skill_id.as_deref()),
        js_opt_i64(row.episode),
        js_str(&row.status),
        js_opt_str(row.source_ref.as_deref()),
        js_str(&row.metadata_json),
        js_opt_str(row.completed_at.as_deref()),
        js_str(&row.updated_at),
    ])?
    .run()
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct ReadingHeaderRow {
    pub id: String,
    pub cefr_band: String,
    pub qc_level: String,
    pub course_id: String,
    pub episode: i64,
    pub section_kind: String,
    pub order_in_episode: i64,
    pub title: String,
    #[serde(default)]
    pub audio_clip_id: Option<String>,
    pub source_ref: String,
}

pub async fn list_reading_headers(db: &D1Database) -> Result<Vec<ReadingHeaderRow>> {
    match db
        .prepare(
            "SELECT id, cefr_band, qc_level, course_id, episode, section_kind, order_in_episode, \
             title, audio_clip_id, source_ref FROM private_lesson_readings \
             ORDER BY course_id ASC, episode ASC, order_in_episode ASC, id ASC",
        )
        .all()
        .await
    {
        Ok(res) => Ok(res.results()?),
        Err(_) => Ok(Vec::new()),
    }
}

pub async fn get_private_lesson_reading(
    db: &D1Database,
    reading_id: &str,
) -> Result<Option<PrivateLessonReadingRow>> {
    match db
        .prepare("SELECT * FROM private_lesson_readings WHERE id = ?1")
        .bind(&[js_str(reading_id)])?
        .first::<PrivateLessonReadingRow>(None)
        .await
    {
        Ok(row) => Ok(row),
        Err(_) => Ok(None),
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct PassageEncounterRow {
    pub kind: String,
    pub source_type: String,
    pub source_id: String,
    pub exercise_id: Option<String>,
    pub skill_id: String,
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_passage_encounter(
    db: &D1Database,
    id: &str,
    kind: &str,
    source_type: &str,
    source_id: &str,
    exercise_id: Option<&str>,
    skill_id: &str,
    occurred_at: DateTime<Utc>,
) -> Result<()> {
    db.prepare(
        "INSERT INTO passage_encounters \
         (id,kind,source_type,source_id,exercise_id,skill_id,occurred_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7)",
    )
    .bind(&[
        js_str(id),
        js_str(kind),
        js_str(source_type),
        js_str(source_id),
        js_opt_str(exercise_id),
        js_str(skill_id),
        js_str(&occurred_at.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn get_passage_encounter(
    db: &D1Database,
    encounter_id: &str,
) -> Result<Option<PassageEncounterRow>> {
    db.prepare(
        "SELECT kind,source_type,source_id,exercise_id,skill_id \
         FROM passage_encounters WHERE id=?1",
    )
    .bind(&[js_str(encounter_id)])?
    .first::<PassageEncounterRow>(None)
    .await
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct ContentRecallItemRow {
    pub exercise_id: String,
    pub skill_id: String,
    pub source_type: String,
    pub source_id: String,
    pub title: String,
    pub source_ref: String,
    pub body_text: String,
    pub before_text: String,
    pub after_text: String,
    pub target_word: String,
    pub hint: String,
    pub target_len: i64,
    #[serde(default)]
    pub expected_bucket: String,
    #[serde(default)]
    pub audio_url: Option<String>,
    #[serde(default)]
    pub clip_id: Option<String>,
    pub created_at: String,
    #[serde(default)]
    pub next_review_at: Option<String>,
    #[serde(default)]
    pub last_review_at: Option<String>,
    #[serde(default)]
    pub memory_state: Option<String>,
}

pub async fn upsert_content_recall_item(
    db: &D1Database,
    item: &ContentRecallItemRow,
) -> Result<bool> {
    let res = db
        .prepare(
            "INSERT INTO content_recall_items \
             (exercise_id, skill_id, source_type, source_id, title, source_ref, body_text, \
              before_text, after_text, target_word, hint, target_len, expected_bucket, audio_url, clip_id, created_at) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16) \
             ON CONFLICT(exercise_id) DO NOTHING",
        )
        .bind(&[
            js_str(&item.exercise_id),
            js_str(&item.skill_id),
            js_str(&item.source_type),
            js_str(&item.source_id),
            js_str(&item.title),
            js_str(&item.source_ref),
            js_str(&item.body_text),
            js_str(&item.before_text),
            js_str(&item.after_text),
            js_str(&item.target_word),
            js_str(&item.hint),
            js_i64(item.target_len),
            js_str(&item.expected_bucket),
            js_opt_str(item.audio_url.as_deref()),
            js_opt_str(item.clip_id.as_deref()),
            js_str(&item.created_at),
        ])?
        .run()
        .await?;
    Ok(res.meta()?.and_then(|m| m.changes).unwrap_or(0) == 1)
}

pub async fn get_content_recall_item(
    db: &D1Database,
    exercise_id: &str,
) -> Result<Option<ContentRecallItemRow>> {
    match db
        .prepare(
            "SELECT c.*, m.next_review_at AS next_review_at, m.last_review_at AS last_review_at, \
             m.state AS memory_state FROM content_recall_items c \
             LEFT JOIN practice_memory m ON m.exercise_id = c.exercise_id \
             WHERE c.exercise_id = ?1",
        )
        .bind(&[js_str(exercise_id)])?
        .first::<ContentRecallItemRow>(None)
        .await
    {
        Ok(row) => Ok(row),
        Err(_) => Ok(None),
    }
}

pub async fn get_content_recall_item_for_source(
    db: &D1Database,
    source_type: &str,
    source_id: &str,
) -> Result<Option<ContentRecallItemRow>> {
    db.prepare(
        "SELECT c.*,m.next_review_at AS next_review_at,m.last_review_at AS last_review_at, \
         m.state AS memory_state FROM content_recall_items c \
         LEFT JOIN practice_memory m ON m.exercise_id=c.exercise_id \
         WHERE c.source_type=?1 AND c.source_id=?2 LIMIT 1",
    )
    .bind(&[js_str(source_type), js_str(source_id)])?
    .first::<ContentRecallItemRow>(None)
    .await
}

pub async fn list_content_recall_items(db: &D1Database) -> Result<Vec<ContentRecallItemRow>> {
    match db
        .prepare(
            "SELECT c.*, m.next_review_at AS next_review_at, m.last_review_at AS last_review_at, \
             m.state AS memory_state FROM content_recall_items c \
             LEFT JOIN practice_memory m ON m.exercise_id = c.exercise_id \
             ORDER BY c.created_at DESC LIMIT 200",
        )
        .all()
        .await
    {
        Ok(res) => Ok(res.results()?),
        Err(_) => Ok(Vec::new()),
    }
}

pub async fn list_due_content_recall_items(
    db: &D1Database,
    now: DateTime<Utc>,
) -> Result<Vec<ContentRecallItemRow>> {
    match db
        .prepare(
            "SELECT c.*, m.next_review_at AS next_review_at, m.last_review_at AS last_review_at, \
             m.state AS memory_state FROM content_recall_items c \
             JOIN practice_memory m ON m.exercise_id = c.exercise_id \
             WHERE m.next_review_at IS NOT NULL AND m.next_review_at <= ?1 \
             ORDER BY m.next_review_at ASC, c.exercise_id ASC LIMIT 30",
        )
        .bind(&[js_str(&now.to_rfc3339())])?
        .all()
        .await
    {
        Ok(res) => Ok(res.results()?),
        Err(_) => Ok(Vec::new()),
    }
}

pub async fn upsert_practice_memory_transition(
    db: &D1Database,
    exercise_id: &str,
    skill_id: &str,
    transition: &ReviewTransition,
) -> Result<()> {
    db.prepare(
        "INSERT INTO practice_memory \
         (exercise_id, skill_id, stability, difficulty, reps, lapses, state, last_review_at, next_review_at, last_set_id) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,'content_recall') \
         ON CONFLICT(exercise_id) DO UPDATE SET \
         skill_id = excluded.skill_id, stability = excluded.stability, difficulty = excluded.difficulty, \
         reps = excluded.reps, lapses = excluded.lapses, state = excluded.state, \
         last_review_at = excluded.last_review_at, next_review_at = excluded.next_review_at, \
         last_set_id = excluded.last_set_id",
    )
    .bind(&[
        js_str(exercise_id),
        js_str(skill_id),
        js_f64(transition.stability),
        js_f64(transition.difficulty),
        js_i64(transition.reps as i64),
        js_i64(transition.lapses as i64),
        js_str(transition.state.as_str()),
        js_str(&transition.last_review_at.to_rfc3339()),
        js_str(&transition.next_review_at.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_content_recall_attempt(
    db: &D1Database,
    id: &str,
    exercise_id: &str,
    skill_id: &str,
    response_text: &str,
    used_hint: bool,
    is_correct: bool,
    verdict: &str,
    computed_grade: u8,
    is_delayed_first: bool,
    now: DateTime<Utc>,
    encounter_id: Option<&str>,
) -> Result<()> {
    db.prepare(
        "INSERT INTO content_recall_attempts \
         (id,exercise_id,skill_id,response_text,is_first_attempt,used_hint,assisted, \
          is_correct,verdict,computed_grade,is_delayed_first,created_at,encounter_id,source_exposed_at) \
         VALUES (?1,?2,?3,?4, \
           CASE WHEN ?11 IS NULL THEN 1 \
                WHEN EXISTS (SELECT 1 FROM content_recall_attempts WHERE encounter_id=?11) THEN 0 \
                ELSE 1 END, \
           ?5,?5,?6,?7,?8,?9,?10,?11,NULL)",
    )
    .bind(&[
        js_str(id),
        js_str(exercise_id),
        js_str(skill_id),
        js_str(response_text),
        js_bool(used_hint),
        js_bool(is_correct),
        js_str(verdict),
        js_i64(computed_grade as i64),
        js_bool(is_delayed_first),
        js_str(&now.to_rfc3339()),
        js_opt_str(encounter_id),
    ])?
    .run()
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct ContentAnnotationRow {
    pub content_type: String,
    pub content_id: String,
    pub topic_tags_json: String,
    pub skill_ids_json: String,
    pub objective_ids_json: String,
    pub lexeme_tags_json: String,
    pub updated_at: String,
}

pub async fn list_content_annotations(
    db: &D1Database,
    content_type: &str,
) -> Result<Vec<ContentAnnotationRow>> {
    match db
        .prepare("SELECT * FROM content_annotations WHERE content_type = ?1")
        .bind(&[js_str(content_type)])?
        .all()
        .await
    {
        Ok(res) => Ok(res.results()?),
        Err(_) => Ok(Vec::new()),
    }
}

pub async fn get_content_annotation(
    db: &D1Database,
    content_type: &str,
    content_id: &str,
) -> Result<Option<ContentAnnotationRow>> {
    db.prepare("SELECT * FROM content_annotations WHERE content_type=?1 AND content_id=?2")
        .bind(&[js_str(content_type), js_str(content_id)])?
        .first::<ContentAnnotationRow>(None)
        .await
}

pub async fn upsert_content_annotation(db: &D1Database, row: &ContentAnnotationRow) -> Result<()> {
    db.prepare(
        "INSERT INTO content_annotations \
         (content_type, content_id, topic_tags_json, skill_ids_json, objective_ids_json, lexeme_tags_json, updated_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7) \
         ON CONFLICT(content_type, content_id) DO UPDATE SET \
         topic_tags_json = excluded.topic_tags_json, skill_ids_json = excluded.skill_ids_json, \
         objective_ids_json = excluded.objective_ids_json, lexeme_tags_json = excluded.lexeme_tags_json, \
         updated_at = excluded.updated_at",
    )
    .bind(&[
        js_str(&row.content_type),
        js_str(&row.content_id),
        js_str(&row.topic_tags_json),
        js_str(&row.skill_ids_json),
        js_str(&row.objective_ids_json),
        js_str(&row.lexeme_tags_json),
        js_str(&row.updated_at),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn list_podcast_path_candidates(db: &D1Database) -> Result<Vec<ImmersionClipRow>> {
    match db
        .prepare(
            "SELECT c.id, c.source_id, p.band AS band, p.target_start_ms AS target_start_ms, \
             p.target_end_ms AS target_end_ms, c.start_ms, c.end_ms, c.transcript, c.word_timestamps_json, \
             c.wpm, c.play_count, c.created_at, s.title AS source_title, s.dialect AS source_dialect, \
             s.source_url AS source_url, COALESCE(f.name, s.title) AS feed_name, a.next_review_at \
             FROM podcast_path_clips p \
             JOIN published_media_clips c ON c.id = p.clip_id \
             JOIN media_sources s ON s.id = c.source_id \
             LEFT JOIN podcast_feeds f ON f.id = s.feed_id \
             LEFT JOIN podcast_attempts a ON a.id = (SELECT id FROM podcast_attempts \
                 WHERE clip_id = p.clip_id ORDER BY created_at DESC, id DESC LIMIT 1) \
             WHERE s.dialect = 'fr-QC' AND c.byte_size > 0 AND c.end_ms - c.start_ms >= p.target_end_ms \
             ORDER BY p.clip_id ASC LIMIT 60",
        )
        .all()
        .await
    {
        Ok(res) => Ok(res.results()?),
        Err(_) => Ok(Vec::new()),
    }
}

pub async fn list_recent_podcast_feeds(db: &D1Database, limit: usize) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct FeedRow {
        feed: String,
    }
    let rows: Vec<FeedRow> = match db
        .prepare(
            "SELECT COALESCE(f.name, s.title) AS feed FROM podcast_attempts a \
             JOIN published_media_clips c ON c.id = a.clip_id \
             JOIN media_sources s ON s.id = c.source_id \
             LEFT JOIN podcast_feeds f ON f.id = s.feed_id \
             ORDER BY a.created_at DESC, a.id DESC LIMIT ?1",
        )
        .bind(&[js_i64(limit.clamp(1, 20) as i64)])?
        .all()
        .await
    {
        Ok(res) => res.results()?,
        Err(_) => Vec::new(),
    };
    Ok(rows.into_iter().map(|r| r.feed).collect())
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct ChatFocusDueRow {
    pub exercise_id: String,
    pub skill_id: String,
    pub asked_at: String,
    pub due_at: String,
    pub requests: i64,
    pub checks: i64,
}

pub async fn list_due_chat_focus(
    db: &D1Database,
    now: DateTime<Utc>,
) -> Result<Vec<ChatFocusDueRow>> {
    match db
        .prepare(
            "SELECT exercise_id, skill_id, asked_at, due_at, requests, checks FROM chat_focus \
             WHERE recalled_at IS NULL AND due_at <= ?1 ORDER BY due_at ASC LIMIT 30",
        )
        .bind(&[js_str(&now.to_rfc3339())])?
        .all()
        .await
    {
        Ok(res) => Ok(res.results()?),
        Err(_) => Ok(Vec::new()),
    }
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct ClipComprehensionRow {
    pub clip_id: String,
    pub clip_title: String,
    pub source_ref: String,
    pub questions_json: String,
    pub origin: String,
    pub model: String,
    pub created_at: String,
    pub updated_at: String,
}

pub async fn get_clip_comprehension(
    db: &D1Database,
    clip_id: &str,
) -> Result<Option<ClipComprehensionRow>> {
    match db
        .prepare("SELECT * FROM clip_comprehension WHERE clip_id = ?1")
        .bind(&[js_str(clip_id)])?
        .first::<ClipComprehensionRow>(None)
        .await
    {
        Ok(row) => Ok(row),
        Err(_) => Ok(None),
    }
}

pub async fn list_clip_comprehensions(db: &D1Database) -> Result<Vec<ClipComprehensionRow>> {
    match db
        .prepare("SELECT * FROM clip_comprehension ORDER BY updated_at DESC LIMIT 300")
        .all()
        .await
    {
        Ok(res) => Ok(res.results()?),
        Err(_) => Ok(Vec::new()),
    }
}

pub async fn upsert_clip_comprehension(db: &D1Database, row: &ClipComprehensionRow) -> Result<()> {
    db.prepare(
        "INSERT INTO clip_comprehension \
         (clip_id, clip_title, source_ref, questions_json, origin, model, created_at, updated_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8) \
         ON CONFLICT(clip_id) DO UPDATE SET \
         clip_title = excluded.clip_title, source_ref = excluded.source_ref, \
         questions_json = excluded.questions_json, origin = excluded.origin, \
         model = excluded.model, updated_at = excluded.updated_at",
    )
    .bind(&[
        js_str(&row.clip_id),
        js_str(&row.clip_title),
        js_str(&row.source_ref),
        js_str(&row.questions_json),
        js_str(&row.origin),
        js_str(&row.model),
        js_str(&row.created_at),
        js_str(&row.updated_at),
    ])?
    .run()
    .await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_clip_comprehension_attempt(
    db: &D1Database,
    id: &str,
    clip_id: &str,
    question_id: &str,
    response_text: &str,
    revealed_key_ideas: bool,
    grade: u8,
    verdict: &str,
    is_delayed_first: bool,
    now: DateTime<Utc>,
) -> Result<()> {
    db.prepare(
        "INSERT INTO clip_comprehension_attempts \
         (id, clip_id, question_id, response_text, revealed_key_ideas, grade, verdict, \
          is_delayed_first, created_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
    )
    .bind(&[
        js_str(id),
        js_str(clip_id),
        js_str(question_id),
        js_str(response_text),
        js_bool(revealed_key_ideas),
        js_i64(grade as i64),
        js_str(verdict),
        js_bool(is_delayed_first),
        js_str(&now.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}
