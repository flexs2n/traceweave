//! `ccc` — the CLI user surface (TIS §13.4).
//!
//! Human-readable output is the default; `--json` produces full,
//! never-truncated machine envelopes. Errors exit non-zero with a stable
//! error-code JSON on stderr (ui.md §3.2: no false availability).
//!
//! Since Step 4 the operation logic lives in `ccc-service` (shared with the
//! REST API and the MCP adapter); this binary is a thin adapter: argument
//! parsing, output selection (`--json` vs the pre-rendered human text), and
//! the `init`/`doctor` diagnostics that need no store.

mod install;

use ccc_domain::*;
use ccc_schema::{ErrorEnvelope, SCHEMA_VERSION};
use clap::{Parser as ClapParser, Subcommand};
use std::path::PathBuf;

#[derive(Debug, ClapParser)]
#[command(name = "ccc", version, about = "Change-aware context compiler (CLI)")]
struct Cli {
    /// Data directory override (default: $CCC_HOME or ~/.ccc).
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    /// Machine-readable JSON output (full, never truncated).
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Initialize the ccc data directory and database.
    Init,
    /// Register a git repository.
    Repo {
        #[command(subcommand)]
        command: RepoCommand,
    },
    /// Show index status: active generation, counters, exclusions.
    Status {
        #[arg(long)]
        repo: Option<PathBuf>,
    },
    /// Index the current state of a registered repository.
    Index {
        /// Full rebuild (recovery path, TIS §7.5).
        #[arg(long)]
        full: bool,
        /// Re-index an existing snapshot id instead of capturing a new state.
        #[arg(long)]
        snapshot: Option<String>,
        /// Repository path (defaults to the current directory).
        #[arg(long)]
        repo: Option<PathBuf>,
    },
    /// Lexical + symbol search.
    Search {
        query: String,
        #[arg(long, default_value_t = 20)]
        limit: u32,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
    Context {
        #[command(subcommand)]
        command: ContextCommand,
    },
    Evidence {
        #[command(subcommand)]
        command: EvidenceCommand,
    },
    /// Engineering memory (FR-032/033/035): create, list, search, supersede,
    /// retract, resolve. Memory is subordinate to current source; agent
    /// findings stay candidates until revalidated or approved.
    Memory {
        #[command(subcommand)]
        command: MemoryCommand,
    },
    /// List current conflict pairs (both sides + scopes, UI-018 analog).
    /// Conflicts are never auto-resolved.
    Conflicts {
        #[arg(long)]
        repo: Option<PathBuf>,
    },
    /// Change-impact analysis.
    Impact {
        #[command(subcommand)]
        command: ImpactCommand,
    },
    /// Export bundles + evidence as JSON.
    Export {
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
    /// Environment diagnostics.
    Doctor,
    /// Verify a patch under an execution policy (analysis-only by default,
    /// TIS §11; suggestions are advisory until a policy authorizes execution).
    Verify {
        /// Base revision (required).
        #[arg(long)]
        base: String,
        /// Head revision (omitted: working tree).
        #[arg(long)]
        head: Option<String>,
        /// Policy name from the data dir (default: built-in `analysis`).
        #[arg(long, default_value = "analysis")]
        policy: String,
        /// Output format: json or markdown.
        #[arg(long, default_value = "json")]
        format: String,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
    /// Inspect verification policies (data-dir sourced; repo content can
    /// never define or override a policy, TIS §11.2).
    Policies {
        #[command(subcommand)]
        command: PoliciesCommand,
    },
    /// Offline evaluation of the retrieval pipeline against a hashed suite
    /// (SDD §20.2; deterministic, recorded immutably).
    Eval {
        #[command(subcommand)]
        command: EvalCommand,
    },
    /// Snapshot manifest comparison (added/removed/changed/renamed paths).
    Snapshot {
        #[command(subcommand)]
        command: SnapshotCommand,
    },
    /// Serve the REST API over HTTP (Step 4; loopback by default, NFR-020).
    Serve {
        /// Bind address override ([api] bind < CCC_API_BIND < this).
        #[arg(long)]
        bind: Option<String>,
    },
    /// Run the MCP stdio server or install client config (TIS §13.5, FR-113).
    Mcp {
        /// Default repository (id or path) for tool calls without `repo`.
        #[arg(long)]
        repo: Option<String>,
        /// Opt-in: expose `capture_memory` MCP tool (creates candidate memory + audit log).
        #[arg(long, default_value_t = false)]
        allow_memory_write: bool,
        /// Opt-in: expose `run_verification` MCP tool (policy-governed + audit log).
        #[arg(long, default_value_t = false)]
        allow_verify: bool,
        #[command(subcommand)]
        action: Option<McpAction>,
    },
    /// Install agent & git lifecycle hooks (Claude Code SessionStart, git hooks; FR-113).
    Hooks {
        #[command(subcommand)]
        command: HooksCommand,
    },
    /// Audit repo-level agent instruction files (`AGENTS.md`, `CLAUDE.md`,
    /// `.cursor/rules`, `SKILL.md`) for stale or broken code references (FR-110).
    Rules {
        #[command(subcommand)]
        command: RulesCommand,
    },
    /// Render shareable SVG/HTML Proof Cards and GitHub PR Impact Cards (FR-115).
    Card {
        #[command(subcommand)]
        command: CardCommand,
    },
    /// Inspect or cancel background jobs in the job ledger (TIS §15.3).
    Jobs {
        #[command(subcommand)]
        command: JobsCommand,
    },
    /// Watch registered repositories for working-tree drift and optionally
    /// auto-reindex in the background (Step 6 T2, TIS §7.6).
    Watch {
        /// Poll interval in seconds (default 2).
        #[arg(long, default_value_t = 2)]
        interval_secs: u64,
        /// Automatically trigger incremental reindex on drift.
        #[arg(long, default_value_t = false)]
        auto_reindex: bool,
    },
    /// Launch the zero-config embedded 8-view local developer workbench
    /// (Step 6 T4, ADR-010, FR-116, ui.md v2.0).
    Ui {
        /// Bind address override (default 127.0.0.1:7713).
        #[arg(long)]
        bind: Option<String>,
        /// Optional repository path to auto-register and index (defaults to cwd if a git repo).
        #[arg(long)]
        repo: Option<PathBuf>,
        /// Do not auto-open the system browser.
        #[arg(long, default_value_t = false)]
        no_open: bool,
        /// Also run the background drift watcher while serving the workbench.
        #[arg(long, default_value_t = true)]
        watch: bool,
    },
    /// Import SCIP semantic indexes to upgrade dependency edges to
    /// compiler-exact `resolved` status (Step 7 T1, TIS §7.3).
    Scip {
        #[command(subcommand)]
        command: ScipCommand,
    },
    /// Manage team workspaces and RBAC memberships (Step 8 T1, SDD §22).
    Workspace {
        #[command(subcommand)]
        command: WorkspaceCommand,
    },
    /// Inspect the immutable governance audit log (Step 8 T1, SDD §22).
    Audit {
        #[command(subcommand)]
        command: AuditCommand,
    },
}

#[derive(Debug, Subcommand)]
enum ScipCommand {
    /// Import a SCIP JSON index file into the active snapshot.
    Import {
        #[arg(long)]
        index: PathBuf,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum JobsCommand {
    /// Show one job record by id.
    Show { job_id: String },
    /// Cancel a queued or running job.
    Cancel {
        job_id: String,
        #[arg(long)]
        reason: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum CardCommand {
    /// Render a dark-mode SVG or HTML Proof Card for a compiled bundle.
    Bundle {
        bundle_id: String,
        /// Output format: svg (default) or html.
        #[arg(long, default_value = "svg")]
        format: String,
        /// Optional file path to write the rendered card (prints to stdout if omitted).
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Render a GitHub PR Impact & Freshness Card (Markdown + Mermaid graph).
    Pr {
        #[arg(long)]
        base: String,
        #[arg(long)]
        head: Option<String>,
        /// Optional file path to write the Markdown card (prints to stdout if omitted).
        #[arg(long)]
        output: Option<PathBuf>,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum McpAction {
    /// Auto-configure TraceWeave MCP for Claude Code, Cursor, Windsurf, Zed, Codex, or Antigravity.
    Install {
        /// Client target: claude-code|cursor|windsurf|zed|codex|antigravity|all (comma-separated).
        #[arg(long, default_value = "claude-code")]
        client: String,
        /// MCP transport: stdio (default) or http (Streamable HTTP /mcp).
        #[arg(long, default_value = "stdio")]
        transport: String,
        /// Optional default repository path/id.
        #[arg(long)]
        repo: Option<String>,
        /// Bind host:port for http transport.
        #[arg(long, default_value = "127.0.0.1:7713")]
        bind: String,
        /// Preview changes without writing files.
        #[arg(long, default_value_t = false)]
        dry_run: bool,
    },
}

#[derive(Debug, Subcommand)]
enum HooksCommand {
    /// Install drop-in Claude Code and/or Git hooks in the repository.
    Install {
        /// Target: claude-code|git|all.
        #[arg(long, default_value = "all")]
        target: String,
        /// Repository root (defaults to cwd).
        #[arg(long)]
        repo: Option<PathBuf>,
        /// Preview without writing files.
        #[arg(long, default_value_t = false)]
        dry_run: bool,
    },
}

#[derive(Debug, Subcommand)]
enum RulesCommand {
    /// Check agent instruction files against the active index and git diff.
    Audit {
        /// Optional base git revision to diff against (defaults to working-tree dirty files).
        #[arg(long)]
        base: Option<String>,
        /// Optional head git revision (defaults to HEAD when `--base` is set).
        #[arg(long)]
        head: Option<String>,
        /// Output format: text or markdown.
        #[arg(long, default_value = "text")]
        format: String,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum ContextCommand {
    /// Compile a token-budgeted context bundle for a task.
    Compile {
        #[arg(long)]
        task: String,
        #[arg(long)]
        budget: u64,
        /// Output format: json or markdown.
        #[arg(long, default_value = "json")]
        format: String,
        #[arg(long)]
        repo: Option<PathBuf>,
        /// Order bundle items into a prompt-cache-stable prefix + dynamic tail
        /// (ADR-009, FR-111).
        #[arg(long, default_value_t = false)]
        cache_stable: bool,
        /// Percentage of budget reserved for Tier-4 memory candidates (0..=50).
        #[arg(long)]
        memory_quota_pct: Option<u8>,
    },
    /// Inspect a persisted bundle.
    Show { bundle_id: String },
    /// Emit a compact Subagent Context Handoff Pack for coordinator → worker handoff (FR-114).
    Handoff { bundle_id: String },
    /// Compare two persisted bundles (post-change context refresh: item-level
    /// added/removed/changed + evidence-status flips, SDD §11.4).
    Diff {
        /// Base bundle id.
        bundle_a: String,
        /// Target bundle id.
        bundle_b: String,
    },
}

#[derive(Debug, Subcommand)]
enum RepoCommand {
    /// Register a git repository.
    Add {
        path: PathBuf,
        /// Idempotency key: identical requests yield one logical job (TIS §13.3).
        #[arg(long)]
        idempotency_key: Option<String>,
    },
    /// Repository registration status.
    Status {
        /// Optional repository path; omitted lists all repositories.
        path: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum EvidenceCommand {
    /// List versioned claims of the evidence ledger, optionally filtered by
    /// status (candidate, supported, verified, stale, conflicted, ...).
    List {
        #[arg(long)]
        status: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Show one evidence record with provenance.
    Show { evidence_id: String },
}

#[derive(Debug, Subcommand)]
enum MemoryCommand {
    /// Create a memory record (starts `candidate`; links optional claims).
    Add {
        #[arg(long)]
        title: String,
        #[arg(long)]
        summary: String,
        /// Memory type (e.g. failed_approach, invariant, convention).
        #[arg(long)]
        memory_type: String,
        /// Repository-relative directory scope (empty = repository-wide).
        #[arg(long, default_value = "")]
        scope: String,
        /// Author or producing process (recorded provenance).
        #[arg(long)]
        created_by: String,
        #[arg(long, default_value = "private")]
        sharing_policy: String,
        #[arg(long, default_value = "none")]
        sensitivity: String,
        /// Supporting claims to link (the memory projects their status).
        #[arg(long)]
        claim_id: Vec<String>,
        /// Idempotency key: identical requests yield one logical job.
        #[arg(long)]
        idempotency_key: Option<String>,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
    /// List memory records, optionally filtered by status or type.
    List {
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        memory_type: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: usize,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
    /// Show one memory record with claim links and its status history.
    Show { memory_id: String },
    /// Full-text search over memory titles and summaries (FR-035).
    Search {
        query: String,
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        memory_type: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: u32,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
    /// Edit-as-supersede: create a new version; the old record is retired as
    /// `superseded` (history immutable, SDD §5.8).
    Supersede {
        memory_id: String,
        #[arg(long)]
        title: String,
        #[arg(long)]
        summary: String,
        #[arg(long)]
        memory_type: String,
        #[arg(long, default_value = "")]
        scope: String,
        #[arg(long)]
        created_by: String,
        #[arg(long, default_value = "private")]
        sharing_policy: String,
        #[arg(long, default_value = "none")]
        sensitivity: String,
        #[arg(long)]
        claim_id: Vec<String>,
        #[arg(long)]
        reason: Option<String>,
        #[arg(long)]
        idempotency_key: Option<String>,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
    /// Retract a memory (logical removal from retrieval; history preserved).
    Retract {
        memory_id: String,
        #[arg(long)]
        actor: String,
        #[arg(long)]
        reason: Option<String>,
        #[arg(long)]
        idempotency_key: Option<String>,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
    /// Human conflict resolution (SDD §9.4 steps 7–8): the losing memory is
    /// retracted with the rationale recorded; the kept side returns to
    /// `candidate`. Conflicts are never resolved automatically.
    Resolve {
        #[arg(long)]
        keep: String,
        #[arg(long)]
        drop: String,
        #[arg(long)]
        rationale: String,
        #[arg(long)]
        actor: String,
        #[arg(long)]
        idempotency_key: Option<String>,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum ImpactCommand {
    /// Analyze base → head (head omitted = working tree).
    Analyze {
        #[arg(long)]
        base: String,
        #[arg(long)]
        head: Option<String>,
        #[arg(long, default_value = "json")]
        format: String,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
    /// Analyze cross-repository contract impact across all registered repositories (Step 8 T3).
    CrossRepo {
        #[arg(long)]
        base: String,
        #[arg(long)]
        head: Option<String>,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum EvalCommand {
    /// Run an evaluation suite (name resolved from ./eval/suites/ or the data
    /// dir; a path is accepted directly).
    Run {
        #[arg(long)]
        suite: String,
        /// Optional retrieval-policy override: a TOML file with a
        /// `[weights]` table (ADR-008 experiments; runs stay recorded).
        #[arg(long)]
        policy: Option<String>,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
    /// Show one recorded evaluation run.
    Show { run_id: String },
    /// Run ADR-008 gated offline policy optimizer and emit a candidate `[weights]` TOML
    /// (never auto-promoted; enforces held-out anti-overfit gate).
    Tune {
        #[arg(long)]
        suite: String,
        /// Optional output path to write the candidate `[weights]` TOML file.
        #[arg(long)]
        output: Option<PathBuf>,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum SnapshotCommand {
    /// Compare two snapshot manifests by id.
    Diff {
        /// Base snapshot id.
        a: String,
        /// Target snapshot id.
        b: String,
    },
}

#[derive(Debug, Subcommand)]
enum PoliciesCommand {
    /// List available policy names (built-in default + data-dir policies).
    List,
    /// Show one policy's effective contents and hash.
    Show { name: String },
}

#[derive(Debug, Subcommand)]
enum WorkspaceCommand {
    /// List team workspaces.
    List,
    /// Create a new team workspace and assign the creator as Admin.
    Create {
        name: String,
        #[arg(long, default_value = "")]
        description: String,
        #[arg(long, default_value = "local-user")]
        actor: String,
    },
}

#[derive(Debug, Subcommand)]
enum AuditCommand {
    /// List immutable governance audit events.
    List {
        /// Optional workspace id filter.
        #[arg(long)]
        workspace: Option<String>,
        /// Maximum number of events to return (default 50).
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    let output_json = cli.json;
    let result = dispatch(&cli).await;
    let code = match result {
        Ok(()) => 0,
        Err(err) => {
            if output_json {
                let envelope = ErrorEnvelope::from_ccc(&err);
                eprintln!(
                    "{}",
                    serde_json::to_string(&envelope).unwrap_or_else(|_| err.to_string())
                );
            } else {
                eprintln!("ERROR {}: {}", err.code.as_str(), err.message);
            }
            1
        }
    };
    std::process::exit(code);
}

fn emit(out: ccc_service::OpOutput, json: bool) -> Result<(), CccError> {
    if json {
        print_json(&out.envelope())
    } else {
        print!("{}", out.human);
        Ok(())
    }
}

async fn dispatch(cli: &Cli) -> Result<(), CccError> {
    let data_dir = ccc_config::resolve_data_dir(cli.data_dir.as_deref());
    match &cli.command {
        Command::Init => cmd_init(&data_dir, cli.json).await,
        Command::Doctor => cmd_doctor(&data_dir, cli.json).await,
        Command::Serve { bind } => cmd_serve(&data_dir, bind.as_deref()).await,
        Command::Mcp {
            repo,
            allow_memory_write,
            allow_verify,
            action,
        } => match action {
            Some(McpAction::Install {
                client,
                transport,
                repo: install_repo,
                bind,
                dry_run,
            }) => {
                let effective_repo = install_repo.as_deref().or(repo.as_deref());
                let data = install::install_mcp(client, transport, effective_repo, bind, *dry_run)?;
                if cli.json {
                    print_json(&ccc_schema::Envelope {
                        schema_version: ccc_schema::SCHEMA_VERSION.into(),
                        data,
                        meta: None,
                    })
                } else {
                    for entry in data["installed"].as_array().into_iter().flatten() {
                        let status = if *dry_run { "dry-run" } else { "configured" };
                        println!(
                            "[{}] {} ({}) -> {}",
                            status,
                            entry["client"].as_str().unwrap_or(""),
                            entry["transport"].as_str().unwrap_or(""),
                            entry["path"].as_str().unwrap_or("")
                        );
                    }
                    Ok(())
                }
            }
            None => {
                let ctx = ccc_service::AppContext::open(&data_dir).await?;
                ccc_mcp::run_stdio_with_permissions(
                    ctx,
                    repo.clone(),
                    ccc_mcp::McpPermissions {
                        allow_memory_write: *allow_memory_write,
                        allow_verify: *allow_verify,
                    },
                )
                .await
            }
        },
        Command::Hooks { command } => match command {
            HooksCommand::Install {
                target,
                repo,
                dry_run,
            } => {
                let root = repo.clone().unwrap_or_else(|| {
                    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
                });
                let data = install::install_hooks(target, &root, *dry_run)?;
                if cli.json {
                    print_json(&ccc_schema::Envelope {
                        schema_version: ccc_schema::SCHEMA_VERSION.into(),
                        data,
                        meta: None,
                    })
                } else {
                    for h in data["hooks"].as_array().into_iter().flatten() {
                        let status = if *dry_run { "dry-run" } else { "installed" };
                        println!(
                            "[{}] {} -> {}",
                            status,
                            h["target"].as_str().unwrap_or(""),
                            h["path"].as_str().unwrap_or("")
                        );
                    }
                    Ok(())
                }
            }
        },
        Command::Watch {
            interval_secs,
            auto_reindex,
        } => {
            let ctx = std::sync::Arc::new(ccc_service::AppContext::open(&data_dir).await?);
            let bus = ccc_service::EventBus::default();
            let mut rx = bus.subscribe();
            let cfg = ccc_watch::WatchConfig {
                interval: std::time::Duration::from_secs((*interval_secs).max(1)),
                auto_reindex: *auto_reindex,
            };
            let handle = ccc_watch::spawn_watcher(ctx, bus, cfg);
            eprintln!(
                "Watching registered repositories every {}s (auto_reindex={}) — Ctrl+C to stop",
                (*interval_secs).max(1),
                auto_reindex
            );
            loop {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {
                        handle.abort();
                        break;
                    }
                    Ok(ev) = rx.recv() => {
                        if let Ok(line) = serde_json::to_string(&ev) {
                            println!("{line}");
                        }
                    }
                }
            }
            Ok(())
        }
        Command::Ui {
            bind,
            repo,
            no_open,
            watch,
        } => {
            cmd_ui(
                &data_dir,
                bind.as_deref(),
                repo.as_deref(),
                *no_open,
                *watch,
            )
            .await
        }
        Command::Policies { command } => match command {
            PoliciesCommand::List => emit(ccc_service::policies_list(&data_dir).await?, cli.json),
            PoliciesCommand::Show { name } => {
                emit(ccc_service::policies_show(&data_dir, name).await?, cli.json)
            }
        },
        // Everything below requires an initialized store.
        _ => {
            let ctx = ccc_service::AppContext::open(&data_dir).await?;
            match &cli.command {
                Command::Repo { command } => match command {
                    RepoCommand::Add {
                        path,
                        idempotency_key,
                    } => emit(
                        ccc_service::repo_add(&ctx, path, idempotency_key.as_deref()).await?,
                        cli.json,
                    ),
                    RepoCommand::Status { path } => emit(
                        ccc_service::repo_status(&ctx, path.as_deref()).await?,
                        cli.json,
                    ),
                },
                Command::Index {
                    full,
                    snapshot,
                    repo,
                } => emit(
                    ccc_service::index_repo(&ctx, repo.as_deref(), *full, snapshot.as_deref())
                        .await?,
                    cli.json,
                ),
                Command::Status { repo } => {
                    emit(ccc_service::status(&ctx, repo.as_deref()).await?, cli.json)
                }
                Command::Search { query, limit, repo } => emit(
                    ccc_service::search(&ctx, repo.as_deref(), query, *limit).await?,
                    cli.json,
                ),
                Command::Context { command } => match command {
                    ContextCommand::Compile {
                        task,
                        budget,
                        format,
                        repo,
                        cache_stable,
                        memory_quota_pct,
                    } => emit(
                        ccc_service::context_compile_with_options(
                            &ctx,
                            repo.as_deref(),
                            task,
                            *budget,
                            format,
                            *cache_stable,
                            *memory_quota_pct,
                        )
                        .await?,
                        cli.json,
                    ),
                    ContextCommand::Show { bundle_id } => {
                        emit(ccc_service::context_show(&ctx, bundle_id).await?, cli.json)
                    }
                    ContextCommand::Handoff { bundle_id } => emit(
                        ccc_service::context_handoff(&ctx, bundle_id).await?,
                        cli.json,
                    ),
                    ContextCommand::Diff { bundle_a, bundle_b } => emit(
                        ccc_service::context_diff(&ctx, bundle_a, bundle_b).await?,
                        cli.json,
                    ),
                },
                Command::Evidence { command } => match command {
                    EvidenceCommand::List { status, limit } => emit(
                        ccc_service::evidence_list(&ctx, status.as_deref(), *limit).await?,
                        cli.json,
                    ),
                    EvidenceCommand::Show { evidence_id } => emit(
                        ccc_service::evidence_show(&ctx, evidence_id).await?,
                        cli.json,
                    ),
                },
                Command::Memory { command } => match command {
                    MemoryCommand::Add {
                        title,
                        summary,
                        memory_type,
                        scope,
                        created_by,
                        sharing_policy,
                        sensitivity,
                        claim_id,
                        idempotency_key,
                        repo,
                    } => emit(
                        ccc_service::memory_add(
                            &ctx,
                            repo.as_deref(),
                            title,
                            summary,
                            memory_type,
                            scope,
                            created_by,
                            sharing_policy,
                            sensitivity,
                            claim_id,
                            idempotency_key.as_deref(),
                        )
                        .await?,
                        cli.json,
                    ),
                    MemoryCommand::List {
                        status,
                        memory_type,
                        limit,
                        repo,
                    } => emit(
                        ccc_service::memory_list(
                            &ctx,
                            repo.as_deref(),
                            status.as_deref(),
                            memory_type.as_deref(),
                            *limit,
                        )
                        .await?,
                        cli.json,
                    ),
                    MemoryCommand::Show { memory_id } => {
                        emit(ccc_service::memory_show(&ctx, memory_id).await?, cli.json)
                    }
                    MemoryCommand::Search {
                        query,
                        status,
                        memory_type,
                        limit,
                        repo,
                    } => emit(
                        ccc_service::memory_search(
                            &ctx,
                            repo.as_deref(),
                            query,
                            status.as_deref(),
                            memory_type.as_deref(),
                            *limit,
                        )
                        .await?,
                        cli.json,
                    ),
                    MemoryCommand::Supersede {
                        memory_id,
                        title,
                        summary,
                        memory_type,
                        scope,
                        created_by,
                        sharing_policy,
                        sensitivity,
                        claim_id,
                        reason,
                        idempotency_key,
                        repo,
                    } => emit(
                        ccc_service::memory_supersede(
                            &ctx,
                            repo.as_deref(),
                            memory_id,
                            title,
                            summary,
                            memory_type,
                            scope,
                            created_by,
                            sharing_policy,
                            sensitivity,
                            claim_id,
                            reason.as_deref(),
                            idempotency_key.as_deref(),
                        )
                        .await?,
                        cli.json,
                    ),
                    MemoryCommand::Retract {
                        memory_id,
                        actor,
                        reason,
                        idempotency_key,
                        repo,
                    } => emit(
                        ccc_service::memory_retract(
                            &ctx,
                            repo.as_deref(),
                            memory_id,
                            actor,
                            reason.as_deref(),
                            idempotency_key.as_deref(),
                        )
                        .await?,
                        cli.json,
                    ),
                    MemoryCommand::Resolve {
                        keep,
                        drop,
                        rationale,
                        actor,
                        idempotency_key,
                        repo,
                    } => emit(
                        ccc_service::memory_resolve(
                            &ctx,
                            repo.as_deref(),
                            keep,
                            drop,
                            rationale,
                            actor,
                            idempotency_key.as_deref(),
                        )
                        .await?,
                        cli.json,
                    ),
                },
                Command::Conflicts { repo } => emit(
                    ccc_service::conflicts(&ctx, repo.as_deref()).await?,
                    cli.json,
                ),
                Command::Rules { command } => match command {
                    RulesCommand::Audit {
                        base,
                        head,
                        format,
                        repo,
                    } => emit(
                        ccc_service::rules_audit(
                            &ctx,
                            repo.as_deref(),
                            base.as_deref(),
                            head.as_deref(),
                            format,
                        )
                        .await?,
                        cli.json,
                    ),
                },
                Command::Card { command } => match command {
                    CardCommand::Bundle {
                        bundle_id,
                        format,
                        output,
                    } => {
                        let out = ccc_service::card_bundle(&ctx, bundle_id, format).await?;
                        if let Some(path) = output {
                            std::fs::write(path, &out.human).map_err(|e| {
                                CccError::internal_error(format!(
                                    "cannot write {}: {e}",
                                    path.display()
                                ))
                            })?;
                            if cli.json {
                                emit(out, true)
                            } else {
                                println!("Wrote {} proof card to {}", format, path.display());
                                Ok(())
                            }
                        } else {
                            emit(out, cli.json)
                        }
                    }
                    CardCommand::Pr {
                        base,
                        head,
                        output,
                        repo,
                    } => {
                        let out =
                            ccc_service::card_pr(&ctx, repo.as_deref(), base, head.as_deref())
                                .await?;
                        if let Some(path) = output {
                            std::fs::write(path, &out.human).map_err(|e| {
                                CccError::internal_error(format!(
                                    "cannot write {}: {e}",
                                    path.display()
                                ))
                            })?;
                            if cli.json {
                                emit(out, true)
                            } else {
                                println!("Wrote PR Impact & Freshness Card to {}", path.display());
                                Ok(())
                            }
                        } else {
                            emit(out, cli.json)
                        }
                    }
                },
                Command::Impact { command } => match command {
                    ImpactCommand::Analyze {
                        base,
                        head,
                        format,
                        repo,
                    } => emit(
                        ccc_service::impact_analyze(
                            &ctx,
                            repo.as_deref(),
                            base,
                            head.as_deref(),
                            format,
                        )
                        .await?,
                        cli.json,
                    ),
                    ImpactCommand::CrossRepo { base, head, repo } => emit(
                        ccc_service::impact_cross_repo(
                            &ctx,
                            repo.as_deref(),
                            base,
                            head.as_deref(),
                        )
                        .await?,
                        cli.json,
                    ),
                },
                Command::Export { output, repo } => emit(
                    ccc_service::export_data(&ctx, repo.as_deref(), output).await?,
                    cli.json,
                ),
                Command::Eval { command } => match command {
                    EvalCommand::Run {
                        suite,
                        policy,
                        repo,
                    } => emit(
                        ccc_service::eval_run(&ctx, repo.as_deref(), suite, policy.as_deref())
                            .await?,
                        cli.json,
                    ),
                    EvalCommand::Show { run_id } => {
                        emit(ccc_service::eval_show(&ctx, run_id).await?, cli.json)
                    }
                    EvalCommand::Tune {
                        suite,
                        output,
                        repo,
                    } => emit(
                        ccc_service::eval_tune(&ctx, repo.as_deref(), suite, output.as_deref())
                            .await?,
                        cli.json,
                    ),
                },
                Command::Snapshot { command } => match command {
                    SnapshotCommand::Diff { a, b } => {
                        emit(ccc_service::snapshot_diff(&ctx, a, b).await?, cli.json)
                    }
                },
                Command::Verify {
                    base,
                    head,
                    policy,
                    format,
                    repo,
                } => emit(
                    ccc_service::verify(
                        &ctx,
                        repo.as_deref(),
                        base,
                        head.as_deref(),
                        policy,
                        format,
                    )
                    .await?,
                    cli.json,
                ),
                Command::Scip { command } => match command {
                    ScipCommand::Import { index, repo } => emit(
                        ccc_service::scip_import(&ctx, repo.as_deref(), index).await?,
                        cli.json,
                    ),
                },
                Command::Jobs { command } => match command {
                    JobsCommand::Show { job_id } => {
                        emit(ccc_service::job_get(&ctx, job_id).await?, cli.json)
                    }
                    JobsCommand::Cancel { job_id, reason } => emit(
                        ccc_service::job_cancel(&ctx, job_id, reason.as_deref()).await?,
                        cli.json,
                    ),
                },
                Command::Workspace { command } => match command {
                    WorkspaceCommand::List => {
                        emit(ccc_service::workspace_list(&ctx).await?, cli.json)
                    }
                    WorkspaceCommand::Create {
                        name,
                        description,
                        actor,
                    } => emit(
                        ccc_service::workspace_create(&ctx, name, description, actor).await?,
                        cli.json,
                    ),
                },
                Command::Audit { command } => match command {
                    AuditCommand::List { workspace, limit } => emit(
                        ccc_service::audit_list(&ctx, workspace.as_deref(), *limit).await?,
                        cli.json,
                    ),
                },
                Command::Init
                | Command::Doctor
                | Command::Policies { .. }
                | Command::Serve { .. }
                | Command::Mcp { .. }
                | Command::Hooks { .. }
                | Command::Watch { .. }
                | Command::Ui { .. } => {
                    unreachable!("handled above")
                }
            }
        }
    }
}

fn print_json<T: serde::Serialize>(value: &T) -> Result<(), CccError> {
    let text = serde_json::to_string(value)
        .map_err(|e| CccError::internal_error(format!("json serialization: {e}")))?;
    println!("{text}");
    Ok(())
}

// ---------------------------------------------------------------------------
// init / doctor / serve (CLI-only diagnostics; no shared store required)
// ---------------------------------------------------------------------------

/// `ccc serve` (T5): REST API with config precedence
/// defaults < [api] in config.toml < CCC_API_BIND/CCC_API_TOKEN < --bind.
async fn cmd_serve(
    data_dir: &std::path::Path,
    bind_override: Option<&str>,
) -> Result<(), CccError> {
    let ctx = ccc_service::AppContext::open(data_dir).await?;
    let cfg = ccc_config::load_config(data_dir)?;
    let token = std::env::var("CCC_API_TOKEN")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .or_else(|| cfg.api().token.clone());
    let bind = bind_override
        .map(str::to_string)
        .or_else(|| {
            std::env::var("CCC_API_BIND")
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        })
        .unwrap_or_else(|| cfg.api().bind.clone());
    let addr: std::net::SocketAddr = bind
        .parse()
        .map_err(|_| CccError::invalid_request(format!("invalid bind address {bind:?}")))?;
    ccc_api::serve(ctx, ccc_api::ServeConfig { bind: addr, token }).await
}

/// `ccc ui` (Step 6 T4, FR-116, ADR-010): zero-config single-binary embedded
/// developer workbench. Auto-initializes `~/.ccc`, auto-registers & indexes the
/// current git repo if needed, optionally spawns the drift watcher, and opens
/// the browser.
async fn cmd_ui(
    data_dir: &std::path::Path,
    bind_override: Option<&str>,
    repo_override: Option<&std::path::Path>,
    no_open: bool,
    watch: bool,
) -> Result<(), CccError> {
    if !data_dir.exists() {
        std::fs::create_dir_all(data_dir)
            .map_err(|e| CccError::internal_error(format!("cannot create data dir: {e}")))?;
        let _ = ccc_config::write_default_config(data_dir)?;
    }
    let ctx = ccc_service::AppContext::open(data_dir).await?;

    // Best-effort auto-register + auto-index of target repo (or cwd) so first launch is <5s.
    let candidate = repo_override
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok());
    if let Some(dir) = candidate {
        if dir.join(".git").exists() && ccc_service::repo_add(&ctx, &dir, None).await.is_ok() {
            if let Ok(repo) = ccc_service::resolve_repo(&ctx.store, Some(&dir)).await {
                if !ccc_service::index_current(&ctx.store, &repo)
                    .await
                    .unwrap_or(false)
                {
                    let _ = ccc_service::index_repo_record(&ctx, &repo, false, None, None).await;
                }
            }
        }
    }

    let cfg = ccc_config::load_config(data_dir)?;
    let bind = bind_override
        .map(str::to_string)
        .unwrap_or_else(|| cfg.api().bind.clone());
    let addr: std::net::SocketAddr = bind
        .parse()
        .map_err(|_| CccError::invalid_request(format!("invalid bind address {bind:?}")))?;
    let listener = ccc_api::bind_listener(&ccc_api::ServeConfig {
        bind: addr,
        token: None,
    })
    .await?;
    let actual = listener
        .local_addr()
        .map_err(|e| CccError::internal_error(format!("local_addr: {e}")))?;
    let url = format!("http://{actual}/");
    eprintln!("TraceWeave (ccc) Workbench running at {url} — Ctrl+C to stop");

    if !no_open {
        open_browser(&url);
    }

    let state = ccc_api::AppState::new(ctx, None);
    let _watch_handle = if watch {
        Some(ccc_watch::spawn_watcher(
            state.ctx.clone(),
            state.events.clone(),
            ccc_watch::WatchConfig::default(),
        ))
    } else {
        None
    };

    ccc_api::serve_state(listener, state).await
}

fn open_browser(url: &str) {
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

async fn cmd_init(data_dir: &std::path::Path, json: bool) -> Result<(), CccError> {
    std::fs::create_dir_all(data_dir)
        .map_err(|e| CccError::internal_error(format!("cannot create data dir: {e}")))?;
    let config_path = ccc_config::write_default_config(data_dir)?;
    let _store = ccc_storage::SqliteStore::connect(&data_dir.join("ccc.db")).await?;
    if json {
        print_json(&serde_json::json!({
            "schema_version": SCHEMA_VERSION,
            "data_dir": data_dir.to_string_lossy(),
            "config_path": config_path.to_string_lossy(),
            "initialized": true
        }))?;
    } else {
        println!("Initialized ccc at {}", data_dir.display());
        println!("Config: {}", config_path.display());
    }
    Ok(())
}

struct DoctorCheck {
    name: &'static str,
    ok: bool,
    detail: String,
}

async fn cmd_doctor(data_dir: &std::path::Path, json: bool) -> Result<(), CccError> {
    let mut checks: Vec<DoctorCheck> = Vec::new();

    // Data dir writable.
    let writable = std::fs::create_dir_all(data_dir).is_ok()
        && std::fs::write(data_dir.join(".doctor-probe"), b"ok").is_ok();
    let _ = std::fs::remove_file(data_dir.join(".doctor-probe"));
    checks.push(DoctorCheck {
        name: "data_dir_writable",
        ok: writable,
        detail: data_dir.to_string_lossy().into_owned(),
    });

    // Git on PATH (Windows-relevant; plan risk R2).
    let git_ok = std::process::Command::new("git")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    checks.push(DoctorCheck {
        name: "git_on_path",
        ok: git_ok,
        detail: if git_ok {
            "git available".into()
        } else {
            "git executable not found".into()
        },
    });

    // Database + migrations.
    match ccc_storage::SqliteStore::connect(&data_dir.join("ccc.db")).await {
        Ok(_) => checks.push(DoctorCheck {
            name: "database",
            ok: true,
            detail: "opened and migrated".into(),
        }),
        Err(e) => checks.push(DoctorCheck {
            name: "database",
            ok: false,
            detail: e.message,
        }),
    }

    // Tree-sitter grammar.
    let mut extractor = ccc_tree_sitter::RustExtractor::new();
    let grammar_ok = !extractor.extract(b"fn ok() {}").parse_error;
    checks.push(DoctorCheck {
        name: "tree_sitter_rust",
        ok: grammar_ok,
        detail: if grammar_ok {
            "grammar parses".into()
        } else {
            "grammar check failed".into()
        },
    });

    let all_ok = checks.iter().all(|c| c.ok);
    if json {
        print_json(&serde_json::json!({
            "schema_version": SCHEMA_VERSION,
            "ok": all_ok,
            "checks": checks.iter().map(|c| serde_json::json!({
                "name": c.name, "ok": c.ok, "detail": c.detail
            })).collect::<Vec<_>>()
        }))?;
    } else {
        for c in &checks {
            println!(
                "{:<20} {} — {}",
                c.name,
                if c.ok { "OK  " } else { "FAIL" },
                c.detail
            );
        }
    }
    if !all_ok {
        return Err(CccError::dependency_unavailable(
            "one or more doctor checks failed",
        ));
    }
    Ok(())
}
