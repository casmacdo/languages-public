use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::Serialize;
use std::collections::HashSet;

/// Instrumental adherence signal: consecutive days with at least one graded
/// retrieval attempt. Counts activity, never opens or passive page views.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RetrievalStreak {
    pub current_days: u32,
    pub best_days: u32,
    pub days_last_7: u32,
    pub last_day: Option<String>,
}

/// Soft weekly consistency target: 4 retrieval days in any rolling 7 days.
/// Distributed retrieval with slack; never a guilt/streak-loss target.
pub const WEEKLY_RETRIEVAL_DAYS_TARGET: u32 = 4;

/// True when at least one graded retrieval happened on the learner's local
/// plan day. This is adherence, not mastery evidence.
pub fn daily_retrieval_done(streak: &RetrievalStreak, today: &str) -> bool {
    streak.last_day.as_deref() == Some(today)
}

pub fn summarize_retrieval_streak(days: &[String], now: DateTime<Utc>) -> RetrievalStreak {
    let mut dates: HashSet<NaiveDate> = days
        .iter()
        .filter_map(|day| NaiveDate::parse_from_str(day.trim(), "%Y-%m-%d").ok())
        .collect();
    let mut sorted: Vec<NaiveDate> = dates.drain().collect();
    sorted.sort_unstable();

    let today = now.date_naive();
    // Today's retrieval is not required yet; a streak through yesterday is alive.
    let active_through = if sorted.contains(&today) {
        Some(today)
    } else {
        today
            .checked_sub_signed(Duration::days(1))
            .filter(|yesterday| sorted.contains(yesterday))
    };
    let mut current_days = 0u32;
    if let Some(mut cursor) = active_through {
        while sorted.contains(&cursor) {
            current_days += 1;
            let Some(previous) = cursor.checked_sub_signed(Duration::days(1)) else {
                break;
            };
            cursor = previous;
        }
    }

    let mut best_days = 0u32;
    let mut run = 0u32;
    let mut previous: Option<NaiveDate> = None;
    for day in &sorted {
        run = if previous.is_some_and(|prev| *day == prev + Duration::days(1)) {
            run + 1
        } else {
            1
        };
        best_days = best_days.max(run);
        previous = Some(*day);
    }

    let start = today.checked_sub_signed(Duration::days(6)).unwrap_or(today);
    let days_last_7 = sorted
        .iter()
        .filter(|day| **day >= start && **day <= today)
        .count() as u32;
    let last_day = sorted.last().map(|day| day.format("%Y-%m-%d").to_string());

    RetrievalStreak {
        current_days,
        best_days,
        days_last_7,
        last_day,
    }
}
