//! `ccc-api` — the REST integration layer (FR-093, TIS §13.1, SDD §16).
//!
//! One Axum router over `ccc-service` operations. Responses are the same
//! versioned `Envelope` documents the CLI prints (`ccc.schema/1`); errors
//! are the same `ErrorEnvelope` contracts with stable TIS §13.2 codes mapped
//! to HTTP statuses. No evidence/freshness semantics live here (SDD §16.1).
//!
//! Security posture (NFR-020): bind loopback by default; optional bearer
//! token (`[api] token` / `CCC_API_TOKEN`); a non-loopback bind without a
//! token refuses to start.

use axum::{
    extract::{Path, Query, Request, State},
    http::{HeaderMap, HeaderName, StatusCode},
    middleware::{self, Next},
    response::sse::{Event as SseEvent, KeepAlive, Sse},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use ccc_domain::{CccError, ErrorCode, JobId};
use ccc_schema::{Envelope, EnvelopeMeta, ErrorEnvelope, SCHEMA_VERSION};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio_stream::StreamExt as _;
use utoipa::{OpenApi as _, ToSchema};

/// The success body shape of every endpoint: the CLI's `--json` envelope.
pub type ApiEnvelope = Envelope<Box<RawValue>>;

/// Shared router state.
#[derive(Clone)]
pub struct AppState {
    pub ctx: Arc<ccc_service::AppContext>,
    /// When set, every request must present `Authorization: Bearer <token>`.
    pub token: Option<String>,
    /// Bounded executor for heavy jobs (index/verify/eval).
    pub jobs: Arc<JobRunner>,
    /// Shared MCP server for Streamable HTTP `/mcp` + live activity log (FR-112).
    pub mcp: Arc<ccc_mcp::CccMcp>,
    /// Broadcast event bus powering `GET /v1/events` SSE (Step 6 T1).
    pub events: ccc_service::EventBus,
}

impl AppState {
    /// Convenience constructor wiring the shared context into the runner.
    pub fn new(ctx: ccc_service::AppContext, token: Option<String>) -> Self {
        let ctx = Arc::new(ctx);
        Self {
            ctx: ctx.clone(),
            token,
            jobs: Arc::new(JobRunner::new(ctx.clone())),
            mcp: Arc::new(ccc_mcp::CccMcp::from_arc(ctx, None)),
            events: ccc_service::EventBus::default(),
        }
    }
}

/// Bounded async job execution (T4): heavy operations run in spawned tasks
/// gated by a semaphore (≤ 2 at once; SQLite's single serialized writer sits
/// underneath), results land in the same job ledger the CLI records, and
/// clients poll `GET /v1/jobs/{id}`. There is no cancel endpoint (documented
/// limitation, consistent with the CLI).
#[derive(Clone)]
pub struct JobRunner {
    ctx: Arc<ccc_service::AppContext>,
    sem: Arc<tokio::sync::Semaphore>,
    /// Job ids currently executing in this process — a duplicate submit of a
    /// non-terminal job never double-executes (TIS §13.3).
    inflight: Arc<tokio::sync::Mutex<std::collections::HashSet<String>>>,
    /// Per-repository execution locks: two index/verify/eval runs on the same
    /// repository serialize (the CLI never runs them concurrently); jobs on
    /// different repositories may overlap within the semaphore bound.
    repo_locks:
        Arc<tokio::sync::Mutex<std::collections::HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
}

impl JobRunner {
    pub fn new(ctx: Arc<ccc_service::AppContext>) -> Self {
        Self {
            ctx,
            sem: Arc::new(tokio::sync::Semaphore::new(2)),
            inflight: Arc::new(tokio::sync::Mutex::new(std::collections::HashSet::new())),
            repo_locks: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
        }
    }

    /// Free heavy-job slots (exposed for tests/monitoring).
    pub fn available_heavy_slots(&self) -> usize {
        self.sem.available_permits()
    }

    async fn repo_lock(
        &self,
        repository_id: &ccc_domain::RepositoryId,
    ) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.repo_locks.lock().await;
        locks.entry(repository_id.to_string()).or_default().clone()
    }

    async fn mark(&self, job_id: JobId) -> bool {
        self.inflight.lock().await.insert(job_id.to_string())
    }

    fn spawn<F>(&self, job_id: JobId, repo_lock: Arc<tokio::sync::Mutex<()>>, fut: F)
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        let sem = self.sem.clone();
        let inflight = self.inflight.clone();
        tokio::spawn(async move {
            // Repository work serializes first; the semaphore only bounds how
            // many repos are actively processed at once (T4 ≤ 2).
            let _repo = repo_lock.lock().await;
            let _permit = sem.acquire().await;
            fut.await;
            inflight.lock().await.remove(&job_id.to_string());
        });
    }

    pub async fn submit_index(
        &self,
        job_id: JobId,
        repo: ccc_domain::RepositoryRecord,
        full: bool,
        snapshot: Option<String>,
        key: String,
    ) {
        if !self.mark(job_id).await {
            return;
        }
        let ctx = self.ctx.clone();
        let lock = self.repo_lock(&repo.repository_id).await;
        self.spawn(job_id, lock, async move {
            if let Err(e) =
                ccc_service::index_repo_record(&ctx, &repo, full, snapshot.as_deref(), Some(&key))
                    .await
            {
                let _ = ccc_service::fail_job(&ctx.store, job_id, &e).await;
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn submit_verify(
        &self,
        job_id: JobId,
        repo: ccc_domain::RepositoryRecord,
        base: String,
        head: Option<String>,
        policy: String,
        format: String,
        key: String,
    ) {
        if !self.mark(job_id).await {
            return;
        }
        let ctx = self.ctx.clone();
        let lock = self.repo_lock(&repo.repository_id).await;
        self.spawn(job_id, lock, async move {
            if let Err(e) = ccc_service::verify_record(
                &ctx,
                &repo,
                &base,
                head.as_deref(),
                &policy,
                &format,
                Some(&key),
            )
            .await
            {
                let _ = ccc_service::fail_job(&ctx.store, job_id, &e).await;
            }
        });
    }

    pub async fn submit_eval(
        &self,
        job_id: JobId,
        repo: ccc_domain::RepositoryRecord,
        suite: String,
        policy: Option<String>,
        key: String,
    ) {
        if !self.mark(job_id).await {
            return;
        }
        let ctx = self.ctx.clone();
        let lock = self.repo_lock(&repo.repository_id).await;
        self.spawn(job_id, lock, async move {
            if let Err(e) =
                ccc_service::eval_run_record(&ctx, &repo, &suite, policy.as_deref(), Some(&key))
                    .await
            {
                let _ = ccc_service::fail_job(&ctx.store, job_id, &e).await;
            }
        });
    }
}

/// Serve-time configuration (T5 wires config file + env precedence).
#[derive(Debug, Clone)]
pub struct ServeConfig {
    pub bind: SocketAddr,
    pub token: Option<String>,
}

// ---------------------------------------------------------------------------
// error mapping (TIS §13.2 → HTTP)
// ---------------------------------------------------------------------------

/// HTTP status for a stable error code. Auth failures are 401; the generic
/// `PERMISSION_DENIED` code maps to 403 (plan T3).
pub fn status_for(code: ErrorCode) -> StatusCode {
    match code {
        ErrorCode::InvalidRequest => StatusCode::BAD_REQUEST,
        ErrorCode::RepositoryNotFound | ErrorCode::SnapshotNotFound => StatusCode::NOT_FOUND,
        ErrorCode::PermissionDenied => StatusCode::FORBIDDEN,
        ErrorCode::IndexStale => StatusCode::CONFLICT,
        ErrorCode::UnsupportedLanguage => StatusCode::UNPROCESSABLE_ENTITY,
        ErrorCode::BudgetExceeded => StatusCode::UNPROCESSABLE_ENTITY,
        ErrorCode::ResourceLimitExceeded => StatusCode::PAYLOAD_TOO_LARGE,
        ErrorCode::ExecutionNotAuthorized => StatusCode::FORBIDDEN,
        ErrorCode::JobConflict => StatusCode::CONFLICT,
        ErrorCode::DependencyUnavailable => StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::InternalError => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// An operation error crossing the HTTP boundary as an `ErrorEnvelope`.
#[derive(Debug)]
pub struct ApiError(pub CccError);

impl From<CccError> for ApiError {
    fn from(err: CccError) -> Self {
        ApiError(err)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        error_response(&self.0, status_for(self.0.code)).into_response()
    }
}

fn error_response(err: &CccError, status: StatusCode) -> (StatusCode, Json<ErrorEnvelope>) {
    (status, Json(ErrorEnvelope::from_ccc(err)))
}

fn json_envelope<T: serde::Serialize>(data: &T, meta: EnvelopeMeta) -> ApiEnvelope {
    let data = serde_json::value::to_raw_value(data)
        .unwrap_or_else(|_| RawValue::from_string("null".into()).expect("null literal"));
    Envelope {
        schema_version: SCHEMA_VERSION.into(),
        data,
        meta: Some(meta),
    }
}

/// `202 Accepted` + `Location: /v1/jobs/{id}` + the job record as the body
/// (TIS §13.1: clients poll the job resource, requests never stay open).
fn accepted(job_id: &str, envelope: ApiEnvelope) -> Response {
    (
        StatusCode::ACCEPTED,
        [("Location", format!("/v1/jobs/{job_id}"))],
        Json(envelope),
    )
        .into_response()
}

/// `Idempotency-Key` header wins over an optional body field (TIS §13.3).
fn idempotency_key(headers: &HeaderMap, body_key: Option<&str>) -> Option<String> {
    headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
        .or_else(|| body_key.map(str::to_string))
}

// ---------------------------------------------------------------------------
// auth (NFR-020)
// ---------------------------------------------------------------------------

/// A non-loopback bind without a token is refused at startup (NFR-020).
pub fn validate_bind(addr: SocketAddr, token: Option<&str>) -> Result<(), CccError> {
    if !addr.ip().is_loopback() && token.is_none() {
        return Err(CccError::permission_denied(format!(
            "refusing to bind non-loopback address {addr} without an API token \
             (set [api] token in config.toml or CCC_API_TOKEN)"
        )));
    }
    Ok(())
}

async fn auth(State(state): State<AppState>, req: Request, next: Next) -> Response {
    if let Some(token) = &state.token {
        let expected = format!("Bearer {token}");
        let provided = req
            .headers()
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok());
        if provided != Some(expected.as_str()) {
            let err = CccError::permission_denied("missing or invalid bearer token");
            return error_response(&err, StatusCode::UNAUTHORIZED).into_response();
        }
    }
    next.run(req).await
}

// ---------------------------------------------------------------------------
// request DTOs
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, ToSchema)]
pub struct RepoAddRequest {
    /// Filesystem path of the git repository to register.
    pub path: String,
    /// Optional idempotency key (TIS §13.3); identical requests replay one
    /// logical job.
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct IndexJobRequest {
    #[serde(default)]
    pub full: bool,
    /// Re-index an existing snapshot id instead of capturing a new state.
    pub snapshot: Option<String>,
    /// Optional explicit idempotency key (TIS §13.3).
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ContextCompileRequest {
    /// Repository id or path; omitted resolves like the CLI (cwd / single repo).
    pub repo: Option<String>,
    pub task: String,
    pub budget: u64,
    /// `json` (default) or `markdown` — affects only a `text` response.
    pub format: Option<String>,
    /// Prompt-cache-stable two-zone ordering (ADR-009, FR-111).
    pub cache_stable: Option<bool>,
    /// Percentage of budget reserved for Tier-4 memory candidates (0..=50).
    pub memory_quota_pct: Option<u8>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct MemoryListQuery {
    pub repo: Option<String>,
    pub status: Option<String>,
    pub memory_type: Option<String>,
    pub q: Option<String>,
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct MemoryAddRequest {
    pub repo: Option<String>,
    pub title: String,
    pub summary: String,
    pub memory_type: String,
    pub scope: Option<String>,
    pub created_by: String,
    pub sharing_policy: Option<String>,
    pub sensitivity: Option<String>,
    #[serde(default)]
    pub claim_ids: Vec<String>,
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct MemorySupersedeRequest {
    pub repo: Option<String>,
    pub title: String,
    pub summary: String,
    pub memory_type: String,
    pub scope: Option<String>,
    pub created_by: String,
    pub reason: Option<String>,
    pub sharing_policy: Option<String>,
    pub sensitivity: Option<String>,
    #[serde(default)]
    pub claim_ids: Vec<String>,
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct MemoryRetractRequest {
    pub repo: Option<String>,
    pub actor: String,
    pub reason: Option<String>,
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ConflictsQuery {
    pub repo: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ConflictResolveRequest {
    pub repo: Option<String>,
    pub keep: String,
    pub drop: String,
    pub rationale: String,
    pub actor: String,
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ContextDiffRequest {
    pub bundle_a: String,
    pub bundle_b: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SnapshotDiffRequest {
    pub snapshot_a: String,
    pub snapshot_b: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct RulesAuditQuery {
    pub repo: Option<String>,
    pub base: Option<String>,
    pub head: Option<String>,
    pub format: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CardQuery {
    /// `svg` (default) or `html`.
    pub format: Option<String>,
}

#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct JobCancelRequest {
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ScipImportRequest {
    pub repo: Option<String>,
    pub index_path: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct WorkspaceCreateRequest {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub actor: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct AuditListQuery {
    pub workspace_id: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CrossRepoImpactRequest {
    pub repo: Option<String>,
    pub base: String,
    pub head: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ImpactAnalyzeRequest {
    pub repo: Option<String>,
    pub base: String,
    pub head: Option<String>,
    pub format: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct VerificationRequest {
    pub repo: Option<String>,
    pub base: String,
    pub head: Option<String>,
    /// Policy name from the data dir (default: built-in `analysis`).
    pub policy: Option<String>,
    pub format: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct EvalRunRequest {
    pub repo: Option<String>,
    /// Suite name (resolved from `./eval/suites/` or the data dir) or a
    /// direct path.
    pub suite: String,
    /// Optional retrieval-policy override TOML path (`[weights]` table).
    pub policy: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SearchQuery {
    /// Repository id or path.
    pub repo: Option<String>,
    pub q: String,
    pub limit: Option<u32>,
}

// documentation-only shapes (the wire format is a `RawValue` payload)

#[derive(Debug, ToSchema)]
pub struct EnvelopeMetaDoc {
    pub repository_id: Option<String>,
    pub snapshot_id: Option<String>,
    pub generation_id: Option<String>,
    pub request_id: Option<String>,
    pub index_current: Option<bool>,
}

#[derive(Debug, ToSchema)]
pub struct EnvelopeDoc {
    pub schema_version: String,
    #[schema(value_type = Object)]
    pub data: serde_json::Value,
    pub meta: Option<EnvelopeMetaDoc>,
}

// ---------------------------------------------------------------------------
// handlers
// ---------------------------------------------------------------------------

#[utoipa::path(get, path = "/v1/health", responses((status = 200, body = EnvelopeDoc)))]
async fn health() -> Json<ApiEnvelope> {
    let data = serde_json::json!({
        "ok": true,
        "version": env!("CARGO_PKG_VERSION"),
        "schema_version": SCHEMA_VERSION,
    });
    Json(json_envelope(&data, EnvelopeMeta::default()))
}

#[utoipa::path(
    post,
    path = "/v1/repositories",
    request_body = RepoAddRequest,
    responses(
        (status = 201, description = "Registered (idempotent per root path)", body = EnvelopeDoc),
        (status = 400, body = EnvelopeDoc)
    )
)]
async fn repositories_post(
    State(state): State<AppState>,
    Json(req): Json<RepoAddRequest>,
) -> Result<(StatusCode, Json<ApiEnvelope>), ApiError> {
    let out = ccc_service::repo_add(
        &state.ctx,
        std::path::Path::new(&req.path),
        req.idempotency_key.as_deref(),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(out.envelope())))
}

#[utoipa::path(
    get,
    path = "/v1/repositories",
    responses((status = 200, body = EnvelopeDoc))
)]
async fn repositories_get(State(state): State<AppState>) -> Result<Json<ApiEnvelope>, ApiError> {
    let out = ccc_service::repo_status(&state.ctx, None).await?;
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    get,
    path = "/v1/repositories/{id}",
    params(("id" = String, Path, description = "Repository id or path")),
    responses(
        (status = 200, body = EnvelopeDoc),
        (status = 404, body = EnvelopeDoc)
    )
)]
async fn repository_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let out = ccc_service::repo_metadata(&state.ctx, &id).await?;
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    post,
    path = "/v1/repositories/{id}/index",
    request_body = IndexJobRequest,
    params(("id" = String, Path, description = "Repository id or path")),
    responses(
        (status = 202, description = "Job accepted; poll /v1/jobs/{{id}}", body = EnvelopeDoc),
        (status = 404, body = EnvelopeDoc)
    )
)]
async fn repository_index(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<IndexJobRequest>,
) -> Result<Response, ApiError> {
    let repo = ccc_service::resolve_repo_ref(&state.ctx.store, &id).await?;
    let key = idempotency_key(&headers, req.idempotency_key.as_deref());
    let job = match &key {
        Some(k) => ccc_service::begin_job(&state.ctx.store, repo.repository_id, "index", k).await?,
        None => {
            let k = ccc_service::index_job_key(
                &state.ctx.data_dir,
                &repo,
                req.full,
                req.snapshot.as_deref(),
            )
            .await?;
            ccc_service::begin_job(&state.ctx.store, repo.repository_id, "index", &k).await?
        }
    };
    if !job.state.is_terminal() {
        state
            .jobs
            .submit_index(
                job.job_id,
                repo,
                req.full,
                req.snapshot.clone(),
                job.idempotency_key,
            )
            .await;
    }
    let out = ccc_service::job_get(&state.ctx, &job.job_id.to_string()).await?;
    Ok(accepted(&job.job_id.to_string(), out.envelope()))
}

#[utoipa::path(
    get,
    path = "/v1/repositories/{id}/snapshots",
    params(("id" = String, Path, description = "Repository id or path")),
    responses(
        (status = 200, body = EnvelopeDoc),
        (status = 404, body = EnvelopeDoc)
    )
)]
async fn repository_snapshots(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let out = ccc_service::repo_snapshots(&state.ctx, &id).await?;
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    post,
    path = "/v1/context/compile",
    request_body = ContextCompileRequest,
    responses(
        (status = 200, body = EnvelopeDoc),
        (status = 400, body = EnvelopeDoc),
        (status = 404, body = EnvelopeDoc)
    )
)]
async fn context_compile(
    State(state): State<AppState>,
    Json(req): Json<ContextCompileRequest>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let repo = match &req.repo {
        Some(r) => ccc_service::resolve_repo_ref(&state.ctx.store, r).await?,
        None => ccc_service::resolve_repo(&state.ctx.store, None).await?,
    };
    let mut out = ccc_service::context_compile_record_with_options(
        &state.ctx,
        &repo,
        &req.task,
        req.budget,
        req.format.as_deref().unwrap_or("json"),
        req.cache_stable.unwrap_or(false),
        req.memory_quota_pct,
    )
    .await?;
    // FR-010 drift projection rides in response meta only; bundle DTO bytes
    // are untouched (SDD §14.5 pattern).
    out.meta.index_current = Some(ccc_service::index_current(&state.ctx.store, &repo).await?);
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    get,
    path = "/v1/context/{id}",
    params(("id" = String, Path, description = "Bundle id")),
    responses(
        (status = 200, body = EnvelopeDoc),
        (status = 404, body = EnvelopeDoc)
    )
)]
async fn context_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let out = ccc_service::context_show(&state.ctx, &id).await?;
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    get,
    path = "/v1/search",
    params(("q" = String, Query, description = "Query text"), ("repo" = Option<String>, Query), ("limit" = Option<u32>, Query)),
    responses((status = 200, body = EnvelopeDoc), (status = 400, body = EnvelopeDoc))
)]
async fn search(
    State(state): State<AppState>,
    Query(req): Query<SearchQuery>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let repo = match &req.repo {
        Some(r) => ccc_service::resolve_repo_ref(&state.ctx.store, r).await?,
        None => ccc_service::resolve_repo(&state.ctx.store, None).await?,
    };
    let out =
        ccc_service::search_record(&state.ctx, &repo, &req.q, req.limit.unwrap_or(20)).await?;
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    post,
    path = "/v1/impact/analyze",
    request_body = ImpactAnalyzeRequest,
    responses(
        (status = 200, body = EnvelopeDoc),
        (status = 400, body = EnvelopeDoc),
        (status = 404, body = EnvelopeDoc)
    )
)]
async fn impact_analyze(
    State(state): State<AppState>,
    Json(req): Json<ImpactAnalyzeRequest>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let repo = match &req.repo {
        Some(r) => ccc_service::resolve_repo_ref(&state.ctx.store, r).await?,
        None => ccc_service::resolve_repo(&state.ctx.store, None).await?,
    };
    let out = ccc_service::impact_analyze_record(
        &state.ctx,
        &repo,
        &req.base,
        req.head.as_deref(),
        req.format.as_deref().unwrap_or("json"),
    )
    .await?;
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    post,
    path = "/v1/verification",
    request_body = VerificationRequest,
    responses(
        (status = 202, description = "Job accepted; poll /v1/jobs/{{id}}", body = EnvelopeDoc),
        (status = 400, body = EnvelopeDoc),
        (status = 403, body = EnvelopeDoc),
        (status = 404, body = EnvelopeDoc)
    )
)]
async fn verification_request(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<VerificationRequest>,
) -> Result<Response, ApiError> {
    let repo = match &req.repo {
        Some(r) => ccc_service::resolve_repo_ref(&state.ctx.store, r).await?,
        None => ccc_service::resolve_repo(&state.ctx.store, None).await?,
    };
    let policy = req.policy.unwrap_or_else(|| "analysis".into());
    let key = idempotency_key(&headers, None);
    let job = match &key {
        Some(k) => {
            ccc_service::begin_job(&state.ctx.store, repo.repository_id, "verify", k).await?
        }
        None => {
            let k = ccc_service::verify_job_key(
                &state.ctx.data_dir,
                &repo,
                &req.base,
                req.head.as_deref(),
                &policy,
            )?;
            ccc_service::begin_job(&state.ctx.store, repo.repository_id, "verify", &k).await?
        }
    };
    if !job.state.is_terminal() {
        state
            .jobs
            .submit_verify(
                job.job_id,
                repo,
                req.base.clone(),
                req.head.clone(),
                policy,
                req.format.unwrap_or_else(|| "json".into()),
                job.idempotency_key,
            )
            .await;
    }
    let out = ccc_service::job_get(&state.ctx, &job.job_id.to_string()).await?;
    Ok(accepted(&job.job_id.to_string(), out.envelope()))
}

#[utoipa::path(
    post,
    path = "/v1/evaluation/runs",
    request_body = EvalRunRequest,
    responses(
        (status = 202, description = "Job accepted; poll /v1/jobs/{{id}}", body = EnvelopeDoc),
        (status = 400, body = EnvelopeDoc),
        (status = 404, body = EnvelopeDoc)
    )
)]
async fn eval_run_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<EvalRunRequest>,
) -> Result<Response, ApiError> {
    let repo = match &req.repo {
        Some(r) => ccc_service::resolve_repo_ref(&state.ctx.store, r).await?,
        None => ccc_service::resolve_repo(&state.ctx.store, None).await?,
    };
    let key = idempotency_key(&headers, None);
    let job = match &key {
        Some(k) => {
            ccc_service::begin_job(&state.ctx.store, repo.repository_id, "eval_run", k).await?
        }
        None => {
            let k = ccc_service::eval_run_job_key(
                &state.ctx.data_dir,
                &repo,
                &req.suite,
                req.policy.as_deref(),
            )?;
            ccc_service::begin_job(&state.ctx.store, repo.repository_id, "eval_run", &k).await?
        }
    };
    if !job.state.is_terminal() {
        state
            .jobs
            .submit_eval(
                job.job_id,
                repo,
                req.suite.clone(),
                req.policy.clone(),
                job.idempotency_key,
            )
            .await;
    }
    let out = ccc_service::job_get(&state.ctx, &job.job_id.to_string()).await?;
    Ok(accepted(&job.job_id.to_string(), out.envelope()))
}

#[utoipa::path(
    get,
    path = "/v1/jobs/{id}",
    params(("id" = String, Path, description = "Job id")),
    responses(
        (status = 200, body = EnvelopeDoc),
        (status = 404, body = EnvelopeDoc)
    )
)]
async fn job_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let out = ccc_service::job_get(&state.ctx, &id).await?;
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    get,
    path = "/v1/evidence/{id}",
    params(("id" = String, Path, description = "Evidence id")),
    responses(
        (status = 200, body = EnvelopeDoc),
        (status = 404, body = EnvelopeDoc)
    )
)]
async fn evidence_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let out = ccc_service::evidence_show(&state.ctx, &id).await?;
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    get,
    path = "/v1/evaluation/runs/{id}",
    params(("id" = String, Path, description = "Evaluation run id")),
    responses(
        (status = 200, body = EnvelopeDoc),
        (status = 404, body = EnvelopeDoc)
    )
)]
async fn eval_run_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let out = ccc_service::eval_show(&state.ctx, &id).await?;
    Ok(Json(out.envelope()))
}

