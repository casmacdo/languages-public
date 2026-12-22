use crate::{db, oauth, unauthorized};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use tutor_core::curriculum_graph::{
    evaluate_embedded_graph, EvaluatedGraph, LearnerSkillSignal, ObjectiveKind, ObjectiveStatus,
    StaticObjective, StaticObjectiveState,
};
use tutor_core::fsrs::ErrorSeverity;
use tutor_core::practice::attention::{daily_retrieval_done, WEEKLY_RETRIEVAL_DAYS_TARGET};
use tutor_core::practice::curriculum::{
    find_calendar, find_exercise, find_skill, load_practice_curriculum,
};
use tutor_core::practice::engine::{
    advance_set_cursor, evaluate_set_completion, record_slot_submission_with_fsrs,
    ActivePracticeSet, AssistanceFlags, PracticeMode, SkillStatus,
    ADVANCEMENT_MIN_FRESH_PRODUCTION, ADVANCEMENT_MIN_INDEPENDENT_RATIO,
};
use tutor_core::practice::focus;
use tutor_core::practice::grader::{grade_answer, normalize_for_match, GradeResult, GradeVerdict};
use tutor_core::practice::path::band_rank;
use tutor_core::practice::{
    presentation_audio_assets, PracticeCurriculum, PracticeEpisode, PracticeExercise,
    PracticeSkill, PresentationAudio, TimetableCalendar,
};
use tutor_core::taxonomy::QcLevel;
use worker::{D1Database, Request, Response, Result, RouteContext};

pub(super) fn compact_runner_skill_dto(sk: &PracticeSkill) -> Value {
    json!({
        "id": &sk.id,
        "episode": sk.episode,
        "order_in_episode": sk.order_in_episode,
        "title": &sk.title,
        "short_label": &sk.short_label,
        "cefr_band": sk.cefr_band,
        "qc_level": sk.qc_level,
        "one_sentence_rule": &sk.one_sentence_rule,
        "exercise_count": sk.exercises.len(),
        "contrasting_examples": &sk.contrasting_examples,
        "help_bullets": &sk.help_bullets,
        "source": &sk.source,
        "vocab_audio": &sk.vocab_audio,
        "authentic_media_urls": &sk.authentic_media_urls,
    })
}

pub(super) fn merge_private_packs(
    mut cur: PracticeCurriculum,
    packs: Vec<(Vec<PracticeEpisode>, Vec<PracticeSkill>)>,
) -> PracticeCurriculum {
    let mut ep_keys: HashSet<(tutor_core::models::CefrBand, u8)> = cur
        .episodes
        .iter()
        .map(|e| (e.cefr_band, e.episode))
        .collect();
    let mut skill_ids: HashSet<String> = cur.skills.iter().map(|s| s.id.clone()).collect();

    let mut priv_eps: Vec<PracticeEpisode> = Vec::new();
    let mut priv_skills: Vec<PracticeSkill> = Vec::new();

    for (eps, skills) in packs {
        for ep in eps {
            if ep_keys.insert((ep.cefr_band, ep.episode)) {
                priv_eps.push(ep);
            }
        }
        for sk in skills {
            if skill_ids.insert(sk.id.clone()) {
                priv_skills.push(sk);
            }
        }
    }

    priv_eps.sort_by_key(|e| (band_rank(e.cefr_band), e.episode));
    priv_skills.sort_by_key(|s| (band_rank(s.cefr_band), s.episode, s.order_in_episode));

    cur.episodes.extend(priv_eps);
    cur.skills.extend(priv_skills);
    cur
}

pub(crate) async fn load_effective_practice_curriculum(
    db: &D1Database,
) -> Result<PracticeCurriculum> {
    let cur = load_practice_curriculum();
    let packs = db::list_private_practice_packs(db).await?;
    if packs.is_empty() {
        return Ok(cur);
    }
    let decoded = packs
        .into_iter()
        .map(|pack| {
            let eps: Vec<PracticeEpisode> =
                serde_json::from_str(&pack.episodes_json).unwrap_or_default();
            let skills: Vec<PracticeSkill> =
                serde_json::from_str(&pack.skills_json).unwrap_or_default();
            (eps, skills)
        })
        .collect();
    let mut cur = merge_private_packs(cur, decoded);
    cur.review_only = db::saved_sofad_exercises(db).await?;
    Ok(cur)
}

pub(crate) struct PracticePresentation {
    pub id: Option<String>,
    pub audio: Vec<(PresentationAudio, String)>,
}

