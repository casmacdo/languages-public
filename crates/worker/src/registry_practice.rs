//! Worker endpoints for strict publisher-verified cards (`verified_cards`),
//! per-`(building_block, modality)` FSRS rotation, held-out calibration checks,
//! and zero-token Québec oral shadowing clips.

use crate::{db, oauth};
use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use tutor_core::fsrs::{
    review_card, CardState, FsrsGrade, FsrsWeights, MemoryState, DEFAULT_DESIRED_RETENTION,
};
use tutor_core::registry_practice::{
    grade_verified_card, select_next_verified_card, BlockMemorySnapshot, VerifiedAnswerKey,
    VerifiedCardRecord, VerifiedGradeOutcome,
};
use tutor_core::taxonomy::QcLevel;
use worker::{D1Database, Headers, Request, Response, Result, RouteContext};

fn unauthorized() -> Result<Response> {
    Response::error("Unauthorized", 401)
}

#[derive(Deserialize)]
struct VerifiedCardRow {
    id: String,
    version: String,
    release_id: String,
    kind: String,
    skill: String,
    qc_level: Option<String>,
    origin: String,
    extraction_method: String,
    validity: String,
    assessment_role: String,
    instructions_fr: String,
    prompt_fr: String,
    body_fr: String,
    options_json: String,
    answer_keys_json: String,
    blocks_json: String,
    provenance_json: String,
    audio_r2_key: Option<String>,
}

impl VerifiedCardRow {
    fn into_record(self) -> VerifiedCardRecord {
        VerifiedCardRecord {
            id: self.id,
            version: self.version,
            release_id: self.release_id,
            kind: self.kind,
            skill: self.skill,
            qc_level: self.qc_level,
            origin: self.origin,
            extraction_method: self.extraction_method,
            validity: self.validity,
            assessment_role: self.assessment_role,
            instructions_fr: self.instructions_fr,
            prompt_fr: self.prompt_fr,
            body_fr: self.body_fr,
            options: serde_json::from_str(&self.options_json).unwrap_or_default(),
            answer_keys: serde_json::from_str(&self.answer_keys_json).unwrap_or_default(),
            blocks: serde_json::from_str(&self.blocks_json).unwrap_or_default(),
            provenance: serde_json::from_str(&self.provenance_json).unwrap_or_else(|_| json!({})),
            audio_r2_key: self.audio_r2_key,
        }
    }
}

#[derive(Deserialize)]
struct BlockMemoryRow {
    block_id: String,
    modality: String,
    stability: f64,
    difficulty: f64,
    reps: i64,
    lapses: i64,
    state: String,
    last_review_at: Option<String>,
    due_at: String,
}

async fn active_release_id(db: &D1Database) -> Option<String> {
    db.prepare("SELECT release_id FROM verified_active WHERE singleton = 1")
        .first::<Value>(None)
        .await
        .ok()
        .flatten()
        .and_then(|v| v["release_id"].as_str().map(String::from))
}