async fn openapi_json() -> Json<utoipa::openapi::OpenApi> {
    Json(ApiDoc::openapi())
}

async fn resolve_opt_repo_path(
    state: &AppState,
    repo: Option<&str>,
) -> Result<Option<std::path::PathBuf>, CccError> {
    match repo {
        Some(r) => {
            let rec = ccc_service::resolve_repo_ref(&state.ctx.store, r).await?;
            Ok(Some(std::path::PathBuf::from(rec.root_path)))
        }
        None => Ok(None),
    }
}

#[utoipa::path(
    get,
    path = "/v1/memories",
    params(
        ("repo" = Option<String>, Query, description = "Repository id or path"),
        ("status" = Option<String>, Query, description = "Filter by status"),
        ("memory_type" = Option<String>, Query, description = "Filter by memory type"),
        ("q" = Option<String>, Query, description = "Optional FTS query"),
        ("limit" = Option<u32>, Query, description = "Max items (default 50)")
    ),
    responses((status = 200, body = EnvelopeDoc))
)]
async fn memories_get(
    State(state): State<AppState>,
    Query(q): Query<MemoryListQuery>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let repo_path = resolve_opt_repo_path(&state, q.repo.as_deref()).await?;
    let out = if let Some(query) = q.q.as_deref() {
        ccc_service::memory_search(
            &state.ctx,
            repo_path.as_deref(),
            query,
            q.status.as_deref(),
            q.memory_type.as_deref(),
            q.limit.unwrap_or(20),
        )
        .await?
    } else {
        ccc_service::memory_list(
            &state.ctx,
            repo_path.as_deref(),
            q.status.as_deref(),
            q.memory_type.as_deref(),
            q.limit.unwrap_or(50) as usize,
        )
        .await?
    };
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    post,
    path = "/v1/memories",
    request_body = MemoryAddRequest,
    responses((status = 201, body = EnvelopeDoc))
)]
async fn memories_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<MemoryAddRequest>,
) -> Result<(StatusCode, Json<ApiEnvelope>), ApiError> {
    let repo_path = resolve_opt_repo_path(&state, req.repo.as_deref()).await?;
    let key = idempotency_key(&headers, req.idempotency_key.as_deref());
    let out = ccc_service::memory_add(
        &state.ctx,
        repo_path.as_deref(),
        &req.title,
        &req.summary,
        &req.memory_type,
        req.scope.as_deref().unwrap_or("repository"),
        &req.created_by,
        req.sharing_policy.as_deref().unwrap_or("private"),
        req.sensitivity.as_deref().unwrap_or("none"),
        &req.claim_ids,
        key.as_deref(),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(out.envelope())))
}

