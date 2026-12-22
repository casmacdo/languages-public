use crate::fsrs::{
    map_flags_to_grade, review_card, BehavioralFlags, FsrsGrade, FsrsWeights, MemoryState,
    ReviewTransition, DEFAULT_DESIRED_RETENTION,
};
use crate::practice::grader::{grade_answer, GradeResult};
use crate::practice::{
    AccentPolicy, ContentOrigin, ExerciseKind, ExerciseStage, PracticeExercise, TaskType,
};
use crate::taxonomy::ErrorCategory;
use serde::{Deserialize, Serialize};

const FR_STOPWORDS: &[&str] = &[
    "alors", "apres", "après", "assez", "aussi", "autre", "autres", "avant", "avoir", "beaucoup",
    "cette", "chose", "comme", "dans", "depuis", "donc", "elles", "encore", "entre", "etait",
    "était", "etais", "étais", "etre", "être", "faire", "faites", "faut", "juste", "leurs", "mais",
    "meme", "même", "moins", "notre", "nous", "parce", "parmi", "passe", "passé", "pendant",
    "petit", "petite", "plus", "pour", "quand", "quelque", "quelques", "sans", "selon", "serait",
    "sont", "sous", "suis", "toujours", "tous", "tout", "toute", "toutes", "tres", "très", "trop",
    "votre", "vous", "vraiment", "voila", "voilà",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PodcastListeningDrill {
    pub clip_id: String,
    pub before: String,
    pub after: String,
    pub target_word: String,
    pub full_transcript: String,
    pub hint: String,
    pub target_len: usize,
}

impl PodcastListeningDrill {
    /// Positional ranges only. Never send the unmasked alignment with a question.
    pub fn word_ms(&self, words: &[crate::models::WordTimestamp]) -> Vec<[u64; 2]> {
        let tokens = self.full_transcript.split_whitespace();
        if !tokens.clone().eq(words.iter().map(|w| w.word.trim())) {
            return Vec::new();
        }
        words.iter().map(|w| [w.start_ms, w.end_ms]).collect()
    }

    pub fn meaning_cue(&self) -> Option<[&'static str; 2]> {
        match self.target_word.to_lowercase().as_str() {
            "remercier" if self.before.ends_with("tiens aussi à ") => Some([
                "The host wants to thank someone. After « je tiens à », use the infinitive.",
                "L’animateur exprime sa gratitude. Après « je tiens à », utilise l’infinitif.",
            ]),
            "commence" if self.before.ends_with("que je ") => Some([
                "The speaker asks if they should start. Listen for the verb after « je ».",
                "La personne demande si elle doit débuter. Écoute le verbe après « je ».",
            ]),
            "pourrait" => Some([
                "Listen for a form of pouvoir that expresses possibility.",
                "Cherche une forme de pouvoir qui exprime une possibilité.",
            ]),
            "épisode" => Some([
                "What do you call one instalment of a podcast?",
                "Comment appelle-t-on une émission dans une série de balados ?",
            ]),
            "surveille" => Some([
                "Listen for a verb meaning to keep an eye on something.",
                "Cherche un verbe qui signifie garder un œil sur quelque chose.",
            ]),
            "conducteur" => Some(["Who is behind the wheel?", "Qui est au volant ?"]),
            "numérique" => Some([
                "Listen for the term for digital technology.",
                "Cherche le terme qui désigne les technologies informatiques.",
            ]),
            _ => None,
        }
    }

    /// Return only clip-relative timing, never the unmasked words. Do not guess
    /// when the alignment is ambiguous or the transcript and audio disagree.
    pub fn target_ms(&self, words: &[crate::models::WordTimestamp]) -> Option<[u64; 2]> {
        let target = self.target_word.to_lowercase();
        let mut matches = words.iter().filter(|w| {
            w.word
                .split(|c: char| !c.is_alphabetic() && c != '-')
                .any(|part| part.trim_matches('-').to_lowercase() == target)
        });
        let word = matches.next()?;
        (matches.next().is_none() && word.end_ms > word.start_ms)
            .then_some([word.start_ms, word.end_ms])
    }
}

/// A placement ceiling for a one-word listening task, not a CEFR judgement
/// about the recording. Step down after difficulty on distinct clips.
pub fn listening_ceiling(
    band: crate::models::CefrBand,
    recent: &[bool],
) -> crate::models::CefrBand {
    use crate::models::CefrBand::{A1, A2};
    if band == A1 || (recent.len() >= 3 && recent.iter().filter(|&&ok| !ok).count() >= 2) {
        A1
    } else {
        A2
    }
}

fn is_french_letter(c: char) -> bool {
    c.is_alphabetic()
}

fn is_stopword(word: &str) -> bool {
    let low = word.to_lowercase();
    FR_STOPWORDS.contains(&low.as_str())
}

fn first_char_lower(s: &str) -> char {
    s.chars()
        .next()
        .and_then(|c| c.to_lowercase().next())
        .unwrap_or('?')
}

fn normalized_token(raw: &str) -> String {
    crate::practice::grader::strip_accents(raw)
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphabetic() || *c == '\'' || *c == '-')
        .collect()
}

