use super::*;

// --- A1-C2 Montréal Curriculum, Provenance-Gated Writes & Practice Tables ---

fn row_provenance(
    authorship: &str,
    source_ref: String,
    source_url: Option<String>,
    license: String,
    attribution: String,
    checksum_sha256: Option<String>,
    distribution_scope: &str,
) -> Result<Provenance> {
    Ok(Provenance {
        authorship: authorship.parse::<Authorship>().map_err(Error::RustError)?,
        source_ref,
        source_url,
        license,
        attribution,
        checksum_sha256,
        distribution_scope: distribution_scope
            .parse::<DistributionScope>()
            .map_err(Error::RustError)?,
    })
}

#[derive(Deserialize)]
struct NodeRow {
    id: String,
    track_source: String,
    title: String,
    module_name: Option<String>,
    qc_level: String,
    cefr_band: String,
    csps_level: Option<String>,
    skill_modalities_json: String,
    order_index: i64,
    summary: String,
    target_goals_json: String,
    authorship: String,
    source_ref: String,
    source_url: Option<String>,
    license: String,
    attribution: String,
    checksum_sha256: Option<String>,
    distribution_scope: String,
}

impl TryFrom<NodeRow> for CurriculumNode {
    type Error = Error;
    fn try_from(r: NodeRow) -> Result<Self> {
        let skill_modalities: Vec<SkillModality> =
            serde_json::from_str(&r.skill_modalities_json).unwrap_or_default();
        let target_goals: Vec<String> =
            serde_json::from_str(&r.target_goals_json).unwrap_or_default();
        Ok(Self {
            id: r.id,
            track_source: r.track_source,
            title: r.title,
            module_name: r.module_name,
            qc_level: r.qc_level.parse::<QcLevel>().map_err(Error::RustError)?,
            cefr_band: r.cefr_band.parse::<CefrBand>().map_err(Error::RustError)?,
            csps_level: r
                .csps_level
                .as_deref()
                .map(|s| s.parse::<CspsLevel>().map_err(Error::RustError))
                .transpose()?,
            skill_modalities,
            order_index: r.order_index,
            summary: r.summary,
            target_goals,
            provenance: row_provenance(
                &r.authorship,
                r.source_ref,
                r.source_url,
                r.license,
                r.attribution,
                r.checksum_sha256,
                &r.distribution_scope,
            )?,
        })
    }
}

#[derive(Deserialize)]
struct SequenceRow {
    id: String,
    node_id: String,
    title: String,
    qc_level: String,
    cefr_band: String,
    register: String,
    communicative_goals_json: String,
    linguistic_targets_json: String,
    scenario_overlay_en: Option<String>,
    overlay_provenance_json: Option<String>,
    activity_pdf_url: Option<String>,
    guide_pdf_url: Option<String>,
    authorship: String,
    source_ref: String,
    source_url: Option<String>,
    license: String,
    attribution: String,
    checksum_sha256: Option<String>,
    distribution_scope: String,
}

impl TryFrom<SequenceRow> for TaskSequence {
    type Error = Error;
    fn try_from(r: SequenceRow) -> Result<Self> {
        Ok(Self {
            id: r.id,
            node_id: r.node_id,
            title: r.title,
            qc_level: r.qc_level.parse::<QcLevel>().map_err(Error::RustError)?,
            cefr_band: r.cefr_band.parse::<CefrBand>().map_err(Error::RustError)?,
            register: r
                .register
                .parse::<CurriculumRegister>()
                .map_err(Error::RustError)?,
            communicative_goals: serde_json::from_str(&r.communicative_goals_json)
                .unwrap_or_default(),
            linguistic_targets: serde_json::from_str(&r.linguistic_targets_json)
                .unwrap_or_default(),
            scenario_overlay_en: r.scenario_overlay_en,
            overlay_provenance: r
                .overlay_provenance_json
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok()),
            activity_pdf_url: r.activity_pdf_url,
            guide_pdf_url: r.guide_pdf_url,
            provenance: row_provenance(
                &r.authorship,
                r.source_ref,
                r.source_url,
                r.license,
                r.attribution,
                r.checksum_sha256,
                &r.distribution_scope,
            )?,
        })
    }
}

#[derive(Deserialize)]
struct TaskItemRow {
    id: String,
    sequence_id: String,
    item_order: i64,
    title: String,
    skill_modality: String,
    scoring_mode: String,
    register: String,
    activity_payload: String,
    guide_payload: Option<String>,
    expected_answer_keys_json: String,
    deterministic_check: Option<String>,
    authorship: String,
    source_ref: String,
    source_url: Option<String>,
    license: String,
    attribution: String,
    checksum_sha256: Option<String>,
    distribution_scope: String,
}

