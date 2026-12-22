use super::*;

#[derive(Deserialize)]
struct ContentRecallPresentBody {
    exercise_id: String,
}

pub async fn handle_content_recall_present(
    mut req: Request,
    ctx: RouteContext<()>,
) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: ContentRecallPresentBody = match serde_json::from_str(&body) {
        Ok(payload) => payload,
        Err(error) => {
            return Response::error(format!("Invalid recall presentation payload: {error}"), 400)
        }
    };
    let exercise_id = payload.exercise_id.trim();
    if exercise_id.is_empty() {
        return Response::error("Invalid exercise_id", 400);
    }
    let db = ctx.env.d1("DB")?;
    let Some(item) = db::get_content_recall_item(&db, exercise_id).await? else {
        return Response::error("Recall item not found", 404);
    };
    let now = Utc::now();
    let encounter_id = oauth::random_base64url(24)?;
    db::insert_passage_encounter(
        &db,
        &encounter_id,
        "content_recall",
        &item.source_type,
        &item.source_id,
        Some(item.exercise_id.as_str()),
        &item.skill_id,
        now,
    )
    .await?;
    Response::from_json(&json!({
        "recall": masked_recall(&item),
        "encounter_id": encounter_id,
        "presented_at": now.to_rfc3339(),
    }))
}

// --- Reading/clip content progress & recall endpoints ---

#[derive(Deserialize)]
pub struct ContentSourceReadBody {
    pub content_type: String,
    pub content_id: String,
}

struct SourceReadMetadata {
    source_type: String,
    source_id: String,
    exercise_id: Option<String>,
    skill_id: String,
}

async fn source_read_metadata(
    db: &D1Database,
    content_type: &str,
    content_id: &str,
) -> Result<Option<SourceReadMetadata>> {
    let (source_type, source_id, default_skill) = match content_type {
        "reading" => {
            let mut reading = db::get_private_lesson_reading(db, content_id).await?;
            if reading.is_none() {
                if let Some(base_id) = content_id.split(':').next() {
                    if base_id != content_id {
                        reading = db::get_private_lesson_reading(db, base_id).await?;
                    }
                }
            }
            let Some(reading) = reading else {
                return Ok(None);
            };
            ("reading", reading.id, "content_reading")
        }
        "podcast_clip" => {
            let Some(clip) = db::get_clip_by_id(db, content_id).await? else {
                return Ok(None);
            };
            ("podcast_clip", clip.id, "podcast_active_listening")
        }
        _ => return Ok(None),
    };
    let item = db::get_content_recall_item_for_source(db, source_type, &source_id).await?;
    Ok(Some(SourceReadMetadata {
        source_type: source_type.to_string(),
        source_id,
        exercise_id: item.as_ref().map(|item| item.exercise_id.clone()),
        skill_id: item
            .as_ref()
            .map(|item| item.skill_id.clone())
            .unwrap_or_else(|| default_skill.to_string()),
    }))
}

async fn record_source_read(
    db: &D1Database,
    content_type: &str,
    content_id: &str,
    now: DateTime<Utc>,
) -> Result<Option<(String, String)>> {
    let Some(metadata) = source_read_metadata(db, content_type, content_id).await? else {
        return Ok(None);
    };
    let encounter_id = oauth::random_base64url(24)?;
    let occurred_at = now.to_rfc3339();
    db::insert_passage_encounter(
        db,
        &encounter_id,
        "source_read",
        &metadata.source_type,
        &metadata.source_id,
        metadata.exercise_id.as_deref(),
        &metadata.skill_id,
        now,
    )
    .await?;
    Ok(Some((encounter_id, occurred_at)))
}