#[utoipa::path(
    get,
    path = "/v1/memories/{id}",
    params(("id" = String, Path, description = "Memory id")),
    responses((status = 200, body = EnvelopeDoc), (status = 404, body = EnvelopeDoc))
)]
async fn memory_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let out = ccc_service::memory_show(&state.ctx, &id).await?;
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    post,
    path = "/v1/memories/{id}/supersede",
    params(("id" = String, Path, description = "Memory id to supersede")),
    request_body = MemorySupersedeRequest,
    responses((status = 200, body = EnvelopeDoc))
)]
async fn memory_supersede_post(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<MemorySupersedeRequest>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let repo_path = resolve_opt_repo_path(&state, req.repo.as_deref()).await?;
    let key = idempotency_key(&headers, req.idempotency_key.as_deref());
    let out = ccc_service::memory_supersede(
        &state.ctx,
        repo_path.as_deref(),
        &id,
        &req.title,
        &req.summary,
        &req.memory_type,
        req.scope.as_deref().unwrap_or("repository"),
        &req.created_by,
        req.sharing_policy.as_deref().unwrap_or("private"),
        req.sensitivity.as_deref().unwrap_or("none"),
        &req.claim_ids,
        req.reason.as_deref(),
        key.as_deref(),
    )
    .await?;
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    post,
    path = "/v1/memories/{id}/retract",
    params(("id" = String, Path, description = "Memory id to retract")),
    request_body = MemoryRetractRequest,
    responses((status = 200, body = EnvelopeDoc))
)]
async fn memory_retract_post(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<MemoryRetractRequest>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let repo_path = resolve_opt_repo_path(&state, req.repo.as_deref()).await?;
    let key = idempotency_key(&headers, req.idempotency_key.as_deref());
    let out = ccc_service::memory_retract(
        &state.ctx,
        repo_path.as_deref(),
        &id,
        &req.actor,
        req.reason.as_deref(),
        key.as_deref(),
    )
    .await?;
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    get,
    path = "/v1/conflicts",
    params(("repo" = Option<String>, Query, description = "Repository id or path")),
    responses((status = 200, body = EnvelopeDoc))
)]
async fn conflicts_get(
    State(state): State<AppState>,
    Query(q): Query<ConflictsQuery>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let repo_path = resolve_opt_repo_path(&state, q.repo.as_deref()).await?;
    let out = ccc_service::conflicts(&state.ctx, repo_path.as_deref()).await?;
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    post,
    path = "/v1/conflicts/resolve",
    request_body = ConflictResolveRequest,
    responses((status = 200, body = EnvelopeDoc))
)]
async fn conflicts_resolve_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<ConflictResolveRequest>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let repo_path = resolve_opt_repo_path(&state, req.repo.as_deref()).await?;
    let key = idempotency_key(&headers, req.idempotency_key.as_deref());
    let out = ccc_service::memory_resolve(
        &state.ctx,
        repo_path.as_deref(),
        &req.keep,
        &req.drop,
        &req.rationale,
        &req.actor,
        key.as_deref(),
    )
    .await?;
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    get,
    path = "/v1/policies",
    responses((status = 200, body = EnvelopeDoc))
)]
async fn policies_get(State(state): State<AppState>) -> Result<Json<ApiEnvelope>, ApiError> {
    let out = ccc_service::policies_list(&state.ctx.data_dir).await?;
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    get,
    path = "/v1/policies/{name}",
    params(("name" = String, Path, description = "Verification policy name")),
    responses((status = 200, body = EnvelopeDoc), (status = 400, body = EnvelopeDoc))
)]
async fn policy_get(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let out = ccc_service::policies_show(&state.ctx.data_dir, &name).await?;
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    post,
    path = "/v1/context/diff",
    request_body = ContextDiffRequest,
    responses((status = 200, body = EnvelopeDoc))
)]
async fn context_diff_post(
    State(state): State<AppState>,
    Json(req): Json<ContextDiffRequest>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let out = ccc_service::context_diff(&state.ctx, &req.bundle_a, &req.bundle_b).await?;
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    post,
    path = "/v1/snapshots/diff",
    request_body = SnapshotDiffRequest,
    responses((status = 200, body = EnvelopeDoc))
)]
async fn snapshots_diff_post(
    State(state): State<AppState>,
    Json(req): Json<SnapshotDiffRequest>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let out = ccc_service::snapshot_diff(&state.ctx, &req.snapshot_a, &req.snapshot_b).await?;
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    get,
    path = "/v1/rules/audit",
    params(
        ("repo" = Option<String>, Query, description = "Repository id or path"),
        ("base" = Option<String>, Query, description = "Optional base git rev"),
        ("head" = Option<String>, Query, description = "Optional head git rev"),
        ("format" = Option<String>, Query, description = "text or markdown")
    ),
    responses((status = 200, body = EnvelopeDoc))
)]
async fn rules_audit_get(
    State(state): State<AppState>,
    Query(q): Query<RulesAuditQuery>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let repo = match &q.repo {
        Some(r) => ccc_service::resolve_repo_ref(&state.ctx.store, r).await?,
        None => ccc_service::resolve_repo(&state.ctx.store, None).await?,
    };
    let out = ccc_service::rules_audit_record(
        &state.ctx,
        &repo,
        q.base.as_deref(),
        q.head.as_deref(),
        q.format.as_deref().unwrap_or("text"),
    )
    .await?;
    Ok(Json(out.envelope()))
}

