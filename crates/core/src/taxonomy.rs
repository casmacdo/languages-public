use crate::models::CefrBand;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fmt;
use std::str::FromStr;

/// Échelle québécoise des niveaux de compétence en français (QC 1–12) mapped 2:1 onto CEFR A1–C2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QcLevel {
    Qc1,
    Qc2,
    Qc3,
    Qc4,
    Qc5,
    Qc6,
    Qc7,
    Qc8,
    Qc9,
    Qc10,
    Qc11,
    Qc12,
}

impl QcLevel {
    pub const ALL: &'static [QcLevel] = &[
        Self::Qc1,
        Self::Qc2,
        Self::Qc3,
        Self::Qc4,
        Self::Qc5,
        Self::Qc6,
        Self::Qc7,
        Self::Qc8,
        Self::Qc9,
        Self::Qc10,
        Self::Qc11,
        Self::Qc12,
    ];

    pub const fn as_u8(self) -> u8 {
        match self {
            Self::Qc1 => 1,
            Self::Qc2 => 2,
            Self::Qc3 => 3,
            Self::Qc4 => 4,
            Self::Qc5 => 5,
            Self::Qc6 => 6,
            Self::Qc7 => 7,
            Self::Qc8 => 8,
            Self::Qc9 => 9,
            Self::Qc10 => 10,
            Self::Qc11 => 11,
            Self::Qc12 => 12,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Qc1 => "qc1",
            Self::Qc2 => "qc2",
            Self::Qc3 => "qc3",
            Self::Qc4 => "qc4",
            Self::Qc5 => "qc5",
            Self::Qc6 => "qc6",
            Self::Qc7 => "qc7",
            Self::Qc8 => "qc8",
            Self::Qc9 => "qc9",
            Self::Qc10 => "qc10",
            Self::Qc11 => "qc11",
            Self::Qc12 => "qc12",
        }
    }

    pub const fn cefr_band(self) -> CefrBand {
        match self {
            Self::Qc1 | Self::Qc2 => CefrBand::A1,
            Self::Qc3 | Self::Qc4 => CefrBand::A2,
            Self::Qc5 | Self::Qc6 => CefrBand::B1,
            Self::Qc7 | Self::Qc8 => CefrBand::B2,
            Self::Qc9 | Self::Qc10 => CefrBand::C1,
            Self::Qc11 | Self::Qc12 => CefrBand::C2,
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::Qc1 => "A1 / QC 1",
            Self::Qc2 => "A1 / QC 2",
            Self::Qc3 => "A2 / QC 3",
            Self::Qc4 => "A2 / QC 4",
            Self::Qc5 => "B1 / QC 5",
            Self::Qc6 => "B1 / QC 6",
            Self::Qc7 => "B2 / QC 7",
            Self::Qc8 => "B2 / QC 8",
            Self::Qc9 => "C1 / QC 9",
            Self::Qc10 => "C1 / QC 10",
            Self::Qc11 => "C2 / QC 11",
            Self::Qc12 => "C2 / QC 12",
        }
    }

    pub const fn from_u8(n: u8) -> Option<Self> {
        match n {
            1 => Some(Self::Qc1),
            2 => Some(Self::Qc2),
            3 => Some(Self::Qc3),
            4 => Some(Self::Qc4),
            5 => Some(Self::Qc5),
            6 => Some(Self::Qc6),
            7 => Some(Self::Qc7),
            8 => Some(Self::Qc8),
            9 => Some(Self::Qc9),
            10 => Some(Self::Qc10),
            11 => Some(Self::Qc11),
            12 => Some(Self::Qc12),
            _ => None,
        }
    }
}

impl fmt::Display for QcLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for QcLevel {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let norm = s.trim().to_ascii_lowercase();
        let num_str = norm
            .strip_prefix("qc")
            .map(str::trim)
            .unwrap_or(norm.as_str());
        if let Ok(n) = num_str.parse::<u8>() {
            if let Some(level) = Self::from_u8(n) {
                return Ok(level);
            }
        }
        Err(format!("invalid qc_level: {s}"))
    }
}

