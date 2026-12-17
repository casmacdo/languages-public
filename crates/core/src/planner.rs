use crate::fsrs::{retrievability, CardState, FsrsWeights};
use crate::models::{
    CefrBand, ClipItemLink, ContentGap, CurriculumNode, ErrorLogEntry, Item, LearnerProfile,
    MediaClip, MediaSource, MissedPhrase, Modality, OralScheduleState, Register, SpeakingAttempt,
    TaskSequence, TurnLog, UserProgress,
};
use crate::taxonomy::{ErrorCategory, QcLevel, SkillModality, TrackMode};
use chrono::{DateTime, Datelike, Duration, Utc, Weekday};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub const MAX_SESSION_ITEMS: usize = 12;
pub const MAX_BACKLOG_DRIP_PER_SESSION: usize = 2;
pub const SOFT_GATE_READINESS_THRESHOLD: f64 = 0.80;

#[derive(Debug, Clone)]
pub struct PlannerInput {
    pub profile: LearnerProfile,
    pub items: Vec<Item>,
    pub progress: Vec<UserProgress>,
    pub recent_turn_logs: Vec<TurnLog>,
    pub recent_error_logs: Vec<ErrorLogEntry>,
    pub clips: Vec<MediaClip>,
    pub clip_items: Vec<ClipItemLink>,
    pub sources: Vec<MediaSource>,
    pub now: DateTime<Utc>,
    pub minutes_override: Option<u32>,
    pub focus_override: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlannedReviewItem {
    pub item_id: String,
    pub modality: Modality,
    pub french: String,
    pub spoken_form: Option<String>,
    pub english: String,
    pub register: Register,
    pub cefr_band: CefrBand,
    pub state: CardState,
    pub stability: f64,
    pub retrievability: f64,
    pub recent_context_snippets: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeakSpotExample {
    pub prompt: String,
    pub user_answer: String,
    pub correction: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedWeakSpot {
    pub category: ErrorCategory,
    pub count_30d: usize,
    pub recent_examples: Vec<WeakSpotExample>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedFrontierItem {
    pub item_id: String,
    pub french: String,
    pub spoken_form: Option<String>,
    pub english: String,
    pub register: Register,
    pub cefr_band: CefrBand,
    pub grammar_cluster: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlannedClip {
    pub clip_id: String,
    pub source_title: String,
    pub dialect: String,
    pub transcript: String,
    pub wpm: f64,
    pub known_ratio: f64,
    pub target_item_ids: Vec<String>,
    pub score: f64,
    pub audio_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanStats {
    pub total_due_available: usize,
    pub selected_due: usize,
    pub selected_weak_spots: usize,
    pub selected_frontier: usize,
    pub selected_clips: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DailyPlan {
    pub plan_date: String,
    pub target_minutes: u32,
    pub focus: Option<String>,
    pub target_dialect: String,
    pub cefr_estimate: CefrBand,
    pub due_reviews: Vec<PlannedReviewItem>,
    pub weak_spots: Vec<PlannedWeakSpot>,
    pub frontier_items: Vec<PlannedFrontierItem>,
    pub recommended_clips: Vec<PlannedClip>,
    pub tutor_instructions: String,
    pub stats: PlanStats,
}

pub fn build_daily_plan(input: &PlannerInput) -> DailyPlan {
    let weights = FsrsWeights::from_json_opt(input.profile.fsrs_weights_json.as_deref());
    let minutes = input
        .minutes_override
        .unwrap_or(input.profile.daily_minutes)
        .clamp(5, 120);
    let total_budget = ((minutes / 2) as usize).clamp(2, MAX_SESSION_ITEMS);
    let focus_lower = input
        .focus_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);

    let item_map: HashMap<&str, &Item> = input.items.iter().map(|i| (i.id.as_str(), i)).collect();

    // Collect up to last 2 non-empty context snippets per item_id (newest first)
    let mut snippets_by_item: HashMap<&str, Vec<String>> = HashMap::new();
    let mut sorted_turns: Vec<&TurnLog> = input.recent_turn_logs.iter().collect();
    sorted_turns.sort_by_key(|a| std::cmp::Reverse(a.created_at));
    for t in sorted_turns {
        if let Some(snippet) = t.context_snippet.as_deref().map(str::trim) {
            if !snippet.is_empty() {
                let entry = snippets_by_item.entry(t.item_id.as_str()).or_default();
                if entry.len() < 2 && !entry.iter().any(|s| s == snippet) {
                    entry.push(snippet.to_string());
                }
            }
        }
    }

    // 1. Chronic weak spots (~20%): top 1-2 error categories in last 30 days
    let cutoff_30d = input.now - Duration::days(30);
    let mut errors_by_cat: HashMap<ErrorCategory, Vec<&ErrorLogEntry>> = HashMap::new();
    for err in &input.recent_error_logs {
        if err.created_at >= cutoff_30d {
            errors_by_cat.entry(err.category).or_default().push(err);
        }
    }
    let mut weak_spots: Vec<PlannedWeakSpot> = errors_by_cat
        .into_iter()
        .map(|(cat, mut entries)| {
            entries.sort_by_key(|a| std::cmp::Reverse(a.created_at));
            let count_30d = entries.len();
            let recent_examples = entries
                .into_iter()
                .take(2)
                .map(|e| WeakSpotExample {
                    prompt: e.prompt.clone(),
                    user_answer: e.user_answer.clone(),
                    correction: e.correction.clone(),
                    created_at: e.created_at,
                })
                .collect();
            PlannedWeakSpot {
                category: cat,
                count_30d,
                recent_examples,
            }
        })
        .collect();
    weak_spots.sort_by(|a, b| {
        b.count_30d
            .cmp(&a.count_30d)
            .then_with(|| {
                let a_latest = a.recent_examples.first().map(|e| e.created_at);
                let b_latest = b.recent_examples.first().map(|e| e.created_at);
                b_latest.cmp(&a_latest)
            })
            .then_with(|| a.category.cmp(&b.category))
    });
    weak_spots.truncate(2);

    // 2. Budget split: ~60% due reviews, ~20% frontier (1-2 items), never exceeding total_budget
    let weak_slot_reserve = weak_spots.len().min(2);
    let frontier_quota = ((total_budget as f64) * 0.20).round().clamp(1.0, 2.0) as usize;
    let due_quota = ((total_budget as f64) * 0.60)
        .round()
        .max(1.0)
        .min(total_budget.saturating_sub(frontier_quota) as f64) as usize;

    // Gather due progress items
    struct DueCandidate<'a> {
        progress: &'a UserProgress,
        item: &'a Item,
        r: f64,
        tier: u8,
        focus_match: bool,
    }

    let mut due_candidates: Vec<DueCandidate<'_>> = Vec::new();
    let mut all_due_item_ids: HashSet<&str> = HashSet::new();
    let mut progress_by_item: HashMap<&str, Vec<&UserProgress>> = HashMap::new();

    for p in &input.progress {
        progress_by_item
            .entry(p.item_id.as_str())
            .or_default()
            .push(p);
        let is_due = p.next_review_at.is_some_and(|due_at| due_at <= input.now);
        if !is_due {
            continue;
        }
        let Some(item) = item_map.get(p.item_id.as_str()).copied() else {
            continue;
        };
        all_due_item_ids.insert(item.id.as_str());
        let elapsed_days = p
            .last_review_at
            .map(|lr| (input.now - lr).num_seconds().max(0) as f64 / 86_400.0)
            .unwrap_or(0.0);
        let r = retrievability(elapsed_days, p.stability, &weights);
        // Tier 0: optimal forgetting zone [0.75, 0.90]
        // Tier 1: recently due / learning (R > 0.90)
        // Tier 2: deeply forgotten backlog (R < 0.75) -> drip-fed
        let tier = if (0.75..=0.90).contains(&r) {
            0
        } else if r > 0.90 {
            1
        } else {
            2
        };
        let focus_match = matches_focus(item, Some(p.modality), focus_lower.as_deref());
        due_candidates.push(DueCandidate {
            progress: p,
            item,
            r,
            tier,
            focus_match,
        });
    }

    let total_due_available = due_candidates.len();
    due_candidates.sort_by(|a, b| {
        b.focus_match
            .cmp(&a.focus_match)
            .then_with(|| a.tier.cmp(&b.tier))
            .then_with(|| match a.tier {
                // Inside optimal forgetting zone: lowest R (closest to 0.75) first
                0 => a.r.total_cmp(&b.r),
                // Recently due: lowest R first
                1 => a.r.total_cmp(&b.r),
                // Deeply forgotten backlog: highest R first (easiest to rescue)
                _ => b.r.total_cmp(&a.r),
            })
            .then_with(|| a.item.id.cmp(&b.item.id))
    });

    // Reserve capacity; if weak spots empty, due reviews can use remaining budget up to total_budget - frontier_quota
    let effective_due_cap = due_quota
        .max(total_budget.saturating_sub(frontier_quota + weak_slot_reserve))
        .min(total_budget);

    let mut due_reviews: Vec<PlannedReviewItem> = Vec::new();
    let mut backlog_drip_count = 0usize;
    for cand in due_candidates {
        if due_reviews.len() >= effective_due_cap {
            break;
        }
        if cand.tier == 2 {
            if backlog_drip_count >= MAX_BACKLOG_DRIP_PER_SESSION {
                continue;
            }
            backlog_drip_count += 1;
        }
        let snippets = snippets_by_item
            .get(cand.item.id.as_str())
            .cloned()
            .unwrap_or_default();
        due_reviews.push(PlannedReviewItem {
            item_id: cand.item.id.clone(),
            modality: cand.progress.modality,
            french: cand.item.french.clone(),
            spoken_form: cand.item.spoken_form.clone(),
            english: cand.item.english.clone(),
            register: cand.item.register,
            cefr_band: cand.item.cefr_band,
            state: cand.progress.state,
            stability: cand.progress.stability,
            retrievability: cand.r,
            recent_context_snippets: snippets,
        });
    }

    // 3. Frontier (i+1): 1-2 new items unlocked via soft readiness gates
    let unlocked_bands = compute_unlocked_bands(
        &input.profile,
        &item_map,
        &input.progress,
        &weights,
        input.now,
    );
    let started_item_ids: HashSet<&str> =
        input.progress.iter().map(|p| p.item_id.as_str()).collect();

    let mut frontier_candidates: Vec<&Item> = input
        .items
        .iter()
        .filter(|item| {
            !started_item_ids.contains(item.id.as_str()) && unlocked_bands.contains(&item.cefr_band)
        })
        .collect();

    let prefers_quebec = input.profile.target_dialect.eq_ignore_ascii_case("fr-QC");
    frontier_candidates.sort_by(|a, b| {
        let a_focus = matches_focus(a, None, focus_lower.as_deref());
        let b_focus = matches_focus(b, None, focus_lower.as_deref());
        let a_qc = prefers_quebec && matches!(a.register, Register::Quebec | Register::Spoken);
        let b_qc = prefers_quebec && matches!(b.register, Register::Quebec | Register::Spoken);
        b_focus
            .cmp(&a_focus)
            .then_with(|| b_qc.cmp(&a_qc))
            .then_with(|| a.cefr_band.cmp(&b.cefr_band))
            .then_with(|| {
                a.frequency_rank
                    .unwrap_or(i64::MAX)
                    .cmp(&b.frequency_rank.unwrap_or(i64::MAX))
            })
            .then_with(|| a.id.cmp(&b.id))
    });

    let remaining_for_frontier = total_budget
        .saturating_sub(due_reviews.len())
        .min(frontier_quota);
    let frontier_items: Vec<PlannedFrontierItem> = frontier_candidates
        .into_iter()
        .take(remaining_for_frontier)
        .map(|item| PlannedFrontierItem {
            item_id: item.id.clone(),
            french: item.french.clone(),
            spoken_form: item.spoken_form.clone(),
            english: item.english.clone(),
            register: item.register,
            cefr_band: item.cefr_band,
            grammar_cluster: item.grammar_cluster.clone(),
        })
        .collect();

    // 4. Matched Podcast Clips (1-2 clips)
    let source_map: HashMap<&str, &MediaSource> =
        input.sources.iter().map(|s| (s.id.as_str(), s)).collect();
    let mut items_by_clip: HashMap<&str, Vec<&str>> = HashMap::new();
    for link in &input.clip_items {
        items_by_clip
            .entry(link.clip_id.as_str())
            .or_default()
            .push(link.item_id.as_str());
    }

    let weak_cat_strings: HashSet<&str> = weak_spots.iter().map(|w| w.category.as_str()).collect();

    let mut scored_clips: Vec<PlannedClip> = input
        .clips
        .iter()
        .map(|clip| {
            let linked = items_by_clip
                .get(clip.id.as_str())
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let mut known_count = 0usize;
            let mut has_due_target = false;
            let mut has_weak_target = false;
            let mut target_is_mature = false;
            let mut target_is_learning = false;

            for &item_id in linked {
                if all_due_item_ids.contains(item_id) {
                    has_due_target = true;
                }
                if let Some(item) = item_map.get(item_id) {
                    if let Some(cluster) = item.grammar_cluster.as_deref() {
                        if weak_cat_strings
                            .iter()
                            .any(|c| cluster.contains(c) || c.contains(cluster))
                        {
                            has_weak_target = true;
                        }
                    }
                }
                if let Some(progs) = progress_by_item.get(item_id) {
                    let listening_prog = progs
                        .iter()
                        .copied()
                        .find(|p| p.modality == Modality::Listening)
                        .or_else(|| progs.first().copied());
                    if let Some(p) = listening_prog {
                        let elapsed = p
                            .last_review_at
                            .map(|lr| (input.now - lr).num_seconds().max(0) as f64 / 86_400.0)
                            .unwrap_or(0.0);
                        let r = retrievability(elapsed, p.stability, &weights);
                        if r >= 0.70 || (p.reps > 0 && p.stability >= 2.0) {
                            known_count += 1;
                        }
                        if p.stability >= 14.0 {
                            target_is_mature = true;
                        } else {
                            target_is_learning = true;
                        }
                    } else {
                        target_is_learning = true;
                    }
                } else {
                    target_is_learning = true;
                }
            }

            let known_ratio = if linked.is_empty() {
                0.0
            } else {
                known_count as f64 / linked.len() as f64
            };

            let mut score = 0.0;
            // Ideal i+1 comprehension window: 85-95% known
            if (0.85..=0.95).contains(&known_ratio) {
                score += 50.0;
            } else if (0.70..=1.0).contains(&known_ratio) {
                score += 25.0;
            } else if !linked.is_empty() {
                score += known_ratio * 15.0 + (linked.len().min(6) as f64);
            }

            if has_due_target {
                score += 25.0;
            }
            if has_weak_target {
                score += 15.0;
            }

            // WPM preference: 110-145 WPM for learning items; 150+ WPM for mature listening reviews
            if target_is_mature && !target_is_learning {
                if clip.wpm >= 150.0 {
                    score += 20.0;
                } else if clip.wpm >= 130.0 {
                    score += 8.0;
                }
            } else if (110.0..=145.0).contains(&clip.wpm) {
                score += 20.0;
            } else {
                let dist = (clip.wpm - 127.5).abs();
                score += (12.0 - dist * 0.15).max(0.0);
            }

            // Freshness bonus
            score += 10.0 / (1.0 + clip.play_count as f64);

            let source = source_map.get(clip.source_id.as_str()).copied();
            let source_title = source
                .map(|s| s.title.clone())
                .unwrap_or_else(|| "Podcast".to_string());
            let dialect = source
                .map(|s| s.dialect.clone())
                .unwrap_or_else(|| input.profile.target_dialect.clone());
            if dialect.eq_ignore_ascii_case(&input.profile.target_dialect) {
                score += 5.0;
            }

            PlannedClip {
                clip_id: clip.id.clone(),
                source_title,
                dialect,
                transcript: clip.transcript.clone(),
                wpm: clip.wpm,
                known_ratio,
                target_item_ids: linked.iter().map(|s| (*s).to_string()).collect(),
                score,
                audio_url: format!("/api/player/audio/{}", clip.id),
            }
        })
        .collect();

    scored_clips.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.clip_id.cmp(&b.clip_id))
    });
    scored_clips.truncate(2);

    let tutor_instructions = build_tutor_instructions(
        &input.profile,
        minutes,
        input.focus_override.as_deref(),
        &scored_clips,
    );

    let stats = PlanStats {
        total_due_available,
        selected_due: due_reviews.len(),
        selected_weak_spots: weak_spots.len(),
        selected_frontier: frontier_items.len(),
        selected_clips: scored_clips.len(),
    };

    DailyPlan {
        plan_date: input.now.format("%Y-%m-%d").to_string(),
        target_minutes: minutes,
        focus: input.focus_override.clone(),
        target_dialect: input.profile.target_dialect.clone(),
        cefr_estimate: input.profile.cefr_estimate,
        due_reviews,
        weak_spots,
        frontier_items,
        recommended_clips: scored_clips,
        tutor_instructions,
        stats,
    }
}

fn matches_focus(item: &Item, modality: Option<Modality>, focus_lower: Option<&str>) -> bool {
    let Some(focus) = focus_lower else {
        return false;
    };
    if let Some(m) = modality {
        if m.as_str() == focus {
            return true;
        }
    }
    item.grammar_cluster
        .as_deref()
        .is_some_and(|c| c.to_lowercase().contains(focus))
        || item.register.as_str() == focus
        || item.french.to_lowercase().contains(focus)
        || item.english.to_lowercase().contains(focus)
}

fn compute_unlocked_bands(
    profile: &LearnerProfile,
    item_map: &HashMap<&str, &Item>,
    progress: &[UserProgress],
    weights: &FsrsWeights,
    now: DateTime<Utc>,
) -> HashSet<CefrBand> {
    let mut unlocked: HashSet<CefrBand> = HashSet::new();
    for &band in CefrBand::ALL {
        if band <= profile.cefr_estimate {
            unlocked.insert(band);
        }
    }

    let mut r_by_band: HashMap<CefrBand, Vec<f64>> = HashMap::new();
    for p in progress {
        if p.reps == 0 {
            continue;
        }
        let Some(item) = item_map.get(p.item_id.as_str()) else {
            continue;
        };
        let elapsed = p
            .last_review_at
            .map(|lr| (now - lr).num_seconds().max(0) as f64 / 86_400.0)
            .unwrap_or(0.0);
        let r = retrievability(elapsed, p.stability, weights);
        r_by_band.entry(item.cefr_band).or_default().push(r);
    }

    // Unlock the next CEFR band when active items in the previous band have mean R >= 0.80
    for &band in CefrBand::ALL {
        if unlocked.contains(&band) {
            continue;
        }
        if let Some(prev) = band.prev() {
            if let Some(vals) = r_by_band.get(&prev) {
                if vals.len() >= 3 {
                    let mean_r = vals.iter().sum::<f64>() / vals.len() as f64;
                    if mean_r >= SOFT_GATE_READINESS_THRESHOLD {
                        unlocked.insert(band);
                    }
                }
            }
        }
    }

    unlocked
}

fn build_tutor_instructions(
    profile: &LearnerProfile,
    minutes: u32,
    focus: Option<&str>,
    clips: &[PlannedClip],
) -> String {
    let clip_hint = if let Some(first) = clips.first() {
        format!(
            "Riff naturally on today's podcast clip from '{}' ({:.0} WPM): \"{}\".",
            first.source_title, first.wpm, first.transcript
        )
    } else {
        format!(
            "Weave practice around learner topics: {}.",
            profile.topics.join(", ")
        )
    };
    let focus_hint = focus
        .map(|f| format!(" Session focus override: {f}."))
        .unwrap_or_default();

    format!(
        "Speak French in {} ({}) for this ~{} min session.{} Avoid English unless the learner asks twice. \
         Drill spoken_form contractions alongside standard French. Avoid repeating recent_context_snippets. \
         Call log_turn incrementally every 2-3 exchanges using objective behavioral flags (never send FSRS grades or raw SQL). \
         {} Call end_session when wrapping up.",
        profile.target_dialect,
        profile.cefr_estimate,
        minutes,
        focus_hint,
        clip_hint
    )
}

// --- Chunk-First Dual Scheduler (A1-C2 QC 1-12) ---

/// Day 0 baseline prompt verbatim from the 2-week Montréal trial specification.
pub const DAY0_BASELINE_PROMPT_FR: &str =
    "On devait courir mercredi, mais je finis tard. On fait quoi ?";

/// Short-interval expanding offsets (in days) for blocked-to-interleaved oral practice:
/// Day 0/1 blocked -> +2d -> +4d -> +7d interleaved recall.
pub const ORAL_INTERVAL_DAYS: [i64; 4] = [1, 2, 4, 7];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChunkKind {
    FranciumOralBlocked,
    FranciumOralInterleaved,
    MissedPhraseFsrs,
    TwoWeekTrialStep,
    AuthenticMediaRhetoric,
    ContentGapAlert,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedChunk {
    pub id: String,
    pub kind: ChunkKind,
    pub title: String,
    pub subtitle: String,
    pub qc_level: QcLevel,
    pub cefr_band: CefrBand,
    pub estimated_minutes: u32,
    pub sequence_id: Option<String>,
    pub missed_phrase_id: Option<String>,
    pub scenario_overlay_en: Option<String>,
    pub external_url: Option<String>,
    pub interleaved_with: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChunkDailyPlan {
    pub plan_date: String,
    pub active_qc_level: QcLevel,
    pub active_cefr_band: CefrBand,
    pub track_mode: TrackMode,
    pub chunks: Vec<PlannedChunk>,
    pub content_gaps: Vec<ContentGap>,
    pub band_completed_sequences: usize,
    pub band_total_sequences: usize,
}

#[derive(Debug, Clone)]
pub struct ChunkPlannerInput {
    pub profile: LearnerProfile,
    pub nodes: Vec<CurriculumNode>,
    pub sequences: Vec<TaskSequence>,
    pub missed_phrases: Vec<MissedPhrase>,
    pub oral_schedule: Vec<OralScheduleState>,
    pub speaking_attempts: Vec<SpeakingAttempt>,
    pub now: DateTime<Utc>,
}

/// Advances a blocked-to-interleaved oral schedule state after a practice session.
pub fn advance_oral_schedule(
    sequence_id: &str,
    qc_level: QcLevel,
    current: Option<&OralScheduleState>,
    now: DateTime<Utc>,
) -> OralScheduleState {
    let next_stage = current.map(|s| (s.stage + 1).min(3)).unwrap_or(1);
    let interval_days = ORAL_INTERVAL_DAYS[next_stage as usize];
    OralScheduleState {
        sequence_id: sequence_id.to_string(),
        qc_level,
        stage: next_stage,
        last_practiced_at: Some(now),
        next_due_at: now + Duration::days(interval_days),
        reps: current.map(|s| s.reps.saturating_add(1)).unwrap_or(1),
    }
}

/// Builds 1-3 focused 5-15 minute chunks filtered to `profile.active_qc_level`.
pub fn build_chunk_plan(input: &ChunkPlannerInput) -> ChunkDailyPlan {
    let active_qc = input.profile.active_qc_level;
    let active_cefr = active_qc.cefr_band();
    let budget = input.profile.daily_chunk_budget.clamp(1, 3) as usize;
    let mut chunks = Vec::new();
    let mut content_gaps = Vec::new();

    let band_sequences: Vec<&TaskSequence> = input
        .sequences
        .iter()
        .filter(|s| s.qc_level == active_qc)
        .collect();
    let schedule_by_seq: HashMap<&str, &OralScheduleState> = input
        .oral_schedule
        .iter()
        .map(|st| (st.sequence_id.as_str(), st))
        .collect();
    let band_completed_sequences = band_sequences
        .iter()
        .filter(|s| {
            schedule_by_seq
                .get(s.id.as_str())
                .is_some_and(|st| st.reps > 0)
        })
        .count();

    // 1. Two-Week Montréal Trial Preset (day-of-week & baseline cadence)
    if input.profile.track_mode == TrackMode::TwoWeekTrial {
        let has_baseline = input
            .speaking_attempts
            .iter()
            .any(|a| a.sprint_round == crate::models::SpeakingSprintRound::BaselineDay0);
        if !has_baseline && chunks.len() < budget {
            chunks.push(PlannedChunk {
                id: "trial_day0_baseline".into(),
                kind: ChunkKind::TwoWeekTrialStep,
                title: "Day 0 Baseline (2 min)".into(),
                subtitle: format!("Unscripted prompt: « {} »", DAY0_BASELINE_PROMPT_FR),
                qc_level: active_qc,
                cefr_band: active_cefr,
                estimated_minutes: 5,
                sequence_id: None,
                missed_phrase_id: None,
                scenario_overlay_en: Some(
                    "Record a 2-minute unscripted voice note responding to this scheduling conflict."
                        .into(),
                ),
                external_url: None,
                interleaved_with: vec![],
            });
        }

        if chunks.len() < budget {
            match input.now.weekday() {
                Weekday::Thu => {
                    chunks.push(PlannedChunk {
                        id: "trial_thu_mauril_parici".into(),
                        kind: ChunkKind::TwoWeekTrialStep,
                        title: "Thursday Double-Listen + 2 Phrases (15 min)".into(),
                        subtitle: "Mauril / Par ici double-listen + harvest 2 verbatim phrases".into(),
                        qc_level: active_qc,
                        cefr_band: active_cefr,
                        estimated_minutes: 15,
                        sequence_id: None,
                        missed_phrase_id: None,
                        scenario_overlay_en: Some(
                            "Listen once blind, once with transcript/subtitles, then capture 2 verbatim chunks into Margin Mode."
                                .into(),
                        ),
                        external_url: Some("https://mauril.ca/en/".into()),
                        interleaved_with: vec![],
                    });
                }
                Weekday::Fri => {
                    chunks.push(PlannedChunk {
                        id: "trial_fri_tutor_diff".into(),
                        kind: ChunkKind::TwoWeekTrialStep,
                        title: "Weekly Speaking Review & Notes (15 min)".into(),
                        subtitle: "Export self-transcripts, hesitations, and missed phrases".into(),
                        qc_level: active_qc,
                        cefr_band: active_cefr,
                        estimated_minutes: 15,
                        sequence_id: None,
                        missed_phrase_id: None,
                        scenario_overlay_en: Some(
                            "Review your 60s self-transcriptions and export your 1-page speaking notes."
                                .into(),
                        ),
                        external_url: None,
                        interleaved_with: vec![],
                    });
                }
                Weekday::Sat | Weekday::Sun | Weekday::Mon | Weekday::Tue => {
                    chunks.push(PlannedChunk {
                        id: "trial_weekend_preshift".into(),
                        kind: ChunkKind::TwoWeekTrialStep,
                        title: "Pre-Shift Review + 30s Unscripted (10 min)".into(),
                        subtitle: "2 due missed phrases + 1 unscripted 30s speaking sprint".into(),
                        qc_level: active_qc,
                        cefr_band: active_cefr,
                        estimated_minutes: 10,
                        sequence_id: None,
                        missed_phrase_id: None,
                        scenario_overlay_en: Some(
                            "Tap 2 due phrases in Margin Mode, then record a 30s unscripted voice note."
                                .into(),
                        ),
                        external_url: None,
                        interleaved_with: vec![],
                    });
                }
                Weekday::Wed => {}
            }
        }
    }

    // 2. Standard expanding FSRS track for due missed_phrases in active QC band
    let mut due_phrases: Vec<&MissedPhrase> = input
        .missed_phrases
        .iter()
        .filter(|p| p.qc_level == active_qc && p.next_review_at.is_none_or(|due| due <= input.now))
        .collect();
    due_phrases.sort_by(|a, b| {
        a.next_review_at
            .cmp(&b.next_review_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    if let Some(first_due) = due_phrases.first() {
        if chunks.len() < budget {
            chunks.push(PlannedChunk {
                id: format!("margin_{}", first_due.id),
                kind: ChunkKind::MissedPhraseFsrs,
                title: format!("Margin Mode: {} due chunk(s)", due_phrases.len().min(5)),
                subtitle: format!(
                    "« {} » — {}",
                    first_due.french_phrase, first_due.english_gloss
                ),
                qc_level: active_qc,
                cefr_band: active_cefr,
                estimated_minutes: 5,
                sequence_id: None,
                missed_phrase_id: Some(first_due.id.clone()),
                scenario_overlay_en: None,
                external_url: None,
                interleaved_with: vec![],
            });
        }
    }

    // 3. Blocked-to-interleaved oral track (Francium QC 1-10 or C1-C2 rhetoric)
    if chunks.len() < budget {
        // First look for due interleaved recalls (reps > 0 and next_due_at <= now)
        let mut due_interleaved: Vec<(&TaskSequence, &OralScheduleState)> = band_sequences
            .iter()
            .filter_map(|&seq| {
                schedule_by_seq
                    .get(seq.id.as_str())
                    .copied()
                    .filter(|st| st.reps > 0 && st.next_due_at <= input.now)
                    .map(|st| (seq, st))
            })
            .collect();
        due_interleaved.sort_by_key(|(_, st)| st.next_due_at);

        if let Some((seq, st)) = due_interleaved.first() {
            let contrasts: Vec<String> = band_sequences
                .iter()
                .filter(|other| other.id != seq.id)
                .take(2)
                .map(|other| format!("{} ({})", other.title, other.register))
                .collect();
            chunks.push(PlannedChunk {
                id: format!("interleaved_{}", seq.id),
                kind: ChunkKind::FranciumOralInterleaved,
                title: format!("Interleaved Recall (Stage {}): {}", st.stage, seq.title),
                subtitle: "Mix prior sequences and contrast tu/vous or apology/rescheduling".into(),
                qc_level: active_qc,
                cefr_band: active_cefr,
                estimated_minutes: 15,
                sequence_id: Some(seq.id.clone()),
                missed_phrase_id: None,
                scenario_overlay_en: seq.scenario_overlay_en.clone(),
                external_url: seq.activity_pdf_url.clone(),
                interleaved_with: contrasts,
            });
        } else if let Some(next_blocked) = band_sequences
            .iter()
            .find(|seq| !schedule_by_seq.contains_key(seq.id.as_str()))
        {
            chunks.push(PlannedChunk {
                id: format!("blocked_{}", next_blocked.id),
                kind: ChunkKind::FranciumOralBlocked,
                title: format!("Blocked Oral Sprint: {}", next_blocked.title),
                subtitle: "90s unscripted -> 60s Guide review -> 60s -> 45s".into(),
                qc_level: active_qc,
                cefr_band: active_cefr,
                estimated_minutes: 15,
                sequence_id: Some(next_blocked.id.clone()),
                missed_phrase_id: None,
                scenario_overlay_en: next_blocked.scenario_overlay_en.clone(),
                external_url: next_blocked.activity_pdf_url.clone(),
                interleaved_with: vec![],
            });
        }
    }

    // 4. C1-C2 (QC 9-12) authentic media & rhetoric track
    if chunks.len() < budget
        && matches!(
            active_qc,
            QcLevel::Qc9 | QcLevel::Qc10 | QcLevel::Qc11 | QcLevel::Qc12
        )
    {
        if let Some(node) = input.nodes.iter().find(|n| {
            n.qc_level == active_qc
                && (n.track_source.contains("c1_c2") || n.track_source.contains("csps"))
        }) {
            chunks.push(PlannedChunk {
                id: format!("rhetoric_{}", node.id),
                kind: ChunkKind::AuthenticMediaRhetoric,
                title: node.title.clone(),
                subtitle: node.summary.clone(),
                qc_level: active_qc,
                cefr_band: active_cefr,
                estimated_minutes: 15,
                sequence_id: None,
                missed_phrase_id: None,
                scenario_overlay_en: Some(
                    "Listen/read unadapted Québec source, deliver a 3-min structured exposé, then self-transcribe 60s."
                        .into(),
                ),
                external_url: node.provenance.source_url.clone(),
                interleaved_with: vec![],
            });
        }
    }

    // 5. Explicit ContentGap if no human-authored sequences exist for active QC level
    if band_sequences.is_empty() && !matches!(active_qc, QcLevel::Qc11 | QcLevel::Qc12) {
        let gap = ContentGap {
            id: format!("gap_band_{}", active_qc.as_str()),
            missing_competency: format!(
                "Human-authored task sequence for {}",
                active_qc.display_label()
            ),
            qc_level: active_qc,
            skill_modality: SkillModality::PO,
            suggested_human_source: "Run `languages francium sync` or `languages import par-ici`"
                .into(),
            reason: format!(
                "No task_sequences found in corpus for {}",
                active_qc.display_label()
            ),
            resolved: false,
            created_at: input.now,
        };
        chunks.push(PlannedChunk {
            id: gap.id.clone(),
            kind: ChunkKind::ContentGapAlert,
            title: format!("Content Gap: {}", active_qc.display_label()),
            subtitle: gap.suggested_human_source.clone(),
            qc_level: active_qc,
            cefr_band: active_cefr,
            estimated_minutes: 5,
            sequence_id: None,
            missed_phrase_id: None,
            scenario_overlay_en: None,
            external_url: None,
            interleaved_with: vec![],
        });
        content_gaps.push(gap);
    }

    chunks.truncate(budget);

    ChunkDailyPlan {
        plan_date: input.now.format("%Y-%m-%d").to_string(),
        active_qc_level: active_qc,
        active_cefr_band: active_cefr,
        track_mode: input.profile.track_mode,
        chunks,
        content_gaps,
        band_completed_sequences,
        band_total_sequences: band_sequences.len(),
    }
}

/// Renders a 1-page Markdown "Friday Tutor Diff Sheet" from speaking self-transcripts,
/// hesitation notes, verbatim missed phrases, and open content gaps.
pub fn render_tutor_diff_markdown(
    active_qc: QcLevel,
    attempts: &[SpeakingAttempt],
    phrases: &[MissedPhrase],
    gaps: &[ContentGap],
    generated_at: DateTime<Utc>,
) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "# Speaking Notes & Progress Summary — {}\nGenerated: {}\n\n",
        active_qc.display_label(),
        generated_at.format("%Y-%m-%d %H:%M UTC")
    ));

    out.push_str("## 1. Self-Transcriptions & Hesitations\n");
    if attempts.is_empty() {
        out.push_str("- _No speaking attempts recorded yet._\n");
    } else {
        for a in attempts.iter().take(6) {
            out.push_str(&format!(
                "- **{}** ({}, {:.0}s, rubric {}/4): {}\n",
                a.sprint_round.as_str(),
                a.qc_level.display_label(),
                a.duration_secs,
                a.rubric.score(),
                a.self_transcript
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("_no self-transcript_")
            ));
            if let Some(hes) = a
                .hesitation_notes
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            {
                out.push_str(&format!("  - Hesitations: {hes}\n"));
            }
        }
    }

    out.push_str("\n## 2. Verbatim Missed Phrases (Human-Attributed)\n");
    if phrases.is_empty() {
        out.push_str("- _No missed phrases captured yet._\n");
    } else {
        for p in phrases.iter().take(12) {
            out.push_str(&format!(
                "- **{}** — {} _(source: {})_\n",
                p.french_phrase, p.english_gloss, p.provenance.source_ref
            ));
        }
    }

    if !gaps.is_empty() {
        out.push_str("\n## 3. Open Content Gaps\n");
        for g in gaps.iter().filter(|g| !g.resolved).take(5) {
            out.push_str(&format!(
                "- [{} / {}] {} — {}\n",
                g.qc_level.display_label(),
                g.skill_modality,
                g.missing_competency,
                g.suggested_human_source
            ));
        }
    }

    out
}
