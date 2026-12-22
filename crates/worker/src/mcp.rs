use crate::{db, oauth};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use tutor_core::curriculum_graph::load_curriculum_graph;
use tutor_core::fsrs::{map_flags_to_grade, review_card, CardState, FsrsWeights, MemoryState};
use tutor_core::grader::{
    evaluate_model_compared, grade_fixed_answer, promote_tutor_verified_answer,
};
use tutor_core::models::{
    CefrBand, CommunicativeRubric, ErrorLogEntry, ExternalMediaLog, LogTurnItemUpdate,
    LogTurnRequest, LogTurnResponse, MissedPhrase, MistakeInput, PodcastFeed, Provenance, Session,
    SessionStatus, SpeakingAttempt, SpeakingSprintRound, TaskAttempt, TurnLog, UserProgress,
};
use tutor_core::planner::{
    advance_oral_schedule, build_daily_plan, render_tutor_diff_markdown, DailyPlan,
};
use tutor_core::speaking_focus::{
    build_speaking_focus, validate_speaking_observation, SpeakingFocusInput,
    SpeakingObservationInput,
};
use tutor_core::taxonomy::{
    Authorship, CspsLevel, DistributionScope, ErrorCategory, QcLevel, ScoringMode, TrackMode,
};
use worker::{D1Database, Headers, Request, Response, Result, RouteContext};

#[derive(Deserialize)]
struct JsonRpcRequest {
    jsonrpc: String,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Serialize)]
struct JsonRpcResponse {
    jsonrpc: &'static str,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<JsonRpcError>,
}

#[derive(Serialize)]
struct JsonRpcError {
    code: i32,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<Value>,
}

fn rpc_ok(id: Value, result: Value) -> Result<Response> {
    Response::from_json(&JsonRpcResponse {
        jsonrpc: "2.0",
        id,
        result: Some(result),
        error: None,
    })
}

fn rpc_err(
    id: Value,
    code: i32,
    message: impl Into<String>,
    data: Option<Value>,
) -> Result<Response> {
    Response::from_json(&JsonRpcResponse {
        jsonrpc: "2.0",
        id,
        result: None,
        error: Some(JsonRpcError {
            code,
            message: message.into(),
            data,
        }),
    })
}

fn tool_ok(payload: &Value) -> Value {
    let text = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": payload,
        "isError": false
    })
}

fn tool_err(message: impl Into<String>) -> Value {
    let msg = message.into();
    json!({
        "content": [{ "type": "text", "text": msg }],
        "isError": true
    })
}

pub async fn handle_mcp_post(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    match oauth::authenticate_mcp(&req, &ctx.env).await? {
        Ok(_claims) => {}
        Err(resp) => return Ok(resp),
    }

    let body = req.text().await?;
    let rpc: JsonRpcRequest = match serde_json::from_str(&body) {
        Ok(r) => r,
        Err(e) => return rpc_err(Value::Null, -32700, format!("Parse error: {e}"), None),
    };

    if rpc.jsonrpc != "2.0" {
        return rpc_err(
            rpc.id.unwrap_or(Value::Null),
            -32600,
            "Invalid Request: jsonrpc must be '2.0'",
            None,
        );
    }

    // Notifications (no `id`) return 202 Accepted with empty body per Streamable HTTP spec
    let Some(id) = rpc.id else {
        return Ok(Response::empty()?.with_status(202));
    };

    match rpc.method.as_str() {
        "initialize" => {
            let requested = rpc
                .params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2025-06-18");
            let version = match requested {
                "2025-03-26" | "2025-06-18" | "2025-11-25" => requested,
                _ => "2025-06-18",
            };
            rpc_ok(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": {
                        "tools": { "listChanged": false }
                    },
                    "serverInfo": {
                        "name": "languages",
                        "version": "0.1.0"
                    }
                }),
            )
        }
        "ping" => rpc_ok(id, json!({})),
        "tools/list" => rpc_ok(id, json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let name = rpc.params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = rpc
                .params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let db = ctx.env.d1("DB")?;
            let result = dispatch_tool(&db, name, args).await?;
            rpc_ok(id, result)
        }
        other => rpc_err(id, -32601, format!("Method not found: {other}"), None),
    }
}

pub fn handle_mcp_get(_req: Request, _ctx: RouteContext<()>) -> Result<Response> {
    let headers = Headers::new();
    headers.set("Allow", "POST, DELETE, OPTIONS")?;
    Ok(
        Response::error("Method Not Allowed: use POST for Streamable HTTP MCP", 405)?
            .with_headers(headers),
    )
}

pub fn handle_mcp_delete(_req: Request, _ctx: RouteContext<()>) -> Result<Response> {
    Ok(Response::empty()?.with_status(204))
}

