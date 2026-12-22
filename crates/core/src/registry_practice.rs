//! Deterministic grading and multi-context building-block selection for
//! strict publisher-verified cards (`verified_cards` + `block_memory`).

use crate::practice::grader::normalize_french;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifiedAnswerKey {
    #[serde(default)]
    pub slot_index: usize,
    pub accepted_text: String,
    #[serde(default)]
    pub normalized_text: String,
    #[serde(default)]
    pub evidence_kind: String,
    #[serde(default)]
    pub evidence_locator: String,
    #[serde(default)]
    pub feedback_fr: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifiedCardRecord {
    pub id: String,
    pub version: String,
    pub release_id: String,
    pub kind: String,
    pub skill: String,
    pub qc_level: Option<String>,
    pub origin: String,
    pub extraction_method: String,
    pub validity: String,
    pub assessment_role: String,
    pub instructions_fr: String,
    pub prompt_fr: String,
    pub body_fr: String,
    pub options: Vec<String>,
    pub answer_keys: Vec<VerifiedAnswerKey>,
    pub blocks: Vec<String>,
    pub provenance: serde_json::Value,
    pub audio_r2_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockMemorySnapshot {
    pub block_id: String,
    pub modality: String,
    pub stability: f64,
    pub difficulty: f64,
    pub reps: u32,
    pub lapses: u32,
    pub state: String,
    pub last_review_at: Option<DateTime<Utc>>,
    pub due_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerifiedGradeOutcome {
    Matched,
    UnverifiedAlternative,
    Missed,
}

impl VerifiedGradeOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Matched => "matched",
            Self::UnverifiedAlternative => "unverified_alternative",
            Self::Missed => "missed",
        }
    }
}

/// Grade a learner answer strictly against publisher answer keys.
/// - Exact normalized match (preserving French accents) -> `Matched`.
/// - For open multi-word publisher answers (`short_text` with 4+ words), a
///   substantial non-matching French response returns `UnverifiedAlternative`
///   so valid unkeyed phrasings are logged without penalizing FSRS.
pub fn grade_verified_card(card: &VerifiedCardRecord, user_answer: &str) -> VerifiedGradeOutcome {
    let norm_user = normalize_french(user_answer);
    if norm_user.is_empty() {
        return VerifiedGradeOutcome::Missed;
    }
    for key in &card.answer_keys {
        let norm_key = normalize_french(&key.accepted_text);
        if !norm_key.is_empty() && norm_user == norm_key {
            return VerifiedGradeOutcome::Matched;
        }
    }
    if card.kind == "short_text" {
        let has_long_key = card
            .answer_keys
            .iter()
            .any(|k| k.accepted_text.split_whitespace().count() >= 4);
        if has_long_key && norm_user.split_whitespace().count() >= 2 {
            return VerifiedGradeOutcome::UnverifiedAlternative;
        }
    }
    VerifiedGradeOutcome::Missed
}

/// Select the highest-value next verified card for a learner:
/// 1. Hard-isolates `assessment_role` (`practice` vs `holdout`).
/// 2. Boosts cards containing due `block_memory` building blocks (+100).
/// 3. Boosts cards matching active avoided targets from MCP voice sessions (+60).
/// 4. Penalizes recently seen `card.id`s (-80) to rotate verified contexts for
///    the same building block rather than repeating one flashcard.
pub fn select_next_verified_card<'a>(
    cards: &'a [VerifiedCardRecord],
    block_memory: &[BlockMemorySnapshot],
    recent_card_ids: &HashSet<String>,
    avoided_voice_targets: &HashSet<String>,
    desired_role: &str,
    now: DateTime<Utc>,
) -> Option<&'a VerifiedCardRecord> {
    let due_blocks: HashSet<&str> = block_memory
        .iter()
        .filter(|b| b.due_at <= now)
        .map(|b| b.block_id.as_str())
        .collect();
    let seen_blocks: HashMap<&str, u32> = block_memory
        .iter()
        .map(|b| (b.block_id.as_str(), b.reps))
        .collect();
    let avoided_lower: Vec<String> = avoided_voice_targets
        .iter()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();

    cards
        .iter()
        .filter(|c| c.assessment_role == desired_role && !c.answer_keys.is_empty())
        .max_by(|a, b| {
            let sa = score_card(
                a,
                &due_blocks,
                &seen_blocks,
                recent_card_ids,
                &avoided_lower,
            );
            let sb = score_card(
                b,
                &due_blocks,
                &seen_blocks,
                recent_card_ids,
                &avoided_lower,
            );
            sa.cmp(&sb).then_with(|| b.id.cmp(&a.id))
        })
}

fn score_card(
    card: &VerifiedCardRecord,
    due_blocks: &HashSet<&str>,
    seen_blocks: &HashMap<&str, u32>,
    recent_card_ids: &HashSet<String>,
    avoided_lower: &[String],
) -> i32 {
    let mut score = 0i32;
    if card.validity == "key_matched" {
        score += 25;
    }
    if recent_card_ids.contains(&card.id) {
        score -= 80;
    }
    let mut due_hits = 0i32;
    let mut novel_hits = 0i32;
    let mut voice_hits = 0i32;
    for blk in &card.blocks {
        if due_blocks.contains(blk.as_str()) {
            due_hits += 1;
        } else if !seen_blocks.contains_key(blk.as_str()) {
            novel_hits += 1;
        }
        let blk_low = blk.to_lowercase();
        if avoided_lower.iter().any(|t| blk_low.contains(t)) {
            voice_hits += 1;
        }
    }
    score += due_hits.min(3) * 100;
    score += voice_hits.min(2) * 60;
    score += novel_hits.min(3) * 10;
    score
}
