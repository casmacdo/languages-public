use super::*;

pub async fn handle_gaps_review(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let db = ctx.env.d1("DB")?;
    let gaps = db::list_content_gaps(&db).await?;
    let queue = db::list_parse_review_queue(&db).await?;
    Response::from_json(&json!({
        "content_gaps": gaps,
        "parse_review_queue": queue
    }))
}

#[derive(Deserialize)]
struct ResolveGapsReviewBody {
    #[serde(default)]
    gap_ids: Vec<String>,
    #[serde(default)]
    parse_review_ids: Vec<String>,
}

pub async fn handle_resolve_gaps_review(
    mut req: Request,
    ctx: RouteContext<()>,
) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body: ResolveGapsReviewBody = match req.json().await {
        Ok(b) => b,
        Err(e) => return Response::error(format!("Invalid JSON: {e}"), 400),
    };
    let db = ctx.env.d1("DB")?;
    let gaps_resolved = db::resolve_content_gaps(&db, &body.gap_ids).await?;
    let parse_review_resolved =
        db::resolve_parse_review_entries(&db, &body.parse_review_ids).await?;
    Response::from_json(&json!({
        "ok": true,
        "gaps_resolved": gaps_resolved,
        "parse_review_resolved": parse_review_resolved
    }))
}

pub async fn handle_magazine_page(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let Some((key, content_type)) = ingest::lesson_asset(
        ctx.param("page"),
        req.path().starts_with("/api/lessons/workbook/"),
    ) else {
        return Response::error("Invalid page", 400);
    };
    let Some(obj) = ctx.env.bucket("CLIPS")?.get(&key).execute().await? else {
        return Response::error("Page unavailable", 404);
    };
    let Some(body) = obj.body() else {
        return Response::error("Page body unavailable", 500);
    };
    let headers = Headers::new();
    headers.set("Content-Type", content_type)?;
    headers.set("Cache-Control", "private, no-store")?;
    headers.set("X-Content-Type-Options", "nosniff")?;
    Ok(Response::from_body(body.response_body()?)?.with_headers(headers))
}

pub async fn handle_list_lesson_readings(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let url = req.url()?;
    let mut course_id: Option<String> = None;
    let mut episode: Option<i64> = None;
    let mut section_kind: Option<String> = None;
    for (k, v) in url.query_pairs() {
        match k.as_ref() {
            "course_id" if !v.is_empty() => course_id = Some(v.into_owned()),
            "episode" => episode = v.parse::<i64>().ok(),
            "kind" if !v.is_empty() => section_kind = Some(v.into_owned()),
            _ => {}
        }
    }
    let db = ctx.env.d1("DB")?;
    let readings = db::list_private_lesson_readings(
        &db,
        course_id.as_deref(),
        episode,
        section_kind.as_deref(),
    )
    .await?;
    let progress = db::list_content_progress(&db).await.unwrap_or_default();
    let reviewed_ids: HashSet<String> = progress
        .iter()
        .filter(|row| {
            row.content_type == "reading" && matches!(row.status.as_str(), "reviewed" | "completed")
        })
        .map(|row| row.content_id.clone())
        .collect();
    let enriched: Vec<serde_json::Value> = readings
        .into_iter()
        .map(|reading| {
            let reviewed = reviewed_ids.contains(&reading.id)
                || reviewed_ids.iter().any(|id| {
                    id.strip_prefix(&reading.id)
                        .is_some_and(|rest| rest.starts_with(':'))
                });
            json!({
                "id": reading.id,
                "cefr_band": reading.cefr_band,
                "qc_level": reading.qc_level,
                "course_id": reading.course_id,
                "episode": reading.episode,
                "section_kind": reading.section_kind,
                "order_in_episode": reading.order_in_episode,
                "title": reading.title,
                "body_fr": reading.body_fr,
                "audio_clip_id": reading.audio_clip_id,
                "source_ref": reading.source_ref,
                "updated_at": reading.updated_at,
                "reviewed": reviewed,
            })
        })
        .collect();
    Response::from_json(&json!({ "readings": enriched }))
}

#[derive(Deserialize)]
struct FeedbackBody {
    surface: String,
    category: String,
    comment: String,
    set_id: Option<String>,
    skill_id: Option<String>,
    exercise_id: Option<String>,
    clip_id: Option<String>,
    audio_path: Option<String>,
    position_ms: Option<u32>,
}