impl TryFrom<TaskItemRow> for TaskItem {
    type Error = Error;
    fn try_from(r: TaskItemRow) -> Result<Self> {
        // Legacy Francium imports treated individual subanswers as alternatives.
        let guide_only = r.sequence_id.starts_with("seq_francium_") && r.guide_payload.is_some();
        Ok(Self {
            id: r.id,
            sequence_id: r.sequence_id,
            item_order: r.item_order,
            title: r.title,
            skill_modality: r
                .skill_modality
                .parse::<SkillModality>()
                .map_err(Error::RustError)?,
            scoring_mode: if guide_only {
                ScoringMode::ModelCompared
            } else {
                r.scoring_mode
                    .parse::<ScoringMode>()
                    .map_err(Error::RustError)?
            },
            register: r
                .register
                .parse::<CurriculumRegister>()
                .map_err(Error::RustError)?,
            activity_payload: r.activity_payload,
            guide_payload: r.guide_payload,
            expected_answer_keys: if guide_only {
                vec![]
            } else {
                serde_json::from_str(&r.expected_answer_keys_json).unwrap_or_default()
            },
            deterministic_check: r
                .deterministic_check
                .as_deref()
                .map(|s| {
                    s.parse::<DeterministicCheckKind>()
                        .map_err(Error::RustError)
                })
                .transpose()?,
            provenance: row_provenance(
                &r.authorship,
                r.source_ref,
                r.source_url,
                r.license,
                r.attribution,
                r.checksum_sha256,
                &r.distribution_scope,
            )?,
        })
    }
}

#[derive(Deserialize)]
struct VerifiedModelAnswerRow {
    id: String,
    task_item_id: String,
    answer_text: String,
    notes: Option<String>,
    authorship: String,
    source_ref: String,
    source_url: Option<String>,
    license: String,
    attribution: String,
    checksum_sha256: Option<String>,
    distribution_scope: String,
    created_at: String,
}

impl TryFrom<VerifiedModelAnswerRow> for VerifiedModelAnswer {
    type Error = Error;
    fn try_from(r: VerifiedModelAnswerRow) -> Result<Self> {
        Ok(Self {
            id: r.id,
            task_item_id: r.task_item_id,
            answer_text: r.answer_text,
            notes: r.notes,
            provenance: row_provenance(
                &r.authorship,
                r.source_ref,
                r.source_url,
                r.license,
                r.attribution,
                r.checksum_sha256,
                &r.distribution_scope,
            )?,
            created_at: parse_rfc3339(&r.created_at)?,
        })
    }
}

#[derive(Deserialize)]
struct MissedPhraseRow {
    id: String,
    french_phrase: String,
    spoken_form: Option<String>,
    english_gloss: String,
    qc_level: String,
    audio_clip_ref: Option<String>,
    loop_start_ms: Option<u64>,
    loop_end_ms: Option<u64>,
    stability: f64,
    difficulty: f64,
    reps: u32,
    lapses: u32,
    state: String,
    last_review_at: Option<String>,
    next_review_at: Option<String>,
    authorship: String,
    source_ref: String,
    source_url: Option<String>,
    license: String,
    attribution: String,
    checksum_sha256: Option<String>,
    distribution_scope: String,
    created_at: String,
}

impl TryFrom<MissedPhraseRow> for MissedPhrase {
    type Error = Error;
    fn try_from(r: MissedPhraseRow) -> Result<Self> {
        Ok(Self {
            id: r.id,
            french_phrase: r.french_phrase,
            spoken_form: r.spoken_form,
            english_gloss: r.english_gloss,
            qc_level: r.qc_level.parse::<QcLevel>().map_err(Error::RustError)?,
            audio_clip_ref: r.audio_clip_ref,
            loop_start_ms: r.loop_start_ms,
            loop_end_ms: r.loop_end_ms,
            stability: r.stability,
            difficulty: r.difficulty,
            reps: r.reps,
            lapses: r.lapses,
            state: r.state.parse::<CardState>().map_err(Error::RustError)?,
            last_review_at: parse_opt_rfc3339(r.last_review_at)?,
            next_review_at: parse_opt_rfc3339(r.next_review_at)?,
            provenance: row_provenance(
                &r.authorship,
                r.source_ref,
                r.source_url,
                r.license,
                r.attribution,
                r.checksum_sha256,
                &r.distribution_scope,
            )?,
            created_at: parse_rfc3339(&r.created_at)?,
        })
    }
}

#[derive(Deserialize)]
struct SpeakingAttemptRow {
    id: String,
    sequence_id: Option<String>,
    qc_level: String,
    sprint_round: String,
    duration_secs: f64,
    audio_r2_key: Option<String>,
    self_transcript: Option<String>,
    hesitation_notes: Option<String>,
    conflict_explained: i64,
    specific_alternative: i64,
    followup_answered: i64,
    plan_confirmed: i64,
    acoustic_metrics_json: Option<String>,
    #[serde(default)]
    objective_id: Option<String>,
    #[serde(default)]
    content_ref: Option<String>,
    #[serde(default)]
    content_type: Option<String>,
    #[serde(default)]
    skill_id: Option<String>,
    created_at: String,
}

