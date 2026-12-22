use crate::curriculum_graph::embedded_lexeme_skill_links;
use crate::models::{CefrBand, TaskSequence};
use crate::practice::engine::{
    ActivePracticeSet, PracticeMemoryRecord, PracticeMode, ADVANCEMENT_MIN_INDEPENDENT_RATIO,
    DELAYED_REVIEW_SET_SIZE,
};
use crate::practice::grader::strip_accents;
use crate::practice::PracticeCurriculum;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// Normalizes text for deterministic matching: lowercase, no accents, tokens separated by spaces.
pub fn normalize_key(text: &str) -> String {
    let lowered = strip_accents(text).to_lowercase();
    let mut out = String::with_capacity(lowered.len());
    let mut pending_space = false;
    for ch in lowered.chars() {
        if ch.is_alphanumeric() || ch == '\'' {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push(ch);
        } else {
            pending_space = true;
        }
    }
    out
}

fn key_tokens(text: &str) -> Vec<String> {
    normalize_key(text)
        .replace('\'', " ")
        .split_whitespace()
        .filter(|token| token.chars().any(|c| c.is_alphabetic()))
        .map(str::to_string)
        .collect()
}

fn meaningful_tokens(text: &str) -> HashSet<String> {
    const STOP: &[&str] = &[
        "le", "la", "les", "un", "une", "des", "de", "du", "au", "aux", "et", "a", "en", "pour",
        "sur", "son", "sa", "ses", "mon", "ma", "mes", "d", "l", "que", "qui", "ce", "cette",
        "ces", "dans", "avec", "par", "ne", "se", "me", "te", "nous", "vous", "ils", "elles",
        "est", "sont", "the", "of", "and",
    ];
    key_tokens(text)
        .into_iter()
        .filter(|token| token.len() >= 2 && !STOP.contains(&token.as_str()))
        .collect()
}