pub async fn handle_content_source_read(
    mut req: Request,
    ctx: RouteContext<()>,
) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: ContentSourceReadBody = match serde_json::from_str(&body) {
        Ok(payload) => payload,
        Err(error) => return Response::error(format!("Invalid source-read payload: {error}"), 400),
    };
    let content_type = payload.content_type.trim();
    let content_id = payload.content_id.trim();
    if !matches!(content_type, "reading" | "podcast_clip")
        || content_id.is_empty()
        || content_id.len() > 180
    {
        return Response::error("Invalid source-read payload", 400);
    }
    let db = ctx.env.d1("DB")?;
    let Some((encounter_id, occurred_at)) =
        record_source_read(&db, content_type, content_id, Utc::now()).await?
    else {
        return Response::error("Content source not found", 404);
    };
    Response::from_json(&json!({
        "ok": true,
        "encounter_id": encounter_id,
        "occurred_at": occurred_at,
    }))
}

#[derive(Deserialize)]
pub struct ContentProgressBody {
    pub content_type: String,
    pub content_id: String,
    pub status: Option<String>,
    pub skill_id: Option<String>,
    pub episode: Option<i64>,
    pub title: Option<String>,
    pub source_ref: Option<String>,
}

pub async fn handle_content_progress(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: ContentProgressBody = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid content progress payload: {e}"), 400),
    };
    if !matches!(
        payload.content_type.as_str(),
        "reading" | "workbook_page" | "podcast_clip" | "authentic_media" | "speaking_prompt"
    ) || payload.content_id.trim().is_empty()
        || payload.content_id.len() > 180
    {
        return Response::error("Invalid content progress payload", 400);
    }
    let status = payload.status.as_deref().unwrap_or("viewed");
    if !matches!(status, "viewed" | "reviewed" | "completed") {
        return Response::error("Invalid content status", 400);
    }
    let db = ctx.env.d1("DB")?;
    let now = Utc::now();
    if !matches!(payload.content_type.as_str(), "reading" | "podcast_clip") {
        if let Some(skill_id) = payload.skill_id.as_deref() {
            if !crate::practice::curriculum_has_skill(&db, skill_id).await? {
                return Response::error("Invalid skill_id", 400);
            }
        }
    }
    let (profile, weights) = load_profile_weights(&db, now).await;
    let mut skill_id = payload.skill_id.clone();
    let mut episode = payload.episode;
    let mut source_ref = payload.source_ref.clone();
    let mut progress_content_id = payload.content_id.clone();
    let mut recall = None;

    match payload.content_type.as_str() {
        "reading" => {
            let mut reading = db::get_private_lesson_reading(&db, &payload.content_id).await?;
            if reading.is_none() {
                if let Some(base_id) = payload.content_id.split(':').next() {
                    reading = db::get_private_lesson_reading(&db, base_id).await?;
                }
            }
            let Some(reading) = reading else {
                return Response::error("Reading not found", 404);
            };
            progress_content_id = reading.id.clone();
            let derived_skill = reading_skill_id(&reading);
            if payload
                .skill_id
                .as_deref()
                .is_some_and(|id| id != derived_skill)
            {
                return Response::error("Skill does not match reading objective", 400);
            }
            if let Some(item) =
                db::get_content_recall_item_for_source(&db, "reading", &reading.id).await?
            {
                if item.skill_id != derived_skill {
                    return Response::error("Skill attribution conflict", 409);
                }
            }
            skill_id = Some(derived_skill);
            if episode.is_none() {
                episode = Some(reading.episode);
            }
            if source_ref.is_none() {
                source_ref = Some(reading.source_ref.clone());
            }
            let tags = reading_tags(&reading.title, &reading.body_fr, &profile.topics);
            let _ = db::upsert_content_annotation(
                &db,
                &db::ContentAnnotationRow {
                    content_type: "reading".to_string(),
                    content_id: reading.id.clone(),
                    topic_tags_json: json!(tags.topic_tags).to_string(),
                    skill_ids_json: json!(tags.skill_ids).to_string(),
                    objective_ids_json: json!(tags.objective_ids).to_string(),
                    lexeme_tags_json: json!(tags.lexeme_tags).to_string(),
                    updated_at: now.to_rfc3339(),
                },
            )
            .await;
            if matches!(status, "reviewed" | "completed") {
                let target_skill = skill_id
                    .clone()
                    .unwrap_or_else(|| "content_reading".to_string());
                let preferred = preferred_lexemes_for_skill(&db, &target_skill).await;
                if let Some(drill) =
                    build_reading_recall_drill(&reading.id, &reading.body_fr, &preferred)
                {
                    let exercise_id = format!("crecall_reading_{}", reading.id);
                    let audio_url = reading
                        .audio_clip_id
                        .as_ref()
                        .map(|clip| format!("/api/player/audio/{clip}"));
                    recall = ensure_content_recall(
                        &db,
                        now,
                        &profile,
                        &weights,
                        &exercise_id,
                        &target_skill,
                        "reading",
                        &reading.id,
                        &reading.title,
                        &reading.source_ref,
                        &drill.full_transcript,
                        &drill,
                        audio_url,
                        reading.audio_clip_id.clone(),
                    )
                    .await?;
                }
            }
        }
        "podcast_clip" => {
            let Some(clip) = db::get_clip_by_id(&db, &payload.content_id).await? else {
                return Response::error("Clip not found", 404);
            };
            let source_title = db::get_source_by_id(&db, &clip.source_id)
                .await?
                .map(|s| s.title)
                .unwrap_or_else(|| "Québec podcast".to_string());
            if source_ref.is_none() {
                source_ref = Some(format!("{source_title} — {}", clip.id));
            }
            let tags =
                annotate_content_with_graph(&source_title, &clip.transcript, &profile.topics);
            let _ = db::upsert_content_annotation(
                &db,
                &db::ContentAnnotationRow {
                    content_type: "podcast_clip".to_string(),
                    content_id: clip.id.clone(),
                    topic_tags_json: json!(tags.topic_tags).to_string(),
                    skill_ids_json: json!(tags.skill_ids).to_string(),
                    objective_ids_json: json!(tags.objective_ids).to_string(),
                    lexeme_tags_json: json!(tags.lexeme_tags).to_string(),
                    updated_at: now.to_rfc3339(),
                },
            )
            .await;
            if matches!(status, "reviewed" | "completed") {
                let Some(attribution_skill) = resolve_podcast_skill(
                    &db,
                    &clip.id,
                    &source_title,
                    &clip.transcript,
                    skill_id.as_deref(),
                )
                .await?
                else {
                    return Response::error("Skill does not match podcast objective", 400);
                };
                skill_id = Some(attribution_skill.clone());
                recall = mark_clip_reviewed_and_schedule(
                    &db,
                    &clip,
                    Some(attribution_skill.as_str()),
                    now,
                )
                .await?;
                if recall.is_none() {
                    let target_skill = attribution_skill;
                    let preferred = preferred_lexemes_for_skill(&db, &target_skill).await;
                    if let Some(drill) = build_podcast_listening_drill_with_targets(
                        &clip.id,
                        &clip.transcript,
                        &preferred,
                    ) {
                        let exercise_id = format!("crecall_clip_{}", clip.id);
                        recall = ensure_content_recall(
                            &db,
                            now,
                            &profile,
                            &weights,
                            &exercise_id,
                            &target_skill,
                            "podcast_clip",
                            &clip.id,
                            &source_title,
                            source_ref.as_deref().unwrap_or(&clip.id),
                            &drill.full_transcript,
                            &drill,
                            Some(format!("/api/player/audio/{}", clip.id)),
                            Some(clip.id.clone()),
                        )
                        .await?;
                    }
                }
            }
        }
        _ => {}
    }

    let normalize_status = if matches!(payload.content_type.as_str(), "workbook_page") {
        "viewed".to_string()
    } else {
        status.to_string()
    };
    let completed_at = if matches!(normalize_status.as_str(), "reviewed" | "completed") {
        Some(now.to_rfc3339())
    } else {
        None
    };
    let progress = db::ContentProgressRow {
        content_type: payload.content_type.clone(),
        content_id: progress_content_id,
        skill_id: skill_id.clone(),
        episode,
        status: normalize_status,
        source_ref: source_ref.clone(),
        metadata_json: json!({
            "title": payload.title,
            "source_ref": source_ref,
        })
        .to_string(),
        completed_at: completed_at.clone(),
        updated_at: now.to_rfc3339(),
    };
    db::upsert_content_progress(&db, &progress).await?;

    Response::from_json(&json!({
        "ok": true,
        "progress": progress,
        "recall": recall,
    }))
}

