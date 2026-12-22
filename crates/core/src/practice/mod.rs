pub mod attention;
pub mod comprehension;
pub mod curriculum;
pub mod engine;
pub mod focus;
pub mod grader;
pub mod intelligence;
pub mod path;
pub mod podcast_drill;
pub mod private_pack;
pub mod source;

use crate::models::CefrBand;
use crate::taxonomy::{ErrorCategory, QcLevel};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentOrigin {
    Official,
    Adaptation,
    PracticeVariation,
}

impl ContentOrigin {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Official => "official",
            Self::Adaptation => "adaptation",
            Self::PracticeVariation => "practice_variation",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExerciseStage {
    Supported,
    GuidedTyping,
    FreshProduction,
    OpenTask,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExerciseKind {
    FillBlank,
    Transform,
    ShortAnswer,
    ChoiceThenType,
    TimetableTask,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskType {
    Recognition,
    ShortTypedRecall,
    GuidedTransform,
    IndependentSentence,
    SelfAssessedOpen,
}

impl TaskType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Recognition => "recognition",
            Self::ShortTypedRecall => "short_typed_recall",
            Self::GuidedTransform => "guided_transform",
            Self::IndependentSentence => "independent_sentence",
            Self::SelfAssessedOpen => "self_assessed_open",
        }
    }