pub fn band_rank(band: CefrBand) -> u8 {
    match band {
        CefrBand::A1 => 1,
        CefrBand::A2 => 2,
        CefrBand::B1 => 3,
        CefrBand::B2 => 4,
        CefrBand::C1 => 5,
        CefrBand::C2 => 6,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SequenceSkillLink {
    pub sequence_id: String,
    pub skill_id: String,
    pub objective_id: String,
    pub confidence: f64,
    pub match_source: String,
}

#[derive(Debug, Clone)]
struct SkillRef {
    id: String,
    band: CefrBand,
    normalized_ref: String,
    ref_tokens: HashSet<String>,
}

fn phase_sequence_number(id: &str) -> Option<&str> {
    id.strip_prefix("seq_francium_phase2_seq_")
        .filter(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
}

/// Deterministically maps every Francium/corpus task sequence to practice skill and
/// objective IDs using its source reference. Unmatched sequences fall back to the
/// closest-band practice skill so no sequence is orphaned.
pub fn link_sequences_to_skills(
    curriculum: &PracticeCurriculum,
    sequences: &[TaskSequence],
) -> Vec<SequenceSkillLink> {
    let skill_refs: Vec<SkillRef> = curriculum
        .skills
        .iter()
        .map(|skill| {
            let reference = skill.source.francium_ref.clone().unwrap_or_default();
            SkillRef {
                id: skill.id.clone(),
                band: skill.cefr_band,
                ref_tokens: meaningful_tokens(&reference),
                normalized_ref: normalize_key(&format!(
                    "{reference} {} {}",
                    skill.title, skill.short_label
                )),
            }
        })
        .collect();

    let mut links: Vec<SequenceSkillLink> = Vec::new();
    for seq in sequences {
        let normalized_title = normalize_key(&seq.title);
        let title_tokens = meaningful_tokens(&seq.title);
        let phase_num = phase_sequence_number(&seq.id);
        let mut matched = false;
        for skill in &skill_refs {
            let mut base: Option<(f64, &'static str)> = None;
            if let Some(num) = phase_num {
                if skill
                    .normalized_ref
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .windows(2)
                    .any(|pair| pair[0] == "sequence" && pair[1] == num)
                {
                    base = Some((0.95, "sequence_ref"));
                }
            }
            if base.is_none()
                && normalized_title.len() >= 3
                && skill.normalized_ref.contains(&normalized_title)
            {
                base = Some((0.9, "title_ref"));
            }
            if base.is_none() && title_tokens.len() >= 2 {
                let shared = title_tokens.intersection(&skill.ref_tokens).count();
                let ratio = shared as f64 / title_tokens.len() as f64;
                if shared == title_tokens.len() {
                    base = Some((0.85, "token_ref"));
                } else if shared >= 2 && ratio >= 0.75 {
                    base = Some((0.78, "token_ref"));
                }
            }
            if let Some((base_confidence, source)) = base {
                let distance = band_rank(seq.cefr_band).abs_diff(band_rank(skill.band)) as f64;
                // Longer titles are more specific when several sequence titles appear
                // inside the same source reference (e.g. "Mieux manger sur le campus"
                // over "Le campus").
                let title_words = normalized_title.split_whitespace().count().min(8) as f64;
                let specificity = title_words * 0.005;
                let confidence = (base_confidence + specificity - distance * 0.02).clamp(0.5, 0.99);
                links.push(SequenceSkillLink {
                    sequence_id: seq.id.clone(),
                    skill_id: skill.id.clone(),
                    objective_id: format!("skill.{}", skill.id),
                    confidence,
                    match_source: source.to_string(),
                });
                matched = true;
            }
        }
        if !matched {
            let fallback = skill_refs
                .iter()
                .min_by(|a, b| {
                    let da = band_rank(seq.cefr_band).abs_diff(band_rank(a.band));
                    let db = band_rank(seq.cefr_band).abs_diff(band_rank(b.band));
                    let oa = title_tokens.intersection(&a.ref_tokens).count();
                    let ob = title_tokens.intersection(&b.ref_tokens).count();
                    da.cmp(&db)
                        .then_with(|| ob.cmp(&oa))
                        .then_with(|| a.id.cmp(&b.id))
                })
                .or_else(|| skill_refs.first());
            if let Some(skill) = fallback {
                let distance = band_rank(seq.cefr_band).abs_diff(band_rank(skill.band)) as f64;
                links.push(SequenceSkillLink {
                    sequence_id: seq.id.clone(),
                    skill_id: skill.id.clone(),
                    objective_id: format!("skill.{}", skill.id),
                    confidence: (0.2 - distance * 0.02).max(0.05),
                    match_source: "band_fallback".to_string(),
                });
            }
        }
    }
    links.sort_by(|a, b| {
        a.sequence_id
            .cmp(&b.sequence_id)
            .then_with(|| b.confidence.total_cmp(&a.confidence))
            .then_with(|| a.skill_id.cmp(&b.skill_id))
    });
    links.dedup_by(|a, b| a.sequence_id == b.sequence_id && a.skill_id == b.skill_id);
    links
}

pub fn best_sequence_for_skill<'a>(
    links: &'a [SequenceSkillLink],
    skill_id: &str,
) -> Option<&'a SequenceSkillLink> {
    links
        .iter()
        .filter(|link| link.skill_id == skill_id)
        .max_by(|a, b| {
            a.confidence
                .total_cmp(&b.confidence)
                .then_with(|| b.sequence_id.cmp(&a.sequence_id))
        })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ContentTags {
    #[serde(default)]
    pub topic_tags: Vec<String>,
    #[serde(default)]
    pub skill_ids: Vec<String>,
    #[serde(default)]
    pub objective_ids: Vec<String>,
    #[serde(default)]
    pub lexeme_tags: Vec<String>,
}

fn topic_keywords(topic: &str) -> Vec<String> {
    let key = normalize_key(topic);
    let mut keywords: Vec<&str> = vec![];
    if key.contains("econom")
        || key.contains("market")
        || key.contains("financ")
        || key.contains("bank")
    {
        keywords.extend([
            "marche",
            "marches",
            "bourse",
            "action",
            "actions",
            "investissement",
            "investisseur",
            "finance",
            "banque",
            "taux",
            "economie",
            "economique",
            "placement",
            "portefeuille",
            "credit",
            "inflation",
            "budget",
            "argent",
            "entreprise",
            "benefice",
            "benefices",
        ]);
    }
    if key.contains("sustain") || key.contains("environ") || key.contains("climat") {
        keywords.extend([
            "durable",
            "durabilite",
            "climat",
            "carbone",
            "decarbon",
            "transition",
            "energie",
            "energetique",
            "solaire",
            "eolien",
            "recycl",
            "environnement",
            "soutenab",
            "planete",
        ]);
    }
    if key.contains("urban")
        || key.contains("city")
        || key.contains("ville")
        || key.contains("transport")
    {
        keywords.extend([
            "ville",
            "villes",
            "urbain",
            "urbaine",
            "urbanisme",
            "municipal",
            "municipale",
            "quartier",
            "transport",
            "logement",
            "amenagement",
            "infrastructure",
            "rue",
            "metropolitain",
        ]);
    }
    if key.contains("infra")
        || key.contains("progress")
        || key.contains("technolog")
        || key.contains("innovation")
    {
        keywords.extend([
            "infrastructure",
            "numerique",
            "technologie",
            "technologique",
            "blockchain",
            "aluminium",
            "metal",
            "metaux",
            "transition",
            "energie",
            "innovation",
            "donnees",
            "reseau",
            "ia",
            "intelligence",
            "numérique",
        ]);
    }
    if key.contains("sport") || key.contains("hockey") {
        keywords.extend([
            "sport",
            "sports",
            "hockey",
            "match",
            "equipe",
            "athlete",
            "entrainement",
            "course",
            "champion",
            "ligue",
            "joueur",
            "joueurs",
            "victoire",
        ]);
    }
    if key.contains("cycl") || key.contains("velo") || key.contains("bike") {
        keywords.extend([
            "velo",
            "velos",
            "cyclisme",
            "cycliste",
            "cyclistes",
            "peloton",
            "pedaler",
            "cote",
            "montagne",
            "rouler",
            "sortie",
            "mont royal",
            "camilien",
            "physio",
        ]);
    }
    if key.contains("conversation") || key.contains("everyday") || key.contains("quotidien") {
        keywords.extend([
            "quotidien",
            "conversation",
            "jaser",
            "entrevue",
            "parler",
            "discuter",
            "matin",
            "semaine",
            "routine",
            "vie",
            "jour",
        ]);
    }
    for token in key.split_whitespace() {
        if token.len() >= 4 && !keywords.contains(&token) {
            keywords.push(token);
        }
    }
    keywords.into_iter().map(str::to_string).collect()
}

fn contains_phrase(haystack: &str, needle: &str) -> bool {
    let needle = normalize_key(needle);
    if needle.is_empty() {
        return false;
    }
    format!(" {haystack} ").contains(&format!(" {needle} "))
        || (needle.len() >= 5 && haystack.contains(&needle))
}

/// Returns the learner's profile topics that the text touches, using lightweight
/// deterministic topic keywords (no model calls or stored learner data).
pub fn topic_tags_for_text(text: &str, profile_topics: &[String]) -> Vec<String> {
    let normalized = normalize_key(text);
    let haystack = format!(" {normalized} ");
    let mut tags = Vec::new();
    for topic in profile_topics {
        if tags.contains(topic) {
            continue;
        }
        if topic_keywords(topic)
            .iter()
            .any(|keyword| contains_phrase(&haystack, keyword))
        {
            tags.push(topic.clone());
        }
    }
    tags
}

fn stem_slice(s: &str) -> &str {
    for suffix in ["eaux", "aux", "es", "s", "x"] {
        if s.len() > suffix.len() + 3 && s.ends_with(suffix) {
            return &s[..s.len() - suffix.len()];
        }
    }
    s
}

/// Graph lexemes or expressions appearing in a text, deterministic and duplicate-free.
pub fn lexeme_tags_for_text(text: &str, lexemes: &[String]) -> Vec<String> {
    let normalized = normalize_key(text);
    let word_source = normalized.replace('\'', " ");
    let mut exact_tokens: HashSet<&str> = HashSet::new();
    let mut stemmed_tokens: HashSet<&str> = HashSet::new();
    for token in word_source.split_whitespace() {
        if token.len() >= 3 && token.chars().count() >= 3 {
            exact_tokens.insert(token);
            let stemmed = stem_slice(token);
            if stemmed.chars().count() >= 4 {
                stemmed_tokens.insert(stemmed);
            }
        }
    }
    let mut tags = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    let padded = format!(" {normalized} ");
    for lexeme in lexemes {
        if !seen.insert(lexeme.as_str()) {
            continue;
        }
        let normalized_lexeme = normalize_key(lexeme);
        if normalized_lexeme.is_empty() {
            continue;
        }
        let matched = if normalized_lexeme.contains(' ') {
            padded.contains(&format!(" {normalized_lexeme} "))
        } else if normalized_lexeme.chars().count() < 3 {
            false
        } else if exact_tokens.contains(normalized_lexeme.as_str()) {
            true
        } else {
            let stemmed = stem_slice(&normalized_lexeme);
            stemmed.chars().count() >= 4 && stemmed_tokens.contains(stemmed)
        };
        if matched {
            tags.push(lexeme.clone());
        }
    }
    tags
}

struct IndexedLexeme {
    title: &'static str,
    normalized: String,
    padded_phrase: Option<String>,
    stem: Option<String>,
    first_skill: &'static str,
    skills: &'static [&'static str],
}

fn embedded_lexeme_index() -> &'static [IndexedLexeme] {
    static INDEX: OnceLock<Vec<IndexedLexeme>> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut by_title: HashMap<&'static str, &'static str> = HashMap::new();
        let raw: Vec<(&'static str, &'static [&'static str])> =
            embedded_lexeme_skill_links().collect();
        for &(title, skills) in &raw {
            by_title
                .entry(title)
                .or_insert_with(|| skills.first().copied().unwrap_or(""));
        }
        raw.into_iter()
            .map(|(title, skills)| {
                let normalized = normalize_key(title);
                let padded_phrase = normalized.contains(' ').then(|| format!(" {normalized} "));
                let stem = if padded_phrase.is_none() && normalized.chars().count() >= 3 {
                    let s = stem_slice(&normalized);
                    (s.chars().count() >= 4).then(|| s.to_string())
                } else {
                    None
                };
                IndexedLexeme {
                    title,
                    normalized,
                    padded_phrase,
                    stem,
                    first_skill: by_title.get(title).copied().unwrap_or(""),
                    skills,
                }
            })
            .collect()
    })
}

/// Annotates a reading or clip with profile topic tags and matching embedded graph
/// lexemes/skills/objectives. Used to rank content by interests and current objectives.
pub fn annotate_content_with_graph(
    title: &str,
    text: &str,
    profile_topics: &[String],
) -> ContentTags {
    let combined = format!("{title} {text}");
    let topic_tags = topic_tags_for_text(&combined, profile_topics);
    let normalized = normalize_key(&combined);
    let word_source = normalized.replace('\'', " ");
    let mut exact_tokens: HashSet<&str> = HashSet::new();
    let mut stemmed_tokens: HashSet<&str> = HashSet::new();
    for token in word_source.split_whitespace() {
        if token.len() >= 3 && token.chars().count() >= 3 {
            exact_tokens.insert(token);
            let stemmed = stem_slice(token);
            if stemmed.chars().count() >= 4 {
                stemmed_tokens.insert(stemmed);
            }
        }
    }
    let padded = format!(" {normalized} ");

    let index = embedded_lexeme_index();
    let mut matched_entries: Vec<&IndexedLexeme> = Vec::new();
    let mut seen_titles: HashSet<&'static str> = HashSet::new();
    let mut matched_norm: HashSet<&str> = HashSet::new();
    for entry in index {
        if entry.normalized.is_empty() {
            continue;
        }
        let is_match = if let Some(ref phrase) = entry.padded_phrase {
            padded.contains(phrase.as_str())
        } else if entry.normalized.chars().count() < 3 {
            false
        } else if exact_tokens.contains(entry.normalized.as_str()) {
            true
        } else {
            entry
                .stem
                .as_deref()
                .is_some_and(|s| stemmed_tokens.contains(s))
        };
        if is_match {
            matched_norm.insert(entry.normalized.as_str());
            if seen_titles.insert(entry.title) {
                matched_entries.push(entry);
            }
        }
    }

    matched_entries.sort_by_key(|entry| entry.first_skill);
    let lexeme_tags: Vec<String> = matched_entries
        .iter()
        .map(|entry| entry.title.to_string())
        .collect();

    let mut skill_ids: Vec<String> = Vec::new();
    let mut seen_skills: HashSet<&'static str> = HashSet::new();
    for entry in index {
        if matched_norm.contains(entry.normalized.as_str()) {
            for &skill in entry.skills {
                if seen_skills.insert(skill) {
                    skill_ids.push(skill.to_string());
                }
            }
        }
    }
    let objective_ids = skill_ids.iter().map(|id| format!("skill.{id}")).collect();
    ContentTags {
        topic_tags,
        skill_ids,
        objective_ids,
        lexeme_tags,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListeningCandidate {
    pub clip_id: String,
    pub band: String,
    pub feed_name: String,
    pub source_title: String,
    pub transcript: String,
    pub wpm: f64,
    #[serde(default)]
    pub due: bool,
    #[serde(default)]
    pub tags: ContentTags,
}

fn topic_matches(tags: &[String], profile_topics: &[String]) -> usize {
    let wanted: HashSet<String> = profile_topics.iter().map(|t| normalize_key(t)).collect();
    tags.iter()
        .filter(|tag| wanted.contains(&normalize_key(tag)))
        .count()
}

/// Ranks listening candidates by due status, profile topics, current skill lexemes and
/// feed diversity. Returns candidate indices in deterministic preference order.
pub fn rank_listening_candidates(
    candidates: &[ListeningCandidate],
    profile_topics: &[String],
    skill_lexemes: &[String],
    recent_feeds: &[String],
    current_skill_id: &str,
) -> Vec<usize> {
    let recent_norm: Vec<String> = recent_feeds.iter().map(|f| normalize_key(f)).collect();
    let skill_norm: Vec<String> = skill_lexemes.iter().map(|l| normalize_key(l)).collect();
    let mut scored: Vec<(usize, f64, bool, f64, String)> = candidates
        .iter()
        .enumerate()
        .map(|(index, candidate)| {
            let due_bonus = if candidate.due { 1_000.0 } else { 0.0 };
            let topic_score =
                topic_matches(&candidate.tags.topic_tags, profile_topics) as f64 * 12.0;
            let text_topic_score = topic_tags_for_text(
                &format!(
                    "{} {} {}",
                    candidate.feed_name, candidate.source_title, candidate.transcript
                ),
                profile_topics,
            )
            .len() as f64
                * 3.0;
            let lexeme_tags: Vec<String> = candidate
                .tags
                .lexeme_tags
                .iter()
                .map(|l| normalize_key(l))
                .collect();
            let lexeme_score = skill_norm
                .iter()
                .filter(|lexeme| lexeme_tags.iter().any(|tag| tag == *lexeme))
                .count() as f64
                * 4.0;
            let skill_bonus = if !current_skill_id.is_empty()
                && candidate
                    .tags
                    .skill_ids
                    .iter()
                    .any(|skill| skill == current_skill_id)
            {
                6.0
            } else {
                0.0
            };
            let feed_key = normalize_key(&candidate.feed_name);
            let repeat_count = recent_norm
                .iter()
                .filter(|feed| **feed == feed_key)
                .count()
                .min(2) as f64;
            let feed_penalty = repeat_count * 8.0;
            let score = due_bonus + topic_score + text_topic_score + lexeme_score + skill_bonus
                - feed_penalty;
            (
                index,
                score,
                candidate.due,
                candidate.wpm,
                candidate.clip_id.clone(),
            )
        })
        .collect();
    scored.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| a.3.total_cmp(&b.3))
            .then_with(|| a.4.cmp(&b.4))
    });
    scored.into_iter().map(|(index, ..)| index).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecallKind {
    ContentRecall,
    ComprehensionRecall,
    SavedPhrase,
    ChatFocus,
    PracticeReview,
}

impl RecallKind {
    pub const fn priority(self) -> u8 {
        match self {
            Self::ContentRecall => 0,
            Self::ComprehensionRecall => 1,
            Self::SavedPhrase => 2,
            Self::ChatFocus => 3,
            Self::PracticeReview => 4,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecallQueueItem {
    pub id: String,
    pub kind: RecallKind,
    pub due_at: String,
    pub title: String,
    pub skill_id: Option<String>,
    pub source_id: Option<String>,
}

/// Learner-facing action kinds shared by the Home payload and browser executor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NextActionKind {
    Resume,
    Warmup,
    Listening,
    Reading,
    Speaking,
    Source,
    Practice,
}

/// Closed reason codes for a recommended listening action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListeningReason {
    Due,
    Segmentation,
    Path,
}

/// Small execution metadata for one recommended action; never embed content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NextAction {
    pub kind: NextActionKind,
    pub action_id: String,
    pub target_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skill_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_skill_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<PracticeMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub familiar: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<ListeningReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_items: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget_ms: Option<u64>,
}

/// The listening candidate metadata needed by the shared selector.
#[derive(Debug, Clone, Copy)]
pub struct ListeningActionRef<'a> {
    pub skill_id: &'a str,
    pub clip_id: &'a str,
    pub reason: ListeningReason,
}

