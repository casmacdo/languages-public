use anyhow::{Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;
use tutor_core::models::WordTimestamp;
use tutor_core::practice::podcast_drill::build_podcast_listening_drill;

const REVIEW_SCHEMA: &str = "podcast_path_review_v1";

#[derive(Debug, Clone, Deserialize, Serialize)]
struct PathPod {
    id: String,
    transcript: String,
    #[serde(default)]
    word_timestamps_json: String,
    #[serde(default)]
    wpm: f64,
    #[serde(default)]
    ms: u64,
    #[serde(default)]
    dialect: String,
    #[serde(default)]
    r2_audio_key: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PathPodsEnvelope {
    results: Vec<PathPod>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum PathPodsInput {
    WrappedList(Vec<PathPodsEnvelope>),
    Wrapped(PathPodsEnvelope),
    Clips(Vec<PathPod>),
}

impl PathPodsInput {
    fn into_clips(self) -> Vec<PathPod> {
        match self {
            Self::WrappedList(list) => list.into_iter().flat_map(|e| e.results).collect(),
            Self::Wrapped(envelope) => envelope.results,
            Self::Clips(clips) => clips,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PathReviewCandidate {
    clip_id: String,
    transcript: String,
    dialect: String,
    wpm: f64,
    duration_ms: u64,
    r2_audio_key: Option<String>,
    already_in_path_index: bool,
    drill_valid: bool,
    target_word: Option<String>,
    before: Option<String>,
    after: Option<String>,
    hint: Option<String>,
    target_len: Option<usize>,
    target_ms: Option<[u64; 2]>,
    token_count: usize,
    word_ms_count: usize,
    word_ms_nonempty: bool,
    target_word_occurrences: usize,
    target_timestamp_matches: usize,
    target_word_unique: bool,
    target_word_valid: bool,
    valid: bool,
    reject_reasons: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct PathReviewReport {
    schema: &'static str,
    input: String,
    existing_sql: Option<String>,
    existing_clip_count: usize,
    clips_total: usize,
    clips_valid: usize,
    candidates: Vec<PathReviewCandidate>,
}

fn parse_path_pods(raw: &str) -> Result<Vec<PathPod>> {
    let value: serde_json::Value = serde_json::from_str(raw).context("invalid path-pods JSON")?;
    let parsed: PathPodsInput =
        serde_json::from_value(value).context("unexpected path-pods JSON shape")?;
    Ok(parsed.into_clips())
}

static EXISTING_CLIP_RE: OnceLock<Regex> = OnceLock::new();

pub fn parse_existing_path_clip_ids(sql: &str) -> BTreeSet<String> {
    let re = EXISTING_CLIP_RE.get_or_init(|| {
        Regex::new(r"(?is)INSERT\s+INTO\s+podcast_path_clips.*?WHERE\s+id\s*=\s*'([^']+)'")
            .expect("valid existing path SQL regex")
    });
    re.captures_iter(sql)
        .filter_map(|captures| captures.get(1).map(|m| m.as_str().to_string()))
        .collect()
}

fn count_target_matches<'a>(tokens: impl IntoIterator<Item = &'a str>, target: &str) -> usize {
    let target = target.to_lowercase();
    let mut count = 0;
    for token in tokens {
        if token
            .split(|c: char| !c.is_alphabetic() && c != '-')
            .any(|part| part.trim_matches('-').to_lowercase() == target)
        {
            count += 1;
        }
    }
    count
}

fn review_clip(clip: &PathPod, existing_ids: &BTreeSet<String>) -> PathReviewCandidate {
    let mut reject_reasons = Vec::new();
    let parsed_words = serde_json::from_str::<Vec<WordTimestamp>>(&clip.word_timestamps_json);
    let words = match &parsed_words {
        Ok(words) => words.as_slice(),
        Err(_) => {
            reject_reasons.push("invalid_word_timestamps_json".to_string());
            &[]
        }
    };

    let drill = build_podcast_listening_drill(&clip.id, &clip.transcript);
    let drill_valid = drill.is_some();
    if !drill_valid {
        reject_reasons.push("no_drill".to_string());
    }

    let token_count = drill.as_ref().map_or_else(
        || clip.transcript.split_whitespace().count(),
        |d| d.full_transcript.split_whitespace().count(),
    );
    let word_ms = drill.as_ref().map(|d| d.word_ms(words)).unwrap_or_default();
    let word_ms_count = word_ms.len();
    let word_ms_nonempty = word_ms_count > 0;
    let target_ms = drill.as_ref().and_then(|d| d.target_ms(words));

    let target_word_occurrences = drill.as_ref().map_or(0, |d| {
        count_target_matches(clip.transcript.split_whitespace(), &d.target_word)
    });
    let target_timestamp_matches = drill.as_ref().map_or(0, |d| {
        count_target_matches(words.iter().map(|w| w.word.as_str()), &d.target_word)
    });
    let target_word_unique = target_word_occurrences == 1 && target_timestamp_matches <= 1;
    let target_word_valid = drill.as_ref().is_some_and(|d| {
        !d.target_word.is_empty()
            && d.target_word.chars().all(|c| c.is_alphabetic())
            && format!("{}{}{}", d.before, d.target_word, d.after) == d.full_transcript
    });

    if drill.is_some() {
        if !target_word_valid {
            reject_reasons.push("target_word_invalid".to_string());
        }
        if !target_word_unique {
            reject_reasons.push("target_word_not_unique".to_string());
        }
        if !word_ms_nonempty {
            reject_reasons.push("word_ms_mismatch".to_string());
        }
        if target_ms.is_none() {
            reject_reasons.push("target_ms_unavailable".to_string());
        }
    }

    let (target_word, before, after, hint, target_len) =
        drill.as_ref().map_or((None, None, None, None, None), |d| {
            (
                Some(d.target_word.clone()),
                Some(d.before.clone()),
                Some(d.after.clone()),
                Some(d.hint.clone()),
                Some(d.target_len),
            )
        });

    PathReviewCandidate {
        clip_id: clip.id.clone(),
        transcript: clip.transcript.clone(),
        dialect: clip.dialect.clone(),
        wpm: clip.wpm,
        duration_ms: clip.ms,
        r2_audio_key: clip.r2_audio_key.clone(),
        already_in_path_index: existing_ids.contains(&clip.id),
        drill_valid,
        target_word,
        before,
        after,
        hint,
        target_len,
        target_ms,
        token_count,
        word_ms_count,
        word_ms_nonempty,
        target_word_occurrences,
        target_timestamp_matches,
        target_word_unique,
        target_word_valid,
        valid: reject_reasons.is_empty(),
        reject_reasons,
    }
}

pub fn run_path_review(input: &Path, existing_sql: Option<&Path>) -> Result<PathReviewReport> {
    let raw =
        fs::read_to_string(input).with_context(|| format!("failed to read {}", input.display()))?;
    let clips = parse_path_pods(&raw)?;
    let existing_ids = match existing_sql {
        Some(path) => {
            let sql = fs::read_to_string(path)
                .with_context(|| format!("failed to read {}", path.display()))?;
            parse_existing_path_clip_ids(&sql)
        }
        None => BTreeSet::new(),
    };
    let candidates: Vec<PathReviewCandidate> = clips
        .iter()
        .map(|clip| review_clip(clip, &existing_ids))
        .collect();
    let clips_valid = candidates.iter().filter(|c| c.valid).count();

    Ok(PathReviewReport {
        schema: REVIEW_SCHEMA,
        input: input.display().to_string(),
        existing_sql: existing_sql.map(|path| path.display().to_string()),
        existing_clip_count: existing_ids.len(),
        clips_total: clips.len(),
        clips_valid,
        candidates,
    })
}
