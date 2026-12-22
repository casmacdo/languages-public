use super::*;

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

pub async fn touch_glossary_entry(db: &D1Database, lemma_key: &str, now: &str) -> Result<()> {
    let _ = db
        .prepare("UPDATE french_glossary_cache SET updated_at = ?2 WHERE lemma_key = ?1")
        .bind(&[js_str(lemma_key), js_str(now)])?
        .run()
        .await;
    Ok(())
}

/// Recently looked-up glossary lemmas serve as direct lexical-gap evidence
/// for cloze target selection and listening ranking in the main feed.
pub async fn list_recent_glossary_lemmas(
    db: &D1Database,
    now: DateTime<Utc>,
    days: i64,
    limit: usize,
) -> Vec<String> {
    #[derive(Deserialize)]
    struct Row {
        lemma_key: String,
    }
    let cutoff = (now - Duration::days(days.max(1))).to_rfc3339();
    let Ok(stmt) = db
        .prepare(
            "SELECT lemma_key FROM french_glossary_cache \
             WHERE updated_at >= ?1 ORDER BY updated_at DESC LIMIT ?2",
        )
        .bind(&[js_str(&cutoff), js_i64(limit as i64)])
    else {
        return Vec::new();
    };
    let Ok(res) = stmt.all().await else {
        return Vec::new();
    };
    res.results::<Row>()
        .unwrap_or_default()
        .into_iter()
        .map(|r| r.lemma_key)
        .collect()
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
    prepare_content_progress(db, row)?.run().await?;
    Ok(())
}

pub fn prepare_content_progress(
    db: &D1Database,
    row: &ContentProgressRow,
) -> Result<D1PreparedStatement> {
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
    ])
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

