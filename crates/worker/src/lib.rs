mod db;
mod immersion;
mod ingest;
mod learning_path;
mod mcp;
mod oauth;
mod player;
mod practice;
mod registry_practice;
mod source_practice;

use serde_json::json;
use worker::{event, Context, Env, Headers, Method, Request, Response, Result, Router};

pub(crate) fn unauthorized() -> Result<Response> {
    Ok(Response::from_json(&json!({ "error": "Unauthorized" }))?.with_status(401))
}

fn apply_cors(resp: Response) -> Result<Response> {
    let status = resp.status_code();
    let headers = Headers::new();
    for (k, v) in resp.headers().entries() {
        let _ = headers.append(&k, &v);
    }
    headers.set("Access-Control-Allow-Origin", "*")?;
    headers.set(
        "Access-Control-Allow-Methods",
        "GET, POST, PUT, DELETE, HEAD, OPTIONS",
    )?;
    headers.set(
        "Access-Control-Allow-Headers",
        "Authorization, Content-Type, Accept, Mcp-Session-Id, MCP-Protocol-Version",
    )?;
    headers.set("Access-Control-Expose-Headers", "WWW-Authenticate")?;
    let (_, body) = resp.into_parts();
    Ok(Response::from_body(body)?
        .with_status(status)
        .with_headers(headers))
}

