use super::*;

pub(super) fn listening_action_ref(step: &Value) -> Option<ListeningActionRef<'_>> {
    let skill_id = step.get("skill_id")?.as_str()?;
    let clip_id = step.get("drill")?.get("clip_id")?.as_str()?;
    let reason = match step.get("reason")?.as_str()? {
        "due" => ListeningReason::Due,
        "segmentation" => ListeningReason::Segmentation,
        "path" => ListeningReason::Path,
        _ => return None,
    };
    Some(ListeningActionRef {
        skill_id,
        clip_id,
        reason,
    })
}

pub(super) fn skill_objective_id(skill_id: &str) -> String {
    format!("skill.{skill_id}")
}

pub(super) fn is_sofad_skill(skill: &PracticeSkill) -> bool {
    skill.id.starts_with("sofad_cxn2_sa")
}

pub(super) fn reading_skill_id(reading: &db::PrivateLessonReadingRow) -> String {
    let base = format!("sofad_cxn2_sa{}", reading.episode);
    if matches!(reading.section_kind.as_str(), "savoirs" | "vocab") {
        format!("{base}_savoirs")
    } else {
        base
    }
}

pub(super) fn reading_header_skill_id(reading: &db::ReadingHeaderRow) -> String {
    let base = format!("sofad_cxn2_sa{}", reading.episode);
    if matches!(reading.section_kind.as_str(), "savoirs" | "vocab") {
        format!("{base}_savoirs")
    } else {
        base
    }
}

pub(super) fn parse_workbook_page(source_ref: &str) -> Option<u32> {
    let idx = source_ref.rfind("p. ").or_else(|| source_ref.rfind("p."))?;
    source_ref[idx..]
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .ok()
}

pub(super) fn parse_json_strings(raw: &str) -> Vec<String> {
    serde_json::from_str(raw).unwrap_or_default()
}

pub(super) fn dedupe_extend(target: &mut Vec<String>, values: impl IntoIterator<Item = String>) {
    for value in values {
        if !value.trim().is_empty() && !target.iter().any(|existing| existing == &value) {
            target.push(value);
        }
    }
}

pub(super) fn merge_tags(mut base: ContentTags, extra: ContentTags) -> ContentTags {
    dedupe_extend(&mut base.topic_tags, extra.topic_tags);
    dedupe_extend(&mut base.skill_ids, extra.skill_ids);
    dedupe_extend(&mut base.objective_ids, extra.objective_ids);
    dedupe_extend(&mut base.lexeme_tags, extra.lexeme_tags);
    base
}

pub(crate) fn annotation_tags_map(
    rows: &[db::ContentAnnotationRow],
) -> HashMap<String, ContentTags> {
    rows.iter()
        .map(|row| {
            (
                row.content_id.clone(),
                ContentTags {
                    topic_tags: parse_json_strings(&row.topic_tags_json),
                    skill_ids: parse_json_strings(&row.skill_ids_json),
                    objective_ids: parse_json_strings(&row.objective_ids_json),
                    lexeme_tags: parse_json_strings(&row.lexeme_tags_json),
                },
            )
        })
        .collect()
}

pub(crate) fn clip_content_tags(
    clip: &db::ImmersionClipRow,
    persisted: &HashMap<String, ContentTags>,
    profile_topics: &[String],
) -> ContentTags {
    if let Some(saved) = persisted.get(&clip.id) {
        if !saved.skill_ids.is_empty() || !saved.lexeme_tags.is_empty() {
            let combined = format!(
                "{} {} {}",
                clip.feed_name, clip.source_title, clip.transcript
            );
            let topic_tags =
                tutor_core::practice::path::topic_tags_for_text(&combined, profile_topics);
            let mut merged = saved.clone();
            for tag in topic_tags {
                if !merged.topic_tags.iter().any(|existing| existing == &tag) {
                    merged.topic_tags.push(tag);
                }
            }
            return merged;
        }
    }
    let computed = annotate_content_with_graph(
        &format!("{} {}", clip.feed_name, clip.source_title),
        &clip.transcript,
        profile_topics,
    );
    match persisted.get(&clip.id) {
        Some(saved) => merge_tags(computed, saved.clone()),
        None => computed,
    }
}

pub(super) fn objective_status_label(
    status: tutor_core::curriculum_graph::ObjectiveStatus,
) -> &'static str {
    use tutor_core::curriculum_graph::ObjectiveStatus;
    match status {
        ObjectiveStatus::Locked => "locked",
        ObjectiveStatus::Available => "available",
        ObjectiveStatus::InProgress => "in_progress",
        ObjectiveStatus::Mastered => "mastered",
    }
}

