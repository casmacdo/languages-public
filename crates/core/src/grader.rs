use crate::fsrs::{map_flags_to_grade, BehavioralFlags, ErrorSeverity, FsrsGrade};
use crate::models::{Provenance, TaskItem, TaskItemLearnerView, VerifiedModelAnswer};
use crate::provenance::{validate_human_provenance, ProvenanceError};
use crate::taxonomy::{Authorship, CurriculumRegister, ScoringMode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixedAnswerResult {
    pub is_correct: bool,
    pub matched_key: Option<String>,
    pub behavioral_flags: BehavioralFlags,
    pub computed_grade: FsrsGrade,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImperativeRegisterReport {
    pub has_imperative_marker: bool,
    pub detected_register: Option<CurriculumRegister>,
    pub register_consistent: bool,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelComparedEvaluation {
    pub guide_unlocked: bool,
    pub guide_payload: Option<String>,
    pub verified_model_answers: Vec<VerifiedModelAnswer>,
    pub deterministic_report: Option<ImperativeRegisterReport>,
}

fn normalize_answer(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for ch in s.chars() {
        let c = match ch {
            '’' | '‘' | '`' => '\'',
            _ => ch,
        };
        if c.is_alphanumeric() || c == '\'' || c == '-' {
            for lc in c.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_string()
}

/// Deterministic grading for `ScoringMode::FixedAnswer` items (cloze, Vrai/Faux, fixed keys).
pub fn grade_fixed_answer(expected_keys: &[String], learner_answer: &str) -> FixedAnswerResult {
    let norm_learner = normalize_answer(learner_answer);
    let matched_key = expected_keys
        .iter()
        .find(|k| !norm_learner.is_empty() && normalize_answer(k) == norm_learner)
        .cloned();
    let is_correct = matched_key.is_some();
    let flags = BehavioralFlags {
        recalled: is_correct,
        needed_hint: false,
        primed_in_prompt: false,
        error_severity: if is_correct {
            ErrorSeverity::None
        } else {
            ErrorSeverity::Major
        },
        fast_fluent: false,
    };
    let computed_grade = map_flags_to_grade(&flags);
    FixedAnswerResult {
        is_correct,
        matched_key,
        behavioral_flags: flags,
        computed_grade,
    }
}

/// Strictly withholds `guide_payload` and `verified_model_answers` until `attempt_count > 0`.
pub fn build_learner_view(
    item: &TaskItem,
    attempt_count: usize,
    verified_models: &[VerifiedModelAnswer],
) -> TaskItemLearnerView {
    let guide_unlocked = attempt_count > 0;
    TaskItemLearnerView {
        id: item.id.clone(),
        sequence_id: item.sequence_id.clone(),
        item_order: item.item_order,
        title: item.title.clone(),
        skill_modality: item.skill_modality,
        scoring_mode: item.scoring_mode,
        register: item.register,
        activity_payload: item.activity_payload.clone(),
        guide_unlocked,
        guide_payload: if guide_unlocked {
            item.guide_payload.clone()
        } else {
            None
        },
        verified_model_answers: if guide_unlocked {
            verified_models.to_vec()
        } else {
            Vec::new()
        },
        deterministic_check: item.deterministic_check,
        provenance: item.provenance.clone(),
    }
}

/// Evaluates a `ModelCompared` submission: unlocks verbatim UdeM Guide + verified model answers,
/// runs narrow deterministic checks where configured, and NEVER auto-scores open prose as right/wrong.
pub fn evaluate_model_compared(
    item: &TaskItem,
    learner_response: &str,
    verified_models: &[VerifiedModelAnswer],
) -> ModelComparedEvaluation {
    let deterministic_report = if item.scoring_mode == ScoringMode::ModelCompared {
        item.deterministic_check
            .map(|_| check_imperative_and_register_consistency(learner_response))
    } else {
        None
    };

    ModelComparedEvaluation {
        guide_unlocked: true,
        guide_payload: item.guide_payload.clone(),
        verified_model_answers: verified_models.to_vec(),
        deterministic_report,
    }
}

/// Narrow deterministic check for Francium Lesson 3, Activity 4 (*La fin de session*):
/// verifies imperative mood markers and consistent `tu` vs. `vous` register across a response.
pub fn check_imperative_and_register_consistency(response: &str) -> ImperativeRegisterReport {
    let lower = response.replace(['’', '‘', '`'], "'").to_ascii_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_alphabetic() && c != '\'')
        .filter(|t| !t.is_empty())
        .collect();

    let mut tu_markers = false;
    let mut vous_markers = false;
    let mut imperative_markers = false;

    const TU_WORDS: &[&str] = &[
        "tu",
        "ton",
        "ta",
        "tes",
        "toi",
        "te",
        "t'inquiète",
        "t'inquiete",
    ];
    const VOUS_WORDS: &[&str] = &["vous", "votre", "vos"];
    const SG_IMPERATIVE_VERBS: &[&str] = &[
        "organise",
        "étudie",
        "etudie",
        "dors",
        "fais",
        "prends",
        "mange",
        "bois",
        "travaille",
        "planifie",
        "commence",
        "évite",
        "evite",
        "abuse",
        "oublie",
        "reste",
        "sois",
        "aie",
        "va",
        "viens",
        "mets",
        "lève",
        "leve",
        "couche",
        "repose",
        "révise",
        "revise",
    ];
    const PL_IMPERATIVE_IRREGULAR: &[&str] = &["faites", "dites", "soyez", "ayez", "allez"];

    for (idx, &tok) in tokens.iter().enumerate() {
        let prev = idx.checked_sub(1).and_then(|i| tokens.get(i)).copied();

        if TU_WORDS.contains(&tok) {
            tu_markers = true;
        }
        if VOUS_WORDS.contains(&tok) {
            vous_markers = true;
        }

        // Negative imperative framing: ne/n'... pas/jamais/plus without subject pronoun
        let is_neg_head = tok == "ne" || tok.starts_with("n'");
        if is_neg_head && prev != Some("tu") && prev != Some("vous") && prev != Some("je") {
            imperative_markers = true;
            if let Some(stem) = tok.strip_prefix("n'") {
                if SG_IMPERATIVE_VERBS.contains(&stem) {
                    tu_markers = true;
                }
            }
        }

        if SG_IMPERATIVE_VERBS.contains(&tok)
            && prev != Some("tu")
            && prev != Some("il")
            && prev != Some("elle")
            && prev != Some("on")
        {
            imperative_markers = true;
            tu_markers = true;
        }

        let is_pl_imp =
            (tok.ends_with("ez") && tok.len() >= 4) || PL_IMPERATIVE_IRREGULAR.contains(&tok);
        if is_pl_imp && prev != Some("vous") {
            imperative_markers = true;
            vous_markers = true;
        }
    }

    let (detected_register, register_consistent) = match (tu_markers, vous_markers) {
        (true, true) => (Some(CurriculumRegister::Mixed), false),
        (true, false) => (Some(CurriculumRegister::Tu), true),
        (false, true) => (Some(CurriculumRegister::Vous), true),
        (false, false) => (None, true),
    };

    let mut notes = Vec::new();
    if !imperative_markers {
        notes.push(
            "No imperative verb marker detected; check affirmative or negative imperative form."
                .to_string(),
        );
    }
    if !register_consistent {
        notes.push("Mixed tu and vous forms detected; keep tutoiement or vouvoiement consistent across all advice.".to_string());
    }

    ImperativeRegisterReport {
        has_imperative_marker: imperative_markers,
        detected_register,
        register_consistent,
        notes,
    }
}

/// Promotes a tutor-approved alternative into `VerifiedModelAnswer` after validating provenance.
pub fn promote_tutor_verified_answer(
    id: impl Into<String>,
    task_item_id: impl Into<String>,
    answer_text: impl Into<String>,
    notes: Option<String>,
    mut provenance: Provenance,
    now: DateTime<Utc>,
) -> Result<VerifiedModelAnswer, ProvenanceError> {
    let answer_text = answer_text.into();
    provenance.authorship = Authorship::TutorVerified;
    validate_human_provenance(&answer_text, &provenance)?;
    Ok(VerifiedModelAnswer {
        id: id.into(),
        task_item_id: task_item_id.into(),
        answer_text,
        notes,
        provenance,
        created_at: now,
    })
}
