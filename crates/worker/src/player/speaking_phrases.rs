use super::*;

pub async fn handle_list_missed_phrases(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let db = ctx.env.d1("DB")?;
    let phrases = db::list_missed_phrases(&db).await?;
    Response::from_json(&json!({ "phrases": phrases }))
}

#[derive(Deserialize)]
#[serde(untagged)]
enum CreateMissedPhraseRequest {
    Glossary(GlossaryWordCapture),
    Legacy(CreateMissedPhraseBody),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GlossaryWordCapture {
    glossary_reading_id: String,
    french_phrase: String,
    qc_level: QcLevel,
}

#[derive(Default, Deserialize)]
#[serde(untagged)]
enum LegacyAudioClipRef {
    Id(String),
    Null,
    #[default]
    #[serde(skip)]
    Omitted,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateMissedPhraseBody {
    french_phrase: String,
    spoken_form: Option<String>,
    english_gloss: String,
    qc_level: QcLevel,
    source_ref: String,
    source_url: Option<String>,
    license: Option<String>,
    attribution: Option<String>,
    #[serde(default)]
    audio_clip_ref: LegacyAudioClipRef,
    loop_start_ms: Option<u64>,
    loop_end_ms: Option<u64>,
}

fn is_glossary_word(word: &str) -> bool {
    let mut parts = word.split(['\'', '’']);
    let is_letters = |s: &str| !s.is_empty() && s.chars().all(char::is_alphabetic);
    parts.next().is_some_and(is_letters)
        && parts.next().is_none_or(is_letters)
        && parts.next().is_none()
}

fn parse_missed_phrase_request(
    body: &str,
) -> std::result::Result<CreateMissedPhraseRequest, serde_json::Error> {
    let payload = serde_json::from_str(body)?;
    // Old glossary clients always sent this key, with null for text and an ID
    // for audio. Manual captures omit it; clip saves send a transcript excerpt.
    if let CreateMissedPhraseRequest::Legacy(payload) = &payload {
        if matches!(payload.audio_clip_ref, LegacyAudioClipRef::Null)
            || (matches!(payload.audio_clip_ref, LegacyAudioClipRef::Id(_))
                && is_glossary_word(payload.french_phrase.trim()))
        {
            return Err(serde::de::Error::custom(
                "Unsupported glossary capture; reload the app",
            ));
        }
    }
    Ok(payload)
}

fn textbook_contains_glossary_word(reading: &db::PrivateLessonReadingRow, word: &str) -> bool {
    reading.course_id == "sofad_cxn2"
        && reading.source_ref.starts_with("SOFAD CXN-2 · ")
        && is_glossary_word(word)
        && reading
            .body_fr
            .split(|c: char| !c.is_alphabetic() && c != '\'' && c != '’')
            .any(|token| token.trim_matches(['\'', '’']) == word)
}

pub async fn handle_create_missed_phrase(
    mut req: Request,
    ctx: RouteContext<()>,
) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload = match parse_missed_phrase_request(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid missed phrase payload: {e}"), 400),
    };
    let db = ctx.env.d1("DB")?;
    let payload = match payload {
        CreateMissedPhraseRequest::Legacy(payload) => payload,
        CreateMissedPhraseRequest::Glossary(capture) => {
            if !ingest::is_valid_clip_id(&capture.glossary_reading_id)
                || capture.french_phrase.len() > 128
            {
                return Response::error("Invalid glossary word or reading", 400);
            }
            let Some(reading) = db::get_private_lesson_reading(&db, &capture.glossary_reading_id)
                .await?
                .filter(|reading| textbook_contains_glossary_word(reading, &capture.french_phrase))
            else {
                return Response::error("Word not found in an eligible textbook reading", 400);
            };
            CreateMissedPhraseBody {
                french_phrase: capture.french_phrase,
                spoken_form: None,
                english_gloss: String::new(),
                qc_level: capture.qc_level,
                source_ref: reading.source_ref,
                source_url: None,
                license: Some("Private textbook excerpt".into()),
                attribution: Some("SOFAD".into()),
                audio_clip_ref: LegacyAudioClipRef::Omitted,
                loop_start_ms: None,
                loop_end_ms: None,
            }
        }
    };
    let now = Utc::now();
    let phrase = MissedPhrase {
        id: format!("mp_{}", oauth::random_base64url(10)?),
        french_phrase: payload.french_phrase,
        spoken_form: payload.spoken_form,
        english_gloss: payload.english_gloss,
        qc_level: payload.qc_level,
        audio_clip_ref: match payload.audio_clip_ref {
            LegacyAudioClipRef::Id(id) => Some(id),
            _ => None,
        },
        loop_start_ms: payload.loop_start_ms,
        loop_end_ms: payload.loop_end_ms,
        stability: 0.0,
        difficulty: 5.0,
        reps: 0,
        lapses: 0,
        state: CardState::New,
        last_review_at: None,
        next_review_at: Some(now),
        provenance: Provenance {
            authorship: Authorship::ExternalHuman,
            source_ref: payload.source_ref,
            source_url: payload.source_url,
            license: payload
                .license
                .unwrap_or_else(|| "User-Captured Human Source".into()),
            attribution: payload.attribution.unwrap_or_else(|| "Human Source".into()),
            checksum_sha256: None,
            distribution_scope: DistributionScope::PrivateLocal,
        },
        created_at: now,
    };
    if let Err(e) = db::upsert_missed_phrase(&db, &phrase, now).await {
        return Response::error(format!("Provenance rejected: {e}"), 400);
    }
    Response::from_json(&phrase)
}

#[derive(Deserialize)]
struct ReviewMissedPhraseBody {
    grade: u8,
}

pub async fn handle_review_missed_phrase(
    mut req: Request,
    ctx: RouteContext<()>,
) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let Some(id) = ctx.param("id").cloned() else {
        return Response::error("Missing phrase id", 400);
    };
    let body = req.text().await?;
    let payload: ReviewMissedPhraseBody = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid review payload: {e}"), 400),
    };
    let Some(grade) = FsrsGrade::from_u8(payload.grade) else {
        return Response::error("grade must be 1..=4", 400);
    };
    let db = ctx.env.d1("DB")?;
    let Some(mut phrase) = db::get_missed_phrase(&db, &id).await? else {
        return Response::error("Missed phrase not found", 404);
    };
    let now = Utc::now();
    let profile = db::get_profile(&db)
        .await?
        .unwrap_or_else(|| db::default_profile(now));
    let weights = FsrsWeights::from_json_opt(profile.fsrs_weights_json.as_deref());
    let elapsed_days = phrase
        .last_review_at
        .map(|lr| (now - lr).num_seconds().max(0) as f64 / 86_400.0)
        .unwrap_or(0.0);
    let mem = if phrase.reps == 0 {
        None
    } else {
        Some(MemoryState {
            stability: phrase.stability,
            difficulty: phrase.difficulty,
            reps: phrase.reps,
            lapses: phrase.lapses,
            state: phrase.state,
        })
    };
    let tr = review_card(
        mem.as_ref(),
        grade,
        elapsed_days,
        profile.desired_retention,
        &weights,
        now,
    );
    phrase.stability = tr.stability;
    phrase.difficulty = tr.difficulty;
    phrase.reps = tr.reps;
    phrase.lapses = tr.lapses;
    phrase.state = tr.state;
    phrase.last_review_at = Some(tr.last_review_at);
    phrase.next_review_at = Some(tr.next_review_at);
    db::upsert_missed_phrase(&db, &phrase, now).await?;
    Response::from_json(&phrase)
}