/// Compact `< 2 ms` stream signal for `/api/practice/home` so verified publisher
/// practice, periodic 14-day holdout checks, and daily Québec oral shadowing
/// interleave naturally into the single Home study stream.
pub async fn home_stream_signals(db: &D1Database, now: DateTime<Utc>) -> Value {
    let Some(release_id) = active_release_id(db).await else {
        return json!({
            "published": false,
            "practice_count": 0,
            "holdout_count": 0,
            "shadowing_count": 0,
            "holdout_due": false,
            "shadowing_due": false,
            "due_blocks": 0
        });
    };
    let counts_row = match db
        .prepare(
            "SELECT \
               SUM(CASE WHEN assessment_role='practice' AND validity='key_matched' THEN 1 ELSE 0 END) AS practice_cnt, \
               SUM(CASE WHEN assessment_role='holdout' THEN 1 ELSE 0 END) AS holdout_cnt, \
               SUM(CASE WHEN audio_r2_key IS NOT NULL THEN 1 ELSE 0 END) AS shadow_cnt \
             FROM verified_cards WHERE release_id = ?1",
        )
        .bind(&[release_id.into()])
    {
        Ok(stmt) => stmt
            .first::<Value>(None)
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| json!({})),
        Err(_) => json!({}),
    };
    let practice_cnt = counts_row["practice_cnt"].as_i64().unwrap_or(0);
    let holdout_cnt = counts_row["holdout_cnt"].as_i64().unwrap_or(0);
    let shadow_cnt = counts_row["shadow_cnt"].as_i64().unwrap_or(0);

    let week_ago = (now - Duration::days(14)).to_rfc3339();
    let day_ago = (now - Duration::hours(20)).to_rfc3339();
    let recent_holdout_cnt = match db
        .prepare("SELECT COUNT(*) AS cnt FROM verified_attempts WHERE assessment_role='holdout' AND created_at >= ?1")
        .bind(&[week_ago.into()])
    {
        Ok(stmt) => stmt
            .first::<Value>(None)
            .await
            .ok()
            .flatten()
            .and_then(|v| v["cnt"].as_i64())
            .unwrap_or(0),
        Err(_) => 0,
    };
    let recent_shadow_cnt = match db
        .prepare("SELECT COUNT(*) AS cnt FROM verified_attempts WHERE assessment_role='shadowing' AND created_at >= ?1")
        .bind(&[day_ago.into()])
    {
        Ok(stmt) => stmt
            .first::<Value>(None)
            .await
            .ok()
            .flatten()
            .and_then(|v| v["cnt"].as_i64())
            .unwrap_or(0),
        Err(_) => 0,
    };
    let due_blocks = match db
        .prepare(
            "SELECT COUNT(*) AS cnt FROM block_memory WHERE modality='practice' AND due_at <= ?1",
        )
        .bind(&[now.to_rfc3339().into()])
    {
        Ok(stmt) => stmt
            .first::<Value>(None)
            .await
            .ok()
            .flatten()
            .and_then(|v| v["cnt"].as_i64())
            .unwrap_or(0),
        Err(_) => 0,
    };

    json!({
        "published": true,
        "practice_count": practice_cnt,
        "holdout_count": holdout_cnt,
        "shadowing_count": shadow_cnt,
        "holdout_due": holdout_cnt > 0 && recent_holdout_cnt == 0,
        "shadowing_due": shadow_cnt > 0 && recent_shadow_cnt == 0,
        "due_blocks": due_blocks
    })
}

