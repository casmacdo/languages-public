use anyhow::{Context, Result};
use chrono::Utc;
use regex::Regex;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use tokio::process::Command;
use tracing::{info, warn};
use tutor_core::models::{
    CefrBand, CurriculumIngestBatch, CurriculumNode, DeterministicCheckKind, ParseReviewEntry,
    Provenance, TaskItem, TaskSequence,
};
use tutor_core::provenance::{validate_english_overlay, validate_human_provenance};
use tutor_core::taxonomy::{
    Authorship, CurriculumRegister, DistributionScope, QcLevel, ScoringMode, SkillModality,
};

pub const FRANCIUM_ATTRIBUTION: &str = "UdeM français, Université de Montréal";
pub const FRANCIUM_LICENSE: &str = "CC BY-NC-SA 4.0";
pub const CARTOGRAPHIE_URL: &str =
    "https://francais.umontreal.ca/fileadmin/francophonie/documents/Francium/Francium_Cartographie_des_contenus.pdf";

const FRANCIUM_INDEX_PAGES: &[&str] = &[
    "https://francais.umontreal.ca/soutiller-en-francais/francium-materiel-pedagogique/",
    "https://francais.umontreal.ca/soutiller-en-francais/francium-materiel-pedagogique/a-propos/",
    "https://francais.umontreal.ca/soutiller-en-francais/francium-materiel-pedagogique/francium-cycles-superieurs/",
    "https://francais.umontreal.ca/soutiller-en-francais/francium-materiel-pedagogique/francium-chercheuses-ou-chercheurs/",
    "https://francais.umontreal.ca/soutiller-en-francais/francium-materiel-pedagogique/francium-personnel-enseignant/",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FranciumManifestEntry {
    pub id: String,
    pub title: String,
    pub module_name: String,
    pub qc_level: QcLevel,
    pub cefr_band: CefrBand,
    pub communicative_goals: Vec<String>,
    pub linguistic_targets: Vec<String>,
    pub activity_pdf_url: Option<String>,
    pub guide_pdf_url: Option<String>,
    pub scenario_overlay_en: Option<String>,
    pub in_cartographie: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FranciumManifest {
    pub attribution: String,
    pub license: String,
    pub cartographie_url: String,
    pub generated_at: chrono::DateTime<Utc>,
    pub total_sequences: usize,
    pub cartographie_sequences_indexed: usize,
    pub entries: Vec<FranciumManifestEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FranciumSyncReport {
    pub cartographie_sequences_indexed: usize,
    pub total_manifest_sequences: usize,
    pub pdf_pairs_fetched_and_parsed: usize,
    pub task_items_extracted: usize,
    pub parse_review_queue_count: usize,
    pub parse_review_urls: Vec<String>,
}

struct MontrealOverlay {
    pair_key: &'static str,
    qc_level: QcLevel,
    overlay_en: &'static str,
    register: CurriculumRegister,
}

const MONTREAL_OVERLAYS: &[MontrealOverlay] = &[
    MontrealOverlay {
        pair_key: "f2019_a2_mon-emploi-du-temps",
        qc_level: QcLevel::Qc3,
        overlay_en: "01 Mon emploi du temps (Montréal): Give work hours, propose a Wednesday bike ride, offer a second time if it rains.",
        register: CurriculumRegister::Tu,
    },
    MontrealOverlay {
        pair_key: "f2019_a2_gerer-une-absence",
        qc_level: QcLevel::Qc3,
        overlay_en: "02 Gérer une absence (Montréal): Call the yoga studio, explain missed class, ask to move booking.",
        register: CurriculumRegister::Vous,
    },
    MontrealOverlay {
        pair_key: "f2019_a2_fin-de-la-session",
        qc_level: QcLevel::Qc4,
        overlay_en: "03 La fin de session (Montréal): Give a busy friend two pieces of advice; repeat for a new colleague using vous.",
        register: CurriculumRegister::Mixed,
    },
    MontrealOverlay {
        pair_key: "f2019_b1_chercheurs-et-chercheuses",
        qc_level: QcLevel::Qc5,
        overlay_en: "04 Les chercheurs et chercheuses (Montréal): Ask a researcher about urban trees; follow up on one unanticipated detail.",
        register: CurriculumRegister::Vous,
    },
    MontrealOverlay {
        pair_key: "phase2_seq_2",
        qc_level: QcLevel::Qc6,
        overlay_en: "05 Parlons de loisirs avec des collègues (Montréal): Join a weekend-plans conversation, suggest a run, agree on a meeting spot.",
        register: CurriculumRegister::Tu,
    },
    MontrealOverlay {
        pair_key: "phase2_seq_27",
        qc_level: QcLevel::Qc6,
        overlay_en: "06 Résoudre un problème d'accès (Montréal): Explain an account problem, mention attempted fix, confirm who follows up.",
        register: CurriculumRegister::Vous,
    },
    MontrealOverlay {
        pair_key: "phase2_seq_5",
        qc_level: QcLevel::Qc7,
        overlay_en: "07 Créer un support visuel (Montréal): Show one Rangifer map; explain what it measures and one conclusion it cannot support.",
        register: CurriculumRegister::AcademicRhetoric,
    },
    MontrealOverlay {
        pair_key: "phase2_seq_1",
        qc_level: QcLevel::Qc8,
        overlay_en: "08 Présenter des résultats de recherche (Montréal): Recommend a street for tree planting; respond when a resident challenges your choice.",
        register: CurriculumRegister::AcademicRhetoric,
    },
];

fn normalize_url(href: &str) -> String {
    if href.starts_with("http://") || href.starts_with("https://") {
        href.to_string()
    } else if href.starts_with('/') {
        format!("https://francais.umontreal.ca{href}")
    } else {
        format!("https://francais.umontreal.ca/{href}")
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn clean_pdf_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut blank_run = 0usize;
    for line in raw.lines() {
        let cleaned_line: String = line
            .chars()
            .map(|c| if c == '\t' { ' ' } else { c })
            .filter(|c| !c.is_control())
            .collect();
        let trimmed_end = cleaned_line.trim_end();
        if trimmed_end.trim().is_empty() {
            blank_run += 1;
            if blank_run <= 2 {
                out.push('\n');
            }
        } else {
            blank_run = 0;
            out.push_str(trimmed_end);
            out.push('\n');
        }
    }
    out.trim().to_string()
}

async fn pdftotext_layout(pdf_path: &Path) -> Result<String> {
    let out = Command::new("pdftotext")
        .arg("-layout")
        .arg(pdf_path)
        .arg("-")
        .output()
        .await
        .context("failed to execute pdftotext")?;
    if !out.status.success() {
        anyhow::bail!(
            "pdftotext exited with {} for {}",
            out.status,
            pdf_path.display()
        );
    }
    Ok(clean_pdf_text(&String::from_utf8_lossy(&out.stdout)))
}

async fn download_pdf_cached(
    http: &Client,
    url: &str,
    cache_dir: &Path,
) -> Result<(PathBuf, String)> {
    tokio::fs::create_dir_all(cache_dir).await?;
    let fname = url
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("doc.pdf");
    let hash_prefix = &sha256_hex(url.as_bytes())[..10];
    let dest = cache_dir.join(format!("{hash_prefix}_{fname}"));

    if tokio::fs::try_exists(&dest).await.unwrap_or(false) {
        let bytes = tokio::fs::read(&dest).await?;
        if bytes.starts_with(b"%PDF") {
            return Ok((dest, sha256_hex(&bytes)));
        }
    }

    let mut last_err = None;
    for attempt in 0..2 {
        if attempt > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
        match http.get(url).send().await {
            Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                Ok(bytes) if bytes.starts_with(b"%PDF") => {
                    let checksum = sha256_hex(&bytes);
                    tokio::fs::write(&dest, &bytes).await?;
                    return Ok((dest, checksum));
                }
                Ok(_) => last_err = Some(anyhow::anyhow!("response from {url} is not a valid PDF")),
                Err(e) => last_err = Some(anyhow::anyhow!("body decode error for {url}: {e}")),
            },
            Ok(resp) => last_err = Some(anyhow::anyhow!("HTTP {} for {url}", resp.status())),
            Err(e) => last_err = Some(anyhow::anyhow!("HTTP GET failed for {url}: {e}")),
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow::anyhow!("download failed for {url}")))
}

fn pair_key_for_pdf_url(url: &str) -> Option<(String, bool)> {
    let fname = url.rsplit('/').next()?;
    let lower = fname.to_ascii_lowercase();
    if !lower.ends_with(".pdf") || lower.contains("cartographie") || lower.contains("echelle") {
        return None;
    }

    // Phase 2 format: Francium_Sequence_13_Cahier_activites_.pdf / Francium_Sequence_13_Guide_Pedagogique.pdf
    let re_seq = Regex::new(r"(?i)francium_sequence_(\d+)_(cahier|guide)").ok()?;
    if let Some(cap) = re_seq.captures(&lower) {
        let num = cap.get(1)?.as_str();
        let is_guide = cap.get(2)?.as_str() == "guide";
        return Some((format!("phase2_seq_{num}"), is_guide));
    }

    // 2019 format: A1-Fiche-Fin_Session.pdf / A1-Guide-Fin_Session.pdf / A2_Guide-Gerer_une_absence.pdf
    let re_2019 = Regex::new(r"(?i)^(a1|a2|b1|b2|c1)[-_](fiche|guide)[-_](.+)\.pdf$").ok()?;
    if let Some(cap) = re_2019.captures(&lower) {
        let level = cap.get(1)?.as_str();
        let is_guide = cap.get(2)?.as_str() == "guide";
        let mut slug = cap.get(3)?.as_str().replace('_', "-");
        if slug == "le-concours-francospheres" {
            slug = "le-concours-francosphere".to_string();
        }
        return Some((format!("f2019_{level}_{slug}"), is_guide));
    }

    None
}

fn infer_qc_from_url_and_text(url: &str, text: &str) -> QcLevel {
    // Explicit PDF header markers: "Échelle québécoise : 4" or "Niveau de compétence : 8/B2"
    if let Ok(re_eq) = Regex::new(r"(?i)[ÉE]chelle\s+qu[ée]b[ée]coise\s*:\s*(\d{1,2})") {
        if let Some(cap) = re_eq.captures(text) {
            if let Ok(n) = cap[1].parse::<u8>() {
                if let Some(qc) = QcLevel::from_u8(n) {
                    return qc;
                }
            }
        }
    }
    if let Ok(re_niv) = Regex::new(r"(?i)Niveau\s+de\s+comp[ée]tence\s*:\s*(\d{1,2})\s*/") {
        if let Some(cap) = re_niv.captures(text) {
            if let Ok(n) = cap[1].parse::<u8>() {
                if let Some(qc) = QcLevel::from_u8(n) {
                    return qc;
                }
            }
        }
    }
    let lower = url.to_ascii_lowercase();
    if lower.contains("/a1-") || lower.contains("/a1_") {
        QcLevel::Qc1
    } else if lower.contains("/a2-") || lower.contains("/a2_") {
        QcLevel::Qc3
    } else if lower.contains("/b1-") || lower.contains("/b1_") {
        QcLevel::Qc5
    } else if lower.contains("/b2-") || lower.contains("/b2_") {
        QcLevel::Qc7
    } else if lower.contains("/c1-") || lower.contains("/c1_") {
        QcLevel::Qc9
    } else {
        QcLevel::Qc6
    }
}

fn infer_module_from_url(url: &str) -> String {
    let lower = url.to_ascii_lowercase();
    if lower.contains("module_1") {
        "Module 1 — Interagir au quotidien".to_string()
    } else if lower.contains("module_2") {
        "Module 2 — Parler de ses recherches".to_string()
    } else if lower.contains("faire_des_etudes") {
        "Faire des études et de la recherche en français".to_string()
    } else if lower.contains("occuper_un_emploi") {
        "Occuper un emploi universitaire".to_string()
    } else if lower.contains("participation_vie_universitaire") {
        "Participer à la vie universitaire".to_string()
    } else if lower.contains("se_preparer_a_des_etudes") {
        "Se préparer à des études universitaires".to_string()
    } else {
        "Francium UdeM".to_string()
    }
}

fn title_from_pair_key_and_url(pair_key: &str, url: &str) -> String {
    let fname = url.rsplit('/').next().unwrap_or(pair_key);
    let stem = fname.trim_end_matches(".pdf");
    let cleaned = stem
        .replace("Francium_", "")
        .replace("_Cahier_activites_", "")
        .replace("_Cahier_activites", "")
        .replace("_Cahier_activite", "")
        .replace("_Guide_Pedagogique", "")
        .replace("A1-Fiche-", "")
        .replace("A2-Fiche-", "")
        .replace("B1-Fiche-", "")
        .replace("A1-Guide-", "")
        .replace("A2-Guide-", "")
        .replace("A2_Guide-", "")
        .replace("B1-Guide-", "")
        .replace(['_', '-'], " ");
    cleaned.trim().to_string()
}

fn extract_pdf_title(text: &str) -> Option<String> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    for (idx, line) in lines.iter().enumerate().take(12) {
        if line.to_ascii_uppercase().starts_with("SÉQUENCE") {
            let mut parts = Vec::new();
            for next in lines.iter().skip(idx + 1).take(3) {
                if next.starts_with("Niveau de compétence") || next.starts_with("APERÇU") {
                    break;
                }
                parts.push(*next);
            }
            if !parts.is_empty() {
                return Some(parts.join(" "));
            }
        }
    }
    None
}

fn match_montreal_overlay(pair_key: &str) -> Option<&'static MontrealOverlay> {
    MONTREAL_OVERLAYS.iter().find(|ov| ov.pair_key == pair_key)
}

#[derive(Debug)]
struct CartographieRow {
    title: String,
    qc_level: QcLevel,
    indicator: String,
}

fn normalize_carto_title(raw: &str) -> String {
    let trimmed = raw
        .rsplit(" u ")
        .next()
        .unwrap_or(raw)
        .trim_start_matches("u ")
        .trim();
    trimmed.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_cartographie_text(text: &str) -> Vec<CartographieRow> {
    let re_seq_line = Regex::new(r"u\s+([^\n]+?)\s+u\s+(\d{1,2})\s*/\s*(A1|A2|B1|B2|C1)").ok();
    let re_title_only = Regex::new(r"(?:^|\s{3,})u\s+([^\n]+)$").ok();
    let mut rows = Vec::new();
    let mut seen_titles = BTreeSet::new();

    if let (Some(re_full), Some(re_title)) = (re_seq_line, re_title_only) {
        for cap in re_full.captures_iter(text) {
            let title = normalize_carto_title(&cap[1]);
            if title.len() < 8 {
                continue;
            }
            if let Ok(n) = cap[2].parse::<u8>() {
                if let Some(qc) = QcLevel::from_u8(n) {
                    if seen_titles.insert(format!("{}:{}", qc.as_str(), title)) {
                        rows.push(CartographieRow {
                            title,
                            qc_level: qc,
                            indicator: "Cartographie des contenus FranciUM".into(),
                        });
                    }
                }
            }
        }
        // Also capture multi-title blocks where level is on first line of a block
        let mut current_qc = QcLevel::Qc5;
        for line in text.lines() {
            if let Some(cap) = re_full.captures(line) {
                if let Ok(n) = cap[2].parse::<u8>() {
                    if let Some(qc) = QcLevel::from_u8(n) {
                        current_qc = qc;
                    }
                }
            } else if let Some(cap) = re_title.captures(line) {
                let candidate = normalize_carto_title(&cap[1]);
                if candidate.len() > 8
                    && !candidate.starts_with("Se préparer")
                    && !candidate.starts_with("Faire des études")
                    && !candidate.starts_with("Occuper un emploi")
                    && !candidate.starts_with("Participer à la vie")
                    && !candidate.contains("page ")
                    && !candidate.contains('/')
                    && seen_titles.insert(format!("{}:{}", current_qc.as_str(), candidate))
                {
                    rows.push(CartographieRow {
                        title: candidate,
                        qc_level: current_qc,
                        indicator: "Cartographie des contenus FranciUM".into(),
                    });
                }
            }
        }
    }
    rows
}

fn split_pdf_sections(text: &str) -> Vec<(String, String)> {
    let re_heading = Regex::new(
        r"(?m)^\s*(Travail personnel préparatoire\s*\d*|Tâche\s*\d+|Travail personnel d[’']approfondissement|ACTIVITÉ\s*\d+)\b[^\n]*",
    )
    .expect("valid heading regex");

    let matches: Vec<_> = re_heading.find_iter(text).collect();
    if matches.is_empty() {
        return Vec::new();
    }

    let mut sections = Vec::new();
    for (idx, m) in matches.iter().enumerate() {
        let start = m.start();
        let end = matches
            .get(idx + 1)
            .map(|n| n.start())
            .unwrap_or(text.len());
        let heading = m.as_str().trim().to_string();
        let body = text[start..end].trim().to_string();
        if !body.is_empty() {
            sections.push((heading, body));
        }
    }
    sections
}

fn detect_modality(text: &str) -> SkillModality {
    if text.contains("(CO") || text.contains("CO (") || text.contains("compréhension orale") {
        SkillModality::CO
    } else if text.contains("(PÉ") || text.contains("(PE") || text.contains("PÉ (") {
        SkillModality::PE
    } else if text.contains("(CÉ") || text.contains("(CE") || text.contains("CÉ (") {
        SkillModality::CE
    } else {
        SkillModality::PO
    }
}

fn extract_fixed_keys_from_guide(guide_section: &str) -> Vec<String> {
    if !guide_section.contains("Corrigé") || guide_section.contains("Pistes de corrigé") {
        return Vec::new();
    }
    let mut keys = Vec::new();
    for line in guide_section.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("a.")
            || trimmed.starts_with("b.")
            || trimmed.starts_with("c.")
            || trimmed.starts_with("d.")
            || trimmed.starts_with("e.")
            || trimmed.starts_with("1)")
            || trimmed.starts_with("2)")
        {
            if let Some((_, val)) = trimmed.split_once('.') {
                let v = val.trim();
                if !v.is_empty() {
                    keys.push(v.to_string());
                }
            }
        }
    }
    keys
}

pub async fn run_francium_sync(
    output_dir: &Path,
    pdf_cache_dir: &Path,
    upload_client: Option<&crate::client::IngestClient>,
) -> Result<FranciumSyncReport> {
    let http = Client::builder()
        .user_agent("languages-cli/0.1 (CC-BY-NC-SA UdeM Francium Sync)")
        .build()?;

    tokio::fs::create_dir_all(output_dir).await?;
    tokio::fs::create_dir_all(pdf_cache_dir).await?;

    let mut parse_review_queue: Vec<ParseReviewEntry> = Vec::new();
    let now = Utc::now();

    // 1. Fetch & parse Cartographie des contenus PDF
    let mut cartographie_rows = Vec::new();
    match download_pdf_cached(&http, CARTOGRAPHIE_URL, pdf_cache_dir).await {
        Ok((carto_path, _)) => match pdftotext_layout(&carto_path).await {
            Ok(txt) => {
                cartographie_rows = parse_cartographie_text(&txt);
                info!(
                    "Indexed {} sequence entries from Francium_Cartographie_des_contenus.pdf",
                    cartographie_rows.len()
                );
            }
            Err(e) => {
                parse_review_queue.push(ParseReviewEntry {
                    id: "rev_cartographie_parse".into(),
                    source_name: "Francium Cartographie".into(),
                    source_url: CARTOGRAPHIE_URL.into(),
                    checksum_sha256: None,
                    reason: format!("pdftotext failed: {e}"),
                    raw_extracted_text: String::new(),
                    status: "pending".into(),
                    created_at: now,
                });
            }
        },
        Err(e) => {
            parse_review_queue.push(ParseReviewEntry {
                id: "rev_cartographie_fetch".into(),
                source_name: "Francium Cartographie".into(),
                source_url: CARTOGRAPHIE_URL.into(),
                checksum_sha256: None,
                reason: format!("HTTP fetch failed: {e}"),
                raw_extracted_text: String::new(),
                status: "pending".into(),
                created_at: now,
            });
        }
    }

    // 2. Crawl all 5 public Francium index pages and collect Activity/Guide PDF pairs
    let re_href = Regex::new(r#"(?i)href=["']([^"']+\.pdf)["']"#)?;
    let mut pairs: BTreeMap<String, (Option<String>, Option<String>)> = BTreeMap::new();

    for &page_url in FRANCIUM_INDEX_PAGES {
        match http.get(page_url).send().await {
            Ok(resp) if resp.status().is_success() => {
                let html = resp.text().await.unwrap_or_default();
                for cap in re_href.captures_iter(&html) {
                    let abs_url = normalize_url(&cap[1]);
                    if let Some((key, is_guide)) = pair_key_for_pdf_url(&abs_url) {
                        let entry = pairs.entry(key).or_insert((None, None));
                        if is_guide {
                            if entry.1.is_none() {
                                entry.1 = Some(abs_url);
                            }
                        } else if entry.0.is_none() {
                            entry.0 = Some(abs_url);
                        }
                    }
                }
            }
            Ok(resp) => {
                warn!("Index page {page_url} returned HTTP {}", resp.status());
            }
            Err(e) => {
                warn!("Failed to fetch index page {page_url}: {e}");
            }
        }
    }

    let mut nodes: Vec<CurriculumNode> = Vec::new();
    let mut sequences: Vec<TaskSequence> = Vec::new();
    let mut task_items: Vec<TaskItem> = Vec::new();
    let mut manifest_entries: Vec<FranciumManifestEntry> = Vec::new();
    let mut pdf_pairs_parsed = 0usize;

    // 3. Download and deterministically parse each PDF pair
    for (idx, (pair_key, (act_url_opt, guide_url_opt))) in pairs.iter().enumerate() {
        let primary_url = act_url_opt
            .as_deref()
            .or(guide_url_opt.as_deref())
            .unwrap_or(CARTOGRAPHIE_URL);
        let title = title_from_pair_key_and_url(pair_key, primary_url);
        let module_name = infer_module_from_url(primary_url);

        let mut act_text = String::new();
        let mut act_sha: Option<String> = None;
        if let Some(url) = act_url_opt {
            match download_pdf_cached(&http, url, pdf_cache_dir).await {
                Ok((path, sha)) => {
                    act_sha = Some(sha);
                    match pdftotext_layout(&path).await {
                        Ok(txt) if !txt.trim().is_empty() => act_text = txt,
                        Ok(_) => {
                            parse_review_queue.push(ParseReviewEntry {
                                id: format!("rev_{pair_key}_act_empty"),
                                source_name: format!("Francium Activity: {title}"),
                                source_url: url.clone(),
                                checksum_sha256: act_sha.clone(),
                                reason: "Empty pdftotext output".into(),
                                raw_extracted_text: String::new(),
                                status: "pending".into(),
                                created_at: now,
                            });
                        }
                        Err(e) => {
                            parse_review_queue.push(ParseReviewEntry {
                                id: format!("rev_{pair_key}_act_pdftotext"),
                                source_name: format!("Francium Activity: {title}"),
                                source_url: url.clone(),
                                checksum_sha256: act_sha.clone(),
                                reason: format!("pdftotext error: {e}"),
                                raw_extracted_text: String::new(),
                                status: "pending".into(),
                                created_at: now,
                            });
                        }
                    }
                }
                Err(e) => {
                    parse_review_queue.push(ParseReviewEntry {
                        id: format!("rev_{pair_key}_act_http"),
                        source_name: format!("Francium Activity: {title}"),
                        source_url: url.clone(),
                        checksum_sha256: None,
                        reason: format!("PDF download failed: {e}"),
                        raw_extracted_text: String::new(),
                        status: "pending".into(),
                        created_at: now,
                    });
                }
            }
        }

        let mut guide_text = String::new();
        let mut guide_sha: Option<String> = None;
        if let Some(url) = guide_url_opt {
            match download_pdf_cached(&http, url, pdf_cache_dir).await {
                Ok((path, sha)) => {
                    guide_sha = Some(sha);
                    match pdftotext_layout(&path).await {
                        Ok(txt) if !txt.trim().is_empty() => guide_text = txt,
                        Ok(_) => {
                            parse_review_queue.push(ParseReviewEntry {
                                id: format!("rev_{pair_key}_guide_empty"),
                                source_name: format!("Francium Guide: {title}"),
                                source_url: url.clone(),
                                checksum_sha256: guide_sha.clone(),
                                reason: "Empty guide pdftotext output".into(),
                                raw_extracted_text: String::new(),
                                status: "pending".into(),
                                created_at: now,
                            });
                        }
                        Err(e) => {
                            parse_review_queue.push(ParseReviewEntry {
                                id: format!("rev_{pair_key}_guide_pdftotext"),
                                source_name: format!("Francium Guide: {title}"),
                                source_url: url.clone(),
                                checksum_sha256: guide_sha.clone(),
                                reason: format!("Guide pdftotext error: {e}"),
                                raw_extracted_text: String::new(),
                                status: "pending".into(),
                                created_at: now,
                            });
                        }
                    }
                }
                Err(e) => {
                    parse_review_queue.push(ParseReviewEntry {
                        id: format!("rev_{pair_key}_guide_http"),
                        source_name: format!("Francium Guide: {title}"),
                        source_url: url.clone(),
                        checksum_sha256: None,
                        reason: format!("Guide PDF download failed: {e}"),
                        raw_extracted_text: String::new(),
                        status: "pending".into(),
                        created_at: now,
                    });
                }
            }
        }

        let combined_header = format!("{act_text}\n{guide_text}");
        let title = extract_pdf_title(&combined_header).unwrap_or(title);
        let mut qc_level = infer_qc_from_url_and_text(primary_url, &combined_header);
        let overlay = match_montreal_overlay(pair_key);
        if let Some(ov) = overlay {
            qc_level = ov.qc_level;
        }
        let cefr_band = qc_level.cefr_band();

        let seq_provenance = Provenance {
            authorship: Authorship::ExternalHuman,
            source_ref: format!("Francium {pair_key}"),
            source_url: Some(primary_url.to_string()),
            license: FRANCIUM_LICENSE.to_string(),
            attribution: FRANCIUM_ATTRIBUTION.to_string(),
            checksum_sha256: act_sha.clone().or_else(|| guide_sha.clone()),
            distribution_scope: DistributionScope::RepoOpen,
        };
        validate_human_provenance(&title, &seq_provenance)?;

        let overlay_prov = overlay.map(|ov| Provenance {
            authorship: Authorship::TaskPromptEn,
            source_ref: format!(
                "Montréal adaptation overlay ({})",
                ov.qc_level.display_label()
            ),
            source_url: None,
            license: "Repo Task Prompt (EN)".into(),
            attribution: "casmacdo/languages Montréal adaptation".into(),
            checksum_sha256: None,
            distribution_scope: DistributionScope::RepoOpen,
        });
        if let (Some(ov), Some(op)) = (overlay, overlay_prov.as_ref()) {
            validate_english_overlay(ov.overlay_en, op)?;
        }

        let node_id = format!("node_francium_{pair_key}");
        let seq_id = format!("seq_francium_{pair_key}");

        nodes.push(CurriculumNode {
            id: node_id.clone(),
            track_source: "francium".into(),
            title: title.clone(),
            module_name: Some(module_name.clone()),
            qc_level,
            cefr_band,
            csps_level: None,
            skill_modalities: vec![
                SkillModality::CO,
                SkillModality::PO,
                SkillModality::CE,
                SkillModality::PE,
            ],
            order_index: idx as i64,
            summary: format!("{} ({})", module_name, qc_level.display_label()),
            target_goals: vec![],
            provenance: seq_provenance.clone(),
        });

        sequences.push(TaskSequence {
            id: seq_id.clone(),
            node_id,
            title: title.clone(),
            qc_level,
            cefr_band,
            register: overlay
                .map(|o| o.register)
                .unwrap_or(CurriculumRegister::Mixed),
            communicative_goals: vec![],
            linguistic_targets: vec![],
            scenario_overlay_en: overlay.map(|o| o.overlay_en.to_string()),
            overlay_provenance: overlay_prov,
            activity_pdf_url: act_url_opt.clone(),
            guide_pdf_url: guide_url_opt.clone(),
            provenance: seq_provenance.clone(),
        });

        let act_sections = split_pdf_sections(&act_text);
        let guide_sections = split_pdf_sections(&guide_text);
        let mut guide_by_head: HashMap<String, String> = HashMap::new();
        for (h, b) in guide_sections {
            let norm_h = h
                .split(':')
                .next()
                .unwrap_or(&h)
                .trim()
                .to_ascii_lowercase();
            guide_by_head.insert(norm_h, b);
        }

        if act_url_opt.is_none() {
            parse_review_queue.push(ParseReviewEntry {
                id: format!("rev_{pair_key}_missing_activity"),
                source_name: format!("Francium Missing Activity PDF: {title}"),
                source_url: primary_url.to_string(),
                checksum_sha256: guide_sha.clone(),
                reason: "Sequence has a Teacher Guide PDF but no linked Activity/Fiche PDF on the index pages".into(),
                raw_extracted_text: guide_text.chars().take(2000).collect(),
                status: "pending".into(),
                created_at: now,
            });
        } else if act_sections.is_empty() && !act_text.is_empty() {
            parse_review_queue.push(ParseReviewEntry {
                id: format!("rev_{pair_key}_sections"),
                source_name: format!("Francium Sections: {title}"),
                source_url: primary_url.to_string(),
                checksum_sha256: act_sha.clone(),
                reason: "Could not split standard Francium task headings cleanly; stored raw text for review".into(),
                raw_extracted_text: act_text.chars().take(4000).collect(),
                status: "pending".into(),
                created_at: now,
            });
        } else if !act_sections.is_empty() {
            pdf_pairs_parsed += 1;
            for (s_idx, (heading, body)) in act_sections.into_iter().enumerate() {
                if validate_human_provenance(&body, &seq_provenance).is_err() {
                    continue;
                }
                let norm_h = heading
                    .split(':')
                    .next()
                    .unwrap_or(&heading)
                    .trim()
                    .to_ascii_lowercase();
                let matched_guide = guide_by_head.get(&norm_h).cloned();
                let is_fin_session_a2 = pair_key.contains("fin-de-la-session")
                    && (heading.contains("préparatoire 2") || s_idx == 1);
                let item_id = format!("ti_{pair_key}_{}", s_idx + 1);

                if let Some(g_body) = matched_guide.as_deref() {
                    if !extract_fixed_keys_from_guide(g_body).is_empty() {
                        parse_review_queue.push(ParseReviewEntry {
                            id: format!("rev_{item_id}_scope"),
                            source_name: format!("Francium: {title} — {heading}"),
                            source_url: guide_url_opt.as_deref().unwrap_or(primary_url).to_string(),
                            checksum_sha256: guide_sha.clone(),
                            reason: "Guide subanswers need question-level matching before grading"
                                .into(),
                            raw_extracted_text: g_body.to_owned(),
                            status: "pending".into(),
                            created_at: now,
                        });
                    }
                }

                task_items.push(TaskItem {
                    id: item_id,
                    sequence_id: seq_id.clone(),
                    item_order: (s_idx + 1) as i64,
                    title: heading,
                    skill_modality: detect_modality(&body),
                    scoring_mode: ScoringMode::ModelCompared,
                    register: overlay
                        .map(|o| o.register)
                        .unwrap_or(CurriculumRegister::Mixed),
                    activity_payload: body,
                    guide_payload: matched_guide,
                    expected_answer_keys: vec![],
                    deterministic_check: if is_fin_session_a2 {
                        Some(DeterministicCheckKind::ImperativeAndRegisterConsistency)
                    } else {
                        None
                    },
                    provenance: seq_provenance.clone(),
                });
            }
        }

        manifest_entries.push(FranciumManifestEntry {
            id: seq_id,
            title,
            module_name,
            qc_level,
            cefr_band,
            communicative_goals: vec![],
            linguistic_targets: vec![],
            activity_pdf_url: act_url_opt.clone(),
            guide_pdf_url: guide_url_opt.clone(),
            scenario_overlay_en: overlay.map(|o| o.overlay_en.to_string()),
            in_cartographie: false,
        });
    }

    // Merge Cartographie entries that are not yet paired as standalone PDFs
    let existing_titles: BTreeSet<String> = manifest_entries
        .iter()
        .map(|e| e.title.to_ascii_lowercase())
        .collect();
    for c_row in &cartographie_rows {
        let lower_t = c_row.title.to_ascii_lowercase();
        let matched_existing = existing_titles
            .iter()
            .any(|t| t.contains(&lower_t) || lower_t.contains(t));
        if !matched_existing {
            manifest_entries.push(FranciumManifestEntry {
                id: format!(
                    "carto_{}_{}",
                    c_row.qc_level.as_str(),
                    &sha256_hex(c_row.title.as_bytes())[..10]
                ),
                title: c_row.title.clone(),
                module_name: "Francium Cartographie".into(),
                qc_level: c_row.qc_level,
                cefr_band: c_row.qc_level.cefr_band(),
                communicative_goals: vec![c_row.indicator.clone()],
                linguistic_targets: vec![],
                activity_pdf_url: None,
                guide_pdf_url: None,
                scenario_overlay_en: None,
                in_cartographie: true,
            });
        }
    }

    let manifest = FranciumManifest {
        attribution: FRANCIUM_ATTRIBUTION.to_string(),
        license: FRANCIUM_LICENSE.to_string(),
        cartographie_url: CARTOGRAPHIE_URL.to_string(),
        generated_at: now,
        total_sequences: manifest_entries.len(),
        cartographie_sequences_indexed: cartographie_rows.len(),
        entries: manifest_entries,
    };

    tokio::fs::write(
        output_dir.join("manifest.json"),
        serde_json::to_string_pretty(&manifest)?,
    )
    .await?;

    let batch = CurriculumIngestBatch {
        nodes,
        sequences,
        task_items,
        verified_answers: vec![],
        content_gaps: vec![],
        parse_review_entries: parse_review_queue.clone(),
    };

    tokio::fs::write(
        output_dir.join("sequences.json"),
        serde_json::to_string_pretty(&batch)?,
    )
    .await?;

    tokio::fs::write(
        output_dir.join("parse_review_queue.json"),
        serde_json::to_string_pretty(&parse_review_queue)?,
    )
    .await?;

    if let Some(client) = upload_client {
        client.post_curriculum_batch(&batch).await?;
    }

    let parse_review_urls = parse_review_queue
        .iter()
        .map(|r| r.source_url.clone())
        .collect();

    Ok(FranciumSyncReport {
        cartographie_sequences_indexed: cartographie_rows.len(),
        total_manifest_sequences: manifest.total_sequences,
        pdf_pairs_fetched_and_parsed: pdf_pairs_parsed,
        task_items_extracted: batch.task_items.len(),
        parse_review_queue_count: parse_review_queue.len(),
        parse_review_urls,
    })
}