#[derive(Deserialize)]
pub struct ContentRecallCheckBody {
    pub exercise_id: String,
    pub response_text: String,
    #[serde(default)]
    pub used_hint: bool,
    pub encounter_id: Option<String>,
}

pub async fn handle_content_recall_check(
    mut req: Request,
    ctx: RouteContext<()>,
) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: ContentRecallCheckBody = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid recall check payload: {e}"), 400),
    };
    if payload.response_text.trim().is_empty() || payload.response_text.len() > 4096 {
        return Response::error("Invalid response length", 400);
    }
    let db = ctx.env.d1("DB")?;
    let Some(item) = db::get_content_recall_item(&db, payload.exercise_id.trim()).await? else {
        return Response::error("Recall item not found", 404);
    };
    if let Some(encounter_id) = payload.encounter_id.as_deref() {
        let encounter = db::get_passage_encounter(&db, encounter_id).await?;
        let valid = encounter.as_ref().is_some_and(|encounter| {
            encounter.kind == "content_recall"
                && encounter.source_type == item.source_type
                && encounter.source_id == item.source_id
                && encounter.exercise_id.as_deref() == Some(item.exercise_id.as_str())
                && encounter.skill_id == item.skill_id
        });
        if !valid {
            return Response::error("Invalid encounter_id for content recall", 409);
        }
    }
    let drill = PodcastListeningDrill {
        clip_id: item.exercise_id.clone(),
        before: item.before_text.clone(),
        after: item.after_text.clone(),
        target_word: item.target_word.clone(),
        full_transcript: item.body_text.clone(),
        hint: item.hint.clone(),
        target_len: item.target_len.max(0) as usize,
    };
    let grade = grade_podcast_listening_answer(&drill, &payload.response_text);
    let now = Utc::now();
    let (profile, weights) = load_profile_weights(&db, now).await;
    let existing = db::get_practice_memory(&db, &item.exercise_id).await?;
    let previous = existing.as_ref().map(|mem| {
        let state = mem.state;
        let last = mem.last_review_at;
        (
            MemoryState {
                stability: mem.stability,
                difficulty: mem.difficulty,
                reps: mem.reps,
                lapses: mem.lapses,
                state,
            },
            last,
        )
    });
    // If memory was newly scheduled, use its last_review_at as the exposure anchor.
    let previous_ref = previous.as_ref().map(|(mem, last)| (mem, *last));
    let (rating, transition, delayed_first) = schedule_content_recall(
        &grade,
        payload.used_hint,
        previous_ref,
        profile.desired_retention,
        &weights,
        now,
    );
    let attempt_id = format!("cratt_{}", oauth::random_base64url(10)?);
    db::insert_content_recall_attempt(
        &db,
        &attempt_id,
        &item.exercise_id,
        &item.skill_id,
        &payload.response_text,
        payload.used_hint,
        grade.passed,
        grade.verdict.as_str(),
        rating.as_u8(),
        delayed_first,
        now,
        payload.encounter_id.as_deref(),
    )
    .await?;
    db::upsert_practice_memory_transition(&db, &item.exercise_id, &item.skill_id, &transition)
        .await?;

    Response::from_json(&json!({
        "exercise_id": item.exercise_id,
        "grade": grade,
        "target_word": item.target_word,
        "full_transcript": item.body_text,
        "source_ref": item.source_ref,
        "next_review_at": transition.next_review_at,
        "delayed_first": delayed_first,
        "computed_grade": rating.as_u8(),
    }))
}
