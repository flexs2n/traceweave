//! `ccc-mcp` — the MCP adapter (FR-094, TIS §13.5, SDD §16).
//!
//! A bounded set of **read/analysis-only** tools over `ccc-service`:
//! `repository_status`, `search_code`, `lookup_symbol`, `trace_dependencies`,
//! `compile_context`, `inspect_evidence`, `analyze_change_impact`,
//! `get_verification_results`. Mutating or execution-capable operations
//! (memory writes, indexing, verification runs) are deliberately absent —
//! they are separately permissioned work for a later step.
//!
//! Every invocation applies repository scoping (explicit argument or the
//! configured default — no cwd fallback), output caps with explicit
//! `truncated` flags, and embeds the same `Envelope` shapes as the REST API
//! so evidence semantics are shared, never re-implemented (SDD §16.1).
//! Logs never carry source content (TIS §18).

use ccc_domain::CccError;
use ccc_schema::{Envelope, SCHEMA_VERSION};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, GetPromptRequestParams,
    GetPromptResponse, GetPromptResult, Implementation, JsonObject, ListPromptsResult,
    ListResourceTemplatesResult, ListToolsResult, PaginatedRequestParams, Prompt, PromptArgument,
    PromptMessage, ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult,
    ResourceContents, ResourceTemplate, Role, ServerCapabilities, ServerConfig, Tool,
    ToolAnnotations,
};
use rmcp::{service::RequestContext, ErrorData as McpError, RoleServer, ServerHandler};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// One recorded MCP tool or resource call for live activity inspection (WB-02).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpActivityEntry {
    pub timestamp: String,
    pub method: String,
    pub name: String,
    pub repo: Option<String>,
    pub latency_ms: u64,
    pub ok: bool,
    pub truncated: bool,
}

const MAX_ACTIVITY_ENTRIES: usize = 200;

/// Default item cap for list-shaped tool output (T4/T6 caps).
pub const MAX_HITS_DEFAULT: usize = 20;
/// Hard item cap: larger client limits are clamped to this (T6).
pub const MAX_HITS_HARD: usize = 50;
/// Default compile budget for `compile_context`.
pub const DEFAULT_BUDGET_TOKENS: u64 = 4_000;
/// Hard budget cap; a larger request is rejected before compiling.
pub const MAX_BUDGET_TOKENS: u64 = 16_000;
/// Serialized-result byte cap; larger results have list fields trimmed with
/// an explicit `truncated` flag, and are refused if they still do not fit.
pub const MAX_OUTPUT_BYTES: usize = 1_000_000;
/// Default trace depth for `trace_dependencies` (1..=5).
pub const DEFAULT_TRACE_DEPTH: u32 = 3;

/// The exact tool surface — pinned by a test so nothing execution-capable or
/// memory-mutating can quietly appear here (TIS §13.5).
pub const TOOL_NAMES: [&str; 8] = [
    "repository_status",
    "search_code",
    "lookup_symbol",
    "trace_dependencies",
    "compile_context",
    "inspect_evidence",
    "analyze_change_impact",
    "get_verification_results",
];

/// Opt-in permissions for mutating or execution-capable MCP tools (Step 8 T4).
/// Both default to `false` so `CccMcp::new` stays strictly read-only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct McpPermissions {
    /// Expose `capture_memory` (creates candidate memory + writes audit event).
    pub allow_memory_write: bool,
    /// Expose `run_verification` (runs policy-governed verification + writes audit event).
    pub allow_verify: bool,
}

/// The MCP server over one `ccc-service` context (stdio + Streamable HTTP `/mcp`).
pub struct CccMcp {
    ctx: Arc<ccc_service::AppContext>,
    default_repo: Option<String>,
    output_cap: usize,
    permissions: McpPermissions,
    activity: Arc<Mutex<VecDeque<McpActivityEntry>>>,
}

impl CccMcp {
    pub fn new(ctx: ccc_service::AppContext, default_repo: Option<String>) -> Self {
        Self {
            ctx: Arc::new(ctx),
            default_repo,
            output_cap: MAX_OUTPUT_BYTES,
            permissions: McpPermissions::default(),
            activity: Arc::new(Mutex::new(VecDeque::with_capacity(MAX_ACTIVITY_ENTRIES))),
        }
    }

    pub fn from_arc(ctx: Arc<ccc_service::AppContext>, default_repo: Option<String>) -> Self {
        Self {
            ctx,
            default_repo,
            output_cap: MAX_OUTPUT_BYTES,
            permissions: McpPermissions::default(),
            activity: Arc::new(Mutex::new(VecDeque::with_capacity(MAX_ACTIVITY_ENTRIES))),
        }
    }

    /// Enables opt-in permissioned MCP tools (`capture_memory` and/or `run_verification`).
    pub fn with_permissions(mut self, permissions: McpPermissions) -> Self {
        self.permissions = permissions;
        self
    }

