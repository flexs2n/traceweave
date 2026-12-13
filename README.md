<div align="center">

# TraceWeave (`ccc`)

**Change-Aware Context Compiler & Engineering Freshness Engine for AI Coding Agents**

[![CI](https://img.shields.io/github/actions/workflow/status/traceweave/traceweave/ci.yml?branch=main&label=CI&style=flat-square)](.github/workflows/ci.yml)
[![Rust](https://img.shields.io/badge/rust-2021%20%7C%20unsafe__code%3Dforbid-orange?style=flat-square&logo=rust)](Cargo.toml)
[![MCP](https://img.shields.io/badge/MCP-stdio%20%2B%20Streamable%20HTTP-blue?style=flat-square)](crates/ccc-mcp)
[![Tests](https://img.shields.io/badge/tests-181%20passing%20%7C%2023%20crates-brightgreen?style=flat-square)](scripts/check.ps1)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-lightgrey?style=flat-square)](LICENSE)

*Single static Rust binary · Local-first SQLite + FTS5 + BLAKE3 · Zero cloud account · Zero API keys required*

[30-Second Quick Start](#-30-second-quick-start) · [Why TraceWeave?](#-why-traceweave) · [Embedded Workbench](#-embedded-local-workbench-ccc-ui) · [MCP & Agents](#-mcp--ai-coding-agents) · [Architecture](#-architecture) · [Contributing](CONTRIBUTING.md)

</div>

---

## Why TraceWeave?

AI coding agents fail on real repositories for predictable reasons: **stale `AGENTS.md`/`CLAUDE.md` rules**, **bloated or unbudgeted context**, **missed blast-radius dependencies**, and **unverified claims treated as truth**.

**TraceWeave (`ccc`)** treats repository context as **versioned, content-addressed engineering evidence** with explicit freshness states, conservative dependency resolution, prompt-cache-stable compilation, and honest policy-gated verification.

| Capability | Naive RAG / Grep | Static `CLAUDE.md` | **TraceWeave (`ccc`)** |
| --- | --- | --- | --- |
| Immutable snapshot provenance (commit + dirty tree) | No | No | **BLAKE3 content-addressed snapshots** |
| Detects stale `AGENTS.md` / `CLAUDE.md` / `.cursor/rules` | No | Silently rots | **`ccc rules audit` + PR freshness alerts** |
| Token-budgeted, deterministic, explainable bundles | Best-effort | Manual | **Tiered quotas + explicit omissions + `--cache-stable`** |
| Multi-language syntax + SCIP semantic graph | Text chunks | None | **Tree-sitter (Rust, TS/JS, Python, Go) + SCIP** |
| Persistent memory with contradiction detection | Overwrites | Manual | **Immutable history + conflict studio (never auto-resolved)** |
| Verification & claim revalidation | None | None | **Policy-gated, OS/OCI sandboxed, fail-closed** |
| Local-first & zero mandatory LLM calls | Usually cloud | Local | **100% local Rust binary + SQLite WAL/FTS5** |

---

## 30-Second Quick Start

### Install from source (Rust 1.82+)

```bash
git clone https://github.com/traceweave/traceweave.git
cd traceweave
cargo install --path crates/ccc-cli
```

### 1. Launch the Zero-Config Local Workbench (`< 5s`)

```bash
cd /path/to/your-repo
ccc ui
```

`ccc ui` automatically initializes `~/.ccc`, registers and indexes the current git repository, starts the live drift watcher, and opens the **8-view embedded dark-mode workbench** at `http://127.0.0.1:7713/` (no Node.js runtime required).

### 2. Connect Your AI Coding Agent in One Command

```bash
# Auto-configure Claude Code, Cursor, Windsurf, Zed, Codex, or Antigravity
ccc mcp install --client claude-code
ccc mcp install --client cursor --transport http
ccc hooks install --target all
```

### 3. Audit Stale `AGENTS.md` / `CLAUDE.md` Rules

```bash
ccc rules audit --base origin/main --format markdown
```

### 4. Compile a Prompt-Cache-Stable Context Bundle & Proof Card

```bash
ccc context compile \
  --task "how does snapshot manifest hashing stay deterministic" \
  --budget 4000 \
  --cache-stable \
  --format markdown

# Generate a shareable dark-mode SVG Proof Card or GitHub PR Impact Card
ccc card bundle <bundle-id> --format svg --output proof-card.svg
ccc card pr --base origin/main --head HEAD --output pr-card.md
```

---

## Key Features

- **Polyglot Code Intelligence**: Tree-sitter extraction for **Rust, TypeScript, TSX, JavaScript, Python, and Go**, plus compiler-exact **SCIP semantic index ingestion** (`ccc scip import`) upgrading dependency edges to `ResolutionStatus::Resolved`.
- **Freshness-Aware Agent Rules (`ccc rules audit`)**: Parses `AGENTS.md`, `CLAUDE.md`, `.cursor/rules/*.mdc`, `SKILL.md`, and `.github/copilot-instructions.md`, flagging broken file paths and sections invalidated by recent commits or stale claims.
- **Deterministic Context Compiler**:
  - Multi-channel candidate generation (exact symbol, FTS5 lexical, bounded dependency graph, test associations, persistent engineering memory, and local zero-API-key semantic similarity).
  - **Reserved Tier-4 Memory Quotas** (preventing memory starvation under tight budgets).
  - **Prompt-Cache-Stable Prefix Ordering (`--cache-stable`, ADR-009)**: Deterministic two-zone layout (`stable_prefix` + `dynamic_tail`) maximizing Anthropic/OpenAI/Gemini prompt-cache hit rates.
  - **Pluggable Tokenizers**: `approximate_chars_div4` (default), `cl100k_code_subword`, and `o200k_code_subword`.
  - **Subagent Context Handoff Packs** (`ccc context handoff <bundle-id>`): ~250-token provenance-anchored digests for coordinator → worker subagent handoffs.
- **Persistent Engineering Memory & Conflict Studio**: Human-authored records with immutable supersede/retract history, candidate agent-finding capture from failed authorized runs (never auto-promoted), conservative contradiction detection keeping both sides inspectable, and claim-linked freshness projection.
- **Honest, Fail-Closed Verification**: Data-dir-only execution policies (`~/.ccc/policies/<name>.toml`; repo content can never define or override policies), exact argv-prefix allowlists, minimal scrubbed environments, process-tree timeouts, and cross-platform **OS (`bwrap` / `sandbox-exec`) & OCI (`podman` / `docker --network=none --read-only`) sandboxing** that fails closed as `unavailable` when missing.
- **Shareable Viral Artifacts**: Dark-mode **SVG & self-contained HTML Proof Cards** (`ccc card bundle`, `GET /v1/cards/bundle/{id}`) and a drop-in **GitHub Action PR Impact & Freshness Card** ([`action/action.yml`](action/action.yml)) with Mermaid blast-radius graphs.

---

## Embedded Local Workbench (`ccc ui`)

Served directly from the single `ccc` binary with live SSE (`/v1/events`) updates and keyboard navigation (`1`–`8` view switch, `t` graph/table toggle):

| View | Route | Purpose |
| --- | --- | --- |
| **WB-01** | `/` | Repo launch, live `index_current` drift pill, `AGENTS.md` staleness banner, snapshots |
| **WB-02** | `/agents` | Real-time MCP tool & resource activity stream (`POST /mcp` + `/v1/events`) |
| **WB-03** | `/compiler` | Interactive Context Compiler, stacked Token-Budget Treemap, `--cache-stable` toggle, Proof Cards |
| **WB-04** | `/graph` | Unified code/symbol search + interactive SVG Blast-Radius Impact Graph (with accessible table fallback) |
| **WB-05** | `/memory` | Engineering Memory, side-by-side Conflicts Studio, and `AGENTS.md`/`CLAUDE.md` Rules Audit |
| **WB-06** | `/verify` | Read-only `$CCC_HOME/policies` viewer & verification console |
| **WB-07** | `/eval` | Context Bundle Diff, Snapshot Diff, and Evaluation Suite runner |
| **WB-08** | `/integrations` | One-click MCP client configs, GitHub Action YAML, and live SVG Proof Card preview |

---

## MCP & AI Coding Agents

TraceWeave ships **dual MCP transports**:
- **Stdio**: `ccc mcp [--repo <id|path>]`
- **Streamable HTTP**: `POST http://127.0.0.1:7713/mcp` (served by `ccc serve` / `ccc ui`)

**8 Pinned Read-Only Tools** (annotated `readOnlyHint: true`, repo-scoped without silent cwd fallback, explicit `truncated` caps):
`repository_status` · `search_code` · `lookup_symbol` · `trace_dependencies` · `compile_context` · `inspect_evidence` · `analyze_change_impact` · `get_verification_results`

**MCP Resources** (`traceweave://repo/{repo}/...`):
`status` · `bundle/{bundle_id}` · `handoff/{bundle_id}` · `evidence/{evidence_id}` · `conflicts` · `rules/audit`

**MCP Prompts**:
`investigate_bug` · `review_pr_impact` · `audit_stale_rules`

---

## GitHub Action (PR Impact & Freshness Card)

Drop [`action/action.yml`](action/action.yml) into any workflow to post blast-radius Mermaid graphs and stale `AGENTS.md`/`CLAUDE.md` alerts on every PR:

```yaml
- uses: traceweave/action@v1
  with:
    base: origin/main
    head: HEAD
    output-file: traceweave-pr-card.md
```

---

## Architecture

Every operation lives **once** in `ccc-service` and is consumed by the CLI, REST `/v1` API, MCP server, and Embedded Workbench so evidence and freshness semantics are never duplicated.

```mermaid
flowchart TB
    subgraph Surfaces
        CLI["ccc CLI"]
        REST["ccc-api (Axum /v1 + OpenAPI + SSE)"]
        MCP["ccc-mcp (stdio + Streamable HTTP /mcp)"]
        UI["Embedded 8-View Workbench (ccc ui)"]
    end

    SVC["ccc-service (Canonical Operation Layer + EventBus + OTel GenAI)"]

    CLI --> SVC
    REST --> SVC
    MCP --> SVC
    UI --> REST

    subgraph Core["Modular Rust Engine (23 Crates, unsafe_code = forbid)"]
        IDX["ccc-indexer + ccc-tree-sitter + ccc-scip"]
        COMP["ccc-context-compiler + ccc-search"]
        MEM["ccc-evidence + ccc-memory (rules audit & conflicts)"]
        VER["ccc-impact + ccc-verification (OS/OCI sandbox) + ccc-evaluation"]
        AUX["ccc-jobs + ccc-cards + ccc-watch"]
    end

    SVC --> IDX & COMP & MEM & VER & AUX

    STORE["ccc-storage (SQLite WAL + FTS5 + BLAKE3 Content-Addressed Blobs)"]
    IDX & COMP & MEM & VER & AUX --> STORE
```

### Workspace Crates (23)

| Crate | Responsibility |
| --- | --- |
| `ccc-domain` | Opaque UUIDv7 IDs, canonical enums, error taxonomy, entity records, canonical JSON |
| `ccc-config` | Configuration precedence (`defaults < config.toml < env < flags`) & `configuration_hash` |
| `ccc-repository` | `GitProvider`/`GitCli` adapter, registration, history recency, worktree detection |
| `ccc-snapshot` | Immutable working-tree snapshot identity & deterministic BLAKE3 manifest hash |
| `ccc-storage` | Async store traits, SQLite WAL + FTS5 adapter, atomic BLAKE3 blob store |
| `ccc-schema` | Versioned `ccc.schema/1` envelopes, bundle DTOs, canonical hashing, Markdown rendering |
| `ccc-tree-sitter` | Polyglot Tree-sitter extractors (Rust, TypeScript, TSX, JavaScript, Python, Go) |
| `ccc-scip` | SCIP semantic index ingestion (`ResolutionMethod::Scip` + `Resolved` edges) |
| `ccc-indexer` | Cache-aware bounded-concurrency incremental indexing & atomic generation publication |
| `ccc-search` | Exact symbol + FTS5 lexical search + local zero-API-key semantic cosine retrieval |
| `ccc-evidence` | Evidence ledger, source-fact claims, selective change-triggered invalidation |
| `ccc-memory` | Engineering memory, contradiction detection, freshness projection, `AGENTS.md` rules audit |
| `ccc-context-compiler` | Multi-channel retrieval, tiered quotas, `--cache-stable` prefix ordering, pluggable tokenizers |
| `ccc-impact` | Rename-aware git diff → reverse-edge BFS blast-radius report with conservative confidence |
| `ccc-verification` | Data-dir policies, test selection, OS/OCI sandboxed executor, scoped claim revalidation |
| `ccc-evaluation` | Offline deterministic retrieval/integrity evaluation harness (`docs/eval-log.md`, ADR-008) |
| `ccc-jobs` | Idempotent job ledger, state machine, payload persistence, cancellation |
| `ccc-cards` | Pure-Rust dark-mode SVG/HTML Proof Cards & GitHub PR Impact/Freshness Cards |
| `ccc-watch` | Debounced working-tree drift watcher & optional background auto-reindexer |
| `ccc-service` | Single canonical operation layer, real-time `EventBus`, and `ccc.genai` telemetry |
| `ccc-api` | Axum `/v1` REST API, `utoipa` OpenAPI, SSE `/v1/events`, `/mcp`, embedded 8-view UI |
| `ccc-mcp` | `rmcp` stdio + Streamable HTTP MCP server (8 read-only tools, Resources, Prompts) |
| `ccc-cli` | Thin `ccc` binary (`ui`, `serve`, `mcp`, `rules`, `card`, `scip`, `watch`, `hooks`, …) |

---

## Correctness & Security Posture

- **No unsafe code**: `#![forbid(unsafe_code)]` enforced across the entire workspace.
- **Honest resolution**: Tree-sitter name-level references stay `candidate` by default; `resolved` requires exact uniqueness or SCIP semantic resolution.
- **Untrusted repository model**: Repository content can never define, extend, or override verification policies (`~/.ccc/policies/*.toml` only).
- **Loopback by default**: `ccc serve` / `ccc ui` bind `127.0.0.1:7713`; non-loopback binds refuse to start without `CCC_API_TOKEN` Bearer auth.
- **Empirical discipline (ADR-008)**: Ranking or weight changes require recorded A/B runs in [`docs/eval-log.md`](docs/eval-log.md) over immutable hashed suites (`eval/suites/*.toml` + [`eval/bench_runner.py`](eval/bench_runner.py)).

---

## Development

```bash
# Linux / macOS
./scripts/check.sh

# Windows (PowerShell, with MSVC Build Tools in PATH)
.\scripts\check.ps1
```

Both scripts enforce `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` (currently **181 tests** across **23 crates**).

See [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md), [CHANGELOG.md](CHANGELOG.md), and [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).

---

## License

Dual-licensed under **MIT** or **Apache-2.0** at your option. See [LICENSE](LICENSE).
