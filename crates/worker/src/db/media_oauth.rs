use super::*;

// --- Items & Clips ---

pub async fn upsert_items(db: &D1Database, items: &[Item]) -> Result<()> {
    let mut stmts = Vec::with_capacity(items.len());
    for item in items {
        let stmt = db
            .prepare(
                "INSERT INTO items \
                 (id, type, french, lemma_key, spoken_form, english, register, cefr_band, grammar_cluster, frequency_rank) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
                 ON CONFLICT(id) DO UPDATE SET \
                 type = excluded.type, \
                 french = excluded.french, \
                 lemma_key = excluded.lemma_key, \
                 spoken_form = excluded.spoken_form, \
                 english = excluded.english, \
                 register = excluded.register, \
                 cefr_band = excluded.cefr_band, \
                 grammar_cluster = excluded.grammar_cluster, \
                 frequency_rank = excluded.frequency_rank",
            )
            .bind(&[
                js_str(&item.id),
                js_str(item.item_type.as_str()),
                js_str(&item.french),
                js_str(&item.lemma_key),
                js_opt_str(item.spoken_form.as_deref()),
                js_str(&item.english),
                js_str(item.register.as_str()),
                js_str(item.cefr_band.as_str()),
                js_opt_str(item.grammar_cluster.as_deref()),
                js_opt_i64(item.frequency_rank),
            ])?;
        stmts.push(stmt);
    }
    run_batched(db, stmts).await
}

pub async fn upsert_episode_batch(
    db: &D1Database,
    source: &MediaSource,
    clips: &[IngestClipInput],
    clip_items: &[ClipItemLink],
) -> Result<()> {
    let mut stmts = Vec::with_capacity(1 + clips.len() + clip_items.len() + 1);
    stmts.push(
        db.prepare(
            "INSERT INTO media_sources \
             (id, feed_id, guid, title, published_at, dialect, source_url, ingested_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
             ON CONFLICT(id) DO UPDATE SET \
             feed_id = excluded.feed_id, \
             title = excluded.title, \
             published_at = excluded.published_at, \
             dialect = excluded.dialect, \
             source_url = excluded.source_url, \
             ingested_at = excluded.ingested_at",
        )
        .bind(&[
            js_str(&source.id),
            js_opt_str(source.feed_id.as_deref()),
            js_str(&source.guid),
            js_str(&source.title),
            js_opt_str(source.published_at.map(|d| d.to_rfc3339()).as_deref()),
            js_str(&source.dialect),
            js_opt_str(source.source_url.as_deref()),
            js_str(&source.ingested_at.to_rfc3339()),
        ])?,
    );

    for clip in clips {
        stmts.push(
            db.prepare(
                "INSERT INTO media_clips \
                 (id, source_id, start_ms, end_ms, r2_audio_key, byte_size, transcript, \
                  word_timestamps_json, wpm, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
                 ON CONFLICT(id) DO UPDATE SET \
                 source_id = excluded.source_id, \
                 start_ms = excluded.start_ms, \
                 end_ms = excluded.end_ms, \
                 r2_audio_key = excluded.r2_audio_key, \
                 byte_size = excluded.byte_size, \
                 transcript = excluded.transcript, \
                 word_timestamps_json = excluded.word_timestamps_json, \
                 wpm = excluded.wpm",
            )
            .bind(&[
                js_str(&clip.id),
                js_str(&source.id),
                js_u64(clip.start_ms),
                js_u64(clip.end_ms),
                js_str(&clip.r2_audio_key),
                js_u64(clip.byte_size),
                js_str(&clip.transcript),
                js_str(&clip.word_timestamps_json),
                js_f64(clip.wpm),
                js_str(&clip.created_at.to_rfc3339()),
            ])?,
        );
    }

    for link in clip_items {
        stmts.push(
            db.prepare("INSERT OR IGNORE INTO clip_items (clip_id, item_id) VALUES (?1, ?2)")
                .bind(&[js_str(&link.clip_id), js_str(&link.item_id)])?,
        );
    }

    if let Some(feed_id) = source.feed_id.as_deref() {
        stmts.push(
            db.prepare("UPDATE podcast_feeds SET last_polled_at = ?1 WHERE id = ?2")
                .bind(&[js_str(&source.ingested_at.to_rfc3339()), js_str(feed_id)])?,
        );
    }

    run_batched(db, stmts).await
}

