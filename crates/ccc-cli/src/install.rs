//! Zero-config MCP client installer (`ccc mcp install`) and agent/git
//! lifecycle hooks (`ccc hooks install`) — FR-113 / SDD §16.8.

use ccc_domain::CccError;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpClient {
    ClaudeCode,
    Cursor,
    Windsurf,
    Zed,
    Codex,
    Antigravity,
}

impl McpClient {
    pub fn parse_list(spec: &str) -> Result<Vec<Self>, CccError> {
        if spec.eq_ignore_ascii_case("all") {
            return Ok(vec![
                Self::ClaudeCode,
                Self::Cursor,
                Self::Windsurf,
                Self::Zed,
                Self::Codex,
                Self::Antigravity,
            ]);
        }
        let mut out = Vec::new();
        for part in spec.split(',') {
            let c = match part.trim().to_ascii_lowercase().as_str() {
                "claude-code" | "claude" => Self::ClaudeCode,
                "cursor" => Self::Cursor,
                "windsurf" => Self::Windsurf,
                "zed" => Self::Zed,
                "codex" => Self::Codex,
                "antigravity" | "agy" => Self::Antigravity,
                other => {
                    return Err(CccError::invalid_request(format!(
                        "unknown MCP client {other:?}; expected claude-code|cursor|windsurf|zed|codex|antigravity|all"
                    )))
                }
            };
            if !out.contains(&c) {
                out.push(c);
            }
        }
        Ok(out)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Cursor => "cursor",
            Self::Windsurf => "windsurf",
            Self::Zed => "zed",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
        }
    }

    /// Project-local or user-home config file path for this client.
    pub fn config_path(self, repo_root: &Path, home: &Path) -> PathBuf {
        match self {
            Self::ClaudeCode => repo_root.join(".mcp.json"),
            Self::Cursor => repo_root.join(".cursor").join("mcp.json"),
            Self::Windsurf => home
                .join(".codeium")
                .join("windsurf")
                .join("mcp_config.json"),
            Self::Zed => repo_root.join(".zed").join("settings.json"),
            Self::Codex => home.join(".codex").join("mcp.json"),
            Self::Antigravity => home
                .join(".gemini")
                .join("antigravity")
                .join("mcp_config.json"),
        }
    }

    fn root_key(self) -> &'static str {
        match self {
            Self::Zed => "context_servers",
            _ => "mcpServers",
        }
    }
}

/// Builds the JSON server entry for either `stdio` (`ccc mcp`) or `http` (`http://127.0.0.1:7713/mcp`).
pub fn server_entry(transport: &str, repo: Option<&str>, bind: &str) -> Result<Value, CccError> {
    match transport {
        "stdio" => {
            let mut args = vec!["mcp".to_string()];
            if let Some(r) = repo {
                args.push("--repo".into());
                args.push(r.into());
            }
            Ok(json!({
                "command": "ccc",
                "args": args
            }))
        }
        "http" => Ok(json!({
            "type": "streamable-http",
            "url": format!("http://{bind}/mcp")
        })),
        other => Err(CccError::invalid_request(format!(
            "unknown transport {other:?}; expected stdio or http"
        ))),
    }
}

/// Idempotently patches a JSON config file with the `traceweave` MCP server entry.
pub fn patch_mcp_json(
    existing: Option<&str>,
    root_key: &str,
    entry: Value,
) -> Result<String, CccError> {
    let mut doc: Value = match existing {
        Some(text) if !text.trim().is_empty() => serde_json::from_str(text).map_err(|e| {
            CccError::invalid_request(format!("existing config is not valid JSON: {e}"))
        })?,
        _ => json!({}),
    };
    let obj = doc
        .as_object_mut()
        .ok_or_else(|| CccError::invalid_request("config root must be a JSON object"))?;
    let servers = obj.entry(root_key.to_string()).or_insert_with(|| json!({}));
    let map = servers
        .as_object_mut()
        .ok_or_else(|| CccError::invalid_request(format!("{root_key} must be a JSON object")))?;
    map.insert("traceweave".into(), entry);
    serde_json::to_string_pretty(&doc)
        .map_err(|e| CccError::internal_error(format!("serialize config: {e}")))
}

pub fn install_mcp(
    client_spec: &str,
    transport: &str,
    repo: Option<&str>,
    bind: &str,
    dry_run: bool,
) -> Result<Value, CccError> {
    let clients = McpClient::parse_list(client_spec)?;
    let entry = server_entry(transport, repo, bind)?;
    let repo_root = repo
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root.clone());

    let mut results = Vec::new();
    for c in clients {
        let path = c.config_path(&repo_root, &home);
        let existing = std::fs::read_to_string(&path).ok();
        let patched = patch_mcp_json(existing.as_deref(), c.root_key(), entry.clone())?;
        if !dry_run {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    CccError::internal_error(format!("cannot create {}: {e}", parent.display()))
                })?;
            }
            std::fs::write(&path, format!("{patched}\n")).map_err(|e| {
                CccError::internal_error(format!("cannot write {}: {e}", path.display()))
            })?;
        }
        results.push(json!({
            "client": c.name(),
            "path": path.to_string_lossy(),
            "transport": transport,
            "dry_run": dry_run,
            "written": !dry_run,
            "preview": if dry_run { Value::String(patched) } else { Value::Null }
        }));
    }
    Ok(json!({ "installed": results }))
}