async fn mcp_http(
    State(state): State<AppState>,
    Json(req): Json<serde_json::Value>,
) -> Json<serde_json::Value> {
    let started = std::time::Instant::now();
    let method = req
        .get("method")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let name = req
        .pointer("/params/name")
        .or_else(|| req.pointer("/params/uri"))
        .and_then(|v| v.as_str())
        .unwrap_or(&method)
        .to_string();
    let resp = state.mcp.handle_http_jsonrpc(req).await;
    let ok = resp.get("error").is_none();
    state
        .events
        .publish(ccc_service::ServiceEvent::McpActivity {
            method,
            name,
            latency_ms: started.elapsed().as_millis() as u64,
            ok,
            timestamp: ccc_domain::now_rfc3339(),
        });
    Json(resp)
}

#[utoipa::path(
    post,
    path = "/v1/jobs/{id}/cancel",
    params(("id" = String, Path, description = "Job id to cancel")),
    request_body = JobCancelRequest,
    responses(
        (status = 200, body = EnvelopeDoc),
        (status = 404, body = EnvelopeDoc),
        (status = 409, body = EnvelopeDoc)
    )
)]
async fn job_cancel_post(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<JobCancelRequest>>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let reason = body.and_then(|b| b.0.reason);
    let out = ccc_service::job_cancel(&state.ctx, &id, reason.as_deref()).await?;
    state
        .events
        .publish(ccc_service::ServiceEvent::JobStateChanged {
            job_id: id,
            job_type: "job".into(),
            state: "cancelled".into(),
            timestamp: ccc_domain::now_rfc3339(),
        });
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    get,
    path = "/v1/events",
    responses((status = 200, description = "Server-Sent Events stream of live index drift, jobs, and MCP activity"))
)]
async fn events_sse(
    State(state): State<AppState>,
) -> Sse<impl tokio_stream::Stream<Item = Result<SseEvent, std::convert::Infallible>>> {
    let rx = state.events.subscribe();
    let initial = tokio_stream::once(Ok(SseEvent::default().event("heartbeat").data(
        serde_json::to_string(&ccc_service::ServiceEvent::Heartbeat {
            timestamp: ccc_domain::now_rfc3339(),
        })
        .unwrap_or_else(|_| "{}".into()),
    )));
    let live = tokio_stream::wrappers::BroadcastStream::new(rx).filter_map(|item| match item {
        Ok(ev) => {
            let data = serde_json::to_string(&ev).unwrap_or_else(|_| "{}".into());
            Some(Ok(SseEvent::default().data(data)))
        }
        Err(_) => None,
    });
    Sse::new(initial.chain(live)).keep_alive(KeepAlive::default())
}