async fn load_avoided_voice_targets(db: &D1Database, now: DateTime<Utc>) -> HashSet<String> {
    let since = (now - Duration::days(14)).to_rfc3339();
    let rows: Vec<Value> = match db
        .prepare(
            "SELECT acoustic_metrics_json FROM speaking_attempts \
             WHERE content_type = 'ai_conversation_observation' AND created_at >= ?1 \
             ORDER BY created_at DESC LIMIT 10",
        )
        .bind(&[since.into()])
    {
        Ok(stmt) => stmt
            .all()
            .await
            .ok()
            .and_then(|r| r.results().ok())
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    let mut out = HashSet::new();
    for row in rows {
        if let Some(raw) = row["acoustic_metrics_json"].as_str() {
            if let Ok(parsed) = serde_json::from_str::<Value>(raw) {
                if let Some(arr) = parsed["avoided_targets"].as_array() {
                    for item in arr {
                        if let Some(s) = item.as_str() {
                            out.insert(s.to_string());
                        }
                    }
                }
            }
        }
    }
    out
}

#[derive(Deserialize)]
struct NextQuery {
    qc_level: Option<String>,
    role: Option<String>,
}

pub async fn handle_next(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let q = req.query::<NextQuery>().unwrap_or(NextQuery {
        qc_level: None,
        role: None,
    });
    let role = match q.role.as_deref() {
        Some("holdout") => "holdout",
        _ => "practice",
    };
    let db = ctx.env.d1("DB")?;
    let Some(release_id) = active_release_id(&db).await else {
        return Response::from_json(&json!({
            "ready": false,
            "reason": "unpublished",
            "role": role
        }));
    };
    let now = Utc::now();
    let active_qc = if let Some(qc) = q.qc_level.filter(|s| !s.trim().is_empty()) {
        qc
    } else {
        db::get_profile(&db)
            .await?
            .map(|p| p.active_qc_level.as_str().to_string())
            .unwrap_or_else(|| QcLevel::Qc3.as_str().to_string())
    };

    // Load active release candidate cards (matching active QC level OR unassigned keyed CCDMD/Francolab)
    let card_rows: Vec<VerifiedCardRow> = db
        .prepare(
            "SELECT * FROM verified_cards \
             WHERE release_id = ?1 AND assessment_role = ?2 \
               AND (qc_level = ?3 OR (qc_level IS NULL AND ?2 = 'practice')) \
               AND validity = 'key_matched' \
             ORDER BY CASE WHEN qc_level = ?3 THEN 0 ELSE 1 END, id LIMIT 180",
        )
        .bind(&[
            release_id.clone().into(),
            role.into(),
            active_qc.clone().into(),
        ])?
        .all()
        .await?
        .results()?;
    let cards: Vec<VerifiedCardRecord> = card_rows
        .into_iter()
        .map(VerifiedCardRow::into_record)
        .collect();

    let bm_rows: Vec<BlockMemoryRow> = db
        .prepare("SELECT * FROM block_memory WHERE modality = 'practice' LIMIT 400")
        .all()
        .await
        .ok()
        .and_then(|r| r.results().ok())
        .unwrap_or_default();
    let block_mem: Vec<BlockMemorySnapshot> = bm_rows
        .into_iter()
        .map(|r| BlockMemorySnapshot {
            block_id: r.block_id,
            modality: r.modality,
            stability: r.stability,
            difficulty: r.difficulty,
            reps: r.reps.max(0) as u32,
            lapses: r.lapses.max(0) as u32,
            state: r.state,
            last_review_at: r
                .last_review_at
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|d| d.with_timezone(&Utc)),
            due_at: DateTime::parse_from_rfc3339(&r.due_at)
                .map(|d| d.with_timezone(&Utc))
                .unwrap_or(now),
        })
        .collect();

    let recent_rows: Vec<Value> = db
        .prepare(
            "SELECT card_id FROM verified_attempts WHERE assessment_role = ?1 \
             ORDER BY created_at DESC LIMIT 25",
        )
        .bind(&[role.into()])?
        .all()
        .await
        .ok()
        .and_then(|r| r.results().ok())
        .unwrap_or_default();
    let recent_ids: HashSet<String> = recent_rows
        .into_iter()
        .filter_map(|v| v["card_id"].as_str().map(String::from))
        .collect();

    let avoided = if role == "practice" {
        load_avoided_voice_targets(&db, now).await
    } else {
        HashSet::new()
    };

    let Some(card) =
        select_next_verified_card(&cards, &block_mem, &recent_ids, &avoided, role, now)
    else {
        return Response::from_json(&json!({
            "ready": false,
            "reason": "empty",
            "role": role,
            "qc_level": active_qc
        }));
    };

    Response::from_json(&json!({
        "ready": true,
        "role": role,
        "release_id": release_id,
        "pool_size": cards.len(),
        "card": {
            "id": card.id,
            "version": card.version,
            "kind": card.kind,
            "skill": card.skill,
            "qc_level": card.qc_level,
            "origin": card.origin,
            "validity": card.validity,
            "instructions_fr": card.instructions_fr,
            "prompt_fr": card.prompt_fr,
            "options": card.options,
            "blocks": card.blocks,
            "provenance": card.provenance,
            "audio_url": card.audio_r2_key.as_ref().map(|k| format!("/api/verified/audio/{k}"))
        }
    }))
}

#[derive(Deserialize)]
struct CheckBody {
    card_id: String,
    card_version: String,
    release_id: String,
    answer: String,
    #[serde(default)]
    elapsed_ms: i64,
}

