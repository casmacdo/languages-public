use crate::fsrs::{review_card, FsrsGrade, FsrsWeights, MemoryState, ReviewTransition};
use crate::practice::path::normalize_key;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const COMPREHENSION_SKILL_ID: &str = "podcast_comprehension";
pub const COMPREHENSION_PROMPT_VERSION: &str = "comprehension_v1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComprehensionQuestion {
    pub id: String,
    #[serde(default = "default_kind")]
    pub kind: String,
    pub question: String,
    pub evidence_quote: String,
    #[serde(default)]
    pub key_ideas: Vec<String>,
}

fn default_kind() -> String {
    "detail".to_string()
}

fn normalize_kind(raw: &str) -> String {
    let key = normalize_key(raw).replace(' ', "_");
    match key.as_str() {
        "main_idea" | "main" | "idea" | "idee_principale" => "main_idea".to_string(),
        "inference" | "infer" => "inference".to_string(),
        _ => "detail".to_string(),
    }
}

fn grounded_words(text: &str) -> String {
    normalize_key(text)
        .replace('\'', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn grounded(transcript_norm: &str, quote: &str) -> bool {
    let quote_norm = grounded_words(quote);
    if quote_norm.is_empty() || transcript_norm.is_empty() {
        return false;
    }
    format!(" {transcript_norm} ").contains(&format!(" {quote_norm} "))
}

fn value_as_array(raw: &Value) -> Vec<Value> {
    match raw {
        Value::Array(items) => items.clone(),
        Value::Object(map) => {
            if let Some(Value::Array(items)) = map.get("questions") {
                return items.clone();
            }
            if map.contains_key("question") {
                return vec![raw.clone()];
            }
            Vec::new()
        }
        Value::String(text) => {
            let trimmed = text
                .trim()
                .trim_start_matches("```json")
                .trim_start_matches("```")
                .trim_end_matches("```")
                .trim();
            if let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
                return value_as_array(&parsed);
            }
            if let (Some(start), Some(end)) = (trimmed.find('['), trimmed.rfind(']')) {
                if let Ok(parsed) =
                    serde_json::from_str::<Value>(trimmed.get(start..=end).unwrap_or(""))
                {
                    return value_as_array(&parsed);
                }
            }
            if let (Some(start), Some(end)) = (trimmed.find('{'), trimmed.rfind('}')) {
                if let Ok(parsed) =
                    serde_json::from_str::<Value>(trimmed.get(start..=end).unwrap_or(""))
                {
                    return value_as_array(&parsed);
                }
            }
            Vec::new()
        }
        _ => Vec::new(),
    }
}

/// Validates model JSON into at most three grounded, duplicate-free questions.
/// Any question whose evidence quote is not found in the transcript is dropped.
pub fn parse_ai_questions(transcript: &str, raw: &Value) -> Vec<ComprehensionQuestion> {
    let transcript_norm = grounded_words(transcript);
    let mut questions = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for item in value_as_array(raw).into_iter().take(9) {
        if questions.len() >= 3 {
            break;
        }
        let Some(question) = item
            .get("question")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|q| q.len() >= 6 && q.len() <= 240 && q.contains('?'))
        else {
            continue;
        };
        let Some(evidence_quote) = item
            .get("evidence_quote")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|quote| !quote.is_empty() && quote.len() <= 400)
        else {
            continue;
        };
        if !grounded(&transcript_norm, evidence_quote) {
            continue;
        }
        let question_norm = normalize_key(question);
        if question_norm.is_empty() || !seen.insert(question_norm) {
            continue;
        }
        let kind = item
            .get("kind")
            .and_then(Value::as_str)
            .map(normalize_kind)
            .unwrap_or_else(|| "detail".to_string());
        let mut key_ideas: Vec<String> = item
            .get("key_ideas")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|idea| !idea.is_empty() && idea.len() <= 220)
                    .map(str::to_string)
                    .take(3)
                    .collect()
            })
            .unwrap_or_default();
        if key_ideas.is_empty() {
            key_ideas.push(evidence_quote.to_string());
        }
        questions.push(ComprehensionQuestion {
            id: format!("q{}", questions.len() + 1),
            kind,
            question: question.to_string(),
            evidence_quote: evidence_quote.to_string(),
            key_ideas,
        });
    }
    questions
}

