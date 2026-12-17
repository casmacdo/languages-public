use crate::models::{ContentGap, Provenance};
use crate::taxonomy::{Authorship, QcLevel, SkillModality};
use chrono::{DateTime, Utc};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProvenanceError {
    EmptyTargetText,
    DisallowedAuthorship(Authorship),
    ExpectedEnglishOverlayAuthorship(Authorship),
    MissingSourceRef,
    MissingLicense,
    MissingAttribution,
    AiOriginMarkerDetected(String),
}

impl fmt::Display for ProvenanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyTargetText => f.write_str("target-language French text must not be empty"),
            Self::DisallowedAuthorship(a) => write!(
                f,
                "disallowed authorship '{a}' for French content: only external_human or tutor_verified are permitted"
            ),
            Self::ExpectedEnglishOverlayAuthorship(a) => write!(
                f,
                "expected task_prompt_en authorship for English scenario overlay, got '{a}'"
            ),
            Self::MissingSourceRef => f.write_str("provenance.source_ref must not be empty"),
            Self::MissingLicense => f.write_str("provenance.license must not be empty"),
            Self::MissingAttribution => f.write_str("provenance.attribution must not be empty"),
            Self::AiOriginMarkerDetected(tok) => write!(
                f,
                "provenance metadata contains disallowed AI-origin marker '{tok}'"
            ),
        }
    }
}

impl std::error::Error for ProvenanceError {}

const AI_ORIGIN_MARKERS: &[&str] = &[
    "ai-generated",
    "ai_generated",
    "llm",
    "synthetic",
    "chatgpt",
    "gpt-4",
    "gpt-3",
    "claude-generated",
    "gemini-generated",
    "machine-generated",
];

fn contains_ai_marker(s: &str) -> Option<&'static str> {
    let lower = s.to_ascii_lowercase();
    for &marker in AI_ORIGIN_MARKERS {
        if lower.contains(marker) {
            return Some(marker);
        }
    }
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    ["ai", "gpt", "claude", "gemini", "llm"]
        .iter()
        .copied()
        .find(|exact| words.contains(exact))
}

/// Hard provenance gate for every target-language French string persisted in the system.
/// Only `Authorship::ExternalHuman` and `Authorship::TutorVerified` with non-empty source_ref,
/// license, and attribution are permitted.
pub fn validate_human_provenance(
    french_text: &str,
    provenance: &Provenance,
) -> Result<(), ProvenanceError> {
    if french_text.trim().is_empty() {
        return Err(ProvenanceError::EmptyTargetText);
    }
    if !matches!(
        provenance.authorship,
        Authorship::ExternalHuman | Authorship::TutorVerified
    ) {
        return Err(ProvenanceError::DisallowedAuthorship(provenance.authorship));
    }
    if provenance.source_ref.trim().is_empty() {
        return Err(ProvenanceError::MissingSourceRef);
    }
    if provenance.license.trim().is_empty() {
        return Err(ProvenanceError::MissingLicense);
    }
    if provenance.attribution.trim().is_empty() {
        return Err(ProvenanceError::MissingAttribution);
    }
    for field in [
        provenance.source_ref.as_str(),
        provenance.license.as_str(),
        provenance.attribution.as_str(),
        provenance.source_url.as_deref().unwrap_or(""),
    ] {
        if let Some(marker) = contains_ai_marker(field) {
            return Err(ProvenanceError::AiOriginMarkerDetected(marker.to_string()));
        }
    }
    Ok(())
}

/// Validates provenance and emits a structured `ContentGap` whenever human-authored French
/// is missing or unattributed.
#[allow(clippy::too_many_arguments, clippy::result_large_err)]
pub fn validate_or_build_gap(
    french_text: &str,
    provenance: &Provenance,
    gap_id: impl Into<String>,
    missing_competency: impl Into<String>,
    qc_level: QcLevel,
    skill_modality: SkillModality,
    suggested_human_source: impl Into<String>,
    now: DateTime<Utc>,
) -> Result<(), (ProvenanceError, ContentGap)> {
    match validate_human_provenance(french_text, provenance) {
        Ok(()) => Ok(()),
        Err(err) => {
            let gap = ContentGap {
                id: gap_id.into(),
                missing_competency: missing_competency.into(),
                qc_level,
                skill_modality,
                suggested_human_source: suggested_human_source.into(),
                reason: err.to_string(),
                resolved: false,
                created_at: now,
            };
            Err((err, gap))
        }
    }
}

/// Validates English-only Montréal scenario overlays (`Authorship::TaskPromptEn`).
pub fn validate_english_overlay(
    overlay_en: &str,
    provenance: &Provenance,
) -> Result<(), ProvenanceError> {
    if overlay_en.trim().is_empty() {
        return Err(ProvenanceError::EmptyTargetText);
    }
    if provenance.authorship != Authorship::TaskPromptEn {
        return Err(ProvenanceError::ExpectedEnglishOverlayAuthorship(
            provenance.authorship,
        ));
    }
    if provenance.source_ref.trim().is_empty() {
        return Err(ProvenanceError::MissingSourceRef);
    }
    Ok(())
}