pub async fn handle_feedback(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    const LIMIT: usize = 2 * 1024 * 1024;
    if req
        .headers()
        .get("Content-Length")?
        .and_then(|s| s.parse::<usize>().ok())
        .is_some_and(|n| n > LIMIT + 16384)
    {
        return Response::error("Feedback too large", 413);
    }
    let (body, screenshot) = if req
        .headers()
        .get("Content-Type")?
        .is_some_and(|t| t.starts_with("multipart/form-data"))
    {
        let Ok(form) = req.form_data().await else {
            return Response::error("Invalid feedback", 400);
        };
        let Some(worker::FormEntry::File(file)) = form.get("screenshot") else {
            return Response::error("Missing screenshot", 400);
        };
        if file.size() > LIMIT {
            return Response::error("Screenshot too large", 413);
        }
        let bytes = file.bytes().await?;
        if !bytes.starts_with(&[0xff, 0xd8, 0xff]) || !bytes.ends_with(&[0xff, 0xd9]) {
            return Response::error("Expected a JPEG screenshot", 400);
        }
        (form.get_field("note").unwrap_or_default(), Some(bytes))
    } else {
        (req.text().await?, None)
    };
    let Ok(note) = serde_json::from_str::<FeedbackBody>(&body) else {
        return Response::error("Invalid feedback", 400);
    };
    let comment = note.comment.trim();
    if body.len() > 8192
        || (comment.is_empty() && screenshot.is_none())
        || comment.chars().count() > 1000
        || note.surface.is_empty()
        || note.surface.len() > 100
        || !matches!(
            note.category.as_str(),
            "audio" | "grading" | "content" | "interface" | "other"
        )
        || note
            .audio_path
            .as_deref()
            .is_some_and(|s| !s.starts_with('/') || s.contains(['?', '#']))
    {
        return Response::error("Invalid feedback", 400);
    }
    let id = oauth::random_base64url(16)?;
    let key = screenshot.as_ref().map(|_| format!("feedback/{id}.jpg"));
    let insert = ctx.env.d1("DB")?.prepare(
        "INSERT INTO learner_feedback (id,created_at,surface,category,comment,set_id,skill_id,exercise_id,clip_id,audio_path,position_ms,screenshot_key) VALUES (?,?,?,?,?,?,?,?,?,?,?,?)"
    ).bind(&[
        db::js_str(&id),
        db::js_str(&Utc::now().to_rfc3339()),
        db::js_str(&note.surface),
        db::js_str(&note.category),
        db::js_str(comment),
        db::js_opt_str(note.set_id.as_deref()),
        db::js_opt_str(note.skill_id.as_deref()),
        db::js_opt_str(note.exercise_id.as_deref()),
        db::js_opt_str(note.clip_id.as_deref()),
        db::js_opt_str(note.audio_path.as_deref()),
        db::js_opt_i64(note.position_ms.map(i64::from)),
        db::js_opt_str(key.as_deref()),
    ])?;
    if let (Some(path), Some(bytes)) = (&key, screenshot) {
        ctx.env
            .bucket("CLIPS")?
            .put(path, bytes)
            .http_metadata(HttpMetadata {
                content_type: Some("image/jpeg".into()),
                ..Default::default()
            })
            .execute()
            .await?;
    }
    if let Err(err) = insert.run().await {
        if let Some(path) = key {
            ctx.env.bucket("CLIPS")?.delete(path).await?;
        }
        return Err(err);
    }
    Response::from_json(&json!({ "id": id }))
}

#[derive(Deserialize)]
struct LogMediaBody {
    platform: String,
    title: String,
    url: String,
    qc_level: QcLevel,
    csps_level: Option<CspsLevel>,
    minutes_spent: u32,
    #[serde(default)]
    double_listen_done: bool,
    notes: Option<String>,
}

pub async fn handle_log_media(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: LogMediaBody = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid media log payload: {e}"), 400),
    };
    let log = ExternalMediaLog {
        id: format!("med_{}", oauth::random_base64url(10)?),
        platform: payload.platform,
        title: payload.title,
        url: payload.url,
        qc_level: payload.qc_level,
        csps_level: payload.csps_level,
        minutes_spent: payload.minutes_spent,
        double_listen_done: payload.double_listen_done,
        notes: payload.notes,
        created_at: Utc::now(),
    };
    let db = ctx.env.d1("DB")?;
    db::insert_external_media_log(&db, &log).await?;
    Response::from_json(&log)
}
