use crate::client::IngestClient;
use crate::rss_sync::DiscoveredEpisode;
use anyhow::{anyhow, bail, Context, Result};
use chrono::Utc;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use tokio::process::Command;
use tracing::info;
use tutor_core::models::{
    clip_id, clip_r2_key, AnalysisResult, AnalyzedSegment, ClipItemLink, IngestClipInput,
    IngestEpisodeRequest, Item, ItemType, MediaSource, Provenance, WordTimestamp,
};
use tutor_core::provenance::validate_human_provenance;
use tutor_core::taxonomy::{Authorship, DistributionScope};

const MIN_SEGMENT_MS: u64 = 3_500;
const MAX_SEGMENT_MS: u64 = 13_000;

pub fn source_id_for_guid(guid: &str) -> String {
    let hash = blake3::hash(guid.as_bytes()).to_hex().to_string();
    format!("src_{}", &hash[..16])
}

pub fn analysis_cache_path(
    cache_dir: &Path,
    guid: &str,
    max_audio_minutes: Option<u64>,
) -> PathBuf {
    let hash = blake3::hash(guid.as_bytes()).to_hex().to_string();
    let suffix = match max_audio_minutes {
        Some(m) if m > 0 => format!("_first{m}m"),
        _ => String::new(),
    };
    cache_dir
        .join("analysis")
        .join(format!("{}{suffix}.analysis.json", &hash[..24]))
}

async fn maybe_trim_audio(
    audio_path: &Path,
    guid: &str,
    cache_dir: &Path,
    max_audio_minutes: Option<u64>,
) -> Result<PathBuf> {
    let Some(mins) = max_audio_minutes.filter(|&m| m > 0) else {
        return Ok(audio_path.to_path_buf());
    };
    let hash = blake3::hash(guid.as_bytes()).to_hex().to_string();
    let trimmed = cache_dir
        .join("audio")
        .join(format!("{}_first{mins}m.mp3", &hash[..24]));
    if tokio::fs::try_exists(&trimmed).await.unwrap_or(false)
        && tokio::fs::metadata(&trimmed)
            .await
            .map(|m| m.len())
            .unwrap_or(0)
            > 0
    {
        return Ok(trimmed);
    }
    if let Some(parent) = trimmed.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let secs = (mins * 60).to_string();
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(audio_path)
        .args(["-t", &secs, "-vn", "-c:a", "libmp3lame", "-q:a", "4"])
        .arg(&trimmed)
        .status()
        .await
        .context("failed to execute ffmpeg for audio trimming")?;
    if !status.success() {
        bail!("ffmpeg exited with status {status} while trimming to {mins}m");
    }
    Ok(trimmed)
}

pub async fn analyze_or_load_cache(
    audio_path: &Path,
    guid: &str,
    cache_dir: &Path,
    analyze_script: &Path,
    model: &str,
    max_audio_minutes: Option<u64>,
) -> Result<(AnalysisResult, bool)> {
    let cache_path = analysis_cache_path(cache_dir, guid, max_audio_minutes);
    if tokio::fs::try_exists(&cache_path).await.unwrap_or(false) {
        let raw = tokio::fs::read_to_string(&cache_path).await?;
        let parsed: AnalysisResult = serde_json::from_str(&raw)
            .with_context(|| format!("invalid cached analysis JSON at {}", cache_path.display()))?;
        info!(
            "Analysis cache HIT ({} segments): {}",
            parsed.segments.len(),
            cache_path.display()
        );
        return Ok((parsed, true));
    }

    if let Some(parent) = cache_path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }

    let analyze_input = maybe_trim_audio(audio_path, guid, cache_dir, max_audio_minutes).await?;
    info!(
        "Analysis cache MISS; invoking uv run {} {} --model {}",
        analyze_script.display(),
        analyze_input.display(),
        model
    );
    let output = Command::new("uv")
        .arg("run")
        .arg(analyze_script)
        .arg(&analyze_input)
        .arg("--model")
        .arg(model)
        .output()
        .await
        .context("failed to spawn `uv run ml/analyze.py`")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "ml/analyze.py failed with status {}:\n{}",
            output.status,
            stderr
        );
    }

    let stdout = String::from_utf8(output.stdout).context("analyze.py emitted non-UTF-8 stdout")?;
    let parsed: AnalysisResult = serde_json::from_str(stdout.trim()).with_context(|| {
        format!(
            "failed to deserialize AnalysisResult from ml/analyze.py stdout (len={})",
            stdout.len()
        )
    })?;

    let tmp = cache_path.with_extension("json.tmp");
    let pretty = serde_json::to_string(&parsed)?;
    tokio::fs::write(&tmp, pretty).await?;
    tokio::fs::rename(&tmp, &cache_path).await?;
    info!(
        "Cached analysis ({} segments) at {}",
        parsed.segments.len(),
        cache_path.display()
    );
    Ok((parsed, false))
}