/// Server-owned state used to rank the existing primary action policy.
#[derive(Debug, Clone, Copy, Default)]
pub struct NextActionInput<'a> {
    pub active_set: Option<&'a ActivePracticeSet>,
    pub current_skill_id: &'a str,
    pub all_skills_done: bool,
    pub ordered_recall: &'a [RecallQueueItem],
    pub listening: Option<ListeningActionRef<'a>>,
    /// Unread passage and reviewed source awaiting oral transfer, respectively.
    pub reading_id: Option<&'a str>,
    pub speaking_ref: Option<&'a str>,
    pub source_item_id: Option<&'a str>,
    pub last_set: Option<(u32, u32)>,
}

const RECALL_OPENER_BUDGET_MS: u64 = 180_000;
const ALL_DONE_PRACTICE_SKILL_ID: &str = "ep4_s3_timetable_appointment_task";

fn next_action(
    kind: NextActionKind,
    action_id: String,
    target_id: String,
    skill_id: Option<String>,
) -> NextAction {
    NextAction {
        kind,
        action_id,
        target_id,
        skill_id,
        target_skill_id: None,
        mode: None,
        familiar: None,
        reason: None,
        max_items: None,
        budget_ms: None,
    }
}

/// Rank ID-only primary actions while leaving device-local eligibility to the browser.
pub fn rank_next_actions(input: &NextActionInput<'_>) -> Vec<NextAction> {
    if let Some(set) = input.active_set {
        let mut action = next_action(
            NextActionKind::Resume,
            format!("resume:{}", set.set_id),
            set.set_id.clone(),
            Some(set.skill_id.clone()),
        );
        action.target_skill_id = Some(set.skill_id.clone());
        action.mode = Some(set.mode);
        return vec![action];
    }

    let mut actions = Vec::with_capacity(6);
    if let Some(item) = input
        .ordered_recall
        .iter()
        .find(|item| item.kind != RecallKind::ChatFocus)
    {
        let practice_skill = item
            .skill_id
            .clone()
            .unwrap_or_else(|| input.current_skill_id.to_string());
        let (target_id, mode, target_skill_id) = if item.kind == RecallKind::PracticeReview {
            (
                format!("practice-group:{practice_skill}"),
                Some(PracticeMode::DelayedReview),
                Some(practice_skill),
            )
        } else {
            (item.id.clone(), None, item.skill_id.clone())
        };
        let mut action = next_action(
            NextActionKind::Warmup,
            format!("warmup:{target_id}"),
            target_id,
            Some(input.current_skill_id.to_string()),
        );
        action.target_skill_id = target_skill_id;
        action.mode = mode;
        action.max_items = Some(DELAYED_REVIEW_SET_SIZE);
        action.budget_ms = Some(RECALL_OPENER_BUDGET_MS);
        actions.push(action);
    }

    let focused = input.last_set.is_some_and(|(correct, total)| {
        total > 1 && f64::from(correct) < f64::from(total) * ADVANCEMENT_MIN_INDEPENDENT_RATIO
    });
    if !input.all_skills_done {
        let listening = input
            .listening
            .filter(|l| l.skill_id == input.current_skill_id);
        let listen = |l: ListeningActionRef<'_>| {
            let mut action = next_action(
                NextActionKind::Listening,
                format!("listening:{}", l.clip_id),
                l.clip_id.to_owned(),
                Some(l.skill_id.to_owned()),
            );
            action.reason = Some(l.reason);
            action
        };
        if let Some(l) = listening.filter(|l| l.reason != ListeningReason::Path) {
            actions.push(listen(l));
        }
        // Protect correction of a weak set from being displaced by new material.
        if !focused {
            for (kind, prefix, target) in [
                (NextActionKind::Speaking, "speaking", input.speaking_ref),
                (NextActionKind::Reading, "reading", input.reading_id),
                (NextActionKind::Source, "source", input.source_item_id),
            ] {
                if let Some(id) = target {
                    actions.push(next_action(
                        kind,
                        format!("{prefix}:{id}"),
                        id.to_owned(),
                        Some(input.current_skill_id.to_owned()),
                    ));
                }
            }
            if let Some(l) = listening.filter(|l| l.reason == ListeningReason::Path) {
                actions.push(listen(l));
            }
        }
    }

    let (target_skill_id, mode) = if input.all_skills_done {
        (ALL_DONE_PRACTICE_SKILL_ID, PracticeMode::MoreReps)
    } else if focused {
        (input.current_skill_id, PracticeMode::Targeted)
    } else {
        (input.current_skill_id, PracticeMode::Standard)
    };
    let mut practice = next_action(
        NextActionKind::Practice,
        format!("practice:{target_skill_id}"),
        target_skill_id.to_string(),
        Some(input.current_skill_id.to_string()),
    );
    practice.target_skill_id = Some(target_skill_id.to_string());
    practice.mode = Some(mode);
    if input.all_skills_done {
        practice.familiar = Some(true);
    }
    actions.push(practice);
    actions
}