fn tool_definitions() -> Value {
    let err_cat_schema = ErrorCategory::json_schema();
    json!([
        {
            "name": "get_daily_plan",
            "description": "Retrieve today's budgeted adaptive French study plan (60% due reviews, 20% weak spots, 20% frontier i+1, matched podcast clips) and session instructions.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "minutes": { "type": "integer", "minimum": 5, "maximum": 120, "description": "Optional session time budget override in minutes" },
                    "focus": { "type": "string", "description": "Optional focus override (modality, topic, grammar cluster, or register)" }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "start_session",
            "description": "Start a new tracked French study session and return its session_id.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "focus": { "type": "string", "description": "Optional focus theme for this session" },
                    "target_minutes": { "type": "integer", "minimum": 5, "maximum": 120, "description": "Planned session length in minutes" }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "log_turn",
            "description": "Incrementally checkpoint learner outcomes every 2-3 exchanges using objective behavioral flags (FSRS-6 grade is computed deterministically server-side) plus optional mistakes.",
            "inputSchema": {
                "type": "object",
                "required": ["session_id", "outcomes"],
                "properties": {
                    "session_id": { "type": "string" },
                    "outcomes": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "required": ["item_id", "modality", "recalled"],
                            "properties": {
                                "item_id": { "type": "string" },
                                "modality": { "type": "string", "enum": ["reading", "listening", "production"] },
                                "recalled": { "type": "boolean" },
                                "needed_hint": { "type": "boolean", "default": false },
                                "primed_in_prompt": { "type": "boolean", "default": false },
                                "error_severity": { "type": "string", "enum": ["none", "minor", "major"], "default": "none" },
                                "fast_fluent": { "type": "boolean", "default": false },
                                "context_snippet": { "type": "string", "description": "Brief scenario snippet to avoid repeating prompts" }
                            },
                            "additionalProperties": false
                        }
                    },
                    "mistakes": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "required": ["category", "prompt", "user_answer", "correction"],
                            "properties": {
                                "category": err_cat_schema,
                                "prompt": { "type": "string" },
                                "user_answer": { "type": "string" },
                                "correction": { "type": "string" }
                            },
                            "additionalProperties": false
                        }
                    }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "end_session",
            "description": "Mark an active session completed and return recap statistics.",
            "inputSchema": {
                "type": "object",
                "required": ["session_id"],
                "properties": {
                    "session_id": { "type": "string" },
                    "summary": { "type": "string" }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "log_mistake",
            "description": "Capture a single learner error during free conversation using the canonical ErrorCategory taxonomy.",
            "inputSchema": {
                "type": "object",
                "required": ["category", "prompt", "user_answer", "correction"],
                "properties": {
                    "category": ErrorCategory::json_schema(),
                    "prompt": { "type": "string" },
                    "user_answer": { "type": "string" },
                    "correction": { "type": "string" },
                    "session_id": { "type": "string" }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "update_profile",
            "description": "Update learner preferences (topics, daily_minutes, target_dialect, cefr_estimate).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "topics": { "type": "array", "items": { "type": "string" } },
                    "daily_minutes": { "type": "integer", "minimum": 5, "maximum": 120 },
                    "target_dialect": { "type": "string" },
                    "cefr_estimate": { "type": "string", "enum": ["A1", "A2", "B1", "B2", "C1", "C2"] },
                    "active_qc_level": { "type": "string", "enum": ["qc1","qc2","qc3","qc4","qc5","qc6","qc7","qc8","qc9","qc10","qc11","qc12"] },
                    "track_mode": { "type": "string", "enum": ["two_week_trial", "full_spine"] },
                    "daily_chunk_budget": { "type": "integer", "minimum": 1, "maximum": 3 }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "get_next_chunks",
            "description": "Get the unified learning path (course track, linked practice objectives, interest-ranked listening, speaking and due recall queue) filtered to the learner's active QC 1-12 / A1-C2 band.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "submit_task_attempt",
            "description": "Submit a learner attempt for a curriculum task item. Unlocks Teacher Guide & verified model answers for model_compared items, or deterministically scores fixed_answer items.",
            "inputSchema": {
                "type": "object",
                "required": ["task_item_id", "response_text"],
                "properties": {
                    "task_item_id": { "type": "string" },
                    "response_text": { "type": "string" }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "promote_tutor_answer",
            "description": "Promote a human tutor-verified alternative answer into verified_model_answers.",
            "inputSchema": {
                "type": "object",
                "required": ["task_item_id", "answer_text", "tutor_ref"],
                "properties": {
                    "task_item_id": { "type": "string" },
                    "answer_text": { "type": "string" },
                    "tutor_ref": { "type": "string" },
                    "notes": { "type": "string" }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "capture_missed_phrase",
            "description": "Save a verbatim human-authored French phrase into Margin Mode FSRS (requires human source_ref; rejects unattributed French).",
            "inputSchema": {
                "type": "object",
                "required": ["french_phrase", "english_gloss", "qc_level", "source_ref"],
                "properties": {
                    "french_phrase": { "type": "string" },
                    "spoken_form": { "type": "string" },
                    "english_gloss": { "type": "string" },
                    "qc_level": { "type": "string" },
                    "source_ref": { "type": "string" },
                    "source_url": { "type": "string" }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "log_speaking_attempt",
            "description": "Log a 90s/60s/45s fluency sprint, baseline_day0, eval_day14, or c1_c2_expose speaking attempt with self-transcription and 4-point rubric.",
            "inputSchema": {
                "type": "object",
                "required": ["qc_level", "sprint_round", "duration_secs"],
                "properties": {
                    "sequence_id": { "type": "string" },
                    "qc_level": { "type": "string" },
                    "sprint_round": { "type": "string", "enum": ["90s","60s","45s","baseline_day0","eval_day14","c1_c2_expose","30s_unscripted"] },
                    "duration_secs": { "type": "number" },
                    "self_transcript": { "type": "string" },
                    "hesitation_notes": { "type": "string" }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "get_speaking_focus",
            "description": "Return a compact, provenance-safe speaking brief for live voice chat: 1-2 official PO competencies at the active QC band, due speaking targets, structured recent error counts, and Québec-register coaching guardrails.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "qc_level": { "type": "string" }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "log_speaking_observation",
            "description": "Submit one batched, idempotent end-of-session conversational observation with anti-poisoning firewall (model_id provenance, avoidance tracking, 14-day TTL, priority-boost only; never mutates verified content or authoritative drill grades).",
            "inputSchema": {
                "type": "object",
                "required": ["session_id", "model_id", "qc_level", "duration_secs"],
                "properties": {
                    "session_id": { "type": "string" },
                    "model_id": { "type": "string" },
                    "qc_level": { "type": "string" },
                    "duration_secs": { "type": "number" },
                    "elicited_targets": { "type": "array", "items": { "type": "string" } },
                    "produced_targets": { "type": "array", "items": { "type": "string" } },
                    "observed_errors": { "type": "array", "items": { "type": "string" } },
                    "asr_uncertain": { "type": "boolean" },
                    "brief_summary": { "type": "string" }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "export_tutor_diff",
            "description": "Export the 1-page Markdown Friday Tutor Diff Sheet combining self-transcriptions, hesitations, missed phrases, and content gaps.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "list_content_gaps",
            "description": "List open ContentGap records and parse_review_queue items.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "log_external_media",
            "description": "Log an external link-and-log session (Mauril, OHdio, Inspire 2, CSPS A/B/C, Le Devoir, La Presse).",
            "inputSchema": {
                "type": "object",
                "required": ["platform", "title", "url", "qc_level", "minutes_spent"],
                "properties": {
                    "platform": { "type": "string" },
                    "title": { "type": "string" },
                    "url": { "type": "string" },
                    "qc_level": { "type": "string" },
                    "csps_level": { "type": "string" },
                    "minutes_spent": { "type": "integer" },
                    "double_listen_done": { "type": "boolean" },
                    "notes": { "type": "string" }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "manage_feeds",
            "description": "List, add, enable, or disable podcast RSS feeds without code changes.",
            "inputSchema": {
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["list", "add", "enable", "disable"] },
                    "name": { "type": "string" },
                    "rss_url": { "type": "string" },
                    "dialect": { "type": "string" },
                    "feed_id": { "type": "string" }
                },
                "additionalProperties": false
            }
        }
    ])
}

async fn dispatch_tool(db: &D1Database, name: &str, args: Value) -> Result<Value> {
    match name {
        "get_daily_plan" => tool_get_daily_plan(db, args).await,
        "start_session" => tool_start_session(db, args).await,
        "log_turn" => tool_log_turn(db, args).await,
        "end_session" => tool_end_session(db, args).await,
        "log_mistake" => tool_log_mistake(db, args).await,
        "update_profile" => tool_update_profile(db, args).await,
        "manage_feeds" => tool_manage_feeds(db, args).await,
        "get_next_chunks" => tool_get_next_chunks(db).await,
        "submit_task_attempt" => tool_submit_task_attempt(db, args).await,
        "promote_tutor_answer" => tool_promote_tutor_answer(db, args).await,
        "capture_missed_phrase" => tool_capture_missed_phrase(db, args).await,
        "log_speaking_attempt" => tool_log_speaking_attempt(db, args).await,
        "get_speaking_focus" => tool_get_speaking_focus(db, args).await,
        "log_speaking_observation" => tool_log_speaking_observation(db, args).await,
        "export_tutor_diff" => tool_export_tutor_diff(db).await,
        "list_content_gaps" => tool_list_content_gaps(db).await,
        "log_external_media" => tool_log_external_media(db, args).await,
        other => Ok(tool_err(format!("Unknown tool: {other}"))),
    }
}

#[derive(Deserialize)]
struct GetDailyPlanArgs {
    minutes: Option<u32>,
    focus: Option<String>,
}

async fn tool_get_daily_plan(db: &D1Database, args: Value) -> Result<Value> {
    let parsed: GetDailyPlanArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return Ok(tool_err(format!("Invalid arguments: {e}"))),
    };
    let now = Utc::now();
    let today = now.format("%Y-%m-%d").to_string();

    if parsed.minutes.is_none() && parsed.focus.is_none() {
        if let Some(rec) = db::get_daily_plan_record(db, &today).await? {
            if let Ok(plan) = serde_json::from_str::<DailyPlan>(&rec.plan_json) {
                let val = serde_json::to_value(&plan).unwrap_or_else(|_| json!({}));
                return Ok(tool_ok(&val));
            }
        }
    }

    let input = db::load_planner_input(db, now, parsed.minutes, parsed.focus).await?;
    let plan = build_daily_plan(&input);
    let val = serde_json::to_value(&plan).unwrap_or_else(|_| json!({}));
    Ok(tool_ok(&val))
}

#[derive(Deserialize)]
struct StartSessionArgs {
    focus: Option<String>,
    target_minutes: Option<u32>,
}

async fn tool_start_session(db: &D1Database, args: Value) -> Result<Value> {
    let parsed: StartSessionArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return Ok(tool_err(format!("Invalid arguments: {e}"))),
    };
    let now = Utc::now();
    let profile_minutes = db::get_profile(db)
        .await?
        .map(|p| p.daily_minutes)
        .unwrap_or(20);
    let target_minutes = parsed
        .target_minutes
        .unwrap_or(profile_minutes)
        .clamp(5, 120);
    let session_id = format!("sess_{}", oauth::random_base64url(12)?);
    let session = Session {
        id: session_id.clone(),
        started_at: now,
        ended_at: None,
        focus: parsed.focus,
        target_minutes,
        summary: None,
        status: SessionStatus::Active,
    };
    db::insert_session(db, &session).await?;
    Ok(tool_ok(&json!({
        "session_id": session_id,
        "started_at": now.to_rfc3339(),
        "target_minutes": target_minutes,
        "status": "active"
    })))
}

async fn tool_log_turn(db: &D1Database, args: Value) -> Result<Value> {
    let req: LogTurnRequest = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return Ok(tool_err(format!("Invalid log_turn arguments: {e}"))),
    };
    if db::get_session(db, &req.session_id).await?.is_none() {
        return Ok(tool_err(format!(
            "Session '{}' not found. Call start_session first.",
            req.session_id
        )));
    }

    let now = Utc::now();
    let profile = db::get_profile(db)
        .await?
        .unwrap_or_else(|| db::default_profile(now));
    let weights = FsrsWeights::from_json_opt(profile.fsrs_weights_json.as_deref());

    let mut stmts = Vec::with_capacity(req.outcomes.len() * 2 + req.mistakes.len());
    let mut updates = Vec::with_capacity(req.outcomes.len());

    for outcome in &req.outcomes {
        let flags = outcome.behavioral_flags();
        let grade = map_flags_to_grade(&flags);
        let existing = db::get_progress(db, &outcome.item_id, outcome.modality).await?;

        let elapsed_days = existing
            .as_ref()
            .and_then(|p| p.last_review_at)
            .map(|lr| (now - lr).num_seconds().max(0) as f64 / 86_400.0)
            .unwrap_or(0.0);

        let mem = existing.as_ref().map(|p| MemoryState {
            stability: p.stability,
            difficulty: p.difficulty,
            reps: p.reps,
            lapses: p.lapses,
            state: p.state,
        });

        let tr = review_card(
            mem.as_ref(),
            grade,
            elapsed_days,
            profile.desired_retention,
            &weights,
            now,
        );

        let updated_prog = UserProgress {
            item_id: outcome.item_id.clone(),
            modality: outcome.modality,
            stability: tr.stability,
            difficulty: tr.difficulty,
            reps: tr.reps,
            lapses: tr.lapses,
            state: tr.state,
            last_review_at: Some(tr.last_review_at),
            next_review_at: Some(tr.next_review_at),
        };
        stmts.push(db::prepare_upsert_progress(db, &updated_prog)?);

        let turn_log = TurnLog {
            id: format!("turn_{}", oauth::random_base64url(12)?),
            session_id: req.session_id.clone(),
            item_id: outcome.item_id.clone(),
            modality: outcome.modality,
            recalled: outcome.recalled,
            needed_hint: outcome.needed_hint,
            primed_in_prompt: outcome.primed_in_prompt,
            error_severity: outcome.error_severity,
            computed_grade: grade.as_u8(),
            elapsed_days,
            context_snippet: outcome.context_snippet.clone(),
            created_at: now,
        };
        stmts.push(db::prepare_insert_turn_log(db, &turn_log)?);

        updates.push(LogTurnItemUpdate {
            item_id: outcome.item_id.clone(),
            modality: outcome.modality,
            computed_grade: grade.as_u8(),
            state: tr.state,
            stability: tr.stability,
            difficulty: tr.difficulty,
            interval_days: tr.interval_days,
            next_review_at: tr.next_review_at,
        });
    }

    for m in &req.mistakes {
        let entry = ErrorLogEntry {
            id: format!("err_{}", oauth::random_base64url(12)?),
            session_id: Some(req.session_id.clone()),
            category: m.category,
            prompt: m.prompt.clone(),
            user_answer: m.user_answer.clone(),
            correction: m.correction.clone(),
            created_at: now,
        };
        stmts.push(db::prepare_insert_error_log(db, &entry)?);
    }

    db::run_batched(db, stmts).await?;

    let resp = LogTurnResponse {
        session_id: req.session_id,
        updates,
        mistakes_logged: req.mistakes.len(),
    };
    let val = serde_json::to_value(&resp).unwrap_or_else(|_| json!({}));
    Ok(tool_ok(&val))
}

#[derive(Deserialize)]
struct EndSessionArgs {
    session_id: String,
    summary: Option<String>,
}

async fn tool_end_session(db: &D1Database, args: Value) -> Result<Value> {
    let parsed: EndSessionArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return Ok(tool_err(format!("Invalid end_session arguments: {e}"))),
    };
    let Some(sess) = db::get_session(db, &parsed.session_id).await? else {
        return Ok(tool_err(format!(
            "Session '{}' not found",
            parsed.session_id
        )));
    };
    let now = Utc::now();
    db::complete_session(db, &parsed.session_id, parsed.summary.as_deref(), now).await?;
    let (grade_rows, mistakes_logged) = db::session_recap_counts(db, &parsed.session_id).await?;

    let mut breakdown: HashMap<&'static str, u32> =
        HashMap::from([("again", 0), ("hard", 0), ("good", 0), ("easy", 0)]);
    let mut total_turns = 0u32;
    for row in grade_rows {
        total_turns += row.cnt;
        let key = match row.computed_grade {
            1 => "again",
            2 => "hard",
            3 => "good",
            _ => "easy",
        };
        breakdown.insert(key, row.cnt);
    }
    let duration_minutes =
        ((now - sess.started_at).num_seconds().max(0) as f64 / 60.0 * 10.0).round() / 10.0;

    Ok(tool_ok(&json!({
        "session_id": parsed.session_id,
        "status": "completed",
        "ended_at": now.to_rfc3339(),
        "duration_minutes": duration_minutes,
        "turns_logged": total_turns,
        "grade_breakdown": breakdown,
        "mistakes_logged": mistakes_logged,
        "summary": parsed.summary
    })))
}

#[derive(Deserialize)]
struct LogMistakeArgs {
    #[serde(flatten)]
    mistake: MistakeInput,
    session_id: Option<String>,
}

async fn tool_log_mistake(db: &D1Database, args: Value) -> Result<Value> {
    let parsed: LogMistakeArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return Ok(tool_err(format!("Invalid log_mistake arguments: {e}"))),
    };
    let now = Utc::now();
    let id = format!("err_{}", oauth::random_base64url(12)?);
    let entry = ErrorLogEntry {
        id: id.clone(),
        session_id: parsed.session_id,
        category: parsed.mistake.category,
        prompt: parsed.mistake.prompt,
        user_answer: parsed.mistake.user_answer,
        correction: parsed.mistake.correction,
        created_at: now,
    };
    let stmt = db::prepare_insert_error_log(db, &entry)?;
    stmt.run().await?;
    Ok(tool_ok(&json!({
        "id": id,
        "category": entry.category,
        "created_at": now.to_rfc3339()
    })))
}

#[derive(Deserialize)]
struct UpdateProfileArgs {
    topics: Option<Vec<String>>,
    daily_minutes: Option<u32>,
    target_dialect: Option<String>,
    cefr_estimate: Option<CefrBand>,
    active_qc_level: Option<QcLevel>,
    track_mode: Option<TrackMode>,
    daily_chunk_budget: Option<u32>,
}

async fn tool_update_profile(db: &D1Database, args: Value) -> Result<Value> {
    let parsed: UpdateProfileArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return Ok(tool_err(format!("Invalid update_profile arguments: {e}"))),
    };
    let now = Utc::now();
    let mut profile = db::get_profile(db)
        .await?
        .unwrap_or_else(|| db::default_profile(now));
    if let Some(topics) = parsed.topics {
        profile.topics = topics;
    }
    if let Some(mins) = parsed.daily_minutes {
        profile.daily_minutes = mins.clamp(5, 120);
    }
    if let Some(dialect) = parsed.target_dialect {
        profile.target_dialect = dialect;
    }
    if let Some(cefr) = parsed.cefr_estimate {
        profile.cefr_estimate = cefr;
    }
    if let Some(qc) = parsed.active_qc_level {
        profile.active_qc_level = qc;
        profile.cefr_estimate = qc.cefr_band();
    }
    if let Some(tm) = parsed.track_mode {
        profile.track_mode = tm;
    }
    if let Some(b) = parsed.daily_chunk_budget {
        profile.daily_chunk_budget = b.clamp(1, 3);
    }
    profile.updated_at = now;
    db::upsert_profile(db, &profile).await?;
    let val = serde_json::to_value(&profile).unwrap_or_else(|_| json!({}));
    Ok(tool_ok(&val))
}

#[derive(Deserialize)]
struct ManageFeedsArgs {
    action: String,
    name: Option<String>,
    rss_url: Option<String>,
    dialect: Option<String>,
    feed_id: Option<String>,
}

async fn tool_manage_feeds(db: &D1Database, args: Value) -> Result<Value> {
    let parsed: ManageFeedsArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return Ok(tool_err(format!("Invalid manage_feeds arguments: {e}"))),
    };
    match parsed.action.as_str() {
        "list" => {
            let feeds = db::list_feeds(db).await?;
            Ok(tool_ok(&json!({ "feeds": feeds })))
        }
        "add" => {
            let Some(name) = parsed.name.filter(|s| !s.trim().is_empty()) else {
                return Ok(tool_err("'name' is required for action 'add'"));
            };
            let Some(rss_url) = parsed.rss_url.filter(|s| !s.trim().is_empty()) else {
                return Ok(tool_err("'rss_url' is required for action 'add'"));
            };
            let dialect = parsed.dialect.unwrap_or_else(|| "fr-QC".to_string());
            let id = parsed
                .feed_id
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| {
                    format!("feed_{}", oauth::random_base64url(8).unwrap_or_default())
                });
            let feed = PodcastFeed {
                id: id.clone(),
                name,
                rss_url,
                dialect,
                enabled: true,
                last_polled_at: None,
            };
            db::upsert_feed(db, &feed).await?;
            Ok(tool_ok(&json!({ "added": feed })))
        }
        "enable" | "disable" => {
            let Some(feed_id) = parsed.feed_id.filter(|s| !s.trim().is_empty()) else {
                return Ok(tool_err("'feed_id' is required for enable/disable"));
            };
            let enabled = parsed.action == "enable";
            let updated = db::set_feed_enabled(db, &feed_id, enabled).await?;
            if !updated {
                return Ok(tool_err(format!("Feed '{feed_id}' not found")));
            }
            Ok(tool_ok(&json!({ "feed_id": feed_id, "enabled": enabled })))
        }
        other => Ok(tool_err(format!("Unsupported action: {other}"))),
    }
}

async fn tool_get_next_chunks(db: &D1Database) -> Result<Value> {
    let now = Utc::now();
    let built = crate::learning_path::build_path_snapshot(db, now).await?;
    Ok(tool_ok(&built.json))
}

#[derive(Deserialize)]
struct McpSubmitAttemptArgs {
    task_item_id: String,
    response_text: String,
}

async fn tool_submit_task_attempt(db: &D1Database, args: Value) -> Result<Value> {
    let parsed: McpSubmitAttemptArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return Ok(tool_err(format!("Invalid submit_task_attempt args: {e}"))),
    };
    let Some(item) = db::get_task_item(db, &parsed.task_item_id).await? else {
        return Ok(tool_err("Task item not found"));
    };
    let now = Utc::now();
    let attempt_id = format!("att_{}", oauth::random_base64url(10)?);
    match item.scoring_mode {
        ScoringMode::FixedAnswer => {
            let res = grade_fixed_answer(&item.expected_answer_keys, &parsed.response_text);
            db::insert_task_attempt(
                db,
                &TaskAttempt {
                    id: attempt_id.clone(),
                    task_item_id: item.id.clone(),
                    response_text: parsed.response_text,
                    is_correct: Some(res.is_correct),
                    deterministic_notes: vec![],
                    created_at: now,
                },
            )
            .await?;
            Ok(tool_ok(&json!({
                "attempt_id": attempt_id,
                "scoring_mode": "fixed_answer",
                "fixed_result": res
            })))
        }
        ScoringMode::ModelCompared => {
            let models = db::list_verified_answers_for_item(db, &item.id).await?;
            let eval = evaluate_model_compared(&item, &parsed.response_text, &models);
            let notes = eval
                .deterministic_report
                .as_ref()
                .map(|r| r.notes.clone())
                .unwrap_or_default();
            db::insert_task_attempt(
                db,
                &TaskAttempt {
                    id: attempt_id.clone(),
                    task_item_id: item.id.clone(),
                    response_text: parsed.response_text,
                    is_correct: None,
                    deterministic_notes: notes,
                    created_at: now,
                },
            )
            .await?;
            if let Some(seq) = db::get_task_sequence(db, &item.sequence_id).await? {
                let existing = db::get_oral_schedule(db, &seq.id).await?;
                let next_st = advance_oral_schedule(&seq.id, seq.qc_level, existing.as_ref(), now);
                db::upsert_oral_schedule(db, &next_st).await?;
            }
            Ok(tool_ok(&json!({
                "attempt_id": attempt_id,
                "scoring_mode": "model_compared",
                "evaluation": eval
            })))
        }
    }
}

#[derive(Deserialize)]
struct McpPromoteAnswerArgs {
    task_item_id: String,
    answer_text: String,
    tutor_ref: String,
    notes: Option<String>,
}

async fn tool_promote_tutor_answer(db: &D1Database, args: Value) -> Result<Value> {
    let parsed: McpPromoteAnswerArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return Ok(tool_err(format!("Invalid promote_tutor_answer args: {e}"))),
    };
    let now = Utc::now();
    let prov = Provenance {
        authorship: Authorship::TutorVerified,
        source_ref: parsed.tutor_ref,
        source_url: None,
        license: "Tutor Verified Personal Note".into(),
        attribution: "Human Tutor".into(),
        checksum_sha256: None,
        distribution_scope: DistributionScope::PrivateLocal,
    };
    let ans = match promote_tutor_verified_answer(
        format!("vma_{}", oauth::random_base64url(10)?),
        parsed.task_item_id,
        parsed.answer_text,
        parsed.notes,
        prov,
        now,
    ) {
        Ok(a) => a,
        Err(e) => return Ok(tool_err(format!("Provenance rejected: {e}"))),
    };
    db::insert_verified_model_answer(db, &ans, now).await?;
    Ok(tool_ok(
        &serde_json::to_value(&ans).unwrap_or_else(|_| json!({})),
    ))
}

#[derive(Deserialize)]
struct McpCapturePhraseArgs {
    french_phrase: String,
    spoken_form: Option<String>,
    english_gloss: String,
    qc_level: QcLevel,
    source_ref: String,
    source_url: Option<String>,
}

async fn tool_capture_missed_phrase(db: &D1Database, args: Value) -> Result<Value> {
    let parsed: McpCapturePhraseArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return Ok(tool_err(format!("Invalid capture_missed_phrase args: {e}"))),
    };
    let now = Utc::now();
    let phrase = MissedPhrase {
        id: format!("mp_{}", oauth::random_base64url(10)?),
        french_phrase: parsed.french_phrase,
        spoken_form: parsed.spoken_form,
        english_gloss: parsed.english_gloss,
        qc_level: parsed.qc_level,
        audio_clip_ref: None,
        loop_start_ms: None,
        loop_end_ms: None,
        stability: 0.0,
        difficulty: 5.0,
        reps: 0,
        lapses: 0,
        state: CardState::New,
        last_review_at: None,
        next_review_at: Some(now),
        provenance: Provenance {
            authorship: Authorship::ExternalHuman,
            source_ref: parsed.source_ref,
            source_url: parsed.source_url,
            license: "User-Captured Human Source".into(),
            attribution: "Human Source".into(),
            checksum_sha256: None,
            distribution_scope: DistributionScope::PrivateLocal,
        },
        created_at: now,
    };
    if let Err(e) = db::upsert_missed_phrase(db, &phrase, now).await {
        return Ok(tool_err(format!("Provenance rejected: {e}")));
    }
    Ok(tool_ok(
        &serde_json::to_value(&phrase).unwrap_or_else(|_| json!({})),
    ))
}

#[derive(Deserialize)]
struct McpLogSpeakingArgs {
    sequence_id: Option<String>,
    qc_level: QcLevel,
    sprint_round: SpeakingSprintRound,
    duration_secs: f64,
    self_transcript: Option<String>,
    hesitation_notes: Option<String>,
}

async fn tool_log_speaking_attempt(db: &D1Database, args: Value) -> Result<Value> {
    let parsed: McpLogSpeakingArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return Ok(tool_err(format!("Invalid log_speaking_attempt args: {e}"))),
    };
    let attempt = SpeakingAttempt {
        id: format!("spk_{}", oauth::random_base64url(10)?),
        sequence_id: parsed.sequence_id,
        qc_level: parsed.qc_level,
        sprint_round: parsed.sprint_round,
        duration_secs: parsed.duration_secs.max(0.0),
        audio_r2_key: None,
        self_transcript: parsed.self_transcript,
        hesitation_notes: parsed.hesitation_notes,
        rubric: CommunicativeRubric::default(),
        acoustic_metrics_json: None,
        objective_id: None,
        content_ref: None,
        content_type: None,
        skill_id: None,
        created_at: Utc::now(),
    };
    db::upsert_speaking_attempt(db, &attempt).await?;
    Ok(tool_ok(
        &serde_json::to_value(&attempt).unwrap_or_else(|_| json!({})),
    ))
}

