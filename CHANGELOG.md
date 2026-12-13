# Changelog

All notable changes to TraceWeave (`ccc`) are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Added — Step 7 (Semantic Precision, Tokenizers, Local Semantic Search, Worktrees & OTel GenAI)
- **`ccc-scip`**: SCIP JSON semantic index ingestion (`ResolutionMethod::Scip` + `ResolutionStatus::Resolved` + `ConfidenceCategory::Confirmed`), `ccc scip import`, and `POST /v1/scip/import`.
- **Pluggable Tokenizers**: `TokenizerKind` (`approximate_chars_div4`, `cl100k_code_subword`, `o200k_code_subword`) in `ccc-context-compiler`.
- **Local Zero-API-Key Semantic Retrieval**: `SemanticEmbedder` trait and deterministic 256-dim `LocalHashEmbedder` cosine ranking in `ccc-search`.
- **Git Worktree Awareness & Subagent Handoff**: `GitCli::git_common_dir` + `list_worktrees`, `ccc context handoff <bundle_id>`, and MCP resource `traceweave://repo/{repo}/handoff/{bundle_id}`.
- **OpenTelemetry GenAI Telemetry & Benchmark Harness**: Structured `ccc.genai` tracing spans (zero source logged) and offline SWE-bench/ContextBench runner (`eval/bench_runner.py`).

### Added — Step 6 (Embedded Local Workbench, Live Events, Drift Watcher, Cancel & Sandboxing)
- **Single-Binary Embedded 8-View Workbench (`ccc ui`)**: Zero-CDN dark-mode workbench (`WB-01`–`WB-08`) embedded in `ccc-api` with live SSE, Token-Budget Treemap, SVG Blast-Radius Graph + accessible table fallback, Rules Audit, Conflicts Studio, Verification Console, Diff/Eval Lab, and Proof Card Studio.
- **Real-Time Events & Job Cancellation**: `ccc_service::EventBus`, `GET /v1/events` SSE stream, `POST /v1/jobs/{id}/cancel`, and `ccc jobs show/cancel`.
- **Working-Tree Drift Watcher (`ccc-watch`)**: Debounced git drift monitor with optional background auto-reindex (`ccc watch`).
- **Cross-Platform OS/OCI Verification Sandboxing**: `SandboxMode` (`none` | `os` | `oci`) supporting Linux `bwrap`, macOS `sandbox-exec`, and OCI `podman`/`docker` with fail-closed `unavailable` semantics.

### Added — Step 5 (Multi-Language Core, Agent Rules Freshness, Modern MCP & Viral Cards)
- **Polyglot Tree-sitter**: TypeScript, TSX, JavaScript, Python, and Go extractors alongside Rust (`LanguageExtractor`).
- **Agent Rules Freshness (`ccc rules audit`)**: Audits `AGENTS.md`, `CLAUDE.md`, `.cursor/rules/*.mdc`, `SKILL.md`, and `.github/copilot-instructions.md` for broken paths and stale sections.
- **Compiler Upgrades**: Reserved Tier-4 memory quota (resolving dogfood D-6) and opt-in prompt-cache-stable two-zone ordering (`--cache-stable`, ADR-009).
- **REST API v2 Parity & Modern MCP**: 12 new `/v1` routes (`/v1/memories*`, `/v1/conflicts*`, `/v1/policies*`, `/v1/context/diff`, `/v1/snapshots/diff`, `/v1/rules/audit`), MCP Resources, MCP Prompts, Streamable HTTP `POST /mcp`, and `/v1/agents/activity`.
- **Zero-Config Installers & Viral Cards**: `ccc mcp install`, `ccc hooks install`, `ccc-cards` (SVG/HTML Proof Cards + Mermaid PR Impact Cards), and `action/action.yml`.

### Added — Steps 1–4 (Foundation, Verification, Memory & Integrations)
- Core 20-crate Rust workspace: BLAKE3 snapshots, SQLite WAL + FTS5, Tree-sitter Rust, evidence ledger, selective claim invalidation, context compiler (`policy-v1`), change-impact analysis, policy-gated verification, offline eval harness (`docs/eval-log.md`), persistent engineering memory with contradiction detection and freshness projection, canonical `ccc-service`, Axum `/v1` REST + OpenAPI, and `rmcp` stdio MCP server.
