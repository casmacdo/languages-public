use crate::curriculum_graph_data as data;
use crate::models::{CefrBand, Provenance};
use crate::practice::engine::SkillStatus;
use crate::practice::ContentOrigin;
use crate::provenance::validate_human_provenance;
use crate::taxonomy::{Authorship, DistributionScope, QcLevel, SkillModality};
use serde::ser::{SerializeSeq, SerializeStruct, Serializer};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Mastery at or above this smoothed probability marks an objective mastered.
pub const DEFAULT_MASTERY_THRESHOLD: f64 = 0.80;
/// A prerequisite is considered sufficiently secure at this probability.
pub const DEFAULT_PREREQUISITE_THRESHOLD: f64 = 0.70;
/// Neutral frequency factor used when an objective has no lexical measurement.
pub const UNMEASURED_FREQUENCY_FACTOR: f64 = 0.35;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphSource {
    pub id: String,
    pub title: String,
    pub url: String,
    pub license: String,
    pub attribution: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectiveKind {
    Competency,
    Situation,
    Lexeme,
    Expression,
    Grammar,
    Discourse,
    Pronunciation,
    Orthography,
    CommunicativeFunction,
    Theme,
    Sociocultural,
}

impl ObjectiveKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Competency => "competency",
            Self::Situation => "situation",
            Self::Lexeme => "lexeme",
            Self::Expression => "expression",
            Self::Grammar => "grammar",
            Self::Discourse => "discourse",
            Self::Pronunciation => "pronunciation",
            Self::Orthography => "orthography",
            Self::CommunicativeFunction => "communicative_function",
            Self::Theme => "theme",
            Self::Sociocultural => "sociocultural",
        }
    }

    pub const fn communicative_utility(self) -> f64 {
        match self {
            Self::Competency => 0.90,
            Self::CommunicativeFunction => 0.85,
            Self::Situation => 0.82,
            Self::Expression => 0.80,
            Self::Discourse => 0.72,
            Self::Grammar => 0.70,
            Self::Theme => 0.65,
            Self::Orthography => 0.62,
            Self::Pronunciation => 0.60,
            Self::Lexeme => 0.55,
            Self::Sociocultural => 0.50,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CurriculumObjective {
    pub id: String,
    pub kind: ObjectiveKind,
    pub title: String,
    pub description_en: String,
    pub cefr_band: CefrBand,
    pub qc_level: QcLevel,
    #[serde(default)]
    pub modalities: Vec<SkillModality>,
    #[serde(default)]
    pub prerequisites: Vec<String>,
    #[serde(default)]
    pub related: Vec<String>,
    #[serde(default)]
    pub frequency_per_million: Option<f64>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub skill_ids: Vec<String>,
    pub content_origin: ContentOrigin,
    pub provenance: Provenance,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CurriculumGraph {
    pub schema_version: u32,
    pub notes: String,
    #[serde(default)]
    pub sources: Vec<GraphSource>,
    #[serde(default)]
    pub objectives: Vec<CurriculumObjective>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PriorityWeights {
    pub frequency: f64,
    pub level_proximity: f64,
    pub communicative_utility: f64,
    pub knowledge_gap: f64,
    pub prerequisite_centrality: f64,
    pub personal_relevance: f64,
}

impl Default for PriorityWeights {
    fn default() -> Self {
        Self {
            frequency: 0.25,
            level_proximity: 0.20,
            communicative_utility: 0.20,
            knowledge_gap: 0.15,
            prerequisite_centrality: 0.10,
            personal_relevance: 0.10,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PriorityFactors {
    pub frequency: f64,
    pub level_proximity: f64,
    pub communicative_utility: f64,
    pub knowledge_gap: f64,
    pub prerequisite_centrality: f64,
    pub personal_relevance: f64,
    pub total: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectiveStatus {
    Locked,
    Available,
    InProgress,
    Mastered,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LearnerObjectiveState {
    pub mastery_probability: f64,
    pub status: ObjectiveStatus,
    pub evidence_count: usize,
    pub blocked_by: Vec<String>,
    pub priority_score: f64,
    pub priority_factors: PriorityFactors,
    #[serde(default)]
    pub learner_evidence: ObjectiveEvidence,
}

/// Observed set results are skill-level, not evidence of individual words or modalities.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjectiveEvidence {
    pub direct_skill: Option<IndependentSkillResult>,
    pub linked_skills_with_results: usize,
    pub recognition: UnknownEvidence,
    pub production: UnknownEvidence,
    pub listening: UnknownEvidence,
    pub spelling: UnknownEvidence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnknownEvidence {
    Unknown,
}

impl Default for ObjectiveEvidence {
    fn default() -> Self {
        Self {
            direct_skill: None,
            linked_skills_with_results: 0,
            recognition: UnknownEvidence::Unknown,
            production: UnknownEvidence::Unknown,
            listening: UnknownEvidence::Unknown,
            spelling: UnknownEvidence::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndependentSkillResult {
    pub sets_completed: u32,
    pub last_independent_score: u32,
    pub last_set_total: u32,
}

fn objective_evidence<'a>(
    id: &str,
    kind: ObjectiveKind,
    skill_ids: impl Iterator<Item = &'a str>,
    signals: &HashMap<&str, &LearnerSkillSignal>,
) -> ObjectiveEvidence {
    let mut direct_skill = None;
    let mut linked_skills_with_results = 0;
    for skill_id in skill_ids {
        let Some(signal) = signals.get(skill_id).filter(|s| {
            s.status != SkillStatus::Skipped && s.sets_completed > 0 && s.last_set_total > 0
        }) else {
            continue;
        };
        if kind == ObjectiveKind::Competency && id.strip_prefix("skill.") == Some(skill_id) {
            direct_skill = Some(IndependentSkillResult {
                sets_completed: signal.sets_completed,
                last_independent_score: signal.last_independent_score,
                last_set_total: signal.last_set_total,
            });
        } else if matches!(kind, ObjectiveKind::Lexeme | ObjectiveKind::Expression) {
            linked_skills_with_results += 1;
        }
    }
    ObjectiveEvidence {
        direct_skill,
        linked_skills_with_results,
        ..ObjectiveEvidence::default()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvaluatedObjective {
    #[serde(flatten)]
    pub objective: CurriculumObjective,
    #[serde(flatten)]
    pub state: LearnerObjectiveState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphEvaluation {
    pub active_qc_level: QcLevel,
    pub mastery_threshold: f64,
    pub prerequisite_threshold: f64,
    pub weights: PriorityWeights,
    pub objectives: Vec<EvaluatedObjective>,
    pub recommended_objective_id: Option<String>,
    pub recommended_skill_id: Option<String>,
    pub mastered_count: usize,
    pub in_progress_count: usize,
    pub available_count: usize,
    pub locked_count: usize,
    pub total_count: usize,
}

/// Learner evidence supplied by the practice layer. It mirrors the persisted
/// `practice_skill_state` row (plus optional FSRS memory retrievability/lapses)
/// without coupling core to D1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LearnerSkillSignal {
    pub skill_id: String,
    pub status: SkillStatus,
    pub sets_completed: u32,
    pub last_independent_score: u32,
    pub last_set_total: u32,
    pub best_independent_score: u32,
    pub advanced: bool,
    pub verified_mastery: bool,
    #[serde(default)]
    pub memory_retrievability: Option<f64>,
    #[serde(default)]
    pub memory_lapses: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StaticGraphSource {
    pub id: &'static str,
    pub title: &'static str,
    pub url: &'static str,
    pub license: &'static str,
    pub attribution: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct StaticProvenanceRecord {
    pub id: &'static str,
    pub source_url: Option<&'static str>,
    pub license: &'static str,
    pub attribution: &'static str,
    pub checksum_sha256: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StaticObjective {
    pub id: &'static str,
    pub kind: ObjectiveKind,
    pub title: &'static str,
    pub description_en: &'static str,
    pub cefr_band: CefrBand,
    pub qc_level: QcLevel,
    pub modalities: &'static [SkillModality],
    pub prerequisites: &'static [&'static str],
    pub related: &'static [&'static str],
    pub frequency_per_million: Option<f64>,
    pub tags: &'static [&'static str],
    pub skill_ids: &'static [&'static str],
    pub content_origin: ContentOrigin,
    pub provenance_id: &'static str,
    pub source_ref: &'static str,
}

fn provenance_record(id: &str) -> &'static StaticProvenanceRecord {
    data::PROVENANCE
        .iter()
        .find(|record| record.id == id)
        .expect("embedded objective provenance must exist")
}

impl StaticObjective {
    pub fn provenance(&self) -> Provenance {
        let record = provenance_record(self.provenance_id);
        Provenance {
            authorship: Authorship::ExternalHuman,
            source_ref: self.source_ref.to_string(),
            source_url: record.source_url.map(str::to_string),
            license: record.license.to_string(),
            attribution: record.attribution.to_string(),
            checksum_sha256: record.checksum_sha256.map(str::to_string),
            distribution_scope: DistributionScope::RepoOpen,
        }
    }

    pub fn to_objective(&self) -> CurriculumObjective {
        CurriculumObjective {
            id: self.id.to_string(),
            kind: self.kind,
            title: self.title.to_string(),
            description_en: self.description_en.to_string(),
            cefr_band: self.cefr_band,
            qc_level: self.qc_level,
            modalities: self.modalities.to_vec(),
            prerequisites: self
                .prerequisites
                .iter()
                .map(|value| (*value).to_string())
                .collect(),
            related: self
                .related
                .iter()
                .map(|value| (*value).to_string())
                .collect(),
            frequency_per_million: self.frequency_per_million,
            tags: self.tags.iter().map(|value| (*value).to_string()).collect(),
            skill_ids: self
                .skill_ids
                .iter()
                .map(|value| (*value).to_string())
                .collect(),
            content_origin: self.content_origin,
            provenance: self.provenance(),
        }
    }
}

/// Lexemes and expressions from the embedded graph with the practice skills they support.
pub fn embedded_lexeme_skill_links() -> impl Iterator<Item = (&'static str, &'static [&'static str])>
{
    data::OBJECTIVES
        .iter()
        .filter(|objective| {
            matches!(
                objective.kind,
                ObjectiveKind::Lexeme | ObjectiveKind::Expression
            )
        })
        .map(|objective| (objective.title, objective.skill_ids))
}

/// Deterministic lexeme labels linked to a practice skill, highest frequency first.
pub fn embedded_lexemes_for_skill(skill_id: &str) -> Vec<&'static str> {
    let mut rows: Vec<(f64, &'static str)> = data::OBJECTIVES
        .iter()
        .filter(|objective| {
            matches!(
                objective.kind,
                ObjectiveKind::Lexeme | ObjectiveKind::Expression
            ) && objective.skill_ids.contains(&skill_id)
        })
        .map(|objective| {
            (
                objective.frequency_per_million.unwrap_or(0.0),
                objective.title,
            )
        })
        .collect();
    rows.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    rows.into_iter().map(|(_, title)| title).collect()
}

pub fn load_curriculum_graph() -> CurriculumGraph {
    CurriculumGraph {
        schema_version: 1,
        notes: data::NOTES.to_string(),
        sources: data::SOURCES
            .iter()
            .map(|source| GraphSource {
                id: source.id.to_string(),
                title: source.title.to_string(),
                url: source.url.to_string(),
                license: source.license.to_string(),
                attribution: source.attribution.to_string(),
            })
            .collect(),
        objectives: data::OBJECTIVES
            .iter()
            .map(StaticObjective::to_objective)
            .collect(),
    }
}

/// Structural and provenance checks for the embedded graph. Returns a short
/// path-like reason on the first failure.
pub fn validate_curriculum_graph(graph: &CurriculumGraph) -> Result<(), String> {
    if graph.schema_version != 1 {
        return Err(format!(
            "unsupported schema_version {}",
            graph.schema_version
        ));
    }
    let mut ids: HashSet<&str> = HashSet::new();
    for obj in &graph.objectives {
        if obj.id.trim().is_empty() {
            return Err("objective id must not be empty".into());
        }
        if !ids.insert(obj.id.as_str()) {
            return Err(format!("duplicate objective id {}", obj.id));
        }
    }
    for obj in &graph.objectives {
        if obj.title.trim().is_empty() {
            return Err(format!("objective {} has empty title", obj.id));
        }
        if obj.skill_ids.iter().any(|s| s.trim().is_empty()) {
            return Err(format!("objective {} has an empty skill_id", obj.id));
        }
        if obj.kind == ObjectiveKind::Competency && obj.skill_ids.is_empty() {
            return Err(format!(
                "competency {} must link at least one skill",
                obj.id
            ));
        }
        if obj.kind == ObjectiveKind::Lexeme
            && !obj
                .frequency_per_million
                .is_some_and(|f| f.is_finite() && f > 0.0)
        {
            return Err(format!(
                "lexeme {} needs positive frequency_per_million",
                obj.id
            ));
        }
        for prereq in &obj.prerequisites {
            if prereq == &obj.id {
                return Err(format!(
                    "objective {} lists itself as a prerequisite",
                    obj.id
                ));
            }
            if !ids.contains(prereq.as_str()) {
                return Err(format!(
                    "objective {} references unknown prerequisite {}",
                    obj.id, prereq
                ));
            }
        }
        for rel in &obj.related {
            if rel != &obj.id && !ids.contains(rel.as_str()) {
                return Err(format!(
                    "objective {} references unknown related objective {}",
                    obj.id, rel
                ));
            }
        }
        validate_human_provenance(&obj.title, &obj.provenance)
            .map_err(|err| format!("objective {} provenance invalid: {err}", obj.id))?;
    }

    // Kahn's algorithm for prerequisite cycles.
    let mut indegree: HashMap<&str, usize> = graph
        .objectives
        .iter()
        .map(|o| (o.id.as_str(), 0))
        .collect();
    let mut dependents: HashMap<&str, Vec<&str>> = HashMap::new();
    for obj in &graph.objectives {
        for prereq in &obj.prerequisites {
            *indegree.entry(obj.id.as_str()).or_default() += 1;
            dependents
                .entry(prereq.as_str())
                .or_default()
                .push(obj.id.as_str());
        }
    }
    let mut queue: Vec<&str> = indegree
        .iter()
        .filter_map(|(&id, &deg)| (deg == 0).then_some(id))
        .collect();
    let mut visited = 0usize;
    while let Some(id) = queue.pop() {
        visited += 1;
        if let Some(next) = dependents.get(id) {
            for &dep in next {
                if let Some(deg) = indegree.get_mut(dep) {
                    *deg -= 1;
                    if *deg == 0 {
                        queue.push(dep);
                    }
                }
            }
        }
    }
    if visited != graph.objectives.len() {
        return Err("prerequisite graph contains a cycle".into());
    }
    Ok(())
}

/// Deterministic smoothed mastery estimate from a skill's persisted progress
/// and live FSRS memory retrievability/lapses. Verified mastery starts at 0.95
/// and decays smoothly when active FSRS cards drop below 85% retrievability or
/// accumulate lapses, pulling fading skills back into priority.
pub fn estimate_skill_mastery(signal: &LearnerSkillSignal) -> f64 {
    if signal.status == SkillStatus::Skipped {
        return 0.0;
    }
    let base = if signal.verified_mastery || signal.status == SkillStatus::Mastered {
        0.95
    } else if signal.advanced {
        0.72
    } else if signal.last_set_total > 0 {
        let last_ratio =
            (signal.last_independent_score as f64 / signal.last_set_total as f64).clamp(0.0, 1.0);
        let best_ratio =
            (signal.best_independent_score as f64 / signal.last_set_total as f64).clamp(0.0, 1.0);
        (0.15 + 0.65 * (0.65 * last_ratio + 0.35 * best_ratio)).clamp(0.0, 0.80)
    } else {
        match signal.status {
            SkillStatus::InProgress => 0.20,
            _ => 0.0,
        }
    };
    if base <= 0.20 {
        return base;
    }
    let mut decayed = base;
    if let Some(r) = signal
        .memory_retrievability
        .filter(|v| v.is_finite() && *v < 0.85)
    {
        let ratio = (r.clamp(0.0, 0.85)) / 0.85;
        decayed *= 0.45 + 0.55 * ratio;
    }
    if signal.memory_lapses > 0 {
        decayed -= 0.03 * f64::from(signal.memory_lapses.min(5));
    }
    decayed.clamp(0.15, base)
}

pub fn frequency_factor(frequency_per_million: Option<f64>) -> f64 {
    match frequency_per_million {
        Some(freq) if freq.is_finite() && freq > 0.0 => {
            (freq.ln_1p() / 1000.0_f64.ln_1p()).clamp(0.0, 1.0)
        }
        _ => UNMEASURED_FREQUENCY_FACTOR,
    }
}

pub fn level_proximity_factor(objective: &CurriculumObjective, active: QcLevel) -> f64 {
    if objective.tags.iter().any(|t| t == "level:uncertain") {
        return 0.0;
    }
    let distance = (objective.qc_level.as_u8() as f64 - active.as_u8() as f64).abs();
    (1.0 - distance / 6.0).max(0.0)
}

fn personal_relevance_factor(objective: &CurriculumObjective, interests: &[String]) -> f64 {
    if interests.is_empty() {
        return 0.0;
    }
    let wanted: HashSet<String> = interests
        .iter()
        .map(|tag| tag.trim().to_lowercase())
        .filter(|tag| !tag.is_empty())
        .collect();
    if wanted.is_empty() {
        return 0.0;
    }
    let title_l = objective.title.to_lowercase();
    let tag_set: HashSet<String> = objective.tags.iter().map(|t| t.to_lowercase()).collect();
    let matches = wanted
        .iter()
        .filter(|term| {
            tag_set.contains(*term)
                || (term.chars().count() >= 3 && title_l.contains(term.as_str()))
        })
        .count();
    (matches as f64 / wanted.len() as f64).clamp(0.0, 1.0)
}

#[allow(clippy::too_many_arguments)]
pub fn score_priority(
    objective: &CurriculumObjective,
    mastery_probability: f64,
    prerequisite_centrality: f64,
    active_qc_level: QcLevel,
    interests: &[String],
    weights: &PriorityWeights,
) -> PriorityFactors {
    let frequency = frequency_factor(objective.frequency_per_million);
    let level_proximity = level_proximity_factor(objective, active_qc_level);
    let communicative_utility = objective.kind.communicative_utility();
    let knowledge_gap = (1.0 - mastery_probability).clamp(0.0, 1.0);
    let centrality = prerequisite_centrality.clamp(0.0, 1.0);
    let relevance = personal_relevance_factor(objective, interests);
    let total = frequency * weights.frequency
        + level_proximity * weights.level_proximity
        + communicative_utility * weights.communicative_utility
        + knowledge_gap * weights.knowledge_gap
        + centrality * weights.prerequisite_centrality
        + relevance * weights.personal_relevance;
    PriorityFactors {
        frequency,
        level_proximity,
        communicative_utility,
        knowledge_gap,
        prerequisite_centrality: centrality,
        personal_relevance: relevance,
        total,
    }
}

/// Evaluates mastery, prerequisite locks, and priority for every objective.
/// Inputs are deterministic; callers supply current learner signals and band.
pub fn evaluate_curriculum_graph(
    graph: &CurriculumGraph,
    signals: &[LearnerSkillSignal],
    active_qc_level: QcLevel,
    interests: &[String],
) -> GraphEvaluation {
    evaluate_curriculum_graph_with_weights(
        graph,
        signals,
        active_qc_level,
        interests,
        &PriorityWeights::default(),
    )
}

pub fn evaluate_curriculum_graph_with_weights(
    graph: &CurriculumGraph,
    signals: &[LearnerSkillSignal],
    active_qc_level: QcLevel,
    interests: &[String],
    weights: &PriorityWeights,
) -> GraphEvaluation {
    let signal_map: HashMap<&str, &LearnerSkillSignal> =
        signals.iter().map(|s| (s.skill_id.as_str(), s)).collect();
    let skill_mastery: HashMap<&str, f64> = signal_map
        .iter()
        .map(|(&id, signal)| (id, estimate_skill_mastery(signal)))
        .collect();
    let skipped_skills: HashSet<&str> = signals
        .iter()
        .filter(|signal| signal.status == SkillStatus::Skipped)
        .map(|signal| signal.skill_id.as_str())
        .collect();
    let waived_objectives: HashSet<&str> = graph
        .objectives
        .iter()
        .filter(|obj| {
            !obj.skill_ids.is_empty()
                && obj
                    .skill_ids
                    .iter()
                    .all(|skill_id| skipped_skills.contains(skill_id.as_str()))
        })
        .map(|obj| obj.id.as_str())
        .collect();

    let mut direct_mastery: HashMap<&str, (f64, usize)> = HashMap::new();
    for obj in &graph.objectives {
        if matches!(obj.kind, ObjectiveKind::Lexeme | ObjectiveKind::Expression) {
            continue;
        }
        let values: Vec<f64> = obj
            .skill_ids
            .iter()
            .filter(|skill_id| !skipped_skills.contains(skill_id.as_str()))
            .filter_map(|skill_id| skill_mastery.get(skill_id.as_str()).copied())
            .collect();
        let (mastery, evidence_count) = if values.is_empty() {
            (0.0, 0)
        } else {
            (
                values.iter().sum::<f64>() / values.len() as f64,
                values.len(),
            )
        };
        direct_mastery.insert(obj.id.as_str(), (mastery, evidence_count));
    }

    let mut dependent_counts: HashMap<&str, usize> = HashMap::new();
    for obj in &graph.objectives {
        for prereq in &obj.prerequisites {
            *dependent_counts.entry(prereq.as_str()).or_default() += 1;
        }
    }
    let max_dependents = dependent_counts.values().copied().max().unwrap_or(0);

    let mut evaluated: Vec<EvaluatedObjective> = graph
        .objectives
        .iter()
        .map(|obj| {
            let (mastery, evidence_count) = direct_mastery
                .get(obj.id.as_str())
                .copied()
                .unwrap_or((0.0, 0));
            let blocked_by: Vec<String> = obj
                .prerequisites
                .iter()
                .filter(|prereq| {
                    let (pre_mastery, _) = direct_mastery
                        .get(prereq.as_str())
                        .copied()
                        .unwrap_or((0.0, 0));
                    pre_mastery < DEFAULT_PREREQUISITE_THRESHOLD
                        && !waived_objectives.contains(prereq.as_str())
                })
                .cloned()
                .collect();
            let status = if mastery >= DEFAULT_MASTERY_THRESHOLD && evidence_count > 0 {
                ObjectiveStatus::Mastered
            } else if !blocked_by.is_empty() {
                ObjectiveStatus::Locked
            } else if mastery > 0.0 || evidence_count > 0 {
                ObjectiveStatus::InProgress
            } else {
                ObjectiveStatus::Available
            };
            let centrality = if max_dependents == 0 {
                0.0
            } else {
                dependent_counts.get(obj.id.as_str()).copied().unwrap_or(0) as f64
                    / max_dependents as f64
            };
            let factors = score_priority(
                obj,
                mastery,
                centrality,
                active_qc_level,
                interests,
                weights,
            );
            EvaluatedObjective {
                objective: obj.clone(),
                state: LearnerObjectiveState {
                    mastery_probability: mastery,
                    status,
                    evidence_count,
                    blocked_by,
                    priority_score: factors.total,
                    priority_factors: factors,
                    learner_evidence: objective_evidence(
                        &obj.id,
                        obj.kind,
                        obj.skill_ids.iter().map(String::as_str),
                        &signal_map,
                    ),
                },
            }
        })
        .collect();

    evaluated.sort_by(|a, b| {
        b.state
            .priority_score
            .partial_cmp(&a.state.priority_score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.objective.id.cmp(&b.objective.id))
    });

    let recommended = evaluated
        .iter()
        .filter(|e| {
            matches!(
                e.state.status,
                ObjectiveStatus::Available | ObjectiveStatus::InProgress
            )
        })
        .max_by(|a, b| {
            a.state
                .priority_score
                .partial_cmp(&b.state.priority_score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.objective.id.cmp(&a.objective.id))
        });
    let recommended_objective_id = recommended.map(|e| e.objective.id.clone());
    let recommended_skill = evaluated
        .iter()
        .filter(|e| {
            e.objective.kind == ObjectiveKind::Competency
                && !e.objective.skill_ids.is_empty()
                && matches!(
                    e.state.status,
                    ObjectiveStatus::Available | ObjectiveStatus::InProgress
                )
        })
        .max_by(|a, b| {
            a.state
                .priority_score
                .partial_cmp(&b.state.priority_score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.objective.id.cmp(&b.objective.id))
        });
    let recommended_skill_id =
        recommended_skill.and_then(|e| e.objective.skill_ids.first().cloned());

    let mastered_count = evaluated
        .iter()
        .filter(|e| e.state.status == ObjectiveStatus::Mastered)
        .count();
    let in_progress_count = evaluated
        .iter()
        .filter(|e| e.state.status == ObjectiveStatus::InProgress)
        .count();
    let available_count = evaluated
        .iter()
        .filter(|e| e.state.status == ObjectiveStatus::Available)
        .count();
    let locked_count = evaluated
        .iter()
        .filter(|e| e.state.status == ObjectiveStatus::Locked)
        .count();

    GraphEvaluation {
        active_qc_level,
        mastery_threshold: DEFAULT_MASTERY_THRESHOLD,
        prerequisite_threshold: DEFAULT_PREREQUISITE_THRESHOLD,
        weights: weights.clone(),
        objectives: evaluated,
        recommended_objective_id,
        recommended_skill_id,
        mastered_count,
        in_progress_count,
        available_count,
        locked_count,
        total_count: graph.objectives.len(),
    }
}

impl GraphEvaluation {
    pub fn objective_for_skill(&self, skill_id: &str) -> Option<&EvaluatedObjective> {
        self.objectives
            .iter()
            .filter(|e| e.objective.skill_ids.iter().any(|id| id == skill_id))
            .max_by(|a, b| {
                a.state
                    .priority_score
                    .partial_cmp(&b.state.priority_score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    }

    pub fn competency_for_skill(&self, skill_id: &str) -> Option<&EvaluatedObjective> {
        self.objectives.iter().find(|e| {
            e.objective.kind == ObjectiveKind::Competency
                && e.objective.skill_ids.iter().any(|id| id == skill_id)
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StaticObjectiveState {
    pub mastery_probability: f64,
    pub status: ObjectiveStatus,
    pub evidence_count: usize,
    pub blocked_by: Vec<&'static str>,
    pub priority_score: f64,
    pub priority_factors: PriorityFactors,
    pub learner_evidence: ObjectiveEvidence,
}

/// Borrowed evaluation over the embedded static graph: no JSON parse and no
/// objective cloning on the Worker hot path.
#[derive(Debug, Clone)]
pub struct EvaluatedGraph {
    pub active_qc_level: QcLevel,
    pub mastery_threshold: f64,
    pub prerequisite_threshold: f64,
    pub weights: PriorityWeights,
    pub objectives: &'static [StaticObjective],
    pub states: Vec<StaticObjectiveState>,
    pub recommended_objective_index: Option<usize>,
    pub recommended_skill_id: Option<&'static str>,
    pub mastered_count: usize,
    pub in_progress_count: usize,
    pub available_count: usize,
    pub locked_count: usize,
    pub total_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BandSummary {
    pub band: CefrBand,
    pub mastered_count: usize,
    pub in_progress_count: usize,
    pub available_count: usize,
    pub locked_count: usize,
    pub total_count: usize,
}

impl EvaluatedGraph {
    pub fn band_summaries(&self) -> Vec<BandSummary> {
        let mut map: HashMap<CefrBand, BandSummary> = HashMap::new();
        for (objective, state) in self.objectives.iter().zip(self.states.iter()) {
            let entry = map.entry(objective.cefr_band).or_insert(BandSummary {
                band: objective.cefr_band,
                mastered_count: 0,
                in_progress_count: 0,
                available_count: 0,
                locked_count: 0,
                total_count: 0,
            });
            entry.total_count += 1;
            match state.status {
                ObjectiveStatus::Mastered => entry.mastered_count += 1,
                ObjectiveStatus::InProgress => entry.in_progress_count += 1,
                ObjectiveStatus::Available => entry.available_count += 1,
                ObjectiveStatus::Locked => entry.locked_count += 1,
            }
        }
        CefrBand::ALL
            .iter()
            .filter_map(|band| map.remove(band))
            .collect()
    }

    pub fn compact_for_band(&self, band: Option<CefrBand>) -> CompactEvaluatedGraph<'_> {
        CompactEvaluatedGraph { graph: self, band }
    }
}

/// Compact map view: omit repeated provenance/description fields and limit
/// serialization to one requested band (or all bands when None).
pub struct CompactEvaluatedGraph<'a> {
    graph: &'a EvaluatedGraph,
    band: Option<CefrBand>,
}

struct CompactObjectiveView<'a> {
    objective: &'a StaticObjective,
    state: &'a StaticObjectiveState,
}

impl Serialize for CompactObjectiveView<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let objective = self.objective;
        let state = self.state;
        let mut out = serializer.serialize_struct("CompactObjective", 12)?;
        out.serialize_field("id", objective.id)?;
        out.serialize_field("kind", &objective.kind)?;
        out.serialize_field("title", objective.title)?;
        if objective.kind == ObjectiveKind::Competency {
            out.serialize_field("description_en", objective.description_en)?;
        }
        out.serialize_field("cefr_band", &objective.cefr_band)?;
        out.serialize_field("qc_level", &objective.qc_level)?;
        if objective.frequency_per_million.is_some() {
            out.serialize_field("frequency_per_million", &objective.frequency_per_million)?;
        }
        out.serialize_field("source_ref", objective.source_ref)?;
        out.serialize_field("provenance_id", objective.provenance_id)?;
        out.serialize_field("status", &state.status)?;
        out.serialize_field("mastery_probability", &state.mastery_probability)?;
        if !state.blocked_by.is_empty() {
            out.serialize_field("blocked_by_count", &state.blocked_by.len())?;
        }
        out.serialize_field("priority_score", &state.priority_score)?;
        out.serialize_field("learner_evidence", &state.learner_evidence)?;
        out.end()
    }
}

struct CompactObjectivesView<'a> {
    graph: &'a EvaluatedGraph,
    band: Option<CefrBand>,
}

impl Serialize for CompactObjectivesView<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let count = self
            .graph
            .objectives
            .iter()
            .zip(self.graph.states.iter())
            .filter(|(objective, _)| self.band.is_none_or(|band| objective.cefr_band == band))
            .count();
        let mut seq = serializer.serialize_seq(Some(count))?;
        for (objective, state) in self.graph.objectives.iter().zip(self.graph.states.iter()) {
            if self.band.is_some_and(|band| objective.cefr_band != band) {
                continue;
            }
            seq.serialize_element(&CompactObjectiveView { objective, state })?;
        }
        seq.end()
    }
}

impl Serialize for CompactEvaluatedGraph<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let graph = self.graph;
        let mut out = serializer.serialize_struct("EvaluatedGraph", 15)?;
        out.serialize_field("active_qc_level", &graph.active_qc_level)?;
        out.serialize_field("mastery_threshold", &graph.mastery_threshold)?;
        out.serialize_field("prerequisite_threshold", &graph.prerequisite_threshold)?;
        out.serialize_field("weights", &graph.weights)?;
        out.serialize_field(
            "objectives",
            &CompactObjectivesView {
                graph,
                band: self.band,
            },
        )?;
        out.serialize_field(
            "recommended_objective_id",
            &graph
                .recommended_objective_index
                .and_then(|index| graph.objectives.get(index))
                .map(|objective| objective.id),
        )?;
        out.serialize_field("recommended_skill_id", &graph.recommended_skill_id)?;
        out.serialize_field(
            "recommended",
            &graph
                .recommended_objective_index
                .and_then(|index| graph.objective(index))
                .map(|(objective, state)| CompactObjectiveView { objective, state }),
        )?;
        out.serialize_field("band_counts", &graph.band_summaries())?;
        out.serialize_field("provenance_records", &data::PROVENANCE)?;
        out.serialize_field("mastered_count", &graph.mastered_count)?;
        out.serialize_field("in_progress_count", &graph.in_progress_count)?;
        out.serialize_field("available_count", &graph.available_count)?;
        out.serialize_field("locked_count", &graph.locked_count)?;
        out.serialize_field("total_count", &graph.total_count)?;
        out.end()
    }
}

impl EvaluatedGraph {
    pub fn objective(
        &self,
        index: usize,
    ) -> Option<(&'static StaticObjective, &StaticObjectiveState)> {
        self.objectives.get(index).zip(self.states.get(index))
    }

    pub fn recommended_objective(
        &self,
    ) -> Option<(&'static StaticObjective, &StaticObjectiveState)> {
        self.recommended_objective_index
            .and_then(|index| self.objective(index))
    }

    pub fn competency_for_skill(
        &self,
        skill_id: &str,
    ) -> Option<(&'static StaticObjective, &StaticObjectiveState)> {
        self.objectives
            .iter()
            .zip(self.states.iter())
            .find(|(objective, _)| {
                objective.kind == ObjectiveKind::Competency
                    && objective.skill_ids.contains(&skill_id)
            })
    }
}

struct StaticProvenanceView<'a> {
    authorship: Authorship,
    source_ref: &'a str,
    source_url: Option<&'a str>,
    license: &'a str,
    attribution: &'a str,
    checksum_sha256: Option<&'a str>,
    distribution_scope: DistributionScope,
}

impl Serialize for StaticProvenanceView<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("Provenance", 7)?;
        state.serialize_field("authorship", &self.authorship)?;
        state.serialize_field("source_ref", self.source_ref)?;
        state.serialize_field("source_url", &self.source_url)?;
        state.serialize_field("license", self.license)?;
        state.serialize_field("attribution", self.attribution)?;
        state.serialize_field("checksum_sha256", &self.checksum_sha256)?;
        state.serialize_field("distribution_scope", &self.distribution_scope)?;
        state.end()
    }
}

struct EvaluatedObjectiveView<'a> {
    objective: &'a StaticObjective,
    state: &'a StaticObjectiveState,
}

impl Serialize for EvaluatedObjectiveView<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let objective = self.objective;
        let state = self.state;
        let record = provenance_record(objective.provenance_id);
        let provenance = StaticProvenanceView {
            authorship: Authorship::ExternalHuman,
            source_ref: objective.source_ref,
            source_url: record.source_url,
            license: record.license,
            attribution: record.attribution,
            checksum_sha256: record.checksum_sha256,
            distribution_scope: DistributionScope::RepoOpen,
        };
        let mut out = serializer.serialize_struct("EvaluatedObjective", 20)?;
        out.serialize_field("id", objective.id)?;
        out.serialize_field("kind", &objective.kind)?;
        out.serialize_field("title", objective.title)?;
        out.serialize_field("description_en", objective.description_en)?;
        out.serialize_field("cefr_band", &objective.cefr_band)?;
        out.serialize_field("qc_level", &objective.qc_level)?;
        out.serialize_field("modalities", &objective.modalities)?;
        out.serialize_field("prerequisites", &objective.prerequisites)?;
        out.serialize_field("related", &objective.related)?;
        out.serialize_field("frequency_per_million", &objective.frequency_per_million)?;
        out.serialize_field("tags", &objective.tags)?;
        out.serialize_field("skill_ids", &objective.skill_ids)?;
        out.serialize_field("content_origin", &objective.content_origin)?;
        out.serialize_field("provenance", &provenance)?;
        out.serialize_field("status", &state.status)?;
        out.serialize_field("mastery_probability", &state.mastery_probability)?;
        out.serialize_field("evidence_count", &state.evidence_count)?;
        out.serialize_field("blocked_by", &state.blocked_by)?;
        out.serialize_field("priority_score", &state.priority_score)?;
        out.serialize_field("priority_factors", &state.priority_factors)?;
        out.serialize_field("learner_evidence", &state.learner_evidence)?;
        out.end()
    }
}

struct EvaluatedObjectivesView<'a>(&'a EvaluatedGraph);

impl Serialize for EvaluatedObjectivesView<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let graph = self.0;
        let mut seq = serializer.serialize_seq(Some(graph.objectives.len()))?;
        for (objective, state) in graph.objectives.iter().zip(graph.states.iter()) {
            seq.serialize_element(&EvaluatedObjectiveView { objective, state })?;
        }
        seq.end()
    }
}

impl Serialize for EvaluatedGraph {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = serializer.serialize_struct("EvaluatedGraph", 12)?;
        out.serialize_field("active_qc_level", &self.active_qc_level)?;
        out.serialize_field("mastery_threshold", &self.mastery_threshold)?;
        out.serialize_field("prerequisite_threshold", &self.prerequisite_threshold)?;
        out.serialize_field("weights", &self.weights)?;
        out.serialize_field("objectives", &EvaluatedObjectivesView(self))?;
        out.serialize_field(
            "recommended_objective_id",
            &self
                .recommended_objective_index
                .and_then(|index| self.objectives.get(index))
                .map(|objective| objective.id),
        )?;
        out.serialize_field("recommended_skill_id", &self.recommended_skill_id)?;
        out.serialize_field("mastered_count", &self.mastered_count)?;
        out.serialize_field("in_progress_count", &self.in_progress_count)?;
        out.serialize_field("available_count", &self.available_count)?;
        out.serialize_field("locked_count", &self.locked_count)?;
        out.serialize_field("total_count", &self.total_count)?;
        out.end()
    }
}

fn embedded_personal_relevance(objective: &StaticObjective, wanted: &HashSet<String>) -> f64 {
    if wanted.is_empty() {
        return 0.0;
    }
    let title_l = objective.title.to_lowercase();
    let matches = wanted
        .iter()
        .filter(|term| {
            objective.tags.iter().any(|t| t.eq_ignore_ascii_case(term))
                || (term.chars().count() >= 3 && title_l.contains(term.as_str()))
        })
        .count();
    (matches as f64 / wanted.len() as f64).clamp(0.0, 1.0)
}

fn embedded_score_priority(
    objective: &StaticObjective,
    mastery_probability: f64,
    prerequisite_centrality: f64,
    active_qc_level: QcLevel,
    wanted_interests: &HashSet<String>,
    weights: &PriorityWeights,
) -> PriorityFactors {
    let frequency = frequency_factor(objective.frequency_per_million);
    let distance = (objective.qc_level.as_u8() as f64 - active_qc_level.as_u8() as f64).abs();
    let level_proximity = if objective.tags.contains(&"level:uncertain") {
        0.0
    } else {
        (1.0 - distance / 6.0).max(0.0)
    };
    let communicative_utility = objective.kind.communicative_utility();
    let knowledge_gap = (1.0 - mastery_probability).clamp(0.0, 1.0);
    let centrality = prerequisite_centrality.clamp(0.0, 1.0);
    let relevance = embedded_personal_relevance(objective, wanted_interests);
    let total = frequency * weights.frequency
        + level_proximity * weights.level_proximity
        + communicative_utility * weights.communicative_utility
        + knowledge_gap * weights.knowledge_gap
        + centrality * weights.prerequisite_centrality
        + relevance * weights.personal_relevance;
    PriorityFactors {
        frequency,
        level_proximity,
        communicative_utility,
        knowledge_gap,
        prerequisite_centrality: centrality,
        personal_relevance: relevance,
        total,
    }
}

pub fn evaluate_embedded_graph(
    signals: &[LearnerSkillSignal],
    active_qc_level: QcLevel,
    interests: &[String],
) -> EvaluatedGraph {
    evaluate_embedded_graph_with_weights(
        signals,
        active_qc_level,
        interests,
        &PriorityWeights::default(),
    )
}

pub fn evaluate_embedded_graph_with_weights(
    signals: &[LearnerSkillSignal],
    active_qc_level: QcLevel,
    interests: &[String],
    weights: &PriorityWeights,
) -> EvaluatedGraph {
    let signal_map: HashMap<&str, &LearnerSkillSignal> =
        signals.iter().map(|s| (s.skill_id.as_str(), s)).collect();
    let skill_mastery: HashMap<&str, f64> = signals
        .iter()
        .map(|signal| (signal.skill_id.as_str(), estimate_skill_mastery(signal)))
        .collect();
    let skipped_skills: HashSet<&str> = signals
        .iter()
        .filter(|signal| signal.status == SkillStatus::Skipped)
        .map(|signal| signal.skill_id.as_str())
        .collect();
    let wanted_interests: HashSet<String> = interests
        .iter()
        .map(|tag| tag.trim().to_lowercase())
        .filter(|tag| !tag.is_empty())
        .collect();

    let mut dependent_counts: HashMap<&'static str, usize> = HashMap::new();
    for objective in data::OBJECTIVES {
        for prereq in objective.prerequisites {
            *dependent_counts.entry(*prereq).or_default() += 1;
        }
    }
    let max_dependents = dependent_counts.values().copied().max().unwrap_or(0);

    let mut states: Vec<StaticObjectiveState> = Vec::with_capacity(data::OBJECTIVES.len());
    let mut mastered_count = 0usize;
    let mut in_progress_count = 0usize;
    let mut available_count = 0usize;
    let mut locked_count = 0usize;
    let mut best_skill: Option<usize> = None;

    for (index, objective) in data::OBJECTIVES.iter().enumerate() {
        let mut sum = 0.0;
        let mut evidence_count = 0usize;
        for skill_id in objective.skill_ids {
            if matches!(
                objective.kind,
                ObjectiveKind::Lexeme | ObjectiveKind::Expression
            ) {
                break;
            }
            if skipped_skills.contains(*skill_id) {
                continue;
            }
            if let Some(mastery) = skill_mastery.get(skill_id) {
                sum += *mastery;
                evidence_count += 1;
            }
        }
        let mastery = if evidence_count == 0 {
            0.0
        } else {
            sum / evidence_count as f64
        };
        let blocked_by: Vec<&'static str> = objective
            .prerequisites
            .iter()
            .copied()
            .filter(|prereq| {
                if let Some(skill_id) = prereq.strip_prefix("skill.") {
                    !skipped_skills.contains(skill_id)
                        && skill_mastery.get(skill_id).copied().unwrap_or(0.0)
                            < DEFAULT_PREREQUISITE_THRESHOLD
                } else {
                    true
                }
            })
            .collect();
        let status = if mastery >= DEFAULT_MASTERY_THRESHOLD && evidence_count > 0 {
            mastered_count += 1;
            ObjectiveStatus::Mastered
        } else if !blocked_by.is_empty() {
            locked_count += 1;
            ObjectiveStatus::Locked
        } else if mastery > 0.0 || evidence_count > 0 {
            in_progress_count += 1;
            ObjectiveStatus::InProgress
        } else {
            available_count += 1;
            ObjectiveStatus::Available
        };
        let centrality = if max_dependents == 0 {
            0.0
        } else {
            dependent_counts.get(objective.id).copied().unwrap_or(0) as f64 / max_dependents as f64
        };
        let factors = embedded_score_priority(
            objective,
            mastery,
            centrality,
            active_qc_level,
            &wanted_interests,
            weights,
        );
        let state = StaticObjectiveState {
            mastery_probability: mastery,
            status,
            evidence_count,
            blocked_by,
            priority_score: factors.total,
            priority_factors: factors,
            learner_evidence: objective_evidence(
                objective.id,
                objective.kind,
                objective.skill_ids.iter().copied(),
                &signal_map,
            ),
        };
        if matches!(
            state.status,
            ObjectiveStatus::Available | ObjectiveStatus::InProgress
        ) && objective.kind == ObjectiveKind::Competency
            && !objective.skill_ids.is_empty()
        {
            let replace_skill = best_skill.is_none_or(|best| {
                let other = &states[best];
                state.priority_score > other.priority_score
                    || (state.priority_score == other.priority_score
                        && objective.id < data::OBJECTIVES[best].id)
            });
            if replace_skill {
                best_skill = Some(index);
            }
        }
        states.push(state);
    }

    let recommended_skill_id =
        best_skill.and_then(|index| data::OBJECTIVES[index].skill_ids.first().copied());

    EvaluatedGraph {
        active_qc_level,
        mastery_threshold: DEFAULT_MASTERY_THRESHOLD,
        prerequisite_threshold: DEFAULT_PREREQUISITE_THRESHOLD,
        weights: weights.clone(),
        objectives: data::OBJECTIVES,
        states,
        recommended_objective_index: best_skill,
        recommended_skill_id,
        mastered_count,
        in_progress_count,
        available_count,
        locked_count,
        total_count: data::OBJECTIVES.len(),
    }
}