pub async fn handle_check(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body: CheckBody = match req.json().await {
        Ok(b) => b,
        Err(e) => return Response::error(format!("Invalid verified check body: {e}"), 400),
    };
    let db = ctx.env.d1("DB")?;
    let Some(row) = db
        .prepare("SELECT * FROM verified_cards WHERE release_id=?1 AND id=?2 AND version=?3")
        .bind(&[
            body.release_id.clone().into(),
            body.card_id.clone().into(),
            body.card_version.clone().into(),
        ])?
        .first::<VerifiedCardRow>(None)
        .await?
    else {
        return Response::error("Verified card not found", 404);
    };

    let card = row.into_record();
    let outcome = grade_verified_card(&card, &body.answer);
    let now = Utc::now();

    let attempt_id = format!("va_{}", oauth::random_base64url(10)?);
    db.prepare(
        "INSERT INTO verified_attempts \
         (id, card_id, card_version, release_id, assessment_role, outcome, elapsed_ms, created_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
    )
    .bind(&[
        attempt_id.into(),
        card.id.clone().into(),
        card.version.clone().into(),
        card.release_id.clone().into(),
        card.assessment_role.clone().into(),
        outcome.as_str().into(),
        body.elapsed_ms.max(0).into(),
        now.to_rfc3339().into(),
    ])?
    .run()
    .await?;

    // Update per-(building_block, modality) FSRS ONLY for authoritative practice outcomes
    // (never mutate practice memory from holdout checks or unverified alternatives).
    if card.assessment_role == "practice" && outcome != VerifiedGradeOutcome::UnverifiedAlternative
    {
        let grade = if outcome == VerifiedGradeOutcome::Matched {
            FsrsGrade::Good
        } else {
            FsrsGrade::Again
        };
        let profile = db::get_profile(&db).await?;
        let weights = FsrsWeights::from_json_opt(
            profile
                .as_ref()
                .and_then(|p| p.fsrs_weights_json.as_deref()),
        );
        for blk in card.blocks.iter().take(4) {
            let prev_row = db
                .prepare("SELECT * FROM block_memory WHERE block_id=?1 AND modality='practice'")
                .bind(&[blk.clone().into()])?
                .first::<BlockMemoryRow>(None)
                .await
                .ok()
                .flatten();
            let prev_mem = prev_row.as_ref().map(|p| MemoryState {
                stability: p.stability,
                difficulty: p.difficulty,
                reps: p.reps.max(0) as u32,
                lapses: p.lapses.max(0) as u32,
                state: match p.state.as_str() {
                    "learning" => CardState::Learning,
                    "review" => CardState::Review,
                    "relearning" => CardState::Relearning,
                    _ => CardState::New,
                },
            });
            let elapsed_days = prev_row
                .as_ref()
                .and_then(|p| p.last_review_at.as_deref())
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|d| (now - d.with_timezone(&Utc)).num_seconds().max(0) as f64 / 86_400.0)
                .unwrap_or(0.0);
            let next = review_card(
                prev_mem.as_ref(),
                grade,
                elapsed_days,
                DEFAULT_DESIRED_RETENTION,
                &weights,
                now,
            );
            let state_str = match next.state {
                CardState::New => "new",
                CardState::Learning => "learning",
                CardState::Review => "review",
                CardState::Relearning => "relearning",
            };
            let _ = db
                .prepare(
                    "INSERT INTO block_memory \
                     (block_id, modality, stability, difficulty, reps, lapses, state, last_review_at, due_at) \
                     VALUES (?1,'practice',?2,?3,?4,?5,?6,?7,?8) \
                     ON CONFLICT(block_id, modality) DO UPDATE SET \
                     stability=excluded.stability, difficulty=excluded.difficulty, reps=excluded.reps, \
                     lapses=excluded.lapses, state=excluded.state, last_review_at=excluded.last_review_at, \
                     due_at=excluded.due_at",
                )
                .bind(&[
                    blk.clone().into(),
                    next.stability.into(),
                    next.difficulty.into(),
                    (next.reps as i64).into(),
                    (next.lapses as i64).into(),
                    state_str.into(),
                    now.to_rfc3339().into(),
                    next.next_review_at.to_rfc3339().into(),
                ])?
                .run()
                .await;
        }
    }

    let expected: Vec<&str> = card
        .answer_keys
        .iter()
        .map(|k: &VerifiedAnswerKey| k.accepted_text.as_str())
        .collect();
    let feedback: Vec<&str> = card
        .answer_keys
        .iter()
        .map(|k| k.feedback_fr.as_str())
        .filter(|s| !s.is_empty())
        .collect();

    Response::from_json(&json!({
        "outcome": outcome,
        "expected": expected,
        "feedback_fr": feedback.join(" "),
        "provenance": card.provenance,
        "assessment_role": card.assessment_role
    }))
}

