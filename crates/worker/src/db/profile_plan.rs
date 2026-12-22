use super::*;

// --- Row structs for D1 deserialization ---

#[derive(Deserialize)]
pub(super) struct ItemRow {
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
pub(super) struct ProgressRow {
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
pub(super) struct ProfileRow {
    target_dialect: String,
    cefr_estimate: String,
    topics_json: String,
    daily_minutes: u32,
    fsrs_weights_json: Option<String>,
    desired_retention: f64,
    active_qc_level: Option<String>,
    track_mode: Option<String>,
    daily_chunk_budget: Option<u32>,
    #[serde(default)]
    strict_publisher_only: Option<i64>,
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
            strict_publisher_only: r.strict_publisher_only.unwrap_or(0) != 0,
            updated_at: parse_rfc3339(&r.updated_at)?,
        })
    }
}

#[derive(Deserialize)]
pub(super) struct FeedRow {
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
pub(super) struct SourceRow {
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
pub(super) struct ClipRow {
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
pub(super) struct TurnLogRow {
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
pub(super) struct ErrorLogRow {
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
pub(super) struct DailyPlanRow {
    plan_date: String,
    plan_json: String,
    generated_at: String,
}

#[derive(Deserialize)]
pub(super) struct SessionRow {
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
        strict_publisher_only: false,
        updated_at: now,
    }
}

pub async fn get_profile(db: &D1Database) -> Result<Option<LearnerProfile>> {
    let row: Option<ProfileRow> = db
        .prepare(
            "SELECT target_dialect, cefr_estimate, topics_json, daily_minutes, \
             fsrs_weights_json, desired_retention, active_qc_level, track_mode, \
             daily_chunk_budget, strict_publisher_only, updated_at \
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
         (id, target_dialect, cefr_estimate, topics_json, daily_minutes, fsrs_weights_json, desired_retention, active_qc_level, track_mode, daily_chunk_budget, strict_publisher_only, updated_at) \
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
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
         strict_publisher_only = excluded.strict_publisher_only, \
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
        js_i64(i64::from(profile.strict_publisher_only)),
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
