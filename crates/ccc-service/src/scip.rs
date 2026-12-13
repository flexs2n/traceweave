//! SCIP semantic index import service operation (Step 7 T1, TIS §7.3).

use crate::{meta_for, output, resolve_repo, AppContext, OpOutput};
use ccc_domain::{CccError, RepositoryRecord};
use ccc_storage::IndexStore;
use std::path::Path;

pub async fn scip_import(
    ctx: &AppContext,
    repo_path: Option<&Path>,
    index_path: &Path,
) -> Result<OpOutput, CccError> {
    let repo = resolve_repo(&ctx.store, repo_path).await?;
    scip_import_record(ctx, &repo, index_path).await
}

pub async fn scip_import_record(
    ctx: &AppContext,
    repo: &RepositoryRecord,
    index_path: &Path,
) -> Result<OpOutput, CccError> {
    let active = ctx
        .store
        .get_active_generation(repo.repository_id)
        .await?
        .ok_or_else(|| {
            CccError::snapshot_not_found("no published index generation; run `ccc index` first")
        })?;
    let bytes = std::fs::read(index_path).map_err(|e| {
        CccError::invalid_request(format!(
            "cannot read SCIP index {}: {e}",
            index_path.display()
        ))
    })?;
    let scip: ccc_scip::ScipIndex = serde_json::from_slice(&bytes).map_err(|e| {
        CccError::invalid_request(format!("invalid SCIP JSON {}: {e}", index_path.display()))
    })?;
    let report =
        ccc_scip::import_scip_index(&*ctx.store, repo.repository_id, active.snapshot_id, &scip)
            .await?;
    let human = format!(
        "SCIP import complete: {} document(s), {} definitions matched, {} resolved edge(s) added ({} unmatched)\n",
        report.documents_processed,
        report.definitions_matched,
        report.resolved_edges_added,
        report.unmatched_symbols
    );
    output(
        &report,
        meta_for(repo, Some(active.snapshot_id), Some(active.generation_id)),
        human,
    )
}
