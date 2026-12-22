use super::*;

pub async fn build_learning_path(db: &D1Database, input: PathHomeInput<'_>) -> Result<BuiltPath> {
    let now = input.now;
    let now_iso = now.to_rfc3339();
    let cur = input.cur;
    let profile = input.profile;

    let sequences = db::list_task_sequences(db, None).await.unwrap_or_default();
    let oral_schedule = db::list_oral_schedule(db).await.unwrap_or_default();
    let reading_headers = db::list_reading_headers(db).await.unwrap_or_default();
    let progress_rows = db::list_content_progress(db).await.unwrap_or_default();
    let recall_items = db::list_content_recall_items(db).await.unwrap_or_default();
    let due_content_recalls = if recall_items.len() < 200 {
        let mut due: Vec<db::ContentRecallItemRow> = recall_items
            .iter()
            .filter(|item| {
                item.next_review_at
                    .as_deref()
                    .is_some_and(|due_at| due_at <= now_iso.as_str())
            })
            .cloned()
            .collect();
        due.sort_by(|a, b| {
            a.next_review_at
                .cmp(&b.next_review_at)
                .then_with(|| a.exercise_id.cmp(&b.exercise_id))
        });
        due.truncate(30);
        due
    } else {
        db::list_due_content_recall_items(db, now)
            .await
            .unwrap_or_default()
    };
    let due_chat = db::list_due_chat_focus(db, now).await.unwrap_or_default();
    let clip_comprehensions = db::list_due_clip_comprehensions(db, now)
        .await
        .unwrap_or_default();
    let mut comprehension_by_exercise: HashMap<
        String,
        (&db::DueClipComprehension, ComprehensionQuestion, String),
    > = HashMap::new();
    for row in &clip_comprehensions {
        let Ok(Some(stored)) =
            crate::player::current_comprehension_questions(&row.source, &row.questions_json).await
        else {
            continue;
        };
        for question in &stored.questions {
            let exercise_id = question_exercise_id(&row.source.clip_id, &question.id);
            let review_id = stored.review_id(&question.id);
            comprehension_by_exercise.insert(exercise_id, (row, question.clone(), review_id));
        }
    }
    let missed_phrases = db::list_missed_phrases(db).await.unwrap_or_default();
    let path_clips = db::list_podcast_path_candidates(db)
        .await
        .unwrap_or_default();
    let annotation_rows = db::list_content_annotations(db, "podcast_clip")
        .await
        .unwrap_or_default();
    let persisted_tags = annotation_tags_map(&annotation_rows);
    let recent_feeds = db::list_recent_podcast_feeds(db, 4)
        .await
        .unwrap_or_default();

    let progress_map: HashMap<(String, String), &db::ContentProgressRow> = progress_rows
        .iter()
        .map(|row| ((row.content_type.clone(), row.content_id.clone()), row))
        .collect();
    let is_reviewed = |content_type: &str, content_id: &str| {
        let is_done =
            |row: &&db::ContentProgressRow| matches!(row.status.as_str(), "reviewed" | "completed");
        progress_map
            .get(&(content_type.to_string(), content_id.to_string()))
            .is_some_and(is_done)
            || (content_type == "reading"
                && progress_map.iter().any(|((kind, id), row)| {
                    kind == "reading"
                        && id
                            .strip_prefix(content_id)
                            .is_some_and(|rest| rest.starts_with(':'))
                        && is_done(row)
                }))
    };

    let links = link_sequences_to_skills(cur, &sequences);
    let seq_by_id: HashMap<&str, &tutor_core::models::TaskSequence> =
        sequences.iter().map(|s| (s.id.as_str(), s)).collect();
    let oral_by_seq: HashMap<&str, &tutor_core::models::OralScheduleState> = oral_schedule
        .iter()
        .map(|s| (s.sequence_id.as_str(), s))
        .collect();

    let annotated_clips: Vec<(&db::ImmersionClipRow, ContentTags)> = path_clips
        .iter()
        .map(|clip| {
            (
                clip,
                clip_content_tags(clip, &persisted_tags, &profile.topics),
            )
        })
        .collect();

    // --- Course track: pin in-progress private SOFAD modules below the active band ---
    let mut course_track: Vec<Value> = Vec::new();
    let mut in_progress_modules: Vec<(u8, Vec<&PracticeSkill>)> = Vec::new();
    for ep in 1..=10u8 {
        let module_skills: Vec<&PracticeSkill> = cur
            .skills
            .iter()
            .filter(|sk| is_sofad_skill(sk) && sk.episode == ep)
            .collect();
        if module_skills.is_empty() {
            continue;
        }
        let has_in_progress = module_skills.iter().any(|sk| {
            input.state_map.get(&sk.id).is_some_and(|row| {
                row.status == "in_progress"
                    || (row.sets_completed > 0 && row.advanced == 0 && row.verified_mastery == 0)
            })
        });
        if has_in_progress {
            in_progress_modules.push((ep, module_skills));
        }
    }
    let needed_reading_ids: Vec<String> = in_progress_modules
        .iter()
        .filter_map(|(ep, _)| {
            let mut readings: Vec<&db::ReadingHeaderRow> = reading_headers
                .iter()
                .filter(|r| r.episode == *ep as i64 && r.course_id.starts_with("sofad"))
                .collect();
            readings.sort_by_key(|r| (r.order_in_episode, r.id.clone()));
            readings
                .iter()
                .copied()
                .find(|r| !is_reviewed("reading", &r.id))
                .or_else(|| readings.first().copied())
                .map(|r| r.id.clone())
        })
        .collect();
    let prefetched_readings = db::list_private_lesson_readings_by_ids(db, &needed_reading_ids)
        .await
        .unwrap_or_default();
    for (ep, mut module_skills) in in_progress_modules {
        module_skills.sort_by_key(|sk| (sk.order_in_episode, sk.id.clone()));
        let primary = input
            .active_set
            .and_then(|set| {
                module_skills
                    .iter()
                    .find(|sk| sk.id == set.skill_id)
                    .copied()
            })
            .or_else(|| {
                module_skills
                    .iter()
                    .copied()
                    .find(|sk| status_for_state(input.state_map, &sk.id) == SkillStatus::InProgress)
            })
            .or_else(|| module_skills.first().copied());
        let Some(primary) = primary else { continue };
        let episode_title = cur
            .episodes
            .iter()
            .find(|e| e.episode == ep && is_sofad_episode_band(e.cefr_band))
            .map(|e| e.title.clone())
            .unwrap_or_else(|| format!("SA {ep}"));

        let mut readings: Vec<&db::ReadingHeaderRow> = reading_headers
            .iter()
            .filter(|r| r.episode == ep as i64 && r.course_id.starts_with("sofad"))
            .collect();
        readings.sort_by_key(|r| (r.order_in_episode, r.id.clone()));
        let total_readings = readings.len();
        let reviewed_count = readings
            .iter()
            .filter(|r| is_reviewed("reading", &r.id))
            .count();
        let next_reading = readings
            .iter()
            .copied()
            .find(|r| !is_reviewed("reading", &r.id))
            .or_else(|| readings.first().copied());
        let reading_step = if let Some(reading) = next_reading {
            let full = prefetched_readings.get(&reading.id);
            let body = full.map(|r| r.body_fr.as_str()).unwrap_or("");
            let tags = reading_tags(&reading.title, body, &profile.topics);
            let skill_id = reading_header_skill_id(reading);
            let workbook_page = parse_workbook_page(&reading.source_ref);
            let workbook_viewed = workbook_page.is_some_and(|page| {
                progress_map.contains_key(&("workbook_page".to_string(), format!("sa{ep}:p{page}")))
            });
            json!({
                "kind": "reading",
                "content_type": "reading",
                "content_id": reading.id,
                "title": reading.title,
                "section_kind": reading.section_kind,
                "source_ref": reading.source_ref,
                "audio_clip_id": reading.audio_clip_id,
                "reviewed": is_reviewed("reading", &reading.id),
                "reviewed_count": reviewed_count,
                "total": total_readings,
                "remaining": total_readings.saturating_sub(reviewed_count),
                "skill_id": skill_id,
                "workbook_page": workbook_page,
                "workbook_viewed": workbook_viewed,
                "tags": tags,
            })
        } else {
            json!({
                "kind": "reading",
                "content_type": "reading",
                "content_id": Value::Null,
                "title": "All module readings reviewed",
                "reviewed": true,
                "reviewed_count": reviewed_count,
                "total": total_readings,
                "remaining": 0,
            })
        };

        let primary_row = input.state_map.get(&primary.id);
        let practice_step = json!({
            "kind": "practice",
            "skill_id": primary.id,
            "title": primary.title,
            "short_label": primary.short_label,
            "status": status_for_state(input.state_map, &primary.id).as_str(),
            "sets_completed": primary_row.map(|r| r.sets_completed).unwrap_or(0),
            "last_independent_score": primary_row.map(|r| r.last_independent_score).unwrap_or(0),
            "last_set_total": primary_row.map(|r| r.last_set_total).unwrap_or(0),
            "exercise_count": primary.exercises.len(),
            "reason": practice_reason(primary, input.state_map),
            "objective_id": skill_objective_id(&primary.id),
        });

        let module_reading_ids: HashSet<&str> = readings.iter().map(|r| r.id.as_str()).collect();
        let mut module_recalls: Vec<&db::ContentRecallItemRow> = recall_items
            .iter()
            .filter(|item| {
                item.source_type == "reading"
                    && module_reading_ids.contains(item.source_id.as_str())
            })
            .collect();
        module_recalls.sort_by_key(|item| {
            (
                !item
                    .next_review_at
                    .as_deref()
                    .is_some_and(|due| due <= now_iso.as_str()),
                item.next_review_at.clone().unwrap_or_default(),
                item.exercise_id.clone(),
            )
        });
        let recall_item = module_recalls.first().copied();
        let recall_due = recall_item
            .and_then(|item| item.next_review_at.as_deref())
            .is_some_and(|due| due <= now_iso.as_str());
        let recall_step = json!({
            "kind": "recall",
            "status": if recall_item.is_some() { if recall_due { "due" } else { "scheduled" } } else { "pending" },
            "exercise_id": recall_item.map(|item| item.exercise_id.clone()),
            "title": recall_item
                .map(|item| format!(
                    "Recall from memory: {}",
                    mask_target_in_text(&item.title, &item.target_word)
                ))
                .unwrap_or_else(|| "Recall unlocks after the reading".to_string()),
            "source_type": recall_item.map(|item| item.source_type.clone()),
            "source_id": recall_item.map(|item| item.source_id.clone()),
            "due_at": recall_item.and_then(|item| item.next_review_at.clone()),
            "prompt": recall_item.map(masked_recall),
        });

        let steps = vec![
            reading_step.clone(),
            practice_step.clone(),
            recall_step.clone(),
        ];
        let module = json!({
            "id": format!("course:sa{ep}"),
            "kind": "course",
            "module_id": format!("sofad_cxn2_sa{ep}"),
            "episode": ep,
            "label": format!("SA {ep}"),
            "title": episode_title,
            "cefr_band": primary.cefr_band,
            "qc_level": primary.qc_level,
            "skill_ids": module_skills.iter().map(|sk| sk.id.clone()).collect::<Vec<_>>(),
            "primary_skill_id": primary.id,
            "status": "in_progress",
            "readings_total": total_readings,
            "readings_reviewed": reviewed_count,
            "workbook_pages_viewed": progress_rows
                .iter()
                .filter(|row| row.content_type == "workbook_page" && row.episode == Some(ep as i64))
                .count(),
            "reading": reading_step,
            "practice": practice_step,
            "recall": recall_step,
            "steps": steps,
        });
        course_track.push(module);
    }

    // --- Public/main-band skill stops ---
    let active_band = profile.active_qc_level.cefr_band();
    let mut path_skill_ids: Vec<String> = Vec::new();
    let current_skill = find_skill(cur, input.current_skill_id);
    let current_in_course = current_skill.is_some_and(|sk| {
        is_sofad_skill(sk)
            && course_track.iter().any(|module| {
                module["skill_ids"]
                    .as_array()
                    .is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(sk.id.as_str())))
            })
    });
    if !current_in_course && !input.current_skill_id.is_empty() {
        path_skill_ids.push(input.current_skill_id.to_string());
    }
    for sk in cur.skills.iter() {
        if path_skill_ids.len() >= 3 {
            break;
        }
        if path_skill_ids.iter().any(|id| id == &sk.id) {
            continue;
        }
        if sk.cefr_band != active_band || is_sofad_skill(sk) {
            continue;
        }
        let row = input.state_map.get(&sk.id);
        let status = status_for_state(input.state_map, &sk.id);
        let advanced = row.is_some_and(|r| r.advanced == 1 || r.verified_mastery == 1);
        if advanced || status == SkillStatus::Skipped {
            continue;
        }
        if current_in_course || !path_skill_ids.is_empty() {
            path_skill_ids.push(sk.id.clone());
        }
    }
    if path_skill_ids.is_empty() {
        if let Some(sk) = cur
            .skills
            .iter()
            .find(|sk| sk.cefr_band == active_band && !is_sofad_skill(sk))
        {
            path_skill_ids.push(sk.id.clone());
        }
    }

    let mut skill_stops: Vec<Value> = Vec::new();
    let mut first_skill_focus: Vec<String> = Vec::new();
    for skill_id in &path_skill_ids {
        let Some(skill) = find_skill(cur, skill_id) else {
            continue;
        };
        let focus_entries = focus_rows(input.graph_eval, &skill.id);
        let focus = focus_titles(input.graph_eval, &skill.id);
        if first_skill_focus.is_empty() {
            first_skill_focus = focus.clone();
        }
        let linked_sequence = best_sequence_for_skill(&links, &skill.id).and_then(|link| {
            let seq = seq_by_id.get(link.sequence_id.as_str())?;
            let oral = oral_by_seq.get(seq.id.as_str()).copied();
            Some(json!({
                "id": seq.id,
                "title": seq.title,
                "qc_level": seq.qc_level,
                "cefr_band": seq.cefr_band,
                "source_ref": seq.provenance.source_ref,
                "activity_pdf_url": seq.activity_pdf_url,
                "objective_id": link.objective_id,
                "match_source": link.match_source,
                "confidence": link.confidence,
                "stage": oral.map(|o| o.stage).unwrap_or(0),
                "reps": oral.map(|o| o.reps).unwrap_or(0),
                "next_due_at": oral.map(|o| o.next_due_at.to_rfc3339()),
                "completed": oral.is_some_and(|o| o.reps > 0),
            }))
        });

        let mut real_content: Vec<Value> = skill
            .authentic_media_urls
            .iter()
            .map(|link| {
                json!({
                    "kind": "authentic_link",
                    "title": link.title,
                    "url": link.url,
                    "source_note": link.source_note,
                })
            })
            .collect();

        // Readings directly linked to a private skill's episode.
        if is_sofad_skill(skill) {
            for reading in reading_headers
                .iter()
                .filter(|r| r.episode == skill.episode as i64 && r.course_id.starts_with("sofad"))
                .take(2)
            {
                real_content.push(json!({
                    "kind": "reading",
                    "reading_id": reading.id,
                    "title": reading.title,
                    "section_kind": reading.section_kind,
                    "source_ref": reading.source_ref,
                    "reviewed": is_reviewed("reading", &reading.id),
                }));
            }
        }

        // Interest/lexeme-matched path clips for this objective.
        let candidates: Vec<ListeningCandidate> = annotated_clips
            .iter()
            .map(|(clip, tags)| ListeningCandidate {
                clip_id: clip.id.clone(),
                band: clip.band.clone().unwrap_or_else(|| "A2".to_string()),
                feed_name: clip.feed_name.clone(),
                source_title: clip.source_title.clone(),
                transcript: clip.transcript.clone(),
                wpm: clip.wpm,
                due: false,
                tags: tags.clone(),
            })
            .collect();
        let order = rank_listening_candidates(
            &candidates,
            &profile.topics,
            &focus,
            &recent_feeds,
            &skill.id,
        );
        for idx in order {
            let (clip, tags) = &annotated_clips[idx];
            let skill_match = tags.skill_ids.iter().any(|s| s == &skill.id);
            let lexeme_match = tags
                .lexeme_tags
                .iter()
                .any(|tag| focus.iter().any(|f| normalize_key(f) == normalize_key(tag)));
            let topic_match = tags.topic_tags.iter().any(|tag| {
                profile
                    .topics
                    .iter()
                    .any(|p| normalize_key(p) == normalize_key(tag))
            });
            if !(skill_match || lexeme_match || topic_match) {
                continue;
            }
            let timestamps: Value =
                serde_json::from_str(&clip.word_timestamps_json).unwrap_or_else(|_| json!([]));
            real_content.push(json!({
                "kind": "podcast_clip",
                "clip_id": clip.id,
                "title": clip.source_title,
                "feed_name": clip.feed_name,
                "audio_url": format!("/api/player/audio/{}", clip.id),
                "duration_secs": ((clip.end_ms - clip.start_ms).max(0) as f64) / 1000.0,
                "wpm": clip.wpm,
                "transcript": clip.transcript,
                "word_timestamps": timestamps,
                "tags": tags,
            }));
            if real_content
                .iter()
                .filter(|value| value["kind"] == "podcast_clip")
                .count()
                >= 2
            {
                break;
            }
        }

        let row = input.state_map.get(&skill.id);
        let stop = json!({
            "id": format!("skill:{}", skill.id),
            "kind": "skill",
            "title": skill.title,
            "reason": practice_reason(skill, input.state_map),
            "label": if row.is_some_and(|r| r.sets_completed > 0) { "Practice" } else { "Start practice" },
            "skill_id": skill.id,
            "short_label": skill.short_label,
            "cefr_band": skill.cefr_band,
            "qc_level": skill.qc_level,
            "episode": skill.episode,
            "status": status_for_state(input.state_map, &skill.id).as_str(),
            "sets_completed": row.map(|r| r.sets_completed).unwrap_or(0),
            "exercise_count": skill.exercises.len(),
            "objective": objective_json(input.graph_eval, &skill.id),
            "focus_lexemes": focus_entries,
            "sequence": linked_sequence,
            "real_content": real_content,
        });
        skill_stops.push(stop);
    }

    // --- Listening stop: first-class content source, not only after segmentation errors ---
    let recurring_segmentation = has_recurring_listening_segmentation(input.recurring_rows);
    let mut current_focus = db::list_recent_glossary_lemmas(db, now, 14, 15).await;
    let skill_focus = if input.current_skill_id.is_empty() {
        first_skill_focus.clone()
    } else {
        focus_titles(input.graph_eval, input.current_skill_id)
    };
    dedupe_extend(&mut current_focus, skill_focus);
    let listening_step = if let Some(current) = find_skill(cur, input.current_skill_id) {
        crate::player::path_drill_ranked(
            db,
            current,
            recurring_segmentation,
            &profile.topics,
            &current_focus,
            &recent_feeds,
            Some(&persisted_tags),
        )
        .await
        .unwrap_or_default()
    } else {
        None
    };
    let mut listening_stop: Option<Value> = None;
    let podcast_step = listening_step.as_ref().map(|step| {
        let drill = step.get("drill").cloned().unwrap_or(Value::Null);
        let reason = step.get("reason").and_then(Value::as_str).unwrap_or("path");
        let tags = step.get("tags").cloned().unwrap_or_else(|| json!({}));
        json!({
            "skill_id": input.current_skill_id,
            "reason": reason,
            "drill": drill,
            "tags": tags,
        })
    });
    let mut course_reading_stop: Option<Value> = None;
    for module in &course_track {
        if let Some(reading) = module.get("reading") {
            if reading["content_id"].as_str().is_some()
                && reading["reviewed"].as_bool() != Some(true)
            {
                course_reading_stop = Some(reading.clone());
                break;
            }
        }
    }
    if let Some(step) = &listening_step {
        let drill = step["drill"].clone();
        let reason_code = step["reason"].as_str().unwrap_or("path");
        let title = drill["source_title"]
            .as_str()
            .or_else(|| drill["feed_name"].as_str())
            .unwrap_or("Québec clip");
        let reason = match reason_code {
            "due" => "A Québec clip is due for review. Try it without a hint.",
            "segmentation" => "Word boundaries have been tricky. Listen for one missing word.",
            _ => "Hear one real Québec clip selected for your interests and current objective.",
        };
        listening_stop = Some(json!({
            "id": format!("listening:{}", drill["clip_id"].as_str().unwrap_or("")),
            "kind": "listening",
            "title": format!("Listen: {title}"),
            "reason": reason,
            "reason_code": reason_code,
            "label": if reason_code == "due" { "Listen again" } else { "Listen now" },
            "skill_id": input.current_skill_id,
            "clip_id": step["drill"]["clip_id"],
            "drill": step["drill"],
            "tags": step["tags"],
            "due": reason_code == "due",
        }));
    } else if let Some(clip) = annotated_clips.first() {
        // Even without a curated path drill, expose an interest-matched clip as content.
        let timestamps: Value =
            serde_json::from_str(&clip.0.word_timestamps_json).unwrap_or_else(|_| json!([]));
        listening_stop = Some(json!({
            "id": format!("listening:{}", clip.0.id),
            "kind": "listening",
            "title": format!("Listen: {}", clip.0.source_title),
            "reason": "Real Québec audio from your library.",
            "reason_code": "path",
            "label": "Open clip",
            "skill_id": input.current_skill_id,
            "clip_id": clip.0.id,
            "clip": {
                "id": clip.0.id,
                "source_title": clip.0.source_title,
                "feed_name": clip.0.feed_name,
                "audio_url": format!("/api/player/audio/{}", clip.0.id),
                "transcript": clip.0.transcript,
                "word_timestamps": timestamps,
                "duration_secs": ((clip.0.end_ms - clip.0.start_ms).max(0) as f64) / 1000.0,
                "wpm": clip.0.wpm,
            },
            "tags": clip.1,
        }));
    }

    let next_reading = reading_headers.iter().find(|r| {
        r.course_id.starts_with("sofad")
            && reading_header_skill_id(r) == input.current_skill_id
            && !is_reviewed("reading", &r.id)
    });
    // Progress is newest first. A planned clip or an unopened book is not a
    // source the learner can reasonably be asked to summarize from memory.
    let speaking_ref = progress_rows.iter().find_map(|row| {
        if row.skill_id.as_deref() != Some(input.current_skill_id)
            || !matches!(row.status.as_str(), "reviewed" | "completed")
        {
            return None;
        }
        let prefix = match row.content_type.as_str() {
            "reading" => "reading",
            "podcast_clip" => "clip",
            _ => return None,
        };
        let content_ref = format!("{prefix}:{}", row.content_id);
        if is_reviewed("speaking_prompt", &content_ref) {
            return None;
        }
        let metadata: Value = serde_json::from_str(&row.metadata_json).ok()?;
        let title = metadata.get("title")?.as_str()?.to_owned();
        Some((content_ref, title))
    });
    let speaking_step = speaking_ref.map(|(content_ref, title)| {
        let skill_id = input.current_skill_id;
        let objective_id = skill_objective_id(skill_id);
        let focus = if skill_id.is_empty() {
            Vec::new()
        } else {
            focus_titles(input.graph_eval, skill_id)
        };
        let prompt = if content_ref.starts_with("reading:") {
            let target = if focus.is_empty() {
                String::new()
            } else {
                format!(" Mots cibles : {}.", focus.join(", "))
            };
            format!(
                "Résume en 60 secondes « {title} » et réutilise deux expressions du texte.{target}"
            )
        } else {
            let target = if focus.is_empty() {
                String::new()
            } else {
                format!(" Mots cibles : {}.", focus.join(", "))
            };
            format!(
                "Résume en 60 secondes l'extrait « {title} » et donne ton opinion avec deux arguments.{target}"
            )
        };
        json!({
            "id": format!("speaking:{content_ref}"),
            "kind": "speaking",
            "title": format!("Speak: {title}"),
            "reason": "Production orale liée à ce contenu et à l'objectif courant.",
            "label": "Speak 60s",
            "skill_id": skill_id,
            "objective_id": objective_id,
            "content_ref": content_ref,
            "content_type": "speaking_prompt",
            "prompt": prompt,
            "completed": false,
        })
    });

    // --- Unified recall queue: content + saved phrases + due chat + practice review ---
    let mut recall_items_for_order: Vec<RecallQueueItem> = Vec::new();
    let mut recall_json_by_id: HashMap<String, Value> = HashMap::new();

    for item in &due_content_recalls {
        let id = format!("content:{}", item.exercise_id);
        let due_at = item
            .next_review_at
            .clone()
            .unwrap_or_else(|| now_iso.clone());
        recall_items_for_order.push(RecallQueueItem {
            id: id.clone(),
            kind: RecallKind::ContentRecall,
            due_at: due_at.clone(),
            title: item.title.clone(),
            skill_id: Some(item.skill_id.clone()),
            source_id: Some(item.source_id.clone()),
        });
        let mut entry = masked_recall(item);
        if let Some(obj) = entry.as_object_mut() {
            obj.insert("id".into(), json!(id));
            obj.insert("kind".into(), json!("content_recall"));
            obj.insert("due_at".into(), json!(due_at));
        }
        recall_json_by_id.insert(id, entry);
    }

    for phrase in &missed_phrases {
        let due = phrase.next_review_at.is_none_or(|due_at| due_at <= now);
        if !due {
            continue;
        }
        let id = format!("phrase:{}", phrase.id);
        let due_at = phrase
            .next_review_at
            .map(|d| d.to_rfc3339())
            .unwrap_or_else(|| now_iso.clone());
        recall_items_for_order.push(RecallQueueItem {
            id: id.clone(),
            kind: RecallKind::SavedPhrase,
            due_at: due_at.clone(),
            title: phrase.french_phrase.clone(),
            skill_id: None,
            source_id: Some(phrase.id.clone()),
        });
        recall_json_by_id.insert(
            id.clone(),
            json!({
                "id": id,
                "kind": "saved_phrase",
                "phrase_id": phrase.id,
                "french_phrase": phrase.french_phrase,
                "english_gloss": phrase.english_gloss,
                "source_ref": phrase.provenance.source_ref,
                "audio_clip_ref": phrase.audio_clip_ref,
                "due_at": due_at,
            }),
        );
    }

    for chat in &due_chat {
        if let Some(ex) = find_exercise(cur, &chat.exercise_id) {
            let skill_title = find_skill(cur, &chat.skill_id)
                .map(|s| s.title.clone())
                .unwrap_or_else(|| "From your questions".to_string());
            let id = format!("chat:{}", chat.exercise_id);
            recall_items_for_order.push(RecallQueueItem {
                id: id.clone(),
                kind: RecallKind::ChatFocus,
                due_at: chat.due_at.clone(),
                title: skill_title.clone(),
                skill_id: Some(chat.skill_id.clone()),
                source_id: Some(chat.exercise_id.clone()),
            });
            recall_json_by_id.insert(
                id.clone(),
                json!({
                    "id": id,
                    "kind": "chat_focus",
                    "exercise_id": chat.exercise_id,
                    "skill_id": chat.skill_id,
                    "skill_title": skill_title,
                    "prompt": ex.prompt,
                    "due_at": chat.due_at,
                    "requests": chat.requests,
                    "checks": chat.checks,
                }),
            );
        }
    }

    for memory in input.memory {
        if !memory.exercise_id.starts_with("comp_") {
            continue;
        }
        let Some(due_at) = memory.next_review_at else {
            continue;
        };
        if due_at > now {
            continue;
        }
        let Some((row, question, review_id)) = comprehension_by_exercise.get(&memory.exercise_id)
        else {
            continue;
        };
        let id = format!("comprehension:{}", memory.exercise_id);
        recall_items_for_order.push(RecallQueueItem {
            id: id.clone(),
            kind: RecallKind::ComprehensionRecall,
            due_at: due_at.to_rfc3339(),
            title: question.question.clone(),
            skill_id: Some(COMPREHENSION_SKILL_ID.to_string()),
            source_id: Some(format!("{}:{}", row.source.clip_id, question.id)),
        });
        recall_json_by_id.insert(
            id.clone(),
            json!({
                "id": id,
                "kind": "comprehension_recall",
                "exercise_id": memory.exercise_id,
                "clip_id": row.source.clip_id,
                "clip_title": row.source.clip_title,
                "source_ref": row.source_ref,
                "question_id": review_id,
                "question_kind": question.kind,
                "question": question.question,
                "evidence_quote": question.evidence_quote,
                "key_ideas": question.key_ideas,
                "audio_url": format!("/api/player/audio/{}", row.source.clip_id),
                "due_at": due_at.to_rfc3339(),
            }),
        );
    }

    let mut practice_groups: HashMap<String, Value> = HashMap::new();
    for memory in input.memory {
        if memory.exercise_id.starts_with("crecall_") || memory.exercise_id.starts_with("comp_") {
            continue;
        }
        let Some(due_at) = memory.next_review_at else {
            continue;
        };
        if due_at > now {
            continue;
        }
        let Some(ex) = find_exercise(cur, &memory.exercise_id) else {
            continue;
        };
        let id = format!("practice:{}", memory.exercise_id);
        let skill_title = find_skill(cur, &memory.skill_id)
            .map(|s| s.title.clone())
            .unwrap_or_else(|| memory.skill_id.clone());
        recall_items_for_order.push(RecallQueueItem {
            id: id.clone(),
            kind: RecallKind::PracticeReview,
            due_at: due_at.to_rfc3339(),
            title: skill_title.clone(),
            skill_id: Some(memory.skill_id.clone()),
            source_id: Some(memory.exercise_id.clone()),
        });
        // One row per skill keeps the home payload small while preserving
        // the per-exercise due count for accurate badges and metrics.
        let group_id = format!("practice-group:{}", memory.skill_id);
        match practice_groups.get_mut(&group_id) {
            Some(group) => {
                let next_count = group.get("due_count").and_then(Value::as_u64).unwrap_or(0) + 1;
                group["due_count"] = json!(next_count);
                let earliest = group
                    .get("due_at")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if due_at.to_rfc3339() < earliest {
                    group["due_at"] = json!(due_at.to_rfc3339());
                }
            }
            None => {
                practice_groups.insert(
                    group_id.clone(),
                    json!({
                        "id": group_id,
                        "kind": "practice_review",
                        "grouped": true,
                        "skill_id": memory.skill_id,
                        "skill_title": skill_title,
                        "due_count": 1,
                        "due_at": due_at.to_rfc3339(),
                        "feature_tag": ex.effective_feature_tag(),
                    }),
                );
            }
        }
    }

    let recall_evidence = db::list_recall_evidence(db).await.unwrap_or_default();
    let mut recall_memory: Vec<PracticeMemoryRecord> =
        Vec::with_capacity(input.memory.len() + missed_phrases.len());
    recall_memory.extend_from_slice(input.memory);
    for phrase in &missed_phrases {
        if phrase.next_review_at.is_none_or(|due_at| due_at <= now) {
            recall_memory.push(PracticeMemoryRecord {
                exercise_id: format!("phrase:{}", phrase.id),
                skill_id: String::new(),
                stability: phrase.stability,
                difficulty: phrase.difficulty,
                reps: phrase.reps,
                lapses: phrase.lapses,
                state: phrase.state,
                last_review_at: phrase.last_review_at,
                next_review_at: phrase.next_review_at,
                last_set_id: None,
            });
        }
    }
    let ordered_recall = order_recall_queue(
        recall_items_for_order,
        &recall_memory,
        now,
        input.current_skill_id,
        &recall_evidence,
    );
    let mut recall_queue: Vec<Value> = Vec::new();
    let mut emitted_practice_skills: HashSet<String> = HashSet::new();
    for item in &ordered_recall {
        if item.kind == RecallKind::PracticeReview {
            if let Some(skill_id) = item.skill_id.as_ref() {
                if emitted_practice_skills.insert(skill_id.clone()) {
                    if let Some(group) = practice_groups.get(&format!("practice-group:{skill_id}"))
                    {
                        recall_queue.push(group.clone());
                    }
                }
            }
            continue;
        }
        if let Some(value) = recall_json_by_id.get(&item.id) {
            recall_queue.push(value.clone());
        }
    }
    let count_kind = |kind: RecallKind| {
        ordered_recall
            .iter()
            .filter(|item| item.kind == kind)
            .count()
    };
    let recall_counts = json!({
        "total_due": ordered_recall.len(),
        "content": count_kind(RecallKind::ContentRecall),
        "comprehension": count_kind(RecallKind::ComprehensionRecall),
        "saved_phrases": count_kind(RecallKind::SavedPhrase),
        "chat": count_kind(RecallKind::ChatFocus),
        "practice": count_kind(RecallKind::PracticeReview),
    });
    // A band-only fallback is reference material, not a linked learning task.
    let source_item = match best_sequence_for_skill(&links, input.current_skill_id) {
        Some(link)
            if input.active_set.is_none()
                && !input.all_skills_done
                && !current_in_course
                && link.match_source != "band_fallback"
                && seq_by_id
                    .get(link.sequence_id.as_str())
                    .is_some_and(|seq| seq.cefr_band == active_band) =>
        {
            db::next_source_item(db, &link.sequence_id).await?
        }
        _ => None,
    };
    let next_actions = rank_next_actions(&NextActionInput {
        active_set: input.active_set,
        current_skill_id: input.current_skill_id,
        all_skills_done: input.all_skills_done,
        ordered_recall: &ordered_recall,
        listening: podcast_step.as_ref().and_then(listening_action_ref),
        reading_id: next_reading.map(|r| r.id.as_str()),
        speaking_ref: speaking_step
            .as_ref()
            .and_then(|s| s["content_ref"].as_str()),
        source_item_id: source_item.as_deref(),
        last_set: input
            .state_map
            .get(input.current_skill_id)
            .map(|r| (r.last_independent_score, r.last_set_total)),
    });

    let mut stops: Vec<Value> = Vec::new();
    for module in &course_track {
        stops.push(module.clone());
    }
    for skill in &skill_stops {
        stops.push(skill.clone());
    }
    if let Some(step) = listening_stop {
        stops.push(step);
    }
    if let Some(step) = speaking_step {
        stops.push(step);
    }
    // Standalone reading stop when there is no active course module with an unreviewed reading.
    if course_reading_stop.is_none() && course_track.is_empty() {
        if let Some(reading) = reading_headers
            .iter()
            .find(|r| !is_reviewed("reading", &r.id) && r.course_id.starts_with("sofad"))
        {
            let skill_id = reading_header_skill_id(reading);
            stops.insert(
                0,
                json!({
                    "id": format!("reading:{}", reading.id),
                    "kind": "reading",
                    "title": format!("Read: {}", reading.title),
                    "reason": "Next textbook or magazine passage.",
                    "label": "Open reading",
                    "content_type": "reading",
                    "content_id": reading.id,
                    "episode": reading.episode,
                    "section_kind": reading.section_kind,
                    "source_ref": reading.source_ref,
                    "audio_clip_id": reading.audio_clip_id,
                    "skill_id": skill_id,
                    "objective_id": skill_objective_id(&skill_id),
                    "reviewed": false,
                    "workbook_page": parse_workbook_page(&reading.source_ref),
                }),
            );
        }
    }

    let json = json!({
        "course_track": course_track,
        "stops": stops,
        "recall_queue": recall_queue,
        "recall_counts": recall_counts,
        "next_actions": next_actions,
        "profile_band": active_band,
        "current_skill_id": input.current_skill_id,
        "all_skills_done": input.all_skills_done,
        "sequence_links_total": links.len(),
    });
    Ok(BuiltPath { json, podcast_step })
}

