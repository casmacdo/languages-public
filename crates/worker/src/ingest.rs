use crate::{db, oauth};
use chrono::Utc;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashSet;
use tutor_core::models::{
    clip_r2_key, CurriculumIngestBatch, DailyPlanPutRequest, FsrsWeightsPutRequest,
    IngestEpisodeRequest, IngestEpisodeResponse, Provenance, PruneRequest, PruneResponse,
    SeedPayload, SeedResponse,
};
use tutor_core::practice::{PracticeEpisode, PracticeSkill, TaskType};
use tutor_core::provenance::validate_human_provenance;
use tutor_core::taxonomy::{Authorship, DistributionScope};
use worker::{HttpMetadata, Request, Response, Result, RouteContext};

const MAX_CLIP_UPLOAD_BYTES: usize = 4 * 1024 * 1024; // 4 MB safety cap

fn unauthorized() -> Result<Response> {
    Ok(Response::from_json(&json!({ "error": "Unauthorized" }))?.with_status(401))
}

pub fn is_valid_clip_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

pub async fn handle_get_state(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if !oauth::authenticate_ingest(&req, &ctx.env).await? {
        return unauthorized();
    }
    let db = ctx.env.d1("DB")?;
    let state = db::load_ingest_state(&db, Utc::now()).await?;
    Response::from_json(&state)
}

pub(crate) fn lesson_asset(
    page: Option<&String>,
    workbook: bool,
) -> Option<(String, &'static str)> {
    if workbook {
        let name = page?;
        let valid = if let Some(sa) = name.strip_prefix("sa") {
            (1..=10).contains(&sa.parse::<u8>().ok()?)
        } else {
            (18..=321).contains(&name.parse::<u16>().ok()?)
        };
        return valid.then(|| {
            (
                format!("sofad/cxn2/workbook/{name}.json"),
                "application/json",
            )
        });
    }
    let number = page?.parse::<u8>().ok()?;
    (1..=53)
        .contains(&number)
        .then(|| (format!("sofad/cxn2/magazine/{number}.jpg"), "image/jpeg"))
}

pub async fn handle_put_magazine_page(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if !oauth::authenticate_ingest(&req, &ctx.env).await? {
        return unauthorized();
    }
    let workbook = req.path().starts_with("/api/ingest/workbook/");
    let Some((key, _)) = lesson_asset(ctx.param("page"), workbook) else {
        return Response::error("Invalid page", 400);
    };
    let bytes = req.bytes().await?;
    if bytes.len() > 2_000_000
        || if workbook {
            !bytes.starts_with(b"{")
        } else {
            !bytes.starts_with(&[0xff, 0xd8, 0xff])
        }
    {
        return Response::error("Invalid lesson asset", 400);
    }
    let Some(object) = ctx.env.bucket("CLIPS")?.put(&key, bytes).execute().await? else {
        return Response::error("Lesson asset not stored", 500);
    };
    Response::from_json(&json!({"uploaded": true, "etag": object.etag()}))
}

pub async fn handle_put_clip(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if !oauth::authenticate_ingest(&req, &ctx.env).await? {
        return unauthorized();
    }
    let Some(clip_id) = ctx.param("clip_id").cloned() else {
        return Response::error("Missing clip_id", 400);
    };
    if !is_valid_clip_id(&clip_id) {
        return Response::error("Invalid clip_id", 400);
    }

    let bytes = req.bytes().await?;
    if bytes.is_empty() {
        return Response::error("Empty clip body", 400);
    }
    if bytes.len() > MAX_CLIP_UPLOAD_BYTES {
        return Response::error("Clip exceeds maximum allowed size", 413);
    }

    let r2_key = clip_r2_key(&clip_id);
    let byte_size = bytes.len() as u64;
    let bucket = ctx.env.bucket("CLIPS")?;
    bucket
        .put(&r2_key, bytes)
        .http_metadata(HttpMetadata {
            content_type: Some("audio/ogg".to_string()),
            cache_control: Some("public, max-age=31536000, immutable".to_string()),
            ..Default::default()
        })
        .execute()
        .await?;

    Response::from_json(&json!({
        "clip_id": clip_id,
        "r2_audio_key": r2_key,
        "byte_size": byte_size
    }))
}

