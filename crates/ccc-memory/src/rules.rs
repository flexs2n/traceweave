//! Agent instruction file freshness auditing (`AGENTS.md`, `CLAUDE.md`,
//! `.cursor/rules/*.mdc`, `SKILL.md`, `.github/copilot-instructions.md`) —
//! FR-110 / SDD §9.3.1 / TIS §12.2.
//!
//! Parses repo-level agent instruction files into heading sections, extracts
//! concrete code path and symbol references, and audits them against the
//! active index snapshot, stale claims, and git diffs/dirty paths.

use ccc_domain::{ClaimRecord, ClaimStatus, FileRecord, SymbolRecord};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};
use std::path::Path;

/// Returns `true` when `path` (repo-relative, `/` separators) is an agent
/// instruction / rules file tracked by `ccc rules audit`.
pub fn is_agent_rule_file(path: &str) -> bool {
    let norm = path.replace('\\', "/");
    let file_name = norm.rsplit('/').next().unwrap_or(&norm);
    if matches!(
        file_name,
        "AGENTS.md" | "CLAUDE.md" | "SKILL.md" | ".cursorrules"
    ) {
        return true;
    }
    if norm == ".github/copilot-instructions.md" {
        return true;
    }
    if norm.starts_with(".cursor/rules/") && (norm.ends_with(".mdc") || norm.ends_with(".md")) {
        return true;
    }
    false
}

/// One heading-delimited section parsed from an agent rule file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleSection {
    pub file_path: String,
    pub heading: String,
    pub start_line: u32,
    pub end_line: u32,
    pub referenced_paths: Vec<String>,
    pub referenced_symbols: Vec<String>,
}

/// Freshness status of a single audited rule section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleSectionStatus {
    /// Concrete code references exist and none are missing, changed, or stale.
    Current,
    /// One or more referenced files changed or linked claims are stale/conflicted.
    Stale,
    /// One or more referenced file paths do not exist in the repository.
    BrokenReference,
    /// Section has no concrete code references (never falsely reported as verified).
    Unlinked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleFinding {
    pub file_path: String,
    pub heading: String,
    pub start_line: u32,
    pub end_line: u32,
    pub status: RuleSectionStatus,
    pub reasons: Vec<String>,
    pub referenced_paths: Vec<String>,
    pub referenced_symbols: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesAuditReport {
    pub rule_files_scanned: Vec<String>,
    pub sections_total: usize,
    pub current_count: usize,
    pub stale_count: usize,
    pub broken_count: usize,
    pub unlinked_count: usize,
    pub findings: Vec<RuleFinding>,
}

/// Parses a Markdown/MDC rule file into heading sections and extracts backticked
/// path and symbol references deterministically.
pub fn parse_rule_sections(file_path: &str, content: &str) -> Vec<RuleSection> {
    let lines: Vec<&str> = content.lines().collect();
    if lines.is_empty() {
        return Vec::new();
    }

    let mut sections: Vec<(String, u32, u32, Vec<&str>)> = Vec::new();
    let mut cur_heading = "(top-level)".to_string();
    let mut cur_start: u32 = 1;
    let mut cur_lines: Vec<&str> = Vec::new();

    for (idx, line) in lines.iter().enumerate() {
        let line_no = (idx + 1) as u32;
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            let heading_text = trimmed.trim_start_matches('#').trim();
            if !heading_text.is_empty() {
                if !cur_lines.is_empty() {
                    sections.push((
                        cur_heading,
                        cur_start,
                        line_no.saturating_sub(1),
                        std::mem::take(&mut cur_lines),
                    ));
                }
                cur_heading = heading_text.to_string();
                cur_start = line_no;
            }
        }
        cur_lines.push(line);
    }
    if !cur_lines.is_empty() {
        sections.push((cur_heading, cur_start, lines.len() as u32, cur_lines));
    }

    sections
        .into_iter()
        .map(|(heading, start_line, end_line, body_lines)| {
            let body = body_lines.join("\n");
            let (referenced_paths, referenced_symbols) = extract_references(&body);
            RuleSection {
                file_path: file_path.to_string(),
                heading,
                start_line,
                end_line,
                referenced_paths,
                referenced_symbols,
            }
        })
        .collect()
}