pub async fn list_private_lesson_readings_by_ids(
    db: &D1Database,
    ids: &[String],
) -> Result<std::collections::HashMap<String, PrivateLessonReadingRow>> {
    let mut map = std::collections::HashMap::new();
    if ids.is_empty() {
        return Ok(map);
    }
    let placeholders: Vec<String> = (1..=ids.len()).map(|i| format!("?{i}")).collect();
    let sql = format!(
        "SELECT * FROM private_lesson_readings WHERE id IN ({})",
        placeholders.join(",")
    );
    let binds: Vec<JsValue> = ids.iter().map(|id| js_str(id)).collect();
    if let Ok(res) = db.prepare(&sql).bind(&binds)?.all().await {
        for row in res.results::<PrivateLessonReadingRow>().unwrap_or_default() {
            map.insert(row.id.clone(), row);
        }
    }
    Ok(map)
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

#[derive(Deserialize)]
pub struct ClipComprehensionSource {
    pub clip_id: String,
    pub transcript: String,
    pub audio_identity: String,
    pub clip_title: String,
}

// Serialize the audio metadata in SQL so write guards can compare the same snapshot.
const COMPREHENSION_SOURCE_SQL: &str = "SELECT m.id AS clip_id, m.transcript, \
    json_array(m.id, m.source_id, m.r2_audio_key, m.start_ms, m.end_ms, m.byte_size, s.source_url) AS audio_identity, \
    COALESCE(s.title, 'Québec podcast') AS clip_title \
    FROM published_media_clips m LEFT JOIN media_sources s ON s.id = m.source_id";

pub async fn get_clip_comprehension_source(
    db: &D1Database,
    clip_id: &str,
) -> Result<Option<ClipComprehensionSource>> {
    db.prepare(format!("{COMPREHENSION_SOURCE_SQL} WHERE m.id = ?1"))
        .bind(&[js_str(clip_id)])?
        .first(None)
        .await
}

pub async fn get_clip_comprehension(
    db: &D1Database,
    clip_id: &str,
) -> Result<Option<ClipComprehensionRow>> {
    db.prepare("SELECT * FROM clip_comprehension WHERE clip_id = ?1")
        .bind(&[js_str(clip_id)])?
        .first(None)
        .await
}

#[derive(Deserialize)]
pub struct DueClipComprehension {
    #[serde(flatten)]
    pub source: ClipComprehensionSource,
    pub source_ref: String,
    pub questions_json: String,
}

pub async fn list_due_clip_comprehensions(
    db: &D1Database,
    now: DateTime<Utc>,
) -> Result<Vec<DueClipComprehension>> {
    db.prepare(format!(
        "SELECT src.*, c.source_ref, c.questions_json FROM clip_comprehension c \
         JOIN ({COMPREHENSION_SOURCE_SQL}) src ON src.clip_id = c.clip_id \
         WHERE EXISTS (SELECT 1 FROM practice_memory p \
           WHERE p.exercise_id IN ('comp_' || c.clip_id || '_q1', \
                                   'comp_' || c.clip_id || '_q2', 'comp_' || c.clip_id || '_q3') \
           AND julianday(p.next_review_at) <= julianday(?1)) \
         ORDER BY c.updated_at DESC LIMIT 300",
    ))
    .bind(&[js_str(&now.to_rfc3339())])?
    .all()
    .await?
    .results()
}

pub async fn upsert_clip_comprehension(
    db: &D1Database,
    row: &ClipComprehensionRow,
    source: &ClipComprehensionSource,
) -> Result<bool> {
    let result = db
        .prepare(format!(
            "INSERT INTO clip_comprehension \
         (clip_id, clip_title, source_ref, questions_json, origin, model, created_at, updated_at) \
         SELECT ?1,?2,?3,?4,?5,?6,?7,?8 \
         WHERE EXISTS (SELECT 1 FROM ({COMPREHENSION_SOURCE_SQL}) src \
           WHERE src.clip_id = ?1 AND src.transcript = ?9 AND src.audio_identity = ?10) \
         ON CONFLICT(clip_id) DO UPDATE SET \
         clip_title = excluded.clip_title, source_ref = excluded.source_ref, \
         questions_json = excluded.questions_json, origin = excluded.origin, \
         model = excluded.model, updated_at = excluded.updated_at",
        ))
        .bind(&[
            js_str(&row.clip_id),
            js_str(&row.clip_title),
            js_str(&row.source_ref),
            js_str(&row.questions_json),
            js_str(&row.origin),
            js_str(&row.model),
            js_str(&row.created_at),
            js_str(&row.updated_at),
            js_str(&source.transcript),
            js_str(&source.audio_identity),
        ])?
        .run()
        .await?;
    Ok(result.meta()?.and_then(|meta| meta.changes) == Some(1))
}

#[allow(clippy::too_many_arguments)]
pub async fn record_clip_comprehension_review(
    db: &D1Database,
    id: &str,
    source: &ClipComprehensionSource,
    questions_json: &str,
    question_id: &str,
    response_text: &str,
    revealed_key_ideas: bool,
    grade: u8,
    verdict: &str,
    is_delayed_first: bool,
    now: DateTime<Utc>,
    exercise_id: &str,
    transition: &ReviewTransition,
) -> Result<bool> {
    let attempt = db
        .prepare(format!(
            "INSERT INTO clip_comprehension_attempts \
         (id, clip_id, question_id, response_text, revealed_key_ideas, grade, verdict, \
           is_delayed_first, created_at) \
         SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9 \
         WHERE EXISTS (SELECT 1 FROM ({COMPREHENSION_SOURCE_SQL}) src \
           JOIN clip_comprehension c ON c.clip_id = src.clip_id \
           WHERE src.clip_id = ?2 AND src.transcript = ?10 \
           AND src.audio_identity = ?11 AND c.questions_json = ?12)",
        ))
        .bind(&[
            js_str(id),
            js_str(&source.clip_id),
            js_str(question_id),
            js_str(response_text),
            js_bool(revealed_key_ideas),
            js_i64(grade as i64),
            js_str(verdict),
            js_bool(is_delayed_first),
            js_str(&now.to_rfc3339()),
            js_str(&source.transcript),
            js_str(&source.audio_identity),
            js_str(questions_json),
        ])?;
    // A source/cache change skips both writes in the same transaction.
    let memory = db.prepare(
        "INSERT INTO practice_memory \
         (exercise_id, skill_id, stability, difficulty, reps, lapses, state, last_review_at, next_review_at, last_set_id) \
         SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9,'content_recall' \
         WHERE EXISTS (SELECT 1 FROM clip_comprehension_attempts WHERE id = ?10) \
         ON CONFLICT(exercise_id) DO UPDATE SET \
         skill_id = excluded.skill_id, stability = excluded.stability, difficulty = excluded.difficulty, \
         reps = excluded.reps, lapses = excluded.lapses, state = excluded.state, \
         last_review_at = excluded.last_review_at, next_review_at = excluded.next_review_at, \
         last_set_id = excluded.last_set_id",
    ).bind(&[
        js_str(exercise_id),
        js_str(tutor_core::practice::comprehension::COMPREHENSION_SKILL_ID),
        js_f64(transition.stability),
        js_f64(transition.difficulty),
        js_i64(transition.reps as i64),
        js_i64(transition.lapses as i64),
        js_str(transition.state.as_str()),
        js_str(&transition.last_review_at.to_rfc3339()),
        js_str(&transition.next_review_at.to_rfc3339()),
        js_str(id),
    ])?;
    let results = db.batch(vec![attempt, memory]).await?;
    let Some(attempt_result) = results.first() else {
        return Err(Error::RustError(
            "Missing comprehension write result".into(),
        ));
    };
    Ok(attempt_result.meta()?.and_then(|meta| meta.changes) == Some(1))
}