pub async fn get_clip_by_id(db: &D1Database, clip_id: &str) -> Result<Option<MediaClip>> {
    let row: Option<ClipRow> = db
        .prepare(
            "SELECT id, source_id, start_ms, end_ms, r2_audio_key, byte_size, transcript, \
             word_timestamps_json, wpm, play_count, last_played_at, created_at \
             FROM published_media_clips WHERE id = ?1",
        )
        .bind(&[js_str(clip_id)])?
        .first(None)
        .await?;
    row.map(MediaClip::try_from).transpose()
}

pub async fn get_clip_item_ids(db: &D1Database, clip_id: &str) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct IdRow {
        item_id: String,
    }
    let rows: Vec<IdRow> = db
        .prepare("SELECT item_id FROM clip_items WHERE clip_id = ?1")
        .bind(&[js_str(clip_id)])?
        .all()
        .await?
        .results()?;
    Ok(rows.into_iter().map(|r| r.item_id).collect())
}

pub async fn get_items_for_clip(db: &D1Database, clip_id: &str) -> Result<Vec<Item>> {
    let rows: Vec<ItemRow> = db
        .prepare(
            "SELECT i.id, i.type, i.french, i.lemma_key, i.spoken_form, i.english, \
             i.register, i.cefr_band, i.grammar_cluster, i.frequency_rank \
             FROM items i INNER JOIN clip_items ci ON ci.item_id = i.id \
             WHERE ci.clip_id = ?1 ORDER BY i.frequency_rank ASC",
        )
        .bind(&[js_str(clip_id)])?
        .all()
        .await?
        .results()?;
    rows.into_iter().map(Item::try_from).collect()
}

pub async fn get_source_by_id(db: &D1Database, source_id: &str) -> Result<Option<MediaSource>> {
    let row: Option<SourceRow> = db
        .prepare(
            "SELECT id, feed_id, guid, title, published_at, dialect, source_url, ingested_at \
             FROM media_sources WHERE id = ?1",
        )
        .bind(&[js_str(source_id)])?
        .first(None)
        .await?;
    row.map(MediaSource::try_from).transpose()
}

pub async fn get_diverse_recent_clips(
    db: &D1Database,
    per_source: i64,
    limit: i64,
) -> Result<Vec<MediaClip>> {
    let rows: Vec<ClipRow> = db
        .prepare(
            "SELECT id, source_id, start_ms, end_ms, r2_audio_key, byte_size, transcript, \
             word_timestamps_json, wpm, play_count, last_played_at, created_at \
             FROM ( \
               SELECT *, ROW_NUMBER() OVER ( \
                 PARTITION BY source_id \
                 ORDER BY play_count ASC, ABS(wpm - 130.0) ASC, created_at DESC \
               ) AS rn \
               FROM published_media_clips \
             ) \
             WHERE rn <= ?1 \
             ORDER BY rn ASC, created_at DESC \
             LIMIT ?2",
        )
        .bind(&[js_i64(per_source), js_i64(limit)])?
        .all()
        .await?
        .results()?;
    rows.into_iter().map(MediaClip::try_from).collect()
}

pub async fn delete_clips(db: &D1Database, clip_ids: &[String]) -> Result<u64> {
    if clip_ids.is_empty() {
        return Ok(0);
    }
    let mut freed_bytes: u64 = 0;
    let mut stmts = Vec::with_capacity(clip_ids.len());
    for cid in clip_ids {
        if let Some(c) = get_clip_by_id(db, cid).await? {
            freed_bytes = freed_bytes.saturating_add(c.byte_size);
        }
        stmts.push(
            db.prepare("DELETE FROM media_clips WHERE id = ?1")
                .bind(&[js_str(cid)])?,
        );
    }
    run_batched(db, stmts).await?;
    Ok(freed_bytes)
}

// --- Full Ingest State & Bounded On-Demand Planner Input ---

