use crate::client::IngestClient;
use anyhow::{bail, Result};
use chrono::{DateTime, Utc};
use fsrs::{ComputeParametersInput, FSRSItem, FSRSReview, FSRS};
use std::collections::BTreeMap;
use tracing::info;
use tutor_core::models::{FsrsReviewLog, Modality, TurnLog};

pub async fn run_optimize_fsrs(client: &IngestClient, min_reviews: usize) -> Result<bool> {
    let state = client.get_state().await?;
    let total_reviews = state.turn_logs.len() + state.practice_review_logs.len();
    if total_reviews < min_reviews {
        info!(
            "Found {total_reviews} reviews ({} turn logs + {} practice/content reviews; < {min_reviews} required for FSRS-6 optimization); skipping.",
            state.turn_logs.len(),
            state.practice_review_logs.len()
        );
        return Ok(false);
    }

    let mut train_set = build_fsrs_train_set(&state.turn_logs);
    train_set.extend(build_practice_fsrs_train_set(&state.practice_review_logs));
    if train_set.is_empty() {
        info!("No multi-review card histories available yet; skipping optimization.");
        return Ok(false);
    }

    info!(
        "Running native fsrs-rs parameter optimization on {} training items ({} total reviews)...",
        train_set.len(),
        total_reviews
    );

    let fsrs = FSRS::new(None)?;
    let optimized = fsrs.compute_parameters(ComputeParametersInput {
        train_set,
        enable_short_term: true,
        ..Default::default()
    })?;

    if optimized.len() != 21 || !optimized.iter().all(|w| w.is_finite()) {
        bail!(
            "fsrs-rs returned unexpected parameter vector (len={})",
            optimized.len()
        );
    }

    let weights_f64: Vec<f64> = optimized.into_iter().map(f64::from).collect();
    client.put_fsrs_weights(weights_f64).await?;
    info!("Uploaded 21 optimized FSRS-6 weights to D1 learner_profile.");
    Ok(true)
}

pub fn build_fsrs_train_set(turn_logs: &[TurnLog]) -> Vec<FSRSItem> {
    let mut grouped: BTreeMap<(&str, Modality), Vec<&TurnLog>> = BTreeMap::new();
    for log in turn_logs {
        grouped
            .entry((log.item_id.as_str(), log.modality))
            .or_default()
            .push(log);
    }

    let mut items = Vec::new();
    for (_key, mut logs) in grouped {
        logs.sort_by_key(|l| l.created_at);
        let mut accumulated: Vec<FSRSReview> = Vec::with_capacity(logs.len());
        for (idx, log) in logs.iter().enumerate() {
            let delta_t = if idx == 0 {
                0
            } else {
                log.elapsed_days.max(0.0).round() as u32
            };
            let rating = u32::from(log.computed_grade.clamp(1, 4));
            accumulated.push(FSRSReview { rating, delta_t });
            if accumulated.len() >= 2 {
                items.push(FSRSItem {
                    reviews: accumulated.clone(),
                });
            }
        }
    }
    items
}

pub fn build_practice_fsrs_train_set(logs: &[FsrsReviewLog]) -> Vec<FSRSItem> {
    let mut grouped: BTreeMap<&str, Vec<&FsrsReviewLog>> = BTreeMap::new();
    for log in logs {
        grouped.entry(log.card_key.as_str()).or_default().push(log);
    }

    let mut items = Vec::new();
    for (_key, mut card_logs) in grouped {
        card_logs.sort_by_key(|l| l.created_at);
        let mut accumulated: Vec<FSRSReview> = Vec::with_capacity(card_logs.len());
        let mut prev_at: Option<DateTime<Utc>> = None;
        for log in card_logs {
            let delta_t = prev_at.map_or(0, |prev| {
                ((log.created_at - prev).num_seconds().max(0) as f64 / 86_400.0).round() as u32
            });
            prev_at = Some(log.created_at);
            let rating = u32::from(log.computed_grade.clamp(1, 4));
            accumulated.push(FSRSReview { rating, delta_t });
            if accumulated.len() >= 2 {
                items.push(FSRSItem {
                    reviews: accumulated.clone(),
                });
            }
        }
    }
    items
}