/// Only adapt to delayed evidence after five unaided observations. Sparse or
/// mixed evidence changes nothing; poor evidence earns at most six hours.
pub fn evidence_boost(samples: u32, recalled: u32) -> i64 {
    if samples < 5 {
        return 0;
    }
    let rate = f64::from(recalled.min(samples)) / f64::from(samples);
    if rate >= 0.5 {
        0
    } else {
        ((0.5 - rate) * 43_200.0).round() as i64
    }
}

/// Rank only already-due work. Bonuses are hours of head start, never changes
/// to the schedule. Even a repeatedly missed card cannot jump a day of backlog.
fn review_key(
    now: DateTime<Utc>,
    due: DateTime<Utc>,
    current: bool,
    memory: Option<&PracticeMemoryRecord>,
    evidence_bonus: i64,
) -> i64 {
    let mut bonus = evidence_bonus + if current { 4 * 3600 } else { 0 };
    if let Some(m) = memory {
        bonus += i64::from(m.lapses.min(3)) * 3 * 3600;
        if m.stability.is_finite() && m.stability > 0.0 {
            let overdue = (now - due).num_seconds().max(0) as f64;
            bonus += ((overdue / (m.stability * 86400.0)).min(1.0) * 28800.0) as i64;
        }
    }
    due.timestamp() - bonus.clamp(0, 86_399)
}

