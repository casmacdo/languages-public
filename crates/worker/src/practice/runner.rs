use super::*;

#[derive(Deserialize, Default)]
struct StartPracticeBody {
    repair_id: Option<String>,
    skill_id: Option<String>,
    mode: Option<PracticeMode>,
    #[serde(default)]
    familiar: bool,
    #[serde(default)]
    force_new: bool,
}

pub async fn handle_practice_start(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: StartPracticeBody = serde_json::from_str(&body).unwrap_or_default();
    let db = ctx.env.d1("DB")?;
    let now = Utc::now();
    let cur = load_effective_practice_curriculum(&db).await?;

    // Always resume an unfinished set before starting another unless explicitly forced/switched
    if !payload.force_new {
        if let Some((mut existing_set, snapshot, _)) = db::practice_snapshot(&db).await? {
            let same_skill = payload
                .skill_id
                .as_deref()
                .is_none_or(|id| id == existing_set.skill_id);
            let same_mode = payload.mode.is_none_or(|m| m == existing_set.mode);
            if !existing_set.finished && same_skill && same_mode {
                if let Some((sk, ex, cal)) = current_slot_payload(&cur, &existing_set) {
                    let presentation = new_presentation(&cur, &mut existing_set)?;
                    if presentation.id.is_some()
                        && !db::commit_practice_presentation(
                            &db,
                            &snapshot,
                            &existing_set,
                            now,
                            vec![],
                            &presentation,
                        )
                        .await?
                    {
                        return Response::error("Practice changed", 409);
                    }
                    return Response::from_json(&json!({
                        "resumed": true,
                        "set": existing_set,
                        "skill": compact_runner_skill_dto(sk),
                        "exercise": ex,
                        "calendar": cal,
                        "presentation_id": presentation.id,
                        "audio_refs": presentation.refs(),
                    }));
                }
                return Response::error("Saved exercise unavailable; set preserved", 409);
            }
        }
    }

    let states = db::list_practice_skill_states(&db).await?;
    let state_map: HashMap<String, db::PracticeSkillStateRow> = states
        .into_iter()
        .map(|s| (s.skill_id.clone(), s))
        .collect();
    let profile = db::get_profile(&db).await?;
    let active_qc_level = profile
        .as_ref()
        .map(|p| p.active_qc_level)
        .unwrap_or(QcLevel::Qc3);

    let memory = db::list_practice_memory(&db).await?;
    let recall_evidence = db::list_recall_evidence(&db).await.unwrap_or_default();
    let mode = payload.mode.unwrap_or(PracticeMode::Standard);

    let target_skill_id = payload.skill_id.unwrap_or_else(|| {
        let current = determine_current_skill_id(&cur, &state_map, active_qc_level);
        if mode == PracticeMode::DelayedReview {
            let mut due: Vec<_> = memory
                .iter()
                .filter(|m| {
                    !m.exercise_id.starts_with("crecall_")
                        && !m.exercise_id.starts_with("comp_")
                        && m.next_review_at.is_some_and(|d| d <= now)
                        && find_exercise(&cur, &m.exercise_id).is_some()
                })
                .collect();
            tutor_core::practice::path::rank_due_cards(&mut due, now, &current, &recall_evidence);
            if let Some(card) = due.first() {
                return card.skill_id.clone();
            }
        }
        current
    });

    let existing_row = state_map.get(&target_skill_id);
    let sets_completed = existing_row.map(|r| r.sets_completed).unwrap_or(0);
    let recent_errs = db::list_recent_error_categories_for_skill(&db, &target_skill_id).await?;
    let (prior_ids, probe_due) = db::practice_exposure_history(&db, &target_skill_id, now).await?;
    let set_id = format!("pset_{}", oauth::random_base64url(10)?);

    let Some(mut set) = tutor_core::practice::engine::build_practice_set_ranked(
        &cur,
        &target_skill_id,
        mode,
        &memory,
        &recent_errs,
        &prior_ids,
        payload.familiar,
        sets_completed,
        set_id,
        &recall_evidence,
        probe_due,
        now,
    ) else {
        return Response::error("Unknown skill_id", 404);
    };

    if let Some(id) = payload.repair_id {
        tutor_core::practice::engine::lead_with_repair(&mut set, &cur, &id);
    }
    if matches!(
        mode,
        PracticeMode::Standard | PracticeMode::Targeted | PracticeMode::MoreReps
    ) && !payload.familiar
    {
        for id in db::due_chat_focus(&db, now).await? {
            if let Some(ex) = find_exercise(&cur, &id) {
                if focus::schedule(&mut set, &cur, ex, false) {
                    break;
                }
            }
        }
    }
    let presentation = new_presentation(&cur, &mut set)?;
    db::save_practice_active_set(&db, &set, &presentation, now).await?;

    let cur_status = existing_row
        .map(|r| SkillStatus::from_str_lossy(&r.status))
        .unwrap_or(SkillStatus::NotStarted);
    if mode != PracticeMode::DelayedReview
        && matches!(cur_status, SkillStatus::NotStarted | SkillStatus::Skipped)
    {
        db::upsert_practice_skill_state(
            &db,
            &db::PracticeSkillStateRow {
                skill_id: target_skill_id.clone(),
                status: SkillStatus::InProgress.as_str().to_string(),
                sets_completed,
                last_independent_score: existing_row.map(|r| r.last_independent_score).unwrap_or(0),
                last_set_total: existing_row.map(|r| r.last_set_total).unwrap_or(0),
                best_independent_score: existing_row.map(|r| r.best_independent_score).unwrap_or(0),
                updated_at: now.to_rfc3339(),
                advanced: existing_row.map(|r| r.advanced).unwrap_or(0),
                verified_mastery: existing_row.map(|r| r.verified_mastery).unwrap_or(0),
                independent_production_status: existing_row
                    .map(|r| r.independent_production_status.clone())
                    .unwrap_or_else(|| "pending".to_string()),
            },
        )
        .await?;
    }

    let Some((sk, ex, cal)) = current_slot_payload(&cur, &set) else {
        return Response::error("Set has no exercises", 500);
    };

    Response::from_json(&json!({
        "resumed": false,
        "set": set,
        "skill": compact_runner_skill_dto(sk),
        "exercise": ex,
        "calendar": cal,
        "presentation_id": presentation.id,
        "audio_refs": presentation.refs(),
    }))
}

