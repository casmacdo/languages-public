//! French listening & Spotify immersion endpoints for the Cloudflare Worker.
//!
//! Keeps Worker CPU < 10 ms:
//! - `/api/immersion/summary`: single D1 read + pure `tutor_core::immersion` summary.
//! - `/api/immersion/log`: quick 1-tap listening log into `external_media_logs`.
//! - `/api/immersion/spotify/{connect,callback,sync,disconnect}`: full OAuth2 +
//!   French podcast/episode sync ready the moment `SPOTIFY_CLIENT_ID` and
//!   `SPOTIFY_CLIENT_SECRET` are added via `wrangler secret put`.

use crate::{db, oauth};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use tutor_core::immersion::{
    filter_french_spotify_plays, summarize_immersion, ImmersionSummary, SpotifyPlayItem,
    SpotifyStatusSnapshot,
};
use tutor_core::models::ExternalMediaLog;
use tutor_core::taxonomy::QcLevel;
use worker::{
    D1Database, Env, Fetch, Headers, Method, Request, RequestInit, Response, Result, RouteContext,
};

const SPOTIFY_AUTHORIZE_URL: &str = "https://accounts.spotify.com/authorize";
const SPOTIFY_TOKEN_URL: &str = "https://accounts.spotify.com/api/token";
const SPOTIFY_SCOPES: &str =
    "user-read-recently-played user-read-playback-position user-library-read";
const STATE_COOKIE: &str = "spotify_oauth_state";

#[derive(Deserialize)]
struct ExternalMediaRow {
    id: String,
    platform: String,
    title: String,
    url: String,
    qc_level: String,
    minutes_spent: i64,
    double_listen_done: i64,
    notes: Option<String>,
    created_at: String,
}

#[derive(Deserialize)]
struct SpotifyConnRow {
    refresh_token: String,
    access_token: String,
    expires_at: String,
    account_label: String,
    tracked_show_ids_json: String,
    last_sync_at: Option<String>,
}

fn spotify_creds(env: &Env) -> Option<(String, String)> {
    let cid = env.secret("SPOTIFY_CLIENT_ID").ok()?.to_string();
    let sec = env.secret("SPOTIFY_CLIENT_SECRET").ok()?.to_string();
    if cid.trim().is_empty() || sec.trim().is_empty() {
        return None;
    }
    Some((cid.trim().to_string(), sec.trim().to_string()))
}

fn unauthorized() -> Result<Response> {
    Response::error("Unauthorized", 401)
}

async fn load_recent_media_logs(
    db: &D1Database,
    now: DateTime<Utc>,
) -> Result<Vec<ExternalMediaLog>> {
    let since = (now - Duration::days(90)).to_rfc3339();
    let rows: Vec<ExternalMediaRow> = match db
        .prepare(
            "SELECT id, platform, title, url, qc_level, minutes_spent, double_listen_done, notes, created_at \
             FROM external_media_logs WHERE created_at >= ?1 ORDER BY created_at DESC LIMIT 250",
        )
        .bind(&[since.into()])?
        .all()
        .await
    {
        Ok(res) => res.results()?,
        Err(_) => return Ok(Vec::new()),
    };

    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let qc = r.qc_level.parse::<QcLevel>().unwrap_or(QcLevel::Qc3);
        let created_at = DateTime::parse_from_rfc3339(&r.created_at)
            .map(|d| d.with_timezone(&Utc))
            .unwrap_or(now);
        out.push(ExternalMediaLog {
            id: r.id,
            platform: r.platform,
            title: r.title,
            url: r.url,
            qc_level: qc,
            csps_level: None,
            minutes_spent: r.minutes_spent.max(0) as u32,
            double_listen_done: r.double_listen_done != 0,
            notes: r.notes,
            created_at,
        });
    }
    Ok(out)
}

async fn load_spotify_conn(db: &D1Database) -> Option<SpotifyConnRow> {
    db.prepare(
        "SELECT refresh_token, access_token, expires_at, account_label, tracked_show_ids_json, last_sync_at \
         FROM spotify_connection WHERE singleton = 1",
    )
    .first::<SpotifyConnRow>(None)
    .await
    .ok()
    .flatten()
}

