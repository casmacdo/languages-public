use super::*;

pub async fn handle_player_daily(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let db = ctx.env.d1("DB")?;
    let now = Utc::now();
    let today = now.format("%Y-%m-%d").to_string();
    let profile = db::get_profile(&db)
        .await?
        .unwrap_or_else(|| db::default_profile(now));

    let plan: DailyPlan = match db::get_daily_plan_record(&db, &today).await? {
        Some(rec) => match serde_json::from_str::<DailyPlan>(&rec.plan_json) {
            Ok(p) => p,
            Err(_) => {
                let input = db::load_planner_input(&db, now, None, None).await?;
                build_daily_plan(&input)
            }
        },
        None => {
            let input = db::load_planner_input(&db, now, None, None).await?;
            build_daily_plan(&input)
        }
    };

    let mut seen: HashSet<String> = HashSet::new();
    let mut ordered_clips: Vec<MediaClip> = Vec::new();
    for rec_clip in &plan.recommended_clips {
        if seen.insert(rec_clip.clip_id.clone()) {
            if let Some(clip) = db::get_clip_by_id(&db, &rec_clip.clip_id).await? {
                ordered_clips.push(clip);
            }
        }
    }

    // Pad queue up to 12 clips rotating across all ingested sources for topic diversity
    if ordered_clips.len() < 12 {
        for clip in db::get_diverse_recent_clips(&db, 3, 16).await? {
            if ordered_clips.len() >= 12 {
                break;
            }
            if seen.insert(clip.id.clone()) {
                ordered_clips.push(clip);
            }
        }
    }

    let mut daily_clips = Vec::with_capacity(ordered_clips.len());
    for clip in ordered_clips {
        let source = db::get_source_by_id(&db, &clip.source_id).await?;
        let source_title = source
            .as_ref()
            .map(|s| s.title.clone())
            .unwrap_or_else(|| "Podcast".to_string());
        let dialect = source
            .as_ref()
            .map(|s| s.dialect.clone())
            .unwrap_or_else(|| profile.target_dialect.clone());
        let word_timestamps: Vec<WordTimestamp> =
            serde_json::from_str(&clip.word_timestamps_json).unwrap_or_default();
        let target_items: Vec<PlayerTargetItem> = db::get_items_for_clip(&db, &clip.id)
            .await?
            .into_iter()
            .map(|i| PlayerTargetItem {
                id: i.id,
                french: i.french,
                spoken_form: i.spoken_form,
                english: i.english,
                cefr_band: i.cefr_band,
                register: i.register,
            })
            .collect();

        daily_clips.push(PlayerDailyClip {
            audio_url: format!("/api/player/audio/{}", clip.id),
            clip_id: clip.id,
            source_title,
            dialect,
            start_ms: clip.start_ms,
            end_ms: clip.end_ms,
            transcript: clip.transcript,
            word_timestamps,
            wpm: clip.wpm,
            play_count: clip.play_count,
            target_items,
        });
    }

    Response::from_json(&PlayerDailyResponse {
        plan_date: today,
        target_dialect: profile.target_dialect,
        clips: daily_clips,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParsedByteRange {
    Inclusive { start: u64, end: u64 },
    FromStart { start: u64 },
    Suffix { suffix: u64 },
}

pub fn parse_range_header(header: &str) -> Option<ParsedByteRange> {
    let spec = header.trim().strip_prefix("bytes=")?;
    let first = spec.split(',').next()?.trim();
    let (start_s, end_s) = first.split_once('-')?;
    if start_s.is_empty() {
        let suffix: u64 = end_s.trim().parse().ok()?;
        if suffix == 0 {
            return None;
        }
        Some(ParsedByteRange::Suffix { suffix })
    } else if end_s.is_empty() {
        let start: u64 = start_s.trim().parse().ok()?;
        Some(ParsedByteRange::FromStart { start })
    } else {
        let start: u64 = start_s.trim().parse().ok()?;
        let end: u64 = end_s.trim().parse().ok()?;
        if end < start {
            return None;
        }
        Some(ParsedByteRange::Inclusive { start, end })
    }
}

pub async fn handle_player_audio_head(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let Some(clip_id) = ctx.param("clip_id").cloned() else {
        return Response::error("Missing clip_id", 400);
    };
    if !ingest::is_valid_clip_id(&clip_id) {
        return Response::error("Invalid clip_id", 400);
    }
    let bucket = ctx.env.bucket("CLIPS")?;
    let Some(obj) = bucket.head(clip_r2_key(&clip_id)).await? else {
        return Response::error("Clip not found", 404);
    };
    let headers = Headers::new();
    headers.set("Content-Type", "audio/ogg")?;
    headers.set("Accept-Ranges", "bytes")?;
    headers.set("Content-Length", &obj.size().to_string())?;
    headers.set("Cache-Control", "private, max-age=86400")?;
    headers.set("ETag", &obj.http_etag())?;
    Ok(Response::empty()?.with_headers(headers))
}

pub async fn handle_player_audio(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let Some(clip_id) = ctx.param("clip_id").cloned() else {
        return Response::error("Missing clip_id", 400);
    };
    if !ingest::is_valid_clip_id(&clip_id) {
        return Response::error("Invalid clip_id", 400);
    }

    let bucket = ctx.env.bucket("CLIPS")?;
    let key = clip_r2_key(&clip_id);
    let range_hdr = req.headers().get("Range").ok().flatten();

    if let Some(raw_range) = range_hdr {
        if let Some(parsed) = parse_range_header(&raw_range) {
            let r2_range = match parsed {
                ParsedByteRange::Inclusive { start, end } => Range::OffsetWithLength {
                    offset: start,
                    length: end - start + 1,
                },
                ParsedByteRange::FromStart { start } => Range::OffsetToEnd { offset: start },
                ParsedByteRange::Suffix { suffix } => Range::Suffix { suffix },
            };
            let Some(obj) = bucket.get(&key).range(r2_range).execute().await? else {
                return Response::error("Clip not found", 404);
            };
            let total = obj.size();
            let (start, length) = match obj.range() {
                Ok(Range::OffsetWithLength { offset, length }) => (offset, length),
                _ => match parsed {
                    ParsedByteRange::Inclusive { start, end } => {
                        let clamped_end = end.min(total.saturating_sub(1));
                        (start, clamped_end.saturating_sub(start) + 1)
                    }
                    ParsedByteRange::FromStart { start } => (start, total.saturating_sub(start)),
                    ParsedByteRange::Suffix { suffix } => {
                        let len = suffix.min(total);
                        (total.saturating_sub(len), len)
                    }
                },
            };
            let end = start.saturating_add(length).saturating_sub(1);
            let Some(body) = obj.body() else {
                return Response::error("Clip body unavailable", 500);
            };
            let resp_body = body.response_body()?;
            let headers = Headers::new();
            headers.set("Content-Type", "audio/ogg")?;
            headers.set("Accept-Ranges", "bytes")?;
            headers.set("Content-Range", &format!("bytes {start}-{end}/{total}"))?;
            headers.set("Content-Length", &length.to_string())?;
            headers.set("Cache-Control", "private, max-age=86400")?;
            headers.set("ETag", &obj.http_etag())?;
            return Ok(Response::from_body(resp_body)?
                .with_status(206)
                .with_headers(headers));
        }
    }

    let Some(obj) = bucket.get(&key).execute().await? else {
        return Response::error("Clip not found", 404);
    };
    let size = obj.size();
    let etag = obj.http_etag();
    let Some(body) = obj.body() else {
        return Response::error("Clip body unavailable", 500);
    };
    let resp_body = body.response_body()?;
    let headers = Headers::new();
    headers.set("Content-Type", "audio/ogg")?;
    headers.set("Accept-Ranges", "bytes")?;
    headers.set("Content-Length", &size.to_string())?;
    headers.set("Cache-Control", "private, max-age=86400")?;
    headers.set("ETag", &etag)?;
    Ok(Response::from_body(resp_body)?.with_headers(headers))
}

pub async fn handle_player_outcome(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    if oauth::authenticate_player(&req, &ctx.env).await?.is_none() {
        return unauthorized();
    }
    let body = req.text().await?;
    let payload: PlayerOutcomeRequest = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid outcome payload: {e}"), 400),
    };

    let db = ctx.env.d1("DB")?;
    let Some(clip) = db::get_clip_by_id(&db, &payload.clip_id).await? else {
        return Response::error("Clip not found", 404);
    };

    let now = Utc::now();
    let flags = payload.result.to_behavioral_flags();
    let grade = map_flags_to_grade(&flags);
    let profile = db::get_profile(&db)
        .await?
        .unwrap_or_else(|| db::default_profile(now));
    let weights = FsrsWeights::from_json_opt(profile.fsrs_weights_json.as_deref());
    let session_id = db::ensure_player_session(&db, now).await?;
    let linked_item_ids = db::get_clip_item_ids(&db, &clip.id).await?;

    let mut stmts = Vec::with_capacity(linked_item_ids.len() * 2 + 1);
    let mut updated_items = Vec::with_capacity(linked_item_ids.len());

    for item_id in linked_item_ids {
        let existing = db::get_progress(&db, &item_id, Modality::Listening).await?;
        let elapsed_days = existing
            .as_ref()
            .and_then(|p| p.last_review_at)
            .map(|lr| (now - lr).num_seconds().max(0) as f64 / 86_400.0)
            .unwrap_or(0.0);
        let mem = existing.as_ref().map(|p| MemoryState {
            stability: p.stability,
            difficulty: p.difficulty,
            reps: p.reps,
            lapses: p.lapses,
            state: p.state,
        });
        let tr = review_card(
            mem.as_ref(),
            grade,
            elapsed_days,
            profile.desired_retention,
            &weights,
            now,
        );

        let updated_prog = UserProgress {
            item_id: item_id.clone(),
            modality: Modality::Listening,
            stability: tr.stability,
            difficulty: tr.difficulty,
            reps: tr.reps,
            lapses: tr.lapses,
            state: tr.state,
            last_review_at: Some(tr.last_review_at),
            next_review_at: Some(tr.next_review_at),
        };
        stmts.push(db::prepare_upsert_progress(&db, &updated_prog)?);

        let turn_log = TurnLog {
            id: format!("pturn_{}", oauth::random_base64url(12)?),
            session_id: session_id.clone(),
            item_id: item_id.clone(),
            modality: Modality::Listening,
            recalled: flags.recalled,
            needed_hint: flags.needed_hint,
            primed_in_prompt: flags.primed_in_prompt,
            error_severity: flags.error_severity,
            computed_grade: grade.as_u8(),
            elapsed_days,
            context_snippet: Some(clip.transcript.clone()),
            created_at: now,
        };
        stmts.push(db::prepare_insert_turn_log(&db, &turn_log)?);

        updated_items.push(LogTurnItemUpdate {
            item_id,
            modality: Modality::Listening,
            computed_grade: grade.as_u8(),
            state: tr.state,
            stability: tr.stability,
            difficulty: tr.difficulty,
            interval_days: tr.interval_days,
            next_review_at: tr.next_review_at,
        });
    }

    let new_play_count = clip.play_count.saturating_add(1);
    stmts.push(
        db.prepare(
            "UPDATE media_clips SET play_count = play_count + 1, last_played_at = ?1 WHERE id = ?2",
        )
        .bind(&[db::js_str(&now.to_rfc3339()), db::js_str(&clip.id)])?,
    );

    db::run_batched(&db, stmts).await?;

    Response::from_json(&PlayerOutcomeResponse {
        clip_id: clip.id,
        play_count: new_play_count,
        computed_grade: grade,
        updated_items,
    })
}
