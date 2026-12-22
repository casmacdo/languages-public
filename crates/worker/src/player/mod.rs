use crate::{db, ingest, oauth, unauthorized};
use chrono::Utc;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashSet;
use tutor_core::fsrs::{
    map_flags_to_grade, review_card, CardState, FsrsGrade, FsrsWeights, MemoryState,
};
use tutor_core::grader::{
    build_learner_view, evaluate_model_compared, grade_fixed_answer, promote_tutor_verified_answer,
};
use tutor_core::models::{
    clip_r2_key, CommunicativeRubric, ExternalMediaLog, LogTurnItemUpdate, MediaClip, MissedPhrase,
    Modality, PlayerDailyClip, PlayerDailyResponse, PlayerOutcomeRequest, PlayerOutcomeResponse,
    PlayerTargetItem, Provenance, SpeakingAttempt, SpeakingSprintRound, TaskAttempt, TurnLog,
    UserProgress, WordTimestamp,
};
use tutor_core::planner::{
    advance_oral_schedule, build_daily_plan, render_tutor_diff_markdown, DailyPlan,
};
use tutor_core::practice::podcast_drill::PodcastListeningDrill;
use tutor_core::taxonomy::{
    Authorship, CspsLevel, DistributionScope, QcLevel, ScoringMode, TrackMode,
};
use worker::{D1Database, Headers, HttpMetadata, Range, Request, Response, Result, RouteContext};

pub async fn handle_player_page(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let assets = ctx.env.assets("ASSETS")?;
    let mut url = req.url()?;
    url.set_path("/index.html");
    url.set_query(None);
    assets.fetch(url.as_str(), None).await
}

/// Serves allowlisted zero-build frontend static assets (`/styles.css` and `/app/*.js`)
/// from the Cloudflare Static Assets binding without exposing arbitrary paths.
pub async fn handle_static_asset(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let mut url = req.url()?;
    let path = url.path().to_string();
    let allowed = path == "/styles.css"
        || path.strip_prefix("/app/").is_some_and(|name| {
            !name.is_empty()
                && !name.contains('/')
                && !name.contains("..")
                && name.ends_with(".js")
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        });
    if !allowed {
        return Response::error("Not found", 404);
    }
    let assets = ctx.env.assets("ASSETS")?;
    url.set_query(None);
    assets.fetch(url.as_str(), None).await
}

mod audio;
mod curriculum;
mod misc;
mod podcasts;
mod speaking_phrases;

pub use audio::*;
pub use curriculum::*;
pub use misc::*;
pub use podcasts::*;
pub use speaking_phrases::*;