pub async fn handle_post_episodes(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if !oauth::authenticate_ingest(&req, &ctx.env).await? {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: IngestEpisodeRequest = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid episode payload: {e}"), 400),
    };

    let clip_prov = Provenance {
        authorship: Authorship::ExternalHuman,
        source_ref: format!("{} ({})", payload.source.title, payload.source.guid),
        source_url: payload.source.source_url.clone(),
        license: "External Broadcast / Podcast Stream".to_string(),
        attribution: payload.source.title.clone(),
        checksum_sha256: None,
        distribution_scope: DistributionScope::ExternalLink,
    };
    for clip in &payload.clips {
        if clip.id.starts_with("sofad_cxn2_") && clip.transcript.starts_with("[STT Whisper ") {
            return Response::error("SOFAD machine transcripts belong in the review queue", 400);
        }
        if let Err(e) = validate_human_provenance(&clip.transcript, &clip_prov) {
            return Response::error(
                format!("Provenance rejected for clip {}: {e}", clip.id),
                400,
            );
        }
    }

    let db = ctx.env.d1("DB")?;
    db::upsert_episode_batch(&db, &payload.source, &payload.clips, &payload.clip_items).await?;

    Response::from_json(&IngestEpisodeResponse {
        source_id: payload.source.id,
        clips_upserted: payload.clips.len(),
        links_upserted: payload.clip_items.len(),
    })
}

pub async fn handle_put_daily_plan(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if !oauth::authenticate_ingest(&req, &ctx.env).await? {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: DailyPlanPutRequest = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid daily plan payload: {e}"), 400),
    };
    if payload.plan_date.len() != 10 {
        return Response::error("plan_date must be YYYY-MM-DD", 400);
    }
    let db = ctx.env.d1("DB")?;
    db::upsert_daily_plan(
        &db,
        &payload.plan_date,
        &payload.plan_json,
        payload.generated_at,
    )
    .await?;
    Response::from_json(&json!({
        "plan_date": payload.plan_date,
        "staged": true
    }))
}

pub async fn handle_put_fsrs_weights(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if !oauth::authenticate_ingest(&req, &ctx.env).await? {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: FsrsWeightsPutRequest = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid weights payload: {e}"), 400),
    };
    if payload.weights.len() != 21 || !payload.weights.iter().all(|w| w.is_finite()) {
        return Response::error("weights must contain exactly 21 finite floats", 400);
    }
    let weights_json = serde_json::to_string(&payload.weights)
        .map_err(|e| worker::Error::RustError(e.to_string()))?;
    let db = ctx.env.d1("DB")?;
    db::update_fsrs_weights(&db, &weights_json, Utc::now()).await?;
    Response::from_json(&json!({
        "updated": true,
        "count": payload.weights.len()
    }))
}

pub async fn handle_post_seed(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if !oauth::authenticate_ingest(&req, &ctx.env).await? {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: SeedPayload = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid seed payload: {e}"), 400),
    };
    let db = ctx.env.d1("DB")?;
    db::upsert_profile(&db, &payload.profile).await?;
    db::upsert_items(&db, &payload.items).await?;
    for feed in &payload.feeds {
        db::upsert_feed(&db, feed).await?;
    }

    Response::from_json(&SeedResponse {
        items_upserted: payload.items.len(),
        feeds_upserted: payload.feeds.len(),
    })
}

pub async fn handle_post_prune(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if !oauth::authenticate_ingest(&req, &ctx.env).await? {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: PruneRequest = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid prune payload: {e}"), 400),
    };
    for cid in &payload.clip_ids {
        if !is_valid_clip_id(cid) {
            return Response::error(format!("Invalid clip_id: {cid}"), 400);
        }
    }

    let bucket = ctx.env.bucket("CLIPS")?;
    for chunk in payload.clip_ids.chunks(500) {
        let keys: Vec<String> = chunk.iter().map(|cid| clip_r2_key(cid)).collect();
        if !keys.is_empty() {
            bucket.delete_multiple(keys).await?;
        }
    }

    let db = ctx.env.d1("DB")?;
    let freed_bytes = db::delete_clips(&db, &payload.clip_ids).await?;
    Response::from_json(&PruneResponse {
        deleted_count: payload.clip_ids.len(),
        freed_bytes,
    })
}