pub async fn load_ingest_state(db: &D1Database, now: DateTime<Utc>) -> Result<IngestStateResponse> {
    let profile = get_profile(db).await?;
    let podcast_feeds = list_feeds(db).await?;

    let source_rows: Vec<SourceRow> = db
        .prepare(
            "SELECT id, feed_id, guid, title, published_at, dialect, source_url, ingested_at \
             FROM media_sources ORDER BY ingested_at DESC",
        )
        .all()
        .await?
        .results()?;
    let media_sources: Vec<MediaSource> = source_rows
        .into_iter()
        .map(MediaSource::try_from)
        .collect::<Result<_>>()?;
    let known_guids: Vec<String> = media_sources.iter().map(|s| s.guid.clone()).collect();

    let item_rows: Vec<ItemRow> = db
        .prepare(
            "SELECT id, type, french, lemma_key, spoken_form, english, register, \
             cefr_band, grammar_cluster, frequency_rank FROM items ORDER BY id ASC",
        )
        .all()
        .await?
        .results()?;
    let items: Vec<Item> = item_rows
        .into_iter()
        .map(Item::try_from)
        .collect::<Result<_>>()?;

    let progress_rows: Vec<ProgressRow> = db
        .prepare(
            "SELECT item_id, modality, stability, difficulty, reps, lapses, state, \
             last_review_at, next_review_at FROM user_progress",
        )
        .all()
        .await?
        .results()?;
    let user_progress: Vec<UserProgress> = progress_rows
        .into_iter()
        .map(UserProgress::try_from)
        .collect::<Result<_>>()?;

    let cutoff_30d = (now - Duration::days(30)).to_rfc3339();
    let error_rows: Vec<ErrorLogRow> = db
        .prepare(
            "SELECT id, session_id, category, prompt, user_answer, correction, created_at \
             FROM error_log WHERE created_at >= ?1 ORDER BY created_at DESC",
        )
        .bind(&[js_str(&cutoff_30d)])?
        .all()
        .await?
        .results()?;
    let recent_error_log: Vec<ErrorLogEntry> = error_rows
        .into_iter()
        .map(ErrorLogEntry::try_from)
        .collect::<Result<_>>()?;

    let turn_rows: Vec<TurnLogRow> = db
        .prepare(
            "SELECT id, session_id, item_id, modality, recalled, needed_hint, primed_in_prompt, \
             error_severity, computed_grade, elapsed_days, context_snippet, created_at \
             FROM turn_logs ORDER BY item_id ASC, modality ASC, created_at ASC",
        )
        .all()
        .await?
        .results()?;
    let turn_logs: Vec<TurnLog> = turn_rows
        .into_iter()
        .map(TurnLog::try_from)
        .collect::<Result<_>>()?;

    let clip_rows: Vec<ClipRow> = db
        .prepare(
            "SELECT id, source_id, start_ms, end_ms, r2_audio_key, byte_size, transcript, \
             word_timestamps_json, wpm, play_count, last_played_at, created_at \
             FROM published_media_clips ORDER BY created_at ASC",
        )
        .all()
        .await?
        .results()?;
    let media_clips: Vec<MediaClip> = clip_rows
        .into_iter()
        .map(MediaClip::try_from)
        .collect::<Result<_>>()?;

    let total_r2_bytes: u64 = media_clips.iter().map(|c| c.byte_size).sum();

    let clip_items: Vec<ClipItemLink> = db
        .prepare(
            "SELECT clip_id, item_id FROM clip_items JOIN published_media_clips ON clip_id = id",
        )
        .all()
        .await?
        .results()?;

    let practice_review_logs = list_fsrs_practice_review_logs(db).await;

    Ok(IngestStateResponse {
        profile,
        podcast_feeds,
        known_guids,
        items,
        user_progress,
        recent_error_log,
        turn_logs,
        practice_review_logs,
        media_sources,
        media_clips,
        clip_items,
        total_r2_bytes,
    })
}