pub(super) fn is_low_value_focus_word(title: &str) -> bool {
    matches!(
        normalize_key(title).as_str(),
        "etre"
            | "avoir"
            | "pas"
            | "plus"
            | "peu"
            | "puis"
            | "bien"
            | "que"
            | "qui"
            | "quoi"
            | "sur"
            | "sous"
            | "dans"
            | "pour"
            | "par"
            | "avec"
            | "sans"
            | "chez"
            | "vers"
            | "un"
            | "une"
            | "des"
            | "de"
            | "du"
            | "au"
            | "aux"
            | "a"
            | "en"
            | "le"
            | "la"
            | "les"
            | "ce"
            | "cet"
            | "cette"
            | "ces"
            | "tout"
            | "toute"
            | "tous"
            | "toutes"
            | "tres"
            | "aussi"
            | "alors"
            | "autre"
            | "autres"
            | "comme"
            | "mon"
            | "ma"
            | "mes"
            | "son"
            | "sa"
            | "ses"
            | "notre"
            | "votre"
            | "leur"
            | "leurs"
            | "on"
            | "il"
            | "elle"
            | "ils"
            | "elles"
            | "je"
            | "tu"
            | "nous"
            | "vous"
            | "me"
            | "te"
            | "se"
            | "ne"
            | "y"
            | "lui"
            | "dont"
            | "ou"
            | "quand"
            | "comment"
            | "pourquoi"
            | "quel"
            | "quelle"
            | "ca"
            | "cela"
            | "celui"
            | "celle"
            | "ceux"
            | "celles"
            | "meme"
            | "encore"
            | "deja"
            | "toujours"
            | "jamais"
            | "rien"
            | "personne"
            | "maintenant"
            | "ici"
            | "voila"
            | "oui"
            | "non"
            | "si"
            | "un peu"
            | "bien sur"
    )
}

