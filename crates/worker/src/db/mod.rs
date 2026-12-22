use crate::practice::PracticePresentation;
use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use tutor_core::fsrs::{CardState, ErrorSeverity, ReviewTransition};
use tutor_core::models::{
    CefrBand, ClipItemLink, CommunicativeRubric, ContentGap, CurriculumIngestBatch, CurriculumNode,
    DailyPlanRecord, DeterministicCheckKind, ErrorLogEntry, ExternalMediaLog, FsrsReviewLog,
    IngestClipInput, IngestStateResponse, Item, ItemType, LearnerProfile, MediaClip, MediaSource,
    MissedPhrase, Modality, OralScheduleState, ParseReviewEntry, PodcastFeed, Provenance, Register,
    Session, SessionStatus, SpeakingAttempt, SpeakingSprintRound, TaskAttempt, TaskItem,
    TaskSequence, TurnLog, UserProgress, VerifiedModelAnswer,
};
use tutor_core::planner::PlannerInput;
use tutor_core::practice::{presentation_audio_assets, PracticeExercise};
use tutor_core::provenance::{validate_human_provenance, validate_or_build_gap};
use tutor_core::taxonomy::{
    Authorship, CspsLevel, CurriculumRegister, DistributionScope, ErrorCategory, QcLevel,
    ScoringMode, SkillModality, TrackMode,
};
use wasm_bindgen::JsValue;
use worker::{D1Database, D1PreparedStatement, Error, Result};

const BATCH_CHUNK_SIZE: usize = 45;

pub fn js_str(s: &str) -> JsValue {
    JsValue::from_str(s)
}

pub fn js_opt_str(s: Option<&str>) -> JsValue {
    match s {
        Some(v) => JsValue::from_str(v),
        None => JsValue::NULL,
    }
}

pub fn js_i64(n: i64) -> JsValue {
    JsValue::from_f64(n as f64)
}

pub fn js_u64(n: u64) -> JsValue {
    JsValue::from_f64(n as f64)
}

pub fn js_opt_i64(n: Option<i64>) -> JsValue {
    match n {
        Some(v) => JsValue::from_f64(v as f64),
        None => JsValue::NULL,
    }
}

pub fn js_f64(n: f64) -> JsValue {
    JsValue::from_f64(n)
}

pub fn js_bool(b: bool) -> JsValue {
    JsValue::from_f64(if b { 1.0 } else { 0.0 })
}

pub async fn run_batched(db: &D1Database, stmts: Vec<D1PreparedStatement>) -> Result<()> {
    for chunk in stmts.chunks(BATCH_CHUNK_SIZE) {
        if !chunk.is_empty() {
            db.batch(chunk.to_vec()).await?;
        }
    }
    Ok(())
}

pub fn parse_rfc3339(s: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| Error::RustError(format!("invalid timestamp '{s}': {e}")))
}

pub fn parse_opt_rfc3339(s: Option<String>) -> Result<Option<DateTime<Utc>>> {
    s.as_deref().map(parse_rfc3339).transpose()
}

mod content_path;
mod curriculum;
mod media_oauth;
mod practice;
mod profile_plan;

pub use content_path::*;
pub use curriculum::*;
pub use media_oauth::*;
pub use practice::*;
pub use profile_plan::*;
