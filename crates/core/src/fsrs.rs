use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

pub const DEFAULT_FSRS6_WEIGHTS: [f64; 21] = [
    0.212, 1.2931, 2.3065, 8.2956, 6.4133, 0.8334, 3.0194, 0.001, 1.8722, 0.1666, 0.796, 1.4835,
    0.0614, 0.2629, 1.6483, 0.6014, 1.8729, 0.5425, 0.0912, 0.0658, 0.1542,
];

pub const DEFAULT_DESIRED_RETENTION: f64 = 0.90;
pub const MIN_STABILITY: f64 = 0.01;
pub const MAX_INTERVAL_DAYS: f64 = 36_500.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorSeverity {
    None,
    Minor,
    Major,
}

impl ErrorSeverity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Minor => "minor",
            Self::Major => "major",
        }
    }
}

impl fmt::Display for ErrorSeverity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ErrorSeverity {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "none" => Ok(Self::None),
            "minor" => Ok(Self::Minor),
            "major" => Ok(Self::Major),
            _ => Err(format!("invalid error_severity: {s}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[repr(u8)]
pub enum FsrsGrade {
    Again = 1,
    Hard = 2,
    Good = 3,
    Easy = 4,
}

impl FsrsGrade {
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::Again),
            2 => Some(Self::Hard),
            3 => Some(Self::Good),
            4 => Some(Self::Easy),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardState {
    New,
    Learning,
    Review,
    Relearning,
}

impl CardState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Learning => "learning",
            Self::Review => "review",
            Self::Relearning => "relearning",
        }
    }
}

