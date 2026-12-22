use crate::{
    db::{self, js_i64, js_str},
    oauth, unauthorized,
};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use tutor_core::{
    fsrs::FsrsWeights,
    models::ContentGap,
    practice::source::{compare, Selection, Submission},
    taxonomy::SkillModality,
};
use worker::{Headers, Request, Response, Result, RouteContext};

pub async fn present(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let Ok(q) = req.query::<Selection>() else {
        return Response::error("Invalid selection", 400);
    };
    if !matches!(q.policy.as_str(), "originals" | "reviewed" | "matched")
        || !matches!(q.audio.as_str(), "human" | "attributed" | "any")
        || !matches!(q.mode.as_str(), "dictation" | "cloze")
    {
        return Response::error("Invalid selection", 400);
    }
    let db = ctx.env.d1("DB")?;
    let now = Utc::now();
    let row = db
        .prepare(
            "SELECT id,mode,version,release_id,origin,audio_origin,audio_sha256,attempts,due,
        json_extract(payload,'$.before') AS prefix,json_extract(payload,'$.after') AS suffix,
        json_extract(payload,'$.credit') AS credit,json_extract(payload,'$.speaker_url') AS speaker_url
        FROM current_source_cards WHERE qc_level=?1 AND mode=?2
        AND (origin='human_original' OR (?3='reviewed' AND origin='reviewed_adaptation')
             OR (?3='matched' AND origin='source_matched'))
        AND (?4='any' OR audio_origin='human' OR (?4='attributed' AND audio_origin='attributed'))
        ORDER BY CASE WHEN due<=?5 THEN 0 WHEN due IS NULL THEN 1 ELSE 2 END,due,id LIMIT 1",
        )
        .bind(&[
            js_str(q.qc_level.as_str()),
            js_str(&q.mode),
            js_str(&q.policy),
            js_str(&q.audio),
            js_i64(now.timestamp()),
        ])?
        .first::<Value>(None)
        .await?;
    let Some(row) = row else {
        let active = db
            .prepare("SELECT release_id FROM source_active")
            .first::<Value>(None)
            .await?
            .is_some();
        let gap = ContentGap {
            id: format!("source:{}:{}:{}:{}", q.qc_level, q.mode, q.policy, q.audio),
            missing_competency: format!("Source practice: {}", q.mode),
            qc_level: q.qc_level,
            skill_modality: if q.mode == "dictation" {
                SkillModality::CO
            } else {
                SkillModality::PE
            },
            suggested_human_source: "Francium or a licensed recording with its transcript".into(),
            reason: "No published pair meets the selected text and voice requirements.".into(),
            resolved: false,
            created_at: now,
        };
        return Response::from_json(
            &json!({"ready":false,"reason":if active{"gap"}else{"unpublished"},"content_gap":gap}),
        );
    };
    if let Some(due) = row["due"].as_i64().filter(|t| *t > now.timestamp()) {
        return Response::from_json(
            &json!({"ready":false,"reason":"caught_up","next_due_at":DateTime::from_timestamp(due,0)}),
        );
    }
    Response::from_json(&json!({"ready":true,"card":{
        "id":row["id"],"mode":row["mode"],"version":row["version"],"release_id":row["release_id"],
        "origin":row["origin"],"audio_origin":row["audio_origin"],"source_label":"Tatoeba",
        "credit":row["credit"],"speaker_url":row["speaker_url"],
        "audio_url":format!("/api/practice/source/audio/{}",row["audio_sha256"].as_str().unwrap_or_default()),
        "before":row["prefix"],"after":row["suffix"],"attempts":row["attempts"]
    }}))
}

pub async fn check(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let Ok(s) = req.json::<Submission>().await else {
        return Response::error("Invalid submission", 400);
    };
    if s.answer.len() > 4096 {
        return Response::error("Answer too long", 413);
    }
    let db = ctx.env.d1("DB")?;
    let now = Utc::now();
    let guard="FROM current_source_cards WHERE id=?1 AND mode=?2 AND release_id=?3 AND version=?4 AND attempts=?5 AND (due IS NULL OR due<=?6)";
    let mut params = vec![
        js_str(&s.id),
        js_str(&s.mode),
        js_str(&s.release_id),
        js_str(&s.version),
        js_i64(s.attempts.into()),
        js_i64(now.timestamp()),
    ];
    let stale = || Response::from_json(&json!({"error":"stale"})).map(|r| r.with_status(409));
    let Some(row) = db
        .prepare(format!("SELECT payload,transition_json {guard}"))
        .bind(&params)?
        .first::<Value>(None)
        .await?
    else {
        return stale();
    };
    let payload: Value = serde_json::from_str(row["payload"].as_str().unwrap_or_default())?;
    let Some(target) = payload["target"].as_str() else {
        return Response::error("Missing transcript", 500);
    };
    let previous = row["transition_json"]
        .as_str()
        .map(serde_json::from_str)
        .transpose()?;
    let profile = db::get_profile(&db).await?;
    let weights = FsrsWeights::from_json_opt(
        profile
            .as_ref()
            .and_then(|p| p.fsrs_weights_json.as_deref()),
    );
    let (matched, next) = compare(target, &s.answer, previous.as_ref(), &weights, now);
    params.extend([
        js_i64(matched.into()),
        js_i64(next.next_review_at.timestamp()),
        js_str(&serde_json::to_string(&next)?),
        js_i64(s.answer.trim().is_empty().into()),
    ]);
    // Repeat the read guard inside the write, including the active release and attempt number.
    let result = db.prepare(format!(
        "INSERT INTO source_attempts(id,mode,attempt,release_id,version,matched,due,transition_json,revealed)
         SELECT id,mode,attempts+1,release_id,version,?7,?8,?9,?10 {guard}"
    )).bind(&params)?.run().await?;
    if result.meta()?.and_then(|m| m.changes) != Some(1) {
        return stale();
    }
    Response::from_json(
        &json!({"matched":matched,"expected":payload["text"],"source_url":payload["source_url"],"credit":payload["credit"],"next_due_at":next.next_review_at}),
    )
}

pub async fn audio(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let Some(hash) = ctx
        .param("digest")
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    else {
        return Response::error("Invalid digest", 400);
    };
    let Some(obj) = ctx
        .env
        .bucket("CLIPS")?
        .get(format!("source/{hash}.mp3"))
        .execute()
        .await?
    else {
        return Response::error("Missing recording", 404);
    };
    let Some(body) = obj.body() else {
        return Response::error("Missing recording", 500);
    };
    let headers = Headers::new();
    headers.set("Content-Type", "audio/mpeg")?;
    headers.set("Cache-Control", "private, max-age=86400, immutable")?;
    Ok(Response::from_body(body.response_body()?)?.with_headers(headers))
}
