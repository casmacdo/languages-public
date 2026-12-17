use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use reqwest::Client;
use rss::Channel;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use tokio::io::AsyncWriteExt;
use tracing::info;

#[derive(Debug, Clone)]
pub struct DiscoveredEpisode {
    pub feed_id: Option<String>,
    pub guid: String,
    pub title: String,
    pub published_at: Option<DateTime<Utc>>,
    pub dialect: String,
    pub audio_url: String,
    pub source_url: Option<String>,
}

pub fn parse_rss_episodes(
    xml_bytes: &[u8],
    feed_id: Option<&str>,
    dialect: &str,
) -> Result<Vec<DiscoveredEpisode>> {
    let channel = Channel::read_from(xml_bytes).context("failed to parse RSS XML")?;
    let mut episodes = Vec::new();
    for item in channel.items() {
        let Some(enclosure) = item.enclosure() else {
            continue;
        };
        let audio_url = enclosure.url().trim().to_string();
        if audio_url.is_empty() {
            continue;
        }
        let guid = item
            .guid()
            .map(|g| g.value().trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| item.link().map(str::to_string))
            .unwrap_or_else(|| audio_url.clone());
        let title = item
            .title()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Untitled Episode")
            .to_string();
        let published_at = item.pub_date().and_then(parse_rss_date);
        let source_url = item
            .link()
            .map(str::to_string)
            .or_else(|| Some(audio_url.clone()));

        episodes.push(DiscoveredEpisode {
            feed_id: feed_id.map(str::to_string),
            guid,
            title,
            published_at,
            dialect: dialect.to_string(),
            audio_url,
            source_url,
        });
    }
    Ok(episodes)
}

fn parse_rss_date(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc2822(raw)
        .or_else(|_| DateTime::parse_from_rfc3339(raw))
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

pub async fn fetch_rss_episodes(
    http: &Client,
    rss_url: &str,
    feed_id: Option<&str>,
    dialect: &str,
) -> Result<Vec<DiscoveredEpisode>> {
    let bytes = http
        .get(rss_url)
        .send()
        .await
        .with_context(|| format!("failed to fetch RSS feed {rss_url}"))?
        .error_for_status()
        .with_context(|| format!("RSS feed {rss_url} returned error status"))?
        .bytes()
        .await
        .context("failed to read RSS response body")?;
    parse_rss_episodes(&bytes, feed_id, dialect)
}

pub fn filter_unseen_episodes(
    episodes: Vec<DiscoveredEpisode>,
    known_guids: &HashSet<String>,
    max_episodes: usize,
) -> Vec<DiscoveredEpisode> {
    episodes
        .into_iter()
        .filter(|e| !known_guids.contains(&e.guid))
        .take(max_episodes)
        .collect()
}

pub async fn download_episode_audio(
    http: &Client,
    episode: &DiscoveredEpisode,
    cache_dir: &Path,
) -> Result<PathBuf> {
    // Support local file paths directly (e.g., process-url /path/to/audio.mp3)
    let local_candidate = Path::new(&episode.audio_url);
    if local_candidate.is_file() {
        return Ok(local_candidate.to_path_buf());
    }

    let audio_dir = cache_dir.join("audio");
    tokio::fs::create_dir_all(&audio_dir).await?;
    let guid_hash = blake3::hash(episode.guid.as_bytes()).to_hex().to_string();
    let ext = guess_audio_ext(&episode.audio_url);
    let dest = audio_dir.join(format!("{}.{ext}", &guid_hash[..24]));

    if tokio::fs::try_exists(&dest).await.unwrap_or(false) {
        let meta = tokio::fs::metadata(&dest).await?;
        if meta.len() > 0 {
            info!("Reusing cached episode audio: {}", dest.display());
            return Ok(dest);
        }
    }

    info!(
        "Downloading episode audio: {} -> {}",
        episode.audio_url,
        dest.display()
    );
    let mut resp = http
        .get(&episode.audio_url)
        .send()
        .await
        .with_context(|| format!("failed to download {}", episode.audio_url))?
        .error_for_status()
        .with_context(|| format!("download {} returned error", episode.audio_url))?;

    let tmp = dest.with_extension(format!("{ext}.tmp"));
    let mut file = tokio::fs::File::create(&tmp).await?;
    while let Some(chunk) = resp.chunk().await? {
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    drop(file);
    tokio::fs::rename(&tmp, &dest).await?;
    Ok(dest)
}

pub async fn resolve_url_to_episodes(
    http: &Client,
    url_or_path: &str,
    dialect: &str,
    max_episodes: usize,
) -> Result<Vec<DiscoveredEpisode>> {
    if Path::new(url_or_path).is_file() {
        let fname = Path::new(url_or_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("local-audio")
            .to_string();
        return Ok(vec![DiscoveredEpisode {
            feed_id: None,
            guid: format!("local:{url_or_path}"),
            title: fname,
            published_at: Some(Utc::now()),
            dialect: dialect.to_string(),
            audio_url: url_or_path.to_string(),
            source_url: Some(url_or_path.to_string()),
        }]);
    }

    let lower = url_or_path.to_lowercase();
    let looks_like_audio = lower.ends_with(".mp3")
        || lower.ends_with(".m4a")
        || lower.ends_with(".ogg")
        || lower.ends_with(".opus")
        || lower.ends_with(".wav");

    if looks_like_audio {
        return Ok(vec![DiscoveredEpisode {
            feed_id: None,
            guid: url_or_path.to_string(),
            title: url_or_path
                .rsplit('/')
                .next()
                .unwrap_or("Direct Audio")
                .to_string(),
            published_at: Some(Utc::now()),
            dialect: dialect.to_string(),
            audio_url: url_or_path.to_string(),
            source_url: Some(url_or_path.to_string()),
        }]);
    }

    let eps = fetch_rss_episodes(http, url_or_path, None, dialect).await?;
    if eps.is_empty() {
        return Err(anyhow!(
            "RSS feed {url_or_path} contained no audio enclosures"
        ));
    }
    Ok(eps.into_iter().take(max_episodes).collect())
}

fn guess_audio_ext(url: &str) -> &'static str {
    let clean = url.split('?').next().unwrap_or(url).to_lowercase();
    if clean.ends_with(".m4a") {
        "m4a"
    } else if clean.ends_with(".opus") {
        "opus"
    } else if clean.ends_with(".ogg") {
        "ogg"
    } else if clean.ends_with(".wav") {
        "wav"
    } else {
        "mp3"
    }
}