#[utoipa::path(
    get,
    path = "/v1/cards/bundle/{id}",
    params(
        ("id" = String, Path, description = "Bundle id"),
        ("format" = Option<String>, Query, description = "svg (default) or html")
    ),
    responses((status = 200, description = "Rendered SVG or HTML Proof Card"))
)]
async fn card_bundle_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<CardQuery>,
) -> Result<Response, ApiError> {
    let fmt = q.format.as_deref().unwrap_or("svg");
    let out = ccc_service::card_bundle(&state.ctx, &id, fmt).await?;
    let content_type = if fmt == "html" {
        "text/html; charset=utf-8"
    } else {
        "image/svg+xml"
    };
    let mut resp = out.human.into_response();
    resp.headers_mut().insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static(content_type),
    );
    Ok(resp)
}

#[utoipa::path(
    post,
    path = "/v1/scip/import",
    request_body = ScipImportRequest,
    responses((status = 200, body = EnvelopeDoc), (status = 400, body = EnvelopeDoc))
)]
async fn scip_import_post(
    State(state): State<AppState>,
    Json(req): Json<ScipImportRequest>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let repo = match &req.repo {
        Some(r) => ccc_service::resolve_repo_ref(&state.ctx.store, r).await?,
        None => ccc_service::resolve_repo(&state.ctx.store, None).await?,
    };
    let out =
        ccc_service::scip_import_record(&state.ctx, &repo, std::path::Path::new(&req.index_path))
            .await?;
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    get,
    path = "/v1/agents/activity",
    responses((status = 200, body = EnvelopeDoc))
)]
async fn agents_activity_get(State(state): State<AppState>) -> Result<Json<ApiEnvelope>, ApiError> {
    let entries = state.mcp.recent_activity();
    let raw = serde_json::value::to_raw_value(&entries)
        .map_err(|e| CccError::internal_error(format!("serialize activity: {e}")))?;
    Ok(Json(Envelope {
        schema_version: ccc_schema::SCHEMA_VERSION.into(),
        data: raw,
        meta: None,
    }))
}

