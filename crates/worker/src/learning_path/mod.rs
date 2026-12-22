use crate::db;
use crate::oauth;
use crate::practice::{compact_objective, has_recurring_listening_segmentation, learner_signals};
use crate::unauthorized;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use tutor_core::curriculum_graph::{evaluate_embedded_graph, EvaluatedGraph, ObjectiveKind};
use tutor_core::fsrs::{FsrsWeights, MemoryState};
use tutor_core::models::{LearnerProfile, MediaClip};
use tutor_core::practice::comprehension::{
    question_exercise_id, ComprehensionQuestion, COMPREHENSION_SKILL_ID,
};
use tutor_core::practice::curriculum::{find_exercise, find_skill};
use tutor_core::practice::engine::{ActivePracticeSet, PracticeMemoryRecord, SkillStatus};
use tutor_core::practice::path::{
    annotate_content_with_graph, best_sequence_for_skill, focus_lexeme_titles,
    link_sequences_to_skills, normalize_key, order_recall_queue, rank_listening_candidates,
    rank_next_actions, ContentTags, ListeningActionRef, ListeningCandidate, ListeningReason,
    NextActionInput, RecallKind, RecallQueueItem,
};
use tutor_core::practice::podcast_drill::{
    build_podcast_listening_drill_with_targets, build_reading_recall_drill,
    grade_podcast_listening_answer, schedule_content_recall, schedule_initial_content_recall,
    PodcastListeningDrill,
};
use tutor_core::practice::{PracticeCurriculum, PracticeSkill};
use worker::{D1Database, Request, Response, Result, RouteContext};

pub(crate) struct PathHomeInput<'a> {
    pub now: DateTime<Utc>,
    pub cur: &'a PracticeCurriculum,
    pub profile: &'a LearnerProfile,
    pub graph_eval: &'a EvaluatedGraph,
    pub state_map: &'a HashMap<String, db::PracticeSkillStateRow>,
    pub memory: &'a [PracticeMemoryRecord],
    pub active_set: Option<&'a ActivePracticeSet>,
    pub recurring_rows: &'a [serde_json::Value],
    pub current_skill_id: &'a str,
    pub all_skills_done: bool,
}

pub(crate) struct BuiltPath {
    pub json: Value,
    pub podcast_step: Option<Value>,
}

mod builder;
mod handlers;
mod helpers;

pub use builder::*;
pub use handlers::*;
pub(crate) use helpers::*;