pub(super) fn focus_rows(graph_eval: &EvaluatedGraph, skill_id: &str) -> Vec<Value> {
    let mut rows: Vec<(&'static str, f64, f64, &'static str, &'static str)> = graph_eval
        .objectives
        .iter()
        .zip(graph_eval.states.iter())
        .filter(|(objective, _)| {
            matches!(
                objective.kind,
                ObjectiveKind::Lexeme | ObjectiveKind::Expression
            ) && objective.skill_ids.contains(&skill_id)
                && !is_low_value_focus_word(objective.title)
        })
        .map(|(objective, state)| {
            (
                objective.title,
                state.mastery_probability,
                state.priority_score,
                objective.id,
                objective_status_label(state.status),
            )
        })
        .collect();
    rows.sort_by(|a, b| {
        b.2.total_cmp(&a.2)
            .then_with(|| a.1.total_cmp(&b.1))
            .then_with(|| a.0.cmp(b.0))
    });
    rows.truncate(5);
    rows.into_iter()
        .map(|(title, mastery, priority, id, status)| {
            json!({
                "id": id,
                "title": title,
                "status": status,
                "mastery_probability": mastery,
                "priority_score": priority,
            })
        })
        .collect()
}

pub(super) fn focus_titles(graph_eval: &EvaluatedGraph, skill_id: &str) -> Vec<String> {
    focus_lexeme_titles(
        &graph_eval
            .objectives
            .iter()
            .zip(graph_eval.states.iter())
            .filter(|(objective, _)| {
                matches!(
                    objective.kind,
                    ObjectiveKind::Lexeme | ObjectiveKind::Expression
                ) && objective.skill_ids.contains(&skill_id)
                    && !is_low_value_focus_word(objective.title)
            })
            .map(|(objective, state)| {
                (
                    objective.title.to_string(),
                    state.mastery_probability,
                    state.priority_score,
                )
            })
            .collect::<Vec<_>>(),
        5,
    )
}

/// Highest-priority learner lexeme gaps across the graph, used as a fallback
/// when a private SOFAD skill has no direct graph skill link.
pub(super) fn global_gap_titles(graph_eval: &EvaluatedGraph, limit: usize) -> Vec<String> {
    focus_lexeme_titles(
        &graph_eval
            .objectives
            .iter()
            .zip(graph_eval.states.iter())
            .filter(|(objective, state)| {
                matches!(
                    objective.kind,
                    ObjectiveKind::Lexeme | ObjectiveKind::Expression
                ) && state.mastery_probability < graph_eval.mastery_threshold
                    && !is_low_value_focus_word(objective.title)
            })
            .map(|(objective, state)| {
                (
                    objective.title.to_string(),
                    state.mastery_probability,
                    state.priority_score,
                )
            })
            .collect::<Vec<_>>(),
        limit,
    )
}

pub(super) fn status_for_state(
    state_map: &HashMap<String, db::PracticeSkillStateRow>,
    skill_id: &str,
) -> SkillStatus {
    state_map
        .get(skill_id)
        .map(|row| SkillStatus::from_str_lossy(&row.status))
        .unwrap_or(SkillStatus::NotStarted)
}

pub(super) fn practice_reason(
    skill: &PracticeSkill,
    state_map: &HashMap<String, db::PracticeSkillStateRow>,
) -> String {
    let Some(row) = state_map.get(&skill.id) else {
        return skill.one_sentence_rule.clone();
    };
    if row.last_set_total == 0 {
        return skill.one_sentence_rule.clone();
    }
    let needs_reps = row.last_set_total > 1
        && row.last_independent_score < (row.last_set_total as f64 * 0.8).ceil() as u32;
    format!(
        "Last set: {}/{} unaided. {}{}",
        row.last_independent_score,
        row.last_set_total,
        if needs_reps {
            "Retry missed patterns; aim for 80% without help. "
        } else {
            ""
        },
        skill.one_sentence_rule
    )
}

pub(super) fn mask_target_in_text(text: &str, target: &str) -> String {
    if target.trim().is_empty() {
        return text.to_string();
    }
    let target_chars: Vec<char> = target.chars().flat_map(char::to_lowercase).collect();
    if target_chars.is_empty() {
        return text.to_string();
    }
    // Map each char in `text` to its byte offset and lowercased char(s) so
    // slicing is always UTF-8 safe even when `to_lowercase()` changes byte length.
    let mut lower_chars: Vec<char> = Vec::with_capacity(text.len());
    let mut byte_starts: Vec<usize> = Vec::with_capacity(text.len());
    let mut byte_ends: Vec<usize> = Vec::with_capacity(text.len());
    for (byte_idx, ch) in text.char_indices() {
        let end_idx = byte_idx + ch.len_utf8();
        for lch in ch.to_lowercase() {
            lower_chars.push(lch);
            byte_starts.push(byte_idx);
            byte_ends.push(end_idx);
        }
    }
    let mut out = String::with_capacity(text.len());
    let mut last_byte = 0usize;
    let mut i = 0usize;
    let tlen = target_chars.len();
    while i + tlen <= lower_chars.len() {
        if lower_chars[i..i + tlen] == target_chars[..] {
            let match_start = byte_starts[i];
            let match_end = byte_ends[i + tlen - 1];
            if match_start >= last_byte {
                out.push_str(&text[last_byte..match_start]);
                out.push_str("___");
                last_byte = match_end;
                i += tlen;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&text[last_byte..]);
    out
}

pub(super) fn masked_recall(item: &db::ContentRecallItemRow) -> Value {
    json!({
        "exercise_id": item.exercise_id,
        "skill_id": item.skill_id,
        "source_type": item.source_type,
        "source_id": item.source_id,
        "title": mask_target_in_text(&item.title, &item.target_word),
        "source_ref": item.source_ref,
        "before": item.before_text,
        "after": item.after_text,
        "hint": item.hint,
        "target_len": item.target_len,
        "audio_url": item.audio_url,
        "clip_id": item.clip_id,
        "next_review_at": item.next_review_at,
        "memory_state": item.memory_state,
    })
}

pub(super) fn reading_tags(title: &str, body: &str, profile_topics: &[String]) -> ContentTags {
    annotate_content_with_graph(title, body, profile_topics)
}

pub(super) fn objective_json(graph_eval: &EvaluatedGraph, skill_id: &str) -> Option<Value> {
    graph_eval
        .competency_for_skill(skill_id)
        .map(|(objective, state)| compact_objective(objective, state))
}

pub(crate) async fn load_profile_weights(
    db: &D1Database,
    now: DateTime<Utc>,
) -> (LearnerProfile, FsrsWeights) {
    let profile = db::get_profile(db)
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| db::default_profile(now));
    let weights = FsrsWeights::from_json_opt(profile.fsrs_weights_json.as_deref());
    (profile, weights)
}

/// When a practice skill set completes, advance its linked Francium/task sequence so
/// sequence state and skill mastery stay in sync under one planner.
pub(crate) async fn sync_skill_completion_sequence(
    db: &D1Database,
    cur: &PracticeCurriculum,
    skill_id: &str,
    now: DateTime<Utc>,
) -> Result<()> {
    let sequences = db::list_task_sequences(db, None).await.unwrap_or_default();
    if sequences.is_empty() {
        return Ok(());
    }
    let links = link_sequences_to_skills(cur, &sequences);
    let Some(link) = best_sequence_for_skill(&links, skill_id) else {
        return Ok(());
    };
    let Some(seq) = sequences.iter().find(|seq| seq.id == link.sequence_id) else {
        return Ok(());
    };
    let existing = db::get_oral_schedule(db, &seq.id).await?;
    let next =
        tutor_core::planner::advance_oral_schedule(&seq.id, seq.qc_level, existing.as_ref(), now);
    db::upsert_oral_schedule(db, &next).await?;
    Ok(())
}

pub(crate) async fn preferred_lexemes_for_skill(db: &D1Database, skill_id: &str) -> Vec<String> {
    if skill_id.trim().is_empty() {
        return Vec::new();
    }
    let now = Utc::now();
    let mut preferred = db::list_recent_glossary_lemmas(db, now, 14, 15).await;
    let profile = db::get_profile(db)
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| db::default_profile(now));
    let states = db::list_practice_skill_states(db).await.unwrap_or_default();
    let graph = evaluate_embedded_graph(
        &learner_signals(&states),
        profile.active_qc_level,
        &profile.topics,
    );
    let titles = focus_titles(&graph, skill_id);
    let extra = if titles.is_empty() {
        global_gap_titles(&graph, 40)
    } else {
        titles
    };
    dedupe_extend(&mut preferred, extra);
    preferred
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn ensure_content_recall(
    db: &D1Database,
    now: DateTime<Utc>,
    profile: &LearnerProfile,
    weights: &FsrsWeights,
    exercise_id: &str,
    skill_id: &str,
    source_type: &str,
    source_id: &str,
    title: &str,
    source_ref: &str,
    body_text: &str,
    drill: &PodcastListeningDrill,
    audio_url: Option<String>,
    clip_id: Option<String>,
) -> Result<Option<Value>> {
    let item = db::ContentRecallItemRow {
        exercise_id: exercise_id.to_string(),
        skill_id: skill_id.to_string(),
        source_type: source_type.to_string(),
        source_id: source_id.to_string(),
        title: title.to_string(),
        source_ref: source_ref.to_string(),
        body_text: body_text.to_string(),
        before_text: drill.before.clone(),
        after_text: drill.after.clone(),
        target_word: drill.target_word.clone(),
        hint: drill.hint.clone(),
        target_len: drill.target_len as i64,
        expected_bucket: "short".to_string(),
        audio_url,
        clip_id,
        created_at: now.to_rfc3339(),
        next_review_at: None,
        last_review_at: None,
        memory_state: None,
    };
    let inserted = db::upsert_content_recall_item(db, &item).await?;
    if inserted {
        let encoding_id = oauth::random_base64url(24)?;
        db::insert_passage_encounter(
            db,
            &encoding_id,
            "content_encoding",
            &item.source_type,
            &item.source_id,
            Some(item.exercise_id.as_str()),
            &item.skill_id,
            now,
        )
        .await?;
    }
    if db::get_practice_memory(db, exercise_id).await?.is_none() {
        let transition = schedule_initial_content_recall(now, profile.desired_retention, weights);
        db::upsert_practice_memory_transition(db, exercise_id, skill_id, &transition).await?;
    }
    let saved = db::get_content_recall_item(db, exercise_id).await?;
    Ok(saved.as_ref().map(masked_recall))
}

const DEFAULT_PODCAST_SKILL: &str = "podcast_active_listening";

pub(super) async fn allowed_podcast_skills(
    db: &D1Database,
    clip_id: &str,
    title: &str,
    transcript: &str,
) -> Result<Vec<String>> {
    if let Some(item) = db::get_content_recall_item_for_source(db, "podcast_clip", clip_id).await? {
        return Ok(vec![item.skill_id]);
    }
    if let Some(annotation) = db::get_content_annotation(db, "podcast_clip", clip_id).await? {
        return Ok(serde_json::from_str(&annotation.skill_ids_json).unwrap_or_default());
    }
    let profile = db::get_profile(db)
        .await?
        .unwrap_or_else(|| db::default_profile(Utc::now()));
    let tags = annotate_content_with_graph(title, transcript, &profile.topics);
    db::upsert_content_annotation(
        db,
        &db::ContentAnnotationRow {
            content_type: "podcast_clip".to_string(),
            content_id: clip_id.to_string(),
            topic_tags_json: json!(tags.topic_tags).to_string(),
            skill_ids_json: json!(tags.skill_ids).to_string(),
            objective_ids_json: json!(tags.objective_ids).to_string(),
            lexeme_tags_json: json!(tags.lexeme_tags).to_string(),
            updated_at: Utc::now().to_rfc3339(),
        },
    )
    .await?;
    Ok(tags.skill_ids)
}

pub(crate) async fn resolve_podcast_skill(
    db: &D1Database,
    clip_id: &str,
    title: &str,
    transcript: &str,
    requested: Option<&str>,
) -> Result<Option<String>> {
    let mut allowed = Vec::new();
    for skill in allowed_podcast_skills(db, clip_id, title, transcript).await? {
        if (skill == DEFAULT_PODCAST_SKILL
            || crate::practice::curriculum_has_skill(db, &skill).await?)
            && !allowed.contains(&skill)
        {
            allowed.push(skill);
        }
    }
    if allowed.is_empty() {
        allowed.push(DEFAULT_PODCAST_SKILL.to_string());
    }
    match requested {
        Some(skill) if allowed.iter().any(|candidate| candidate == skill) => {
            Ok(Some(skill.to_string()))
        }
        Some(_) => Ok(None),
        None => Ok(allowed.first().cloned()),
    }
}

pub(crate) async fn mark_clip_reviewed_and_schedule(
    db: &D1Database,
    clip: &MediaClip,
    path_skill: Option<&str>,
    now: DateTime<Utc>,
) -> Result<Option<Value>> {
    mark_clip_reviewed_and_schedule_with_drill(db, clip, path_skill, None, None, now).await
}

pub(crate) async fn mark_clip_reviewed_and_schedule_with_drill(
    db: &D1Database,
    clip: &MediaClip,
    path_skill: Option<&str>,
    checked_drill: Option<&PodcastListeningDrill>,
    checked_transition: Option<&tutor_core::fsrs::ReviewTransition>,
    now: DateTime<Utc>,
) -> Result<Option<Value>> {
    let source = db::get_source_by_id(db, &clip.source_id).await?;
    let source_title = source
        .as_ref()
        .map(|s| s.title.clone())
        .unwrap_or_else(|| "Québec podcast".to_string());
    let source_ref = format!("{source_title} — {}", clip.id);
    let Some(skill_id) =
        resolve_podcast_skill(db, &clip.id, &source_title, &clip.transcript, path_skill).await?
    else {
        return Err(worker::Error::RustError("Invalid path_skill".into()));
    };
    let (profile, weights) = load_profile_weights(db, now).await;
    let owned_drill;
    let drill = match checked_drill {
        Some(existing) => existing,
        None => {
            let preferred = preferred_lexemes_for_skill(db, &skill_id).await;
            let Some(built) =
                build_podcast_listening_drill_with_targets(&clip.id, &clip.transcript, &preferred)
            else {
                return Ok(None);
            };
            owned_drill = built;
            &owned_drill
        }
    };
    let progress = db::ContentProgressRow {
        content_type: "podcast_clip".to_string(),
        content_id: clip.id.clone(),
        skill_id: Some(skill_id.clone()),
        episode: None,
        status: "reviewed".to_string(),
        source_ref: Some(source_ref.clone()),
        metadata_json: json!({
            "title": source_title,
            "feed_name": source.as_ref().map(|s| s.title.clone()),
            "updated_from": "podcast_drill",
        })
        .to_string(),
        completed_at: Some(now.to_rfc3339()),
        updated_at: now.to_rfc3339(),
    };
    let _ = db::upsert_content_progress(db, &progress).await;
    let exercise_id = format!("crecall_clip_{}", clip.id);
    let saved = ensure_content_recall(
        db,
        now,
        &profile,
        &weights,
        &exercise_id,
        &skill_id,
        "podcast_clip",
        &clip.id,
        &source_title,
        &source_ref,
        &drill.full_transcript,
        drill,
        Some(format!("/api/player/audio/{}", clip.id)),
        Some(clip.id.clone()),
    )
    .await?;
    // Keep the clip's canonical practice_memory card synchronized with the
    // podcast listening check so the main feed never tracks two diverging cards.
    if let Some(transition) = checked_transition {
        db::upsert_practice_memory_transition(db, &exercise_id, &skill_id, transition).await?;
    }
    Ok(saved)
}