    pub fn recent_activity(&self) -> Vec<McpActivityEntry> {
        self.activity
            .lock()
            .map(|q| q.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn record_activity(
        &self,
        method: &str,
        name: &str,
        repo: Option<String>,
        latency_ms: u64,
        ok: bool,
        truncated: bool,
    ) {
        if let Ok(mut q) = self.activity.lock() {
            if q.len() >= MAX_ACTIVITY_ENTRIES {
                q.pop_front();
            }
            q.push_back(McpActivityEntry {
                timestamp: ccc_domain::now_rfc3339(),
                method: method.into(),
                name: name.into(),
                repo,
                latency_ms,
                ok,
                truncated,
            });
        }
    }

    /// Overrides the serialized-result byte cap (tests, profiled deployments).
    pub fn with_output_cap(mut self, cap: usize) -> Self {
        self.output_cap = cap;
        self
    }

    fn app(&self) -> &ccc_service::AppContext {
        &self.ctx
    }

    /// Repository scoping for every tool: explicit argument or configured
    /// default; unknown ids/paths are tool-level errors (never a silent
    /// fallback to cwd).
    async fn resolve_repo(
        &self,
        arg: Option<&str>,
    ) -> Result<ccc_domain::RepositoryRecord, CallToolResult> {
        let repo_ref = arg
            .map(str::to_string)
            .or_else(|| self.default_repo.clone())
            .ok_or_else(|| {
                tool_error(&CccError::invalid_request(
                    "a repository (id or path) is required: pass `repo` or configure a default",
                ))
            })?;
        ccc_service::resolve_repo_ref(&self.ctx.store, &repo_ref)
            .await
            .map_err(|e| tool_error(&e))
    }
}

fn tool_error(err: &CccError) -> CallToolResult {
    let payload = serde_json::json!({
        "schema_version": SCHEMA_VERSION,
        "error": {
            "code": err.code.as_str(),
            "message": err.message,
        },
    });
    let mut result = CallToolResult::structured_error(payload);
    if result.content.is_empty() {
        result = CallToolResult::error(vec![ContentBlock::text(format!(
            "{}: {}",
            err.code.as_str(),
            err.message
        ))]);
    }
    result
}

fn method_not_found(name: &str) -> McpError {
    McpError::invalid_params(format!("unknown tool {name:?}"), None)
}

fn internal(msg: String) -> McpError {
    McpError::internal_error(msg, None)
}

/// Args of one tool call as a typed struct (tool-level error on bad input).
fn parse_args<T: for<'de> Deserialize<'de>>(
    params: &CallToolRequestParams,
) -> Result<T, CallToolResult> {
    let args = params.arguments.clone().unwrap_or_default();
    let value = Value::Object(args);
    serde_json::from_value(value)
        .map_err(|e| tool_error(&CccError::invalid_request(format!("bad arguments: {e}"))))
}

fn clamp_limit(limit: Option<u32>) -> usize {
    limit
        .map(|l| l as usize)
        .unwrap_or(MAX_HITS_DEFAULT)
        .min(MAX_HITS_HARD)
}

/// Success response: the same envelope shape as REST (`ccc.schema/1`) with an
/// explicit `truncated` flag; list fields are trimmed (then flagged, never
/// silently byte-chopped) when the serialized result exceeds the cap.
fn finalize_result(
    envelope: serde_json::Value,
    output_cap: usize,
) -> Result<CallToolResult, McpError> {
    let mut truncated = false;
    let mut value = envelope;
    for _ in 0..32 {
        let size = serde_json::to_string(&value)
            .map_err(|e| internal(format!("serialize: {e}")))?
            .len();
        if size <= output_cap {
            value["truncated"] = Value::Bool(truncated);
            return Ok(CallToolResult::structured(value));
        }
        if !trim_largest_list(&mut value) {
            return Err(internal(format!(
                "result exceeds the {output_cap}-byte output cap even after trimming; narrow the query"
            )));
        }
        truncated = true;
    }
    Err(internal(
        "result could not be trimmed under the output cap".into(),
    ))
}

/// Halves the largest known list field under `data`. Returns false when no
/// trimmable list remains.
fn trim_largest_list(value: &mut Value) -> bool {
    const LIST_KEYS: [&str; 12] = [
        "hits",
        "items",
        "symbols",
        "edges",
        "checks",
        "verifications",
        "affected_artifacts",
        "excluded_files",
        "unsupported_files",
        "added",
        "removed",
        "changed",
    ];
    let Some(data) = value.get_mut("data") else {
        return false;
    };
    let mut best: Option<(&str, usize)> = None;
    for key in LIST_KEYS {
        if let Some(arr) = data.get_mut(key).and_then(Value::as_array_mut) {
            if arr.len() > 1 {
                let len = arr.len();
                if best.is_none() || len > best.unwrap().1 {
                    best = Some((key, len));
                }
            }
        }
    }
    match best {
        Some((key, len)) => {
            let keep = (len / 2).max(1);
            if let Some(arr) = data.get_mut(key).and_then(Value::as_array_mut) {
                arr.truncate(keep);
            }
            true
        }
        None => false,
    }
}

fn envelope_value(out: &ccc_service::OpOutput) -> Result<serde_json::Value, CallToolResult> {
    serde_json::to_value(Envelope {
        schema_version: SCHEMA_VERSION.into(),
        data: out.data.clone(),
        meta: Some(out.meta.clone()),
    })
    .map_err(|e| {
        tool_error(&CccError::internal_error(format!(
            "serialize envelope: {e}"
        )))
    })
}

fn schema_object(properties: serde_json::Value, required: &[&str]) -> Arc<JsonObject> {
    let mut schema = serde_json::Map::new();
    schema.insert("type".into(), Value::String("object".into()));
    schema.insert("properties".into(), properties);
    if !required.is_empty() {
        schema.insert(
            "required".into(),
            Value::Array(
                required
                    .iter()
                    .map(|r| Value::String(r.to_string()))
                    .collect(),
            ),
        );
    }
    Arc::new(schema)
}

fn read_only_tool(name: &'static str, description: &'static str, schema: Arc<JsonObject>) -> Tool {
    Tool::new(name, description, schema).annotate(ToolAnnotations::new().read_only(true))
}

fn mutating_tool(name: &'static str, description: &'static str, schema: Arc<JsonObject>) -> Tool {
    Tool::new(name, description, schema).annotate(ToolAnnotations::new().read_only(false))
}

#[derive(Debug, Deserialize)]
struct RepoArgs {
    repo: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SearchArgs {
    repo: String,
    query: String,
    limit: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct SymbolArgs {
    repo: String,
    symbol: String,
    limit: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct TraceArgs {
    repo: String,
    symbol: String,
    depth: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct CompileArgs {
    repo: String,
    task: String,
    budget: Option<u64>,
    cache_stable: Option<bool>,
    memory_quota_pct: Option<u8>,
}

#[derive(Debug, Deserialize)]
struct EvidenceArgs {
    evidence_id: String,
}

#[derive(Debug, Deserialize)]
struct ImpactArgs {
    repo: String,
    base: String,
    head: Option<String>,
}

#[derive(Debug, Deserialize)]
struct VerificationArgs {
    repo: Option<String>,
    verification_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CaptureMemoryArgs {
    repo: String,
    title: String,
    summary: String,
    memory_type: Option<String>,
    scope: Option<String>,
    created_by: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RunVerificationArgs {
    repo: String,
    base: String,
    head: Option<String>,
    policy: Option<String>,
}

impl ServerHandler for CccMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .enable_prompts()
                .build(),
        )
        .with_server_info(Implementation::new("ccc-mcp", env!("CARGO_PKG_VERSION")))
        .with_instructions(
            "TraceWeave (ccc) — read/analysis tools, resources, and prompts over verified, \
             provenance-carrying context. All tools are read-only; they never mutate \
             memory, execute commands, or run verifications.",
        )
    }

    async fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, McpError> {
        Ok(ListResourceTemplatesResult {
            next_cursor: None,
            resource_templates: Self::resource_templates(),
            ..Default::default()
        })
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        Ok(self.read_resource_uri(&request.uri).await?.into())
    }

    async fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, McpError> {
        Ok(ListPromptsResult {
            next_cursor: None,
            prompts: Self::prompts_list(),
            ..Default::default()
        })
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, McpError> {
        Ok(self
            .render_prompt(&request.name, request.arguments.as_ref())?
            .into())
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let repo_prop = || {
            serde_json::json!({
                "repo": { "type": "string", "description": "repository id or path" }
            })
        };
        let mut tools = Vec::new();
        tools.push(read_only_tool(
            "repository_status",
            "Index status of one repository: active generation, counters, exclusions, and whether the index is current (FR-010 drift projection in meta).",
            schema_object(repo_prop(), &[]),
        ));
        tools.push(read_only_tool(
            "search_code",
            "Lexical + symbol search with exact matches ranked first.",
            schema_object(
                serde_json::json!({
                    "repo": { "type": "string", "description": "repository id or path" },
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_HITS_HARD as u64 }
                }),
                &["repo", "query"],
            ),
        ));
        tools.push(read_only_tool(
            "lookup_symbol",
            "Exact symbol lookup (filters search to exact name matches).",
            schema_object(
                serde_json::json!({
                    "repo": { "type": "string" },
                    "symbol": { "type": "string", "description": "qualified name" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_HITS_HARD as u64 }
                }),
                &["repo", "symbol"],
            ),
        ));
        tools.push(read_only_tool(
            "trace_dependencies",
            "Breadth-first trace of outgoing dependency edges from a symbol (bounded depth 1..=5).",
            schema_object(
                serde_json::json!({
                    "repo": { "type": "string" },
                    "symbol": { "type": "string", "description": "qualified name" },
                    "depth": { "type": "integer", "minimum": 1, "maximum": 5 }
                }),
                &["repo", "symbol"],
            ),
        ));
        tools.push(read_only_tool(
            "compile_context",
            "Compile a token-budgeted, provenance-carrying context bundle for a task.",
            schema_object(
                serde_json::json!({
                    "repo": { "type": "string" },
                    "task": { "type": "string" },
                    "budget": { "type": "integer", "minimum": 1, "maximum": MAX_BUDGET_TOKENS },
                    "cache_stable": { "type": "boolean", "description": "Order items into prompt-cache-stable prefix + dynamic tail" },
                    "memory_quota_pct": { "type": "integer", "minimum": 0, "maximum": 50 }
                }),
                &["repo", "task"],
            ),
        ));
        tools.push(read_only_tool(
            "inspect_evidence",
            "Show one evidence record with full provenance.",
            schema_object(
                serde_json::json!({
                    "evidence_id": { "type": "string" }
                }),
                &["evidence_id"],
            ),
        ));
        tools.push(read_only_tool(
            "analyze_change_impact",
            "Analyze base → head (head omitted: working tree) and report affected artifacts and blind spots.",
            schema_object(
                serde_json::json!({
                    "repo": { "type": "string" },
                    "base": { "type": "string" },
                    "head": { "type": "string" }
                }),
                &["repo", "base"],
            ),
        ));
        tools.push(read_only_tool(
            "get_verification_results",
            "Read recorded verification results: latest reports for a repository, or one report with its check rows by id. This never runs a verification.",
            schema_object(
                serde_json::json!({
                    "repo": { "type": "string" },
                    "verification_id": { "type": "string" }
                }),
                &[],
            ),
        ));
        if self.permissions.allow_memory_write {
            tools.push(mutating_tool(
                "capture_memory",
                "Capture an engineering memory finding as a candidate record (requires --allow-memory-write; audited).",
                schema_object(
                    serde_json::json!({
                        "repo": { "type": "string" },
                        "title": { "type": "string" },
                        "summary": { "type": "string" },
                        "memory_type": { "type": "string" },
                        "scope": { "type": "string" },
                        "created_by": { "type": "string" }
                    }),
                    &["repo", "title", "summary"],
                ),
            ));
        }
        if self.permissions.allow_verify {
            tools.push(mutating_tool(
                "run_verification",
                "Execute policy-governed verification for base -> head (requires --allow-verify; audited).",
                schema_object(
                    serde_json::json!({
                        "repo": { "type": "string" },
                        "base": { "type": "string" },
                        "head": { "type": "string" },
                        "policy": { "type": "string" }
                    }),
                    &["repo", "base"],
                ),
            ));
        }
        Ok(ListToolsResult {
            next_cursor: None,
            tools,
            ..Default::default()
        })
    }

    async fn call_tool(
        &self,
        params: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let started = std::time::Instant::now();
        let repo_hint = params
            .arguments
            .as_ref()
            .and_then(|m| m.get("repo"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let name: &str = &params.name;
        let envelope = match name {
            "repository_status" => self.tool_repository_status(&params).await,
            "search_code" => self.tool_search_code(&params).await,
            "lookup_symbol" => self.tool_lookup_symbol(&params).await,
            "trace_dependencies" => self.tool_trace_dependencies(&params).await,
            "compile_context" => self.tool_compile_context(&params).await,
            "inspect_evidence" => self.tool_inspect_evidence(&params).await,
            "analyze_change_impact" => self.tool_analyze_change_impact(&params).await,
            "get_verification_results" => self.tool_verification_results(&params).await,
            "capture_memory" => self.tool_capture_memory(&params).await,
            "run_verification" => self.tool_run_verification(&params).await,
            other => return Err(method_not_found(other)),
        };
        let latency_ms = started.elapsed().as_millis() as u64;
        match envelope {
            Ok(value) => {
                let res = finalize_result(value, self.output_cap);
                let truncated = res
                    .as_ref()
                    .ok()
                    .and_then(|r| {
                        r.structured_content
                            .as_ref()
                            .and_then(|s| s.get("truncated"))
                            .and_then(Value::as_bool)
                    })
                    .unwrap_or(false);
                self.record_activity(
                    "tools/call",
                    name,
                    repo_hint,
                    latency_ms,
                    res.is_ok(),
                    truncated,
                );
                res.map(Into::into)
            }
            // Tool-level failure: the caller sees the stable error code.
            Err(tool_error) => {
                self.record_activity("tools/call", name, repo_hint, latency_ms, false, false);
                Ok(tool_error.into())
            }
        }
    }
}

impl CccMcp {
    async fn tool_repository_status(
        &self,
        params: &CallToolRequestParams,
    ) -> Result<Value, CallToolResult> {
        let args: RepoArgs = parse_args(params)?;
        let repo = self.resolve_repo(args.repo.as_deref()).await?;
        let status = ccc_service::status_record(self.app(), &repo)
            .await
            .map_err(|e| tool_error(&e))?;
        envelope_value(&status)
    }

    async fn tool_search_code(
        &self,
        params: &CallToolRequestParams,
    ) -> Result<Value, CallToolResult> {
        let args: SearchArgs = parse_args(params)?;
        let repo = self.resolve_repo(Some(&args.repo)).await?;
        let search = ccc_service::search_record(
            self.app(),
            &repo,
            &args.query,
            clamp_limit(args.limit) as u32,
        )
        .await
        .map_err(|e| tool_error(&e))?;
        envelope_value(&search)
    }

    async fn tool_lookup_symbol(
        &self,
        params: &CallToolRequestParams,
    ) -> Result<Value, CallToolResult> {
        let args: SymbolArgs = parse_args(params)?;
        let repo = self.resolve_repo(Some(&args.repo)).await?;
        let search = ccc_service::search_record(
            self.app(),
            &repo,
            &args.symbol,
            clamp_limit(args.limit) as u32,
        )
        .await
        .map_err(|e| tool_error(&e))?;
        // Exact-name semantics: lexical hits are not symbol lookups.
        let mut value = envelope_value(&search)?;
        if let Some(hits) = value
            .pointer_mut("/data/hits")
            .and_then(Value::as_array_mut)
        {
            hits.retain(|h| h["match_class"] == "exact");
        }
        Ok(value)
    }

    async fn tool_trace_dependencies(
        &self,
        params: &CallToolRequestParams,
    ) -> Result<Value, CallToolResult> {
        let args: TraceArgs = parse_args(params)?;
        let depth = args.depth.unwrap_or(DEFAULT_TRACE_DEPTH);
        let trace = ccc_service::trace_dependencies(self.app(), &args.repo, &args.symbol, depth)
            .await
            .map_err(|e| tool_error(&e))?;
        envelope_value(&trace)
    }

    async fn tool_compile_context(
        &self,
        params: &CallToolRequestParams,
    ) -> Result<Value, CallToolResult> {
        let args: CompileArgs = parse_args(params)?;
        let budget = args.budget.unwrap_or(DEFAULT_BUDGET_TOKENS);
        if budget > MAX_BUDGET_TOKENS {
            // Refuse BEFORE compiling (T6 gate).
            return Err(tool_error(&CccError::invalid_request(format!(
                "budget {budget} exceeds the {MAX_BUDGET_TOKENS}-token cap"
            ))));
        }
        let repo = self.resolve_repo(Some(&args.repo)).await?;
        let compile = ccc_service::context_compile_record_with_options(
            self.app(),
            &repo,
            &args.task,
            budget,
            "json",
            args.cache_stable.unwrap_or(false),
            args.memory_quota_pct,
        )
        .await
        .map_err(|e| tool_error(&e))?;
        let mut value = envelope_value(&compile)?;
        // Drift projection rides in meta only (FR-010) — bundle DTO bytes untouched.
        if let Ok(current) = ccc_service::index_current(&self.ctx.store, &repo).await {
            value["meta"]["index_current"] = Value::Bool(current);
        }
        Ok(value)
    }

    async fn tool_inspect_evidence(
        &self,
        params: &CallToolRequestParams,
    ) -> Result<Value, CallToolResult> {
        let args: EvidenceArgs = parse_args(params)?;
        let evidence = ccc_service::evidence_show(self.app(), &args.evidence_id)
            .await
            .map_err(|e| tool_error(&e))?;
        envelope_value(&evidence)
    }

    async fn tool_analyze_change_impact(
        &self,
        params: &CallToolRequestParams,
    ) -> Result<Value, CallToolResult> {
        let args: ImpactArgs = parse_args(params)?;
        let repo = self.resolve_repo(Some(&args.repo)).await?;
        let impact = ccc_service::impact_analyze_record(
            self.app(),
            &repo,
            &args.base,
            args.head.as_deref(),
            "json",
        )
        .await
        .map_err(|e| tool_error(&e))?;
        envelope_value(&impact)
    }

    async fn tool_verification_results(
        &self,
        params: &CallToolRequestParams,
    ) -> Result<Value, CallToolResult> {
        let args: VerificationArgs = parse_args(params)?;
        let results = ccc_service::verification_results(
            self.app(),
            args.repo.as_deref(),
            args.verification_id.as_deref(),
        )
        .await
        .map_err(|e| tool_error(&e))?;
        envelope_value(&results)
    }

    async fn tool_capture_memory(
        &self,
        params: &CallToolRequestParams,
    ) -> Result<Value, CallToolResult> {
        if !self.permissions.allow_memory_write {
            return Err(tool_error(&CccError::permission_denied(
                "capture_memory is disabled; restart MCP server with --allow-memory-write",
            )));
        }
        let args: CaptureMemoryArgs = parse_args(params)?;
        let repo = self.resolve_repo(Some(&args.repo)).await?;
        let actor = args.created_by.as_deref().unwrap_or("mcp-agent");
        ccc_service::check_rbac_and_audit(
            self.app(),
            None,
            actor,
            ccc_domain::Role::Contributor,
            ccc_domain::Role::Contributor,
            "mcp.capture_memory",
            &repo.repository_id.to_string(),
        )
        .await
        .map_err(|e| tool_error(&e))?;
        let out = ccc_service::memory_add(
            self.app(),
            Some(std::path::Path::new(&repo.root_path)),
            &args.title,
            &args.summary,
            args.memory_type.as_deref().unwrap_or("debugging_finding"),
            args.scope.as_deref().unwrap_or(""),
            actor,
            "private",
            "none",
            &[],
            None,
        )
        .await
        .map_err(|e| tool_error(&e))?;
        envelope_value(&out)
    }

    async fn tool_run_verification(
        &self,
        params: &CallToolRequestParams,
    ) -> Result<Value, CallToolResult> {
        if !self.permissions.allow_verify {
            return Err(tool_error(&CccError::permission_denied(
                "run_verification is disabled; restart MCP server with --allow-verify",
            )));
        }
        let args: RunVerificationArgs = parse_args(params)?;
        let repo = self.resolve_repo(Some(&args.repo)).await?;
        ccc_service::check_rbac_and_audit(
            self.app(),
            None,
            "mcp-agent",
            ccc_domain::Role::Verifier,
            ccc_domain::Role::Verifier,
            "mcp.run_verification",
            &repo.repository_id.to_string(),
        )
        .await
        .map_err(|e| tool_error(&e))?;
        let out = ccc_service::verify_record(
            self.app(),
            &repo,
            &args.base,
            args.head.as_deref(),
            args.policy.as_deref().unwrap_or("analysis"),
            "json",
            None,
        )
        .await
        .map_err(|e| tool_error(&e))?;
        envelope_value(&out)
    }

    pub fn resource_templates() -> Vec<ResourceTemplate> {
        let make = |uri: &str, name: &str, desc: &str| {
            ResourceTemplate::new(uri, name)
                .with_description(desc)
                .with_mime_type("application/json")
        };
        vec![
            make(
                "traceweave://repo/{repo}/status",
                "repository_status",
                "Repository index status and FR-010 drift state",
            ),
            make(
                "traceweave://repo/{repo}/bundle/{bundle_id}",
                "context_bundle",
                "Immutable compiled context bundle with provenance",
            ),
            make(
                "traceweave://repo/{repo}/handoff/{bundle_id}",
                "subagent_handoff",
                "Compact subagent context handoff digest (~250 tokens, FR-114)",
            ),
            make(
                "traceweave://repo/{repo}/evidence/{evidence_id}",
                "evidence_record",
                "Evidence record with full provenance",
            ),
            make(
                "traceweave://repo/{repo}/conflicts",
                "repository_conflicts",
                "Open claim and engineering memory conflicts",
            ),
            make(
                "traceweave://repo/{repo}/rules/audit",
                "rules_audit",
                "Freshness audit of AGENTS.md, CLAUDE.md, .cursor/rules, and SKILL.md",
            ),
        ]
    }

    pub async fn read_resource_uri(&self, uri: &str) -> Result<ReadResourceResult, McpError> {
        let started = std::time::Instant::now();
        let Some(rest) = uri.strip_prefix("traceweave://repo/") else {
            return Err(McpError::invalid_params(
                format!("unsupported resource URI {uri:?}; expected traceweave://repo/..."),
                None,
            ));
        };
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() < 2 {
            return Err(McpError::invalid_params(
                format!("malformed resource URI {uri:?}"),
                None,
            ));
        }
        let repo_ref = parts[0];
        let tail = &parts[1..];
        let out = match tail {
            ["status"] => {
                let repo = ccc_service::resolve_repo_ref(&self.ctx.store, repo_ref)
                    .await
                    .map_err(|e| McpError::invalid_params(e.message, None))?;
                ccc_service::status_record(self.app(), &repo)
                    .await
                    .map_err(|e| internal(e.message))?
            }
            ["conflicts"] => {
                let repo = ccc_service::resolve_repo_ref(&self.ctx.store, repo_ref)
                    .await
                    .map_err(|e| McpError::invalid_params(e.message, None))?;
                ccc_service::conflicts(self.app(), Some(std::path::Path::new(&repo.root_path)))
                    .await
                    .map_err(|e| internal(e.message))?
            }
            ["rules", "audit"] => {
                let repo = ccc_service::resolve_repo_ref(&self.ctx.store, repo_ref)
                    .await
                    .map_err(|e| McpError::invalid_params(e.message, None))?;
                ccc_service::rules_audit_record(self.app(), &repo, None, None, "json")
                    .await
                    .map_err(|e| internal(e.message))?
            }
            ["bundle", bundle_id] => ccc_service::context_show(self.app(), bundle_id)
                .await
                .map_err(|e| McpError::invalid_params(e.message, None))?,
            ["handoff", bundle_id] => ccc_service::context_handoff(self.app(), bundle_id)
                .await
                .map_err(|e| McpError::invalid_params(e.message, None))?,
            ["evidence", evidence_id] => ccc_service::evidence_show(self.app(), evidence_id)
                .await
                .map_err(|e| McpError::invalid_params(e.message, None))?,
            _ => {
                return Err(McpError::invalid_params(
                    format!("unknown resource path in {uri:?}"),
                    None,
                ))
            }
        };
        let json = out.envelope_json().map_err(|e| internal(e.message))?;
        self.record_activity(
            "resources/read",
            uri,
            Some(repo_ref.to_string()),
            started.elapsed().as_millis() as u64,
            true,
            false,
        );
        Ok(ReadResourceResult::new(vec![ResourceContents::text(
            json, uri,
        )]))
    }

    pub fn prompts_list() -> Vec<Prompt> {
        vec![
            Prompt::new(
                "investigate_bug",
                Some("Compile provenance-backed context and trace dependencies for a bug report."),
                Some(vec![
                    PromptArgument::new("repo")
                        .with_description("Repository id or path")
                        .with_required(true),
                    PromptArgument::new("symptom")
                        .with_description("Observed bug symptom or failing test")
                        .with_required(true),
                ]),
            ),
            Prompt::new(
                "review_pr_impact",
                Some("Analyze blast-radius impact, affected tests, and stale rules for a PR diff."),
                Some(vec![
                    PromptArgument::new("repo")
                        .with_description("Repository id or path")
                        .with_required(true),
                    PromptArgument::new("base")
                        .with_description("Base git revision (e.g. origin/main)")
                        .with_required(true),
                ]),
            ),
            Prompt::new(
                "audit_stale_rules",
                Some("Audit AGENTS.md, CLAUDE.md, .cursor/rules, and SKILL.md for stale or broken references."),
                Some(vec![PromptArgument::new("repo")
                    .with_description("Repository id or path")
                    .with_required(true)]),
            ),
        ]
    }

    pub fn render_prompt(
        &self,
        name: &str,
        args: Option<&JsonObject>,
    ) -> Result<GetPromptResult, McpError> {
        let arg = |k: &str| {
            args.and_then(|m| m.get(k))
                .and_then(Value::as_str)
                .unwrap_or("")
        };
        let text = match name {
            "investigate_bug" => format!(
                "Investigate the bug in repository `{}`: {}.\n\
                 1. Call `repository_status` to check index freshness.\n\
                 2. Call `compile_context` with `cache_stable: true` for this symptom.\n\
                 3. Inspect any `stale` or `conflicted` items before proposing a fix.",
                arg("repo"),
                arg("symptom")
            ),
            "review_pr_impact" => format!(
                "Review PR impact in repository `{}` against base `{}`.\n\
                 1. Call `analyze_change_impact` for `base: {}`.\n\
                 2. Read `traceweave://repo/{}/rules/audit` to check for stale AGENTS.md/CLAUDE.md rules.\n\
                 3. Summarize confirmed vs candidate blast radius and affected tests.",
                arg("repo"),
                arg("base"),
                arg("base"),
                arg("repo")
            ),
            "audit_stale_rules" => format!(
                "Audit agent instruction files in repository `{}`.\n\
                 1. Read resource `traceweave://repo/{}/rules/audit`.\n\
                 2. List every `[BROKEN]` and `[STALE]` section with exact line ranges and propose minimal edits.",
                arg("repo"),
                arg("repo")
            ),
            other => {
                return Err(McpError::invalid_params(
                    format!("unknown prompt {other:?}"),
                    None,
                ))
            }
        };
        Ok(GetPromptResult::new(vec![PromptMessage::new_text(
            Role::User,
            text,
        )]))
    }

    /// Streamable HTTP JSON-RPC 2.0 dispatcher mounted at `POST /mcp` (FR-112, ADR-011).
    pub async fn handle_http_jsonrpc(&self, req: Value) -> Value {
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or(Value::Null);
        match self.dispatch_http_jsonrpc(method, params).await {
            Ok(val) => serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": val }),
            Err(err) => serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32602, "message": err.message }
            }),
        }
    }

    async fn dispatch_http_jsonrpc(&self, method: &str, params: Value) -> Result<Value, McpError> {
        match method {
            "initialize" => Ok(serde_json::json!({
                "protocolVersion": "2025-03-26",
                "capabilities": {
                    "tools": {},
                    "resources": { "subscribe": false, "listChanged": false },
                    "prompts": { "listChanged": false }
                },
                "serverInfo": {
                    "name": "ccc-mcp",
                    "version": env!("CARGO_PKG_VERSION")
                }
            })),
            "notifications/initialized" | "ping" => Ok(serde_json::json!({})),
            "tools/list" => {
                let mut tools: Vec<Value> = TOOL_NAMES
                    .iter()
                    .map(|n| serde_json::json!({ "name": n, "annotations": { "readOnlyHint": true } }))
                    .collect();
                if self.permissions.allow_memory_write {
                    tools.push(serde_json::json!({
                        "name": "capture_memory",
                        "annotations": { "readOnlyHint": false }
                    }));
                }
                if self.permissions.allow_verify {
                    tools.push(serde_json::json!({
                        "name": "run_verification",
                        "annotations": { "readOnlyHint": false }
                    }));
                }
                Ok(serde_json::json!({ "tools": tools }))
            }
            "tools/call" => {
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let arguments = params.get("arguments").and_then(Value::as_object).cloned();
                let mut call = CallToolRequestParams::new(name.clone());
                call.arguments = arguments;
                let started = std::time::Instant::now();
                let repo_hint = call
                    .arguments
                    .as_ref()
                    .and_then(|m| m.get("repo"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let out = match name.as_str() {
                    "repository_status" => self.tool_repository_status(&call).await,
                    "search_code" => self.tool_search_code(&call).await,
                    "lookup_symbol" => self.tool_lookup_symbol(&call).await,
                    "trace_dependencies" => self.tool_trace_dependencies(&call).await,
                    "compile_context" => self.tool_compile_context(&call).await,
                    "inspect_evidence" => self.tool_inspect_evidence(&call).await,
                    "analyze_change_impact" => self.tool_analyze_change_impact(&call).await,
                    "get_verification_results" => self.tool_verification_results(&call).await,
                    "capture_memory" => self.tool_capture_memory(&call).await,
                    "run_verification" => self.tool_run_verification(&call).await,
                    other => return Err(method_not_found(other)),
                };
                let latency_ms = started.elapsed().as_millis() as u64;
                match out {
                    Ok(v) => {
                        let resp = finalize_result(v, self.output_cap)?;
                        let truncated = resp
                            .structured_content
                            .as_ref()
                            .and_then(|s| s.get("truncated"))
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        self.record_activity(
                            "tools/call",
                            &name,
                            repo_hint,
                            latency_ms,
                            true,
                            truncated,
                        );
                        serde_json::to_value(resp).map_err(|e| internal(e.to_string()))
                    }
                    Err(tool_err) => {
                        self.record_activity(
                            "tools/call",
                            &name,
                            repo_hint,
                            latency_ms,
                            false,
                            false,
                        );
                        serde_json::to_value(tool_err).map_err(|e| internal(e.to_string()))
                    }
                }
            }
            "resources/templates/list" => {
                let list = Self::resource_templates();
                serde_json::to_value(serde_json::json!({ "resourceTemplates": list }))
                    .map_err(|e| internal(e.to_string()))
            }
            "resources/read" => {
                let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
                let res = self.read_resource_uri(uri).await?;
                serde_json::to_value(res).map_err(|e| internal(e.to_string()))
            }
            "prompts/list" => {
                let list = Self::prompts_list();
                serde_json::to_value(serde_json::json!({ "prompts": list }))
                    .map_err(|e| internal(e.to_string()))
            }
            "prompts/get" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params.get("arguments").and_then(Value::as_object);
                let res = self.render_prompt(name, args)?;
                serde_json::to_value(res).map_err(|e| internal(e.to_string()))
            }
            other => Err(McpError::invalid_params(
                format!("unsupported MCP method {other:?}"),
                None,
            )),
        }
    }
}

/// Runs the stdio MCP server until the client disconnects (T7: wired to
/// `ccc mcp`).
pub async fn run_stdio(
    ctx: ccc_service::AppContext,
    default_repo: Option<String>,
) -> Result<(), CccError> {
    run_stdio_with_permissions(ctx, default_repo, McpPermissions::default()).await
}

/// Runs the stdio MCP server with explicit opt-in permissions (Step 8 T4).
pub async fn run_stdio_with_permissions(
    ctx: ccc_service::AppContext,
    default_repo: Option<String>,
    permissions: McpPermissions,
) -> Result<(), CccError> {
    let server = rmcp::serve_server(
        CccMcp::new(ctx, default_repo).with_permissions(permissions),
        rmcp::transport::stdio(),
    )
    .await
    .map_err(|e| map_service_error(e, "mcp server startup"))?;
    server
        .waiting()
        .await
        .map_err(|e| map_service_error(e, "mcp server"))?;
    Ok(())
}

fn map_service_error(e: impl std::fmt::Display, context: &str) -> CccError {
    CccError::internal_error(format!("{context}: {e}"))
}
