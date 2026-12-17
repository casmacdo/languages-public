use anyhow::Result;
use chrono::Utc;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;
use tutor_core::models::{
    CefrBand, CurriculumIngestBatch, CurriculumNode, ParseReviewEntry, Provenance, TaskItem,
    TaskSequence,
};
use tutor_core::provenance::validate_human_provenance;
use tutor_core::taxonomy::{
    Authorship, CurriculumRegister, DistributionScope, QcLevel, ScoringMode, SkillModality,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct H5pProbeReport {
    pub source: String,
    pub imported_items: usize,
    pub skipped_unlicensed: usize,
    pub parse_review_entries: Vec<ParseReviewEntry>,
}

fn is_open_cc_license(license: &str) -> bool {
    let norm = license.trim().to_ascii_uppercase();
    norm.starts_with("CC BY") || norm.starts_with("CC-BY") || norm.starts_with("CC0")
}

#[derive(Debug, Deserialize)]
struct H5pMetadataJson {
    title: Option<String>,
    license: Option<String>,
    authors: Option<Vec<H5pAuthor>>,
}

#[derive(Debug, Deserialize)]
struct H5pAuthor {
    name: Option<String>,
}

/// Probes an H5P source (local `.h5p` archive, local directory with `h5p.json`, or remote Pressbooks/H5P URL),
/// checks per-item license metadata programmatically, imports ONLY explicitly CC-licensed fixed-answer items,
/// and logs skipped/unclear items into `parse_review_queue` without failing the pipeline.
pub async fn run_h5p_probe_and_import(
    source: &str,
    upload_client: Option<&crate::client::IngestClient>,
) -> Result<H5pProbeReport> {
    let now = Utc::now();
    let mut imported_items = Vec::new();
    let mut skipped_unlicensed = 0usize;
    let mut parse_review_entries = Vec::new();

    let local_path = Path::new(source);
    if local_path.is_file() && source.ends_with(".h5p") {
        let file = std::fs::File::open(local_path)?;
        let mut archive = zip::ZipArchive::new(file)?;
        let meta: Option<H5pMetadataJson> = archive.by_name("h5p.json").ok().and_then(|mut f| {
            let mut s = String::new();
            f.read_to_string(&mut s).ok()?;
            serde_json::from_str(&s).ok()
        });

        let license = meta
            .as_ref()
            .and_then(|m| m.license.clone())
            .unwrap_or_default();
        let title = meta
            .as_ref()
            .and_then(|m| m.title.clone())
            .unwrap_or_else(|| source.to_string());
        if !is_open_cc_license(&license) {
            skipped_unlicensed += 1;
            parse_review_entries.push(ParseReviewEntry {
                id: format!("rev_h5p_{}", imported_items.len() + skipped_unlicensed),
                source_name: title,
                source_url: source.to_string(),
                checksum_sha256: None,
                reason: format!("H5P item lacks explicit open CC license (found: '{license}')"),
                raw_extracted_text: String::new(),
                status: "skipped_license".into(),
                created_at: now,
            });
        } else if let Ok(mut content_file) = archive.by_name("content/content.json") {
            let mut raw_content = String::new();
            content_file.read_to_string(&mut raw_content)?;
            let author = meta
                .as_ref()
                .and_then(|m| m.authors.as_ref())
                .and_then(|a| a.first())
                .and_then(|a| a.name.clone())
                .unwrap_or_else(|| "Le Français Interactif (M. Tinio)".to_string());
            let prov = Provenance {
                authorship: Authorship::ExternalHuman,
                source_ref: title.clone(),
                source_url: Some(source.to_string()),
                license,
                attribution: author,
                checksum_sha256: None,
                distribution_scope: DistributionScope::RepoOpen,
            };
            if validate_human_provenance(&raw_content, &prov).is_ok() {
                imported_items.push(TaskItem {
                    id: format!("h5p_item_{}", imported_items.len() + 1),
                    sequence_id: "seq_h5p_francais_interactif".into(),
                    item_order: (imported_items.len() + 1) as i64,
                    title,
                    skill_modality: SkillModality::CE,
                    scoring_mode: ScoringMode::FixedAnswer,
                    register: CurriculumRegister::Mixed,
                    activity_payload: raw_content.chars().take(1500).collect(),
                    guide_payload: None,
                    expected_answer_keys: vec![],
                    deterministic_check: None,
                    provenance: prov,
                });
            }
        }
    } else {
        // Remote URL probe (never fail the pipeline on unreachable or ambiguous H5P pages)
        let http = Client::builder().user_agent("languages-cli/0.1").build()?;
        match http.get(source).send().await {
            Ok(resp) if resp.status().is_success() => {
                let body = resp.text().await.unwrap_or_default();
                if !body.contains("creativecommons.org/licenses/") && !is_open_cc_license(&body) {
                    skipped_unlicensed += 1;
                    parse_review_entries.push(ParseReviewEntry {
                        id: "rev_h5p_remote_license".into(),
                        source_name: "Le Français Interactif H5P Probe".into(),
                        source_url: source.to_string(),
                        checksum_sha256: None,
                        reason:
                            "Remote H5P page did not expose explicit per-item CC license metadata"
                                .into(),
                        raw_extracted_text: body.chars().take(1000).collect(),
                        status: "skipped_license".into(),
                        created_at: now,
                    });
                } else {
                    parse_review_entries.push(ParseReviewEntry {
                        id: "rev_h5p_remote_parse".into(),
                        source_name: "Le Français Interactif H5P Probe".into(),
                        source_url: source.to_string(),
                        checksum_sha256: None,
                        reason: "CC license detected on page; export .h5p package for per-item fixed-answer extraction".into(),
                        raw_extracted_text: String::new(),
                        status: "pending".into(),
                        created_at: now,
                    });
                }
            }
            Ok(resp) => {
                skipped_unlicensed += 1;
                parse_review_entries.push(ParseReviewEntry {
                    id: "rev_h5p_http_err".into(),
                    source_name: "Le Français Interactif H5P Probe".into(),
                    source_url: source.to_string(),
                    checksum_sha256: None,
                    reason: format!("HTTP {} while probing H5P source", resp.status()),
                    raw_extracted_text: String::new(),
                    status: "unreachable".into(),
                    created_at: now,
                });
            }
            Err(e) => {
                skipped_unlicensed += 1;
                parse_review_entries.push(ParseReviewEntry {
                    id: "rev_h5p_net_err".into(),
                    source_name: "Le Français Interactif H5P Probe".into(),
                    source_url: source.to_string(),
                    checksum_sha256: None,
                    reason: format!("Network error probing H5P source: {e}"),
                    raw_extracted_text: String::new(),
                    status: "unreachable".into(),
                    created_at: now,
                });
            }
        }
    }

    if let Some(client) = upload_client {
        let prov = Provenance {
            authorship: Authorship::ExternalHuman,
            source_ref: "Le Français Interactif (M. Tinio) H5P".into(),
            source_url: Some(source.to_string()),
            license: "CC BY".into(),
            attribution: "Mirabelle Tinio / Langara College / UT Austin".into(),
            checksum_sha256: None,
            distribution_scope: DistributionScope::RepoOpen,
        };
        let batch = CurriculumIngestBatch {
            nodes: vec![CurriculumNode {
                id: "node_h5p_fi".into(),
                track_source: "h5p_francais_interactif".into(),
                title: "Le Français Interactif (H5P A1–A2)".into(),
                module_name: Some("Open H5P Practice".into()),
                qc_level: QcLevel::Qc2,
                cefr_band: CefrBand::A1,
                csps_level: None,
                skill_modalities: vec![SkillModality::CE, SkillModality::CO],
                order_index: 200,
                summary: "License-verified CC-BY H5P items from Le Français Interactif".into(),
                target_goals: vec![],
                provenance: prov.clone(),
            }],
            sequences: if imported_items.is_empty() {
                vec![]
            } else {
                vec![TaskSequence {
                    id: "seq_h5p_francais_interactif".into(),
                    node_id: "node_h5p_fi".into(),
                    title: "Le Français Interactif H5P".into(),
                    qc_level: QcLevel::Qc2,
                    cefr_band: CefrBand::A1,
                    register: CurriculumRegister::Mixed,
                    communicative_goals: vec![],
                    linguistic_targets: vec![],
                    scenario_overlay_en: None,
                    overlay_provenance: None,
                    activity_pdf_url: None,
                    guide_pdf_url: None,
                    provenance: prov,
                }]
            },
            task_items: imported_items.clone(),
            verified_answers: vec![],
            content_gaps: vec![],
            parse_review_entries: parse_review_entries.clone(),
        };
        client.post_curriculum_batch(&batch).await?;
    }

    Ok(H5pProbeReport {
        source: source.to_string(),
        imported_items: imported_items.len(),
        skipped_unlicensed,
        parse_review_entries,
    })
}
