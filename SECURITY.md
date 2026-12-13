# Security Policy

## Threat Model & Local-First Posture

TraceWeave (`ccc`) is designed under an **untrusted-repository threat model**:

1. **Repository Content Is Untrusted Input**:
   - No file inside an indexed repository can define, extend, or override verification execution policies.
   - Verification policies load strictly from `$CCC_HOME/policies/<name>.toml` (outside the repository), and the built-in `analysis` policy spawns zero subprocesses.
2. **Fail-Closed Verification & Sandboxing**:
   - Commands require `allow_execution = true` plus an exact word-boundary argv-prefix match in `allowlist` (and `disallowlist` always wins).
   - No shell interpolation is ever used (`Command::new` literal argv only).
   - When a policy specifies `sandbox = "os"` (Linux `bwrap`, macOS `sandbox-exec`) or `sandbox = "oci"` (`podman`/`docker --network=none --read-only`) and the isolation backend is unavailable, execution fails closed as `unavailable` — never silently running unsandboxed.
3. **Network & API Boundary**:
   - `ccc serve` and `ccc ui` bind loopback (`127.0.0.1:7713`) by default.
   - Binding to any non-loopback address without `CCC_API_TOKEN` / `[api] token` Bearer authentication is refused at startup.
4. **Memory & Prompt-Injection Safety**:
   - Agent-captured findings are always stored as `candidate` and never auto-promoted.
   - Structured telemetry (`ccc.genai` / tracing) never logs repository source code.
   - Portable exports (`ccc export`) and Proof Cards (`ccc card`) strip local filesystem `root_path`s.
5. **Memory Safety**:
   - The entire 23-crate Rust workspace enforces `unsafe_code = "forbid"`.

## Reporting a Vulnerability

If you discover a security vulnerability in TraceWeave, **please do not open a public GitHub issue**.

Instead, report it privately via GitHub Security Advisories (or email `security@traceweave.dev`) with:
- A clear description of the issue and affected crate/command
- Steps to reproduce or a minimal proof of concept
- Any suggested mitigation

We aim to acknowledge security reports within 48 hours and provide a fix timeline promptly.
