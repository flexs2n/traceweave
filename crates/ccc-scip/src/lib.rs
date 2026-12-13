//! `ccc-scip` — SCIP semantic index ingestion (Step 7 T1, TIS §7.3, SDD §8.3).
//!
//! Imports compiler/LSP-accurate SCIP indexes (`scip-rust`, `scip-typescript`,
//! `scip-python`, `scip-go` JSON export) into the active snapshot's dependency
//! graph with `ResolutionMethod::Scip` and `ResolutionStatus::Resolved`,
//! upgrading impact analysis from syntax-level `candidate` to `confirmed`.

use ccc_domain::*;
use ccc_storage::IndexStore;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Bitmask bit 0 in the SCIP spec (`SymbolRole::Definition = 0x1`).
pub const SCIP_ROLE_DEFINITION: u32 = 0x1;

/// Subset of the SCIP Index schema (JSON export from `scip print --json` or
/// language SCIP adapters).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScipIndex {
    #[serde(default)]
    pub metadata: ScipMetadata,
    #[serde(default)]
    pub documents: Vec<ScipDocument>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScipMetadata {
    #[serde(default)]
    pub tool_name: String,
    #[serde(default)]
    pub tool_version: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScipDocument {
    pub relative_path: String,
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub occurrences: Vec<ScipOccurrence>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScipOccurrence {
    /// SCIP range: `[start_line, start_char, end_char]` (3 elems) or
    /// `[start_line, start_char, end_line, end_char]` (4 elems), 0-based.
    #[serde(default)]
    pub range: Vec<u32>,
    /// Globally unique SCIP symbol descriptor (e.g. `rust-analyzer cargo pkg 0.1.0 util/read_config().`).
    pub symbol: String,
    /// Bitmask of SCIP `SymbolRole` flags (`0x1` = Definition).
    #[serde(default)]
    pub symbol_roles: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScipImportReport {
    pub documents_processed: usize,
    pub definitions_matched: usize,
    pub resolved_edges_added: usize,
    pub unmatched_symbols: usize,
}

/// Maps a 0-based SCIP occurrence line to the enclosing `SymbolRecord` in the
/// same file (preferring the tightest span).
fn enclosing_symbol<'a>(
    symbols: &'a [&'a SymbolRecord],
    line_1based: u32,
) -> Option<&'a SymbolRecord> {
    symbols
        .iter()
        .copied()
        .filter(|s| s.start_line <= line_1based && line_1based <= s.end_line)
        .min_by_key(|s| s.end_line.saturating_sub(s.start_line))
}