#[derive(Deserialize)]
pub(super) struct CheckPracticeBody {
    set_id: String,
    presentation_id: Option<String>,
    response_text: String,
    #[serde(default)]
    used_hint: bool,
    self_check_passed: Option<bool>,
    request_id: Option<String>,
    slot_index: Option<usize>,
    assistance: Option<AssistanceFlags>,
    first_hint_ms: Option<u32>,
    first_check_ms: Option<u32>,
    #[serde(default)]
    prompt_played: bool,
    // Capability only. The client cannot select or change its treatment.
    repair_policy: Option<u8>,
    // Optional local trial toggles, stored only as bounded attempt metadata.
    lab: Option<tutor_core::practice::intelligence::PracticeLabFlags>,
}

pub async fn handle_practice_observe(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    // Browser JSON snapshots have a known size. Reject unbounded streams
    // before buffering; parse_observation also checks the decoded byte count.
    if req
        .headers()
        .get("Content-Length")?
        .and_then(|s| s.parse::<usize>().ok())
        .is_none_or(|n| n > tutor_core::practice::intelligence::MAX_OBSERVATION_BYTES)
        || req.headers().has("Content-Encoding")?
    {
        return Response::error("Invalid observation size", 413);
    }
    let body = req.text().await?;
    let Some(clean) = tutor_core::practice::intelligence::parse_observation(&body) else {
        return Response::error("Invalid observation", 400);
    };
    let db = ctx.env.d1("DB")?;
    let now = Utc::now().to_rfc3339();
    if clean["kind"] == "audio" {
        if !db::record_practice_audio(&db, &clean, &now).await? {
            return Response::error("Invalid observation", 400);
        }
        return Response::from_json(&json!({ "ok": true }));
    }
    if clean["kind"] == "audio_exposure" {
        if !db::record_practice_audio_exposure(&db, &clean, &now).await? {
            return Response::error("Invalid observation", 400);
        }
        return Response::from_json(&json!({ "ok": true }));
    }
    let results = db.batch(vec![
        db::prepare_learning_observation(&db, &clean, &now)?,
        db.prepare("DELETE FROM learning_observations \
                    WHERE coalesce(updated_at,created_at) < strftime('%Y-%m-%dT%H:%M:%S','now','-90 days')"),
    ]).await?;
    let accepted = results
        .first()
        .ok_or_else(|| worker::Error::RustError("Missing observation write result".into()))?
        .meta()?
        .and_then(|meta| meta.changes)
        == Some(1);
    if !accepted {
        return Response::error("Invalid observation", 400);
    }
    Response::from_json(&json!({ "ok": true }))
}