impl PracticePresentation {
    pub(super) fn refs(&self) -> HashMap<&str, &str> {
        self.audio
            .iter()
            .map(|(asset, key)| (asset.role.as_str(), key.as_str()))
            .collect()
    }
}

pub(super) fn new_presentation(
    cur: &PracticeCurriculum,
    set: &mut ActivePracticeSet,
) -> Result<PracticePresentation> {
    let mut presentation = PracticePresentation {
        id: None,
        audio: Vec::new(),
    };
    if set.intro_dismissed {
        if let Some((_, exercise, _)) = current_slot_payload(cur, set) {
            presentation.id = Some(oauth::random_base64url(24)?);
            for asset in presentation_audio_assets(exercise) {
                presentation
                    .audio
                    .push((asset, oauth::random_base64url(24)?));
            }
        }
    }
    set.presentation_id.clone_from(&presentation.id);
    Ok(presentation)
}

pub(crate) async fn curriculum_has_skill(db: &D1Database, skill_id: &str) -> Result<bool> {
    if skill_id.is_empty()
        || skill_id.len() > 96
        || !skill_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.:".contains(&b))
    {
        return Ok(false);
    }
    let cur = load_effective_practice_curriculum(db).await?;
    Ok(find_skill(&cur, skill_id).is_some())
}

pub(super) fn signal_from_state_row(r: &db::PracticeSkillStateRow) -> LearnerSkillSignal {
    LearnerSkillSignal {
        skill_id: r.skill_id.clone(),
        status: SkillStatus::from_str_lossy(&r.status),
        sets_completed: r.sets_completed,
        last_independent_score: r.last_independent_score,
        last_set_total: r.last_set_total,
        best_independent_score: r.best_independent_score,
        advanced: r.advanced == 1,
        verified_mastery: r.verified_mastery == 1,
        memory_retrievability: None,
        memory_lapses: 0,
    }
}

pub(crate) fn learner_signals(rows: &[db::PracticeSkillStateRow]) -> Vec<LearnerSkillSignal> {
    rows.iter().map(signal_from_state_row).collect()
}

/// Enriches skill signals with mean current FSRS retrievability and active
/// lapse counts so fading mastered skills decay honestly in the graph and map.
pub(crate) fn learner_signals_with_memory(
    rows: &[db::PracticeSkillStateRow],
    memory: &[tutor_core::practice::engine::PracticeMemoryRecord],
    weights: &tutor_core::fsrs::FsrsWeights,
    now: chrono::DateTime<Utc>,
) -> Vec<LearnerSkillSignal> {
    let mut by_skill: HashMap<&str, (f64, usize, u32)> = HashMap::new();
    for m in memory {
        if m.skill_id.is_empty() || m.reps == 0 || !m.stability.is_finite() || m.stability <= 0.0 {
            continue;
        }
        let elapsed_days = m
            .last_review_at
            .map(|lr| (now - lr).num_seconds().max(0) as f64 / 86_400.0)
            .unwrap_or(0.0);
        let r = tutor_core::fsrs::retrievability(elapsed_days, m.stability, weights);
        let entry = by_skill.entry(m.skill_id.as_str()).or_insert((0.0, 0, 0));
        entry.0 += r;
        entry.1 += 1;
        entry.2 = entry.2.saturating_add(m.lapses);
    }
    rows.iter()
        .map(|row| {
            let mut sig = signal_from_state_row(row);
            if let Some(&(sum_r, count, lapses)) = by_skill.get(row.skill_id.as_str()) {
                if count > 0 {
                    sig.memory_retrievability = Some(sum_r / count as f64);
                    sig.memory_lapses = lapses;
                }
            }
            sig
        })
        .collect()
}

pub(crate) fn compact_objective(
    objective: &StaticObjective,
    state: &StaticObjectiveState,
) -> serde_json::Value {
    let provenance = objective.provenance();
    json!({
        "id": objective.id,
        "kind": objective.kind.as_str(),
        "title": objective.title,
        "description_en": objective.description_en,
        "cefr_band": objective.cefr_band,
        "qc_level": objective.qc_level,
        "modalities": objective.modalities,
        "prerequisites": objective.prerequisites,
        "related": objective.related,
        "frequency_per_million": objective.frequency_per_million,
        "tags": objective.tags,
        "skill_ids": objective.skill_ids,
        "content_origin": objective.content_origin,
        "provenance": {
            "source_ref": provenance.source_ref,
            "source_url": provenance.source_url,
            "license": provenance.license,
            "attribution": provenance.attribution,
        },
        "status": state.status,
        "mastery_probability": state.mastery_probability,
        "evidence_count": state.evidence_count,
        "blocked_by": state.blocked_by,
        "priority_score": state.priority_score,
        "priority_factors": state.priority_factors,
    })
}