/// Extracts backticked tokens into plausible repo file paths vs symbol names.
fn extract_references(body: &str) -> (Vec<String>, Vec<String>) {
    let mut paths = BTreeSet::new();
    let mut symbols = BTreeSet::new();

    let mut rest = body;
    while let Some(start) = rest.find('`') {
        let after = &rest[start + 1..];
        // Skip fenced code blocks (```) cleanly.
        if let Some(stripped) = after.strip_prefix("``") {
            if let Some(close) = stripped.find("```") {
                rest = &stripped[close + 3..];
                continue;
            } else {
                break;
            }
        }
        let Some(end) = after.find('`') else {
            break;
        };
        let token = after[..end].trim();
        rest = &after[end + 1..];

        if token.is_empty() || token.contains(' ') || token.len() > 160 {
            continue;
        }
        // Strip optional `:line` suffix (e.g., `src/lib.rs:42`).
        let clean = token.split(':').next().unwrap_or(token);
        if looks_like_repo_path(clean) {
            paths.insert(clean.trim_start_matches("./").to_string());
        } else if looks_like_symbol(token) {
            symbols.insert(token.to_string());
        }
    }

    (paths.into_iter().collect(), symbols.into_iter().collect())
}

fn looks_like_repo_path(token: &str) -> bool {
    if token.starts_with("http://")
        || token.starts_with("https://")
        || token.starts_with('/')
        || token.starts_with('~')
        || token.contains('*')
        || token.contains('<')
    {
        return false;
    }
    let has_known_ext = [
        ".rs", ".ts", ".tsx", ".js", ".jsx", ".py", ".go", ".toml", ".sql", ".md", ".json", ".yml",
        ".yaml",
    ]
    .iter()
    .any(|ext| token.ends_with(ext));
    has_known_ext || (token.contains('/') && !token.starts_with("--") && !token.contains("::"))
}

fn looks_like_symbol(token: &str) -> bool {
    if token.len() < 3 || token.starts_with('-') || token.contains('/') {
        return false;
    }
    let valid_chars = token
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '.'));
    if !valid_chars {
        return false;
    }
    // Require snake_case, CamelCase, or qualified `::` / `.` to avoid noise words.
    token.contains("::")
        || token.contains('_')
        || (token.chars().any(|c| c.is_ascii_uppercase())
            && token.chars().any(|c| c.is_ascii_lowercase()))
}

/// Discovers all agent rule files under `root` (skipping `.git`, `target`, `node_modules`).
pub fn discover_rule_files(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    walk_dir(root, root, &mut found);
    found.sort();
    found
}

fn walk_dir(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if matches!(
            name_str.as_ref(),
            ".git" | "target" | "node_modules" | "dist" | "vendor"
        ) {
            continue;
        }
        if path.is_dir() {
            walk_dir(root, &path, out);
        } else if let Ok(rel) = path.strip_prefix(root) {
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if is_agent_rule_file(&rel_str) {
                out.push(rel_str);
            }
        }
    }
}

/// Audits all discovered agent rule files under `root` against indexed files,
/// symbols, stale/conflicted claims, and changed paths.
pub fn audit_rule_files(
    root: &Path,
    active_files: &[FileRecord],
    active_symbols: &[SymbolRecord],
    claims: &[ClaimRecord],
    changed_paths: &[String],
) -> RulesAuditReport {
    let rule_files_scanned = discover_rule_files(root);
    let indexed_paths: HashSet<&str> = active_files.iter().map(|f| f.path.as_str()).collect();
    let changed_set: HashSet<String> = changed_paths.iter().map(|p| p.replace('\\', "/")).collect();

    let symbol_by_simple: HashSet<&str> = active_symbols
        .iter()
        .filter_map(|s| s.qualified_name.rsplit("::").next())
        .collect();
    let symbol_by_qualified: HashSet<&str> = active_symbols
        .iter()
        .map(|s| s.qualified_name.as_str())
        .collect();

    let stale_claim_texts: Vec<(&str, ClaimStatus)> = claims
        .iter()
        .filter(|c| matches!(c.status, ClaimStatus::Stale | ClaimStatus::Conflicted))
        .map(|c| (c.text.as_str(), c.status))
        .collect();

    let mut findings = Vec::new();
    let mut current_count = 0usize;
    let mut stale_count = 0usize;
    let mut broken_count = 0usize;
    let mut unlinked_count = 0usize;

    for rel in &rule_files_scanned {
        let Ok(content) = std::fs::read_to_string(root.join(rel)) else {
            continue;
        };
        for section in parse_rule_sections(rel, &content) {
            let mut reasons = Vec::new();
            let mut broken = false;
            let mut stale = false;
            let mut linked = false;

            for p in &section.referenced_paths {
                let exists = indexed_paths.contains(p.as_str()) || root.join(p).exists();
                if !exists {
                    broken = true;
                    reasons.push(format!("missing referenced path `{p}`"));
                } else {
                    linked = true;
                    if changed_set.contains(p) {
                        stale = true;
                        reasons.push(format!("referenced path `{p}` changed"));
                    }
                }
            }

            for sym in &section.referenced_symbols {
                let known = symbol_by_qualified.contains(sym.as_str())
                    || symbol_by_simple.contains(sym.as_str());
                if known {
                    linked = true;
                    for (claim_text, st) in &stale_claim_texts {
                        if claim_text.contains(sym.as_str()) {
                            stale = true;
                            let label = if *st == ClaimStatus::Conflicted {
                                "conflicted"
                            } else {
                                "stale"
                            };
                            reasons.push(format!("referenced symbol `{sym}` has {label} claim"));
                            break;
                        }
                    }
                }
            }

            let status = if broken {
                broken_count += 1;
                RuleSectionStatus::BrokenReference
            } else if stale {
                stale_count += 1;
                RuleSectionStatus::Stale
            } else if linked {
                current_count += 1;
                RuleSectionStatus::Current
            } else {
                unlinked_count += 1;
                RuleSectionStatus::Unlinked
            };

            findings.push(RuleFinding {
                file_path: section.file_path,
                heading: section.heading,
                start_line: section.start_line,
                end_line: section.end_line,
                status,
                reasons,
                referenced_paths: section.referenced_paths,
                referenced_symbols: section.referenced_symbols,
            });
        }
    }

    RulesAuditReport {
        rule_files_scanned,
        sections_total: findings.len(),
        current_count,
        stale_count,
        broken_count,
        unlinked_count,
        findings,
    }
}