#[derive(Deserialize, Default)]
struct AssistPracticeBody {
    set_id: String,
    presentation_id: Option<String>,
    slot_index: Option<usize>,
    assistance: Option<AssistanceFlags>,
    current_draft: Option<String>,
    exposure_kind: Option<String>,
}

pub async fn handle_practice_assist(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: AssistPracticeBody = serde_json::from_str(&body).unwrap_or_default();
    let db = ctx.env.d1("DB")?;
    let now = Utc::now();

    let Some((mut set, snapshot, presentation_id)) = db::practice_snapshot(&db).await? else {
        return Response::error("No active practice set", 404);
    };
    if payload.set_id != set.set_id || payload.slot_index != Some(set.current_idx) {
        return Response::error("Practice changed", 409);
    }
    if payload.presentation_id.as_deref() != presentation_id.as_deref() {
        return Response::error("Practice changed", 409);
    }
    if payload
        .exposure_kind
        .as_deref()
        .is_some_and(|kind| !matches!(kind, "help" | "source" | "reveal" | "audio"))
    {
        return Response::error("Invalid exposure kind", 400);
    }
    // Device speech and older clients have no versioned clip receipt. They
    // can reset spacing after a check, never merge flags or replace a draft.
    if payload.exposure_kind.as_deref() == Some("audio") {
        if !set
            .slots
            .get(set.current_idx)
            .is_some_and(|slot| slot.first_attempt_done)
        {
            return Response::error("Unchecked audio", 400);
        }
        let event_id = format!("pex_{}", oauth::random_base64url(16)?);
        let result = db::prepare_practice_exposure_event(
            &db,
            &set,
            presentation_id.as_deref(),
            "audio",
            &event_id,
            now,
            Some(&snapshot),
        )?
        .run()
        .await?;
        if result.meta()?.and_then(|m| m.changes) != Some(1) {
            return Response::error("Practice changed", 409);
        }
        return Response::from_json(&json!({"ok": true}));
    }

    let mut writes = Vec::new();
    if let Some(slot_snapshot) = set.slots.get(set.current_idx).cloned() {
        let kind = payload.exposure_kind.as_deref().unwrap_or_else(|| {
            if payload
                .assistance
                .as_ref()
                .is_some_and(|flags| flags.revealed_solution)
            {
                "reveal"
            } else {
                "help"
            }
        });
        if let Some(flags) = payload.assistance {
            if flags.is_assisted() {
                let event_id = format!("pex_{}", oauth::random_base64url(16)?);
                writes.push(db::prepare_practice_exposure_event(
                    &db,
                    &set,
                    presentation_id.as_deref(),
                    kind,
                    &event_id,
                    now,
                    Some(&snapshot),
                )?);
                if slot_snapshot.first_attempt_done {
                    if !db::post_check_exposure_exists(
                        &db,
                        presentation_id.as_deref(),
                        &set.set_id,
                        &slot_snapshot.exercise_id,
                    )
                    .await?
                    {
                        return Response::error("Practice changed", 409);
                    }
                    writes.push(db::prepare_post_check_exposure(
                        &db,
                        &snapshot,
                        presentation_id.as_deref(),
                        &set.set_id,
                        &slot_snapshot.exercise_id,
                        now,
                    )?);
                }
            }
            if !slot_snapshot.completed {
                if let Some(slot) = set.slots.get_mut(set.current_idx) {
                    slot.assistance.merge_from(flags);
                }
            }
        }
        if !slot_snapshot.completed {
            if let Some(draft) = payload.current_draft {
                if let Some(slot) = set.slots.get_mut(set.current_idx) {
                    slot.current_draft = Some(draft);
                }
            }
        }
    }
    if !db::commit_practice_step(&db, &snapshot, &set, now, writes).await? {
        return Response::error("Practice changed", 409);
    }
    Response::from_json(&json!({
        "ok": true,
        "stale_ignored": false,
        "set": set,
        "presentation_id": presentation_id,
    }))
}

