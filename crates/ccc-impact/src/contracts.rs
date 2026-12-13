//! Cross-repository contract impact graph (Step 8 T3, SDD §22).
//!
//! Extracts provided and consumed package/schema contracts from registered
//! repositories (`Cargo.toml`, `package.json`, `.proto` packages) and computes
//! downstream impacted repositories when an upstream repository changes.

use ccc_domain::RepositoryRecord;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

/// Ecosystem/contract kind connecting repositories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContractKind {
    CargoCrate,
    NpmPackage,
    ProtoPackage,
}

/// One provided or consumed contract reference in a repository.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ContractRef {
    pub kind: ContractKind,
    pub name: String,
    /// Repo-relative manifest or schema path where this contract was declared.
    pub source_path: String,
}

/// Contracts extracted for a single registered repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoContracts {
    pub repository_id: String,
    pub root_path: String,
    pub provided: Vec<ContractRef>,
    pub consumed: Vec<ContractRef>,
}

/// One downstream repository impacted by upstream contract changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImpactedRepo {
    pub repository_id: String,
    pub root_path: String,
    pub matched_contracts: Vec<ContractRef>,
    pub reason: String,
}

/// Cross-repository contract impact report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrossRepoImpactReport {
    pub upstream_repository_id: String,
    pub upstream_root_path: String,
    pub base: String,
    pub head: String,
    pub changed_contracts: Vec<ContractRef>,
    pub impacted_repos: Vec<ImpactedRepo>,
    pub scanned_repositories: usize,
}

/// Scans a repository (bounded depth <= 3, skipping `target`, `node_modules`, `.git`)
/// to extract provided and consumed Cargo, npm, and Protobuf contracts.
pub fn extract_repo_contracts(repository_id: &str, root: &Path) -> RepoContracts {
    let mut provided = BTreeSet::new();
    let mut consumed = BTreeSet::new();
    scan_dir(root, root, 0, &mut provided, &mut consumed);
    RepoContracts {
        repository_id: repository_id.to_string(),
        root_path: root.to_string_lossy().into_owned(),
        provided: provided.into_iter().collect(),
        consumed: consumed.into_iter().collect(),
    }
}

fn scan_dir(
    root: &Path,
    dir: &Path,
    depth: usize,
    provided: &mut BTreeSet<ContractRef>,
    consumed: &mut BTreeSet<ContractRef>,
) {
    if depth > 3 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if path.is_dir() {
            if matches!(
                name,
                ".git" | "target" | "node_modules" | ".venv" | "dist" | "build"
            ) {
                continue;
            }
            scan_dir(root, &path, depth + 1, provided, consumed);
        } else {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            if name == "Cargo.toml" {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    parse_cargo_toml(&text, &rel, provided, consumed);
                }
            } else if name == "package.json" {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    parse_package_json(&text, &rel, provided, consumed);
                }
            } else if name.ends_with(".proto") {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    parse_proto(&text, &rel, provided, consumed);
                }
            }
        }
    }
}

fn parse_cargo_toml(
    text: &str,
    rel: &str,
    provided: &mut BTreeSet<ContractRef>,
    consumed: &mut BTreeSet<ContractRef>,
) {
    let mut section = String::new();
    for raw_line in text.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = inner.trim().to_string();
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if section == "package" && key == "name" {
                let pkg = val.trim_matches('"').trim_matches('\'');
                if !pkg.is_empty() {
                    provided.insert(ContractRef {
                        kind: ContractKind::CargoCrate,
                        name: pkg.to_string(),
                        source_path: rel.to_string(),
                    });
                }
            } else if matches!(
                section.as_str(),
                "dependencies"
                    | "dev-dependencies"
                    | "build-dependencies"
                    | "workspace.dependencies"
            ) && !key.is_empty()
            {
                consumed.insert(ContractRef {
                    kind: ContractKind::CargoCrate,
                    name: key.to_string(),
                    source_path: rel.to_string(),
                });
            }
        }
    }
}

fn parse_package_json(
    text: &str,
    rel: &str,
    provided: &mut BTreeSet<ContractRef>,
    consumed: &mut BTreeSet<ContractRef>,
) {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(text) else {
        return;
    };
    if let Some(name) = val.get("name").and_then(|v| v.as_str()) {
        if !name.is_empty() {
            provided.insert(ContractRef {
                kind: ContractKind::NpmPackage,
                name: name.to_string(),
                source_path: rel.to_string(),
            });
        }
    }
    for dep_section in ["dependencies", "devDependencies", "peerDependencies"] {
        if let Some(obj) = val.get(dep_section).and_then(|v| v.as_object()) {
            for dep_name in obj.keys() {
                consumed.insert(ContractRef {
                    kind: ContractKind::NpmPackage,
                    name: dep_name.clone(),
                    source_path: rel.to_string(),
                });
            }
        }
    }
}