pub(super) fn determine_next_unadvanced_skill_id_with_eval(
    cur: &PracticeCurriculum,
    state_map: &HashMap<String, db::PracticeSkillStateRow>,
    active_qc_level: QcLevel,
    graph_eval: Option<&EvaluatedGraph>,
) -> Option<String> {
    // Stay in the learner's chosen band, even when private packs were appended
    // after the public curriculum or older skill states are still in progress.
    let band = band_rank(active_qc_level.cefr_band());
    let computed_eval;
    let eval = match graph_eval {
        Some(eval) => eval,
        None => {
            let signals: Vec<LearnerSkillSignal> =
                state_map.values().map(signal_from_state_row).collect();
            computed_eval = evaluate_embedded_graph(&signals, active_qc_level, &[]);
            &computed_eval
        }
    };
    let priority_for_skill = |skill_id: &str| -> (bool, f64) {
        eval.competency_for_skill(skill_id)
            .map_or((false, 0.0), |(_, state)| {
                (
                    state.status == ObjectiveStatus::Locked,
                    state.priority_score,
                )
            })
    };
    cur.skills
        .iter()
        .filter(|sk| {
            let row = state_map.get(&sk.id);
            let st = row
                .map(|r| SkillStatus::from_str_lossy(&r.status))
                .unwrap_or(SkillStatus::NotStarted);
            let is_adv = row.is_some_and(|r| r.advanced == 1 || r.verified_mastery == 1);
            !is_adv && matches!(st, SkillStatus::NotStarted | SkillStatus::InProgress)
        })
        .min_by(|a, b| {
            let rank_a = band_rank(a.cefr_band);
            let rank_b = band_rank(b.cefr_band);
            let (locked_a, pr_a) = priority_for_skill(&a.id);
            let (locked_b, pr_b) = priority_for_skill(&b.id);
            let key_a = (
                rank_a < band,
                rank_a,
                locked_a,
                std::cmp::Reverse(pr_a.to_bits()),
                a.episode,
                a.order_in_episode,
            );
            let key_b = (
                rank_b < band,
                rank_b,
                locked_b,
                std::cmp::Reverse(pr_b.to_bits()),
                b.episode,
                b.order_in_episode,
            );
            key_a.cmp(&key_b)
        })
        .map(|sk| sk.id.clone())
}

pub(super) fn determine_next_unadvanced_skill_id(
    cur: &PracticeCurriculum,
    state_map: &HashMap<String, db::PracticeSkillStateRow>,
    active_qc_level: QcLevel,
) -> Option<String> {
    determine_next_unadvanced_skill_id_with_eval(cur, state_map, active_qc_level, None)
}

pub(crate) fn determine_current_skill_id(
    cur: &PracticeCurriculum,
    state_map: &HashMap<String, db::PracticeSkillStateRow>,
    active_qc_level: QcLevel,
) -> String {
    determine_next_unadvanced_skill_id(cur, state_map, active_qc_level)
        .or_else(|| cur.skills.first().map(|s| s.id.clone()))
        .unwrap_or_default()
}

pub(super) fn current_slot_payload<'a>(
    cur: &'a PracticeCurriculum,
    set: &ActivePracticeSet,
) -> Option<(
    &'a PracticeSkill,
    &'a PracticeExercise,
    Option<&'a TimetableCalendar>,
)> {
    let slot = set.slots.get(set.current_idx)?;
    let ex = find_exercise(cur, &slot.exercise_id)?;
    let sk = find_skill(cur, &ex.skill_id)?;
    let cal = ex
        .calendar_id
        .as_deref()
        .and_then(|cid| find_calendar(cur, cid));
    Some((sk, ex, cal))
}

pub(crate) fn has_recurring_listening_segmentation(rows: &[serde_json::Value]) -> bool {
    rows.iter().any(|row| {
        row.get("error_category")
            .and_then(serde_json::Value::as_str)
            == Some("listening_segmentation")
            && row
                .get("missed_sets")
                .and_then(serde_json::Value::as_i64)
                .is_some_and(|missed_sets| missed_sets >= 2)
    })
}

mod ai_chat;
mod glossary;
mod home;
mod runner;

pub use ai_chat::*;
pub use glossary::*;
pub use home::*;
pub use runner::*;
