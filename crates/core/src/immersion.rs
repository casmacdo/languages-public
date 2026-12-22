//! Pure French listening & immersion aggregation plus deterministic Spotify
//! episode/track filtering (single source of truth in `tutor_core`).

use crate::models::ExternalMediaLog;
use crate::taxonomy::QcLevel;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpotifyConnectionState {
    NotConfigured,
    Disconnected,
    Connected,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SpotifyStatusSnapshot {
    pub configured: bool,
    pub connected: bool,
    pub account_label: Option<String>,
    pub last_sync_at: Option<String>,
    pub tracked_show_count: usize,
}

impl SpotifyStatusSnapshot {
    pub fn state(&self) -> SpotifyConnectionState {
        if !self.configured {
            SpotifyConnectionState::NotConfigured
        } else if self.connected {
            SpotifyConnectionState::Connected
        } else {
            SpotifyConnectionState::Disconnected
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImmersionPlatformTotal {
    pub platform: String,
    pub minutes_7d: u32,
    pub total_minutes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImmersionRecentEntry {
    pub id: String,
    pub platform: String,
    pub title: String,
    pub minutes_spent: u32,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImmersionSummary {
    pub today_minutes: u32,
    pub last_7_days_minutes: u32,
    pub total_minutes: u32,
    pub sessions_7d: usize,
    pub by_platform: Vec<ImmersionPlatformTotal>,
    pub recent_entries: Vec<ImmersionRecentEntry>,
    pub spotify_state: SpotifyConnectionState,
    pub spotify_account_label: Option<String>,
    pub spotify_last_sync_at: Option<String>,
    pub spotify_tracked_show_count: usize,
}

pub fn summarize_immersion(
    logs: &[ExternalMediaLog],
    now: DateTime<Utc>,
    spotify: &SpotifyStatusSnapshot,
) -> ImmersionSummary {
    let today_start = now - Duration::hours(24);
    let week_start = now - Duration::days(7);

    let mut today_minutes = 0u32;
    let mut last_7_days_minutes = 0u32;
    let mut total_minutes = 0u32;
    let mut sessions_7d = 0usize;
    let mut platforms: BTreeMap<String, (u32, u32)> = BTreeMap::new();

    for log in logs {
        let mins = log.minutes_spent;
        total_minutes = total_minutes.saturating_add(mins);
        let entry = platforms
            .entry(log.platform.trim().to_string())
            .or_insert((0, 0));
        entry.1 = entry.1.saturating_add(mins);
        if log.created_at >= week_start {
            last_7_days_minutes = last_7_days_minutes.saturating_add(mins);
            sessions_7d += 1;
            entry.0 = entry.0.saturating_add(mins);
        }
        if log.created_at >= today_start {
            today_minutes = today_minutes.saturating_add(mins);
        }
    }

    let mut by_platform: Vec<ImmersionPlatformTotal> = platforms
        .into_iter()
        .map(
            |(platform, (minutes_7d, total_minutes))| ImmersionPlatformTotal {
                platform,
                minutes_7d,
                total_minutes,
            },
        )
        .collect();
    by_platform.sort_by_key(|p| std::cmp::Reverse(p.minutes_7d));

    let mut recent: Vec<&ExternalMediaLog> = logs.iter().collect();
    recent.sort_by_key(|l| std::cmp::Reverse(l.created_at));
    let recent_entries: Vec<ImmersionRecentEntry> = recent
        .into_iter()
        .take(5)
        .map(|l| ImmersionRecentEntry {
            id: l.id.clone(),
            platform: l.platform.clone(),
            title: l.title.clone(),
            minutes_spent: l.minutes_spent,
            created_at: l.created_at,
        })
        .collect();

    ImmersionSummary {
        today_minutes,
        last_7_days_minutes,
        total_minutes,
        sessions_7d,
        by_platform,
        recent_entries,
        spotify_state: spotify.state(),
        spotify_account_label: spotify.account_label.clone(),
        spotify_last_sync_at: spotify.last_sync_at.clone(),
        spotify_tracked_show_count: spotify.tracked_show_count,
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpotifyPlayItem {
    pub spotify_id: String,
    pub kind: String,
    pub show_or_artist: String,
    pub title: String,
    pub url: String,
    pub languages: Vec<String>,
    pub listened_ms: u64,
    pub played_at: DateTime<Utc>,
}

/// Convert French-language Spotify episodes/tracks into deduplicated
/// `ExternalMediaLog` rows with stable idempotent IDs (`med_sp_<kind>_<id>`).
pub fn filter_french_spotify_plays(
    items: &[SpotifyPlayItem],
    tracked_show_ids: &HashSet<String>,
    active_qc_level: QcLevel,
) -> Vec<ExternalMediaLog> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for item in items {
        let is_french_lang = item
            .languages
            .iter()
            .any(|l| l.to_lowercase().starts_with("fr"));
        let is_tracked = tracked_show_ids.contains(&item.spotify_id);
        if !is_french_lang && !is_tracked {
            continue;
        }
        let minutes = ((item.listened_ms + 30_000) / 60_000) as u32;
        if minutes == 0 {
            continue;
        }
        let clean_id: String = item
            .spotify_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .take(40)
            .collect();
        if clean_id.is_empty() {
            continue;
        }
        let id = format!("med_sp_{}_{}", item.kind, clean_id);
        if !seen.insert(id.clone()) {
            continue;
        }
        let label = if item.show_or_artist.trim().is_empty() {
            item.title.trim().to_string()
        } else {
            format!("{} — {}", item.show_or_artist.trim(), item.title.trim())
        };
        out.push(ExternalMediaLog {
            id,
            platform: "Spotify".to_string(),
            title: label,
            url: item.url.clone(),
            qc_level: active_qc_level,
            csps_level: None,
            minutes_spent: minutes.min(360),
            double_listen_done: false,
            notes: Some(format!("spotify_sync:{}", item.kind)),
            created_at: item.played_at,
        });
    }
    out
}
