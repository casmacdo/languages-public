use super::*;

// --- A1-C2 Curriculum, Margin Mode, Speaking Sprints & Tutor Diff Handlers ---

pub async fn handle_next_chunks(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let db = ctx.env.d1("DB")?;
    let now = Utc::now();
    let profile = db::get_profile(&db)
        .await?
        .unwrap_or_else(|| db::default_profile(now));
    let built = crate::learning_path::build_path_snapshot(&db, now).await?;
    let stops = built
        .json
        .get("stops")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut chunks = Vec::new();
    for stop in stops {
        let kind = stop.get("kind").and_then(|v| v.as_str()).unwrap_or("skill");
        let id = stop
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("stop")
            .to_string();
        let title = stop
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("Learning step")
            .to_string();
        let subtitle = stop
            .get("reason")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let qc_level = stop
            .get("qc_level")
            .and_then(|v| v.as_str())
            .unwrap_or(profile.active_qc_level.as_str());
        let cefr_band = stop
            .get("cefr_band")
            .and_then(|v| v.as_str())
            .unwrap_or(profile.active_qc_level.cefr_band().as_str());
        let chunk_kind = match kind {
            "course" => "course_track",
            "listening" => "listening_path",
            "speaking" => "speaking_path",
            "reading" => "reading_path",
            _ => "practice_skill",
        };
        chunks.push(json!({
            "id": id,
            "kind": chunk_kind,
            "title": title,
            "subtitle": subtitle,
            "qc_level": qc_level,
            "cefr_band": cefr_band,
            "estimated_minutes": if kind == "listening" { 5 } else { 10 },
            "skill_id": stop.get("skill_id"),
            "sequence_id": stop.get("sequence").and_then(|s| s.get("id")),
            "missed_phrase_id": null,
            "scenario_overlay_en": null,
            "external_url": stop.get("sequence").and_then(|s| s.get("activity_pdf_url")),
            "interleaved_with": [],
            "learning_stop": stop,
        }));
    }
    Response::from_json(&json!({
        "plan_date": now.format("%Y-%m-%d").to_string(),
        "active_qc_level": profile.active_qc_level,
        "active_cefr_band": profile.active_qc_level.cefr_band(),
        "track_mode": profile.track_mode,
        "chunks": chunks,
        "content_gaps": [],
        "band_completed_sequences": 0,
        "band_total_sequences": 0,
        "learning_path": built.json,
    }))
}

#[derive(Deserialize)]
struct ProfileBandUpdate {
    active_qc_level: Option<QcLevel>,
    track_mode: Option<TrackMode>,
    daily_chunk_budget: Option<u32>,
    strict_publisher_only: Option<bool>,
}

pub async fn handle_update_profile_band(
    mut req: Request,
    ctx: RouteContext<()>,
) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: ProfileBandUpdate = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid profile band update: {e}"), 400),
    };
    let db = ctx.env.d1("DB")?;
    let now = Utc::now();
    let mut profile = db::get_profile(&db)
        .await?
        .unwrap_or_else(|| db::default_profile(now));
    if let Some(qc) = payload.active_qc_level {
        profile.active_qc_level = qc;
        profile.cefr_estimate = qc.cefr_band();
    }
    if let Some(tm) = payload.track_mode {
        profile.track_mode = tm;
    }
    if let Some(b) = payload.daily_chunk_budget {
        profile.daily_chunk_budget = b.clamp(1, 3);
    }
    if let Some(strict) = payload.strict_publisher_only {
        profile.strict_publisher_only = strict;
    }
    profile.updated_at = now;
    db::upsert_profile(&db, &profile).await?;
    Response::from_json(&profile)
}

pub async fn handle_curriculum_map(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let db = ctx.env.d1("DB")?;
    let nodes = db::list_curriculum_nodes(&db).await?;
    let sequences = db::list_task_sequences(&db, None).await?;
    let states = db::list_practice_skill_states(&db).await?;
    let signals = crate::practice::learner_signals(&states);
    let profile = db::get_profile(&db).await?;
    let active_qc_level = profile
        .as_ref()
        .map(|p| p.active_qc_level)
        .unwrap_or(tutor_core::taxonomy::QcLevel::Qc3);
    let interests: Vec<String> = profile
        .as_ref()
        .map(|p| p.topics.clone())
        .unwrap_or_default();
    let objective_graph = tutor_core::curriculum_graph::evaluate_embedded_graph(
        &signals,
        active_qc_level,
        &interests,
    );
    let url = req.url()?;
    let mut requested_band: Option<Option<tutor_core::models::CefrBand>> = None;
    for (key, value) in url.query_pairs() {
        if key != "band" {
            continue;
        }
        let parsed = match value.as_ref() {
            "ALL" | "all" => None,
            "A1" => Some(tutor_core::models::CefrBand::A1),
            "A2" => Some(tutor_core::models::CefrBand::A2),
            "B1" => Some(tutor_core::models::CefrBand::B1),
            "B2" => Some(tutor_core::models::CefrBand::B2),
            "C1" => Some(tutor_core::models::CefrBand::C1),
            "C2" => Some(tutor_core::models::CefrBand::C2),
            _ => return Response::error("Invalid band", 400),
        };
        requested_band = Some(parsed);
    }
    let selected_band = requested_band.unwrap_or(Some(active_qc_level.cefr_band()));
    Response::from_json(&json!({
        "nodes": nodes,
        "sequences": sequences,
        "objective_graph": objective_graph.compact_for_band(selected_band)
    }))
}

