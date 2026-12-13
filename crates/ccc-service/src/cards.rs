//! Shareable Proof Cards (`ccc card`) and GitHub PR Impact & Freshness Cards (FR-115).

use crate::{meta_for, output, resolve_repo, AppContext, OpOutput};
use ccc_domain::{BundleId, CccError};
use ccc_storage::{ArtifactStore, BundleStore, SqliteStore};
use std::str::FromStr as _;

pub async fn card_bundle(
    ctx: &AppContext,
    bundle_id: &str,
    format: &str,
) -> Result<OpOutput, CccError> {
    let store: &SqliteStore = &ctx.store;
    let id = BundleId::from_str(bundle_id)
        .map_err(|_| CccError::invalid_request(format!("invalid bundle id {bundle_id:?}")))?;
    let record = store
        .get_bundle(id)
        .await?
        .ok_or_else(|| CccError::snapshot_not_found(format!("bundle {bundle_id} not found")))?;
    let blob = ctx
        .artifacts
        .get(&record.artifact_hash)
        .await?
        .ok_or_else(|| CccError::snapshot_not_found("bundle artifact missing"))?;
    let bundle: ccc_schema::BundleDto = serde_json::from_slice(&blob)
        .map_err(|e| CccError::internal_error(format!("decode bundle: {e}")))?;
    let (content_type, rendered) = match format {
        "svg" => ("image/svg+xml", ccc_cards::render_bundle_svg(&bundle)),
        "html" => (
            "text/html; charset=utf-8",
            ccc_cards::render_bundle_html(&bundle),
        ),
        other => {
            return Err(CccError::invalid_request(format!(
                "unsupported card format {other:?}; expected svg or html"
            )))
        }
    };
    let data = serde_json::json!({
        "bundle_id": bundle.bundle_id,
        "format": format,
        "content_type": content_type,
        "card": rendered,
    });
    output(&data, ccc_schema::EnvelopeMeta::default(), rendered)
}

pub async fn card_pr(
    ctx: &AppContext,
    repo_path: Option<&std::path::Path>,
    base: &str,
    head: Option<&str>,
) -> Result<OpOutput, CccError> {
    let store: &SqliteStore = &ctx.store;
    let repo = resolve_repo(store, repo_path).await?;
    let impact_out = crate::impact_analyze_record(ctx, &repo, base, head, "json").await?;
    let impact_val: serde_json::Value =
        serde_json::from_str(impact_out.data.get()).unwrap_or_default();
    let rules_out = crate::rules_audit_record(ctx, &repo, Some(base), head, "json").await?;
    let rules_report: Option<ccc_memory::rules::RulesAuditReport> =
        serde_json::from_str(rules_out.data.get()).ok();
    let md = ccc_cards::render_pr_comment_markdown(&impact_val, rules_report.as_ref());
    let data = serde_json::json!({
        "format": "markdown",
        "markdown": md,
    });
    output(&data, meta_for(&repo, None, None), md)
}