async fn list_fsrs_practice_review_logs(db: &D1Database) -> Vec<FsrsReviewLog> {
    #[derive(Deserialize)]
    struct Row {
        card_key: String,
        computed_grade: i64,
        created_at: String,
    }
    let sql = "SELECT 'practice:' || exercise_id AS card_key, computed_grade, created_at \
               FROM practice_attempts \
               WHERE computed_grade IS NOT NULL AND is_first_attempt = 1 \
                 AND coalesce(self_assessed, 0) = 0 \
                 AND coalesce(verdict, '') NOT IN ('self_assessed', 'uncertain_wording') \
                 AND coalesce(json_extract(assistance_json, '$.remedial'), 0) != 1 \
               UNION ALL \
               SELECT 'podcast:' || clip_id AS card_key, computed_grade, created_at \
               FROM podcast_attempts \
               WHERE computed_grade IS NOT NULL AND coalesce(is_first_attempt, 1) = 1 \
               UNION ALL \
               SELECT 'content:' || exercise_id AS card_key, computed_grade, created_at \
               FROM content_recall_attempts \
               WHERE computed_grade IS NOT NULL \
               ORDER BY card_key ASC, created_at ASC";
    let Ok(res) = db.prepare(sql).all().await else {
        return Vec::new();
    };
    let rows: Vec<Row> = res.results().unwrap_or_default();
    rows.into_iter()
        .filter_map(|r| {
            let created_at = parse_rfc3339(&r.created_at).ok()?;
            Some(FsrsReviewLog {
                card_key: r.card_key,
                computed_grade: r.computed_grade.clamp(1, 4) as u8,
                created_at,
            })
        })
        .collect()
}

/// Lightweight indexed loader for on-demand fallback / override planning in Worker.
pub async fn load_planner_input(
    db: &D1Database,
    now: DateTime<Utc>,
    minutes_override: Option<u32>,
    focus_override: Option<String>,
) -> Result<PlannerInput> {
    let profile = get_profile(db)
        .await?
        .unwrap_or_else(|| default_profile(now));

    let item_rows: Vec<ItemRow> = db
        .prepare(
            "SELECT id, type, french, lemma_key, spoken_form, english, register, \
             cefr_band, grammar_cluster, frequency_rank FROM items LIMIT 500",
        )
        .all()
        .await?
        .results()?;
    let items: Vec<Item> = item_rows
        .into_iter()
        .map(Item::try_from)
        .collect::<Result<_>>()?;

    let progress_rows: Vec<ProgressRow> = db
        .prepare(
            "SELECT item_id, modality, stability, difficulty, reps, lapses, state, \
             last_review_at, next_review_at FROM user_progress \
             ORDER BY next_review_at ASC LIMIT 300",
        )
        .all()
        .await?
        .results()?;
    let progress: Vec<UserProgress> = progress_rows
        .into_iter()
        .map(UserProgress::try_from)
        .collect::<Result<_>>()?;

    let cutoff_30d = (now - Duration::days(30)).to_rfc3339();
    let error_rows: Vec<ErrorLogRow> = db
        .prepare(
            "SELECT id, session_id, category, prompt, user_answer, correction, created_at \
             FROM error_log WHERE created_at >= ?1 ORDER BY created_at DESC LIMIT 100",
        )
        .bind(&[js_str(&cutoff_30d)])?
        .all()
        .await?
        .results()?;
    let recent_error_logs: Vec<ErrorLogEntry> = error_rows
        .into_iter()
        .map(ErrorLogEntry::try_from)
        .collect::<Result<_>>()?;

    let turn_rows: Vec<TurnLogRow> = db
        .prepare(
            "SELECT id, session_id, item_id, modality, recalled, needed_hint, primed_in_prompt, \
             error_severity, computed_grade, elapsed_days, context_snippet, created_at \
             FROM turn_logs ORDER BY created_at DESC LIMIT 150",
        )
        .all()
        .await?
        .results()?;
    let recent_turn_logs: Vec<TurnLog> = turn_rows
        .into_iter()
        .map(TurnLog::try_from)
        .collect::<Result<_>>()?;

    let clip_rows: Vec<ClipRow> = db
        .prepare(
            "SELECT id, source_id, start_ms, end_ms, r2_audio_key, byte_size, transcript, \
             word_timestamps_json, wpm, play_count, last_played_at, created_at \
             FROM published_media_clips ORDER BY created_at DESC LIMIT 60",
        )
        .all()
        .await?
        .results()?;
    let clips: Vec<MediaClip> = clip_rows
        .into_iter()
        .map(MediaClip::try_from)
        .collect::<Result<_>>()?;

    let clip_items: Vec<ClipItemLink> = db
        .prepare(
            "SELECT ci.clip_id, ci.item_id FROM clip_items ci \
             INNER JOIN (SELECT id FROM published_media_clips ORDER BY created_at DESC LIMIT 60) mc \
             ON ci.clip_id = mc.id",
        )
        .all()
        .await?
        .results()?;

    let source_rows: Vec<SourceRow> = db
        .prepare(
            "SELECT id, feed_id, guid, title, published_at, dialect, source_url, ingested_at \
             FROM media_sources ORDER BY ingested_at DESC LIMIT 40",
        )
        .all()
        .await?
        .results()?;
    let sources: Vec<MediaSource> = source_rows
        .into_iter()
        .map(MediaSource::try_from)
        .collect::<Result<_>>()?;

    Ok(PlannerInput {
        profile,
        items,
        progress,
        recent_turn_logs,
        recent_error_logs,
        clips,
        clip_items,
        sources,
        now,
        minutes_override,
        focus_override,
    })
}

