use crate::db;
use crate::oauth;
use crate::practice::{compact_objective, has_recurring_listening_segmentation, learner_signals};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use tutor_core::curriculum_graph::{evaluate_embedded_graph, EvaluatedGraph, ObjectiveKind};
use tutor_core::fsrs::{FsrsWeights, MemoryState};
use tutor_core::models::{LearnerProfile, MediaClip};
use tutor_core::practice::comprehension::{
    parse_stored_questions, question_exercise_id, ComprehensionQuestion, COMPREHENSION_SKILL_ID,
};
use tutor_core::practice::curriculum::{find_exercise, find_skill};
use tutor_core::practice::engine::{ActivePracticeSet, PracticeMemoryRecord, SkillStatus};
use tutor_core::practice::path::{
    annotate_content_with_graph, best_sequence_for_skill, focus_lexeme_titles,
    link_sequences_to_skills, normalize_key, order_recall_queue, rank_listening_candidates,
    ContentTags, ListeningCandidate, RecallKind, RecallQueueItem,
};
use tutor_core::practice::podcast_drill::{
    build_podcast_listening_drill_with_targets, build_reading_recall_drill,
    grade_podcast_listening_answer, schedule_content_recall, schedule_initial_content_recall,
    PodcastListeningDrill,
};
use tutor_core::practice::{PracticeCurriculum, PracticeSkill};
use worker::{D1Database, Request, Response, Result, RouteContext};

pub(crate) struct PathHomeInput<'a> {
    pub now: DateTime<Utc>,
    pub cur: &'a PracticeCurriculum,
    pub profile: &'a LearnerProfile,
    pub graph_eval: &'a EvaluatedGraph,
    pub state_map: &'a HashMap<String, db::PracticeSkillStateRow>,
    pub memory: &'a [PracticeMemoryRecord],
    pub active_set: Option<&'a ActivePracticeSet>,
    pub recurring_rows: &'a [serde_json::Value],
    pub current_skill_id: &'a str,
    pub all_skills_done: bool,
}

pub(crate) struct BuiltPath {
    pub json: Value,
    pub podcast_step: Option<Value>,
}

fn unauthorized() -> Result<Response> {
    Ok(Response::from_json(&json!({ "error": "Unauthorized" }))?.with_status(401))
}

fn skill_objective_id(skill_id: &str) -> String {
    format!("skill.{skill_id}")
}

fn is_sofad_skill(skill: &PracticeSkill) -> bool {
    skill.id.starts_with("sofad_cxn2_sa")
}

fn reading_skill_id(reading: &db::PrivateLessonReadingRow) -> String {
    let base = format!("sofad_cxn2_sa{}", reading.episode);
    if matches!(reading.section_kind.as_str(), "savoirs" | "vocab") {
        format!("{base}_savoirs")
    } else {
        base
    }
}

fn reading_header_skill_id(reading: &db::ReadingHeaderRow) -> String {
    let base = format!("sofad_cxn2_sa{}", reading.episode);
    if matches!(reading.section_kind.as_str(), "savoirs" | "vocab") {
        format!("{base}_savoirs")
    } else {
        base
    }
}

fn parse_workbook_page(source_ref: &str) -> Option<u32> {
    let idx = source_ref.rfind("p. ").or_else(|| source_ref.rfind("p."))?;
    source_ref[idx..]
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .ok()
}

fn parse_json_strings(raw: &str) -> Vec<String> {
    serde_json::from_str(raw).unwrap_or_default()
}

fn dedupe_extend(target: &mut Vec<String>, values: impl IntoIterator<Item = String>) {
    for value in values {
        if !value.trim().is_empty() && !target.iter().any(|existing| existing == &value) {
            target.push(value);
        }
    }
}

