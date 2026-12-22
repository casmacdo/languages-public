//! Pure speaking-brief builder and anti-poisoning observation firewall for
//! two-way MCP voice/conversation sessions.
//!
//! Invariants:
//! - Read (`build_speaking_focus`): surfaces official `PO` competencies, due
//!   speaking targets, and structured recurring error counts (never echoing raw
//!   unconfirmed AI prose notes back into the next prompt).
//! - Write (`validate_speaking_observation`): enforces model provenance,
//!   idempotency per session, avoidance tracking (`elicited - produced`),
//!   per-session error caps, short TTL decay (14 days), and strict isolation
//!   from verified content and authoritative drill FSRS grades.

use crate::curriculum_graph::{CurriculumGraph, ObjectiveKind};
use crate::models::{ErrorLogEntry, MissedPhrase};
use crate::taxonomy::{ErrorCategory, QcLevel, SkillModality};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

pub const EVIDENCE_ORIGIN_AI_CONVERSATION: &str = "ai_conversation_observation";
pub const OBSERVATION_TTL_DAYS: i64 = 14;
pub const MAX_SESSION_OBSERVED_ERRORS: usize = 5;
pub const MAX_SPOKEN_COMPETENCIES: usize = 2;
pub const MAX_TARGET_BLOCKS: usize = 5;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpeakingCompetencyTarget {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub qc_level: QcLevel,
    pub source_ref: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpeakingBlockTarget {
    pub label: String,
    pub source: String,
    pub hint_en: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecurringErrorSignal {
    pub category: ErrorCategory,
    pub recent_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpeakingFocusBrief {
    pub active_qc_level: QcLevel,
    pub target_dialect: String,
    pub generated_at: DateTime<Utc>,
    pub spoken_competencies: Vec<SpeakingCompetencyTarget>,
    pub target_blocks: Vec<SpeakingBlockTarget>,
    pub recurring_errors: Vec<RecurringErrorSignal>,
    pub coaching_guardrails: Vec<String>,
}

pub struct SpeakingFocusInput<'a> {
    pub active_qc_level: QcLevel,
    pub target_dialect: &'a str,
    pub topics: &'a [String],
    pub due_chat_focus: &'a [String],
    pub missed_phrases: &'a [MissedPhrase],
    pub recent_errors: &'a [ErrorLogEntry],
    pub graph: &'a CurriculumGraph,
    pub now: DateTime<Utc>,
}

pub fn build_speaking_focus(input: &SpeakingFocusInput<'_>) -> SpeakingFocusBrief {
    let topic_set: HashSet<String> = input
        .topics
        .iter()
        .map(|t| t.trim().to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();

    // 1. Official PO (spoken production/interaction) competencies at the active QC band.
    let mut comp_candidates: Vec<(u8, usize, &crate::curriculum_graph::CurriculumObjective)> =
        input
            .graph
            .objectives
            .iter()
            .filter(|obj| {
                obj.qc_level == input.active_qc_level
                    && obj.modalities.contains(&SkillModality::PO)
                    && matches!(
                        obj.kind,
                        ObjectiveKind::CommunicativeFunction
                            | ObjectiveKind::Situation
                            | ObjectiveKind::Competency
                    )
            })
            .map(|obj| {
                let topic_hits = obj
                    .tags
                    .iter()
                    .filter(|tag| topic_set.contains(&tag.to_lowercase()))
                    .count();
                let kind_rank = match obj.kind {
                    ObjectiveKind::CommunicativeFunction => 0,
                    ObjectiveKind::Situation => 1,
                    _ => 2,
                };
                (kind_rank, usize::MAX - topic_hits, obj)
            })
            .collect();

    comp_candidates.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.id.cmp(&b.2.id)));

    let spoken_competencies: Vec<SpeakingCompetencyTarget> = comp_candidates
        .into_iter()
        .take(MAX_SPOKEN_COMPETENCIES)
        .map(|(_, _, obj)| SpeakingCompetencyTarget {
            id: obj.id.clone(),
            title: obj.title.clone(),
            kind: obj.kind.as_str().to_string(),
            qc_level: obj.qc_level,
            source_ref: obj.provenance.source_ref.clone(),
        })
        .collect();

    // 2. High-value speaking building blocks: missed phrases first, then due chat focus.
    let mut target_blocks: Vec<SpeakingBlockTarget> = Vec::new();
    let mut seen_labels: HashSet<String> = HashSet::new();

    for mp in input
        .missed_phrases
        .iter()
        .filter(|m| m.qc_level == input.active_qc_level)
    {
        if target_blocks.len() >= MAX_TARGET_BLOCKS {
            break;
        }
        let key = mp.french_phrase.trim().to_lowercase();
        if !key.is_empty() && seen_labels.insert(key) {
            target_blocks.push(SpeakingBlockTarget {
                label: mp.french_phrase.clone(),
                source: "missed_phrase".to_string(),
                hint_en: Some(mp.english_gloss.clone()),
            });
        }
    }

    for focus_id in input.due_chat_focus {
        if target_blocks.len() >= MAX_TARGET_BLOCKS {
            break;
        }
        let key = focus_id.trim().to_lowercase();
        if !key.is_empty() && seen_labels.insert(key) {
            target_blocks.push(SpeakingBlockTarget {
                label: focus_id.clone(),
                source: "due_chat_focus".to_string(),
                hint_en: None,
            });
        }
    }

    // 3. Structured error counts only (never echo raw unconfirmed AI prose back).
    let mut err_counts: BTreeMap<ErrorCategory, usize> = BTreeMap::new();
    for err in input.recent_errors {
        *err_counts.entry(err.category).or_insert(0) += 1;
    }
    let mut recurring_errors: Vec<RecurringErrorSignal> = err_counts
        .into_iter()
        .map(|(category, recent_count)| RecurringErrorSignal {
            category,
            recent_count,
        })
        .collect();
    recurring_errors.sort_by_key(|a| std::cmp::Reverse(a.recent_count));
    recurring_errors.truncate(3);

    let coaching_guardrails = vec![
        format!(
            "Stay at {} ({}) and accept natural Québec French (e.g. fin de semaine, magasiner, t'es, j'vais, y'a).",
            input.active_qc_level.as_str().to_uppercase(),
            input.target_dialect
        ),
        "Elicit the target spoken competencies and building blocks naturally without lecturing.".to_string(),
        "Never invent official answer keys or claim authoritative grammar certification.".to_string(),
        "Do NOT call write tools mid-conversation; send one batched summary via log_speaking_observation at session end.".to_string(),
    ];

    SpeakingFocusBrief {
        active_qc_level: input.active_qc_level,
        target_dialect: input.target_dialect.to_string(),
        generated_at: input.now,
        spoken_competencies,
        target_blocks,
        recurring_errors,
        coaching_guardrails,
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpeakingObservationInput {
    pub session_id: String,
    pub model_id: String,
    pub qc_level: QcLevel,
    pub duration_secs: f64,
    #[serde(default)]
    pub elicited_targets: Vec<String>,
    #[serde(default)]
    pub produced_targets: Vec<String>,
    #[serde(default)]
    pub observed_errors: Vec<ErrorCategory>,
    #[serde(default)]
    pub asr_uncertain: bool,
    pub brief_summary: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ValidatedSpeakingObservation {
    pub idempotency_key: String,
    pub session_id: String,
    pub model_id: String,
    pub qc_level: QcLevel,
    pub duration_secs: f64,
    pub evidence_origin: String,
    pub authoritative_grade_impact: bool,
    pub priority_boost_only: bool,
    pub elicited_targets: Vec<String>,
    pub produced_targets: Vec<String>,
    pub avoided_targets: Vec<String>,
    pub observed_errors: Vec<ErrorCategory>,
    pub asr_uncertain: bool,
    pub observed_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

/// Anti-poisoning firewall for two-way MCP speaking observations.
pub fn validate_speaking_observation(
    input: SpeakingObservationInput,
    now: DateTime<Utc>,
) -> Result<ValidatedSpeakingObservation, String> {
    let session_id = input.session_id.trim().to_string();
    if session_id.is_empty() {
        return Err("session_id is required for idempotent observation logging".to_string());
    }
    let model_id = input.model_id.trim().to_string();
    if model_id.is_empty() {
        return Err("model_id is required to track AI observation provenance".to_string());
    }

    let elicited: Vec<String> = dedup_clean(input.elicited_targets);
    let produced: Vec<String> = dedup_clean(input.produced_targets);
    let produced_lower: HashSet<String> = produced.iter().map(|s| s.to_lowercase()).collect();

    // Avoidance detection: requested in brief/conversation but never produced.
    let avoided: Vec<String> = elicited
        .iter()
        .filter(|t| !produced_lower.contains(&t.to_lowercase()))
        .cloned()
        .collect();

    // Cap & deduplicate error categories to prevent duplicate flooding.
    let mut seen_err: HashSet<ErrorCategory> = HashSet::new();
    let mut capped_errors: Vec<ErrorCategory> = Vec::new();
    for cat in input.observed_errors {
        if capped_errors.len() >= MAX_SESSION_OBSERVED_ERRORS {
            break;
        }
        if seen_err.insert(cat) {
            capped_errors.push(cat);
        }
    }

    Ok(ValidatedSpeakingObservation {
        idempotency_key: format!("conv_obs:{session_id}"),
        session_id,
        model_id,
        qc_level: input.qc_level,
        duration_secs: input.duration_secs.max(0.0),
        evidence_origin: EVIDENCE_ORIGIN_AI_CONVERSATION.to_string(),
        authoritative_grade_impact: false,
        priority_boost_only: true,
        elicited_targets: elicited,
        produced_targets: produced,
        avoided_targets: avoided,
        observed_errors: capped_errors,
        asr_uncertain: input.asr_uncertain,
        observed_at: now,
        expires_at: now + Duration::days(OBSERVATION_TTL_DAYS),
    })
}

fn dedup_clean(items: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in items {
        let trimmed = item.trim().to_string();
        let key = trimmed.to_lowercase();
        if !key.is_empty() && seen.insert(key) {
            out.push(trimmed);
        }
    }
    out
}
