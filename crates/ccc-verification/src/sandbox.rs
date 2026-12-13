//! Cross-platform OS & OCI verification sandboxing (Step 6 T3, SDD §15.3 / §21.6).
//!
//! Fail-closed contract: when a policy specifies `sandbox = "os"` or
//! `sandbox = "oci"` and the required host isolation backend is unavailable,
//! `wrap_command` returns `Err(reason)` so the executor records `unavailable`
//! and never silently falls back to unsandboxed execution.

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxMode {
    /// No OS/container sandbox (allowlist + minimal env + cwd + timeout only).
    #[default]
    None,
    /// Host OS sandbox: Linux `bwrap` (bubblewrap), macOS `sandbox-exec`.
    /// Fails closed if unavailable.
    Os,
    /// OCI container sandbox (`docker` or `podman` with `--network=none --read-only`).
    /// Fails closed if unavailable.
    Oci,
}

impl SandboxMode {
    pub fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Os => "os",
            Self::Oci => "oci",
        }
    }
}

/// Checks whether a binary exists on `PATH`.
fn binary_on_path(bin: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(bin);
        if candidate.is_file() {
            return true;
        }
        #[cfg(target_os = "windows")]
        {
            let exe = dir.join(format!("{bin}.exe"));
            if exe.is_file() {
                return true;
            }
        }
    }
    false
}

/// Pure argv builder for OCI sandboxing (unit-testable without requiring Docker).
pub fn build_oci_argv(
    runtime: &str,
    image: &str,
    repo_root: &Path,
    program: &str,
    args: &[String],
) -> (String, Vec<String>) {
    let mount = format!("{}:/work:ro", repo_root.display());
    let mut wrapped = vec![
        "run".to_string(),
        "--rm".to_string(),
        "--network=none".to_string(),
        "--read-only".to_string(),
        "-v".to_string(),
        mount,
        "-w".to_string(),
        "/work".to_string(),
        image.to_string(),
        program.to_string(),
    ];
    wrapped.extend(args.iter().cloned());
    (runtime.to_string(), wrapped)
}

/// Wraps `(program, args)` according to the policy's `SandboxMode`.
/// Returns `(exec_program, exec_args, sandbox_label)` or `Err(reason)` when
/// fail-closed isolation cannot be established.
pub fn wrap_command(
    mode: SandboxMode,
    oci_image: Option<&str>,
    repo_root: &Path,
    program: &str,
    args: &[String],
) -> Result<(String, Vec<String>, String), String> {
    match mode {
        SandboxMode::None => Ok((
            program.to_string(),
            args.to_vec(),
            "none (allowlist + minimal env + cwd + timeout)".to_string(),
        )),
        SandboxMode::Os => wrap_os_sandbox(repo_root, program, args),
        SandboxMode::Oci => {
            let runtime = if binary_on_path("podman") {
                "podman"
            } else if binary_on_path("docker") {
                "docker"
            } else {
                return Err(
                    "sandbox = \"oci\" requested, but neither `podman` nor `docker` was found on PATH (failing closed)"
                        .to_string(),
                );
            };
            let image = oci_image.unwrap_or("rust:stable-slim");
            let (prog, argv) = build_oci_argv(runtime, image, repo_root, program, args);
            Ok((
                prog,
                argv,
                format!("oci ({runtime}, image={image}, --network=none --read-only)"),
            ))
        }
    }
}

#[cfg(target_os = "linux")]
fn wrap_os_sandbox(
    repo_root: &Path,
    program: &str,
    args: &[String],
) -> Result<(String, Vec<String>, String), String> {
    if !binary_on_path("bwrap") {
        return Err(
            "sandbox = \"os\" requested on Linux, but `bwrap` (bubblewrap) was not found on PATH (failing closed)"
                .to_string(),
        );
    }
    let root = repo_root.to_string_lossy().to_string();
    let mut wrapped = vec![
        "--ro-bind".into(),
        "/".into(),
        "/".into(),
        "--bind".into(),
        root.clone(),
        root,
        "--dev".into(),
        "/dev".into(),
        "--proc".into(),
        "/proc".into(),
        "--unshare-net".into(),
        "--die-with-parent".into(),
        "--".into(),
        program.to_string(),
    ];
    wrapped.extend(args.iter().cloned());
    Ok((
        "bwrap".into(),
        wrapped,
        "os (linux bwrap --unshare-net)".into(),
    ))
}

#[cfg(target_os = "macos")]
fn wrap_os_sandbox(
    _repo_root: &Path,
    program: &str,
    args: &[String],
) -> Result<(String, Vec<String>, String), String> {
    if !binary_on_path("sandbox-exec") {
        return Err(
            "sandbox = \"os\" requested on macOS, but `sandbox-exec` was not found (failing closed)"
                .to_string(),
        );
    }
    let mut wrapped = vec![
        "-p".into(),
        "(version 1)(allow default)(deny network*)".into(),
        program.to_string(),
    ];
    wrapped.extend(args.iter().cloned());
    Ok((
        "sandbox-exec".into(),
        wrapped,
        "os (macos sandbox-exec deny network)".into(),
    ))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn wrap_os_sandbox(
    _repo_root: &Path,
    _program: &str,
    _args: &[String],
) -> Result<(String, Vec<String>, String), String> {
    Err(
        "sandbox = \"os\" requested, but OS-level network/filesystem sandboxing is not available on this host; use sandbox = \"oci\" (Docker/Podman) or sandbox = \"none\" (failing closed)"
            .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oci_argv_enforces_network_none_and_read_only() {
        let (prog, argv) = build_oci_argv(
            "docker",
            "rust:1.85-slim",
            Path::new("/repo"),
            "cargo",
            &["test".into()],
        );
        assert_eq!(prog, "docker");
        assert!(argv.contains(&"--network=none".to_string()));
        assert!(argv.contains(&"--read-only".to_string()));
        assert_eq!(argv.last().unwrap(), "test");
    }

    #[test]
    fn sandbox_none_passes_through_verbatim() {
        let (prog, argv, label) = wrap_command(
            SandboxMode::None,
            None,
            Path::new("."),
            "cargo",
            &["test".into()],
        )
        .unwrap();
        assert_eq!(prog, "cargo");
        assert_eq!(argv, vec!["test"]);
        assert!(label.starts_with("none"));
    }
}