/// Separate federal Canadian public service workplace levels (CSPS A / B / C).
/// Intentionally distinct from CEFR/QC so workplace benchmarks are never conflated with CEFR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CspsLevel {
    #[serde(rename = "csps_a")]
    CspsLevelA,
    #[serde(rename = "csps_b")]
    CspsLevelB,
    #[serde(rename = "csps_c")]
    CspsLevelC,
}

impl CspsLevel {
    pub const ALL: &'static [CspsLevel] = &[Self::CspsLevelA, Self::CspsLevelB, Self::CspsLevelC];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CspsLevelA => "csps_a",
            Self::CspsLevelB => "csps_b",
            Self::CspsLevelC => "csps_c",
        }
    }

    /// Advisory workplace QC range for routing CSPS modules without equating CSPS to CEFR.
    pub const fn advisory_qc_range(self) -> (QcLevel, QcLevel) {
        match self {
            Self::CspsLevelA => (QcLevel::Qc3, QcLevel::Qc4),
            Self::CspsLevelB => (QcLevel::Qc5, QcLevel::Qc8),
            Self::CspsLevelC => (QcLevel::Qc9, QcLevel::Qc12),
        }
    }
}

impl fmt::Display for CspsLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CspsLevel {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "csps_a" | "csps_level_a" | "a" => Ok(Self::CspsLevelA),
            "csps_b" | "csps_level_b" | "b" => Ok(Self::CspsLevelB),
            "csps_c" | "csps_level_c" | "c" => Ok(Self::CspsLevelC),
            _ => Err(format!("invalid csps_level: {s}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SkillModality {
    CO,
    PO,
    CE,
    PE,
}

impl SkillModality {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CO => "CO",
            Self::PO => "PO",
            Self::CE => "CE",
            Self::PE => "PE",
        }
    }
}