    pub const fn is_independent_sentence(self) -> bool {
        matches!(self, Self::IndependentSentence)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccentPolicy {
    LenientMinor,
    StrictSpelling,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceMapping {
    pub par_ici_episode: u8,
    pub par_ici_title: String,
    pub par_ici_objectives: Vec<String>,
    pub par_ici_ref: String,
    pub francium_ref: Option<String>,
    pub attribution: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioOrigin {
    HumanQuebec,
    HumanFrench,
    NeuralTtsFrCa,
    /// French neural speech without a verified Canadian locale.
    NeuralTtsFrench,
}

impl AudioOrigin {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HumanQuebec => "human_quebec",
            Self::HumanFrench => "human_french",
            Self::NeuralTtsFrCa => "neural_tts_fr_ca",
            Self::NeuralTtsFrench => "neural_tts_french",
        }
    }
}

/// Return the opaque asset ID from a local practice-audio URL. Query strings,
/// remote URLs, traversal and unknown extensions are not asset identities.
pub fn audio_clip_id_from_url(url: &str) -> Option<&str> {
    if url.contains(['?', '#']) {
        return None;
    }
    let path = url
        .strip_prefix("/api/player/audio/")
        .or_else(|| url.strip_prefix("/audio/practice/"))?;
    if path.is_empty() || path.contains('/') {
        return None;
    }
    let id = path
        .rsplit_once('.')
        .filter(|(_, extension)| {
            matches!(*extension, "mp3" | "opus" | "ogg" | "wav" | "webm" | "m4a")
        })
        .map_or(path, |(stem, _)| stem);
    (id.len() <= 96
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.:".contains(&b)))
    .then_some(id)
}

/// Only an explicit numeric suffix opts a clip ID into immutable versioning.
/// Legacy IDs remain playable but cannot be overwritten as versioned assets.
pub fn is_immutable_clip_id(id: &str) -> bool {
    let Some((prefix, version)) = id.rsplit_once("_v") else {
        return false;
    };
    !prefix.is_empty() && !version.is_empty() && version.bytes().all(|b| b.is_ascii_digit())
}

/// Only an explicit numeric version is treated as an immutable clip identity.
/// Legacy URLs remain playable but cannot enter a versioned voice comparison.
pub fn immutable_clip_id_from_url(url: &str) -> Option<&str> {
    let id = audio_clip_id_from_url(url)?;
    is_immutable_clip_id(id).then_some(id)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioAsset {
    pub url: String,
    pub origin: AudioOrigin,
    pub speaker: String,
    pub license: String,
    #[serde(default)]
    pub source_url: Option<String>,
}

impl AudioAsset {
    pub fn immutable_clip_id(&self) -> Option<&str> {
        immutable_clip_id_from_url(&self.url)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioRole {
    Prompt,
    Answer,
}

impl AudioRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::Answer => "answer",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresentationAudio {
    pub role: AudioRole,
    pub clip_id: Option<String>,
    pub origin: AudioOrigin,
    pub asset_url: String,
}

impl PresentationAudio {
    pub const fn classification(&self) -> &'static str {
        match &self.clip_id {
            Some(_) => "classified",
            None => "unclassified",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VocabAudioChip {
    pub term: String,
    pub gloss_en: String,
    pub audio: AudioAsset,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthenticMediaLink {
    pub title: String,
    pub url: String,
    pub source_note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContrastingExample {
    pub french: String,
    pub highlight: String,
    pub gloss_en: String,
    #[serde(default)]
    pub audio: Option<AudioAsset>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticRule {
    pub wrong_patterns: Vec<String>,
    pub reason: String,
    pub category: ErrorCategory,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcceptedVariant {
    pub text: String,
    pub register_note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimetableSlot {
    pub day: String,
    pub period: String,
    pub time: String,
    pub activity: String,
    pub is_free: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimetableCalendar {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub slots: Vec<TimetableSlot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenCriterion {
    pub id: String,
    pub label: String,
    pub required_any_tokens: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PracticeExercise {
    pub id: String,
    pub skill_id: String,
    pub stage: ExerciseStage,
    pub kind: ExerciseKind,
    pub origin: ContentOrigin,
    pub source_note: String,
    pub pattern_group: String,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_fr: Option<String>,
    #[serde(default)]
    pub sentence_before: Option<String>,
    #[serde(default)]
    pub sentence_after: Option<String>,
    #[serde(default)]
    pub cue: Option<String>,
    #[serde(default)]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint_fr: Option<String>,
    #[serde(default)]
    pub choices: Vec<String>,
    #[serde(default)]
    pub accepted: Vec<String>,
    #[serde(default)]
    pub quebec_accepted: Vec<AcceptedVariant>,
    pub accent_policy: AccentPolicy,
    #[serde(default)]
    pub diagnostics: Vec<DiagnosticRule>,
    pub default_error_category: ErrorCategory,
    #[serde(default)]
    pub calendar_id: Option<String>,
    #[serde(default)]
    pub open_criteria: Vec<OpenCriterion>,
    #[serde(default)]
    pub model_answer: Option<String>,
    #[serde(default)]
    pub model_answer_origin: Option<ContentOrigin>,
    #[serde(default)]
    pub prompt_audio: Option<AudioAsset>,
    #[serde(default)]
    pub answer_audio: Option<AudioAsset>,
    #[serde(default)]
    pub task_type: Option<TaskType>,
    #[serde(default)]
    pub variant_id: Option<String>,
    #[serde(default)]
    pub feature_tag: Option<String>,
    #[serde(default)]
    pub required_register: Option<String>,
    /// Complete clock expressions required before a paraphrase can be self-checked.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_time_forms: Vec<String>,
    #[serde(default)]
    pub target_markers: Vec<String>,
}

/// Snapshot the server-owned prompt/answer assets for one presentation. The
/// explicit version suffix opts an asset into comparison; legacy assets remain
/// visible as unclassified rather than receiving a retroactive identity.
pub fn presentation_audio_assets(exercise: &PracticeExercise) -> Vec<PresentationAudio> {
    [
        (AudioRole::Prompt, exercise.prompt_audio.as_ref()),
        (AudioRole::Answer, exercise.answer_audio.as_ref()),
    ]
    .into_iter()
    .filter_map(|(role, asset)| {
        asset.map(|asset| PresentationAudio {
            role,
            clip_id: asset.immutable_clip_id().map(str::to_owned),
            origin: asset.origin,
            asset_url: asset.url.clone(),
        })
    })
    .collect()
}

impl PracticeExercise {
    pub fn effective_task_type(&self) -> TaskType {
        // Older private packs tagged transcriptions as original sentences.
        if self.effective_feature_tag() == "dictation" {
            return TaskType::ShortTypedRecall;
        }
        if let Some(t) = self.task_type {
            return t;
        }
        match (self.stage, self.kind) {
            (ExerciseStage::OpenTask, _) | (_, ExerciseKind::TimetableTask) => {
                TaskType::SelfAssessedOpen
            }
            (_, ExerciseKind::Transform) => TaskType::GuidedTransform,
            (ExerciseStage::FreshProduction, ExerciseKind::ShortAnswer) => {
                TaskType::IndependentSentence
            }
            (_, ExerciseKind::ChoiceThenType) if !self.choices.is_empty() => TaskType::Recognition,
            _ => TaskType::ShortTypedRecall,
        }
    }

    pub fn effective_variant_id(&self) -> &str {
        self.variant_id.as_deref().unwrap_or(&self.id)
    }

    pub fn effective_feature_tag(&self) -> &str {
        self.feature_tag.as_deref().unwrap_or(&self.pattern_group)
    }

    /// Coarse expected-answer shape only; never persist the answer text here.
    pub fn expected_token_bucket(&self) -> Option<&'static str> {
        let accepted = self
            .accepted
            .first()
            .map(|text| text.trim())
            .filter(|text| !text.is_empty());
        let model = self
            .model_answer
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty());
        let expected = accepted.or(model)?;
        Some(if expected.split_whitespace().count() <= 3 {
            "short"
        } else {
            "sentence"
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PracticeEpisode {
    pub episode: u8,
    pub title: String,
    pub cefr_band: CefrBand,
    pub qc_level: QcLevel,
    pub situation: String,
    pub par_ici_ref: String,
    pub francium_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PracticeSkill {
    pub id: String,
    pub episode: u8,
    pub order_in_episode: u8,
    pub title: String,
    pub short_label: String,
    pub cefr_band: CefrBand,
    pub qc_level: QcLevel,
    pub one_sentence_rule: String,
    pub contrasting_examples: [ContrastingExample; 2],
    pub help_bullets: Vec<String>,
    pub source: SourceMapping,
    #[serde(default)]
    pub vocab_audio: Vec<VocabAudioChip>,
    #[serde(default)]
    pub authentic_media_urls: Vec<AuthenticMediaLink>,
    pub exercises: Vec<PracticeExercise>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpcomingEpisodeNote {
    pub level: String,
    pub episode: u8,
    pub title: String,
    pub verified_source_ref: String,
    pub goals_summary: String,
    pub gap_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PracticeCurriculum {
    /// Exact retired items for saved slots and FSRS, never a new exercise bank.
    #[serde(skip)]
    pub review_only: Vec<PracticeExercise>,
    pub episodes: Vec<PracticeEpisode>,
    pub skills: Vec<PracticeSkill>,
    pub calendars: Vec<TimetableCalendar>,
    pub upcoming_roadmap: Vec<UpcomingEpisodeNote>,
}