#[utoipa::path(
    get,
    path = "/v1/workspaces",
    responses((status = 200, body = EnvelopeDoc))
)]
async fn workspaces_get(State(state): State<AppState>) -> Result<Json<ApiEnvelope>, ApiError> {
    let out = ccc_service::workspace_list(&state.ctx).await?;
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    post,
    path = "/v1/workspaces",
    request_body = WorkspaceCreateRequest,
    responses((status = 200, body = EnvelopeDoc))
)]
async fn workspaces_post(
    State(state): State<AppState>,
    Json(req): Json<WorkspaceCreateRequest>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let actor = req.actor.as_deref().unwrap_or("api");
    let out = ccc_service::workspace_create(&state.ctx, &req.name, &req.description, actor).await?;
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    get,
    path = "/v1/audit",
    params(
        ("workspace_id" = Option<String>, Query),
        ("limit" = Option<usize>, Query)
    ),
    responses((status = 200, body = EnvelopeDoc))
)]
async fn audit_get(
    State(state): State<AppState>,
    Query(q): Query<AuditListQuery>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let out = ccc_service::audit_list(&state.ctx, q.workspace_id.as_deref(), q.limit.unwrap_or(50))
        .await?;
    Ok(Json(out.envelope()))
}

#[utoipa::path(
    post,
    path = "/v1/impact/cross-repo",
    request_body = CrossRepoImpactRequest,
    responses((status = 200, body = EnvelopeDoc))
)]
async fn impact_cross_repo_post(
    State(state): State<AppState>,
    Json(req): Json<CrossRepoImpactRequest>,
) -> Result<Json<ApiEnvelope>, ApiError> {
    let repo = match req.repo.as_deref() {
        Some(r) => ccc_service::resolve_repo_ref(&state.ctx.store, r).await?,
        None => ccc_service::resolve_repo(&state.ctx.store, None).await?,
    };
    let out =
        ccc_service::impact_cross_repo_record(&state.ctx, &repo, &req.base, req.head.as_deref())
            .await?;
    Ok(Json(out.envelope()))
}