pub async fn handle_practice_check(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: CheckPracticeBody = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid check payload: {e}"), 400),
    };
    let db = ctx.env.d1("DB")?;
    let now = Utc::now();
    let cur = load_effective_practice_curriculum(&db).await?;

    let Some((mut set, snapshot, presentation_id)) = db::practice_snapshot(&db).await? else {
        return Response::error("No active practice set", 404);
    };
    if payload.set_id != set.set_id || payload.slot_index != Some(set.current_idx) {
        return Response::error("Practice changed", 409);
    }
    if payload.presentation_id.as_deref() != presentation_id.as_deref() {
        return Response::error("Practice changed", 409);
    }
    let Some(slot) = set.slots.get(set.current_idx).cloned() else {
        return Response::error("Practice set already at end", 400);
    };
    let Some(ex) = find_exercise(&cur, &slot.exercise_id) else {
        return Response::error("Exercise not found", 404);
    };

    if slot.completed || slot.retry_limit_reached() {
        return Response::error("Already checked", 409);
    }
    let mut grade = grade_answer(ex, &payload.response_text, payload.self_check_passed);
    let repair =
        tutor_core::practice::grader::sentence_repair(ex, &payload.response_text, &mut grade);

    let mut assist = payload.assistance.unwrap_or_default();
    if payload.used_hint {
        assist.used_hint_or_example = true;
    }

    let (profile, fsrs_weights) = crate::learning_path::load_profile_weights(&db, now).await;
    let existing_mem = db::get_practice_memory(&db, &ex.id).await?;
    let update = record_slot_submission_with_fsrs(
        &mut set,
        ex,
        &cur,
        &grade,
        assist,
        payload.request_id.as_deref(),
        &payload.response_text,
        existing_mem.as_ref(),
        profile.desired_retention,
        &fsrs_weights,
        now,
    );

    if let Some(ref upd) = update {
        if upd.duplicate_ignored {
            return Response::from_json(&json!({
                "grade": grade,
                "update": upd,
                "set": set,
                "duplicate_ignored": true,
                "stale_ignored": false,
            }));
        }

        if upd.attempt_consumed {
            let mut writes = Vec::new();
            let att_id = format!("patt_{}", oauth::random_base64url(10)?);
            if payload.repair_policy == Some(1)
                && presentation_id.is_some()
                && upd.is_first_attempt
                && tutor_core::practice::engine::retry_eligible(&set)
            {
                // The first character of the server's random base64url suffix
                // has 64 equiprobable values. Don't use any learner-supplied ID.
                let coin = matches!(att_id.as_bytes()[5], b'A'..=b'Z' | b'a'..=b'f');
                set.slots[set.current_idx].retry_arm = db::retry_history(&db, &ex.id)
                    .await?
                    .and_then(|history| history.assign(coin));
            }
            let updated_slot = set.slots.get(set.current_idx).cloned().unwrap_or(slot);
            writes.push(db::prepare_focus_attempt(
                &db,
                &snapshot,
                &ex.id,
                upd.is_first_attempt
                    && upd.independent_first_pass
                    && !updated_slot.is_uncertain
                    && !updated_slot.is_requeued_error
                    && !updated_slot.is_remediation,
                now,
            )?);
            // Optional client observations belong to the attempt only, never
            // to the grading flags, active set, or memory update.
            let mut detail = json!(upd.assistance);
            detail["policy"] = json!(2);
            if let Some(lab) = payload.lab {
                // Explicit all-off is distinct from older clients with unknown settings.
                detail["lab"] = if lab.any_enabled() {
                    json!(lab)
                } else {
                    json!({})
                };
            }
            // A correction returned with the check is post-grade exposure, not
            // pre-check help. Keep its boundary in the same guarded batch even
            // if the browser closes before it can acknowledge the display.
            let solution_offered = !grade.passed && updated_slot.retry_limit_reached();
            if solution_offered {
                detail["solution_offered"] = json!(true);
            }
            if ex.prompt_audio.is_none() {
                detail["prompt_mode"] = json!("text");
            } else if payload.prompt_played {
                detail["prompt_mode"] = json!("audio");
            }
            if updated_slot.is_remediation || updated_slot.is_requeued_error {
                detail["remedial"] = json!(true);
            }
            if updated_slot.held_out && upd.is_first_attempt {
                detail["held_out"] = json!(true);
            }
            if let Some(check) = payload
                .first_check_ms
                .filter(|&ms| upd.is_first_attempt && ms <= 180_000)
            {
                detail["first_check_ms"] = json!(check);
                if let Some(hint) = payload
                    .first_hint_ms
                    .filter(|&ms| upd.assistance.used_hint_or_example && ms <= check)
                {
                    detail["first_hint_ms"] = json!(hint);
                }
            }
            if upd.is_first_attempt {
                if let Some(arm) = updated_slot.retry_arm {
                    detail["retry_arm"] = json!(arm);
                }
                if let Some(id) = presentation_id.as_deref() {
                    detail["observation_id"] = json!(id);
                }
            }
            let assist_json = serde_json::to_string(&detail).ok();
            let tt_str = ex.effective_task_type().as_str();
            writes.push(db::prepare_practice_attempt(
                &db,
                &snapshot,
                &att_id,
                &set.set_id,
                &ex.id,
                &updated_slot.skill_id,
                &payload.response_text,
                upd.is_first_attempt,
                upd.assistance.is_assisted(),
                grade.passed,
                updated_slot.is_fresh_production,
                updated_slot.is_review,
                grade.error_category,
                upd.fsrs_update.as_ref().map(|f| f.grade.as_u8()),
                payload.request_id.as_deref(),
                Some(tt_str),
                Some(upd.assistance.is_assisted()),
                assist_json.as_deref(),
                Some(grade.verdict.as_str()),
                updated_slot.is_delayed_first,
                updated_slot.initial_draft.as_deref(),
                Some(ex.effective_feature_tag()),
                ex.expected_token_bucket(),
                upd.fsrs_update.as_ref().and_then(|f| f.predicted_retention),
                now,
            )?);
            if solution_offered {
                writes.push(db::prepare_post_check_exposure(
                    &db,
                    &snapshot,
                    presentation_id.as_deref(),
                    &set.set_id,
                    &ex.id,
                    now,
                )?);
            }

            if let Some(ref fsrs) = upd.fsrs_update {
                writes.push(db::prepare_practice_memory(
                    &db,
                    fsrs,
                    &set.set_id,
                    &snapshot,
                )?);
            }

            if upd.is_first_attempt
                && !grade.passed
                && !grade.self_assessed_only
                && !updated_slot.is_requeued_error
                && !updated_slot.is_remediation
            {
                if let Some(cat) = grade.error_category {
                    let err_id = format!("perr_{}", oauth::random_base64url(10)?);
                    writes.push(db::prepare_practice_error_log(
                        &db,
                        &snapshot,
                        &err_id,
                        cat,
                        &ex.prompt,
                        &payload.response_text,
                        &grade.expected_primary,
                        now,
                    )?);
                }
            }

            let committed = db::commit_practice_step(&db, &snapshot, &set, now, writes).await?;
            if !committed {
                return Response::error("Practice changed", 409);
            }
        } else if !db::commit_practice_step(&db, &snapshot, &set, now, vec![]).await? {
            return Response::error("Practice changed", 409);
        }
    }

    let explanations =
        tutor_core::practice::grader::answer_explanations(ex, &grade.expected_primary);
    Response::from_json(&json!({
        "grade": grade,
        "repair": repair,
        "update": update,
        "set": set,
        "explanation": explanations.map(|(en, _)| en),
        "explanation_fr": explanations.map(|(_, fr)| fr),
        "duplicate_ignored": false,
        "stale_ignored": false,
    }))
}