async fn build_summary(db: &D1Database, env: &Env) -> Result<ImmersionSummary> {
    let now = Utc::now();
    let logs = load_recent_media_logs(db, now).await?;
    let configured = spotify_creds(env).is_some();
    let conn = load_spotify_conn(db).await;
    let snapshot = match conn {
        Some(c) => {
            let shows: Vec<String> =
                serde_json::from_str(&c.tracked_show_ids_json).unwrap_or_default();
            SpotifyStatusSnapshot {
                configured,
                connected: !c.refresh_token.is_empty(),
                account_label: if c.account_label.is_empty() {
                    None
                } else {
                    Some(c.account_label)
                },
                last_sync_at: c.last_sync_at,
                tracked_show_count: shows.len(),
            }
        }
        None => SpotifyStatusSnapshot {
            configured,
            ..Default::default()
        },
    };
    Ok(summarize_immersion(&logs, now, &snapshot))
}

pub async fn handle_summary(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let db = ctx.env.d1("DB")?;
    let summary = build_summary(&db, &ctx.env).await?;
    Response::from_json(&summary)
}

#[derive(Deserialize)]
struct QuickLogBody {
    platform: Option<String>,
    title: Option<String>,
    url: Option<String>,
    minutes_spent: u32,
    qc_level: Option<QcLevel>,
    notes: Option<String>,
}

pub async fn handle_quick_log(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body = req.text().await?;
    let parsed: QuickLogBody = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid immersion log: {e}"), 400),
    };
    if parsed.minutes_spent == 0 || parsed.minutes_spent > 600 {
        return Response::error("minutes_spent must be between 1 and 600", 400);
    }
    let db = ctx.env.d1("DB")?;
    let now = Utc::now();
    let profile_qc = db::get_profile(&db)
        .await?
        .map(|p| p.active_qc_level)
        .unwrap_or(QcLevel::Qc3);
    let log = ExternalMediaLog {
        id: format!("med_{}", oauth::random_base64url(10)?),
        platform: parsed
            .platform
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Podcast FR")
            .to_string(),
        title: parsed
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("French listening session")
            .to_string(),
        url: parsed
            .url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("https://open.spotify.com/")
            .to_string(),
        qc_level: parsed.qc_level.unwrap_or(profile_qc),
        csps_level: None,
        minutes_spent: parsed.minutes_spent,
        double_listen_done: false,
        notes: parsed.notes,
        created_at: now,
    };
    db::insert_external_media_log(&db, &log).await?;
    let summary = build_summary(&db, &ctx.env).await?;
    Response::from_json(&summary)
}

fn url_encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub async fn handle_spotify_connect(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let Some((client_id, client_secret)) = spotify_creds(&ctx.env) else {
        return Response::from_json(&json!({
            "error": "spotify_not_configured",
            "message": "Set SPOTIFY_CLIENT_ID and SPOTIFY_CLIENT_SECRET via `wrangler secret put` and register <origin>/api/immersion/spotify/callback in your Spotify Developer app."
        }))
        .map(|r| r.with_status(503));
    };

    let nonce = oauth::random_base64url(18)?;
    let sig = oauth::hmac_sha256_sign(client_secret.as_bytes(), nonce.as_bytes()).await?;
    let signed_state = format!("{nonce}.{}", URL_SAFE_NO_PAD.encode(&sig));
    let redirect_uri = format!(
        "{}/api/immersion/spotify/callback",
        oauth::request_origin(&req)?
    );
    let auth_url = format!(
        "{SPOTIFY_AUTHORIZE_URL}?response_type=code&client_id={}&scope={}&redirect_uri={}&state={}",
        url_encode_component(&client_id),
        url_encode_component(SPOTIFY_SCOPES),
        url_encode_component(&redirect_uri),
        url_encode_component(&signed_state),
    );

    let headers = Headers::new();
    headers.set("Location", &auth_url)?;
    headers.set(
        "Set-Cookie",
        &format!("{STATE_COOKIE}={signed_state}; Path=/api/immersion/spotify; HttpOnly; SameSite=Lax; Max-Age=600"),
    )?;
    Ok(Response::empty()?.with_status(302).with_headers(headers))
}