fn merge_tags(mut base: ContentTags, extra: ContentTags) -> ContentTags {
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

fn objective_status_label(status: tutor_core::curriculum_graph::ObjectiveStatus) -> &'static str {
    use tutor_core::curriculum_graph::ObjectiveStatus;
    match status {
        ObjectiveStatus::Locked => "locked",
        ObjectiveStatus::Available => "available",
        ObjectiveStatus::InProgress => "in_progress",
        ObjectiveStatus::Mastered => "mastered",
    }
}

fn is_low_value_focus_word(title: &str) -> bool {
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

fn focus_rows(graph_eval: &EvaluatedGraph, skill_id: &str) -> Vec<Value> {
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

fn focus_titles(graph_eval: &EvaluatedGraph, skill_id: &str) -> Vec<String> {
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
fn global_gap_titles(graph_eval: &EvaluatedGraph, limit: usize) -> Vec<String> {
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

fn status_for_state(
    state_map: &HashMap<String, db::PracticeSkillStateRow>,
    skill_id: &str,
) -> SkillStatus {
    state_map
        .get(skill_id)
        .map(|row| SkillStatus::from_str_lossy(&row.status))
        .unwrap_or(SkillStatus::NotStarted)
}

fn practice_reason(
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

fn mask_target_in_text(text: &str, target: &str) -> String {
    if target.trim().is_empty() {
        return text.to_string();
    }
    let lower_text = text.to_lowercase();
    let lower_target = target.to_lowercase();
    let mut out = String::new();
    let mut rest = text;
    let mut lower_rest = lower_text.as_str();
    while let Some(pos) = lower_rest.find(&lower_target) {
        out.push_str(&rest[..pos]);
        out.push_str("___");
        rest = &rest[pos + lower_target.len()..];
        lower_rest = &lower_rest[pos + lower_target.len()..];
    }
    out.push_str(rest);
    out
}

fn masked_recall(item: &db::ContentRecallItemRow) -> Value {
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

#[derive(Deserialize)]
struct ContentRecallPresentBody {
    exercise_id: String,
}

pub async fn handle_content_recall_present(
    mut req: Request,
    ctx: RouteContext<()>,
) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: ContentRecallPresentBody = match serde_json::from_str(&body) {
        Ok(payload) => payload,
        Err(error) => {
            return Response::error(format!("Invalid recall presentation payload: {error}"), 400)
        }
    };
    let exercise_id = payload.exercise_id.trim();
    if exercise_id.is_empty() {
        return Response::error("Invalid exercise_id", 400);
    }
    let db = ctx.env.d1("DB")?;
    let Some(item) = db::get_content_recall_item(&db, exercise_id).await? else {
        return Response::error("Recall item not found", 404);
    };
    let now = Utc::now();
    let encounter_id = oauth::random_base64url(24)?;
    db::insert_passage_encounter(
        &db,
        &encounter_id,
        "content_recall",
        &item.source_type,
        &item.source_id,
        Some(item.exercise_id.as_str()),
        &item.skill_id,
        now,
    )
    .await?;
    Response::from_json(&json!({
        "recall": masked_recall(&item),
        "encounter_id": encounter_id,
        "presented_at": now.to_rfc3339(),
    }))
}

fn reading_tags(title: &str, body: &str, profile_topics: &[String]) -> ContentTags {
    annotate_content_with_graph(title, body, profile_topics)
}

fn objective_json(graph_eval: &EvaluatedGraph, skill_id: &str) -> Option<Value> {
    graph_eval
        .competency_for_skill(skill_id)
        .map(|(objective, state)| compact_objective(objective, state))
}

async fn load_profile_weights(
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
    if titles.is_empty() {
        global_gap_titles(&graph, 40)
    } else {
        titles
    }
}

#[allow(clippy::too_many_arguments)]
async fn ensure_content_recall(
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

async fn allowed_podcast_skills(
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
    let preferred = preferred_lexemes_for_skill(db, &skill_id).await;
    let Some(drill) =
        build_podcast_listening_drill_with_targets(&clip.id, &clip.transcript, &preferred)
    else {
        return Ok(None);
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
    ensure_content_recall(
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
        &drill,
        Some(format!("/api/player/audio/{}", clip.id)),
        Some(clip.id.clone()),
    )
    .await
}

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
    let due_content_recalls = db::list_due_content_recall_items(db, now)
        .await
        .unwrap_or_default();
    let due_chat = db::list_due_chat_focus(db, now).await.unwrap_or_default();
    let clip_comprehensions = db::list_clip_comprehensions(db).await.unwrap_or_default();
    let mut comprehension_by_exercise: HashMap<
        String,
        (&db::ClipComprehensionRow, ComprehensionQuestion),
    > = HashMap::new();
    for row in &clip_comprehensions {
        for question in parse_stored_questions(&row.questions_json) {
            let exercise_id = question_exercise_id(&row.clip_id, &question.id);
            comprehension_by_exercise.insert(exercise_id, (row, question));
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
        progress_map
            .get(&(content_type.to_string(), content_id.to_string()))
            .is_some_and(|row| matches!(row.status.as_str(), "reviewed" | "completed"))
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
    let mut course_reading_context: Option<(String, String, String, String)> = None;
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
            let full = db::get_private_lesson_reading(db, &reading.id)
                .await
                .ok()
                .flatten();
            let body = full.as_ref().map(|r| r.body_fr.as_str()).unwrap_or("");
            let tags = reading_tags(&reading.title, body, &profile.topics);
            let skill_id = reading_header_skill_id(reading);
            let workbook_page = parse_workbook_page(&reading.source_ref);
            let workbook_viewed = workbook_page.is_some_and(|page| {
                progress_map.contains_key(&("workbook_page".to_string(), format!("sa{ep}:p{page}")))
            });
            if course_reading_context.is_none() {
                course_reading_context = Some((
                    format!("reading:{}", reading.id),
                    reading.title.clone(),
                    skill_id.clone(),
                    skill_objective_id(&skill_id),
                ));
            }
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
    let current_focus = if input.current_skill_id.is_empty() {
        first_skill_focus.clone()
    } else {
        focus_titles(input.graph_eval, input.current_skill_id)
    };
    let listening_step = if let Some(current) = find_skill(cur, input.current_skill_id) {
        crate::player::path_drill_ranked(
            db,
            current,
            recurring_segmentation,
            &profile.topics,
            &current_focus,
            &recent_feeds,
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

    // --- Contextual speaking step tied to a reading/clip objective ---
    let speaking_ref = course_reading_context.or_else(|| {
        listening_step.as_ref().and_then(|step| {
            step.get("drill")
                .and_then(|d| d.get("clip_id"))
                .and_then(Value::as_str)
                .map(|clip_id| {
                    let title = step["drill"]["source_title"]
                        .as_str()
                        .unwrap_or("l'extrait")
                        .to_string();
                    (
                        format!("clip:{clip_id}"),
                        title,
                        input.current_skill_id.to_string(),
                        skill_objective_id(input.current_skill_id),
                    )
                })
        })
    });
    let speaking_step = speaking_ref.map(|(content_ref, title, skill_id, objective_id)| {
        let completed = progress_map
            .get(&("speaking_prompt".to_string(), content_ref.clone()))
            .is_some_and(|row| row.status == "completed");
        let focus = if skill_id.is_empty() {
            Vec::new()
        } else {
            focus_titles(input.graph_eval, &skill_id)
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
            "label": if completed { "Speak again" } else { "Speak 60s" },
            "skill_id": skill_id,
            "objective_id": objective_id,
            "content_ref": content_ref,
            "content_type": "speaking_prompt",
            "prompt": prompt,
            "completed": completed,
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
        let Some((row, question)) = comprehension_by_exercise.get(&memory.exercise_id) else {
            continue;
        };
        let id = format!("comprehension:{}", memory.exercise_id);
        recall_items_for_order.push(RecallQueueItem {
            id: id.clone(),
            kind: RecallKind::ComprehensionRecall,
            due_at: due_at.to_rfc3339(),
            title: question.question.clone(),
            skill_id: Some(COMPREHENSION_SKILL_ID.to_string()),
            source_id: Some(format!("{}:{}", row.clip_id, question.id)),
        });
        recall_json_by_id.insert(
            id.clone(),
            json!({
                "id": id,
                "kind": "comprehension_recall",
                "exercise_id": memory.exercise_id,
                "clip_id": row.clip_id,
                "clip_title": row.clip_title,
                "source_ref": row.source_ref,
                "question_id": question.id,
                "question_kind": question.kind,
                "question": question.question,
                "evidence_quote": question.evidence_quote,
                "key_ideas": question.key_ideas,
                "audio_url": format!("/api/player/audio/{}", row.clip_id),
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
    let ordered_recall = order_recall_queue(
        recall_items_for_order,
        input.memory,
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

fn is_sofad_episode_band(band: tutor_core::models::CefrBand) -> bool {
    band == tutor_core::models::CefrBand::A1
}

// --- Reading/clip content progress & recall endpoints ---

#[derive(Deserialize)]
pub struct ContentSourceReadBody {
    pub content_type: String,
    pub content_id: String,
}

struct SourceReadMetadata {
    source_type: String,
    source_id: String,
    exercise_id: Option<String>,
    skill_id: String,
}

async fn source_read_metadata(
    db: &D1Database,
    content_type: &str,
    content_id: &str,
) -> Result<Option<SourceReadMetadata>> {
    let (source_type, source_id, default_skill) = match content_type {
        "reading" => {
            let mut reading = db::get_private_lesson_reading(db, content_id).await?;
            if reading.is_none() {
                if let Some(base_id) = content_id.split(':').next() {
                    if base_id != content_id {
                        reading = db::get_private_lesson_reading(db, base_id).await?;
                    }
                }
            }
            let Some(reading) = reading else {
                return Ok(None);
            };
            ("reading", reading.id, "content_reading")
        }
        "podcast_clip" => {
            let Some(clip) = db::get_clip_by_id(db, content_id).await? else {
                return Ok(None);
            };
            ("podcast_clip", clip.id, "podcast_active_listening")
        }
        _ => return Ok(None),
    };
    let item = db::get_content_recall_item_for_source(db, source_type, &source_id).await?;
    Ok(Some(SourceReadMetadata {
        source_type: source_type.to_string(),
        source_id,
        exercise_id: item.as_ref().map(|item| item.exercise_id.clone()),
        skill_id: item
            .as_ref()
            .map(|item| item.skill_id.clone())
            .unwrap_or_else(|| default_skill.to_string()),
    }))
}

async fn record_source_read(
    db: &D1Database,
    content_type: &str,
    content_id: &str,
    now: DateTime<Utc>,
) -> Result<Option<(String, String)>> {
    let Some(metadata) = source_read_metadata(db, content_type, content_id).await? else {
        return Ok(None);
    };
    let encounter_id = oauth::random_base64url(24)?;
    let occurred_at = now.to_rfc3339();
    db::insert_passage_encounter(
        db,
        &encounter_id,
        "source_read",
        &metadata.source_type,
        &metadata.source_id,
        metadata.exercise_id.as_deref(),
        &metadata.skill_id,
        now,
    )
    .await?;
    Ok(Some((encounter_id, occurred_at)))
}

pub async fn handle_content_source_read(
    mut req: Request,
    ctx: RouteContext<()>,
) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: ContentSourceReadBody = match serde_json::from_str(&body) {
        Ok(payload) => payload,
        Err(error) => return Response::error(format!("Invalid source-read payload: {error}"), 400),
    };
    let content_type = payload.content_type.trim();
    let content_id = payload.content_id.trim();
    if !matches!(content_type, "reading" | "podcast_clip")
        || content_id.is_empty()
        || content_id.len() > 180
    {
        return Response::error("Invalid source-read payload", 400);
    }
    let db = ctx.env.d1("DB")?;
    let Some((encounter_id, occurred_at)) =
        record_source_read(&db, content_type, content_id, Utc::now()).await?
    else {
        return Response::error("Content source not found", 404);
    };
    Response::from_json(&json!({
        "ok": true,
        "encounter_id": encounter_id,
        "occurred_at": occurred_at,
    }))
}

#[derive(Deserialize)]
pub struct ContentProgressBody {
    pub content_type: String,
    pub content_id: String,
    pub status: Option<String>,
    pub skill_id: Option<String>,
    pub episode: Option<i64>,
    pub title: Option<String>,
    pub source_ref: Option<String>,
}

pub async fn handle_content_progress(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: ContentProgressBody = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid content progress payload: {e}"), 400),
    };
    if !matches!(
        payload.content_type.as_str(),
        "reading" | "workbook_page" | "podcast_clip" | "authentic_media" | "speaking_prompt"
    ) || payload.content_id.trim().is_empty()
        || payload.content_id.len() > 180
    {
        return Response::error("Invalid content progress payload", 400);
    }
    let status = payload.status.as_deref().unwrap_or("viewed");
    if !matches!(status, "viewed" | "reviewed" | "completed") {
        return Response::error("Invalid content status", 400);
    }
    let db = ctx.env.d1("DB")?;
    let now = Utc::now();
    if !matches!(payload.content_type.as_str(), "reading" | "podcast_clip") {
        if let Some(skill_id) = payload.skill_id.as_deref() {
            if !crate::practice::curriculum_has_skill(&db, skill_id).await? {
                return Response::error("Invalid skill_id", 400);
            }
        }
    }
    let (profile, weights) = load_profile_weights(&db, now).await;
    let mut skill_id = payload.skill_id.clone();
    let mut episode = payload.episode;
    let mut source_ref = payload.source_ref.clone();
    let mut recall = None;

    match payload.content_type.as_str() {
        "reading" => {
            let mut reading = db::get_private_lesson_reading(&db, &payload.content_id).await?;
            if reading.is_none() {
                if let Some(base_id) = payload.content_id.split(':').next() {
                    reading = db::get_private_lesson_reading(&db, base_id).await?;
                }
            }
            let Some(reading) = reading else {
                return Response::error("Reading not found", 404);
            };
            let derived_skill = reading_skill_id(&reading);
            if payload
                .skill_id
                .as_deref()
                .is_some_and(|id| id != derived_skill)
            {
                return Response::error("Skill does not match reading objective", 400);
            }
            if let Some(item) =
                db::get_content_recall_item_for_source(&db, "reading", &reading.id).await?
            {
                if item.skill_id != derived_skill {
                    return Response::error("Skill attribution conflict", 409);
                }
            }
            skill_id = Some(derived_skill);
            if episode.is_none() {
                episode = Some(reading.episode);
            }
            if source_ref.is_none() {
                source_ref = Some(reading.source_ref.clone());
            }
            let tags = reading_tags(&reading.title, &reading.body_fr, &profile.topics);
            let _ = db::upsert_content_annotation(
                &db,
                &db::ContentAnnotationRow {
                    content_type: "reading".to_string(),
                    content_id: reading.id.clone(),
                    topic_tags_json: json!(tags.topic_tags).to_string(),
                    skill_ids_json: json!(tags.skill_ids).to_string(),
                    objective_ids_json: json!(tags.objective_ids).to_string(),
                    lexeme_tags_json: json!(tags.lexeme_tags).to_string(),
                    updated_at: now.to_rfc3339(),
                },
            )
            .await;
            if matches!(status, "reviewed" | "completed") {
                let target_skill = skill_id
                    .clone()
                    .unwrap_or_else(|| "content_reading".to_string());
                let preferred = preferred_lexemes_for_skill(&db, &target_skill).await;
                if let Some(drill) =
                    build_reading_recall_drill(&reading.id, &reading.body_fr, &preferred)
                {
                    let exercise_id = format!("crecall_reading_{}", reading.id);
                    let audio_url = reading
                        .audio_clip_id
                        .as_ref()
                        .map(|clip| format!("/api/player/audio/{clip}"));
                    recall = ensure_content_recall(
                        &db,
                        now,
                        &profile,
                        &weights,
                        &exercise_id,
                        &target_skill,
                        "reading",
                        &reading.id,
                        &reading.title,
                        &reading.source_ref,
                        &drill.full_transcript,
                        &drill,
                        audio_url,
                        reading.audio_clip_id.clone(),
                    )
                    .await?;
                }
            }
        }
        "podcast_clip" => {
            let Some(clip) = db::get_clip_by_id(&db, &payload.content_id).await? else {
                return Response::error("Clip not found", 404);
            };
            let source_title = db::get_source_by_id(&db, &clip.source_id)
                .await?
                .map(|s| s.title)
                .unwrap_or_else(|| "Québec podcast".to_string());
            if source_ref.is_none() {
                source_ref = Some(format!("{source_title} — {}", clip.id));
            }
            let tags =
                annotate_content_with_graph(&source_title, &clip.transcript, &profile.topics);
            let _ = db::upsert_content_annotation(
                &db,
                &db::ContentAnnotationRow {
                    content_type: "podcast_clip".to_string(),
                    content_id: clip.id.clone(),
                    topic_tags_json: json!(tags.topic_tags).to_string(),
                    skill_ids_json: json!(tags.skill_ids).to_string(),
                    objective_ids_json: json!(tags.objective_ids).to_string(),
                    lexeme_tags_json: json!(tags.lexeme_tags).to_string(),
                    updated_at: now.to_rfc3339(),
                },
            )
            .await;
            if matches!(status, "reviewed" | "completed") {
                let Some(attribution_skill) = resolve_podcast_skill(
                    &db,
                    &clip.id,
                    &source_title,
                    &clip.transcript,
                    skill_id.as_deref(),
                )
                .await?
                else {
                    return Response::error("Skill does not match podcast objective", 400);
                };
                skill_id = Some(attribution_skill.clone());
                recall = mark_clip_reviewed_and_schedule(
                    &db,
                    &clip,
                    Some(attribution_skill.as_str()),
                    now,
                )
                .await?;
                if recall.is_none() {
                    let target_skill = attribution_skill;
                    let preferred = preferred_lexemes_for_skill(&db, &target_skill).await;
                    if let Some(drill) = build_podcast_listening_drill_with_targets(
                        &clip.id,
                        &clip.transcript,
                        &preferred,
                    ) {
                        let exercise_id = format!("crecall_clip_{}", clip.id);
                        recall = ensure_content_recall(
                            &db,
                            now,
                            &profile,
                            &weights,
                            &exercise_id,
                            &target_skill,
                            "podcast_clip",
                            &clip.id,
                            &source_title,
                            source_ref.as_deref().unwrap_or(&clip.id),
                            &drill.full_transcript,
                            &drill,
                            Some(format!("/api/player/audio/{}", clip.id)),
                            Some(clip.id.clone()),
                        )
                        .await?;
                    }
                }
            }
        }
        _ => {}
    }

    let normalize_status = if matches!(payload.content_type.as_str(), "workbook_page") {
        "viewed".to_string()
    } else {
        status.to_string()
    };
    let completed_at = if matches!(normalize_status.as_str(), "reviewed" | "completed") {
        Some(now.to_rfc3339())
    } else {
        None
    };
    let progress = db::ContentProgressRow {
        content_type: payload.content_type.clone(),
        content_id: payload.content_id.clone(),
        skill_id: skill_id.clone(),
        episode,
        status: normalize_status,
        source_ref: source_ref.clone(),
        metadata_json: json!({
            "title": payload.title,
            "source_ref": source_ref,
        })
        .to_string(),
        completed_at: completed_at.clone(),
        updated_at: now.to_rfc3339(),
    };
    db::upsert_content_progress(&db, &progress).await?;

    Response::from_json(&json!({
        "ok": true,
        "progress": progress,
        "recall": recall,
    }))
}

#[derive(Deserialize)]
pub struct ContentRecallCheckBody {
    pub exercise_id: String,
    pub response_text: String,
    #[serde(default)]
    pub used_hint: bool,
    pub encounter_id: Option<String>,
}

pub async fn handle_content_recall_check(
    mut req: Request,
    ctx: RouteContext<()>,
) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: ContentRecallCheckBody = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid recall check payload: {e}"), 400),
    };
    if payload.response_text.trim().is_empty() || payload.response_text.len() > 4096 {
        return Response::error("Invalid response length", 400);
    }
    let db = ctx.env.d1("DB")?;
    let Some(item) = db::get_content_recall_item(&db, payload.exercise_id.trim()).await? else {
        return Response::error("Recall item not found", 404);
    };
    if let Some(encounter_id) = payload.encounter_id.as_deref() {
        let encounter = db::get_passage_encounter(&db, encounter_id).await?;
        let valid = encounter.as_ref().is_some_and(|encounter| {
            encounter.kind == "content_recall"
                && encounter.source_type == item.source_type
                && encounter.source_id == item.source_id
                && encounter.exercise_id.as_deref() == Some(item.exercise_id.as_str())
                && encounter.skill_id == item.skill_id
        });
        if !valid {
            return Response::error("Invalid encounter_id for content recall", 409);
        }
    }
    let drill = PodcastListeningDrill {
        clip_id: item.exercise_id.clone(),
        before: item.before_text.clone(),
        after: item.after_text.clone(),
        target_word: item.target_word.clone(),
        full_transcript: item.body_text.clone(),
        hint: item.hint.clone(),
        target_len: item.target_len.max(0) as usize,
    };
    let grade = grade_podcast_listening_answer(&drill, &payload.response_text);
    let now = Utc::now();
    let (profile, weights) = load_profile_weights(&db, now).await;
    let existing = db::get_practice_memory(&db, &item.exercise_id).await?;
    let previous = existing.as_ref().map(|mem| {
        let state = mem.state;
        let last = mem.last_review_at;
        (
            MemoryState {
                stability: mem.stability,
                difficulty: mem.difficulty,
                reps: mem.reps,
                lapses: mem.lapses,
                state,
            },
            last,
        )
    });
    // If memory was newly scheduled, use its last_review_at as the exposure anchor.
    let previous_ref = previous.as_ref().map(|(mem, last)| (mem, *last));
    let (rating, transition, delayed_first) = schedule_content_recall(
        &grade,
        payload.used_hint,
        previous_ref,
        profile.desired_retention,
        &weights,
        now,
    );
    let attempt_id = format!("cratt_{}", oauth::random_base64url(10)?);
    db::insert_content_recall_attempt(
        &db,
        &attempt_id,
        &item.exercise_id,
        &item.skill_id,
        &payload.response_text,
        payload.used_hint,
        grade.passed,
        grade.verdict.as_str(),
        rating.as_u8(),
        delayed_first,
        now,
        payload.encounter_id.as_deref(),
    )
    .await?;
    db::upsert_practice_memory_transition(&db, &item.exercise_id, &item.skill_id, &transition)
        .await?;

    Response::from_json(&json!({
        "exercise_id": item.exercise_id,
        "grade": grade,
        "target_word": item.target_word,
        "full_transcript": item.body_text,
        "source_ref": item.source_ref,
        "next_review_at": transition.next_review_at,
        "delayed_first": delayed_first,
        "computed_grade": rating.as_u8(),
    }))
}