#[derive(Deserialize, Default)]
struct AdvancePracticeBody {
    set_id: String,
    presentation_id: Option<String>,
    slot_index: Option<usize>,
    #[serde(default)]
    dismiss_intro: bool,
    #[serde(default)]
    reveal_and_skip: bool,
    #[serde(default)]
    defer_remaining: bool,
}

pub async fn handle_practice_advance(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: AdvancePracticeBody = serde_json::from_str(&body).unwrap_or_default();
    let db = ctx.env.d1("DB")?;
    let now = Utc::now();
    let cur = load_effective_practice_curriculum(&db).await?;

    let Some((mut set, snapshot, presentation_id)) = db::practice_snapshot(&db).await? else {
        return Response::error("No active practice set", 404);
    };

    if payload.set_id != set.set_id || payload.slot_index != Some(set.current_idx) {
        return Response::error("Practice changed", 409);
    }
    if payload.presentation_id.as_deref() != presentation_id.as_deref() {
        return Response::error("Practice changed", 409);
    }
    if payload.dismiss_intro {
        set.intro_dismissed = true;
        let next_presentation = new_presentation(&cur, &mut set)?;
        if !db::commit_practice_presentation(&db, &snapshot, &set, now, vec![], &next_presentation)
            .await?
        {
            return Response::error("Practice changed", 409);
        }
        let Some((sk, ex, cal)) = current_slot_payload(&cur, &set) else {
            return Response::error("Exercise not found", 404);
        };
        return Response::from_json(&json!({
            "finished": false,
            "set": set,
            "skill": compact_runner_skill_dto(sk),
            "exercise": ex,
            "calendar": cal,
            "presentation_id": next_presentation.id,
            "audio_refs": next_presentation.refs(),
        }));
    }

    let mut writes = Vec::new();
    if payload.defer_remaining && !evaluate_set_completion(&set).can_early_advance {
        return Response::error("Not eligible for early advancement", 409);
    }
    let completed = set.slots.get(set.current_idx).is_some_and(|s| s.completed);
    if !payload.defer_remaining && payload.reveal_and_skip == completed {
        return Response::error("Practice changed", 409);
    }
    if payload.reveal_and_skip {
        if let Some(slot_snapshot) = set.slots.get(set.current_idx).cloned() {
            if let Some(slot) = set.slots.get_mut(set.current_idx) {
                slot.assistance.revealed_solution = true;
            }
            let event_id = format!("pex_{}", oauth::random_base64url(16)?);
            writes.push(db::prepare_practice_exposure_event(
                &db,
                &set,
                presentation_id.as_deref(),
                "reveal",
                &event_id,
                now,
                Some(&snapshot),
            )?);
            if slot_snapshot.first_attempt_done {
                writes.push(db::prepare_post_check_exposure(
                    &db,
                    &snapshot,
                    presentation_id.as_deref(),
                    &set.set_id,
                    &slot_snapshot.exercise_id,
                    now,
                )?);
            } else {
                if let Some(ex) = find_exercise(&cur, &slot_snapshot.exercise_id) {
                    let expected_primary = ex
                        .accepted
                        .first()
                        .cloned()
                        .or_else(|| ex.model_answer.clone())
                        .unwrap_or_default();
                    let synthetic_fail = GradeResult {
                        passed: false,
                        verdict: GradeVerdict::GrammarError,
                        attempt_consumed: true,
                        is_open_task: ex.effective_task_type()
                            == tutor_core::practice::TaskType::SelfAssessedOpen,
                        needs_self_check: false,
                        self_assessed_only: false,
                        expected_primary,
                        matched_text: None,
                        accent_only_issue: false,
                        quebec_variant_used: false,
                        register_note: None,
                        reason: "Solution revealed before independent recall.".into(),
                        repair_clue: None,
                        error_category: Some(ex.default_error_category),
                        error_severity: ErrorSeverity::Major,
                        diff: vec![],
                        open_criteria_results: vec![],
                        model_answer: ex.model_answer.clone(),
                        model_answer_origin: ex.model_answer_origin,
                    };
                    let reveal_req_id = format!("reveal_{}_{}", set.set_id, slot_snapshot.slot_id);
                    let (profile, fsrs_weights) =
                        crate::learning_path::load_profile_weights(&db, now).await;
                    let existing_mem = db::get_practice_memory(&db, &ex.id).await?;
                    if let Some(upd) = record_slot_submission_with_fsrs(
                        &mut set,
                        ex,
                        &cur,
                        &synthetic_fail,
                        AssistanceFlags {
                            revealed_solution: true,
                            ..Default::default()
                        },
                        Some(&reveal_req_id),
                        "",
                        existing_mem.as_ref(),
                        profile.desired_retention,
                        &fsrs_weights,
                        now,
                    ) {
                        if upd.attempt_consumed && !upd.duplicate_ignored {
                            writes.push(db::prepare_focus_attempt(
                                &db, &snapshot, &ex.id, false, now,
                            )?);
                            let att_id = format!("patt_{}", oauth::random_base64url(10)?);
                            let mut detail = json!(upd.assistance);
                            if slot_snapshot.is_remediation || slot_snapshot.is_requeued_error {
                                detail["remedial"] = json!(true);
                            }
                            let assist_json = serde_json::to_string(&detail).ok();
                            writes.push(db::prepare_practice_attempt(
                                &db,
                                &snapshot,
                                &att_id,
                                &set.set_id,
                                &ex.id,
                                &slot_snapshot.skill_id,
                                "",
                                upd.is_first_attempt,
                                true,
                                false,
                                slot_snapshot.is_fresh_production,
                                slot_snapshot.is_review,
                                Some(ex.default_error_category),
                                upd.fsrs_update.as_ref().map(|f| f.grade.as_u8()),
                                Some(&reveal_req_id),
                                Some(ex.effective_task_type().as_str()),
                                Some(true),
                                assist_json.as_deref(),
                                Some("revealed_skip"),
                                slot_snapshot.is_delayed_first,
                                slot_snapshot.initial_draft.as_deref(),
                                Some(ex.effective_feature_tag()),
                                ex.expected_token_bucket(),
                                upd.fsrs_update.as_ref().and_then(|f| f.predicted_retention),
                                now,
                            )?);

                            if let Some(ref fsrs) = upd.fsrs_update {
                                writes.push(db::prepare_practice_memory(
                                    &db,
                                    fsrs,
                                    &set.set_id,
                                    &snapshot,
                                )?);
                            }
                        }
                    }
                }
            }
            if let Some(slot) = set.slots.get_mut(set.current_idx) {
                slot.completed = true;
            }
        }
    }

    let finished = if payload.defer_remaining {
        set.deferred_assessment = true;
        set.finished = true;
        true
    } else {
        advance_set_cursor(&mut set)
    };
    if finished {
        let summary = evaluate_set_completion(&set);
        let repair = if summary.should_advance {
            None
        } else {
            #[derive(Deserialize)]
            struct Dispute {
                exercise_id: String,
            }
            let disputed = db.prepare("SELECT DISTINCT exercise_id FROM learner_feedback WHERE resolved_at IS NULL AND exercise_id IS NOT NULL AND category IN ('grading','audio','content')")
                .all().await?.results::<Dispute>()?.into_iter().map(|r|r.exercise_id).collect();
            tutor_core::practice::engine::repair_focus(&set, &disputed)
        };
        let existing = db::get_practice_skill_state(&db, &set.skill_id).await?;
        let prev_sets = existing.as_ref().map(|r| r.sets_completed).unwrap_or(0);
        let prev_best = existing
            .as_ref()
            .map(|r| r.best_independent_score)
            .unwrap_or(0);
        let prev_status = existing
            .as_ref()
            .map(|r| SkillStatus::from_str_lossy(&r.status))
            .unwrap_or(SkillStatus::InProgress);
        let prev_adv = existing.as_ref().is_some_and(|r| r.advanced == 1);
        let prev_ver = existing.as_ref().is_some_and(|r| r.verified_mastery == 1)
            || prev_status == SkillStatus::Mastered;

        let is_verified = prev_ver || summary.verified_mastery;
        let is_advanced = prev_adv || is_verified || summary.advanced;
        let new_status = if is_verified {
            SkillStatus::Mastered
        } else {
            SkillStatus::InProgress
        };
        let score_u32 = summary.independent_first_correct as u32;
        if set.mode != PracticeMode::DelayedReview {
            writes.push(db::prepare_practice_skill_state(
                &db,
                &db::PracticeSkillStateRow {
                    skill_id: set.skill_id.clone(),
                    status: new_status.as_str().to_string(),
                    sets_completed: prev_sets.saturating_add(1),
                    last_independent_score: score_u32,
                    last_set_total: summary.total_skill_items as u32,
                    best_independent_score: prev_best.max(score_u32),
                    updated_at: now.to_rfc3339(),
                    advanced: i64::from(is_advanced),
                    verified_mastery: i64::from(is_verified),
                    independent_production_status: if is_verified {
                        "verified".to_string()
                    } else {
                        summary.independent_production_status.clone()
                    },
                },
                Some(&snapshot),
            )?);
        }
        if !db::commit_practice_step(&db, &snapshot, &set, now, writes).await? {
            return Response::error("Practice changed", 409);
        }
        if set.mode != PracticeMode::DelayedReview {
            crate::learning_path::sync_skill_completion_sequence(&db, &cur, &set.skill_id, now)
                .await?;
        }

        let states = db::list_practice_skill_states(&db).await?;
        let state_map: HashMap<String, db::PracticeSkillStateRow> = states
            .into_iter()
            .map(|s| (s.skill_id.clone(), s))
            .collect();
        let profile = db::get_profile(&db).await?;
        let active_qc_level = profile
            .as_ref()
            .map(|p| p.active_qc_level)
            .unwrap_or(QcLevel::Qc3);
        let next_skill_id = determine_current_skill_id(&cur, &state_map, active_qc_level);

        return Response::from_json(&json!({
            "finished": true,
            "summary": summary,
            "repair_focus": repair,
            "next_skill_id": next_skill_id,
        }));
    }

    let next_presentation = new_presentation(&cur, &mut set)?;
    if !db::commit_practice_presentation(&db, &snapshot, &set, now, writes, &next_presentation)
        .await?
    {
        return Response::error("Practice changed", 409);
    }
    let Some((sk, ex, cal)) = current_slot_payload(&cur, &set) else {
        return Response::error("Exercise not found", 404);
    };
    Response::from_json(&json!({
        "finished": false,
        "set": set,
        "skill": compact_runner_skill_dto(sk),
        "exercise": ex,
        "calendar": cal,
        "presentation_id": next_presentation.id,
        "audio_refs": next_presentation.refs(),
    }))
}