#[derive(Deserialize)]
struct GetSpeakingFocusArgs {
    qc_level: Option<QcLevel>,
}

async fn tool_get_speaking_focus(db: &D1Database, args: Value) -> Result<Value> {
    let parsed: GetSpeakingFocusArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return Ok(tool_err(format!("Invalid get_speaking_focus args: {e}"))),
    };
    let now = Utc::now();
    let profile = db::get_profile(db)
        .await?
        .unwrap_or_else(|| db::default_profile(now));
    let active_qc = parsed.qc_level.unwrap_or(profile.active_qc_level);
    let due_chat = db::due_chat_focus(db, now).await.unwrap_or_default();
    let missed = db::list_missed_phrases(db).await.unwrap_or_default();
    let graph = load_curriculum_graph();
    let brief = build_speaking_focus(&SpeakingFocusInput {
        active_qc_level: active_qc,
        target_dialect: &profile.target_dialect,
        topics: &profile.topics,
        due_chat_focus: &due_chat,
        missed_phrases: &missed,
        recent_errors: &[],
        graph: &graph,
        now,
    });
    Ok(tool_ok(
        &serde_json::to_value(&brief).unwrap_or_else(|_| json!({})),
    ))
}

async fn tool_log_speaking_observation(db: &D1Database, args: Value) -> Result<Value> {
    let parsed: SpeakingObservationInput = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => {
            return Ok(tool_err(format!(
                "Invalid log_speaking_observation args: {e}"
            )))
        }
    };
    let now = Utc::now();
    let validated = match validate_speaking_observation(parsed, now) {
        Ok(v) => v,
        Err(msg) => return Ok(tool_err(format!("Observation firewall rejected: {msg}"))),
    };
    let metrics_json = serde_json::to_string(&validated).ok();
    let attempt = SpeakingAttempt {
        id: validated.idempotency_key.clone(),
        sequence_id: None,
        qc_level: validated.qc_level,
        sprint_round: SpeakingSprintRound::Unscripted30s,
        duration_secs: validated.duration_secs,
        audio_r2_key: None,
        self_transcript: None,
        hesitation_notes: Some(format!(
            "ai_observation({}) avoided={}",
            validated.model_id,
            validated.avoided_targets.join(",")
        )),
        rubric: CommunicativeRubric::default(),
        acoustic_metrics_json: metrics_json,
        objective_id: None,
        content_ref: Some(validated.session_id.clone()),
        content_type: Some(validated.evidence_origin.clone()),
        skill_id: None,
        created_at: now,
    };
    db::upsert_speaking_attempt(db, &attempt).await?;
    Ok(tool_ok(
        &serde_json::to_value(&validated).unwrap_or_else(|_| json!({})),
    ))
}