fn bounded_prefix(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    trimmed
        .chars()
        .take(max_chars)
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// Deterministic questions used when the model is unavailable or returns no
/// grounded question. They still ask about the clip's actual content and never
/// invent an external answer key.
pub fn fallback_questions(transcript: &str) -> Vec<ComprehensionQuestion> {
    let trimmed = transcript.trim();
    if trimmed.is_empty() || trimmed.split_whitespace().count() < 3 {
        return Vec::new();
    }
    let excerpt = bounded_prefix(trimmed, 320);
    let mut questions = vec![ComprehensionQuestion {
        id: "q1".to_string(),
        kind: "main_idea".to_string(),
        question: "De quoi parle principalement cet extrait ? Résume l'idée en une phrase."
            .to_string(),
        evidence_quote: excerpt.clone(),
        key_ideas: Vec::new(),
    }];
    if let Some(drill) = crate::practice::podcast_drill::build_podcast_listening_drill(
        "comprehension_fallback",
        trimmed,
    ) {
        if !drill.target_word.is_empty()
            && normalize_key(&excerpt).contains(&normalize_key(&drill.target_word))
        {
            questions.push(ComprehensionQuestion {
                id: "q2".to_string(),
                kind: "detail".to_string(),
                question: format!("Que dit l'extrait à propos de « {} » ?", drill.target_word),
                evidence_quote: excerpt,
                key_ideas: Vec::new(),
            });
        }
    }
    questions
}

pub fn question_exercise_id(clip_id: &str, question_id: &str) -> String {
    format!("comp_{clip_id}_{question_id}")
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredComprehensionQuestions {
    pub version: String,
    pub questions: Vec<ComprehensionQuestion>,
}

pub fn parse_stored_questions(raw: &str) -> Option<StoredComprehensionQuestions> {
    // Serde can deserialize a struct from an array; require the cache envelope.
    if !raw.trim_start().starts_with('{') {
        return None;
    }
    let stored: StoredComprehensionQuestions = serde_json::from_str(raw).ok()?;
    (!stored.version.is_empty()).then_some(stored)
}

impl StoredComprehensionQuestions {
    pub fn review_id(&self, slot_id: &str) -> String {
        format!("{slot_id}-{}", self.version)
    }

    pub fn review_slot(&self, review_id: &str) -> Option<&str> {
        let (slot_id, version) = review_id.split_once('-')?;
        if version != self.version {
            return None;
        }
        self.questions
            .iter()
            .find(|question| question.id == slot_id)
            .map(|question| question.id.as_str())
    }
}

/// Self-assessed comprehension review. Revealing key ideas before answering caps
/// a positive self-rating at Hard so assisted recall cannot inflate the schedule.
pub fn schedule_comprehension_review(
    grade: FsrsGrade,
    revealed: bool,
    previous: Option<(&MemoryState, Option<DateTime<Utc>>)>,
    desired_retention: f64,
    weights: &FsrsWeights,
    now: DateTime<Utc>,
) -> (FsrsGrade, ReviewTransition, bool) {
    let effective = if revealed && grade > FsrsGrade::Hard {
        FsrsGrade::Hard
    } else {
        grade
    };
    let last_at = previous.and_then(|(_, last)| last);
    let elapsed_days = last_at.map_or(0.0, |last| {
        (now - last).num_seconds().max(0) as f64 / 86_400.0
    });
    let memory = previous.map(|(mem, _)| mem);
    let transition = review_card(
        memory,
        effective,
        elapsed_days,
        desired_retention,
        weights,
        now,
    );
    let delayed_first = last_at.is_some_and(|last| (now - last).num_seconds() >= 86_400);
    (effective, transition, delayed_first)
}
