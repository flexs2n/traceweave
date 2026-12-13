# AGENTS.md — TraceWeave (`ccc`) Repository Guide

This file is dogfooded by `ccc rules audit` itself. Every path and symbol referenced below is verified against the active index snapshot.

## Architecture & Operation Layer

- All business operations live once in `crates/ccc-service/src/lib.rs` (`AppContext`, `OpOutput`). Never duplicate evidence, freshness, or ranking semantics in `crates/ccc-cli/src/main.rs`, `crates/ccc-api/src/lib.rs`, or `crates/ccc-mcp/src/lib.rs`.
- Domain IDs, enums, and canonical records live in `crates/ccc-domain/src/lib.rs`.
- Persistence traits and the SQLite WAL + FTS5 adapter live in `crates/ccc-storage/src/sqlite.rs`.

## Context Compiler & Evaluation Discipline (ADR-008)

- Context compilation lives in `crates/ccc-context-compiler/src/lib.rs` (`ContextCompiler`, `CompileRequest`, `select_within_budget`).
- Tokenizers live in `crates/ccc-context-compiler/src/tokenizer.rs` (`TokenizerKind`).
- Never change `policy_weights_millis` without recording a baseline vs. candidate A/B experiment in `docs/eval-log.md` using `crates/ccc-evaluation/src/lib.rs`.

## Multi-Language Extraction & Semantic Resolution

- Tree-sitter extractors live in `crates/ccc-tree-sitter/src/lib.rs` (`Language`, `LanguageExtractor`, `RustExtractor`) with language modules `crates/ccc-tree-sitter/src/ts_js.rs`, `crates/ccc-tree-sitter/src/python.rs`, and `crates/ccc-tree-sitter/src/go.rs`.
- SCIP semantic index ingestion lives in `crates/ccc-scip/src/lib.rs` (`import_scip_index`).

## Verification, Sandboxing & Security

- Execution policies load strictly from `$CCC_HOME/policies/*.toml` via `crates/ccc-verification/src/policy.rs` (`VerificationPolicy`). Repository content must never define or override policies.
- Cross-platform OS/OCI sandboxing lives in `crates/ccc-verification/src/sandbox.rs` (`SandboxMode`, `wrap_command`) and must always fail closed as `unavailable` when a requested sandbox backend is missing.

## Quality Gate

- Run `scripts/check.ps1` (Windows) or `scripts/check.sh` (Linux/macOS) before every commit: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`.
- Workspace enforces `unsafe_code = "forbid"` in `Cargo.toml`.