pub fn rank_due_cards(
    cards: &mut [&PracticeMemoryRecord],
    now: DateTime<Utc>,
    skill: &str,
    evidence: &HashMap<String, i64>,
) {
    cards.sort_by_key(|m| {
        (
            review_key(
                now,
                m.next_review_at.unwrap_or(now),
                m.skill_id == skill,
                Some(m),
                evidence.get(&m.exercise_id).copied().unwrap_or(0),
            ),
            m.next_review_at,
            m.exercise_id.as_str(),
        )
    });
}

pub fn order_recall_queue(
    items: Vec<RecallQueueItem>,
    memory: &[PracticeMemoryRecord],
    now: DateTime<Utc>,
    current: &str,
    evidence: &HashMap<String, i64>,
) -> Vec<RecallQueueItem> {
    let by_exercise: HashMap<_, _> = memory.iter().map(|m| (m.exercise_id.as_str(), m)).collect();
    let mut seen: HashSet<String> = HashSet::new();
    let mut unique: Vec<RecallQueueItem> = Vec::new();
    let mut sorted = items;
    sorted.sort_by_cached_key(|item| {
        let due = item.due_at.parse::<DateTime<Utc>>().unwrap_or(now);
        let card = match item.kind {
            RecallKind::ChatFocus => None,
            RecallKind::SavedPhrase => by_exercise.get(item.id.as_str()).copied(),
            _ => item
                .id
                .split_once(':')
                .and_then(|(_, id)| by_exercise.get(id).copied()),
        };
        let boost = if item.kind == RecallKind::PracticeReview {
            item.source_id
                .as_deref()
                .or_else(|| item.id.split_once(':').map(|(_, id)| id))
                .and_then(|id| evidence.get(id))
                .copied()
                .unwrap_or(0)
        } else {
            0
        };
        (
            review_key(
                now,
                due,
                item.skill_id.as_deref() == Some(current),
                card,
                boost,
            ),
            due,
            item.kind.priority(),
            item.id.clone(),
        )
    });
    for item in sorted {
        if seen.insert(item.id.clone()) {
            unique.push(item);
        }
    }
    unique
}

/// Returns lexeme labels for a skill ordered by gap priority for recall target selection.
pub fn focus_lexeme_titles(lexeme_rows: &[(String, f64, f64)], limit: usize) -> Vec<String> {
    let mut rows: Vec<(String, f64, f64)> = lexeme_rows.to_vec();
    rows.sort_by(|a, b| {
        b.2.total_cmp(&a.2)
            .then_with(|| a.1.total_cmp(&b.1))
            .then_with(|| a.0.cmp(&b.0))
    });
    let mut out = Vec::new();
    for (title, _mastery, _priority) in rows {
        if !title.trim().is_empty() && !out.contains(&title) {
            out.push(title);
        }
        if out.len() >= limit {
            break;
        }
    }
    out
}

/// Unused helper retained for deterministic map lookups in tests and future ingestion.
pub fn lexeme_map_by_skill() -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for (title, skills) in embedded_lexeme_skill_links() {
        for skill in skills {
            let entry = map.entry((*skill).to_string()).or_default();
            if !entry.iter().any(|existing| existing == title) {
                entry.push(title.to_string());
            }
        }
    }
    map
}