/// Loads the same unified path snapshot for compatibility endpoints (next-chunks/MCP).
pub(crate) async fn build_path_snapshot(db: &D1Database, now: DateTime<Utc>) -> Result<BuiltPath> {
    let cur = crate::practice::load_effective_practice_curriculum(db).await?;
    let states = db::list_practice_skill_states(db).await?;
    let profile = db::get_profile(db)
        .await?
        .unwrap_or_else(|| db::default_profile(now));
    let graph_eval = evaluate_embedded_graph(
        &learner_signals(&states),
        profile.active_qc_level,
        &profile.topics,
    );
    let state_map: HashMap<String, db::PracticeSkillStateRow> = states
        .into_iter()
        .map(|row| (row.skill_id.clone(), row))
        .collect();
    let active_set = db::get_practice_active_set(db).await?;
    let memory = db::list_practice_memory(db).await?;
    let recurring_rows: Vec<Value> = db
        .prepare(
            "SELECT skill_id, error_category, missed_sets FROM recurring_misses \
             ORDER BY last_miss DESC LIMIT 50",
        )
        .all()
        .await?
        .results()?;
    let next_open_skill =
        crate::practice::determine_current_skill_id(&cur, &state_map, profile.active_qc_level);
    let current_skill_id = active_set
        .as_ref()
        .map(|set| set.skill_id.clone())
        .unwrap_or(next_open_skill);
    let all_skills_done = cur.skills.iter().all(|skill| {
        state_map.get(&skill.id).is_some_and(|row| {
            row.advanced == 1
                || row.verified_mastery == 1
                || row.status == "mastered"
                || row.status == "skipped"
        })
    });
    build_learning_path(
        db,
        PathHomeInput {
            now,
            cur: &cur,
            profile: &profile,
            graph_eval: &graph_eval,
            state_map: &state_map,
            memory: &memory,
            active_set: active_set.as_ref(),
            recurring_rows: &recurring_rows,
            current_skill_id: &current_skill_id,
            all_skills_done,
        },
    )
    .await
}

pub(super) fn is_sofad_episode_band(band: tutor_core::models::CefrBand) -> bool {
    band == tutor_core::models::CefrBand::A1
}