pub async fn handle_list_speaking_attempts(
    req: Request,
    ctx: RouteContext<()>,
) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let db = ctx.env.d1("DB")?;
    let attempts = db::list_speaking_attempts(&db).await?;
    Response::from_json(&json!({ "attempts": attempts }))
}

#[derive(Deserialize)]
struct CreateSpeakingAttemptBody {
    sequence_id: Option<String>,
    qc_level: QcLevel,
    sprint_round: SpeakingSprintRound,
    duration_secs: f64,
    self_transcript: Option<String>,
    hesitation_notes: Option<String>,
    #[serde(default)]
    rubric: CommunicativeRubric,
    objective_id: Option<String>,
    content_ref: Option<String>,
    content_type: Option<String>,
    skill_id: Option<String>,
}

pub async fn handle_create_speaking_attempt(
    mut req: Request,
    ctx: RouteContext<()>,
) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: CreateSpeakingAttemptBody = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid speaking attempt payload: {e}"), 400),
    };
    let now = Utc::now();
    let attempt = SpeakingAttempt {
        id: format!("spk_{}", oauth::random_base64url(10)?),
        sequence_id: payload.sequence_id,
        qc_level: payload.qc_level,
        sprint_round: payload.sprint_round,
        duration_secs: payload.duration_secs.max(0.0),
        audio_r2_key: None,
        self_transcript: payload.self_transcript,
        hesitation_notes: payload.hesitation_notes,
        rubric: payload.rubric,
        acoustic_metrics_json: None,
        objective_id: payload.objective_id.clone(),
        content_ref: payload.content_ref.clone(),
        content_type: payload.content_type.clone(),
        skill_id: payload.skill_id.clone(),
        created_at: now,
    };
    let db = ctx.env.d1("DB")?;
    if let Some(content_ref) = payload.content_ref.as_deref() {
        if content_ref.trim().is_empty() || content_ref.len() > 192 {
            return Response::error("Invalid speaking reference", 400);
        }
        // Completing a speaking prompt cannot mark the source itself reviewed.
        let row = db::ContentProgressRow {
            content_type: "speaking_prompt".into(),
            content_id: content_ref.to_string(),
            skill_id: payload.skill_id,
            episode: None,
            status: "completed".to_string(),
            source_ref: payload.objective_id.clone(),
            metadata_json: serde_json::json!({
                "objective_id": payload.objective_id,
                "speaking_attempt_id": attempt.id,
            })
            .to_string(),
            completed_at: Some(now.to_rfc3339()),
            updated_at: now.to_rfc3339(),
        };
        db.batch(vec![
            db::prepare_speaking_attempt(&db, &attempt)?,
            db::prepare_content_progress(&db, &row)?,
        ])
        .await?;
    } else {
        db::upsert_speaking_attempt(&db, &attempt).await?;
    }
    Response::from_json(&attempt)
}