#[derive(utoipa::OpenApi)]
#[openapi(
    info(
        title = "ccc API",
        description = "Change-aware context compiler — REST /v1 (TIS §13.1). \
                       Success bodies are the CLI's versioned envelopes (ccc.schema/1); \
                       errors are ErrorEnvelope documents with stable TIS §13.2 codes."
    ),
    paths(
        health,
        repositories_post,
        repositories_get,
        repository_get,
        repository_index,
        repository_snapshots,
        context_compile,
        context_get,
        context_diff_post,
        snapshots_diff_post,
        search,
        impact_analyze,
        verification_request,
        eval_run_post,
        eval_run_get,
        job_get,
        job_cancel_post,
        evidence_get,
        events_sse,
        memories_get,
        memories_post,
        memory_get,
        memory_supersede_post,
        memory_retract_post,
        conflicts_get,
        conflicts_resolve_post,
        policies_get,
        policy_get,
        rules_audit_get,
        card_bundle_get,
        scip_import_post,
        agents_activity_get,
        workspaces_get,
        workspaces_post,
        audit_get,
        impact_cross_repo_post
    ),
    components(schemas(
        RepoAddRequest,
        IndexJobRequest,
        ContextCompileRequest,
        ImpactAnalyzeRequest,
        VerificationRequest,
        EvalRunRequest,
        SearchQuery,
        MemoryListQuery,
        MemoryAddRequest,
        MemorySupersedeRequest,
        MemoryRetractRequest,
        ConflictsQuery,
        ConflictResolveRequest,
        ContextDiffRequest,
        SnapshotDiffRequest,
        RulesAuditQuery,
        CardQuery,
        JobCancelRequest,
        ScipImportRequest,
        WorkspaceCreateRequest,
        AuditListQuery,
        CrossRepoImpactRequest,
        EnvelopeDoc,
        EnvelopeMetaDoc
    ))
)]
pub struct ApiDoc;