#[event(fetch)]
pub async fn main(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    if req.method() == Method::Options {
        let headers = Headers::new();
        let resp = Response::empty()?.with_status(204).with_headers(headers);
        return apply_cors(resp);
    }

    let router = Router::new()
        // OAuth 2.1 + PKCE + DCR + Discovery
        .get_async(
            "/.well-known/oauth-protected-resource",
            oauth::handle_protected_resource,
        )
        .get_async(
            "/.well-known/oauth-protected-resource/mcp",
            oauth::handle_protected_resource,
        )
        .get_async(
            "/.well-known/oauth-authorization-server",
            oauth::handle_auth_server_metadata,
        )
        .post_async("/oauth/register", oauth::handle_register)
        .get_async("/oauth/authorize", oauth::handle_authorize_get)
        .post_async("/oauth/authorize", oauth::handle_authorize_post)
        .post_async("/oauth/token", oauth::handle_token)
        // Streamable HTTP Remote MCP
        .post_async("/mcp", mcp::handle_mcp_post)
        .get("/mcp", mcp::handle_mcp_get)
        .delete("/mcp", mcp::handle_mcp_delete)
        // Ingest & Sync API (Bearer INGEST_API_KEY)
        .get_async("/api/ingest/state", ingest::handle_get_state)
        .put_async("/api/ingest/clips/:clip_id", ingest::handle_put_clip)
        .post_async("/api/ingest/episodes", ingest::handle_post_episodes)
        .put_async("/api/ingest/daily-plan", ingest::handle_put_daily_plan)
        .put_async("/api/ingest/fsrs-weights", ingest::handle_put_fsrs_weights)
        .post_async("/api/ingest/seed", ingest::handle_post_seed)
        .post_async("/api/ingest/prune", ingest::handle_post_prune)
        .post_async("/api/ingest/curriculum", ingest::handle_post_curriculum)
        .put_async(
            "/api/ingest/private-practice",
            ingest::handle_put_private_practice,
        )
        .post_async(
            "/api/ingest/lesson-readings",
            ingest::handle_ingest_lesson_readings,
        )
        // Curriculum, Margin Mode, Speaking Sprints & Tutor Diff API
        .get_async("/api/curriculum/next-chunks", player::handle_next_chunks)
        .put_async(
            "/api/curriculum/profile-band",
            player::handle_update_profile_band,
        )
        .get_async("/api/curriculum/map", player::handle_curriculum_map)
        .get_async("/api/curriculum/sequence/:id", player::handle_get_sequence)
        .post_async("/api/curriculum/attempt", player::handle_submit_attempt)
        .post_async(
            "/api/curriculum/promote-answer",
            player::handle_promote_answer,
        )
        .get_async("/api/missed-phrases", player::handle_list_missed_phrases)
        .post_async("/api/missed-phrases", player::handle_create_missed_phrase)
        .post_async(
            "/api/missed-phrases/:id/review",
            player::handle_review_missed_phrase,
        )
        .get_async(
            "/api/speaking-attempts",
            player::handle_list_speaking_attempts,
        )
        .post_async(
            "/api/speaking-attempts",
            player::handle_create_speaking_attempt,
        )
        .put_async(
            "/api/speaking-attempts/:id",
            player::handle_update_speaking_attempt,
        )
        .put_async(
            "/api/speaking-attempts/:id/audio",
            player::handle_put_speaking_audio,
        )
        .get_async(
            "/api/speaking-attempts/:id/audio",
            player::handle_get_speaking_audio,
        )
        .get_async("/api/tutor-diff", player::handle_tutor_diff)
        .get_async("/api/speaking-notes", player::handle_tutor_diff)
        .get_async("/api/lessons/readings", player::handle_list_lesson_readings)
        .get_async("/api/lessons/magazine/:page", player::handle_magazine_page)
        .get_async("/api/lessons/workbook/:page", player::handle_magazine_page)
        .put_async(
            "/api/ingest/workbook/:page",
            ingest::handle_put_magazine_page,
        )
        .put_async(
            "/api/ingest/magazine/:page",
            ingest::handle_put_magazine_page,
        )
        .get_async("/api/podcasts/clips", player::handle_list_immersion_clips)
        .get_async("/api/podcasts/drill", player::handle_get_podcast_drill)
        .post_async(
            "/api/podcasts/drill/present",
            player::handle_present_podcast_drill,
        )
        .post_async(
            "/api/podcasts/drill/check",
            player::handle_check_podcast_drill,
        )
        .post_async(
            "/api/podcasts/comprehension",
            player::handle_get_podcast_comprehension,
        )
        .post_async(
            "/api/podcasts/comprehension/review",
            player::handle_review_podcast_comprehension,
        )
        .post_async("/api/glossary/define", practice::handle_glossary_define)
        .get_async("/api/gaps-review", player::handle_gaps_review)
        .post_async(
            "/api/gaps-review/resolve",
            player::handle_resolve_gaps_review,
        )
        .post_async("/api/media-log", player::handle_log_media)
        .get_async("/api/immersion/summary", immersion::handle_summary)
        .post_async("/api/immersion/log", immersion::handle_quick_log)
        .get_async(
            "/api/immersion/spotify/connect",
            immersion::handle_spotify_connect,
        )
        .get_async(
            "/api/immersion/spotify/callback",
            immersion::handle_spotify_callback,
        )
        .post_async(
            "/api/immersion/spotify/sync",
            immersion::handle_spotify_sync,
        )
        .post_async(
            "/api/immersion/spotify/disconnect",
            immersion::handle_spotify_disconnect,
        )
        // Effortless Active Practice Engine (Par ici A2 Ep. 1-4 + Francium)
        .post_async("/api/feedback", player::handle_feedback)
        .get_async("/api/practice/home", practice::handle_practice_home)
        .get_async("/api/practice/source", source_practice::present)
        .post_async("/api/practice/source/check", source_practice::check)
        .get_async("/api/practice/source/audio/:digest", source_practice::audio)
        .get_async("/api/verified/next", registry_practice::handle_next)
        .post_async("/api/verified/check", registry_practice::handle_check)
        .get_async(
            "/api/verified/shadowing",
            registry_practice::handle_shadowing_list,
        )
        .post_async(
            "/api/verified/shadowing/log",
            registry_practice::handle_shadowing_log,
        )
        .get_async("/api/verified/audio/:key", registry_practice::handle_audio)
        .get_async(
            "/api/verified/notes",
            registry_practice::handle_reference_notes,
        )
        .post_async("/api/practice/start", practice::handle_practice_start)
        .post_async("/api/practice/assist", practice::handle_practice_assist)
        .post_async("/api/practice/check", practice::handle_practice_check)
        .post_async("/api/practice/advance", practice::handle_practice_advance)
        .post_async("/api/practice/observe", practice::handle_practice_observe)
        .post_async("/api/practice/chat", practice::handle_practice_chat)
        .post_async(
            "/api/practice/own-sentence",
            practice::handle_check_own_sentence,
        )
        .post_async("/api/help/chat", practice::handle_help_chat)
        .post_async(
            "/api/content/progress",
            learning_path::handle_content_progress,
        )
        .post_async(
            "/api/recall/content/present",
            learning_path::handle_content_recall_present,
        )
        .post_async(
            "/api/recall/content/check",
            learning_path::handle_content_recall_check,
        )
        .post_async(
            "/api/content/source-read",
            learning_path::handle_content_source_read,
        )
        .post_async(
            "/api/practice/skill/:skill_id/skip",
            practice::handle_practice_skip,
        )
        .get_async("/audio/practice/:filename", practice::handle_practice_audio)
        // Web App static assets & Player API
        .get_async("/", player::handle_player_page)
        .get_async("/player", player::handle_player_page)
        .get_async("/player/", player::handle_player_page)
        .get_async("/styles.css", player::handle_static_asset)
        .get_async("/app/*path", player::handle_static_asset)
        .post_async("/api/player/login", oauth::handle_player_login)
        .post_async("/api/player/logout", oauth::handle_player_logout)
        .get_async("/api/player/daily", player::handle_player_daily)
        .get_async("/api/player/audio/:clip_id", player::handle_player_audio)
        .head_async(
            "/api/player/audio/:clip_id",
            player::handle_player_audio_head,
        )
        .post_async("/api/player/outcome", player::handle_player_outcome)
        .get_async("/health", |_, _| async {
            Response::from_json(&json!({ "status": "ok" }))
        });

    match router.run(req, env).await {
        Ok(resp) => apply_cors(resp),
        Err(err) => {
            worker::console_error!("Worker error: {err}");
            let resp = Response::from_json(&json!({
                "error": "internal_server_error"
            }))?
            .with_status(500);
            apply_cors(resp)
        }
    }
}