/// Installs Claude Code (`SessionStart`) and/or Git (`post-checkout`, `post-commit`)
/// lifecycle hooks (FR-113).
pub fn install_hooks(target: &str, repo_root: &Path, dry_run: bool) -> Result<Value, CccError> {
    let do_claude = matches!(target, "claude-code" | "all");
    let do_git = matches!(target, "git" | "all");
    if !do_claude && !do_git {
        return Err(CccError::invalid_request(format!(
            "unknown hooks target {target:?}; expected claude-code|git|all"
        )));
    }
    let mut actions = Vec::new();

    if do_claude {
        let path = repo_root.join(".claude").join("settings.local.json");
        let existing = std::fs::read_to_string(&path).ok();
        let mut doc: Value = match existing.as_deref() {
            Some(t) if !t.trim().is_empty() => serde_json::from_str(t).map_err(|e| {
                CccError::invalid_request(format!("invalid Claude settings JSON: {e}"))
            })?,
            _ => json!({}),
        };
        let obj = doc.as_object_mut().ok_or_else(|| {
            CccError::invalid_request("Claude settings root must be a JSON object")
        })?;
        let hooks = obj.entry("hooks".to_string()).or_insert_with(|| json!({}));
        let hooks_obj = hooks
            .as_object_mut()
            .ok_or_else(|| CccError::invalid_request("hooks must be a JSON object"))?;
        hooks_obj.insert(
            "SessionStart".into(),
            json!([{
                "matcher": "*",
                "hooks": [{
                    "type": "command",
                    "command": "ccc rules audit --format markdown"
                }]
            }]),
        );
        let rendered = serde_json::to_string_pretty(&doc)
            .map_err(|e| CccError::internal_error(format!("serialize hooks: {e}")))?;
        if !dry_run {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    CccError::internal_error(format!("cannot create {}: {e}", parent.display()))
                })?;
            }
            std::fs::write(&path, format!("{rendered}\n")).map_err(|e| {
                CccError::internal_error(format!("cannot write {}: {e}", path.display()))
            })?;
        }
        actions.push(json!({
            "target": "claude-code",
            "path": path.to_string_lossy(),
            "dry_run": dry_run,
            "written": !dry_run
        }));
    }

    if do_git {
        let hooks_dir = repo_root.join(".git").join("hooks");
        let script = "#!/bin/sh\n# TraceWeave (ccc) incremental freshness hook\ncommand -v ccc >/dev/null 2>&1 && ccc index >/dev/null 2>&1 &\n";
        for hook_name in ["post-checkout", "post-commit"] {
            let path = hooks_dir.join(hook_name);
            if !dry_run && hooks_dir.exists() {
                std::fs::write(&path, script).map_err(|e| {
                    CccError::internal_error(format!("cannot write {}: {e}", path.display()))
                })?;
            }
            actions.push(json!({
                "target": format!("git:{hook_name}"),
                "path": path.to_string_lossy(),
                "dry_run": dry_run,
                "written": !dry_run && hooks_dir.exists()
            }));
        }
    }

    Ok(json!({ "hooks": actions }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patches_mcp_json_idempotently_preserving_existing_servers() {
        let existing = r#"{"mcpServers":{"other":{"command":"npx","args":["other"]}}}"#;
        let entry = server_entry("stdio", Some("/repo"), "127.0.0.1:7713").unwrap();
        let patched = patch_mcp_json(Some(existing), "mcpServers", entry.clone()).unwrap();
        let v: Value = serde_json::from_str(&patched).unwrap();
        assert_eq!(v["mcpServers"]["other"]["command"], "npx");
        assert_eq!(v["mcpServers"]["traceweave"]["command"], "ccc");
        let patched_again = patch_mcp_json(Some(&patched), "mcpServers", entry).unwrap();
        assert_eq!(patched, patched_again);
    }

    #[test]
    fn http_transport_emits_streamable_http_url() {
        let entry = server_entry("http", None, "127.0.0.1:7713").unwrap();
        assert_eq!(entry["type"], "streamable-http");
        assert_eq!(entry["url"], "http://127.0.0.1:7713/mcp");
    }

    #[test]
    fn install_hooks_writes_claude_settings_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let res = install_hooks("claude-code", dir.path(), false).unwrap();
        assert_eq!(res["hooks"][0]["written"], true);
        let text = std::fs::read_to_string(dir.path().join(".claude/settings.local.json")).unwrap();
        assert!(text.contains("ccc rules audit"));
    }
}