impl TryFrom<SpeakingAttemptRow> for SpeakingAttempt {
    type Error = Error;
    fn try_from(r: SpeakingAttemptRow) -> Result<Self> {
        Ok(Self {
            id: r.id,
            sequence_id: r.sequence_id,
            qc_level: r.qc_level.parse::<QcLevel>().map_err(Error::RustError)?,
            sprint_round: r
                .sprint_round
                .parse::<SpeakingSprintRound>()
                .map_err(Error::RustError)?,
            duration_secs: r.duration_secs,
            audio_r2_key: r.audio_r2_key,
            self_transcript: r.self_transcript,
            hesitation_notes: r.hesitation_notes,
            rubric: CommunicativeRubric {
                conflict_explained: r.conflict_explained != 0,
                specific_alternative: r.specific_alternative != 0,
                followup_answered: r.followup_answered != 0,
                plan_confirmed: r.plan_confirmed != 0,
            },
            acoustic_metrics_json: r.acoustic_metrics_json,
            objective_id: r.objective_id,
            content_ref: r.content_ref,
            content_type: r.content_type,
            skill_id: r.skill_id,
            created_at: parse_rfc3339(&r.created_at)?,
        })
    }
}

#[derive(Deserialize)]
struct OralScheduleRow {
    sequence_id: String,
    qc_level: String,
    stage: u8,
    last_practiced_at: Option<String>,
    next_due_at: String,
    reps: u32,
}

impl TryFrom<OralScheduleRow> for OralScheduleState {
    type Error = Error;
    fn try_from(r: OralScheduleRow) -> Result<Self> {
        Ok(Self {
            sequence_id: r.sequence_id,
            qc_level: r.qc_level.parse::<QcLevel>().map_err(Error::RustError)?,
            stage: r.stage,
            last_practiced_at: parse_opt_rfc3339(r.last_practiced_at)?,
            next_due_at: parse_rfc3339(&r.next_due_at)?,
            reps: r.reps,
        })
    }
}

#[derive(Deserialize)]
struct ContentGapRow {
    id: String,
    missing_competency: String,
    qc_level: String,
    skill_modality: String,
    suggested_human_source: String,
    reason: String,
    resolved: i64,
    created_at: String,
}

impl TryFrom<ContentGapRow> for ContentGap {
    type Error = Error;
    fn try_from(r: ContentGapRow) -> Result<Self> {
        Ok(Self {
            id: r.id,
            missing_competency: r.missing_competency,
            qc_level: r.qc_level.parse::<QcLevel>().map_err(Error::RustError)?,
            skill_modality: r
                .skill_modality
                .parse::<SkillModality>()
                .map_err(Error::RustError)?,
            suggested_human_source: r.suggested_human_source,
            reason: r.reason,
            resolved: r.resolved != 0,
            created_at: parse_rfc3339(&r.created_at)?,
        })
    }
}

#[derive(Deserialize)]
struct ParseReviewRow {
    id: String,
    source_name: String,
    source_url: String,
    checksum_sha256: Option<String>,
    reason: String,
    raw_extracted_text: String,
    status: String,
    created_at: String,
}

impl TryFrom<ParseReviewRow> for ParseReviewEntry {
    type Error = Error;
    fn try_from(r: ParseReviewRow) -> Result<Self> {
        Ok(Self {
            id: r.id,
            source_name: r.source_name,
            source_url: r.source_url,
            checksum_sha256: r.checksum_sha256,
            reason: r.reason,
            raw_extracted_text: r.raw_extracted_text,
            status: r.status,
            created_at: parse_rfc3339(&r.created_at)?,
        })
    }
}