fn matches_preferred_lexeme(token: &str, preferred: &str) -> bool {
    let token = normalized_token(token);
    let preferred = normalized_token(preferred);
    if token.is_empty() || preferred.is_empty() || preferred.contains(' ') {
        return false;
    }
    let min_len = token.len().min(preferred.len());
    if min_len >= 4 && (token == preferred || token.starts_with(&preferred)) {
        return true;
    }
    // Light French inflection fallback: parler/parle, annonce/annonces, travail/travaux.
    let stem = |s: &str| {
        let mut value = s.to_string();
        for suffix in ["aux", "eaux", "es", "s", "x", "er", "e", "ent"] {
            if value.len() > suffix.len() + 3 && value.ends_with(suffix) {
                value.truncate(value.len() - suffix.len());
                break;
            }
        }
        value
    };
    let a = stem(&token);
    let b = stem(&preferred);
    a.len() >= 4 && a == b
}

fn tokenize_text(trimmed: &str) -> Vec<(usize, usize, &str)> {
    let mut tokens: Vec<(usize, usize, &str)> = Vec::new();
    let mut start: Option<usize> = None;
    for (idx, ch) in trimmed.char_indices() {
        if is_french_letter(ch) || ch == '-' {
            if start.is_none() {
                start = Some(idx);
            }
        } else if let Some(s) = start.take() {
            let tok = trimmed[s..idx].trim_matches('-');
            if !tok.is_empty() {
                let adj_s =
                    s + (trimmed[s..idx].len() - trimmed[s..idx].trim_start_matches('-').len());
                tokens.push((adj_s, adj_s + tok.len(), tok));
            }
        }
    }
    if let Some(s) = start {
        let tok = trimmed[s..].trim_matches('-');
        if !tok.is_empty() {
            let adj_s = s + (trimmed[s..].len() - trimmed[s..].trim_start_matches('-').len());
            tokens.push((adj_s, adj_s + tok.len(), tok));
        }
    }
    tokens
}