fn parse_proto(
    text: &str,
    rel: &str,
    provided: &mut BTreeSet<ContractRef>,
    consumed: &mut BTreeSet<ContractRef>,
) {
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if let Some(rest) = line.strip_prefix("package ") {
            let pkg = rest.trim_end_matches(';').trim();
            if !pkg.is_empty() {
                provided.insert(ContractRef {
                    kind: ContractKind::ProtoPackage,
                    name: pkg.to_string(),
                    source_path: rel.to_string(),
                });
            }
        } else if let Some(rest) = line.strip_prefix("import ") {
            let imp = rest
                .trim_start_matches("public ")
                .trim_end_matches(';')
                .trim()
                .trim_matches('"');
            if !imp.is_empty() {
                consumed.insert(ContractRef {
                    kind: ContractKind::ProtoPackage,
                    name: imp.to_string(),
                    source_path: rel.to_string(),
                });
            }
        }
    }
}

/// Computes which registered downstream repositories are impacted by changes in `upstream`.
pub fn analyze_cross_repo_impact(
    upstream: &RepositoryRecord,
    all_repos: &[RepositoryRecord],
    base: &str,
    head: &str,
    changed_paths: &[String],
) -> CrossRepoImpactReport {
    let upstream_contracts = extract_repo_contracts(
        &upstream.repository_id.to_string(),
        Path::new(&upstream.root_path),
    );

    // Filter upstream provided contracts to those whose directory contains a changed file
    // (or all provided contracts if changed_paths is empty).
    let changed_contracts: Vec<ContractRef> = if changed_paths.is_empty() {
        upstream_contracts.provided.clone()
    } else {
        upstream_contracts
            .provided
            .iter()
            .filter(|c| {
                let dir_prefix = c
                    .source_path
                    .rsplit_once('/')
                    .map(|(d, _)| format!("{d}/"))
                    .unwrap_or_default();
                changed_paths.iter().any(|p| {
                    let norm = p.replace('\\', "/");
                    dir_prefix.is_empty() || norm.starts_with(&dir_prefix) || norm == c.source_path
                })
            })
            .cloned()
            .collect()
    };

    let provided_index: HashMap<(ContractKind, String), ContractRef> = changed_contracts
        .iter()
        .map(|c| ((c.kind, c.name.clone()), c.clone()))
        .collect();

    let mut impacted_repos = Vec::new();
    for repo in all_repos {
        if repo.repository_id == upstream.repository_id {
            continue;
        }
        let contracts =
            extract_repo_contracts(&repo.repository_id.to_string(), Path::new(&repo.root_path));
        let mut matched = Vec::new();
        for consumed in &contracts.consumed {
            if provided_index.contains_key(&(consumed.kind, consumed.name.clone())) {
                matched.push(consumed.clone());
            }
        }
        if !matched.is_empty() {
            let names: Vec<String> = matched.iter().map(|m| m.name.clone()).collect();
            impacted_repos.push(ImpactedRepo {
                repository_id: repo.repository_id.to_string(),
                root_path: repo.root_path.clone(),
                matched_contracts: matched,
                reason: format!(
                    "consumes changed upstream contract(s): {}",
                    names.join(", ")
                ),
            });
        }
    }

    CrossRepoImpactReport {
        upstream_repository_id: upstream.repository_id.to_string(),
        upstream_root_path: upstream.root_path.clone(),
        base: base.to_string(),
        head: head.to_string(),
        changed_contracts,
        impacted_repos,
        scanned_repositories: all_repos.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ccc_domain::{now_rfc3339, RepositoryId};

    fn fake_repo(root: &Path) -> RepositoryRecord {
        let now = now_rfc3339();
        RepositoryRecord {
            repository_id: RepositoryId::generate(),
            root_path: root.to_string_lossy().into_owned(),
            canonical_uri: None,
            default_branch: Some("main".into()),
            configuration_hash: "cfg".into(),
            limitations: vec![],
            created_at: now.clone(),
            updated_at: now,
        }
    }

    #[test]
    fn upstream_crate_change_flags_downstream_consumer_repo() {
        let dir = tempfile::tempdir().unwrap();
        let upstream_dir = dir.path().join("core-sdk");
        let consumer_dir = dir.path().join("web-app");
        let unrelated_dir = dir.path().join("docs-site");
        std::fs::create_dir_all(upstream_dir.join("src")).unwrap();
        std::fs::create_dir_all(&consumer_dir).unwrap();
        std::fs::create_dir_all(&unrelated_dir).unwrap();

        std::fs::write(
            upstream_dir.join("Cargo.toml"),
            "[package]\nname = \"core-sdk\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        std::fs::write(
            consumer_dir.join("Cargo.toml"),
            "[package]\nname = \"web-app\"\n[dependencies]\ncore-sdk = \"0.1\"\n",
        )
        .unwrap();
        std::fs::write(
            unrelated_dir.join("package.json"),
            r#"{"name":"docs-site","dependencies":{"react":"19.0.0"}}"#,
        )
        .unwrap();

        let upstream = fake_repo(&upstream_dir);
        let consumer = fake_repo(&consumer_dir);
        let unrelated = fake_repo(&unrelated_dir);

        let report = analyze_cross_repo_impact(
            &upstream,
            &[upstream.clone(), consumer.clone(), unrelated],
            "HEAD~1",
            "HEAD",
            &["src/lib.rs".into()],
        );
        assert_eq!(report.changed_contracts.len(), 1);
        assert_eq!(report.changed_contracts[0].name, "core-sdk");
        assert_eq!(report.impacted_repos.len(), 1);
        assert_eq!(
            report.impacted_repos[0].repository_id,
            consumer.repository_id.to_string()
        );
    }
}