pub fn render_rules_audit_markdown(report: &RulesAuditReport) -> String {
    let mut out = String::new();
    out.push_str("# Agent Rules Freshness Audit\n\n");
    out.push_str(&format!(
        "- Rule files scanned: {}\n- Sections: {} ({} current, {} stale, {} broken, {} unlinked)\n\n",
        report.rule_files_scanned.len(),
        report.sections_total,
        report.current_count,
        report.stale_count,
        report.broken_count,
        report.unlinked_count
    ));
    for f in &report.findings {
        if matches!(
            f.status,
            RuleSectionStatus::Stale | RuleSectionStatus::BrokenReference
        ) {
            let badge = match f.status {
                RuleSectionStatus::BrokenReference => "BROKEN",
                RuleSectionStatus::Stale => "STALE",
                _ => "INFO",
            };
            out.push_str(&format!(
                "- **[{badge}]** `{}:{}-{}` — *{}*: {}\n",
                f.file_path,
                f.start_line,
                f.end_line,
                f.heading,
                f.reasons.join("; ")
            ));
        }
    }
    if report.stale_count == 0 && report.broken_count == 0 {
        out.push_str("All linked agent instruction sections are current.\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_standard_agent_rule_files() {
        assert!(is_agent_rule_file("AGENTS.md"));
        assert!(is_agent_rule_file("CLAUDE.md"));
        assert!(is_agent_rule_file("packages/web/CLAUDE.md"));
        assert!(is_agent_rule_file(".cursor/rules/rust.mdc"));
        assert!(is_agent_rule_file(".github/copilot-instructions.md"));
        assert!(is_agent_rule_file("skills/audit/SKILL.md"));
        assert!(!is_agent_rule_file("README.md"));
        assert!(!is_agent_rule_file("src/lib.rs"));
    }

    #[test]
    fn audits_broken_stale_and_current_sections() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), "pub fn read_config() {}\n").unwrap();
        std::fs::write(dir.path().join("src/util.rs"), "pub fn helper() {}\n").unwrap();
        std::fs::write(
            dir.path().join("CLAUDE.md"),
            "# Architecture\n\
             Use `src/lib.rs` and `read_config` for config.\n\
             # Old Module\n\
             Update `src/deleted.rs` whenever changing auth.\n\
             # Stable Utility\n\
             Keep `src/util.rs` pure.\n",
        )
        .unwrap();

        let report = audit_rule_files(dir.path(), &[], &[], &[], &["src/lib.rs".to_string()]);
        assert_eq!(report.rule_files_scanned, vec!["CLAUDE.md"]);
        assert_eq!(report.stale_count, 1);
        assert_eq!(report.broken_count, 1);
        assert_eq!(report.current_count, 1);
        let md = render_rules_audit_markdown(&report);
        assert!(md.contains("[STALE]"));
        assert!(md.contains("[BROKEN]"));
    }
}