pub async fn handle_shadowing_list(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let db = ctx.env.d1("DB")?;
    let Some(release_id) = active_release_id(&db).await else {
        return Response::from_json(&json!({ "ready": false, "clips": [] }));
    };
    let rows: Vec<VerifiedCardRow> = db
        .prepare(
            "SELECT * FROM verified_cards \
             WHERE release_id = ?1 AND kind IN ('phonetics_pair', 'audio_clip') \
               AND audio_r2_key IS NOT NULL \
             ORDER BY id LIMIT 40",
        )
        .bind(&[release_id.clone().into()])?
        .all()
        .await?
        .results()?;
    let clips: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            let rec = r.into_record();
            json!({
                "id": rec.id,
                "version": rec.version,
                "prompt_fr": rec.prompt_fr,
                "skill": rec.skill,
                "qc_level": rec.qc_level,
                "audio_url": rec.audio_r2_key.as_ref().map(|k| format!("/api/verified/audio/{k}")),
                "provenance": rec.provenance
            })
        })
        .collect();
    Response::from_json(
        &json!({ "ready": !clips.is_empty(), "release_id": release_id, "clips": clips }),
    )
}

#[derive(Deserialize)]
struct ShadowLogBody {
    card_id: String,
    card_version: String,
    release_id: String,
}

pub async fn handle_shadowing_log(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body: ShadowLogBody = match req.json().await {
        Ok(b) => b,
        Err(e) => return Response::error(format!("Invalid shadowing log: {e}"), 400),
    };
    let db = ctx.env.d1("DB")?;
    let id = format!("va_{}", oauth::random_base64url(10)?);
    db.prepare(
        "INSERT INTO verified_attempts \
         (id, card_id, card_version, release_id, assessment_role, outcome, elapsed_ms, created_at) \
         VALUES (?1,?2,?3,?4,'shadowing','shadowed',0,?5)",
    )
    .bind(&[
        id.clone().into(),
        body.card_id.into(),
        body.card_version.into(),
        body.release_id.into(),
        Utc::now().to_rfc3339().into(),
    ])?
    .run()
    .await?;
    Response::from_json(&json!({ "ok": true, "id": id }))
}

pub async fn handle_audio(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let Some(key) = ctx.param("key").filter(|s| {
        s.len() <= 80
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
    }) else {
        return Response::error("Invalid audio key", 400);
    };
    let Some(obj) = ctx
        .env
        .bucket("CLIPS")?
        .get(format!("verified/{key}"))
        .execute()
        .await?
    else {
        return Response::error("Missing verified audio", 404);
    };
    let Some(body) = obj.body() else {
        return Response::error("Missing verified audio", 500);
    };
    let headers = Headers::new();
    headers.set("Content-Type", "audio/mpeg")?;
    headers.set("Cache-Control", "private, max-age=86400, immutable")?;
    Ok(Response::from_body(body.response_body()?)?.with_headers(headers))
}