impl fmt::Display for CardState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CardState {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "new" => Ok(Self::New),
            "learning" => Ok(Self::Learning),
            "review" => Ok(Self::Review),
            "relearning" => Ok(Self::Relearning),
            _ => Err(format!("invalid card state: {s}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BehavioralFlags {
    pub recalled: bool,
    pub needed_hint: bool,
    pub primed_in_prompt: bool,
    pub error_severity: ErrorSeverity,
    pub fast_fluent: bool,
}

/// Deterministic behavioral flag mapper:
/// - `!recalled || error_severity == Major` -> Again (1)
/// - `recalled && (needed_hint || primed_in_prompt || error_severity == Minor)` -> Hard (2)
/// - `recalled && !needed_hint && !primed_in_prompt && error_severity == None && !fast_fluent` -> Good (3)
/// - `recalled && !needed_hint && !primed_in_prompt && error_severity == None && fast_fluent` -> Easy (4)
pub fn map_flags_to_grade(flags: &BehavioralFlags) -> FsrsGrade {
    if !flags.recalled || flags.error_severity == ErrorSeverity::Major {
        FsrsGrade::Again
    } else if flags.needed_hint
        || flags.primed_in_prompt
        || flags.error_severity == ErrorSeverity::Minor
    {
        FsrsGrade::Hard
    } else if flags.fast_fluent {
        FsrsGrade::Easy
    } else {
        FsrsGrade::Good
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FsrsWeights(pub [f64; 21]);

impl Default for FsrsWeights {
    fn default() -> Self {
        Self(DEFAULT_FSRS6_WEIGHTS)
    }
}

impl FsrsWeights {
    pub fn from_json_opt(json: Option<&str>) -> Self {
        let Some(raw) = json else {
            return Self::default();
        };
        let Ok(vec) = serde_json::from_str::<Vec<f64>>(raw) else {
            return Self::default();
        };
        if !vec.iter().all(|v| v.is_finite()) {
            return Self::default();
        }
        if vec.len() == 21 {
            let mut arr = DEFAULT_FSRS6_WEIGHTS;
            arr.copy_from_slice(&vec);
            Self(arr)
        } else if vec.len() == 19 {
            let mut arr = DEFAULT_FSRS6_WEIGHTS;
            arr[..19].copy_from_slice(&vec);
            Self(arr)
        } else {
            Self::default()
        }
    }

    pub fn decay(&self) -> f64 {
        self.0[20].max(0.01)
    }

    pub fn factor(&self) -> f64 {
        0.9_f64.powf(-1.0 / self.decay()) - 1.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MemoryState {
    pub stability: f64,
    pub difficulty: f64,
    pub reps: u32,
    pub lapses: u32,
    pub state: CardState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReviewTransition {
    pub stability: f64,
    pub difficulty: f64,
    pub reps: u32,
    pub lapses: u32,
    pub state: CardState,
    pub retrievability_before: f64,
    pub interval_days: f64,
    pub last_review_at: DateTime<Utc>,
    pub next_review_at: DateTime<Utc>,
}

/// FSRS-6 power-law forgetting curve:
/// R(t, S) = (1 + factor * t / S)^(-w20), where factor = 0.9^(-1/w20) - 1.
pub fn retrievability(elapsed_days: f64, stability: f64, weights: &FsrsWeights) -> f64 {
    if stability <= 0.0 || !stability.is_finite() {
        return 0.0;
    }
    let t = elapsed_days.max(0.0);
    let factor = weights.factor();
    let decay = weights.decay();
    (1.0 + factor * (t / stability))
        .powf(-decay)
        .clamp(0.0, 1.0)
}

/// Inverse of FSRS-6 forgetting curve for desired retention r.
pub fn next_interval(stability: f64, desired_retention: f64, weights: &FsrsWeights) -> f64 {
    let s = stability.max(MIN_STABILITY);
    let r = desired_retention.clamp(0.70, 0.99);
    let factor = weights.factor();
    let decay = weights.decay();
    let interval = (s / factor) * (r.powf(-1.0 / decay) - 1.0);
    interval.clamp(MIN_STABILITY, MAX_INTERVAL_DAYS)
}

pub fn init_stability(grade: FsrsGrade, weights: &FsrsWeights) -> f64 {
    let idx = (grade.as_u8() as usize) - 1;
    weights.0[idx].max(MIN_STABILITY)
}

pub fn init_difficulty(grade: FsrsGrade, weights: &FsrsWeights) -> f64 {
    let g = grade.as_u8() as f64;
    let w = &weights.0;
    (w[4] - (w[5] * (g - 1.0)).exp() + 1.0).clamp(1.0, 10.0)
}

pub fn next_difficulty(difficulty: f64, grade: FsrsGrade, weights: &FsrsWeights) -> f64 {
    let g = grade.as_u8() as f64;
    let w = &weights.0;
    let delta_d = -w[6] * (g - 3.0);
    let d_damped = difficulty + delta_d * ((10.0 - difficulty) / 9.0);
    let d0_easy = init_difficulty(FsrsGrade::Easy, weights);
    (w[7] * d0_easy + (1.0 - w[7]) * d_damped).clamp(1.0, 10.0)
}

pub fn short_term_stability(stability: f64, grade: FsrsGrade, weights: &FsrsWeights) -> f64 {
    let g = grade.as_u8() as f64;
    let s = stability.max(MIN_STABILITY);
    let w = &weights.0;
    let mut sinc = (w[17] * (g - 3.0 + w[18])).exp() * s.powf(-w[19]);
    if grade >= FsrsGrade::Good {
        sinc = sinc.max(1.0);
    }
    (s * sinc).max(MIN_STABILITY)
}

pub fn next_recall_stability(
    difficulty: f64,
    stability: f64,
    retrievability_val: f64,
    grade: FsrsGrade,
    weights: &FsrsWeights,
) -> f64 {
    let w = &weights.0;
    let s = stability.max(MIN_STABILITY);
    let d = difficulty.clamp(1.0, 10.0);
    let r = retrievability_val.clamp(0.0, 1.0);
    let hard_penalty = if grade == FsrsGrade::Hard { w[15] } else { 1.0 };
    let easy_bonus = if grade == FsrsGrade::Easy { w[16] } else { 1.0 };
    let s_inc = 1.0
        + w[8].exp()
            * (11.0 - d)
            * s.powf(-w[9])
            * ((w[10] * (1.0 - r)).exp() - 1.0)
            * hard_penalty
            * easy_bonus;
    (s * s_inc.max(1.0)).max(MIN_STABILITY)
}

pub fn next_forget_stability(
    difficulty: f64,
    stability: f64,
    retrievability_val: f64,
    weights: &FsrsWeights,
) -> f64 {
    let w = &weights.0;
    let s = stability.max(MIN_STABILITY);
    let d = difficulty.clamp(1.0, 10.0);
    let r = retrievability_val.clamp(0.0, 1.0);
    let s_f = w[11] * d.powf(-w[12]) * ((s + 1.0).powf(w[13]) - 1.0) * (w[14] * (1.0 - r)).exp();
    s_f.min(s).max(MIN_STABILITY)
}

pub fn review_card(
    current: Option<&MemoryState>,
    grade: FsrsGrade,
    elapsed_days: f64,
    desired_retention: f64,
    weights: &FsrsWeights,
    now: DateTime<Utc>,
) -> ReviewTransition {
    let is_new = current.is_none_or(|c| c.reps == 0 || c.state == CardState::New);
    let elapsed = elapsed_days.max(0.0);

    let (new_s, new_d, new_reps, new_lapses, new_state, r_before) = if is_new {
        let s0 = init_stability(grade, weights);
        let d0 = init_difficulty(grade, weights);
        let state = match grade {
            FsrsGrade::Again | FsrsGrade::Hard => CardState::Learning,
            FsrsGrade::Good | FsrsGrade::Easy => CardState::Review,
        };
        (s0, d0, 1, 0, state, 1.0)
    } else {
        let prev = current.expect("checked non-new above");
        let r = retrievability(elapsed, prev.stability, weights);
        let next_d = next_difficulty(prev.difficulty, grade, weights);
        let next_s = if elapsed < 1.0 {
            short_term_stability(prev.stability, grade, weights)
        } else if grade == FsrsGrade::Again {
            next_forget_stability(prev.difficulty, prev.stability, r, weights)
        } else {
            next_recall_stability(prev.difficulty, prev.stability, r, grade, weights)
        };
        let lapses = if grade == FsrsGrade::Again {
            prev.lapses.saturating_add(1)
        } else {
            prev.lapses
        };
        let state = if grade == FsrsGrade::Again {
            CardState::Relearning
        } else {
            CardState::Review
        };
        (
            next_s,
            next_d,
            prev.reps.saturating_add(1),
            lapses,
            state,
            r,
        )
    };

    let raw_interval = next_interval(new_s, desired_retention, weights);
    let interval_days = match (grade, new_state) {
        (FsrsGrade::Again, _) => raw_interval.clamp(1.0 / 144.0, 0.5),
        (_, CardState::Learning) => raw_interval.clamp(0.25, 3.0),
        _ => raw_interval.max(1.0),
    };
    let next_review_at = now + Duration::seconds((interval_days * 86_400.0).round() as i64);

    ReviewTransition {
        stability: new_s,
        difficulty: new_d,
        reps: new_reps,
        lapses: new_lapses,
        state: new_state,
        retrievability_before: r_before,
        interval_days,
        last_review_at: now,
        next_review_at,
    }
}
