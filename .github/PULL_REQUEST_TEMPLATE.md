## Summary

<!-- Describe what this PR changes and why. -->

## Checklist

- [ ] `./scripts/check.sh` or `.\scripts\check.ps1` passes (`fmt` + `clippy -D warnings` + `cargo test --workspace`)
- [ ] Unit or integration tests added/updated
- [ ] Business logic stays in `ccc-service` (no duplicated evidence/freshness semantics)
- [ ] `docs/eval-log.md` updated (required if ranking/retrieval weights or selection changed — ADR-008)
- [ ] `AGENTS.md` updated if referenced paths or symbols changed