#[derive(Deserialize, Default)]
struct SkipSkillBody {
    skip: Option<bool>,
}

pub async fn handle_practice_skip(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let Some(skill_id) = ctx.param("skill_id").cloned() else {
        return Response::error("Missing skill_id", 400);
    };
    let body = req.text().await?;
    let payload: SkipSkillBody = serde_json::from_str(&body).unwrap_or_default();
    let db = ctx.env.d1("DB")?;
    let cur = load_effective_practice_curriculum(&db).await?;
    if find_skill(&cur, &skill_id).is_none() {
        return Response::error("Unknown skill_id", 404);
    }

    let now = Utc::now();
    let existing = db::get_practice_skill_state(&db, &skill_id).await?;
    let cur_status = existing
        .as_ref()
        .map(|r| SkillStatus::from_str_lossy(&r.status))
        .unwrap_or(SkillStatus::NotStarted);
    let do_skip = payload.skip.unwrap_or(cur_status != SkillStatus::Skipped);
    let new_status = if do_skip {
        SkillStatus::Skipped
    } else {
        SkillStatus::NotStarted
    };

    db::upsert_practice_skill_state(
        &db,
        &db::PracticeSkillStateRow {
            skill_id: skill_id.clone(),
            status: new_status.as_str().to_string(),
            sets_completed: existing.as_ref().map(|r| r.sets_completed).unwrap_or(0),
            last_independent_score: existing
                .as_ref()
                .map(|r| r.last_independent_score)
                .unwrap_or(0),
            last_set_total: existing.as_ref().map(|r| r.last_set_total).unwrap_or(0),
            best_independent_score: existing
                .as_ref()
                .map(|r| r.best_independent_score)
                .unwrap_or(0),
            updated_at: now.to_rfc3339(),
            advanced: existing.as_ref().map(|r| r.advanced).unwrap_or(0),
            verified_mastery: existing.as_ref().map(|r| r.verified_mastery).unwrap_or(0),
            independent_production_status: existing
                .as_ref()
                .map(|r| r.independent_production_status.clone())
                .unwrap_or_else(|| "pending".to_string()),
        },
    )
    .await?;

    if let Some(active) = db::get_practice_active_set(&db).await? {
        if active.skill_id == skill_id {
            db::clear_practice_active_set(&db).await?;
        }
    }

    let states = db::list_practice_skill_states(&db).await?;
    let state_map: HashMap<String, db::PracticeSkillStateRow> = states
        .into_iter()
        .map(|s| (s.skill_id.clone(), s))
        .collect();
    let profile = db::get_profile(&db).await?;
    let active_qc_level = profile
        .as_ref()
        .map(|p| p.active_qc_level)
        .unwrap_or(QcLevel::Qc3);
    let next_skill_id = determine_current_skill_id(&cur, &state_map, active_qc_level);

    Response::from_json(&json!({
        "skill_id": skill_id,
        "status": new_status,
        "next_skill_id": next_skill_id,
    }))
}

pub async fn handle_practice_audio(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let Some(filename) = ctx.param("filename").cloned() else {
        return Response::error("Missing filename", 400);
    };
    if filename.is_empty()
        || filename.len() > 160
        || filename.contains("..")
        || !filename
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
    {
        return Response::error("Invalid audio filename", 400);
    }
    let content_type = if filename.ends_with(".mp3") {
        "audio/mpeg"
    } else if filename.ends_with(".wav") {
        "audio/wav"
    } else if filename.ends_with(".ogg") || filename.ends_with(".opus") {
        "audio/ogg"
    } else {
        return Response::error("Unsupported audio extension", 400);
    };

    let assets = ctx.env.assets("ASSETS")?;
    let mut url = req.url()?;
    url.set_path(&format!("/audio/practice/{filename}"));
    url.set_query(None);
    let resp = assets.fetch(url.as_str(), None).await?;
    let status = resp.status_code();
    if status >= 400 {
        return Ok(resp);
    }
    let headers = worker::Headers::new();
    headers.set("Content-Type", content_type)?;
    headers.set("Cache-Control", "public, max-age=86400")?;
    let (_, body) = resp.into_parts();
    Ok(Response::from_body(body)?
        .with_status(status)
        .with_headers(headers))
}
