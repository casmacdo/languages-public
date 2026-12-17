mod client;
mod francium;
mod h5p;
mod optimizer;
mod par_ici;
mod pipeline;
mod podcast_path;
mod rss_sync;
mod seed;
mod upper_spine;

use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use clap::{Parser, Subcommand};
use client::IngestClient;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use tracing::info;
use tutor_core::models::{DailyPlanPutRequest, IngestStateResponse, Modality};
use tutor_core::planner::{build_daily_plan, PlannerInput};

#[derive(Parser, Debug)]
#[command(
    name = "french-cli",
    about = "Local compute & ingest CLI for Languages"
)]
struct Cli {
    /// Base URL of the Cloudflare Worker
    #[arg(long, env = "FRENCH_API_URL", default_value = "http://127.0.0.1:8787")]
    api_url: String,

    /// Bearer token for /api/ingest/*
    #[arg(long, env = "INGEST_API_KEY", default_value = "")]
    api_key: String,

    /// Local cache directory for downloaded audio, analysis JSON, and Opus clips
    #[arg(long, env = "FRENCH_CACHE_DIR", default_value = ".french-cache")]
    cache_dir: PathBuf,

    /// Path to ml/analyze.py
    #[arg(long, env = "ANALYZE_SCRIPT", default_value = "ml/analyze.py")]
    analyze_script: PathBuf,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Upload starter curriculum (~200 words/chunks + 35 grammar milestones), profile, and starter feeds
    Seed {
        /// Optional RSS URL override for Les marchés en mouvement (enables offline seeding)
        #[arg(long)]
        rss_url: Option<String>,
    },
    /// Poll enabled feeds, download unseen episodes, analyze, slice Opus clips, upload, stage-plan, and prune
    Sync {
        #[arg(long, default_value_t = 2)]
        max_episodes: usize,
        #[arg(long, default_value = "small")]
        model: String,
        #[arg(long, default_value_t = 8.5)]
        max_gb: f64,
        /// Optional cap on minutes analyzed from the start of long episodes (preserves exact clip timestamps)
        #[arg(long)]
        max_audio_minutes: Option<u64>,
    },
    /// Direct smoke-test command: process an RSS feed URL, audio URL, or local audio file
    ProcessUrl {
        url: String,
        #[arg(long, default_value = "fr-QC")]
        dialect: String,
        #[arg(long, default_value_t = 1)]
        max_episodes: usize,
        #[arg(long, default_value = "small")]
        model: String,
        #[arg(long, default_value_t = false)]
        no_upload: bool,
        /// Optional cap on minutes analyzed from the start of long episodes (preserves exact clip timestamps)
        #[arg(long)]
        max_audio_minutes: Option<u64>,
    },
    /// Fit FSRS-6 parameters locally via native fsrs-rs when review count >= threshold
    OptimizeFsrs {
        #[arg(long, default_value_t = 500)]
        min_reviews: usize,
    },
    /// Build and pre-stage today's and tomorrow's daily plans into D1
    StagePlan,
    /// Prune oldest unplayed/mature clips when R2 usage exceeds max_gb
    Prune {
        #[arg(long, default_value_t = 8.5)]
        max_gb: f64,
        #[arg(long, default_value_t = 60)]
        min_age_days: i64,
        #[arg(long, default_value_t = 30.0)]
        min_stability: f64,
    },
    /// Université de Montréal Francium (QC 1-10 / A1-C1) catalog & PDF sync
    Francium {
        #[command(subcommand)]
        action: FranciumAction,
    },
    /// Import purchased local Par ici materials into git-ignored storage
    Import {
        #[command(subcommand)]
        action: ImportAction,
    },
    /// License-checked H5P probe and import (e.g. Le Français Interactif)
    H5p {
        #[command(subcommand)]
        action: H5pAction,
    },
    /// Seed A1-C2 public spine (Par ici TOC, Mauril, Inspire 2, CSPS A/B/C, C1-C2 rhetoric)
    Curriculum {
        #[command(subcommand)]
        action: CurriculumAction,
    },
    /// Export 1-page Friday Tutor Diff Sheet from local Francium/speaking state
    TutorDiff {
        #[command(subcommand)]
        action: TutorDiffAction,
    },
    /// Deterministically review local podcast path candidates with core drill selection
    PodcastPathReview {
        /// Path-pods JSON export (Wrangler/D1 results shape or bare clip list)
        #[arg(long)]
        input: PathBuf,
        /// Existing reviewed path-index SQL whose clip IDs are flagged/excluded
        #[arg(long)]
        existing_sql: Option<PathBuf>,
    },
}