fn build_cloze_drill(
    clip_id: &str,
    transcript: &str,
    preferred_lexemes: &[String],
) -> Option<PodcastListeningDrill> {
    let trimmed = transcript.trim();
    if trimmed.len() < 18 {
        return None;
    }
    let tokens = tokenize_text(trimmed);
    if tokens.len() < 5 {
        return None;
    }

    // Prefer content words in the interior of the clip (indices 1..len-1), >= 5 letters,
    // non-stopword, lowercase (avoids ambiguous proper nouns mid-sentence), and no hyphens.
    let mid = tokens.len() / 2;
    let mut counts = std::collections::HashMap::new();
    for (_, _, word) in &tokens {
        *counts.entry(word.to_lowercase()).or_insert(0) += 1;
    }
    let mut best: Option<(i32, usize, usize, &str)> = None;
    for (i, &(s, e, tok)) in tokens.iter().enumerate() {
        let char_len = tok.chars().count();
        if !(5..=16).contains(&char_len) || tok.contains('-') {
            continue;
        }
        if is_stopword(tok)
            || trimmed[e..].starts_with(['’', '\''])
            || counts[&tok.to_lowercase()] > 1
        {
            continue;
        }
        let first_upper = tok.chars().next().is_some_and(|c| c.is_uppercase());
        if first_upper && i > 0 {
            // Skip mid-sentence capitalized proper names
            continue;
        }
        let preferred_bonus = if preferred_lexemes
            .iter()
            .any(|lexeme| matches_preferred_lexeme(tok, lexeme))
        {
            10_000
        } else {
            0
        };
        let dist_mid = (i as i32 - mid as i32).abs();
        let len_bonus = (char_len.min(10) as i32) * 3;
        let interior_bonus = if i > 0 && i + 1 < tokens.len() { 10 } else { 0 };
        let score = preferred_bonus + 100 + len_bonus + interior_bonus - dist_mid * 4;
        if best.is_none_or(|(bs, _, _, _)| score > bs) {
            best = Some((score, s, e, tok));
        }
    }

    let (_, s, e, target) = best?;
    let before = trimmed[..s].to_string();
    let after = trimmed[e..].to_string();
    let target_len = target.chars().count();
    let first = first_char_lower(target);
    let hint = format!("Mot de {target_len} lettres commençant par « {first} ».");

    Some(PodcastListeningDrill {
        clip_id: clip_id.to_string(),
        before,
        after,
        target_word: target.to_string(),
        full_transcript: trimmed.to_string(),
        hint,
        target_len,
    })
}

/// Deterministically selects one clear content word from a verbatim human podcast transcript
/// and builds a cloze listening drill without ever inventing an external answer key.
pub fn build_podcast_listening_drill(
    clip_id: &str,
    transcript: &str,
) -> Option<PodcastListeningDrill> {
    build_cloze_drill(clip_id, transcript, &[])
}

/// Same deterministic cloze builder, preferring target words that overlap current
/// curriculum lexeme gaps when those words appear verbatim in the text.
pub fn build_podcast_listening_drill_with_targets(
    clip_id: &str,
    transcript: &str,
    preferred_lexemes: &[String],
) -> Option<PodcastListeningDrill> {
    build_cloze_drill(clip_id, transcript, preferred_lexemes)
}

/// Picks one verbatim prose line from a reading (skipping Markdown headings and tables)
/// so a reading can feed the same deterministic cloze/recall schedule as audio clips.
pub fn select_reading_recall_text(body: &str) -> Option<&str> {
    let mut best: Option<(usize, &str)> = None;
    for raw in body.lines() {
        let line = raw.trim();
        if line.len() < 18 || line.starts_with('#') || line.starts_with('|') {
            continue;
        }
        if line
            .chars()
            .all(|c| c == '-' || c == '=' || c == '_' || c.is_whitespace())
        {
            continue;
        }
        let words = line
            .split_whitespace()
            .filter(|word| word.chars().any(|c| c.is_alphabetic()))
            .count();
        if words < 5 {
            continue;
        }
        // Prefer a clean sentence; dialogue dashes are fine.
        let clean = line.trim_start_matches(['-', '–', '—', '•']).trim();
        if clean.len() < 18 {
            continue;
        }
        let score = clean.chars().filter(|c| c.is_alphabetic()).count();
        if best.is_none_or(|(best_score, _)| score > best_score) {
            best = Some((score, clean));
        }
    }
    best.map(|(_, text)| text)
}

pub fn build_reading_recall_drill(
    reading_id: &str,
    body_fr: &str,
    preferred_lexemes: &[String],
) -> Option<PodcastListeningDrill> {
    let excerpt = select_reading_recall_text(body_fr)?;
    build_cloze_drill(reading_id, excerpt, preferred_lexemes)
}