// --- OAuth tables ---

pub async fn insert_oauth_client(
    db: &D1Database,
    client_id: &str,
    redirect_uris_json: &str,
    client_name: Option<&str>,
    created_at: DateTime<Utc>,
) -> Result<()> {
    db.prepare(
        "INSERT INTO oauth_clients (client_id, redirect_uris_json, client_name, created_at) \
         VALUES (?1, ?2, ?3, ?4)",
    )
    .bind(&[
        js_str(client_id),
        js_str(redirect_uris_json),
        js_opt_str(client_name),
        js_str(&created_at.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn get_oauth_client(db: &D1Database, client_id: &str) -> Result<Option<OAuthClientRow>> {
    db.prepare(
        "SELECT client_id, redirect_uris_json, client_name, created_at \
         FROM oauth_clients WHERE client_id = ?1",
    )
    .bind(&[js_str(client_id)])?
    .first(None)
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_oauth_code(
    db: &D1Database,
    code: &str,
    client_id: &str,
    code_challenge: &str,
    code_challenge_method: &str,
    redirect_uri: &str,
    scope: Option<&str>,
    resource: Option<&str>,
    expires_at: DateTime<Utc>,
) -> Result<()> {
    db.prepare(
        "INSERT INTO oauth_codes \
         (code, client_id, code_challenge, code_challenge_method, redirect_uri, scope, resource, expires_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )
    .bind(&[
        js_str(code),
        js_str(client_id),
        js_str(code_challenge),
        js_str(code_challenge_method),
        js_str(redirect_uri),
        js_opt_str(scope),
        js_opt_str(resource),
        js_str(&expires_at.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}

pub async fn consume_oauth_code(db: &D1Database, code: &str) -> Result<Option<OAuthCodeRow>> {
    let row: Option<OAuthCodeRow> = db
        .prepare(
            "SELECT code, client_id, code_challenge, code_challenge_method, redirect_uri, \
             scope, resource, expires_at FROM oauth_codes WHERE code = ?1",
        )
        .bind(&[js_str(code)])?
        .first(None)
        .await?;
    if row.is_some() {
        db.prepare("DELETE FROM oauth_codes WHERE code = ?1")
            .bind(&[js_str(code)])?
            .run()
            .await?;
    }
    Ok(row)
}

pub async fn record_oauth_token(
    db: &D1Database,
    token_hash: &str,
    client_id: &str,
    scope: Option<&str>,
    expires_at: DateTime<Utc>,
) -> Result<()> {
    db.prepare(
        "INSERT OR REPLACE INTO oauth_tokens (token_hash, client_id, scope, expires_at, revoked_at) \
         VALUES (?1, ?2, ?3, ?4, NULL)",
    )
    .bind(&[
        js_str(token_hash),
        js_str(client_id),
        js_opt_str(scope),
        js_str(&expires_at.to_rfc3339()),
    ])?
    .run()
    .await?;
    Ok(())
}
