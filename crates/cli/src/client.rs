use anyhow::{bail, Context, Result};
use reqwest::{Client, StatusCode};
use tutor_core::models::{
    CurriculumIngestBatch, DailyPlanPutRequest, FsrsWeightsPutRequest, IngestEpisodeRequest,
    IngestEpisodeResponse, IngestStateResponse, PruneRequest, PruneResponse, SeedPayload,
    SeedResponse,
};

#[derive(Clone)]
pub struct IngestClient {
    base_url: String,
    api_key: String,
    http: Client,
}

impl IngestClient {
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>) -> Result<Self> {
        let http = Client::builder()
            .user_agent("languages-cli/0.1")
            .build()
            .context("failed to construct reqwest client")?;
        Ok(Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            api_key: api_key.into(),
            http,
        })
    }

    pub fn http(&self) -> &Client {
        &self.http
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    pub async fn get_state(&self) -> Result<IngestStateResponse> {
        let resp = self
            .http
            .get(self.url("/api/ingest/state"))
            .bearer_auth(&self.api_key)
            .send()
            .await
            .context("GET /api/ingest/state failed")?;
        check_status(resp.status(), "/api/ingest/state")?;
        resp.json::<IngestStateResponse>()
            .await
            .context("failed to deserialize IngestStateResponse")
    }

    pub async fn upload_clip_opus(&self, clip_id: &str, bytes: Vec<u8>) -> Result<()> {
        let path = format!("/api/ingest/clips/{clip_id}");
        let resp = self
            .http
            .put(self.url(&path))
            .bearer_auth(&self.api_key)
            .header("Content-Type", "audio/ogg")
            .body(bytes)
            .send()
            .await
            .with_context(|| format!("PUT {path} failed"))?;
        check_status(resp.status(), &path)?;
        Ok(())
    }

    pub async fn upsert_episode(
        &self,
        payload: &IngestEpisodeRequest,
    ) -> Result<IngestEpisodeResponse> {
        let resp = self
            .http
            .post(self.url("/api/ingest/episodes"))
            .bearer_auth(&self.api_key)
            .json(payload)
            .send()
            .await
            .context("POST /api/ingest/episodes failed")?;
        check_status(resp.status(), "/api/ingest/episodes")?;
        resp.json::<IngestEpisodeResponse>()
            .await
            .context("failed to deserialize IngestEpisodeResponse")
    }

    pub async fn put_daily_plan(&self, payload: &DailyPlanPutRequest) -> Result<()> {
        let resp = self
            .http
            .put(self.url("/api/ingest/daily-plan"))
            .bearer_auth(&self.api_key)
            .json(payload)
            .send()
            .await
            .context("PUT /api/ingest/daily-plan failed")?;
        check_status(resp.status(), "/api/ingest/daily-plan")?;
        Ok(())
    }

    pub async fn put_fsrs_weights(&self, weights: Vec<f64>) -> Result<()> {
        let resp = self
            .http
            .put(self.url("/api/ingest/fsrs-weights"))
            .bearer_auth(&self.api_key)
            .json(&FsrsWeightsPutRequest { weights })
            .send()
            .await
            .context("PUT /api/ingest/fsrs-weights failed")?;
        check_status(resp.status(), "/api/ingest/fsrs-weights")?;
        Ok(())
    }

    pub async fn post_seed(&self, payload: &SeedPayload) -> Result<SeedResponse> {
        let resp = self
            .http
            .post(self.url("/api/ingest/seed"))
            .bearer_auth(&self.api_key)
            .json(payload)
            .send()
            .await
            .context("POST /api/ingest/seed failed")?;
        check_status(resp.status(), "/api/ingest/seed")?;
        resp.json::<SeedResponse>()
            .await
            .context("failed to deserialize SeedResponse")
    }

    pub async fn post_prune(&self, clip_ids: Vec<String>) -> Result<PruneResponse> {
        let resp = self
            .http
            .post(self.url("/api/ingest/prune"))
            .bearer_auth(&self.api_key)
            .json(&PruneRequest { clip_ids })
            .send()
            .await
            .context("POST /api/ingest/prune failed")?;
        check_status(resp.status(), "/api/ingest/prune")?;
        resp.json::<PruneResponse>()
            .await
            .context("failed to deserialize PruneResponse")
    }

    pub async fn post_curriculum_batch(
        &self,
        batch: &CurriculumIngestBatch,
    ) -> Result<serde_json::Value> {
        let resp = self
            .http
            .post(self.url("/api/ingest/curriculum"))
            .bearer_auth(&self.api_key)
            .json(batch)
            .send()
            .await
            .context("POST /api/ingest/curriculum failed")?;
        check_status(resp.status(), "/api/ingest/curriculum")?;
        resp.json::<serde_json::Value>()
            .await
            .context("failed to deserialize curriculum ingest response")
    }
}

fn check_status(status: StatusCode, endpoint: &str) -> Result<()> {
    if !status.is_success() {
        bail!("Worker endpoint {endpoint} returned HTTP {status}");
    }
    Ok(())
}