pub async fn slice_opus_clip(
    audio_path: &Path,
    start_ms: u64,
    end_ms: u64,
    out_path: &Path,
) -> Result<Vec<u8>> {
    if end_ms <= start_ms {
        bail!("invalid clip bounds: start_ms={start_ms}, end_ms={end_ms}");
    }
    if tokio::fs::try_exists(out_path).await.unwrap_or(false) {
        let existing = tokio::fs::read(out_path).await?;
        if !existing.is_empty() {
            return Ok(existing);
        }
    }
    if let Some(parent) = out_path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }

    let start_s = format!("{:.3}", start_ms as f64 / 1000.0);
    let dur_s = format!("{:.3}", (end_ms - start_ms) as f64 / 1000.0);

    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-ss",
            &start_s,
            "-i",
        ])
        .arg(audio_path)
        .args([
            "-t",
            &dur_s,
            "-vn",
            "-ac",
            "1",
            "-c:a",
            "libopus",
            "-b:a",
            "64k",
            "-application",
            "audio",
        ])
        .arg(out_path)
        .status()
        .await
        .context("failed to execute ffmpeg")?;

    if !status.success() {
        bail!("ffmpeg exited with status {status} while slicing {start_s}s+{dur_s}s");
    }

    let bytes = tokio::fs::read(out_path).await?;
    if bytes.is_empty() {
        bail!("ffmpeg produced empty Opus file at {}", out_path.display());
    }
    Ok(bytes)
}

fn normalize_fr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_was_space = true;
    for ch in s.chars() {
        let c = match ch {
            '’' | '‘' | '`' => '\'',
            _ => ch,
        };
        if c.is_alphanumeric() || c == '\'' || c == '-' {
            for lc in c.to_lowercase() {
                out.push(lc);
            }
            last_was_space = false;
        } else if !last_was_space {
            out.push(' ');
            last_was_space = true;
        }
    }
    out.trim().to_string()
}

fn contains_whole_phrase(haystack_padded: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let pattern = format!(" {needle} ");
    haystack_padded.contains(&pattern)
}

/// Match POS-disambiguated spaCy lemmas & multi-word chunks (standard + fr-QC spoken_form)
/// against the curriculum items dictionary.
pub fn match_segment_items(segment: &AnalyzedSegment, items: &[Item]) -> Vec<String> {
    let mut token_lemmas: HashSet<String> = HashSet::new();
    let mut token_texts: HashSet<String> = HashSet::new();
    let mut lemma_seq_parts: Vec<String> = Vec::new();

    for tok in &segment.tokens {
        if matches!(tok.pos.as_str(), "PUNCT" | "SPACE" | "SYM") {
            continue;
        }
        let norm_lemma = normalize_fr(&tok.lemma);
        let norm_text = normalize_fr(&tok.text);
        if !norm_lemma.is_empty() {
            lemma_seq_parts.push(norm_lemma.clone());
            token_lemmas.insert(norm_lemma);
        }
        if !norm_text.is_empty() {
            token_texts.insert(norm_text);
        }
    }

    let norm_segment_text = format!(" {} ", normalize_fr(&segment.text));
    let norm_lemma_seq = format!(" {} ", lemma_seq_parts.join(" "));

    let mut matched_ids = Vec::new();
    for item in items {
        let lemma_key = normalize_fr(&item.lemma_key);
        let spoken_key = item.spoken_form.as_deref().map(normalize_fr);
        let is_multi_word = lemma_key.contains(' ');

        let hit = match item.item_type {
            ItemType::Word => {
                if !is_multi_word {
                    token_lemmas.contains(&lemma_key)
                        || token_texts.contains(&lemma_key)
                        || spoken_key.as_deref().is_some_and(|sk| {
                            token_texts.contains(sk)
                                || token_lemmas.contains(sk)
                                || (sk.contains(' ')
                                    && contains_whole_phrase(&norm_segment_text, sk))
                        })
                } else {
                    contains_whole_phrase(&norm_segment_text, &lemma_key)
                        || contains_whole_phrase(&norm_lemma_seq, &lemma_key)
                }
            }
            ItemType::Chunk => {
                contains_whole_phrase(&norm_segment_text, &lemma_key)
                    || contains_whole_phrase(&norm_lemma_seq, &lemma_key)
                    || spoken_key.as_deref().is_some_and(|sk| {
                        contains_whole_phrase(&norm_segment_text, sk) || token_texts.contains(sk)
                    })
            }
            ItemType::Grammar => {
                // Only match explicit multi-word or distinctive single-token grammar markers
                let key_is_specific = lemma_key.len() >= 2
                    && (is_multi_word || matches!(lemma_key.as_str(), "dont" | "lequel" | "si"));
                key_is_specific
                    && (contains_whole_phrase(&norm_segment_text, &lemma_key)
                        || contains_whole_phrase(&norm_lemma_seq, &lemma_key))
            }
        };

        if hit {
            matched_ids.push(item.id.clone());
        }
    }

    matched_ids
}

