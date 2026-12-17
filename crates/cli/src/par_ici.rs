use anyhow::Result;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use tokio::process::Command;
use tutor_core::models::{
    CefrBand, CurriculumIngestBatch, CurriculumNode, ParseReviewEntry, Provenance, TaskItem,
    TaskSequence,
};
use tutor_core::provenance::validate_human_provenance;
use tutor_core::taxonomy::{
    Authorship, CurriculumRegister, DistributionScope, QcLevel, ScoringMode, SkillModality,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum ParIciLevel {
    A1,
    A2,
    B1,
    B2,
    CoA2,
}

impl ParIciLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::A1 => "a1",
            Self::A2 => "a2",
            Self::B1 => "b1",
            Self::B2 => "b2",
            Self::CoA2 => "co-a2",
        }
    }

    pub const fn default_qc(self) -> QcLevel {
        match self {
            Self::A1 => QcLevel::Qc1,
            Self::A2 | Self::CoA2 => QcLevel::Qc3,
            Self::B1 => QcLevel::Qc5,
            Self::B2 => QcLevel::Qc7,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParIciPrivateImportReport {
    pub level: String,
    pub files_scanned: usize,
    pub task_items_imported: usize,
    pub audio_files_indexed: usize,
    pub parse_review_count: usize,
    pub output_manifest: String,
}

/// Public syllabus skeleton for *Par ici Méthode de français* A1-B2 and *Compréhension orale A2*
/// using strictly public publisher/TOC metadata (zero fabricated French).
pub fn build_par_ici_public_spine() -> Vec<CurriculumNode> {
    struct Spec {
        id: &'static str,
        title: &'static str,
        qc: QcLevel,
        cefr: CefrBand,
        order: i64,
        summary: &'static str,
        url: &'static str,
        modalities: &'static [SkillModality],
    }

    let specs = [
        Spec {
            id: "node_par_ici_a1",
            title: "Par ici — Méthode de français A1 (16 episodes, 31 goals, 134 audio slots)",
            qc: QcLevel::Qc1,
            cefr: CefrBand::A1,
            order: 101,
            summary: "Public syllabus skeleton: 4 seasons (Automne/Hiver/Printemps/Été), 16 scripted episodes, 134 audio track slots.",
            url: "https://www.editionsmd.com/",
            modalities: &[SkillModality::CO, SkillModality::PO, SkillModality::CE, SkillModality::PE],
        },
        Spec {
            id: "node_par_ici_a2",
            title: "Par ici — Méthode de français A2 (26 episodes, 68 goals, 96 audio slots)",
            qc: QcLevel::Qc3,
            cefr: CefrBand::A2,
            order: 102,
            summary: "Public syllabus skeleton: 26 everyday Montréal/Québec episodes, 68 communication goals, 96 audio track slots, 4 progress projects.",
            url: "https://www.editionsmd.com/",
            modalities: &[SkillModality::CO, SkillModality::PO, SkillModality::CE, SkillModality::PE],
        },
        Spec {
            id: "node_par_ici_co_a2",
            title: "Par ici — Compréhension orale A2 (210 exercises, 273 audio track slots)",
            qc: QcLevel::Qc4,
            cefr: CefrBand::A2,
            order: 103,
            summary: "Public syllabus skeleton: 210 spoken Québec French listening comprehension exercise slots and 273 audio track slots.",
            url: "https://www.editionsmd.com/",
            modalities: &[SkillModality::CO],
        },
        Spec {
            id: "node_par_ici_b1",
            title: "Par ici — Méthode de français B1 (20 episodes, 54 goals, 96 audio slots)",
            qc: QcLevel::Qc5,
            cefr: CefrBand::B1,
            order: 104,
            summary: "Public syllabus skeleton: 20 episodes, 54 communication goals, 96 audio track slots, 4 progress projects.",
            url: "https://www.editionsmd.com/",
            modalities: &[SkillModality::CO, SkillModality::PO, SkillModality::CE, SkillModality::PE],
        },
        Spec {
            id: "node_par_ici_b2",
            title: "Par ici — Méthode de français B2 (8 episodes, 39 goals, 80 audio slots)",
            qc: QcLevel::Qc7,
            cefr: CefrBand::B2,
            order: 105,
            summary: "Public syllabus skeleton: 8 episodes, 39 communication goals, 80 audio track slots, authentic formal/informal Québec situations.",
            url: "https://www.editionsmd.com/",
            modalities: &[SkillModality::CO, SkillModality::PO, SkillModality::CE, SkillModality::PE],
        },
    ];

    specs
        .into_iter()
        .map(|s| CurriculumNode {
            id: s.id.into(),
            track_source: "par_ici_public_spine".into(),
            title: s.title.into(),
            module_name: Some("Par ici (Éditions MD)".into()),
            qc_level: s.qc,
            cefr_band: s.cefr,
            csps_level: None,
            skill_modalities: s.modalities.to_vec(),
            order_index: s.order,
            summary: s.summary.into(),
            target_goals: vec![],
            provenance: Provenance {
                authorship: Authorship::ExternalHuman,
                source_ref: format!("Éditions MD Public Catalog ({})", s.title),
                source_url: Some(s.url.into()),
                license: "Commercial Textbook (Public TOC Metadata Only)".into(),
                attribution: "Éditions MD / Groupe HMH".into(),
                checksum_sha256: None,
                distribution_scope: DistributionScope::RepoOpen,
            },
        })
        .collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

/// Deterministic transcript masking for verbatim human-authored transcripts (no AI rewriting).
/// Masks every 5th content word (>= 4 chars) into a fixed-answer cloze item.
fn build_verbatim_cloze_mask(transcript: &str) -> Option<(String, Vec<String>)> {
    let words: Vec<&str> = transcript.split_whitespace().collect();
    if words.len() < 4 {
        return None;
    }
    let mut masked_parts = Vec::with_capacity(words.len());
    let mut keys = Vec::new();
    for (idx, w) in words.iter().enumerate() {
        let clean = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '-');
        if idx % 5 == 3 && clean.chars().count() >= 4 && keys.len() < 3 {
            masked_parts.push("_____".to_string());
            keys.push(clean.to_string());
        } else {
            masked_parts.push((*w).to_string());
        }
    }
    if keys.is_empty() {
        None
    } else {
        Some((masked_parts.join(" "), keys))
    }
}

/// Imports purchased local *Par ici* PDFs, `.txt` transcripts, and audio files into git-ignored
/// `data/par-ici-private/<level>/` and optionally uploads privately to Worker `/api/ingest/curriculum`.
pub async fn run_par_ici_import(
    level: ParIciLevel,
    local_dir: &Path,
    upload_client: Option<&crate::client::IngestClient>,
) -> Result<ParIciPrivateImportReport> {
    if !local_dir.exists() {
        anyhow::bail!(
            "Local Par ici directory does not exist: {}",
            local_dir.display()
        );
    }

    let now = Utc::now();
    let qc_level = level.default_qc();
    let cefr_band = qc_level.cefr_band();
    let out_dir = Path::new("data/par-ici-private").join(level.as_str());
    tokio::fs::create_dir_all(&out_dir).await?;

    let mut files_scanned = 0usize;
    let mut audio_files_indexed = 0usize;
    let mut sequences = Vec::new();
    let mut task_items = Vec::new();
    let mut parse_review_entries = Vec::new();

    let mut rd = tokio::fs::read_dir(local_dir).await?;
    let mut paths = Vec::new();
    while let Some(entry) = rd.next_entry().await? {
        paths.push(entry.path());
    }
    paths.sort();

    for path in paths {
        if !path.is_file() {
            continue;
        }
        files_scanned += 1;
        let fname = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file")
            .to_string();
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        if matches!(ext.as_str(), "mp3" | "wav" | "m4a" | "ogg" | "opus") {
            audio_files_indexed += 1;
            continue;
        }

        if !matches!(ext.as_str(), "txt" | "pdf") {
            continue;
        }

        let bytes = tokio::fs::read(&path).await?;
        let checksum = sha256_hex(&bytes);
        let extracted = if ext == "txt" {
            String::from_utf8_lossy(&bytes).to_string()
        } else {
            let out = Command::new("pdftotext")
                .arg("-layout")
                .arg(&path)
                .arg("-")
                .output()
                .await?;
            if !out.status.success() {
                parse_review_entries.push(ParseReviewEntry {
                    id: format!("rev_parici_{}", &checksum[..12]),
                    source_name: format!("Par ici {} ({fname})", level.as_str()),
                    source_url: path.display().to_string(),
                    checksum_sha256: Some(checksum),
                    reason: format!("pdftotext exited with {}", out.status),
                    raw_extracted_text: String::new(),
                    status: "pending".into(),
                    created_at: now,
                });
                continue;
            }
            String::from_utf8_lossy(&out.stdout).to_string()
        };

        if extracted.trim().is_empty() {
            parse_review_entries.push(ParseReviewEntry {
                id: format!("rev_parici_{}", &checksum[..12]),
                source_name: format!("Par ici {} ({fname})", level.as_str()),
                source_url: path.display().to_string(),
                checksum_sha256: Some(checksum),
                reason: "Empty extracted text".into(),
                raw_extracted_text: String::new(),
                status: "pending".into(),
                created_at: now,
            });
            continue;
        }

        let prov = Provenance {
            authorship: Authorship::ExternalHuman,
            source_ref: format!("Par ici {} — {fname}", level.as_str()),
            source_url: None,
            license: "Commercial Personal License (Private Local Only)".into(),
            attribution: "Éditions MD — Par ici".into(),
            checksum_sha256: Some(checksum.clone()),
            distribution_scope: DistributionScope::PrivateLocal,
        };
        validate_human_provenance(&extracted, &prov)?;

        let seq_id = format!("seq_parici_{}_{}", level.as_str(), &checksum[..10]);
        let node_id = match level {
            ParIciLevel::A1 => "node_par_ici_a1",
            ParIciLevel::A2 => "node_par_ici_a2",
            ParIciLevel::CoA2 => "node_par_ici_co_a2",
            ParIciLevel::B1 => "node_par_ici_b1",
            ParIciLevel::B2 => "node_par_ici_b2",
        };
        sequences.push(TaskSequence {
            id: seq_id.clone(),
            node_id: node_id.into(),
            title: fname.clone(),
            qc_level,
            cefr_band,
            register: CurriculumRegister::Mixed,
            communicative_goals: vec![],
            linguistic_targets: vec![],
            scenario_overlay_en: None,
            overlay_provenance: None,
            activity_pdf_url: None,
            guide_pdf_url: None,
            provenance: prov.clone(),
        });

        for (idx, line) in extracted
            .lines()
            .map(str::trim)
            .filter(|l| l.len() >= 25)
            .take(20)
            .enumerate()
        {
            if let Some((masked, keys)) = build_verbatim_cloze_mask(line) {
                validate_human_provenance(&masked, &prov)?;
                task_items.push(TaskItem {
                    id: format!("ti_parici_{}_{}", &checksum[..10], idx + 1),
                    sequence_id: seq_id.clone(),
                    item_order: (idx + 1) as i64,
                    title: format!("{fname} — Verbatim Cloze {}", idx + 1),
                    skill_modality: SkillModality::CO,
                    scoring_mode: ScoringMode::FixedAnswer,
                    register: CurriculumRegister::Mixed,
                    activity_payload: masked,
                    guide_payload: Some(line.to_string()),
                    expected_answer_keys: keys,
                    deterministic_check: None,
                    provenance: prov.clone(),
                });
            }
        }
    }

    let batch = CurriculumIngestBatch {
        nodes: build_par_ici_public_spine(),
        sequences,
        task_items: task_items.clone(),
        verified_answers: vec![],
        content_gaps: vec![],
        parse_review_entries: parse_review_entries.clone(),
    };

    let manifest_path = out_dir.join("private_manifest.json");
    tokio::fs::write(&manifest_path, serde_json::to_string_pretty(&batch)?).await?;

    if let Some(client) = upload_client {
        client.post_curriculum_batch(&batch).await?;
    }

    Ok(ParIciPrivateImportReport {
        level: level.as_str().to_string(),
        files_scanned,
        task_items_imported: task_items.len(),
        audio_files_indexed,
        parse_review_count: parse_review_entries.len(),
        output_manifest: manifest_path.display().to_string(),
    })
}
