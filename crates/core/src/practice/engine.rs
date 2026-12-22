use crate::fsrs::{
    map_flags_to_grade, review_card, BehavioralFlags, CardState, ErrorSeverity, FsrsGrade,
    FsrsWeights, MemoryState, DEFAULT_DESIRED_RETENTION,
};
use crate::models::ContentGap;
use crate::practice::grader::{GradeResult, GradeVerdict};
use crate::practice::{ExerciseStage, PracticeCurriculum, PracticeExercise, TaskType};
use crate::taxonomy::{ErrorCategory, SkillModality};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub const DEFAULT_SET_SIZE: usize = 10;
pub const TEST_OUT_SET_SIZE: usize = 3;
pub const DELAYED_REVIEW_SET_SIZE: usize = 5;
pub const ADVANCEMENT_MIN_INDEPENDENT_RATIO: f64 = 0.80;
pub const ADVANCEMENT_MIN_FRESH_PRODUCTION: usize = 2;
pub const REQUEUE_INTERVENING_GAP: usize = 3;
pub const MAX_DUE_REVIEWS_PER_SET: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SkillStatus {
    #[default]
    NotStarted,
    InProgress,
    Mastered,
    Skipped,
}

impl SkillStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotStarted => "not_started",
            Self::InProgress => "in_progress",
            Self::Mastered => "mastered",
            Self::Skipped => "skipped",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s {
            "in_progress" => Self::InProgress,
            "mastered" => Self::Mastered,
            "skipped" => Self::Skipped,
            _ => Self::NotStarted,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PracticeMode {
    #[default]
    Standard,
    Targeted,
    MoreReps,
    TestOut,
    DelayedReview,
}

impl PracticeMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Targeted => "targeted",
            Self::MoreReps => "more_reps",
            Self::TestOut => "test_out",
            Self::DelayedReview => "delayed_review",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AssistanceFlags {
    #[serde(default)]
    pub exposed_choices: bool,
    #[serde(default)]
    pub used_choice_selection: bool,
    #[serde(default)]
    pub used_hint_or_example: bool,
    #[serde(default)]
    pub used_chat_target_reveal: bool,
    #[serde(default)]
    pub revealed_solution: bool,
    /// Informational only: replaying audio never marks a response assisted.
    #[serde(default)]
    pub audio_replays: u32,
}

impl AssistanceFlags {
    pub const fn is_assisted(self) -> bool {
        self.exposed_choices
            || self.used_choice_selection
            || self.used_hint_or_example
            || self.used_chat_target_reveal
            || self.revealed_solution
    }

    pub fn merge_from(&mut self, other: Self) {
        self.exposed_choices |= other.exposed_choices;
        self.used_choice_selection |= other.used_choice_selection;
        self.used_hint_or_example |= other.used_hint_or_example;
        self.used_chat_target_reveal |= other.used_chat_target_reveal;
        self.revealed_solution |= other.revealed_solution;
        self.audio_replays = self.audio_replays.max(other.audio_replays);
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PracticeMemoryRecord {
    pub exercise_id: String,
    pub skill_id: String,
    pub stability: f64,
    pub difficulty: f64,
    pub reps: u32,
    pub lapses: u32,
    pub state: CardState,
    pub last_review_at: Option<DateTime<Utc>>,
    pub next_review_at: Option<DateTime<Utc>>,
    pub last_set_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetSlot {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held_out: bool,
    #[serde(default)]
    pub chat_review: bool,
    pub slot_id: usize,
    pub exercise_id: String,
    pub skill_id: String,
    pub is_review: bool,
    pub is_requeued_error: bool,
    pub is_fresh_production: bool,
    pub first_attempt_done: bool,
    pub first_attempt_independent_pass: bool,
    pub completed: bool,
    pub attempts_on_slot: u32,
    pub hint_used_before_first: bool,
    #[serde(default)]
    pub task_type: Option<TaskType>,
    #[serde(default)]
    pub variant_id: Option<String>,
    #[serde(default)]
    pub feature_tag: Option<String>,
    #[serde(default)]
    pub assistance: AssistanceFlags,
    #[serde(default)]
    pub is_remediation: bool,
    #[serde(default)]
    pub remediation_for_feature: Option<String>,
    #[serde(default)]
    pub is_delayed_first: bool,
    #[serde(default)]
    pub self_assessed_only: bool,
    #[serde(default)]
    pub initial_draft: Option<String>,
    #[serde(default)]
    pub current_draft: Option<String>,
    #[serde(default)]
    pub last_request_id: Option<String>,
    #[serde(default)]
    pub last_verdict: Option<GradeVerdict>,
    #[serde(default)]
    pub repair_prompted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_arm: Option<RetryArm>,
    #[serde(default)]
    pub remediation_spawned: bool,
    #[serde(default)]
    pub is_uncertain: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetryArm {
    RetryFirst,
    RevealFirst,
}

impl SetSlot {
    pub fn retry_limit_reached(&self) -> bool {
        match self.retry_arm {
            Some(RetryArm::RetryFirst) => {
                self.attempts_on_slot >= 2 || self.assistance.revealed_solution
            }
            Some(RetryArm::RevealFirst) => true,
            None => false,
        }
    }
}

/// Evaluated after the original check, before any exposure to the correction.
pub fn retry_eligible(set: &ActivePracticeSet) -> bool {
    !matches!(
        set.mode,
        PracticeMode::TestOut | PracticeMode::DelayedReview
    ) && set.slots.get(set.current_idx).is_some_and(|slot| {
        slot.retry_arm.is_none()
            && slot.first_attempt_done
            && slot.attempts_on_slot == 1
            && !slot.completed
            && !slot.hint_used_before_first
            && !slot.self_assessed_only
            && !slot.is_uncertain
            && !slot.is_remediation
            && !slot.is_requeued_error
            && !slot.is_review
            && !slot.chat_review
            && !slot.held_out
            && matches!(
                slot.last_verdict,
                Some(
                    GradeVerdict::GrammarError
                        | GradeVerdict::MinorAccent
                        | GradeVerdict::UnmetRequestedForm
                )
            )
    })
}

#[derive(Default, Deserialize)]
pub struct RetryHistory {
    pub retries: u32,
    pub reveals: u32,
    pub elapsed_days: i64,
}

impl RetryHistory {
    /// Randomize the first member of each pair, then balance the other.
    pub fn assign(&self, retry_first: bool) -> Option<RetryArm> {
        if self.elapsed_days >= 14 || (self.retries >= 20 && self.reveals >= 20) {
            return None;
        }
        Some(
            if self.retries < self.reveals || (self.retries == self.reveals && retry_first) {
                RetryArm::RetryFirst
            } else {
                RetryArm::RevealFirst
            },
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivePracticeSet {
    pub set_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presentation_id: Option<String>,
    pub skill_id: String,
    pub mode: PracticeMode,
    pub intro_dismissed: bool,
    pub calendar_variant_idx: usize,
    pub slots: Vec<SetSlot>,
    pub current_idx: usize,
    pub missed_categories: Vec<ErrorCategory>,
    pub finished: bool,
    #[serde(default)]
    pub familiar_entry: bool,
    #[serde(default)]
    pub deferred_assessment: bool,
    #[serde(default)]
    pub bank_exhausted: bool,
    #[serde(default)]
    pub eligible_independent_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_gap: Option<ContentGap>,
    #[serde(default)]
    pub processed_request_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FsrsUpdatePlan {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub predicted_retention: Option<f64>,
    pub exercise_id: String,
    pub skill_id: String,
    pub grade: FsrsGrade,
    pub stability: f64,
    pub difficulty: f64,
    pub reps: u32,
    pub lapses: u32,
    pub state: CardState,
    pub last_review_at: DateTime<Utc>,
    pub next_review_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubmissionUpdate {
    pub is_first_attempt: bool,
    pub independent_first_pass: bool,
    pub requeued_exercise_id: Option<String>,
    pub fsrs_update: Option<FsrsUpdatePlan>,
    #[serde(default)]
    pub duplicate_ignored: bool,
    #[serde(default)]
    pub attempt_consumed: bool,
    #[serde(default)]
    pub remediation_inserted_count: usize,
    #[serde(default)]
    pub can_early_advance: bool,
    #[serde(default)]
    pub assistance: AssistanceFlags,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetSummary {
    pub skill_id: String,
    pub mode: PracticeMode,
    pub total_skill_items: usize,
    pub independent_first_correct: usize,
    pub fresh_production_total: usize,
    pub fresh_production_independent_correct: usize,
    pub retries_count: usize,
    pub hints_used_count: usize,
    pub reviews_completed: usize,
    pub should_advance: bool,
    pub recommended_next_mode: PracticeMode,
    pub summary_message: String,
    #[serde(default)]
    pub advanced: bool,
    #[serde(default)]
    pub verified_mastery: bool,
    #[serde(default)]
    pub independent_production_status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_gap: Option<ContentGap>,
    #[serde(default)]
    pub can_early_advance: bool,
    #[serde(default)]
    pub deferred_assessment: bool,
    #[serde(default)]
    pub bank_exhausted: bool,
    #[serde(default)]
    pub independent_sentence_total: usize,
    #[serde(default)]
    pub independent_sentence_unaided_first: usize,
    #[serde(default)]
    pub guided_transform_total: usize,
    #[serde(default)]
    pub guided_transform_unaided_first: usize,
    #[serde(default)]
    pub short_recall_total: usize,
    #[serde(default)]
    pub short_recall_unaided_first: usize,
    #[serde(default)]
    pub recognition_total: usize,
    #[serde(default)]
    pub self_assessed_total: usize,
    #[serde(default)]
    pub self_assessed_completed: usize,
    #[serde(default)]
    pub uncertain_count: usize,
}

fn is_fresh_stage(stage: ExerciseStage) -> bool {
    matches!(
        stage,
        ExerciseStage::FreshProduction | ExerciseStage::OpenTask
    )
}

fn rotate_vec<T: Clone>(items: &[T], offset: usize) -> Vec<T> {
    if items.is_empty() {
        return Vec::new();
    }
    let shift = offset % items.len();
    let mut out = Vec::with_capacity(items.len());
    out.extend_from_slice(&items[shift..]);
    out.extend_from_slice(&items[..shift]);
    out
}

fn push_from<'a>(
    pool: &[&'a PracticeExercise],
    limit: usize,
    chosen: &mut Vec<&'a PracticeExercise>,
    seen: &mut HashSet<&'a str>,
) {
    for &ex in pool {
        if chosen.len() >= limit {
            break;
        }
        if seen.insert(ex.id.as_str()) {
            chosen.push(ex);
        }
    }
}

pub(super) fn make_slot(
    slot_id: usize,
    ex: &PracticeExercise,
    is_review: bool,
    is_requeued_error: bool,
    is_remediation: bool,
    remediation_for_feature: Option<String>,
    is_delayed_first: bool,
) -> SetSlot {
    let tt = ex.effective_task_type();
    SetSlot {
        held_out: false,
        chat_review: false,
        slot_id,
        exercise_id: ex.id.clone(),
        skill_id: ex.skill_id.clone(),
        is_review,
        is_requeued_error,
        is_fresh_production: ex.effective_feature_tag() != "dictation"
            && (tt == TaskType::IndependentSentence || is_fresh_stage(ex.stage)),
        first_attempt_done: false,
        first_attempt_independent_pass: false,
        completed: false,
        attempts_on_slot: 0,
        hint_used_before_first: false,
        task_type: Some(tt),
        variant_id: Some(ex.effective_variant_id().to_string()),
        feature_tag: Some(ex.effective_feature_tag().to_string()),
        assistance: AssistanceFlags::default(),
        is_remediation,
        remediation_for_feature,
        is_delayed_first,
        self_assessed_only: tt == TaskType::SelfAssessedOpen,
        initial_draft: None,
        current_draft: None,
        last_request_id: None,
        last_verdict: None,
        repair_prompted: false,
        retry_arm: None,
        remediation_spawned: false,
        is_uncertain: false,
    }
}

fn prioritize_unseen<'a>(
    pool: &[&'a PracticeExercise],
    prior_ids: &HashSet<&str>,
    prior_variants: &HashSet<&str>,
    offset: usize,
) -> Vec<&'a PracticeExercise> {
    let rotated = rotate_vec(pool, offset);
    let mut unseen_both = Vec::new();
    let mut unseen_id = Vec::new();
    let mut seen = Vec::new();
    for ex in rotated {
        let id_seen = prior_ids.contains(ex.id.as_str());
        let var_seen = prior_variants.contains(ex.effective_variant_id());
        if !id_seen && !var_seen {
            unseen_both.push(ex);
        } else if !id_seen {
            unseen_id.push(ex);
        } else {
            seen.push(ex);
        }
    }
    unseen_both.extend(unseen_id);
    unseen_both.extend(seen);
    unseen_both
}

/// Builds a 10-item (or 3-item TestOut, or due-item DelayedReview) practice set for `skill_id`.
#[allow(clippy::too_many_arguments)]
pub fn build_practice_set(
    curriculum: &PracticeCurriculum,
    skill_id: &str,
    mode: PracticeMode,
    due_memory_cards: &[PracticeMemoryRecord],
    recent_error_categories: &[ErrorCategory],
    sets_completed: u32,
    set_id: impl Into<String>,
    now: DateTime<Utc>,
) -> Option<ActivePracticeSet> {
    build_practice_set_with_history(
        curriculum,
        skill_id,
        mode,
        due_memory_cards,
        recent_error_categories,
        &[],
        false,
        sets_completed,
        set_id,
        now,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_practice_set_with_history(
    curriculum: &PracticeCurriculum,
    skill_id: &str,
    mode: PracticeMode,
    due_memory_cards: &[PracticeMemoryRecord],
    recent_error_categories: &[ErrorCategory],
    prior_attempted_ids: &[String],
    familiar_entry: bool,
    sets_completed: u32,
    set_id: impl Into<String>,
    now: DateTime<Utc>,
) -> Option<ActivePracticeSet> {
    build_practice_set_ranked(
        curriculum,
        skill_id,
        mode,
        due_memory_cards,
        recent_error_categories,
        prior_attempted_ids,
        familiar_entry,
        sets_completed,
        set_id,
        &HashMap::new(),
        false,
        now,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_practice_set_ranked(
    curriculum: &PracticeCurriculum,
    skill_id: &str,
    mode: PracticeMode,
    due_memory_cards: &[PracticeMemoryRecord],
    recent_error_categories: &[ErrorCategory],
    prior_attempted_ids: &[String],
    familiar_entry: bool,
    sets_completed: u32,
    set_id: impl Into<String>,
    recall_evidence: &HashMap<String, i64>,
    probe_due: bool,
    now: DateTime<Utc>,
) -> Option<ActivePracticeSet> {
    let skill = curriculum.skills.iter().find(|s| s.id == skill_id)?;
    let set_id = set_id.into();
    let calendar_variant_idx = (sets_completed as usize) % curriculum.calendars.len().max(1);

    let prior_ids: HashSet<&str> = prior_attempted_ids.iter().map(String::as_str).collect();
    let prior_variants: HashSet<&str> = skill
        .exercises
        .iter()
        .filter(|ex| prior_ids.contains(ex.id.as_str()))
        .map(|ex| ex.effective_variant_id())
        .collect();

    let mut supported: Vec<&PracticeExercise> = Vec::new();
    let mut guided: Vec<&PracticeExercise> = Vec::new();
    let mut independent: Vec<&PracticeExercise> = Vec::new();
    let mut other_calendar = Vec::new();
    let mut open_tasks: Vec<&PracticeExercise> = Vec::new();
    let mut all_matching_cal: Vec<&PracticeExercise> = Vec::new();

    for ex in &skill.exercises {
        if let Some(cal_id) = ex.calendar_id.as_deref() {
            if let Some(target_cal) = curriculum.calendars.get(calendar_variant_idx) {
                if cal_id != target_cal.id {
                    if ex.effective_task_type() == TaskType::IndependentSentence
                        && curriculum.calendars.iter().any(|cal| cal.id == cal_id)
                    {
                        other_calendar.push(ex);
                    }
                    continue;
                }
            }
        }
        all_matching_cal.push(ex);
        match ex.effective_task_type() {
            // Reserve listening challenges in the same late slots as production.
            TaskType::ShortTypedRecall if ex.effective_feature_tag() == "dictation" => {
                independent.push(ex)
            }
            TaskType::IndependentSentence => independent.push(ex),
            TaskType::SelfAssessedOpen => open_tasks.push(ex),
            _ => match ex.stage {
                ExerciseStage::Supported => supported.push(ex),
                ExerciseStage::GuidedTyping | ExerciseStage::FreshProduction => guided.push(ex),
                ExerciseStage::OpenTask => open_tasks.push(ex),
            },
        }
    }

    // The Worker displays each prompt's own calendar. Borrow only the missing
    // sentences from another week, keeping the selected week first.
    let required = if mode == PracticeMode::DelayedReview {
        1
    } else {
        ADVANCEMENT_MIN_FRESH_PRODUCTION
    };
    for ex in other_calendar
        .into_iter()
        .take(required.saturating_sub(independent.len()))
    {
        independent.push(ex);
        all_matching_cal.push(ex);
    }
    let eligible_independent_count = independent
        .iter()
        .filter(|ex| ex.effective_feature_tag() != "dictation")
        .map(|ex| &ex.id)
        .collect::<HashSet<_>>()
        .len();
    let content_gap = (eligible_independent_count < required).then(|| ContentGap {
        id: format!("practice-{skill_id}-independent"),
        missing_competency: format!("{}: independent sentence production ({})", skill.id, skill.cefr_band.as_str()),
        qc_level: skill.qc_level,
        skill_modality: SkillModality::PE,
        suggested_human_source: skill.source.par_ici_ref.clone(),
        reason: format!("Only {eligible_independent_count} of {required} distinct independent sentence prompts available. Add human-verified prompts before assessing this skill."),
        resolved: false,
        created_at: now,
    });
    let unseen_pool_count = all_matching_cal
        .iter()
        .filter(|ex| !prior_ids.contains(ex.id.as_str()))
        .count();
    let bank_exhausted = !all_matching_cal.is_empty() && unseen_pool_count == 0;

    let mut chosen: Vec<&PracticeExercise> = Vec::new();
    let mut seen_ids: HashSet<&str> = HashSet::new();

    let mut ind_prio = prioritize_unseen(
        &independent,
        &prior_ids,
        &prior_variants,
        sets_completed as usize * 3,
    );
    ind_prio.sort_by_key(|ex| ex.effective_feature_tag() == "dictation");
    // Keep one spare curriculum sentence for a later cold start. Never shrink
    // a small set or displace due reviews, test-out or targeted repairs.
    let mut probe = None;
    if eligible_independent_count > 3
        && matches!(mode, PracticeMode::Standard | PracticeMode::MoreReps)
    {
        if let Some(spare) = independent.iter().rev().copied().find(|ex| {
            ex.effective_task_type() == TaskType::IndependentSentence
                && ex.prompt_audio.is_none()
                && !ex.source_note.trim().is_empty()
                && ex.accepted.first().is_some_and(|a| !a.trim().is_empty())
                && !prior_ids.contains(ex.id.as_str())
                && !prior_variants.contains(ex.effective_variant_id())
                && !due_memory_cards.iter().any(|m| m.exercise_id == ex.id)
                && !skill.exercises.iter().any(|other| {
                    other.id != ex.id
                        && (other.effective_variant_id() == ex.effective_variant_id()
                            || other.prompt == ex.prompt
                            || other.accepted.iter().any(|a| ex.accepted.contains(a)))
                })
        }) {
            let ready = probe_due
                && !prior_ids.is_empty()
                && (sets_completed > 0 || familiar_entry || mode == PracticeMode::MoreReps);
            if ready {
                ind_prio.sort_by_key(|ex| ex.id != spare.id);
                probe = Some(spare.id.as_str());
            } else if all_matching_cal.len() > DEFAULT_SET_SIZE {
                // Extra reps may otherwise consume all four sentence slots.
                ind_prio.retain(|ex| ex.id != spare.id);
            }
        }
    }
    let guided_prio = prioritize_unseen(
        &guided,
        &prior_ids,
        &prior_variants,
        sets_completed as usize * 3,
    );
    let sup_prio = prioritize_unseen(
        &supported,
        &prior_ids,
        &prior_variants,
        sets_completed as usize * 2,
    );
    let open_prio = prioritize_unseen(
        &open_tasks,
        &prior_ids,
        &prior_variants,
        sets_completed as usize,
    );

    match mode {
        PracticeMode::TestOut => {
            push_from(&ind_prio, TEST_OUT_SET_SIZE, &mut chosen, &mut seen_ids);
            push_from(&guided_prio, TEST_OUT_SET_SIZE, &mut chosen, &mut seen_ids);
            push_from(&open_prio, TEST_OUT_SET_SIZE, &mut chosen, &mut seen_ids);
        }
        PracticeMode::DelayedReview => {
            // A focused recall queue entry should review the items that are
            // actually due for this skill, in stream order. Keep the old
            // category mix only as a fallback when no due memory is available.
            let mut due: Vec<&PracticeMemoryRecord> = due_memory_cards
                .iter()
                .filter(|m| {
                    m.skill_id == skill_id
                        && m.next_review_at.is_some_and(|due_at| due_at <= now)
                        && skill.exercises.iter().any(|ex| ex.id == m.exercise_id)
                })
                .collect();
            super::path::rank_due_cards(&mut due, now, skill_id, recall_evidence);
            for mem in due {
                if chosen.len() >= DELAYED_REVIEW_SET_SIZE {
                    break;
                }
                if let Some(ex) = skill.exercises.iter().find(|ex| ex.id == mem.exercise_id) {
                    if seen_ids.insert(ex.id.as_str()) {
                        chosen.push(ex);
                    }
                }
            }
            if chosen.is_empty() {
                push_from(&ind_prio, 1, &mut chosen, &mut seen_ids);
                push_from(&guided_prio, 1, &mut chosen, &mut seen_ids);
                push_from(&sup_prio, 1, &mut chosen, &mut seen_ids);
                push_from(&open_prio, 1, &mut chosen, &mut seen_ids);
            }
        }
        PracticeMode::Standard if familiar_entry => {
            // Familiar skill: open directly with situation-based IndependentSentence prompts
            push_from(
                &ind_prio,
                3.min(DEFAULT_SET_SIZE),
                &mut chosen,
                &mut seen_ids,
            );
            push_from(
                &guided_prio,
                DEFAULT_SET_SIZE.saturating_sub(2),
                &mut chosen,
                &mut seen_ids,
            );
            push_from(&open_prio, DEFAULT_SET_SIZE, &mut chosen, &mut seen_ids);
            push_from(&sup_prio, DEFAULT_SET_SIZE, &mut chosen, &mut seen_ids);
            // Some banks have only guided prompts and independent sentences.
            push_from(&guided_prio, DEFAULT_SET_SIZE, &mut chosen, &mut seen_ids);
            push_from(&ind_prio, DEFAULT_SET_SIZE, &mut chosen, &mut seen_ids);
        }
        PracticeMode::Standard => {
            // New learner: contrast card + supported examples first, then guided, then >=2 independent
            let sup_target = if sets_completed == 0 { 3 } else { 2 };
            push_from(&sup_prio, sup_target, &mut chosen, &mut seen_ids);
            let ind_reserve = ADVANCEMENT_MIN_FRESH_PRODUCTION.min(independent.len());
            let open_reserve = 1.min(open_prio.len());
            let guided_cap = DEFAULT_SET_SIZE.saturating_sub(ind_reserve + open_reserve);
            push_from(&guided_prio, guided_cap, &mut chosen, &mut seen_ids);
            push_from(&ind_prio, DEFAULT_SET_SIZE, &mut chosen, &mut seen_ids);
            push_from(&open_prio, DEFAULT_SET_SIZE, &mut chosen, &mut seen_ids);
            push_from(&guided_prio, DEFAULT_SET_SIZE, &mut chosen, &mut seen_ids);
            push_from(&sup_prio, DEFAULT_SET_SIZE, &mut chosen, &mut seen_ids);
        }
        PracticeMode::Targeted => {
            // Start with two actual weak items before widening to the error
            // category. A broad listening tag alone is not evidence of difficulty.
            let mut weak: Vec<_> = due_memory_cards
                .iter()
                .filter(|m| {
                    m.skill_id == skill_id
                        && m.next_review_at.is_some_and(|due| due <= now)
                        && (m.lapses > 0
                            || matches!(m.state, CardState::Learning | CardState::Relearning))
                })
                .filter_map(|m| {
                    all_matching_cal
                        .iter()
                        .copied()
                        .find(|e| e.id == m.exercise_id && !is_fresh_stage(e.stage))
                        .map(|ex| (m, ex))
                })
                .collect();
            weak.sort_by_key(|(m, _)| (std::cmp::Reverse(m.lapses), m.next_review_at));
            let retrievals: Vec<_> = weak.into_iter().map(|(_, ex)| ex).collect();
            push_from(&retrievals, 2, &mut chosen, &mut seen_ids);
            let err_set: HashSet<ErrorCategory> = recent_error_categories.iter().copied().collect();
            let matching: Vec<&PracticeExercise> = all_matching_cal
                .iter()
                .copied()
                .filter(|ex| {
                    err_set.contains(&ex.default_error_category)
                        || ex.diagnostics.iter().any(|d| err_set.contains(&d.category))
                })
                .collect();
            let matching_prio = prioritize_unseen(
                &matching,
                &prior_ids,
                &prior_variants,
                sets_completed as usize * 2,
            );
            let matching_non_fresh: Vec<&PracticeExercise> = matching_prio
                .iter()
                .copied()
                .filter(|e| {
                    e.effective_task_type() != TaskType::IndependentSentence
                        && !is_fresh_stage(e.stage)
                })
                .collect();
            push_from(&matching_non_fresh, 7, &mut chosen, &mut seen_ids);
            push_from(&guided_prio, 7, &mut chosen, &mut seen_ids);
            push_from(&ind_prio, DEFAULT_SET_SIZE, &mut chosen, &mut seen_ids);
            push_from(&open_prio, DEFAULT_SET_SIZE, &mut chosen, &mut seen_ids);
            push_from(&guided_prio, DEFAULT_SET_SIZE, &mut chosen, &mut seen_ids);
            push_from(&sup_prio, DEFAULT_SET_SIZE, &mut chosen, &mut seen_ids);
        }
        PracticeMode::MoreReps => {
            push_from(&guided_prio, 6, &mut chosen, &mut seen_ids);
            push_from(&ind_prio, DEFAULT_SET_SIZE, &mut chosen, &mut seen_ids);
            push_from(&open_prio, DEFAULT_SET_SIZE, &mut chosen, &mut seen_ids);
            push_from(&sup_prio, DEFAULT_SET_SIZE, &mut chosen, &mut seen_ids);
            push_from(&guided_prio, DEFAULT_SET_SIZE, &mut chosen, &mut seen_ids);
        }
    }

    if let Some(index) = chosen.iter().position(|ex| Some(ex.id.as_str()) == probe) {
        chosen[..=index].rotate_right(1);
    }
    let is_delayed = mode == PracticeMode::DelayedReview;
    let mut slots: Vec<SetSlot> = chosen
        .into_iter()
        .enumerate()
        .map(|(i, ex)| {
            let mut slot = make_slot(i + 1, ex, false, false, false, None, is_delayed);
            slot.held_out = Some(ex.id.as_str()) == probe;
            slot
        })
        .collect();

    // Keep spaced recall separate from the advancement score, including on reinforcement days.
    if matches!(
        mode,
        PracticeMode::Standard | PracticeMode::MoreReps | PracticeMode::Targeted
    ) && !familiar_entry
    {
        let mut due_candidates: Vec<&PracticeMemoryRecord> = due_memory_cards
            .iter()
            .filter(|m| {
                !seen_ids.contains(m.exercise_id.as_str())
                    && (m.skill_id != skill_id
                        || skill.exercises.iter().any(|e| e.id == m.exercise_id))
                    && m.next_review_at.is_some_and(|due| due <= now)
                    && m.last_review_at
                        .is_some_and(|lr| (now - lr).num_hours() >= 12)
            })
            .collect();
        super::path::rank_due_cards(&mut due_candidates, now, skill_id, recall_evidence);
        due_candidates
            .retain(|m| super::curriculum::find_exercise(curriculum, &m.exercise_id).is_some());
        due_candidates.truncate(MAX_DUE_REVIEWS_PER_SET);

        for (next_slot_id, (idx, mem)) in
            (slots.len() + 1..).zip(due_candidates.into_iter().enumerate())
        {
            let insert_pos = if idx == 0 {
                3.min(slots.len())
            } else {
                8.min(slots.len())
            };
            if let Some(rev_ex) = super::curriculum::find_exercise(curriculum, &mem.exercise_id) {
                slots.insert(
                    insert_pos,
                    make_slot(next_slot_id, rev_ex, true, false, false, None, false),
                );
            }
        }
    }

    Some(ActivePracticeSet {
        set_id,
        presentation_id: None,
        skill_id: skill.id.clone(),
        mode,
        intro_dismissed: familiar_entry
            || match mode {
                PracticeMode::Targeted => false,
                PracticeMode::Standard => sets_completed > 0,
                _ => true,
            },
        calendar_variant_idx,
        slots,
        current_idx: 0,
        missed_categories: Vec::new(),
        finished: false,
        familiar_entry,
        deferred_assessment: false,
        bank_exhausted,
        eligible_independent_count,
        content_gap,
        processed_request_ids: Vec::new(),
    })
}

fn find_fresh_sibling_exercise_id(
    curriculum: &PracticeCurriculum,
    set: &ActivePracticeSet,
    missed_ex: &PracticeExercise,
) -> String {
    let pending_ids: HashSet<&str> = set
        .slots
        .iter()
        .skip(set.current_idx + 1)
        .map(|s| s.exercise_id.as_str())
        .collect();

    if let Some(skill) = curriculum
        .skills
        .iter()
        .find(|s| s.id == missed_ex.skill_id)
    {
        if let Some(sibling) = skill.exercises.iter().find(|ex| {
            ex.id != missed_ex.id
                && ex.pattern_group == missed_ex.pattern_group
                && !pending_ids.contains(ex.id.as_str())
        }) {
            return sibling.id.clone();
        }
        // A different recording from the same workbook unit may teach an
        // entirely different word. Retrieve this one again after a gap.
        if missed_ex.prompt_audio.is_some() {
            return missed_ex.id.clone();
        }
        if let Some(fallback) = skill
            .exercises
            .iter()
            .find(|ex| ex.id != missed_ex.id && !pending_ids.contains(ex.id.as_str()))
        {
            return fallback.id.clone();
        }
    }
    missed_ex.id.clone()
}

fn is_unaided_first(slot: &SetSlot) -> bool {
    slot.first_attempt_independent_pass
        && !slot.hint_used_before_first
        && !slot.self_assessed_only
        && !slot.is_uncertain
}

fn count_unaided_independent_passes(set: &ActivePracticeSet) -> usize {
    let mut seen_exercises: HashSet<&str> = HashSet::new();
    let mut count = 0usize;
    for slot in &set.slots {
        if slot.is_review || slot.is_requeued_error || slot.is_remediation {
            continue;
        }
        if slot.task_type == Some(TaskType::IndependentSentence)
            && slot.feature_tag.as_deref() != Some("dictation")
            && is_unaided_first(slot)
            && seen_exercises.insert(slot.exercise_id.as_str())
        {
            count += 1;
        }
    }
    count
}

fn can_early_advance(set: &ActivePracticeSet) -> bool {
    (set.familiar_entry || set.mode == PracticeMode::TestOut)
        && evaluate_set_completion(set).can_early_advance
}

fn spawn_feature_remediation(
    curriculum: &PracticeCurriculum,
    set: &mut ActivePracticeSet,
    missed_ex: &PracticeExercise,
) -> usize {
    let Some(skill) = curriculum
        .skills
        .iter()
        .find(|s| s.id == missed_ex.skill_id)
    else {
        return 0;
    };

    let pending_ids: HashSet<String> = set
        .slots
        .iter()
        .skip(set.current_idx + 1)
        .map(|s| s.exercise_id.clone())
        .collect();

    let missed_feature = missed_ex.effective_feature_tag();
    let mut retrievals: Vec<&PracticeExercise> = skill
        .exercises
        .iter()
        .filter(|ex| {
            ex.id != missed_ex.id
                && !pending_ids.contains(&ex.id)
                && matches!(
                    ex.effective_task_type(),
                    TaskType::ShortTypedRecall | TaskType::Recognition
                )
        })
        .collect();
    // Repair the missed form before contrasting it with another pronoun.
    retrievals.sort_by_key(|ex| usize::from(ex.effective_feature_tag() != missed_feature));
    retrievals.truncate(2);

    if retrievals.is_empty() {
        return 0;
    }

    let mut next_slot_id = set.slots.iter().map(|s| s.slot_id).max().unwrap_or(0) + 1;
    let insert_base = (set.current_idx + 1).min(set.slots.len());
    let mut inserted = 0usize;

    for (offset, ret_ex) in retrievals.into_iter().enumerate() {
        set.slots.insert(
            insert_base + offset,
            make_slot(
                next_slot_id,
                ret_ex,
                false,
                false,
                true,
                Some(missed_feature.to_string()),
                false,
            ),
        );
        next_slot_id += 1;
        inserted += 1;
    }
    // Bring the missed sentence back after its micro-reps, so the scaffold
    // returns to the authentic task rather than drifting to another item.
    set.slots.insert(
        insert_base + inserted,
        make_slot(
            next_slot_id,
            missed_ex,
            false,
            false,
            true,
            Some(missed_feature.to_string()),
            false,
        ),
    );
    inserted += 1;
    inserted
}

/// Applies a submission to the active set, strictly separating first attempts from retries/hints,
/// computing FSRS-6 updates ONLY on objective first attempts, and supporting idempotent retries.
pub fn record_slot_submission(
    set: &mut ActivePracticeSet,
    exercise: &PracticeExercise,
    curriculum: &PracticeCurriculum,
    grade_result: &GradeResult,
    used_hint: bool,
    existing_memory: Option<&PracticeMemoryRecord>,
    now: DateTime<Utc>,
) -> Option<SubmissionUpdate> {
    let mut assist = AssistanceFlags::default();
    if used_hint {
        assist.used_hint_or_example = true;
    }
    record_slot_submission_with_context(
        set,
        exercise,
        curriculum,
        grade_result,
        assist,
        None,
        "",
        existing_memory,
        now,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn record_slot_submission_with_context(
    set: &mut ActivePracticeSet,
    exercise: &PracticeExercise,
    curriculum: &PracticeCurriculum,
    grade_result: &GradeResult,
    assist_flags: AssistanceFlags,
    request_id: Option<&str>,
    learner_answer: &str,
    existing_memory: Option<&PracticeMemoryRecord>,
    now: DateTime<Utc>,
) -> Option<SubmissionUpdate> {
    record_slot_submission_with_fsrs(
        set,
        exercise,
        curriculum,
        grade_result,
        assist_flags,
        request_id,
        learner_answer,
        existing_memory,
        DEFAULT_DESIRED_RETENTION,
        &FsrsWeights::default(),
        now,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn record_slot_submission_with_fsrs(
    set: &mut ActivePracticeSet,
    exercise: &PracticeExercise,
    curriculum: &PracticeCurriculum,
    grade_result: &GradeResult,
    mut assist_flags: AssistanceFlags,
    request_id: Option<&str>,
    learner_answer: &str,
    existing_memory: Option<&PracticeMemoryRecord>,
    desired_retention: f64,
    fsrs_weights: &FsrsWeights,
    now: DateTime<Utc>,
) -> Option<SubmissionUpdate> {
    if set.current_idx >= set.slots.len() {
        return None;
    }

    if let Some(rid) = request_id.filter(|r| !r.is_empty()) {
        if set.processed_request_ids.iter().any(|p| p == rid) {
            let slot = &set.slots[set.current_idx];
            return Some(SubmissionUpdate {
                is_first_attempt: false,
                independent_first_pass: slot.first_attempt_independent_pass,
                requeued_exercise_id: None,
                fsrs_update: None,
                duplicate_ignored: true,
                attempt_consumed: false,
                remediation_inserted_count: 0,
                can_early_advance: can_early_advance(set),
                assistance: slot.assistance,
            });
        }
    }

    {
        let slot = &mut set.slots[set.current_idx];
        slot.assistance.merge_from(assist_flags);
        assist_flags = slot.assistance;
        if !learner_answer.trim().is_empty() {
            slot.current_draft = Some(learner_answer.to_string());
            if (grade_result.is_open_task || slot.self_assessed_only)
                && slot.initial_draft.is_none()
            {
                slot.initial_draft = Some(learner_answer.to_string());
            }
        }
    }

    // Blank inputs or initial open-task criteria previews never consume an attempt or touch FSRS
    if !grade_result.attempt_consumed {
        return Some(SubmissionUpdate {
            is_first_attempt: false,
            independent_first_pass: set.slots[set.current_idx].first_attempt_independent_pass,
            requeued_exercise_id: None,
            fsrs_update: None,
            duplicate_ignored: false,
            attempt_consumed: false,
            remediation_inserted_count: 0,
            can_early_advance: can_early_advance(set),
            assistance: assist_flags,
        });
    }

    if let Some(rid) = request_id.filter(|r| !r.is_empty()) {
        set.processed_request_ids.push(rid.to_string());
        if set.processed_request_ids.len() > 64 {
            let overflow = set.processed_request_ids.len() - 64;
            set.processed_request_ids.drain(0..overflow);
        }
    }

    let is_first_attempt = !set.slots[set.current_idx].first_attempt_done;
    let slot_skill_id = set.slots[set.current_idx].skill_id.clone();
    let is_requeued = set.slots[set.current_idx].is_requeued_error;
    let is_remediation = set.slots[set.current_idx].is_remediation;
    let assisted = assist_flags.is_assisted();
    let self_assessed = grade_result.self_assessed_only;
    let is_original_non_remedial_attempt = is_first_attempt && !is_requeued && !is_remediation;

    {
        let slot = &mut set.slots[set.current_idx];
        slot.attempts_on_slot = slot.attempts_on_slot.saturating_add(1);
        slot.last_request_id = request_id.map(str::to_string);
        slot.last_verdict = Some(grade_result.verdict);
        slot.self_assessed_only = self_assessed;
        slot.is_uncertain = grade_result.verdict == GradeVerdict::UncertainWording;
        if is_first_attempt {
            slot.first_attempt_done = true;
            slot.hint_used_before_first = assisted;
            slot.first_attempt_independent_pass = is_original_non_remedial_attempt
                && grade_result.passed
                && !assisted
                && !self_assessed;
        }
        if grade_result.passed {
            slot.completed = true;
        } else if grade_result.repair_clue.is_some() {
            slot.repair_prompted = true;
        }
    }

    let mut requeued_exercise_id = None;
    let mut fsrs_update = None;
    let mut remediation_inserted_count = 0usize;

    if is_original_non_remedial_attempt {
        if let Some(cat) = grade_result.error_category {
            if !set.missed_categories.contains(&cat) {
                set.missed_categories.push(cat);
            }
        }

        // Self-assessed tasks/uncertain confirmations never produce positive independent FSRS reviews
        if !self_assessed {
            let flags = BehavioralFlags {
                recalled: grade_result.passed,
                needed_hint: assisted,
                primed_in_prompt: matches!(exercise.stage, ExerciseStage::Supported),
                error_severity: if grade_result.passed {
                    grade_result.error_severity
                } else {
                    ErrorSeverity::Major
                },
                fast_fluent: false,
            };
            let grade = map_flags_to_grade(&flags);
            let mem_state = existing_memory.map(|m| MemoryState {
                stability: m.stability,
                difficulty: m.difficulty,
                reps: m.reps,
                lapses: m.lapses,
                state: m.state,
            });
            let elapsed_days = existing_memory
                .and_then(|m| m.last_review_at)
                .map(|lr| (now - lr).num_seconds().max(0) as f64 / 86_400.0)
                .unwrap_or(0.0);
            let tr = review_card(
                mem_state.as_ref(),
                grade,
                elapsed_days,
                desired_retention,
                fsrs_weights,
                now,
            );
            fsrs_update = Some(FsrsUpdatePlan {
                // Reuse the transition's exact weights and pre-grade state.
                predicted_retention: existing_memory
                    .filter(|m| {
                        m.reps > 0
                            && m.state != CardState::New
                            && m.stability.is_finite()
                            && m.stability > 0.0
                            && elapsed_days > 0.0
                    })
                    .map(|_| tr.retrievability_before),
                exercise_id: exercise.id.clone(),
                skill_id: slot_skill_id.clone(),
                grade,
                stability: tr.stability,
                difficulty: tr.difficulty,
                reps: tr.reps,
                lapses: tr.lapses,
                state: tr.state,
                last_review_at: tr.last_review_at,
                next_review_at: tr.next_review_at,
            });
        }

        if !grade_result.passed
            && !self_assessed
            && !set.slots[set.current_idx].chat_review
            && !set.slots[set.current_idx + 1..]
                .iter()
                .any(|s| s.chat_review && s.exercise_id == exercise.id)
            && !is_requeued
            && !is_remediation
            && set.mode != PracticeMode::TestOut
            && set.mode != PracticeMode::DelayedReview
        {
            let should_remediate = matches!(
                exercise.effective_task_type(),
                TaskType::IndependentSentence | TaskType::GuidedTransform
            ) && !set.slots[set.current_idx].remediation_spawned;

            if should_remediate {
                remediation_inserted_count = spawn_feature_remediation(curriculum, set, exercise);
                if remediation_inserted_count > 0 {
                    set.slots[set.current_idx].remediation_spawned = true;
                }
            }

            if remediation_inserted_count == 0 {
                let fresh_id = find_fresh_sibling_exercise_id(curriculum, set, exercise);
                if let Some(fresh_ex) = super::curriculum::find_exercise(curriculum, &fresh_id) {
                    let next_slot_id = set.slots.iter().map(|s| s.slot_id).max().unwrap_or(0) + 1;
                    let insert_at =
                        (set.current_idx + 1 + REQUEUE_INTERVENING_GAP).min(set.slots.len());
                    set.slots.insert(
                        insert_at,
                        make_slot(next_slot_id, fresh_ex, false, true, false, None, false),
                    );
                    requeued_exercise_id = Some(fresh_id);
                }
            }
        }
    }

    Some(SubmissionUpdate {
        is_first_attempt,
        independent_first_pass: set.slots[set.current_idx].first_attempt_independent_pass,
        requeued_exercise_id,
        fsrs_update,
        duplicate_ignored: false,
        attempt_consumed: true,
        remediation_inserted_count,
        can_early_advance: can_early_advance(set),
        assistance: assist_flags,
    })
}

/// Reclassify saved transcription slots without changing IDs, drafts or first attempts.
pub fn normalize_saved_dictation(set: &mut ActivePracticeSet) {
    let mut legacy = false;
    for slot in &mut set.slots {
        if slot.feature_tag.as_deref() == Some("dictation") {
            legacy |= !slot.is_review && slot.task_type == Some(TaskType::IndependentSentence);
            slot.task_type = Some(TaskType::ShortTypedRecall);
            slot.is_fresh_production = false;
        }
    }
    if legacy
        && set.skill_id.starts_with("sofad_cxn2_")
        && !set
            .slots
            .iter()
            .any(|s| !s.is_review && s.task_type == Some(TaskType::IndependentSentence))
    {
        set.eligible_independent_count = 0;
    }
}

pub fn advance_set_cursor(set: &mut ActivePracticeSet) -> bool {
    if set.current_idx + 1 < set.slots.len() {
        set.current_idx += 1;
        false
    } else {
        set.finished = true;
        true
    }
}

#[derive(Debug, Serialize)]
pub struct RepairFocus<'a> {
    pub exercise_id: &'a str,
    pub feature: &'a str,
    pub task: TaskType,
    pub attempts: usize,
    pub unaided: usize,
}

/// Rank by recoverable first tries, not by how often someone pressed Retry.
pub fn repair_focus<'a>(
    set: &'a ActivePracticeSet,
    disputed: &HashSet<String>,
) -> Option<RepairFocus<'a>> {
    let mut groups: Vec<RepairFocus> = Vec::new();
    for slot in &set.slots {
        if slot.is_review
            || slot.is_remediation
            || slot.is_requeued_error
            || slot.is_uncertain
            || !slot.first_attempt_done
            || slot.self_assessed_only
            || slot.skill_id != set.skill_id
            || disputed.contains(&slot.exercise_id)
        {
            continue;
        }
        let Some(task) = slot.task_type else { continue };
        if task == TaskType::SelfAssessedOpen {
            continue;
        }
        let feature = slot.feature_tag.as_deref().unwrap_or_default();
        let index = groups
            .iter()
            .position(|g| g.task == task && g.feature == feature)
            .unwrap_or_else(|| {
                groups.push(RepairFocus {
                    exercise_id: &slot.exercise_id,
                    feature,
                    task,
                    attempts: 0,
                    unaided: 0,
                });
                groups.len() - 1
            });
        let group = &mut groups[index];
        group.attempts += 1;
        if is_unaided_first(slot) {
            group.unaided += 1;
        } else {
            group.exercise_id = &slot.exercise_id;
        }
    }
    groups
        .into_iter()
        .filter(|g| g.attempts > g.unaided)
        .max_by_key(|g| (g.attempts - g.unaided, g.task != TaskType::Recognition))
}

/// Keep due reviews at their planned positions and preserve the production quota.
pub fn lead_with_repair(set: &mut ActivePracticeSet, cur: &PracticeCurriculum, id: &str) {
    if set.mode != PracticeMode::Targeted || set.slots.is_empty() {
        return;
    }
    let Some(skill) = super::curriculum::find_skill(cur, &set.skill_id) else {
        return;
    };
    let Some(target) = skill.exercises.iter().find(|ex| ex.id == id) else {
        return;
    };
    let task = target.effective_task_type();
    if task == TaskType::SelfAssessedOpen || target.calendar_id.is_some() {
        return;
    }
    let position = set.slots.iter().position(|s| s.exercise_id == id);
    if position.is_some_and(|i| set.slots[i].is_review) {
        return;
    }
    let index = position
        .or_else(|| {
            set.slots
                .iter()
                .rposition(|s| !s.is_review && s.task_type == Some(task))
        })
        .or_else(|| {
            set.slots
                .iter()
                .rposition(|s| !s.is_review && s.task_type != Some(TaskType::IndependentSentence))
        });
    if let Some(i) = index {
        let first_id = set.slots[0].slot_id;
        let old_id = set.slots[i].slot_id;
        set.slots.swap(0, i);
        set.slots[i].slot_id = old_id;
        set.slots[0] = make_slot(first_id, target, false, false, false, None, false);
    }
}

pub fn evaluate_set_completion(set: &ActivePracticeSet) -> SetSummary {
    let mut total_skill_items = 0usize;
    let mut independent_first_correct = 0usize;
    let mut fresh_production_total = 0usize;
    let mut fresh_production_independent_correct = 0usize;
    let mut retries_count = 0usize;
    let mut hints_used_count = 0usize;
    let mut reviews_completed = 0usize;

    let mut independent_sentence_total = 0usize;
    let mut guided_transform_total = 0usize;
    let mut guided_transform_unaided_first = 0usize;
    let mut short_recall_total = 0usize;
    let mut short_recall_unaided_first = 0usize;
    let mut recognition_total = 0usize;
    let mut self_assessed_total = 0usize;
    let mut self_assessed_completed = 0usize;
    let mut uncertain_count = 0usize;

    for slot in &set.slots {
        if slot.is_review {
            if slot.completed {
                reviews_completed += 1;
            }
            continue;
        }
        if slot.is_requeued_error || slot.is_remediation {
            continue;
        }
        if slot.is_uncertain {
            uncertain_count += 1;
        }
        total_skill_items += 1;
        let assisted = slot.hint_used_before_first || slot.assistance.is_assisted();
        let unaided_first = is_unaided_first(slot);

        if unaided_first {
            independent_first_correct += 1;
        }
        if slot.is_fresh_production && slot.feature_tag.as_deref() != Some("dictation") {
            fresh_production_total += 1;
            if unaided_first {
                fresh_production_independent_correct += 1;
            }
        }

        let tt = if slot.feature_tag.as_deref() == Some("dictation") {
            TaskType::ShortTypedRecall
        } else {
            slot.task_type.unwrap_or(if slot.self_assessed_only {
                TaskType::SelfAssessedOpen
            } else if slot.is_fresh_production {
                TaskType::IndependentSentence
            } else {
                TaskType::ShortTypedRecall
            })
        };

        match tt {
            TaskType::IndependentSentence => {
                independent_sentence_total += 1;
            }
            TaskType::GuidedTransform => {
                guided_transform_total += 1;
                if unaided_first {
                    guided_transform_unaided_first += 1;
                }
            }
            TaskType::ShortTypedRecall => {
                short_recall_total += 1;
                if unaided_first {
                    short_recall_unaided_first += 1;
                }
            }
            TaskType::Recognition => {
                recognition_total += 1;
            }
            TaskType::SelfAssessedOpen => {
                self_assessed_total += 1;
                if slot.completed {
                    self_assessed_completed += 1;
                }
            }
        }

        if slot.attempts_on_slot > 1 {
            retries_count += (slot.attempts_on_slot - 1) as usize;
        }
        if assisted {
            hints_used_count += 1;
        }
    }

    let independent_sentence_unaided_first = count_unaided_independent_passes(set);
    let min_correct =
        ((total_skill_items as f64) * ADVANCEMENT_MIN_INDEPENDENT_RATIO).ceil() as usize;
    let verified_mastery = match set.mode {
        PracticeMode::TestOut => {
            total_skill_items > 0
                && independent_first_correct == total_skill_items
                && independent_sentence_unaided_first >= ADVANCEMENT_MIN_FRESH_PRODUCTION
        }
        PracticeMode::DelayedReview => false,
        _ => {
            total_skill_items > 0
                && independent_first_correct >= min_correct
                && independent_sentence_unaided_first >= ADVANCEMENT_MIN_FRESH_PRODUCTION
        }
    };

    let can_early_advance = match set.mode {
        PracticeMode::TestOut => {
            independent_sentence_unaided_first >= ADVANCEMENT_MIN_FRESH_PRODUCTION
        }
        PracticeMode::Standard => {
            set.familiar_entry
                && independent_sentence_unaided_first >= ADVANCEMENT_MIN_FRESH_PRODUCTION
        }
        _ => false,
    };
    let insufficient_prompts_advance = set.mode != PracticeMode::DelayedReview
        && set.eligible_independent_count < ADVANCEMENT_MIN_FRESH_PRODUCTION
        && total_skill_items > 0
        && (set.mode != PracticeMode::TestOut || independent_first_correct == total_skill_items)
        && independent_first_correct >= min_correct;
    let advanced = verified_mastery
        || (set.deferred_assessment && can_early_advance)
        || insufficient_prompts_advance;

    let independent_production_status = if verified_mastery {
        "verified"
    } else if set.eligible_independent_count < ADVANCEMENT_MIN_FRESH_PRODUCTION
        && independent_sentence_total < ADVANCEMENT_MIN_FRESH_PRODUCTION
    {
        "pending_insufficient_prompts"
    } else if set.deferred_assessment && advanced {
        "deferred"
    } else if self_assessed_total > 0 && independent_sentence_total == 0 {
        "self_assessed_only"
    } else {
        "pending_need_more_independent"
    }
    .to_string();

    let should_advance =
        advanced || (set.mode == PracticeMode::DelayedReview && independent_first_correct > 0);
    let recommended_next_mode = if should_advance {
        PracticeMode::Standard
    } else {
        PracticeMode::Targeted
    };

    let summary_message = if set.mode == PracticeMode::DelayedReview {
        if should_advance {
            "Recalled without help. Return to your course.".into()
        } else {
            "This review needed support. Practice the pattern again.".into()
        }
    } else if insufficient_prompts_advance && !verified_mastery {
        format!("{independent_first_correct}/{total_skill_items} unaided. Move on now. Writing mastery needs more verified sentence prompts.")
    } else if set.content_gap.is_some() {
        format!("{independent_first_correct}/{total_skill_items} unaided. Practice the missed patterns again. Aim for {min_correct} without help.")
    } else if verified_mastery {
        format!(
            "Verified mastery — {independent_first_correct}/{total_skill_items} unaided first attempts ({independent_sentence_unaided_first} independent sentences)."
        )
    } else if advanced && set.deferred_assessment {
        format!(
            "Advanced with deferred assessment — {independent_sentence_unaided_first} unaided independent sentences succeeded; remaining checks deferred."
        )
    } else {
        format!(
            "{independent_first_correct}/{total_skill_items} unaided first attempts ({independent_sentence_unaided_first} independent sentences). Let's target the tricky spots."
        )
    };

    SetSummary {
        skill_id: set.skill_id.clone(),
        mode: set.mode,
        total_skill_items,
        independent_first_correct,
        fresh_production_total,
        fresh_production_independent_correct,
        retries_count,
        hints_used_count,
        reviews_completed,
        should_advance,
        recommended_next_mode,
        summary_message,
        advanced,
        verified_mastery,
        independent_production_status,
        content_gap: set.content_gap.clone(),
        can_early_advance,
        deferred_assessment: set.deferred_assessment,
        bank_exhausted: set.bank_exhausted,
        independent_sentence_total,
        independent_sentence_unaided_first,
        guided_transform_total,
        guided_transform_unaided_first,
        short_recall_total,
        short_recall_unaided_first,
        recognition_total,
        self_assessed_total,
        self_assessed_completed,
        uncertain_count,
    }
}