pub async fn insert_content_gap(db: &D1Database, gap: &ContentGap) -> Result<()> {
    db.prepare(
        "INSERT OR REPLACE INTO content_gaps \
         (id, missing_competency, qc_level, skill_modality, suggested_human_source, reason, resolved, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )
    .bind(&[
        js_str(&gap.id),
        js_str(&gap.missing_competency),
        js_str(gap.qc_level.as_str()),
        js_str(gap.skill_modality.as_str()),
        js_str(&gap.suggested_human_source),
        js_str(&gap.reason),
        js_bool(gap.resolved),
        js_str(&gap.created_at.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn upsert_curriculum_batch(
    db: &D1Database,
    batch: &CurriculumIngestBatch,
    now: DateTime<Utc>,
) -> Result<()> {
    // Hard provenance gate BEFORE any write
    for seq in &batch.sequences {
        if let Err((err, gap)) = validate_or_build_gap(
            &seq.title,
            &seq.provenance,
            format!("gap_prov_{}", seq.id),
            format!("Task sequence '{}'", seq.title),
            seq.qc_level,
            SkillModality::PO,
            seq.provenance.source_ref.clone(),
            now,
        ) {
            let _ = insert_content_gap(db, &gap).await;
            return Err(Error::RustError(format!(
                "Provenance rejected for sequence {}: {err}",
                seq.id
            )));
        }
    }
    for item in &batch.task_items {
        if let Err((err, gap)) = validate_or_build_gap(
            &item.activity_payload,
            &item.provenance,
            format!("gap_prov_{}", item.id),
            format!("Task item '{}'", item.title),
            QcLevel::Qc3,
            item.skill_modality,
            item.provenance.source_ref.clone(),
            now,
        ) {
            let _ = insert_content_gap(db, &gap).await;
            return Err(Error::RustError(format!(
                "Provenance rejected for task_item {}: {err}",
                item.id
            )));
        }
        if let Some(guide) = item.guide_payload.as_deref() {
            if let Err(err) = validate_human_provenance(guide, &item.provenance) {
                return Err(Error::RustError(format!(
                    "Provenance rejected for guide_payload {}: {err}",
                    item.id
                )));
            }
        }
    }
    for ans in &batch.verified_answers {
        if let Err(err) = validate_human_provenance(&ans.answer_text, &ans.provenance) {
            return Err(Error::RustError(format!(
                "Provenance rejected for verified_answer {}: {err}",
                ans.id
            )));
        }
    }

    // REPLACE deletes the parent first, cascading through schedules,
    // task attempts and answers even when re-importing the same course.
    let mut stmts = Vec::new();
    for n in &batch.nodes {
        let mod_json = serde_json::to_string(&n.skill_modalities).unwrap_or_else(|_| "[]".into());
        let goals_json = serde_json::to_string(&n.target_goals).unwrap_or_else(|_| "[]".into());
        stmts.push(
            db.prepare(
                "INSERT INTO curriculum_nodes \
                 (id, track_source, title, module_name, qc_level, cefr_band, csps_level, skill_modalities_json, \
                  order_index, summary, target_goals_json, authorship, source_ref, source_url, license, attribution, \
                  checksum_sha256, distribution_scope) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18) \
                 ON CONFLICT(id) DO UPDATE SET \
                 (track_source,title,module_name,qc_level,cefr_band,csps_level,skill_modalities_json, \
                  order_index,summary,target_goals_json,authorship,source_ref,source_url,license, \
                  attribution,checksum_sha256,distribution_scope) = \
                 (?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
            )
            .bind(&[
                js_str(&n.id),
                js_str(&n.track_source),
                js_str(&n.title),
                js_opt_str(n.module_name.as_deref()),
                js_str(n.qc_level.as_str()),
                js_str(n.cefr_band.as_str()),
                js_opt_str(n.csps_level.map(|c| c.as_str())),
                js_str(&mod_json),
                js_i64(n.order_index),
                js_str(&n.summary),
                js_str(&goals_json),
                js_str(n.provenance.authorship.as_str()),
                js_str(&n.provenance.source_ref),
                js_opt_str(n.provenance.source_url.as_deref()),
                js_str(&n.provenance.license),
                js_str(&n.provenance.attribution),
                js_opt_str(n.provenance.checksum_sha256.as_deref()),
                js_str(n.provenance.distribution_scope.as_str()),
            ])?,
        );
    }

    for s in &batch.sequences {
        let cg = serde_json::to_string(&s.communicative_goals).unwrap_or_else(|_| "[]".into());
        let lt = serde_json::to_string(&s.linguistic_targets).unwrap_or_else(|_| "[]".into());
        let ov_prov = s
            .overlay_provenance
            .as_ref()
            .and_then(|p| serde_json::to_string(p).ok());
        stmts.push(
            db.prepare(
                "INSERT INTO task_sequences \
                 (id, node_id, title, qc_level, cefr_band, register, communicative_goals_json, linguistic_targets_json, \
                  scenario_overlay_en, overlay_provenance_json, activity_pdf_url, guide_pdf_url, authorship, source_ref, \
                  source_url, license, attribution, checksum_sha256, distribution_scope) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19) \
                 ON CONFLICT(id) DO UPDATE SET \
                 (node_id,title,qc_level,cefr_band,register,communicative_goals_json,linguistic_targets_json, \
                  scenario_overlay_en,overlay_provenance_json,activity_pdf_url,guide_pdf_url,authorship, \
                  source_ref,source_url,license,attribution,checksum_sha256,distribution_scope) = \
                 (?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",
            )
            .bind(&[
                js_str(&s.id),
                js_str(&s.node_id),
                js_str(&s.title),
                js_str(s.qc_level.as_str()),
                js_str(s.cefr_band.as_str()),
                js_str(s.register.as_str()),
                js_str(&cg),
                js_str(&lt),
                js_opt_str(s.scenario_overlay_en.as_deref()),
                js_opt_str(ov_prov.as_deref()),
                js_opt_str(s.activity_pdf_url.as_deref()),
                js_opt_str(s.guide_pdf_url.as_deref()),
                js_str(s.provenance.authorship.as_str()),
                js_str(&s.provenance.source_ref),
                js_opt_str(s.provenance.source_url.as_deref()),
                js_str(&s.provenance.license),
                js_str(&s.provenance.attribution),
                js_opt_str(s.provenance.checksum_sha256.as_deref()),
                js_str(s.provenance.distribution_scope.as_str()),
            ])?,
        );
    }

    for ti in &batch.task_items {
        let keys_json =
            serde_json::to_string(&ti.expected_answer_keys).unwrap_or_else(|_| "[]".into());
        stmts.push(
            db.prepare(
                "INSERT INTO task_items \
                 (id, sequence_id, item_order, title, skill_modality, scoring_mode, register, activity_payload, \
                  guide_payload, expected_answer_keys_json, deterministic_check, authorship, source_ref, source_url, \
                  license, attribution, checksum_sha256, distribution_scope) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18) \
                 ON CONFLICT(id) DO UPDATE SET \
                 (sequence_id,item_order,title,skill_modality,scoring_mode,register,activity_payload, \
                  guide_payload,expected_answer_keys_json,deterministic_check,authorship,source_ref, \
                  source_url,license,attribution,checksum_sha256,distribution_scope) = \
                 (?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
            )
            .bind(&[
                js_str(&ti.id),
                js_str(&ti.sequence_id),
                js_i64(ti.item_order),
                js_str(&ti.title),
                js_str(ti.skill_modality.as_str()),
                js_str(ti.scoring_mode.as_str()),
                js_str(ti.register.as_str()),
                js_str(&ti.activity_payload),
                js_opt_str(ti.guide_payload.as_deref()),
                js_str(&keys_json),
                js_opt_str(ti.deterministic_check.map(|d| d.as_str())),
                js_str(ti.provenance.authorship.as_str()),
                js_str(&ti.provenance.source_ref),
                js_opt_str(ti.provenance.source_url.as_deref()),
                js_str(&ti.provenance.license),
                js_str(&ti.provenance.attribution),
                js_opt_str(ti.provenance.checksum_sha256.as_deref()),
                js_str(ti.provenance.distribution_scope.as_str()),
            ])?,
        );
    }

    for v in &batch.verified_answers {
        stmts.push(
            db.prepare(
                "INSERT OR REPLACE INTO verified_model_answers \
                 (id, task_item_id, answer_text, notes, authorship, source_ref, source_url, license, attribution, \
                  checksum_sha256, distribution_scope, created_at) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            )
            .bind(&[
                js_str(&v.id),
                js_str(&v.task_item_id),
                js_str(&v.answer_text),
                js_opt_str(v.notes.as_deref()),
                js_str(v.provenance.authorship.as_str()),
                js_str(&v.provenance.source_ref),
                js_opt_str(v.provenance.source_url.as_deref()),
                js_str(&v.provenance.license),
                js_str(&v.provenance.attribution),
                js_opt_str(v.provenance.checksum_sha256.as_deref()),
                js_str(v.provenance.distribution_scope.as_str()),
                js_str(&v.created_at.to_rfc3339()),
            ])?,
        );
    }

    for g in &batch.content_gaps {
        stmts.push(
            db.prepare(
                "INSERT INTO content_gaps \
                 (id, missing_competency, qc_level, skill_modality, suggested_human_source, reason, resolved, created_at) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8) \
                 ON CONFLICT(id) DO UPDATE SET \
                 (missing_competency,qc_level,skill_modality,suggested_human_source,reason,resolved) = \
                 (?2,?3,?4,?5,?6,?7) WHERE NOT (id GLOB 'gap_sofad_*' AND resolved = 1)",
            )
            .bind(&[
                js_str(&g.id),
                js_str(&g.missing_competency),
                js_str(g.qc_level.as_str()),
                js_str(g.skill_modality.as_str()),
                js_str(&g.suggested_human_source),
                js_str(&g.reason),
                js_bool(g.resolved),
                js_str(&g.created_at.to_rfc3339()),
            ])?,
        );
    }

    for r in &batch.parse_review_entries {
        stmts.push(
            db.prepare(
                "INSERT INTO parse_review_queue \
                 (id, source_name, source_url, checksum_sha256, reason, raw_extracted_text, status, created_at) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8) \
                 ON CONFLICT(id) DO UPDATE SET \
                 (source_name,source_url,checksum_sha256,reason,raw_extracted_text,status) = \
                 (?2,?3,?4,?5,?6,?7) WHERE NOT (id GLOB 'pr_sofad_*' AND status NOT IN ('pending','pending_review'))",
            )
            .bind(&[
                js_str(&r.id),
                js_str(&r.source_name),
                js_str(&r.source_url),
                js_opt_str(r.checksum_sha256.as_deref()),
                js_str(&r.reason),
                js_str(&r.raw_extracted_text),
                js_str(&r.status),
                js_str(&r.created_at.to_rfc3339()),
            ])?,
        );
    }

    run_batched(db, stmts).await
}

pub async fn list_curriculum_nodes(db: &D1Database) -> Result<Vec<CurriculumNode>> {
    let rows: Vec<NodeRow> = db
        .prepare("SELECT * FROM curriculum_nodes ORDER BY order_index ASC, qc_level ASC")
        .all()
        .await?
        .results()?;
    rows.into_iter().map(CurriculumNode::try_from).collect()
}

pub async fn list_task_sequences(
    db: &D1Database,
    qc_filter: Option<QcLevel>,
) -> Result<Vec<TaskSequence>> {
    let rows: Vec<SequenceRow> = if let Some(qc) = qc_filter {
        db.prepare("SELECT * FROM task_sequences WHERE qc_level = ?1 ORDER BY title ASC")
            .bind(&[js_str(qc.as_str())])?
            .all()
            .await?
            .results()?
    } else {
        db.prepare("SELECT * FROM task_sequences ORDER BY qc_level ASC, title ASC")
            .all()
            .await?
            .results()?
    };
    rows.into_iter().map(TaskSequence::try_from).collect()
}

pub async fn get_task_sequence(db: &D1Database, seq_id: &str) -> Result<Option<TaskSequence>> {
    let row: Option<SequenceRow> = db
        .prepare("SELECT * FROM task_sequences WHERE id = ?1")
        .bind(&[js_str(seq_id)])?
        .first(None)
        .await?;
    row.map(TaskSequence::try_from).transpose()
}

/// Only offer one source activity per sequence per day. A long workbook
/// should not displace all of the learner's retrieval practice.
pub async fn next_source_item(db: &D1Database, seq_id: &str) -> Result<Option<String>> {
    db.prepare(
        "SELECT i.id FROM task_items i WHERE i.sequence_id=?1 \
           AND NOT EXISTS (SELECT 1 FROM task_attempts a WHERE a.task_item_id=i.id) \
           AND NOT EXISTS (SELECT 1 FROM task_items t JOIN task_attempts a ON a.task_item_id=t.id \
                           WHERE t.sequence_id=?1 AND julianday(a.created_at)>=julianday('now','-1 day')) \
         ORDER BY i.item_order,i.id LIMIT 1",
    ).bind(&[js_str(seq_id)])?.first(Some("id")).await
}

pub async fn list_task_items_for_sequence(db: &D1Database, seq_id: &str) -> Result<Vec<TaskItem>> {
    let rows: Vec<TaskItemRow> = db
        .prepare("SELECT * FROM task_items WHERE sequence_id = ?1 ORDER BY item_order ASC")
        .bind(&[js_str(seq_id)])?
        .all()
        .await?
        .results()?;
    rows.into_iter().map(TaskItem::try_from).collect()
}

pub async fn get_task_item(db: &D1Database, item_id: &str) -> Result<Option<TaskItem>> {
    let row: Option<TaskItemRow> = db
        .prepare("SELECT * FROM task_items WHERE id = ?1")
        .bind(&[js_str(item_id)])?
        .first(None)
        .await?;
    row.map(TaskItem::try_from).transpose()
}

pub async fn count_task_attempts(db: &D1Database, item_id: &str) -> Result<usize> {
    let cnt: Option<u32> = db
        .prepare("SELECT COUNT(*) AS cnt FROM task_attempts WHERE task_item_id = ?1")
        .bind(&[js_str(item_id)])?
        .first(Some("cnt"))
        .await?;
    Ok(cnt.unwrap_or(0) as usize)
}

pub async fn insert_task_attempt(db: &D1Database, a: &TaskAttempt) -> Result<()> {
    let notes_json = serde_json::to_string(&a.deterministic_notes).unwrap_or_else(|_| "[]".into());
    db.prepare(
        "INSERT INTO task_attempts (id, task_item_id, response_text, is_correct, deterministic_notes_json, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )
    .bind(&[
        js_str(&a.id),
        js_str(&a.task_item_id),
        js_str(&a.response_text),
        match a.is_correct {
            Some(b) => js_bool(b),
            None => JsValue::NULL,
        },
        js_str(&notes_json),
        js_str(&a.created_at.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn list_verified_answers_for_item(
    db: &D1Database,
    item_id: &str,
) -> Result<Vec<VerifiedModelAnswer>> {
    let rows: Vec<VerifiedModelAnswerRow> = db
        .prepare(
            "SELECT * FROM verified_model_answers WHERE task_item_id = ?1 \
             AND NOT (id = 'vma_' || task_item_id AND notes IS 'Verbatim UdeM Guide pédagogique') ORDER BY created_at ASC",
        )
        .bind(&[js_str(item_id)])?
        .all()
        .await?
        .results()?;
    rows.into_iter()
        .map(VerifiedModelAnswer::try_from)
        .collect()
}

pub async fn insert_verified_model_answer(
    db: &D1Database,
    ans: &VerifiedModelAnswer,
    now: DateTime<Utc>,
) -> Result<()> {
    if let Err((err, gap)) = validate_or_build_gap(
        &ans.answer_text,
        &ans.provenance,
        format!("gap_vma_{}", ans.id),
        format!("Verified model answer for {}", ans.task_item_id),
        QcLevel::Qc3,
        SkillModality::PO,
        ans.provenance.source_ref.clone(),
        now,
    ) {
        let _ = insert_content_gap(db, &gap).await;
        return Err(Error::RustError(format!("Provenance rejected: {err}")));
    }
    db.prepare(
        "INSERT OR REPLACE INTO verified_model_answers \
         (id, task_item_id, answer_text, notes, authorship, source_ref, source_url, license, attribution, \
          checksum_sha256, distribution_scope, created_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
    )
    .bind(&[
        js_str(&ans.id),
        js_str(&ans.task_item_id),
        js_str(&ans.answer_text),
        js_opt_str(ans.notes.as_deref()),
        js_str(ans.provenance.authorship.as_str()),
        js_str(&ans.provenance.source_ref),
        js_opt_str(ans.provenance.source_url.as_deref()),
        js_str(&ans.provenance.license),
        js_str(&ans.provenance.attribution),
        js_opt_str(ans.provenance.checksum_sha256.as_deref()),
        js_str(ans.provenance.distribution_scope.as_str()),
        js_str(&ans.created_at.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn list_missed_phrases(db: &D1Database) -> Result<Vec<MissedPhrase>> {
    let rows: Vec<MissedPhraseRow> = db
        .prepare(
            "SELECT * FROM missed_phrases ORDER BY next_review_at ASC, created_at DESC LIMIT 200",
        )
        .all()
        .await?
        .results()?;
    rows.into_iter().map(MissedPhrase::try_from).collect()
}

pub async fn get_missed_phrase(db: &D1Database, id: &str) -> Result<Option<MissedPhrase>> {
    let row: Option<MissedPhraseRow> = db
        .prepare("SELECT * FROM missed_phrases WHERE id = ?1")
        .bind(&[js_str(id)])?
        .first(None)
        .await?;
    row.map(MissedPhrase::try_from).transpose()
}

pub async fn upsert_missed_phrase(
    db: &D1Database,
    p: &MissedPhrase,
    now: DateTime<Utc>,
) -> Result<()> {
    if let Err((err, gap)) = validate_or_build_gap(
        &p.french_phrase,
        &p.provenance,
        format!("gap_mp_{}", p.id),
        format!("Missed phrase '{}'", p.english_gloss),
        p.qc_level,
        SkillModality::PO,
        p.provenance.source_ref.clone(),
        now,
    ) {
        let _ = insert_content_gap(db, &gap).await;
        return Err(Error::RustError(format!("Provenance rejected: {err}")));
    }
    db.prepare(
        "INSERT OR REPLACE INTO missed_phrases \
         (id, french_phrase, spoken_form, english_gloss, qc_level, audio_clip_ref, loop_start_ms, loop_end_ms, \
          stability, difficulty, reps, lapses, state, last_review_at, next_review_at, authorship, source_ref, \
          source_url, license, attribution, checksum_sha256, distribution_scope, created_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23)",
    )
    .bind(&[
        js_str(&p.id),
        js_str(&p.french_phrase),
        js_opt_str(p.spoken_form.as_deref()),
        js_str(&p.english_gloss),
        js_str(p.qc_level.as_str()),
        js_opt_str(p.audio_clip_ref.as_deref()),
        p.loop_start_ms.map(js_u64).unwrap_or(JsValue::NULL),
        p.loop_end_ms.map(js_u64).unwrap_or(JsValue::NULL),
        js_f64(p.stability),
        js_f64(p.difficulty),
        js_i64(p.reps as i64),
        js_i64(p.lapses as i64),
        js_str(p.state.as_str()),
        js_opt_str(p.last_review_at.map(|d| d.to_rfc3339()).as_deref()),
        js_opt_str(p.next_review_at.map(|d| d.to_rfc3339()).as_deref()),
        js_str(p.provenance.authorship.as_str()),
        js_str(&p.provenance.source_ref),
        js_opt_str(p.provenance.source_url.as_deref()),
        js_str(&p.provenance.license),
        js_str(&p.provenance.attribution),
        js_opt_str(p.provenance.checksum_sha256.as_deref()),
        js_str(p.provenance.distribution_scope.as_str()),
        js_str(&p.created_at.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn list_speaking_attempts(db: &D1Database) -> Result<Vec<SpeakingAttempt>> {
    let rows: Vec<SpeakingAttemptRow> = db
        .prepare("SELECT * FROM speaking_attempts ORDER BY created_at DESC LIMIT 50")
        .all()
        .await?
        .results()?;
    rows.into_iter().map(SpeakingAttempt::try_from).collect()
}

pub async fn get_speaking_attempt(db: &D1Database, id: &str) -> Result<Option<SpeakingAttempt>> {
    let row: Option<SpeakingAttemptRow> = db
        .prepare("SELECT * FROM speaking_attempts WHERE id = ?1")
        .bind(&[js_str(id)])?
        .first(None)
        .await?;
    row.map(SpeakingAttempt::try_from).transpose()
}

pub async fn upsert_speaking_attempt(db: &D1Database, a: &SpeakingAttempt) -> Result<()> {
    prepare_speaking_attempt(db, a)?.run().await?;
    Ok(())
}

pub fn prepare_speaking_attempt(
    db: &D1Database,
    a: &SpeakingAttempt,
) -> Result<D1PreparedStatement> {
    db.prepare(
        "INSERT OR REPLACE INTO speaking_attempts \
         (id, sequence_id, qc_level, sprint_round, duration_secs, audio_r2_key, self_transcript, \
          hesitation_notes, conflict_explained, specific_alternative, followup_answered, plan_confirmed, \
          acoustic_metrics_json, objective_id, content_ref, content_type, skill_id, created_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
    )
    .bind(&[
        js_str(&a.id),
        js_opt_str(a.sequence_id.as_deref()),
        js_str(a.qc_level.as_str()),
        js_str(a.sprint_round.as_str()),
        js_f64(a.duration_secs),
        js_opt_str(a.audio_r2_key.as_deref()),
        js_opt_str(a.self_transcript.as_deref()),
        js_opt_str(a.hesitation_notes.as_deref()),
        js_bool(a.rubric.conflict_explained),
        js_bool(a.rubric.specific_alternative),
        js_bool(a.rubric.followup_answered),
        js_bool(a.rubric.plan_confirmed),
        js_opt_str(a.acoustic_metrics_json.as_deref()),
        js_opt_str(a.objective_id.as_deref()),
        js_opt_str(a.content_ref.as_deref()),
        js_opt_str(a.content_type.as_deref()),
        js_opt_str(a.skill_id.as_deref()),
        js_str(&a.created_at.to_rfc3339()),
    ])
}

pub async fn list_oral_schedule(db: &D1Database) -> Result<Vec<OralScheduleState>> {
    let rows: Vec<OralScheduleRow> = db
        .prepare("SELECT * FROM oral_schedule_state")
        .all()
        .await?
        .results()?;
    rows.into_iter().map(OralScheduleState::try_from).collect()
}

pub async fn get_oral_schedule(db: &D1Database, seq_id: &str) -> Result<Option<OralScheduleState>> {
    let row: Option<OralScheduleRow> = db
        .prepare("SELECT * FROM oral_schedule_state WHERE sequence_id = ?1")
        .bind(&[js_str(seq_id)])?
        .first(None)
        .await?;
    row.map(OralScheduleState::try_from).transpose()
}

pub async fn upsert_oral_schedule(db: &D1Database, st: &OralScheduleState) -> Result<()> {
    db.prepare(
        "INSERT OR REPLACE INTO oral_schedule_state \
         (sequence_id, qc_level, stage, last_practiced_at, next_due_at, reps) \
         VALUES (?1,?2,?3,?4,?5,?6)",
    )
    .bind(&[
        js_str(&st.sequence_id),
        js_str(st.qc_level.as_str()),
        js_i64(st.stage as i64),
        js_opt_str(st.last_practiced_at.map(|d| d.to_rfc3339()).as_deref()),
        js_str(&st.next_due_at.to_rfc3339()),
        js_i64(st.reps as i64),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn insert_external_media_log(db: &D1Database, m: &ExternalMediaLog) -> Result<()> {
    db.prepare(
        "INSERT INTO external_media_logs \
         (id, platform, title, url, qc_level, csps_level, minutes_spent, double_listen_done, notes, created_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
    )
    .bind(&[
        js_str(&m.id),
        js_str(&m.platform),
        js_str(&m.title),
        js_str(&m.url),
        js_str(m.qc_level.as_str()),
        js_opt_str(m.csps_level.map(|c| c.as_str())),
        js_i64(m.minutes_spent as i64),
        js_bool(m.double_listen_done),
        js_opt_str(m.notes.as_deref()),
        js_str(&m.created_at.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn list_content_gaps(db: &D1Database) -> Result<Vec<ContentGap>> {
    let rows: Vec<ContentGapRow> = db
        .prepare("SELECT * FROM content_gaps WHERE resolved = 0 ORDER BY created_at DESC, id")
        .all()
        .await?
        .results()?;
    rows.into_iter().map(ContentGap::try_from).collect()
}

pub async fn list_parse_review_queue(db: &D1Database) -> Result<Vec<ParseReviewEntry>> {
    let rows: Vec<ParseReviewRow> = db
        .prepare(
            "SELECT * FROM parse_review_queue WHERE status != 'resolved' ORDER BY created_at DESC, id",
        )
        .all()
        .await?
        .results()?;
    rows.into_iter().map(ParseReviewEntry::try_from).collect()
}

pub async fn resolve_content_gaps(db: &D1Database, ids: &[String]) -> Result<usize> {
    let mut resolved = 0usize;
    for id in ids {
        if id.trim().is_empty() {
            continue;
        }
        db.prepare("UPDATE content_gaps SET resolved = 1 WHERE id = ?1")
            .bind(&[id.as_str().into()])?
            .run()
            .await?;
        resolved += 1;
    }
    Ok(resolved)
}

pub async fn resolve_parse_review_entries(db: &D1Database, ids: &[String]) -> Result<usize> {
    let mut resolved = 0usize;
    for id in ids {
        if id.trim().is_empty() {
            continue;
        }
        db.prepare("UPDATE parse_review_queue SET status = 'resolved' WHERE id = ?1")
            .bind(&[id.as_str().into()])?
            .run()
            .await?;
        resolved += 1;
    }
    Ok(resolved)
}