/// Collects active personal-relevance terms for curriculum graph ranking:
/// 14-day MCP voice `avoided_targets` + top due `missed_phrases` keywords.
pub async fn active_personal_relevance_terms(db: &D1Database, now: DateTime<Utc>) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    let now_iso = now.to_rfc3339();
    if let Ok(stmt) = db
        .prepare("SELECT avoided_targets_json FROM speaking_observations WHERE expires_at > ?1 ORDER BY created_at DESC LIMIT 10")
        .bind(&[now_iso.clone().into()])
    {
        if let Ok(res) = stmt.all().await {
            if let Ok(rows) = res.results::<Value>() {
                for row in rows {
                    if let Some(raw) = row["avoided_targets_json"].as_str() {
                        if let Ok(arr) = serde_json::from_str::<Vec<String>>(raw) {
                            for item in arr {
                                let clean = item.split(':').next_back().unwrap_or(&item).trim();
                                if clean.chars().count() >= 3 {
                                    terms.push(clean.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if let Ok(stmt) = db
        .prepare(
            "SELECT french FROM missed_phrases WHERE due_at <= ?1 ORDER BY due_at ASC LIMIT 12",
        )
        .bind(&[now_iso.into()])
    {
        if let Ok(res) = stmt.all().await {
            if let Ok(rows) = res.results::<Value>() {
                for row in rows {
                    if let Some(fr) = row["french"].as_str() {
                        for tok in fr.split(|c: char| !c.is_alphabetic() && c != '\'') {
                            if tok.chars().count() >= 4 {
                                terms.push(tok.to_lowercase());
                            }
                        }
                    }
                }
            }
        }
    }
    terms.truncate(32);
    terms
}

/// Returns verified OQLF Vitrine linguistique & SOFAD Grammaire simplifiée reference notes
/// for the active strict release (light-mode in-app grammar lookup, zero AI explanations).
pub async fn handle_reference_notes(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let db = ctx.env.d1("DB")?;
    let Some(release_id) = active_release_id(&db).await else {
        return Response::from_json(&json!({ "ready": false, "notes": [] }));
    };
    let url = req.url()?;
    let mut qc_filter: Option<String> = None;
    let mut query_filter: Option<String> = None;
    for (k, v) in url.query_pairs() {
        if k == "qc" && !v.trim().is_empty() && v != "all" {
            qc_filter = Some(v.trim().to_lowercase());
        } else if k == "q" && !v.trim().is_empty() {
            query_filter = Some(v.trim().to_lowercase());
        }
    }
    let rows: Vec<Value> = match db
        .prepare(
            "SELECT id, version, qc_level, title_fr, body_fr, provenance_json \
             FROM verified_reference_notes \
             WHERE release_id = ?1 \
             ORDER BY CASE WHEN qc_level IS NULL THEN 1 ELSE 0 END, qc_level, title_fr \
             LIMIT 120",
        )
        .bind(&[release_id.clone().into()])
    {
        Ok(stmt) => stmt
            .all()
            .await
            .ok()
            .and_then(|r| r.results::<Value>().ok())
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    let notes: Vec<Value> = rows
        .into_iter()
        .filter(|r| {
            if let Some(qc) = qc_filter.as_deref() {
                if r["qc_level"].as_str().is_some_and(|lv| lv != qc) {
                    return false;
                }
            }
            if let Some(q) = query_filter.as_deref() {
                let title = r["title_fr"].as_str().unwrap_or("").to_lowercase();
                let body = r["body_fr"].as_str().unwrap_or("").to_lowercase();
                if !title.contains(q) && !body.contains(q) {
                    return false;
                }
            }
            true
        })
        .take(40)
        .map(|r| {
            let prov: Value = r["provenance_json"]
                .as_str()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_else(|| json!({}));
            json!({
                "id": r["id"],
                "version": r["version"],
                "qc_level": r["qc_level"],
                "title_fr": r["title_fr"],
                "body_fr": r["body_fr"],
                "provenance": prov,
            })
        })
        .collect();
    Response::from_json(&json!({
        "ready": true,
        "release_id": release_id,
        "count": notes.len(),
        "notes": notes,
    }))
}