pub async fn handle_get_sequence(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let Some(seq_id) = ctx.param("id").cloned() else {
        return Response::error("Missing sequence id", 400);
    };
    let db = ctx.env.d1("DB")?;
    let Some(seq) = db::get_task_sequence(&db, &seq_id).await? else {
        return Response::error("Sequence not found", 404);
    };
    let url = req.url()?;
    let items = if let Some((_, id)) = url.query_pairs().find(|(key, _)| key == "item_id") {
        match db::get_task_item(&db, &id).await? {
            Some(item) if item.sequence_id == seq_id => vec![item],
            _ => return Response::error("Task item not found", 404),
        }
    } else {
        db::list_task_items_for_sequence(&db, &seq_id).await?
    };
    let mut views = Vec::with_capacity(items.len());
    for item in &items {
        let attempts = db::count_task_attempts(&db, &item.id).await?;
        let models = if attempts > 0 {
            db::list_verified_answers_for_item(&db, &item.id).await?
        } else {
            Vec::new()
        };
        views.push(build_learner_view(item, attempts, &models));
    }
    Response::from_json(&json!({
        "sequence": seq,
        "items": views
    }))
}

#[derive(Deserialize)]
struct SubmitAttemptBody {
    task_item_id: String,
    response_text: String,
}

pub async fn handle_submit_attempt(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: SubmitAttemptBody = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid attempt payload: {e}"), 400),
    };
    if payload.response_text.trim().is_empty() {
        return Response::error("Response required", 400);
    }
    let db = ctx.env.d1("DB")?;
    let Some(item) = db::get_task_item(&db, &payload.task_item_id).await? else {
        return Response::error("Task item not found", 404);
    };
    let now = Utc::now();
    let attempt_id = format!("att_{}", oauth::random_base64url(10)?);

    match item.scoring_mode {
        ScoringMode::FixedAnswer => {
            let res = grade_fixed_answer(&item.expected_answer_keys, &payload.response_text);
            db::insert_task_attempt(
                &db,
                &TaskAttempt {
                    id: attempt_id.clone(),
                    task_item_id: item.id.clone(),
                    response_text: payload.response_text,
                    is_correct: Some(res.is_correct),
                    deterministic_notes: vec![],
                    created_at: now,
                },
            )
            .await?;
            Response::from_json(&json!({
                "attempt_id": attempt_id,
                "scoring_mode": "fixed_answer",
                "fixed_result": res,
                "guide_unlocked": true,
                "guide_payload": item.guide_payload
            }))
        }
        ScoringMode::ModelCompared => {
            let models = db::list_verified_answers_for_item(&db, &item.id).await?;
            let eval = evaluate_model_compared(&item, &payload.response_text, &models);
            let notes = eval
                .deterministic_report
                .as_ref()
                .map(|r| r.notes.clone())
                .unwrap_or_default();
            db::insert_task_attempt(
                &db,
                &TaskAttempt {
                    id: attempt_id.clone(),
                    task_item_id: item.id.clone(),
                    response_text: payload.response_text,
                    is_correct: None,
                    deterministic_notes: notes,
                    created_at: now,
                },
            )
            .await?;
            // Advance blocked-to-interleaved oral schedule on sequence
            if let Some(seq) = db::get_task_sequence(&db, &item.sequence_id).await? {
                let existing = db::get_oral_schedule(&db, &seq.id).await?;
                let next_st = advance_oral_schedule(&seq.id, seq.qc_level, existing.as_ref(), now);
                db::upsert_oral_schedule(&db, &next_st).await?;
            }
            Response::from_json(&json!({
                "attempt_id": attempt_id,
                "scoring_mode": "model_compared",
                "evaluation": eval
            }))
        }
    }
}

#[derive(Deserialize)]
struct PromoteAnswerBody {
    task_item_id: String,
    answer_text: String,
    notes: Option<String>,
    tutor_ref: String,
}

pub async fn handle_promote_answer(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: PromoteAnswerBody = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid promote payload: {e}"), 400),
    };
    let now = Utc::now();
    let prov = Provenance {
        authorship: Authorship::TutorVerified,
        source_ref: payload.tutor_ref,
        source_url: None,
        license: "Tutor Verified Personal Note".into(),
        attribution: "Human Tutor".into(),
        checksum_sha256: None,
        distribution_scope: DistributionScope::PrivateLocal,
    };
    let ans = match promote_tutor_verified_answer(
        format!("vma_{}", oauth::random_base64url(10)?),
        payload.task_item_id,
        payload.answer_text,
        payload.notes,
        prov,
        now,
    ) {
        Ok(a) => a,
        Err(e) => return Response::error(format!("Provenance rejected: {e}"), 400),
    };
    let db = ctx.env.d1("DB")?;
    db::insert_verified_model_answer(&db, &ans, now).await?;
    Response::from_json(&ans)
}