#[derive(Subcommand, Debug)]
enum FranciumAction {
    /// Fetch Francium Cartographie & all public Activity/Guide PDFs into data/francium/
    Sync {
        #[arg(long, default_value = "data/francium")]
        output_dir: PathBuf,
        #[arg(long, default_value = ".french-cache/francium-pdfs")]
        pdf_cache: PathBuf,
        #[arg(long, default_value_t = false)]
        upload: bool,
    },
}

#[derive(Subcommand, Debug)]
enum ImportAction {
    /// Import purchased Par ici PDFs/transcripts/audio from a local directory
    ParIci {
        #[arg(long, value_enum)]
        level: par_ici::ParIciLevel,
        #[arg(long)]
        dir: PathBuf,
        #[arg(long, default_value_t = false)]
        upload: bool,
    },
}

#[derive(Subcommand, Debug)]
enum H5pAction {
    /// Inspect license metadata and import CC-licensed fixed-answer H5P items
    ProbeAndImport {
        #[arg(long)]
        source: String,
        #[arg(long, default_value_t = false)]
        upload: bool,
    },
}

#[derive(Subcommand, Debug)]
enum CurriculumAction {
    /// Seed the A1-C2 public syllabus & link-and-log spine
    SeedSpine {
        #[arg(long, default_value = "data/curriculum_spine.json")]
        out: PathBuf,
        #[arg(long, default_value_t = false)]
        upload: bool,
    },
}