#[derive(Debug)]
pub struct ProcessedEpisodeSummary {
    pub source_id: String,
    pub cache_hit: bool,
    pub clips_sliced: usize,
    pub links_matched: usize,
}

#[allow(clippy::too_many_arguments)]
pub async fn process_and_upload_episode(
    client: Option<&IngestClient>,
    episode: &DiscoveredEpisode,
    audio_path: &Path,
    items: &[Item],
    cache_dir: &Path,
    analyze_script: &Path,
    model: &str,
    max_audio_minutes: Option<u64>,
) -> Result<ProcessedEpisodeSummary> {
    let (analysis, cache_hit) = analyze_or_load_cache(
        audio_path,
        &episode.guid,
        cache_dir,
        analyze_script,
        model,
        max_audio_minutes,
    )
    .await?;

    let now = Utc::now();
    let source_id = source_id_for_guid(&episode.guid);
    let clips_dir = cache_dir.join("clips");
    tokio::fs::create_dir_all(&clips_dir).await?;

    let mut ingest_clips = Vec::new();
    let mut clip_links = Vec::new();

    for seg in &analysis.segments {
        let dur_ms = seg.end_ms.saturating_sub(seg.start_ms);
        if !(MIN_SEGMENT_MS..=MAX_SEGMENT_MS).contains(&dur_ms) {
            continue;
        }
        let cid = clip_id(&episode.guid, seg.start_ms, seg.end_ms);
        let out_opus = clips_dir.join(format!("{cid}.opus"));
        let opus_bytes = slice_opus_clip(audio_path, seg.start_ms, seg.end_ms, &out_opus).await?;
        let byte_size = opus_bytes.len() as u64;

        if let Some(c) = client {
            c.upload_clip_opus(&cid, opus_bytes).await?;
        }

        // Convert word timestamps to clip-relative milliseconds
        let rel_words: Vec<WordTimestamp> = seg
            .words
            .iter()
            .map(|w| WordTimestamp {
                word: w.word.clone(),
                start_ms: w.start_ms.saturating_sub(seg.start_ms),
                end_ms: w.end_ms.saturating_sub(seg.start_ms),
            })
            .collect();
        let word_timestamps_json = serde_json::to_string(&rel_words)?;

        let matched = match_segment_items(seg, items);
        for item_id in matched {
            clip_links.push(ClipItemLink {
                clip_id: cid.clone(),
                item_id,
            });
        }

        // Enforce human provenance on all persisted French transcript segments
        let clip_provenance = Provenance {
            authorship: Authorship::ExternalHuman,
            source_ref: format!("{} ({})", episode.title, episode.guid),
            source_url: episode.source_url.clone(),
            license: "External Broadcast / Podcast Stream".to_string(),
            attribution: episode.title.clone(),
            checksum_sha256: None,
            distribution_scope: DistributionScope::ExternalLink,
        };
        validate_human_provenance(&seg.text, &clip_provenance)
            .map_err(|e| anyhow!("clip transcript failed provenance gate: {e}"))?;

        ingest_clips.push(IngestClipInput {
            id: cid.clone(),
            start_ms: seg.start_ms,
            end_ms: seg.end_ms,
            r2_audio_key: clip_r2_key(&cid),
            byte_size,
            transcript: seg.text.clone(),
            word_timestamps_json,
            wpm: seg.wpm,
            created_at: now,
        });
    }

    if ingest_clips.is_empty() {
        return Err(anyhow!(
            "No valid 4-12s clips produced for episode '{}'",
            episode.title
        ));
    }

    let source = MediaSource {
        id: source_id.clone(),
        feed_id: episode.feed_id.clone(),
        guid: episode.guid.clone(),
        title: episode.title.clone(),
        published_at: episode.published_at,
        dialect: episode.dialect.clone(),
        source_url: episode.source_url.clone(),
        ingested_at: now,
    };

    if let Some(c) = client {
        let resp = c
            .upsert_episode(&IngestEpisodeRequest {
                source,
                clips: ingest_clips.clone(),
                clip_items: clip_links.clone(),
            })
            .await?;
        info!(
            "Uploaded episode '{}' -> {} clips, {} item links",
            episode.title, resp.clips_upserted, resp.links_upserted
        );
    }

    Ok(ProcessedEpisodeSummary {
        source_id,
        cache_hit,
        clips_sliced: ingest_clips.len(),
        links_matched: clip_links.len(),
    })
}