async fn tool_export_tutor_diff(db: &D1Database) -> Result<Value> {
    let now = Utc::now();
    let profile = db::get_profile(db)
        .await?
        .unwrap_or_else(|| db::default_profile(now));
    let md = render_tutor_diff_markdown(
        profile.active_qc_level,
        &db::list_speaking_attempts(db).await?,
        &db::list_missed_phrases(db).await?,
        &db::list_content_gaps(db).await?,
        now,
    );
    Ok(tool_ok(&json!({ "markdown": md })))
}

async fn tool_list_content_gaps(db: &D1Database) -> Result<Value> {
    let gaps = db::list_content_gaps(db).await?;
    let queue = db::list_parse_review_queue(db).await?;
    Ok(tool_ok(&json!({
        "content_gaps": gaps,
        "parse_review_queue": queue
    })))
}

#[derive(Deserialize)]
struct McpLogMediaArgs {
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

async fn tool_log_external_media(db: &D1Database, args: Value) -> Result<Value> {
    let parsed: McpLogMediaArgs = match serde_json::from_value(args) {
        Ok(p) => p,
        Err(e) => return Ok(tool_err(format!("Invalid log_external_media args: {e}"))),
    };
    let log = ExternalMediaLog {
        id: format!("med_{}", oauth::random_base64url(10)?),
        platform: parsed.platform,
        title: parsed.title,
        url: parsed.url,
        qc_level: parsed.qc_level,
        csps_level: parsed.csps_level,
        minutes_spent: parsed.minutes_spent,
        double_listen_done: parsed.double_listen_done,
        notes: parsed.notes,
        created_at: Utc::now(),
    };
    db::insert_external_media_log(db, &log).await?;
    Ok(tool_ok(
        &serde_json::to_value(&log).unwrap_or_else(|_| json!({})),
    ))
}
