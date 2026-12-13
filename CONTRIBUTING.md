# Contributing to TraceWeave (`ccc`)

Thank you for your interest in contributing to TraceWeave! This repository follows a few strict engineering principles that keep the codebase fast, deterministic, and trustworthy.

## Development Setup

### Prerequisites
- **Rust** 1.82+ (`rustup` automatically picks up `rust-toolchain.toml`)
- **Git** on `PATH`
- **Windows**: Visual Studio Build Tools with C++ (MSVC `link.exe` via `vcvars64.bat`)
- **Linux / macOS**: standard C compiler (`cc`) for SQLite & Tree-sitter C grammars

### Running the Full Quality Gate

Before opening a PR, run the workspace check script — it mirrors CI exactly:

```bash
# Linux / macOS
./scripts/check.sh

# Windows (PowerShell)
.\scripts\check.ps1
```

All three stages must pass with zero warnings:
1. `cargo fmt --all -- --check`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `cargo test --workspace`

## Architectural Rules

1. **One Home Per Operation (`ccc-service`)**: Every core operation belongs in `crates/ccc-service`. `ccc-cli`, `ccc-api`, `ccc-mcp`, and the embedded UI are thin adapters — never duplicate evidence, freshness, or ranking semantics across surfaces.
2. **No `unsafe` Code**: `#![forbid(unsafe_code)]` is enabled at the workspace level.
3. **Conservative Honesty**:
   - Tree-sitter syntax matches stay `candidate` unless exact uniqueness or SCIP (`ccc-scip`) proves `resolved`.
   - Exclusions and truncations are always recorded explicitly — never silently dropped.
   - Conflicts are never auto-resolved; agent findings start as `candidate` and are never auto-promoted.
4. **Empirical Evaluation Discipline (ADR-008)**:
   - Any change to retrieval weights, ranking features, or channel selection **must** include an A/B evaluation run recorded in `docs/eval-log.md` against `eval/suites/fixture.toml`, `eval/suites/dogfood.toml`, or `eval/suites/memory.toml` showing no held-out regressions.
5. **Keep `AGENTS.md` Current**: Run `ccc rules audit` after moving or renaming files referenced in `AGENTS.md`.

## Pull Request Checklist

- [ ] `./scripts/check.sh` or `.\scripts\check.ps1` passes cleanly
- [ ] New behavior has unit or integration tests
- [ ] No local filesystem paths leak into portable exports or Proof Cards
- [ ] `docs/eval-log.md` updated if retrieval/ranking behavior changed
- [ ] Commits are small, focused, and clearly described