pub async fn handle_post_curriculum(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if !oauth::authenticate_ingest(&req, &ctx.env).await? {
        return unauthorized();
    }
    let body = req.text().await?;
    let batch: CurriculumIngestBatch = match serde_json::from_str(&body) {
        Ok(b) => b,
        Err(e) => return Response::error(format!("Invalid curriculum batch: {e}"), 400),
    };
    let db = ctx.env.d1("DB")?;
    if let Err(e) = db::upsert_curriculum_batch(&db, &batch, Utc::now()).await {
        return Response::error(format!("Curriculum provenance/DB error: {e}"), 400);
    }
    Response::from_json(&json!({
        "nodes_upserted": batch.nodes.len(),
        "sequences_upserted": batch.sequences.len(),
        "task_items_upserted": batch.task_items.len(),
        "verified_answers_upserted": batch.verified_answers.len(),
        "content_gaps_upserted": batch.content_gaps.len(),
        "parse_review_entries_upserted": batch.parse_review_entries.len()
    }))
}

#[derive(Deserialize)]
pub struct PrivatePracticePackPutRequest {
    pack_id: String,
    title: String,
    episodes: Vec<PracticeEpisode>,
    skills: Vec<PracticeSkill>,
}

pub async fn handle_put_private_practice(
    mut req: Request,
    ctx: RouteContext<()>,
) -> Result<Response> {
    if !oauth::authenticate_ingest(&req, &ctx.env).await? {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: PrivatePracticePackPutRequest = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid private practice payload: {e}"), 400),
    };
    if payload.pack_id.trim().is_empty() || payload.title.trim().is_empty() {
        return Response::error("pack_id and title must be non-empty", 400);
    }

    let mut ep_keys = HashSet::new();
    for ep in &payload.episodes {
        if !ep_keys.insert((ep.cefr_band, ep.episode)) {
            return Response::error(
                format!("Duplicate episode ({:?}, {})", ep.cefr_band, ep.episode),
                400,
            );
        }
    }

    let mut skill_ids = HashSet::new();
    let mut total_exercises = 0usize;
    for sk in &payload.skills {
        if !skill_ids.insert(sk.id.as_str()) {
            return Response::error(format!("Duplicate skill_id: {}", sk.id), 400);
        }
        if sk.exercises.len() < 10 {
            return Response::error(format!("Skill {} must have >= 10 exercises", sk.id), 400);
        }
        let challenge_count = sk
            .exercises
            .iter()
            .filter(|e| {
                e.effective_task_type() == TaskType::IndependentSentence
                    || (sk.id.starts_with("sofad_cxn2_")
                        && e.effective_feature_tag() == "dictation"
                        && e.prompt_audio.is_some())
            })
            .count();
        if challenge_count < 2 {
            return Response::error(
                format!(
                    "Skill {} needs two sentence prompts or SOFAD dictations",
                    sk.id
                ),
                400,
            );
        }
        total_exercises += sk.exercises.len();
    }

    let episodes_json = serde_json::to_string(&payload.episodes)
        .map_err(|e| worker::Error::RustError(e.to_string()))?;
    let skills_json = serde_json::to_string(&payload.skills)
        .map_err(|e| worker::Error::RustError(e.to_string()))?;

    let db = ctx.env.d1("DB")?;
    db::upsert_private_practice_pack(
        &db,
        payload.pack_id.trim(),
        payload.title.trim(),
        &episodes_json,
        &skills_json,
        Utc::now(),
    )
    .await?;

    Response::from_json(&json!({
        "pack_id": payload.pack_id,
        "episodes_upserted": payload.episodes.len(),
        "skills_upserted": payload.skills.len(),
        "exercises_upserted": total_exercises
    }))
}

#[derive(Deserialize)]
struct IngestLessonReadingsPayload {
    readings: Vec<db::PrivateLessonReadingRow>,
}

pub async fn handle_ingest_lesson_readings(
    mut req: Request,
    ctx: RouteContext<()>,
) -> Result<Response> {
    if !oauth::authenticate_ingest(&req, &ctx.env).await? {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: IngestLessonReadingsPayload = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid lesson readings payload: {e}"), 400),
    };
    if payload.readings.is_empty() {
        return Response::error("readings must not be empty", 400);
    }
    let db = ctx.env.d1("DB")?;
    let upserted = db::upsert_private_lesson_readings(&db, &payload.readings, Utc::now()).await?;
    Response::from_json(&json!({
        "readings_upserted": upserted
    }))
}