#[derive(Subcommand, Debug)]
enum TutorDiffAction {
    /// Export a 1-page Markdown Friday Tutor Diff Sheet
    Export {
        #[arg(long, default_value = "qc3")]
        qc_level: String,
        #[arg(long, default_value = "friday-tutor-diff.md")]
        out: PathBuf,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();
    let client = IngestClient::new(&cli.api_url, &cli.api_key)?;

    match cli.command {
        Commands::Seed { rss_url } => {
            let resolved_rss =
                seed::resolve_marches_rss_url(client.http(), rss_url.as_deref()).await;
            let payload = seed::build_seed_payload(resolved_rss.clone());
            let resp = client.post_seed(&payload).await?;
            info!(
                "Seeded {} items and {} feeds (Les marchés en mouvement RSS: {})",
                resp.items_upserted, resp.feeds_upserted, resolved_rss
            );
        }
        Commands::Sync {
            max_episodes,
            model,
            max_gb,
            max_audio_minutes,
        } => {
            let state = client.get_state().await?;
            let known: HashSet<String> = state.known_guids.iter().cloned().collect();
            let mut processed_total = 0usize;

            for feed in state.podcast_feeds.iter().filter(|f| f.enabled) {
                if processed_total >= max_episodes {
                    break;
                }
                let remaining = max_episodes - processed_total;
                info!("Polling feed '{}' ({})", feed.name, feed.rss_url);
                let discovered = rss_sync::fetch_rss_episodes(
                    client.http(),
                    &feed.rss_url,
                    Some(&feed.id),
                    &feed.dialect,
                )
                .await?;
                let unseen = rss_sync::filter_unseen_episodes(discovered, &known, remaining);
                info!(
                    "Feed '{}': {} unseen episodes to process (cap={})",
                    feed.name,
                    unseen.len(),
                    remaining
                );

                for ep in unseen {
                    let audio_path =
                        rss_sync::download_episode_audio(client.http(), &ep, &cli.cache_dir)
                            .await?;
                    let summary = pipeline::process_and_upload_episode(
                        Some(&client),
                        &ep,
                        &audio_path,
                        &state.items,
                        &cli.cache_dir,
                        &cli.analyze_script,
                        &model,
                        max_audio_minutes,
                    )
                    .await?;
                    info!(
                        "Processed '{}' (source={}, cache_hit={}, clips={}, links={})",
                        ep.title,
                        summary.source_id,
                        summary.cache_hit,
                        summary.clips_sliced,
                        summary.links_matched
                    );
                    processed_total += 1;
                }
            }

            run_stage_plan(&client).await?;
            run_prune(&client, max_gb, 60, 30.0).await?;
        }
        Commands::ProcessUrl {
            url,
            dialect,
            max_episodes,
            model,
            no_upload,
            max_audio_minutes,
        } => {
            let items = if no_upload {
                seed::build_seed_payload(seed::DEFAULT_MARCHES_RSS.to_string()).items
            } else {
                client.get_state().await?.items
            };
            let episodes =
                rss_sync::resolve_url_to_episodes(client.http(), &url, &dialect, max_episodes)
                    .await?;
            for ep in episodes {
                let audio_path =
                    rss_sync::download_episode_audio(client.http(), &ep, &cli.cache_dir).await?;
                let summary = pipeline::process_and_upload_episode(
                    if no_upload { None } else { Some(&client) },
                    &ep,
                    &audio_path,
                    &items,
                    &cli.cache_dir,
                    &cli.analyze_script,
                    &model,
                    max_audio_minutes,
                )
                .await?;
                info!(
                    "process-url completed '{}' (source={}, cache_hit={}, clips={}, links={})",
                    ep.title,
                    summary.source_id,
                    summary.cache_hit,
                    summary.clips_sliced,
                    summary.links_matched
                );
            }
        }
        Commands::OptimizeFsrs { min_reviews } => {
            optimizer::run_optimize_fsrs(&client, min_reviews).await?;
        }
        Commands::StagePlan => {
            run_stage_plan(&client).await?;
        }
        Commands::Prune {
            max_gb,
            min_age_days,
            min_stability,
        } => {
            run_prune(&client, max_gb, min_age_days, min_stability).await?;
        }
        Commands::Francium { action } => match action {
            FranciumAction::Sync {
                output_dir,
                pdf_cache,
                upload,
            } => {
                let report = francium::run_francium_sync(
                    &output_dir,
                    &pdf_cache,
                    if upload { Some(&client) } else { None },
                )
                .await?;
                println!("{}", serde_json::to_string_pretty(&report)?);
            }
        },
        Commands::Import { action } => match action {
            ImportAction::ParIci { level, dir, upload } => {
                let report = par_ici::run_par_ici_import(
                    level,
                    &dir,
                    if upload { Some(&client) } else { None },
                )
                .await?;
                println!("{}", serde_json::to_string_pretty(&report)?);
            }
        },
        Commands::H5p { action } => match action {
            H5pAction::ProbeAndImport { source, upload } => {
                let report = h5p::run_h5p_probe_and_import(
                    &source,
                    if upload { Some(&client) } else { None },
                )
                .await?;
                println!("{}", serde_json::to_string_pretty(&report)?);
            }
        },
        Commands::Curriculum { action } => match action {
            CurriculumAction::SeedSpine { out, upload } => {
                let batch = upper_spine::build_full_upper_and_public_spine();
                if let Some(parent) = out.parent() {
                    tokio::fs::create_dir_all(parent).await?;
                }
                tokio::fs::write(&out, serde_json::to_string_pretty(&batch)?).await?;
                if upload {
                    client.post_curriculum_batch(&batch).await?;
                }
                info!(
                    "Seeded A1-C2 public spine ({} nodes) -> {}",
                    batch.nodes.len(),
                    out.display()
                );
            }
        },
        Commands::TutorDiff { action } => match action {
            TutorDiffAction::Export { qc_level, out } => {
                let qc: tutor_core::taxonomy::QcLevel =
                    qc_level.parse().map_err(|e: String| anyhow::anyhow!(e))?;
                let md =
                    tutor_core::planner::render_tutor_diff_markdown(qc, &[], &[], &[], Utc::now());
                tokio::fs::write(&out, &md).await?;
                info!("Exported Friday Tutor Diff Sheet -> {}", out.display());
            }
        },
        Commands::PodcastPathReview {
            input,
            existing_sql,
        } => {
            let report = podcast_path::run_path_review(&input, existing_sql.as_deref())?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
    }

    Ok(())
}

async fn run_stage_plan(client: &IngestClient) -> Result<()> {
    let state = client.get_state().await?;
    let now = Utc::now();
    let profile = state
        .profile
        .unwrap_or_else(|| seed::build_seed_payload(seed::DEFAULT_MARCHES_RSS.to_string()).profile);

    for offset_days in [0i64, 1i64] {
        let target_dt = now + Duration::days(offset_days);
        let plan = build_daily_plan(&PlannerInput {
            profile: profile.clone(),
            items: state.items.clone(),
            progress: state.user_progress.clone(),
            recent_turn_logs: state.turn_logs.clone(),
            recent_error_logs: state.recent_error_log.clone(),
            clips: state.media_clips.clone(),
            clip_items: state.clip_items.clone(),
            sources: state.media_sources.clone(),
            now: target_dt,
            minutes_override: None,
            focus_override: None,
        });
        let plan_json = serde_json::to_string(&plan)?;
        client
            .put_daily_plan(&DailyPlanPutRequest {
                plan_date: plan.plan_date.clone(),
                plan_json,
                generated_at: now,
            })
            .await?;
        info!(
            "Staged daily plan for {} (due={}, weak={}, frontier={}, clips={})",
            plan.plan_date,
            plan.stats.selected_due,
            plan.stats.selected_weak_spots,
            plan.stats.selected_frontier,
            plan.stats.selected_clips
        );
    }
    Ok(())
}

pub fn select_clips_to_prune(
    state: &IngestStateResponse,
    max_bytes: u64,
    min_age_days: i64,
    min_stability: f64,
    now: DateTime<Utc>,
) -> Vec<String> {
    if state.total_r2_bytes <= max_bytes {
        return Vec::new();
    }

    let cutoff = now - Duration::days(min_age_days);
    let mut stability_by_item: HashMap<&str, f64> = HashMap::new();
    for p in &state.user_progress {
        if p.modality == Modality::Listening {
            stability_by_item.insert(p.item_id.as_str(), p.stability);
        }
    }
    let mut items_by_clip: HashMap<&str, Vec<&str>> = HashMap::new();
    for link in &state.clip_items {
        items_by_clip
            .entry(link.clip_id.as_str())
            .or_default()
            .push(link.item_id.as_str());
    }

    let mut clips_sorted = state.media_clips.clone();
    clips_sorted.sort_by_key(|c| c.created_at);

    let mut remaining_bytes = state.total_r2_bytes;
    let mut selected = Vec::new();

    // First pass: oldest unplayed or all-mature clips older than min_age_days
    for clip in &clips_sorted {
        if remaining_bytes <= max_bytes {
            break;
        }
        if clip.created_at > cutoff {
            continue;
        }
        let linked = items_by_clip
            .get(clip.id.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let all_mature = !linked.is_empty()
            && linked
                .iter()
                .all(|id| stability_by_item.get(id).copied().unwrap_or(0.0) >= min_stability);
        if clip.play_count == 0 || all_mature {
            selected.push(clip.id.clone());
            remaining_bytes = remaining_bytes.saturating_sub(clip.byte_size);
        }
    }

    // Fallback pass if still over threshold: oldest remaining clips
    if remaining_bytes > max_bytes {
        let already: HashSet<String> = selected.iter().cloned().collect();
        for clip in &clips_sorted {
            if remaining_bytes <= max_bytes {
                break;
            }
            if !already.contains(&clip.id) {
                selected.push(clip.id.clone());
                remaining_bytes = remaining_bytes.saturating_sub(clip.byte_size);
            }
        }
    }

    selected
}

async fn run_prune(
    client: &IngestClient,
    max_gb: f64,
    min_age_days: i64,
    min_stability: f64,
) -> Result<()> {
    let state = client.get_state().await?;
    let max_bytes = (max_gb * 1_073_741_824.0) as u64;
    let to_delete =
        select_clips_to_prune(&state, max_bytes, min_age_days, min_stability, Utc::now());
    if to_delete.is_empty() {
        info!(
            "R2 usage {:.2} MB <= {:.2} GB limit; nothing to prune.",
            state.total_r2_bytes as f64 / 1_048_576.0,
            max_gb
        );
        return Ok(());
    }
    let resp = client.post_prune(to_delete).await?;
    info!(
        "Pruned {} clips, freed {:.2} MB.",
        resp.deleted_count,
        resp.freed_bytes as f64 / 1_048_576.0
    );
    Ok(())
}