const UI_INDEX_HTML: &str = include_str!("../ui/index.html");
const UI_STYLES_CSS: &str = include_str!("../ui/styles.css");
const UI_APP_JS: &str = include_str!("../ui/app.js");

async fn ui_index() -> impl IntoResponse {
    (
        [(axum::http::header::CONTENT_TYPE, "text/html; charset=utf-8")],
        UI_INDEX_HTML,
    )
}

async fn ui_styles() -> impl IntoResponse {
    (
        [(axum::http::header::CONTENT_TYPE, "text/css; charset=utf-8")],
        UI_STYLES_CSS,
    )
}

async fn ui_app_js() -> impl IntoResponse {
    (
        [(
            axum::http::header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        UI_APP_JS,
    )
}

/// The complete `/v1` router with embedded workbench UI and auth middleware applied.
pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/v1/health", get(health))
        .route("/v1/openapi.json", get(openapi_json))
        .route(
            "/v1/repositories",
            post(repositories_post).get(repositories_get),
        )
        .route("/v1/repositories/{id}", get(repository_get))
        .route("/v1/repositories/{id}/index", post(repository_index))
        .route("/v1/repositories/{id}/snapshots", get(repository_snapshots))
        .route("/v1/context/compile", post(context_compile))
        .route("/v1/context/diff", post(context_diff_post))
        .route("/v1/context/{id}", get(context_get))
        .route("/v1/snapshots/diff", post(snapshots_diff_post))
        .route("/v1/search", get(search))
        .route("/v1/impact/analyze", post(impact_analyze))
        .route("/v1/impact/cross-repo", post(impact_cross_repo_post))
        .route("/v1/verification", post(verification_request))
        .route("/v1/evaluation/runs", post(eval_run_post))
        .route("/v1/evaluation/runs/{id}", get(eval_run_get))
        .route("/v1/jobs/{id}", get(job_get))
        .route("/v1/jobs/{id}/cancel", post(job_cancel_post))
        .route("/v1/events", get(events_sse))
        .route("/v1/evidence/{id}", get(evidence_get))
        .route("/v1/memories", get(memories_get).post(memories_post))
        .route("/v1/memories/{id}", get(memory_get))
        .route("/v1/memories/{id}/supersede", post(memory_supersede_post))
        .route("/v1/memories/{id}/retract", post(memory_retract_post))
        .route("/v1/conflicts", get(conflicts_get))
        .route("/v1/conflicts/resolve", post(conflicts_resolve_post))
        .route("/v1/policies", get(policies_get))
        .route("/v1/policies/{name}", get(policy_get))
        .route("/v1/rules/audit", get(rules_audit_get))
        .route("/v1/cards/bundle/{id}", get(card_bundle_get))
        .route("/v1/scip/import", post(scip_import_post))
        .route("/v1/agents/activity", get(agents_activity_get))
        .route("/v1/workspaces", get(workspaces_get).post(workspaces_post))
        .route("/v1/audit", get(audit_get))
        .route("/mcp", post(mcp_http))
        .layer(middleware::from_fn_with_state(state.clone(), auth))
        .with_state(state);

    // Embedded 8-view local workbench (ADR-010, FR-116, ui.md v2.0).
    Router::new()
        .route("/", get(ui_index))
        .route("/ui/styles.css", get(ui_styles))
        .route("/ui/app.js", get(ui_app_js))
        .merge(api)
}

/// Initializes tracing with `RUST_LOG` (default `info`). Logs never carry
/// source content (TIS §18).
pub fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();
}

/// Validates the bind target and binds the listener (separated so callers
/// like tests can discover the OS-assigned port of `127.0.0.1:0`).
pub async fn bind_listener(cfg: &ServeConfig) -> Result<tokio::net::TcpListener, CccError> {
    validate_bind(cfg.bind, cfg.token.as_deref())?;
    let listener = tokio::net::TcpListener::bind(cfg.bind)
        .await
        .map_err(|e| CccError::internal_error(format!("cannot bind {}: {e}", cfg.bind)))?;
    Ok(listener)
}

/// Binds and serves until the listener errors (T5: wired to the `ccc serve`
/// subcommand and its config precedence).
pub async fn serve(ctx: ccc_service::AppContext, cfg: ServeConfig) -> Result<(), CccError> {
    let listener = bind_listener(&cfg).await?;
    serve_listener(listener, ctx, cfg.token).await
}

/// Serves the `/v1` router on an already-bound listener.
pub async fn serve_listener(
    listener: tokio::net::TcpListener,
    ctx: ccc_service::AppContext,
    token: Option<String>,
) -> Result<(), CccError> {
    init_tracing();
    let ctx = Arc::new(ctx);
    let app = router(AppState {
        ctx: ctx.clone(),
        token,
        jobs: Arc::new(JobRunner::new(ctx.clone())),
        mcp: Arc::new(ccc_mcp::CccMcp::from_arc(ctx, None)),
        events: ccc_service::EventBus::default(),
    });
    axum::serve(listener, app)
        .await
        .map_err(|e| CccError::internal_error(format!("server error: {e}")))?;
    Ok(())
}

/// Serves an already-constructed `AppState` on an already-bound listener (used by `ccc ui`).
pub async fn serve_state(
    listener: tokio::net::TcpListener,
    state: AppState,
) -> Result<(), CccError> {
    init_tracing();
    let app = router(state);
    axum::serve(listener, app)
        .await
        .map_err(|e| CccError::internal_error(format!("server error: {e}")))?;
    Ok(())
}

/// Header names used by the API (T4 idempotency).
pub const IDEMPOTENCY_KEY_HEADER: HeaderName = HeaderName::from_static("idempotency-key");
