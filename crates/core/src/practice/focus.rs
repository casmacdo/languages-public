//! Chat may recommend existing practice, never write an answer key or a grade.
use super::engine::{make_slot, ActivePracticeSet, PracticeMode, REQUEUE_INTERVENING_GAP};
use super::{PracticeCurriculum, PracticeExercise, TaskType};
use chrono::{DateTime, Duration, Utc};

pub fn next_check(now: DateTime<Utc>) -> DateTime<Utc> {
    now + Duration::days(1)
}

pub fn eligible(ex: &PracticeExercise) -> bool {
    !ex.accepted.is_empty()
        && ex.effective_task_type() != TaskType::SelfAssessedOpen
        && ex.calendar_id.is_none()
}

/// Keep social messages and product support out of the learning profile even
/// if the model latches on to an earlier turn in the conversation.
pub fn is_acknowledgment(message: &str) -> bool {
    let normalized = super::grader::normalize_for_match(message);
    matches!(
        normalized.trim_matches(|c: char| !c.is_alphabetic()),
        "ok" | "okay"
            | "got it"
            | "thanks"
            | "thank you"
            | "thanks a lot"
            | "thank you so much"
            | "merci"
            | "merci beaucoup"
            | "d'accord"
            | "compris"
            | "je comprends"
            | "parfait"
            | "cool"
    )
}

pub fn can_suggest(message: &str) -> bool {
    let text = super::grader::normalize_for_match(message);
    !is_acknowledgment(message)
        && ![
            "keyboard shortcut",
            "hotkey",
            "audio cuts out",
            "audio is cut",
            "audio won't play",
            "report a bug",
            "button doesn't work",
            "raccourci clavier",
            "le son coupe",
            "how do i replay",
            "where do i click",
            "how do i skip",
        ]
        .iter()
        .any(|phrase| text.contains(phrase))
}

/// The model can point only at the current item or one of these curriculum
/// objectives. Prefer short retrieval over an unrelated composition task.
pub fn candidates<'a>(
    cur: &'a PracticeCurriculum,
    current: &'a PracticeExercise,
    question: &str,
) -> Vec<(&'a PracticeExercise, &'a str)> {
    let Some(owner) = super::curriculum::find_skill(cur, &current.skill_id) else {
        return vec![];
    };
    let mut result = Vec::new();
    if eligible(current) {
        result.push((current, owner.title.as_str()));
    }
    let question = super::grader::strip_accents(&question.chars().take(500).collect::<String>());
    let terms: Vec<_> = question
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| {
            w.len() >= 4
                && !matches!(
                    *w,
                    "this"
                        | "that"
                        | "what"
                        | "when"
                        | "with"
                        | "have"
                        | "does"
                        | "dans"
                        | "pour"
                        | "avec"
                        | "comment"
                )
        })
        .take(20)
        .collect();
    let mut ranked = Vec::new();
    for sk in &cur.skills {
        if sk.cefr_band != owner.cefr_band {
            continue;
        }
        let label = super::grader::strip_accents(&format!("{} {}", sk.title, sk.one_sentence_rule));
        let score = terms.iter().filter(|t| label.contains(**t)).count();
        if score > 0 {
            if let Some(ex) = sk
                .exercises
                .iter()
                .filter(|ex| eligible(ex) && ex.id != current.id)
                .filter_map(|ex| {
                    let prompt = super::grader::strip_accents(&ex.prompt);
                    let matches = terms.iter().filter(|t| prompt.contains(**t)).count();
                    // Broad workbook titles cover unrelated operations. Don't
                    // propose an arbitrary recording on the title alone.
                    if matches == 0 && (sk.id == owner.id || sk.id.starts_with("sofad_cxn2_")) {
                        return None;
                    }
                    Some((matches, ex))
                })
                .max_by_key(|(n, ex)| (*n, ex.effective_task_type() == TaskType::ShortTypedRecall))
                .map(|(_, ex)| ex)
            {
                ranked.push((score, ex, sk.title.as_str()));
            }
        }
    }
    ranked.sort_by_key(|(score, _, _)| std::cmp::Reverse(*score));
    result.extend(ranked.into_iter().take(4).map(|(_, ex, title)| (ex, title)));
    result
}

/// One extra check at most. Never change a scored slot into an unscored one.
/// For immediate transfer prefer another example of the very same pattern.
pub fn schedule(
    set: &mut ActivePracticeSet,
    cur: &PracticeCurriculum,
    target: &PracticeExercise,
    immediate: bool,
) -> bool {
    if !eligible(target)
        || set.familiar_entry
        || set.finished
        || matches!(
            set.mode,
            PracticeMode::TestOut | PracticeMode::DelayedReview
        )
        || set.slots.iter().any(|s| s.chat_review)
    {
        return false;
    }
    let start = if immediate { set.current_idx + 1 } else { 0 };
    let at = start + REQUEUE_INTERVENING_GAP;
    if at > set.slots.len() {
        return false;
    }
    let pending = |ex: &PracticeExercise| set.slots[start..].iter().any(|s| s.exercise_id == ex.id);
    let alternative = if immediate {
        super::curriculum::find_skill(cur, &target.skill_id).and_then(|sk| {
            sk.exercises.iter().find(|ex| {
                ex.id != target.id
                    && eligible(ex)
                    && !pending(ex)
                    && !target.pattern_group.is_empty()
                    && ex.pattern_group == target.pattern_group
                    && ex.accepted != target.accepted
            })
        })
    } else {
        None
    };
    let ex = alternative.unwrap_or(target);
    if let Some(slot) = set.slots[start..]
        .iter_mut()
        .find(|s| s.exercise_id == ex.id)
    {
        if slot.is_review || slot.is_requeued_error || slot.is_remediation {
            slot.chat_review = true;
            return true;
        }
        return false;
    }
    let id = set
        .slots
        .iter()
        .map(|s| s.slot_id)
        .max()
        .unwrap_or_default()
        + 1;
    // Immediate retrieval is reinforcement, not delayed-retention evidence.
    let mut slot = make_slot(id, ex, !immediate, false, immediate, None, false);
    slot.chat_review = true;
    set.slots.insert(at, slot);
    true
}