pub async fn handle_spotify_callback(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let Some((client_id, client_secret)) = spotify_creds(&ctx.env) else {
        return Response::error("Spotify credentials not configured", 503);
    };
    let url = req.url()?;
    let mut code = String::new();
    let mut state = String::new();
    for (k, v) in url.query_pairs() {
        if k == "code" {
            code = v.into_owned();
        } else if k == "state" {
            state = v.into_owned();
        }
    }
    if code.is_empty() || state.is_empty() {
        return Response::error("Missing Spotify OAuth code or state", 400);
    }
    let cookie_hdr = req.headers().get("Cookie")?.unwrap_or_default();
    let cookie_state = oauth::extract_cookie(&cookie_hdr, STATE_COOKIE).unwrap_or_default();
    if cookie_state != state {
        return Response::error("Invalid Spotify OAuth state", 400);
    }
    let Some((nonce, sig_b64)) = state.split_once('.') else {
        return Response::error("Malformed Spotify OAuth state", 400);
    };
    let Ok(sig_bytes) = URL_SAFE_NO_PAD.decode(sig_b64) else {
        return Response::error("Malformed Spotify OAuth signature", 400);
    };
    if !oauth::hmac_sha256_verify(client_secret.as_bytes(), nonce.as_bytes(), &sig_bytes).await? {
        return Response::error("Spotify OAuth state verification failed", 400);
    }

    let redirect_uri = format!(
        "{}/api/immersion/spotify/callback",
        oauth::request_origin(&req)?
    );
    let form = format!(
        "grant_type=authorization_code&code={}&redirect_uri={}",
        url_encode_component(&code),
        url_encode_component(&redirect_uri)
    );
    let token_json = spotify_token_exchange(&client_id, &client_secret, &form).await?;
    let access_token = token_json["access_token"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let refresh_token = token_json["refresh_token"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let expires_in = token_json["expires_in"].as_i64().unwrap_or(3600);
    if access_token.is_empty() || refresh_token.is_empty() {
        return Response::error("Spotify token exchange returned incomplete tokens", 502);
    }
    let now = Utc::now();
    let expires_at = (now + Duration::seconds(expires_in.max(60) - 30)).to_rfc3339();
    let db = ctx.env.d1("DB")?;
    db.prepare(
        "INSERT INTO spotify_connection \
         (singleton, refresh_token, access_token, expires_at, account_label, tracked_show_ids_json, updated_at) \
         VALUES (1, ?1, ?2, ?3, 'Spotify', '[]', ?4) \
         ON CONFLICT(singleton) DO UPDATE SET \
         refresh_token=excluded.refresh_token, access_token=excluded.access_token, \
         expires_at=excluded.expires_at, updated_at=excluded.updated_at",
    )
    .bind(&[
        refresh_token.into(),
        access_token.into(),
        expires_at.into(),
        now.to_rfc3339().into(),
    ])?
    .run()
    .await?;

    let headers = Headers::new();
    headers.set("Location", "/player?spotify=connected")?;
    headers.set(
        "Set-Cookie",
        &format!("{STATE_COOKIE}=; Path=/api/immersion/spotify; HttpOnly; Max-Age=0"),
    )?;
    Ok(Response::empty()?.with_status(302).with_headers(headers))
}

async fn spotify_token_exchange(
    client_id: &str,
    client_secret: &str,
    form_body: &str,
) -> Result<Value> {
    let basic =
        base64::engine::general_purpose::STANDARD.encode(format!("{client_id}:{client_secret}"));
    let headers = Headers::new();
    headers.set("Authorization", &format!("Basic {basic}"))?;
    headers.set("Content-Type", "application/x-www-form-urlencoded")?;
    let mut init = RequestInit::new();
    init.with_method(Method::Post)
        .with_headers(headers)
        .with_body(Some(form_body.into()));
    let req = Request::new_with_init(SPOTIFY_TOKEN_URL, &init)?;
    let mut resp = Fetch::Request(req).send().await?;
    let txt = resp.text().await?;
    serde_json::from_str(&txt)
        .map_err(|e| worker::Error::RustError(format!("Spotify token JSON: {e}")))
}

async fn spotify_api_get(access_token: &str, url: &str) -> Result<Value> {
    let headers = Headers::new();
    headers.set("Authorization", &format!("Bearer {access_token}"))?;
    let mut init = RequestInit::new();
    init.with_method(Method::Get).with_headers(headers);
    let req = Request::new_with_init(url, &init)?;
    let mut resp = Fetch::Request(req).send().await?;
    let txt = resp.text().await?;
    serde_json::from_str(&txt)
        .map_err(|e| worker::Error::RustError(format!("Spotify API JSON: {e}")))
}

pub async fn handle_spotify_sync(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let Some((client_id, client_secret)) = spotify_creds(&ctx.env) else {
        return Response::error("Spotify credentials not configured", 503);
    };
    let db = ctx.env.d1("DB")?;
    let Some(conn) = load_spotify_conn(&db).await else {
        return Response::error("Spotify not connected", 400);
    };

    let now = Utc::now();
    let mut access_token = conn.access_token.clone();
    let needs_refresh = DateTime::parse_from_rfc3339(&conn.expires_at)
        .map(|d| d.with_timezone(&Utc) <= now)
        .unwrap_or(true);
    if needs_refresh {
        let form = format!(
            "grant_type=refresh_token&refresh_token={}",
            url_encode_component(&conn.refresh_token)
        );
        let tok = spotify_token_exchange(&client_id, &client_secret, &form).await?;
        if let Some(at) = tok["access_token"].as_str() {
            access_token = at.to_string();
            let exp = (now + Duration::seconds(tok["expires_in"].as_i64().unwrap_or(3600) - 30))
                .to_rfc3339();
            let _ = db
                .prepare("UPDATE spotify_connection SET access_token=?1, expires_at=?2, updated_at=?3 WHERE singleton=1")
                .bind(&[access_token.clone().into(), exp.into(), now.to_rfc3339().into()])?
                .run()
                .await;
        }
    }

    // Fetch saved podcast episodes with playback resume positions (covers real podcast listening!).
    let mut plays: Vec<SpotifyPlayItem> = Vec::new();
    if let Ok(eps) = spotify_api_get(
        &access_token,
        "https://api.spotify.com/v1/me/episodes?limit=50",
    )
    .await
    {
        if let Some(items) = eps["items"].as_array() {
            for entry in items {
                let ep = &entry["episode"];
                let resume = &ep["resume_point"];
                let played_fully = resume["fully_played"].as_bool().unwrap_or(false);
                let pos_ms = if played_fully {
                    ep["duration_ms"].as_u64().unwrap_or(0)
                } else {
                    resume["resume_position_ms"].as_u64().unwrap_or(0)
                };
                if pos_ms < 60_000 {
                    continue;
                }
                let langs: Vec<String> = ep["languages"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default();
                plays.push(SpotifyPlayItem {
                    spotify_id: ep["id"].as_str().unwrap_or("").to_string(),
                    kind: "episode".to_string(),
                    show_or_artist: ep["show"]["name"].as_str().unwrap_or("Spotify").to_string(),
                    title: ep["name"].as_str().unwrap_or("Episode").to_string(),
                    url: ep["external_urls"]["spotify"]
                        .as_str()
                        .unwrap_or("https://open.spotify.com/")
                        .to_string(),
                    languages: langs,
                    listened_ms: pos_ms,
                    played_at: now,
                });
            }
        }
    }

    let tracked_vec: Vec<String> =
        serde_json::from_str(&conn.tracked_show_ids_json).unwrap_or_default();
    let tracked_set: HashSet<String> = tracked_vec.into_iter().collect();
    let active_qc = db::get_profile(&db)
        .await?
        .map(|p| p.active_qc_level)
        .unwrap_or(QcLevel::Qc3);
    let logs = filter_french_spotify_plays(&plays, &tracked_set, active_qc);

    let mut inserted = 0usize;
    for log in &logs {
        let res = db
            .prepare(
                "INSERT OR IGNORE INTO external_media_logs \
                 (id, platform, title, url, qc_level, csps_level, minutes_spent, double_listen_done, notes, created_at) \
                 VALUES (?1,?2,?3,?4,?5,NULL,?6,0,?7,?8)",
            )
            .bind(&[
                log.id.clone().into(),
                log.platform.clone().into(),
                log.title.clone().into(),
                log.url.clone().into(),
                log.qc_level.as_str().into(),
                (log.minutes_spent as i64).into(),
                log.notes.clone().unwrap_or_default().into(),
                log.created_at.to_rfc3339().into(),
            ])?
            .run()
            .await;
        if res.is_ok() {
            inserted += 1;
        }
    }

    let _ = db
        .prepare("UPDATE spotify_connection SET last_sync_at=?1, last_sync_summary_json=?2, updated_at=?1 WHERE singleton=1")
        .bind(&[
            now.to_rfc3339().into(),
            json!({"synced_candidates": logs.len(), "processed": inserted}).to_string().into(),
        ])?
        .run()
        .await;

    let summary = build_summary(&db, &ctx.env).await?;
    Response::from_json(&summary)
}

pub async fn handle_spotify_disconnect(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let db = ctx.env.d1("DB")?;
    let _ = db
        .prepare("DELETE FROM spotify_connection WHERE singleton = 1")
        .run()
        .await;
    let summary = build_summary(&db, &ctx.env).await?;
    Response::from_json(&summary)
}
