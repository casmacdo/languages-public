use super::*;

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

/// A Home refresh may see a newer curriculum pack than the active runner.
/// Never attach an old playback reference to a changed asset.
pub async fn practice_audio_refs(
    db: &D1Database,
    id: &str,
    exercise: &PracticeExercise,
) -> Result<std::collections::HashMap<String, String>> {
    #[derive(Deserialize)]
    struct Row {
        role: String,
        asset_ref: String,
        asset_url: String,
        origin: String,
    }
    let assets = presentation_audio_assets(exercise);
    let rows = db.prepare("SELECT role,asset_ref,asset_url,origin FROM practice_presentation_audio WHERE presentation_id=?1")
        .bind(&[js_str(id)])?.all().await?.results::<Row>()?;
    Ok(rows
        .into_iter()
        .filter(|row| {
            assets.iter().any(|a| {
                a.role.as_str() == row.role
                    && a.origin.as_str() == row.origin
                    && a.asset_url == row.asset_url
            })
        })
        .map(|r| (r.role, r.asset_ref))
        .collect())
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

fn prepare_presentation_events(
    db: &D1Database,
    set: &tutor_core::practice::engine::ActivePracticeSet,
    presentation: &PracticePresentation,
    now: DateTime<Utc>,
    snapshot: Option<&str>,
) -> Result<Vec<D1PreparedStatement>> {
    let Some(id) = presentation.id.as_deref() else {
        return Ok(Vec::new());
    };
    let mut writes = vec![prepare_practice_exposure_event(
        db,
        set,
        None,
        "presentation",
        id,
        now,
        snapshot,
    )?];
    for (audio, key) in &presentation.audio {
        writes.push(
            db.prepare(
                "INSERT INTO practice_presentation_audio \
             (presentation_id,role,asset_ref,clip_id,origin,asset_url,classification,created_at) \
             SELECT id,?2,?3,?4,?5,?6,?7,occurred_at FROM practice_exposures \
             WHERE id=?1 AND kind='presentation'",
            )
            .bind(&[
                js_str(id),
                js_str(audio.role.as_str()),
                js_str(key),
                js_opt_str(audio.clip_id.as_deref()),
                js_str(audio.origin.as_str()),
                js_str(&audio.asset_url),
                js_str(audio.classification()),
            ])?,
        );
    }
    Ok(writes)
}

/// Every statement in this D1 transaction checks the same original snapshot.
/// Update (or remove) it last so a racing retry cannot write any evidence.
async fn commit_practice_step_inner(
    db: &D1Database,
    snapshot: &str,
    set: &tutor_core::practice::engine::ActivePracticeSet,
    now: DateTime<Utc>,
    mut writes: Vec<D1PreparedStatement>,
    new_presentation: Option<&PracticePresentation>,
) -> Result<bool> {
    if let Some(presentation) = new_presentation.filter(|_| !set.finished) {
        writes.extend(prepare_presentation_events(
            db,
            set,
            presentation,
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
            js_opt_str(new_presentation.and_then(|p| p.id.as_deref())),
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
    presentation: &PracticePresentation,
) -> Result<bool> {
    commit_practice_step_inner(db, snapshot, set, now, writes, Some(presentation)).await
}

pub async fn save_practice_active_set(
    db: &D1Database,
    set: &tutor_core::practice::engine::ActivePracticeSet,
    presentation: &PracticePresentation,
    now: DateTime<Utc>,
) -> Result<()> {
    let json = serde_json::to_string(set).map_err(|e| Error::RustError(e.to_string()))?;
    let mut writes = prepare_presentation_events(db, set, presentation, now, None)?;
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
            js_opt_str(presentation.id.as_deref()),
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

/// The start and its exposure are atomic. Terminal receipts may arrive after
/// navigation but can only close their original play. Read back in the same
/// batch so even a lost HTTP acknowledgement is safe to retry.
pub async fn record_practice_audio(
    db: &D1Database,
    clean: &serde_json::Value,
    now: &str,
) -> Result<bool> {
    let text = |key: &str| js_str(clean[key].as_str().unwrap_or_default());
    let number = |key: &str| js_i64(clean[key].as_i64().unwrap_or_default());
    let mut args = vec![
        text("id"),
        text("asset_ref"),
        text("trigger"),
        text("presentation_id"),
        text("role"),
        number("slot_index"),
        js_str(now),
    ];
    let mut writes = Vec::new();
    if clean["status"] == "started" {
        writes.push(db.prepare(
            "INSERT INTO practice_audio_plays (id,asset_ref,trigger,created_at,updated_at) \
             SELECT ?1,a.asset_ref,?3,?7,?7 FROM practice_presentation_audio a \
             JOIN practice_exposures p ON p.id=a.presentation_id AND p.kind='presentation' \
             JOIN practice_active_set s ON s.id=1 AND s.presentation_id=p.id \
             WHERE a.asset_ref=?2 AND p.id=?4 AND a.role=?5 AND p.slot_index=?6 \
               AND json_extract(s.state_json,'$.current_idx')=?6 \
               AND json_extract(s.state_json,'$.set_id')=p.set_id \
               AND json_extract(s.state_json,'$.slots['||p.slot_index||'].slot_id')=p.slot_id \
               AND (a.role='prompt' OR json_extract(s.state_json,'$.slots['||p.slot_index||'].first_attempt_done')=1) \
               AND NOT EXISTS (SELECT 1 FROM practice_exposures WHERE id=?1) \
             ON CONFLICT(id) DO NOTHING"
        ).bind(&args)?);
        // Do not run the exercise-observation pruning triggers here.
        writes.push(db.prepare(
            "DELETE FROM practice_audio_plays \
            WHERE created_at < strftime('%Y-%m-%dT%H:%M:%S','now','-90 days')",
        ));
        writes.push(db.prepare("DELETE FROM practice_presentation_audio \
            WHERE created_at < strftime('%Y-%m-%dT%H:%M:%S','now','-90 days') \
              AND NOT EXISTS (SELECT 1 FROM practice_audio_plays b WHERE b.asset_ref=practice_presentation_audio.asset_ref) \
              AND NOT EXISTS (SELECT 1 FROM practice_active_set s WHERE s.presentation_id=practice_presentation_audio.presentation_id)"));
    }
    args.extend([text("status"), number("duration_ms"), number("coverage_ms")]);
    if clean["status"] != "started" {
        writes.push(db.prepare(
            "UPDATE practice_audio_plays SET updated_at=?7,status=?8,duration_ms=?9,coverage_ms=?10, \
               stale=NOT EXISTS (SELECT 1 FROM practice_active_set WHERE id=1 AND presentation_id=?4) \
             WHERE id=?1 AND asset_ref=?2 AND trigger=?3 AND status='started' \
               AND EXISTS (SELECT 1 FROM practice_presentation_audio a JOIN practice_exposures e \
                   ON e.presentation_id=a.presentation_id AND e.id=?1 AND e.kind='audio' \
                   WHERE a.asset_ref=?2 AND a.presentation_id=?4 AND a.role=?5 AND e.slot_index=?6)"
        ).bind(&args)?);
    }
    // An identical retry succeeds, including a late duplicate start after end.
    args.remove(6);
    writes.push(db.prepare(
        "SELECT 1 AS accepted FROM practice_audio_plays b \
         JOIN practice_presentation_audio a ON a.asset_ref=b.asset_ref \
         JOIN practice_exposures e ON e.id=b.id AND e.presentation_id=a.presentation_id AND e.kind='audio' \
         WHERE b.id=?1 AND b.asset_ref=?2 AND b.trigger=?3 AND a.presentation_id=?4 AND a.role=?5 \
           AND e.slot_index=?6 AND (?7='started' OR (b.status=?7 AND b.duration_ms=?8 AND b.coverage_ms=?9))"
    ).bind(&args)?);
    let results = db.batch(writes).await?;
    let receipt = results
        .last()
        .ok_or_else(|| Error::RustError("Missing audio receipt".into()))?;
    Ok(!receipt.results::<serde_json::Value>()?.is_empty())
}

/// Idempotent exposure-only receipt for unversioned or post-refresh playback.
/// The client chooses the retained ID; the server derives every other field
/// from the currently presented, already-checked slot. A stale receipt is
/// rejected rather than backdated. Assistance, drafts and grading are untouched.
pub async fn record_practice_audio_exposure(
    db: &D1Database,
    clean: &serde_json::Value,
    now: &str,
) -> Result<bool> {
    let id = js_str(clean["id"].as_str().unwrap_or_default());
    let presentation = js_str(clean["presentation_id"].as_str().unwrap_or_default());
    let slot = js_i64(clean["slot_index"].as_i64().unwrap_or_default());
    let insert = db
        .prepare(
            "INSERT INTO practice_exposures \
             (id,presentation_id,kind,set_id,slot_id,slot_index,exercise_id,skill_id,occurred_at) \
             SELECT ?1,p.id,'audio',p.set_id,p.slot_id,p.slot_index,p.exercise_id,p.skill_id,?4 \
             FROM practice_exposures p \
             JOIN practice_active_set s ON s.id=1 AND s.presentation_id=p.id \
             WHERE p.id=?2 AND p.kind='presentation' AND p.slot_index=?3 \
               AND json_extract(s.state_json,'$.set_id')=p.set_id \
               AND json_extract(s.state_json,'$.current_idx')=?3 \
               AND json_extract(s.state_json,'$.slots['||p.slot_index||'].slot_id')=p.slot_id \
               AND json_extract(s.state_json,'$.slots['||p.slot_index||'].first_attempt_done')=1 \
             ON CONFLICT(id) DO NOTHING",
        )
        .bind(&[id.clone(), presentation.clone(), slot.clone(), js_str(now)])?;
    let readback = db
        .prepare(
            "SELECT 1 AS accepted FROM practice_exposures e \
             JOIN practice_exposures p ON p.id=e.presentation_id AND p.kind='presentation' \
             WHERE e.id=?1 AND e.kind='audio' AND e.presentation_id=?2 AND e.slot_index=?3 \
               AND e.set_id=p.set_id AND e.slot_id=p.slot_id \
               AND e.exercise_id=p.exercise_id AND e.skill_id=p.skill_id",
        )
        .bind(&[id, presentation, slot])?;
    let results = db.batch(vec![insert, readback]).await?;
    let receipt = results
        .last()
        .ok_or_else(|| Error::RustError("Missing audio exposure receipt".into()))?;
    Ok(!receipt.results::<serde_json::Value>()?.is_empty())
}

pub fn prepare_learning_observation(
    db: &D1Database,
    clean: &serde_json::Value,
    now: &str,
) -> Result<D1PreparedStatement> {
    let text = |key: &str| clean.get(key).and_then(serde_json::Value::as_str);
    let number = |key: &str| clean.get(key).and_then(serde_json::Value::as_i64);
    if text("kind") == Some("correction") {
        // Resuming creates a new presentation. Bind to a real miss on the same
        // set/slot, even if the original presentation is no longer current.
        return db
            .prepare(
                "INSERT INTO learning_observations \
             (id,created_at,updated_at,revision,kind,skill_id,exercise_id,detail) \
             SELECT 'correction:' || p.id || ':' || json_extract(?3,'$.sequence'), \
                    ?2,?2,1,'correction',p.skill_id,p.exercise_id, \
                    json_set(?3,'$.assisted',json('true'),'$.miss_id',a.id) \
             FROM practice_exposures p \
             JOIN practice_attempts a ON a.set_id=p.set_id AND a.exercise_id=p.exercise_id \
               AND a.skill_id=p.skill_id AND a.is_correct=0 \
             JOIN practice_exposures original ON original.id=a.presentation_id \
               AND original.slot_id=p.slot_id AND original.kind='presentation' \
             WHERE p.id=?1 AND p.kind='presentation' \
             ORDER BY a.created_at,a.id LIMIT 1 \
             ON CONFLICT(id) DO NOTHING",
            )
            .bind(&[
                js_str(text("presentation_id").unwrap_or("")),
                js_str(now),
                js_str(&clean.to_string()),
            ]);
    }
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
           AND json_extract(excluded.detail,'$.version','$.surface','$.eligible','$.decision_id','$.action_id') \
               IS json_extract(detail,'$.version','$.surface','$.eligible','$.decision_id','$.action_id') \
           AND coalesce(json_extract(excluded.detail,'$.interruptions'),0)>=coalesce(json_extract(detail,'$.interruptions'),0) \
           AND NOT EXISTS (SELECT 1 FROM json_each(learning_observations.detail) AS old \
             WHERE old.key IN ('first_input_ms','hint_ms','assistance_ms', \
                               'help_kind','repair_action','repair_ms','hide_ms','check_edits', \
                               'lab_shown','lab_spoken','lab_spelled') \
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

pub async fn retry_history(
    db: &D1Database,
    exercise_id: &str,
) -> Result<Option<tutor_core::practice::engine::RetryHistory>> {
    db.prepare(
        "SELECT count(CASE WHEN arm='retry_first' THEN 1 END) AS retries, \
                count(CASE WHEN arm='reveal_first' THEN 1 END) AS reveals, \
                CAST(coalesce(julianday('now')-min(julianday(created_at)),0) AS INTEGER) AS elapsed_days \
         FROM retry_pilot_origins \
         HAVING NOT EXISTS (SELECT 1 FROM learner_feedback WHERE exercise_id=?1 \
                 AND category IN ('grading','audio','content') AND resolved_at IS NULL)"
    ).bind(&[js_str(exercise_id)])?.first(None).await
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
    // Resume issues a new presentation. Accept post-check help on the same
    // slot, never on a later requeue of the same exercise. The new exposure
    // event carries the current presentation and resets spacing independently.
    Ok(db
        .prepare(
            "SELECT 1 AS one FROM practice_attempts a \
             WHERE a.set_id=?2 AND a.exercise_id=?3 AND (?1 IS NULL OR a.presentation_id=?1 \
               OR EXISTS (SELECT 1 FROM practice_exposures orig JOIN practice_exposures cur \
                          ON cur.set_id=orig.set_id AND cur.slot_id=orig.slot_id \
                          WHERE orig.id=a.presentation_id AND cur.id=?1 \
                            AND cur.kind='presentation' AND orig.kind='presentation')) LIMIT 1",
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
             AND CASE WHEN json_valid(assistance_detail_json) \
             THEN coalesce(json_extract(assistance_detail_json,'$.remedial'),0) \
             ELSE 0 END = 0 \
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