/// Grades a learner's answer against a verbatim podcast listening drill using the shared
/// deterministic Practice grader (supports both missing-word-only and full-sentence input).
pub fn grade_podcast_listening_answer(
    drill: &PodcastListeningDrill,
    user_input: &str,
) -> GradeResult {
    let ex = PracticeExercise {
        id: format!("pod_drill_{}", drill.clip_id),
        skill_id: "podcast_active_listening".to_string(),
        stage: ExerciseStage::GuidedTyping,
        kind: ExerciseKind::FillBlank,
        origin: ContentOrigin::Official,
        source_note: format!("Verbatim podcast clip {}", drill.clip_id),
        pattern_group: "podcast_cloze".to_string(),
        prompt: "Listen to the Québec clip and type the missing word (or full sentence).".into(),
        prompt_fr: None,
        sentence_before: Some(drill.before.clone()),
        sentence_after: Some(drill.after.clone()),
        cue: None,
        hint: Some(drill.hint.clone()),
        hint_fr: None,
        choices: vec![],
        accepted: vec![drill.target_word.clone()],
        quebec_accepted: vec![],
        accent_policy: AccentPolicy::LenientMinor,
        diagnostics: vec![],
        default_error_category: ErrorCategory::ListeningSegmentation,
        calendar_id: None,
        open_criteria: vec![],
        model_answer: None,
        model_answer_origin: None,
        prompt_audio: None,
        answer_audio: None,
        task_type: Some(TaskType::ShortTypedRecall),
        variant_id: None,
        feature_tag: Some("podcast_listening".to_string()),
        required_register: None,
        required_time_forms: vec![],
        target_markers: vec![],
    };
    grade_answer(&ex, user_input, None)
}

pub fn schedule_drill(
    result: &GradeResult,
    hinted: bool,
    previous: Option<&ReviewTransition>,
    now: chrono::DateTime<chrono::Utc>,
) -> (FsrsGrade, ReviewTransition) {
    schedule_drill_with_fsrs(
        result,
        hinted,
        previous,
        DEFAULT_DESIRED_RETENTION,
        &FsrsWeights::default(),
        now,
    )
}

pub fn schedule_drill_with_fsrs(
    result: &GradeResult,
    hinted: bool,
    previous: Option<&ReviewTransition>,
    desired_retention: f64,
    weights: &FsrsWeights,
    now: chrono::DateTime<chrono::Utc>,
) -> (FsrsGrade, ReviewTransition) {
    let grade = map_flags_to_grade(&BehavioralFlags {
        recalled: result.passed,
        needed_hint: hinted,
        primed_in_prompt: false,
        error_severity: result.error_severity,
        fast_fluent: false,
    });
    let memory = previous.map(|p| MemoryState {
        stability: p.stability,
        difficulty: p.difficulty,
        state: p.state,
        reps: p.reps,
        lapses: p.lapses,
    });
    let days = previous.map_or(0.0, |p| {
        (now - p.last_review_at).num_seconds().max(0) as f64 / 86400.0
    });
    (
        grade,
        review_card(
            memory.as_ref(),
            grade,
            days,
            desired_retention,
            weights,
            now,
        ),
    )
}

/// Schedules a content-recall card in practice_memory after reading/clip completion.
/// The first retrieval is spaced (FSRS Good interval, ~2 days by default).
pub fn schedule_initial_content_recall(
    now: chrono::DateTime<chrono::Utc>,
    desired_retention: f64,
    weights: &FsrsWeights,
) -> ReviewTransition {
    review_card(None, FsrsGrade::Good, 0.0, desired_retention, weights, now)
}

/// Updates a content-recall card from stored practice_memory state and records the
/// delayed-first flag when the prior exposure was at least 24 hours earlier.
pub fn schedule_content_recall(
    result: &GradeResult,
    hinted: bool,
    previous: Option<(&MemoryState, Option<chrono::DateTime<chrono::Utc>>)>,
    desired_retention: f64,
    weights: &FsrsWeights,
    now: chrono::DateTime<chrono::Utc>,
) -> (FsrsGrade, ReviewTransition, bool) {
    let grade = map_flags_to_grade(&BehavioralFlags {
        recalled: result.passed,
        needed_hint: hinted,
        primed_in_prompt: false,
        error_severity: result.error_severity,
        fast_fluent: false,
    });
    let last_at = previous.and_then(|(_, last)| last);
    let days = last_at.map_or(0.0, |last| {
        (now - last).num_seconds().max(0) as f64 / 86_400.0
    });
    let memory = previous.map(|(mem, _)| mem);
    let transition = review_card(memory, grade, days, desired_retention, weights, now);
    let is_delayed_first = last_at.is_some_and(|last| (now - last).num_seconds() >= 86_400);
    (grade, transition, is_delayed_first)
}