/// Imports a SCIP index against an already-indexed snapshot, inserting
/// `ResolutionMethod::Scip` + `ResolutionStatus::Resolved` dependency edges
/// between matched enclosing source symbols and matched SCIP target definitions.
pub async fn import_scip_index(
    index_store: &dyn IndexStore,
    repository_id: RepositoryId,
    snapshot_id: SnapshotId,
    scip: &ScipIndex,
) -> Result<ScipImportReport, CccError> {
    let files = index_store.list_files(snapshot_id).await?;
    let symbols = index_store.list_symbols(snapshot_id).await?;

    let file_id_by_path: HashMap<String, FileId> = files
        .iter()
        .map(|f| (f.path.replace('\\', "/"), f.file_id))
        .collect();
    let mut symbols_by_file: HashMap<FileId, Vec<&SymbolRecord>> = HashMap::new();
    for s in &symbols {
        symbols_by_file.entry(s.file_id).or_default().push(s);
    }

    // Pass 1: map SCIP symbol strings -> ccc SymbolId via definition occurrences.
    let mut scip_to_symbol: HashMap<String, SymbolId> = HashMap::new();
    for doc in &scip.documents {
        let norm_path = doc.relative_path.replace('\\', "/");
        let Some(&file_id) = file_id_by_path.get(&norm_path) else {
            continue;
        };
        let Some(file_syms) = symbols_by_file.get(&file_id) else {
            continue;
        };
        for occ in &doc.occurrences {
            if (occ.symbol_roles & SCIP_ROLE_DEFINITION) != 0 && !occ.symbol.is_empty() {
                let line_1 = occ.range.first().copied().unwrap_or(0) + 1;
                if let Some(sym) = enclosing_symbol(file_syms, line_1) {
                    scip_to_symbol.insert(occ.symbol.clone(), sym.symbol_id);
                }
            }
        }
    }

    // Pass 2: emit resolved `References` edges for non-definition occurrences.
    let now = now_rfc3339();
    let mut new_edges = Vec::new();
    let mut seen_pairs: HashSet<(SymbolId, SymbolId)> = HashSet::new();
    let mut unmatched_symbols = 0usize;

    for doc in &scip.documents {
        let norm_path = doc.relative_path.replace('\\', "/");
        let Some(&file_id) = file_id_by_path.get(&norm_path) else {
            continue;
        };
        let Some(file_syms) = symbols_by_file.get(&file_id) else {
            continue;
        };
        for occ in &doc.occurrences {
            if (occ.symbol_roles & SCIP_ROLE_DEFINITION) != 0 || occ.symbol.is_empty() {
                continue;
            }
            let Some(&target_id) = scip_to_symbol.get(&occ.symbol) else {
                unmatched_symbols += 1;
                continue;
            };
            let line_1 = occ.range.first().copied().unwrap_or(0) + 1;
            let Some(source_sym) = enclosing_symbol(file_syms, line_1) else {
                continue;
            };
            if source_sym.symbol_id == target_id
                || !seen_pairs.insert((source_sym.symbol_id, target_id))
            {
                continue;
            }
            new_edges.push(EdgeRecord {
                edge_id: EdgeId::generate(),
                repository_id,
                snapshot_id,
                source_symbol_id: source_sym.symbol_id,
                target_symbol_id: Some(target_id),
                target_name: Some(occ.symbol.clone()),
                edge_type: RelationshipType::References,
                resolution_method: ResolutionMethod::Scip,
                resolution_status: ResolutionStatus::Resolved,
                confidence: ConfidenceCategory::Confirmed,
                provenance_ref: Some(format!("{norm_path}:{line_1}")),
                inferred: false,
                created_at: now.clone(),
            });
        }
    }

    if !new_edges.is_empty() {
        index_store.insert_edges(&new_edges).await?;
    }

    Ok(ScipImportReport {
        documents_processed: scip.documents.len(),
        definitions_matched: scip_to_symbol.len(),
        resolved_edges_added: new_edges.len(),
        unmatched_symbols,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ccc_storage::test_support::InMemoryIndexStore;

    #[tokio::test]
    async fn imports_scip_definitions_and_emits_resolved_edges() {
        let store = InMemoryIndexStore::new();
        let repo_id = RepositoryId::generate();
        let snap_id = SnapshotId::generate();
        let f_lib = FileId::generate();
        let f_util = FileId::generate();
        store
            .insert_files(&[
                FileRecord {
                    file_id: f_lib,
                    snapshot_id: snap_id,
                    repository_id: repo_id,
                    path: "src/lib.rs".into(),
                    content_hash: "h1".into(),
                    size_bytes: 100,
                    language: Some("rust".into()),
                    binary: false,
                    inclusion: FileInclusion::Included,
                    exclusion_reason: None,
                },
                FileRecord {
                    file_id: f_util,
                    snapshot_id: snap_id,
                    repository_id: repo_id,
                    path: "src/util.rs".into(),
                    content_hash: "h2".into(),
                    size_bytes: 100,
                    language: Some("rust".into()),
                    binary: false,
                    inclusion: FileInclusion::Included,
                    exclusion_reason: None,
                },
            ])
            .await
            .unwrap();

        let s_run = SymbolId::generate();
        let s_cfg = SymbolId::generate();
        store
            .insert_symbols(&[
                SymbolRecord {
                    symbol_id: s_run,
                    repository_id: repo_id,
                    snapshot_id: snap_id,
                    file_id: f_lib,
                    symbol_key: "rust|crate::run|1".into(),
                    qualified_name: "crate::run".into(),
                    kind: SymbolKind::Function,
                    language: "rust".into(),
                    start_line: 1,
                    start_column: 0,
                    end_line: 10,
                    end_column: 1,
                    signature_hash: "1".into(),
                    resolver: ResolutionMethod::TreeSitter,
                    resolution_status: ResolutionStatus::Resolved,
                },
                SymbolRecord {
                    symbol_id: s_cfg,
                    repository_id: repo_id,
                    snapshot_id: snap_id,
                    file_id: f_util,
                    symbol_key: "rust|crate::util::read_config|2".into(),
                    qualified_name: "crate::util::read_config".into(),
                    kind: SymbolKind::Function,
                    language: "rust".into(),
                    start_line: 1,
                    start_column: 0,
                    end_line: 5,
                    end_column: 1,
                    signature_hash: "2".into(),
                    resolver: ResolutionMethod::TreeSitter,
                    resolution_status: ResolutionStatus::Resolved,
                },
            ])
            .await
            .unwrap();

        let scip = ScipIndex {
            metadata: ScipMetadata {
                tool_name: "rust-analyzer".into(),
                tool_version: "0.3".into(),
            },
            documents: vec![
                ScipDocument {
                    relative_path: "src/util.rs".into(),
                    language: "rust".into(),
                    occurrences: vec![ScipOccurrence {
                        range: vec![0, 7, 18],
                        symbol: "rust-analyzer cargo pkg 0.1.0 util/read_config().".into(),
                        symbol_roles: SCIP_ROLE_DEFINITION,
                    }],
                },
                ScipDocument {
                    relative_path: "src/lib.rs".into(),
                    language: "rust".into(),
                    occurrences: vec![ScipOccurrence {
                        range: vec![3, 4, 15],
                        symbol: "rust-analyzer cargo pkg 0.1.0 util/read_config().".into(),
                        symbol_roles: 0,
                    }],
                },
            ],
        };

        let report = import_scip_index(&store, repo_id, snap_id, &scip)
            .await
            .unwrap();
        assert_eq!(report.definitions_matched, 1);
        assert_eq!(report.resolved_edges_added, 1);
        let edges = store.list_edges_outgoing(snap_id, s_run).await.unwrap();
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].resolution_method, ResolutionMethod::Scip);
        assert_eq!(edges[0].resolution_status, ResolutionStatus::Resolved);
        assert_eq!(edges[0].target_symbol_id, Some(s_cfg));
    }
}
