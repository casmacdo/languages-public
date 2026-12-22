use crate::fsrs::{
    FsrsGrade, FsrsWeights, MemoryState, ReviewTransition, DEFAULT_DESIRED_RETENTION,
};
use crate::taxonomy::QcLevel;
use chrono::{DateTime, Utc};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Selection {
    pub qc_level: QcLevel,
    pub mode: String,
    pub policy: String,
    pub audio: String,
}

#[derive(Deserialize)]
pub struct Submission {
    pub id: String,
    pub release_id: String,
    pub version: String,
    pub mode: String,
    pub attempts: u32,
    pub answer: String,
}

/// Compare against the recorded wording, not a claim of semantic correctness.
pub fn compare(
    expected: &str,
    answer: &str,
    previous: Option<&ReviewTransition>,
    weights: &FsrsWeights,
    now: DateTime<Utc>,
) -> (bool, ReviewTransition) {
    let answer = super::grader::normalize_french(answer);
    let matched = !answer.is_empty() && answer == super::grader::normalize_french(expected);
    let memory = previous.map(|p| MemoryState {
        stability: p.stability,
        difficulty: p.difficulty,
        reps: p.reps,
        lapses: p.lapses,
        state: p.state,
    });
    let (_, transition, _) = super::comprehension::schedule_comprehension_review(
        if matched {
            FsrsGrade::Good
        } else {
            FsrsGrade::Again
        },
        answer.is_empty(),
        memory
            .as_ref()
            .zip(previous.map(|p| Some(p.last_review_at))),
        DEFAULT_DESIRED_RETENTION,
        weights,
        now,
    );
    (matched, transition)
}