#[derive(Deserialize)]
struct UpdateSpeakingAttemptBody {
    self_transcript: Option<String>,
    hesitation_notes: Option<String>,
    rubric: Option<CommunicativeRubric>,
}

pub async fn handle_update_speaking_attempt(
    mut req: Request,
    ctx: RouteContext<()>,
) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let Some(id) = ctx.param("id").cloned() else {
        return Response::error("Missing speaking attempt id", 400);
    };
    let body = req.text().await?;
    let payload: UpdateSpeakingAttemptBody = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid update payload: {e}"), 400),
    };
    let db = ctx.env.d1("DB")?;
    let Some(mut attempt) = db::get_speaking_attempt(&db, &id).await? else {
        return Response::error("Speaking attempt not found", 404);
    };
    if let Some(st) = payload.self_transcript {
        attempt.self_transcript = Some(st);
    }
    if let Some(hn) = payload.hesitation_notes {
        attempt.hesitation_notes = Some(hn);
    }
    if let Some(r) = payload.rubric {
        attempt.rubric = r;
    }
    db::upsert_speaking_attempt(&db, &attempt).await?;
    Response::from_json(&attempt)
}

pub async fn handle_put_speaking_audio(
    mut req: Request,
    ctx: RouteContext<()>,
) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let Some(id) = ctx.param("id").cloned() else {
        return Response::error("Missing speaking attempt id", 400);
    };
    if !ingest::is_valid_clip_id(&id) {
        return Response::error("Invalid speaking attempt id", 400);
    }
    let bytes = req.bytes().await?;
    if bytes.is_empty() || bytes.len() > 8 * 1024 * 1024 {
        return Response::error("Invalid audio size", 400);
    }
    let db = ctx.env.d1("DB")?;
    let Some(mut attempt) = db::get_speaking_attempt(&db, &id).await? else {
        return Response::error("Speaking attempt not found", 404);
    };
    let key = format!("speaking/{id}.webm");
    let bucket = ctx.env.bucket("CLIPS")?;
    bucket
        .put(&key, bytes)
        .http_metadata(HttpMetadata {
            content_type: Some("audio/webm".into()),
            ..Default::default()
        })
        .execute()
        .await?;
    attempt.audio_r2_key = Some(key.clone());
    db::upsert_speaking_attempt(&db, &attempt).await?;
    Response::from_json(&json!({ "id": id, "audio_r2_key": key }))
}

pub async fn handle_get_speaking_audio(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let Some(id) = ctx.param("id").cloned() else {
        return Response::error("Missing speaking attempt id", 400);
    };
    if !ingest::is_valid_clip_id(&id) {
        return Response::error("Invalid speaking attempt id", 400);
    }
    let key = format!("speaking/{id}.webm");
    let bucket = ctx.env.bucket("CLIPS")?;
    let Some(obj) = bucket.get(&key).execute().await? else {
        return Response::error("Speaking audio not found", 404);
    };
    let Some(body) = obj.body() else {
        return Response::error("Speaking audio body unavailable", 500);
    };
    let headers = Headers::new();
    headers.set("Content-Type", "audio/webm")?;
    headers.set("Cache-Control", "private, no-store")?;
    headers.set("X-Content-Type-Options", "nosniff")?;
    Ok(Response::from_body(body.response_body()?)?.with_headers(headers))
}

pub async fn handle_tutor_diff(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let db = ctx.env.d1("DB")?;
    let now = Utc::now();
    let profile = db::get_profile(&db)
        .await?
        .unwrap_or_else(|| db::default_profile(now));
    let attempts = db::list_speaking_attempts(&db).await?;
    let phrases = db::list_missed_phrases(&db).await?;
    let gaps = db::list_content_gaps(&db).await?;
    let markdown =
        render_tutor_diff_markdown(profile.active_qc_level, &attempts, &phrases, &gaps, now);
    Response::from_json(&json!({
        "active_qc_level": profile.active_qc_level,
        "markdown": markdown
    }))
}