impl fmt::Display for SkillModality {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SkillModality {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_uppercase().as_str() {
            "CO" => Ok(Self::CO),
            "PO" => Ok(Self::PO),
            "CE" | "CÉ" => Ok(Self::CE),
            "PE" | "PÉ" => Ok(Self::PE),
            _ => Err(format!("invalid skill_modality: {s}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CurriculumRegister {
    Tu,
    Vous,
    Mixed,
    Workplace,
    AcademicRhetoric,
}

impl CurriculumRegister {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tu => "tu",
            Self::Vous => "vous",
            Self::Mixed => "mixed",
            Self::Workplace => "workplace",
            Self::AcademicRhetoric => "academic_rhetoric",
        }
    }
}

impl fmt::Display for CurriculumRegister {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CurriculumRegister {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "tu" => Ok(Self::Tu),
            "vous" => Ok(Self::Vous),
            "mixed" => Ok(Self::Mixed),
            "workplace" => Ok(Self::Workplace),
            "academic_rhetoric" => Ok(Self::AcademicRhetoric),
            _ => Err(format!("invalid curriculum register: {s}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScoringMode {
    FixedAnswer,
    ModelCompared,
}

impl ScoringMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FixedAnswer => "fixed_answer",
            Self::ModelCompared => "model_compared",
        }
    }
}

impl fmt::Display for ScoringMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ScoringMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "fixed_answer" => Ok(Self::FixedAnswer),
            "model_compared" => Ok(Self::ModelCompared),
            _ => Err(format!("invalid scoring_mode: {s}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Authorship {
    ExternalHuman,
    TutorVerified,
    TaskPromptEn,
}

impl Authorship {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ExternalHuman => "external_human",
            Self::TutorVerified => "tutor_verified",
            Self::TaskPromptEn => "task_prompt_en",
        }
    }
}

impl fmt::Display for Authorship {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Authorship {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "external_human" => Ok(Self::ExternalHuman),
            "tutor_verified" => Ok(Self::TutorVerified),
            "task_prompt_en" => Ok(Self::TaskPromptEn),
            _ => Err(format!("invalid authorship: {s}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DistributionScope {
    RepoOpen,
    PrivateLocal,
    ExternalLink,
}

impl DistributionScope {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RepoOpen => "repo_open",
            Self::PrivateLocal => "private_local",
            Self::ExternalLink => "external_link",
        }
    }
}

impl fmt::Display for DistributionScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DistributionScope {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "repo_open" => Ok(Self::RepoOpen),
            "private_local" => Ok(Self::PrivateLocal),
            "external_link" => Ok(Self::ExternalLink),
            _ => Err(format!("invalid distribution_scope: {s}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TrackMode {
    #[default]
    TwoWeekTrial,
    FullSpine,
}

impl TrackMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TwoWeekTrial => "two_week_trial",
            Self::FullSpine => "full_spine",
        }
    }
}

impl fmt::Display for TrackMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TrackMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "two_week_trial" => Ok(Self::TwoWeekTrial),
            "full_spine" => Ok(Self::FullSpine),
            _ => Err(format!("invalid track_mode: {s}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCategory {
    GenderAgreement,
    NumberAgreement,
    AuxEtreAvoir,
    PastParticipleAgreement,
    TenseImparfaitVsPc,
    TenseFutureConditional,
    SubjunctiveTrigger,
    PronounPlacement,
    PronounYEn,
    RelativePronoun,
    PrepositionVerb,
    PrepositionPlace,
    ArticlePartitive,
    NegationStructure,
    WordOrder,
    FalseFriend,
    CollocationUnnatural,
    RegisterMismatch,
    SpokenContractionMissed,
    LiaisonElision,
    ListeningSegmentation,
    LexicalGap,
    VerbConjugation,
    PronunciationClarity,
}

impl ErrorCategory {
    pub const ALL: &'static [ErrorCategory] = &[
        Self::GenderAgreement,
        Self::NumberAgreement,
        Self::AuxEtreAvoir,
        Self::PastParticipleAgreement,
        Self::TenseImparfaitVsPc,
        Self::TenseFutureConditional,
        Self::SubjunctiveTrigger,
        Self::PronounPlacement,
        Self::PronounYEn,
        Self::RelativePronoun,
        Self::PrepositionVerb,
        Self::PrepositionPlace,
        Self::ArticlePartitive,
        Self::NegationStructure,
        Self::WordOrder,
        Self::FalseFriend,
        Self::CollocationUnnatural,
        Self::RegisterMismatch,
        Self::SpokenContractionMissed,
        Self::LiaisonElision,
        Self::ListeningSegmentation,
        Self::LexicalGap,
        Self::VerbConjugation,
        Self::PronunciationClarity,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GenderAgreement => "gender_agreement",
            Self::NumberAgreement => "number_agreement",
            Self::AuxEtreAvoir => "aux_etre_avoir",
            Self::PastParticipleAgreement => "past_participle_agreement",
            Self::TenseImparfaitVsPc => "tense_imparfait_vs_pc",
            Self::TenseFutureConditional => "tense_future_conditional",
            Self::SubjunctiveTrigger => "subjunctive_trigger",
            Self::PronounPlacement => "pronoun_placement",
            Self::PronounYEn => "pronoun_y_en",
            Self::RelativePronoun => "relative_pronoun",
            Self::PrepositionVerb => "preposition_verb",
            Self::PrepositionPlace => "preposition_place",
            Self::ArticlePartitive => "article_partitive",
            Self::NegationStructure => "negation_structure",
            Self::WordOrder => "word_order",
            Self::FalseFriend => "false_friend",
            Self::CollocationUnnatural => "collocation_unnatural",
            Self::RegisterMismatch => "register_mismatch",
            Self::SpokenContractionMissed => "spoken_contraction_missed",
            Self::LiaisonElision => "liaison_elision",
            Self::ListeningSegmentation => "listening_segmentation",
            Self::LexicalGap => "lexical_gap",
            Self::VerbConjugation => "verb_conjugation",
            Self::PronunciationClarity => "pronunciation_clarity",
        }
    }

    pub fn json_schema() -> Value {
        let values: Vec<&'static str> = Self::ALL.iter().map(|c| c.as_str()).collect();
        json!({
            "type": "string",
            "enum": values,
            "description": "Canonical French learner error taxonomy category"
        })
    }
}

impl fmt::Display for ErrorCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ErrorCategory {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .iter()
            .copied()
            .find(|c| c.as_str() == s)
            .ok_or_else(|| format!("unknown error category: {s}"))
    }
}
