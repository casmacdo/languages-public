use super::*;

pub async fn handle_practice_home(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let db = ctx.env.d1("DB")?;
    let now = Utc::now();
    let cur = load_effective_practice_curriculum(&db).await?;

    let states = db::list_practice_skill_states(&db).await?;
    let memory = db::list_practice_memory(&db).await?;
    let profile = db::get_profile(&db).await?;
    let fsrs_weights = tutor_core::fsrs::FsrsWeights::from_json_opt(
        profile
            .as_ref()
            .and_then(|p| p.fsrs_weights_json.as_deref()),
    );
    let signals = learner_signals_with_memory(&states, &memory, &fsrs_weights, now);
    let state_map: HashMap<String, db::PracticeSkillStateRow> = states
        .into_iter()
        .map(|s| (s.skill_id.clone(), s))
        .collect();
    let active_qc_level = profile
        .as_ref()
        .map(|p| p.active_qc_level)
        .unwrap_or(QcLevel::Qc3);
    let mut interests: Vec<String> = profile
        .as_ref()
        .map(|p| p.topics.clone())
        .unwrap_or_default();
    interests.extend(crate::registry_practice::active_personal_relevance_terms(&db, now).await);
    let graph_eval = evaluate_embedded_graph(&signals, active_qc_level, &interests);

    let active_set = db::get_practice_active_set(&db).await?;
    let presentation_id = active_set
        .as_ref()
        .and_then(|set| set.presentation_id.as_deref());
    let audio_refs = match (
        presentation_id,
        active_set
            .as_ref()
            .and_then(|s| current_slot_payload(&cur, s)),
    ) {
        (Some(id), Some((_, exercise, _))) => db::practice_audio_refs(&db, id, exercise).await?,
        _ => HashMap::new(),
    };
    let delayed_retention = db::compute_delayed_retention_stats(&db).await?;
    let retrieval_days = db::list_retrieval_days(&db).await?;
    let retrieval_streak =
        tutor_core::practice::attention::summarize_retrieval_streak(&retrieval_days, now);
    let chat_progress: Option<serde_json::Value> = db
        .prepare("SELECT count(*) AS topics, count(recalled_at) AS recalled, \
                  count(CASE WHEN recalled_at IS NULL AND due_at<=?1 THEN 1 END) AS due FROM chat_focus")
        .bind(&[db::js_str(&now.to_rfc3339())])?.first(None).await?;
    let recurring_rows: Vec<serde_json::Value> = db
        .prepare("SELECT skill_id, error_category, missed_sets FROM recurring_misses ORDER BY last_miss DESC LIMIT 50")
        .all()
        .await?
        .results()?;
    let recurring = recurring_rows.first().cloned();
    let due_reviews_count = memory
        .iter()
        .filter(|m| {
            !m.exercise_id.starts_with("crecall_")
                && !m.exercise_id.starts_with("comp_")
                && m.next_review_at.is_some_and(|d| d <= now)
        })
        .count();

    let next_open_skill_id = determine_next_unadvanced_skill_id_with_eval(
        &cur,
        &state_map,
        active_qc_level,
        Some(&graph_eval),
    );
    let all_skills_done = next_open_skill_id.is_none() && !cur.skills.is_empty();
    let current_skill_id = active_set
        .as_ref()
        .map(|s| s.skill_id.clone())
        .or(next_open_skill_id)
        .unwrap_or_else(|| cur.skills.last().map(|s| s.id.clone()).unwrap_or_default());

    let mut detail_skill_ids: HashSet<&str> = HashSet::new();
    detail_skill_ids.insert(current_skill_id.as_str());
    if let Some(set) = active_set.as_ref() {
        detail_skill_ids.insert(set.skill_id.as_str());
    }
    let mut skill_dtos: Vec<serde_json::Value> = Vec::with_capacity(cur.skills.len());
    let mut mastered_count = 0usize;
    let mut advanced_count = 0usize;
    let mut skipped_count = 0usize;
    for sk in &cur.skills {
        let row = state_map.get(&sk.id);
        let st = row
            .map(|r| SkillStatus::from_str_lossy(&r.status))
            .unwrap_or(SkillStatus::NotStarted);
        let verified_mastery =
            row.is_some_and(|r| r.verified_mastery == 1) || st == SkillStatus::Mastered;
        let advanced = row.is_some_and(|r| r.advanced == 1) || verified_mastery;
        if verified_mastery {
            mastered_count += 1;
        } else if advanced {
            advanced_count += 1;
        }
        if st == SkillStatus::Skipped {
            skipped_count += 1;
        }
        let base = json!({
            "id": &sk.id,
            "episode": sk.episode,
            "order_in_episode": sk.order_in_episode,
            "title": &sk.title,
            "short_label": &sk.short_label,
            "cefr_band": sk.cefr_band,
            "qc_level": sk.qc_level,
            "one_sentence_rule": &sk.one_sentence_rule,
            "exercise_count": sk.exercises.len(),
            "status": st,
            "sets_completed": row.map(|r| r.sets_completed).unwrap_or(0),
            "last_independent_score": row.map(|r| r.last_independent_score).unwrap_or(0),
            "last_set_total": row.map(|r| r.last_set_total).unwrap_or(0),
            "best_independent_score": row.map(|r| r.best_independent_score).unwrap_or(0),
            "advanced": advanced,
            "verified_mastery": verified_mastery,
            "independent_production_status": row
                .map(|r| r.independent_production_status.clone())
                .unwrap_or_else(|| "pending".to_string()),
        });
        if detail_skill_ids.contains(sk.id.as_str()) {
            let mut full = base;
            if let Some(obj) = full.as_object_mut() {
                obj.insert(
                    "contrasting_examples".into(),
                    json!(&sk.contrasting_examples),
                );
                obj.insert("help_bullets".into(), json!(&sk.help_bullets));
                obj.insert("source".into(), json!(&sk.source));
                obj.insert("vocab_audio".into(), json!(&sk.vocab_audio));
                obj.insert(
                    "authentic_media_urls".into(),
                    json!(&sk.authentic_media_urls),
                );
            }
            skill_dtos.push(full);
        } else {
            skill_dtos.push(base);
        }
    }
    let total_exercises: usize = cur.skills.iter().map(|s| s.exercises.len()).sum();

    let active_runner = active_set.as_ref().and_then(|set| {
        current_slot_payload(&cur, set).and_then(|(sk, ex, cal)| {
            // Reuse the detailed skill DTO already sent in `skills` instead of
            // repeating the full curriculum skill (including all exercises).
            let skill_dto = skill_dtos
                .iter()
                .find(|dto| dto.get("id").and_then(Value::as_str) == Some(sk.id.as_str()))?;
            Some(json!({
                "set": set,
                "skill": skill_dto,
                "exercise": ex,
                "calendar": cal,
                "presentation_id": presentation_id,
                "audio_refs": audio_refs,
            }))
        })
    });

    let mut skill_objectives = serde_json::Map::new();
    let mut raw_skill_lexemes: HashMap<&str, Vec<(&'static str, f64)>> = HashMap::new();
    for (objective, state) in graph_eval.objectives.iter().zip(graph_eval.states.iter()) {
        match objective.kind {
            ObjectiveKind::Competency => {
                // Home only renders these objective fields in the source drawer;
                // keep the full compact objective for /api/curriculum/map.
                let summary = json!({
                    "id": objective.id,
                    "kind": "competency",
                    "title": objective.title,
                    "status": state.status,
                    "mastery_probability": state.mastery_probability,
                    "priority_score": state.priority_score,
                    "blocked_by_count": state.blocked_by.len(),
                });
                for skill_id in objective.skill_ids {
                    skill_objectives.insert((*skill_id).to_string(), summary.clone());
                }
            }
            ObjectiveKind::Lexeme | ObjectiveKind::Expression => {
                for skill_id in objective.skill_ids {
                    raw_skill_lexemes
                        .entry(*skill_id)
                        .or_default()
                        .push((objective.title, state.priority_score));
                }
            }
            _ => {}
        }
    }
    let skill_lexemes: serde_json::Map<String, serde_json::Value> = raw_skill_lexemes
        .into_iter()
        .map(|(skill_id, mut lexemes)| {
            lexemes.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));
            lexemes.truncate(5);
            let titles: Vec<&str> = lexemes.into_iter().map(|(title, _)| title).collect();
            (skill_id.to_string(), json!(titles))
        })
        .collect();
    let recommended_objective = graph_eval
        .recommended_objective()
        .map(|(objective, state)| compact_objective(objective, state));
    let recommended_objective_id = graph_eval
        .recommended_objective()
        .map(|(objective, _)| objective.id);
    let curriculum_graph = json!({
        "active_qc_level": graph_eval.active_qc_level,
        "mastery_threshold": graph_eval.mastery_threshold,
        "prerequisite_threshold": graph_eval.prerequisite_threshold,
        "weights": graph_eval.weights,
        "mastered_count": graph_eval.mastered_count,
        "in_progress_count": graph_eval.in_progress_count,
        "available_count": graph_eval.available_count,
        "locked_count": graph_eval.locked_count,
        "total_count": graph_eval.total_count,
        "recommended_objective_id": recommended_objective_id,
        "recommended_skill_id": graph_eval.recommended_skill_id,
        "recommended": recommended_objective,
        "skill_objectives": skill_objectives,
        "skill_lexemes": skill_lexemes,
    });
    let path_profile = profile.clone().unwrap_or_else(|| db::default_profile(now));
    let built_path = crate::learning_path::build_learning_path(
        &db,
        crate::learning_path::PathHomeInput {
            now,
            cur: &cur,
            profile: &path_profile,
            graph_eval: &graph_eval,
            state_map: &state_map,
            memory: &memory,
            active_set: active_set.as_ref(),
            recurring_rows: &recurring_rows,
            current_skill_id: &current_skill_id,
            all_skills_done,
        },
    )
    .await?;
    let today = now.format("%Y-%m-%d").to_string();
    let practice_targets = json!({
        "daily_minutes": path_profile.daily_minutes,
        "today_retrieval_done": daily_retrieval_done(&retrieval_streak, &today),
        "retrieval_days_last_7": retrieval_streak.days_last_7,
        "weekly_retrieval_days_target": WEEKLY_RETRIEVAL_DAYS_TARGET,
        "advancement_unaided_ratio": ADVANCEMENT_MIN_INDEPENDENT_RATIO,
        "advancement_min_independent_sentences": ADVANCEMENT_MIN_FRESH_PRODUCTION,
    });
    let verified_stream = crate::registry_practice::home_stream_signals(&db, now).await;
    Response::from_json(&json!({
        "podcast_step": built_path.podcast_step,
        "verified_stream": verified_stream,
        "learning_path": built_path.json,
        "recall_counts": built_path.json.get("recall_counts").cloned(),
        "plan_date": today,
        "profile": {
            "active_qc_level": path_profile.active_qc_level,
            "cefr_estimate": path_profile.cefr_estimate,
            "track_mode": path_profile.track_mode,
            "daily_chunk_budget": path_profile.daily_chunk_budget,
            "daily_minutes": path_profile.daily_minutes,
            "target_dialect": &path_profile.target_dialect,
            "strict_publisher_only": path_profile.strict_publisher_only,
        },
        "practice_targets": practice_targets,
        "current_skill_id": current_skill_id,
        "all_skills_done": all_skills_done,
        "mastered_count": mastered_count,
        "advanced_count": advanced_count,
        "skipped_count": skipped_count,
        "total_skills": cur.skills.len(),
        "total_exercises": total_exercises,
        "due_reviews_count": due_reviews_count,
        "delayed_retention": delayed_retention,
        "retrieval_streak": retrieval_streak,
        "chat_progress": chat_progress,
        "recurring": recurring,
        "recurring_misses": recurring_rows,
        "active_runner": active_runner,
        "episodes": cur.episodes,
        "skills": skill_dtos,
        "calendars": cur.calendars,
        "upcoming_roadmap": cur.upcoming_roadmap,
        "curriculum_graph": curriculum_graph,
    }))
}
