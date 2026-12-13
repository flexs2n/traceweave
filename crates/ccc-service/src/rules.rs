//! Agent instruction file freshness audit (`ccc rules audit`, FR-110).

use crate::{meta_for, output, resolve_repo, AppContext, OpOutput};
use ccc_domain::{CccError, RepositoryRecord};
use ccc_memory::rules::{audit_rule_files, render_rules_audit_markdown};
use ccc_repository::{GitCli, GitProvider};
use ccc_storage::{EvidenceStore, IndexStore, SqliteStore};
use std::path::PathBuf;

pub async fn rules_audit(
    ctx: &AppContext,
    repo_path: Option<&std::path::Path>,
    base_rev: Option<&str>,
    head_rev: Option<&str>,
    format: &str,
) -> Result<OpOutput, CccError> {
    let store: &SqliteStore = &ctx.store;
    let repo = resolve_repo(store, repo_path).await?;
    rules_audit_record(ctx, &repo, base_rev, head_rev, format).await
}

pub async fn rules_audit_record(
    ctx: &AppContext,
    repo: &RepositoryRecord,
    base_rev: Option<&str>,
    head_rev: Option<&str>,
    format: &str,
) -> Result<OpOutput, CccError> {
    let store: &SqliteStore = &ctx.store;
    let root = PathBuf::from(&repo.root_path);

    let (active_files, active_symbols, snapshot_id, generation_id) =
        match store.get_active_generation(repo.repository_id).await? {
            Some(gen) => {
                let files = store.list_files(gen.snapshot_id).await?;
                let symbols = store.list_symbols(gen.snapshot_id).await?;
                (
                    files,
                    symbols,
                    Some(gen.snapshot_id),
                    Some(gen.generation_id),
                )
            }
            None => (Vec::new(), Vec::new(), None, None),
        };
    let claims = store.list_claims(repo.repository_id).await?;

    let mut changed_paths: Vec<String> = Vec::new();
    if let Some(base) = base_rev {
        if let Ok(changes) = GitCli.diff_name_status(&root, base, head_rev) {
            for c in changes {
                changed_paths.push(c.path);
            }
        }
    } else if let Ok(dirty) = GitCli.status_porcelain(&root) {
        for entry in dirty {
            changed_paths.push(entry.path);
        }
    }

    let report = audit_rule_files(
        &root,
        &active_files,
        &active_symbols,
        &claims,
        &changed_paths,
    );
    let human = if format == "markdown" {
        render_rules_audit_markdown(&report)
    } else {
        let mut s = format!(
            "Scanned {} rule file(s), {} section(s): {} current, {} stale, {} broken, {} unlinked\n",
            report.rule_files_scanned.len(),
            report.sections_total,
            report.current_count,
            report.stale_count,
            report.broken_count,
            report.unlinked_count
        );
        for f in &report.findings {
            if !f.reasons.is_empty() {
                s.push_str(&format!(
                    "  [{:?}] {}:{}-{} ({}) — {}\n",
                    f.status,
                    f.file_path,
                    f.start_line,
                    f.end_line,
                    f.heading,
                    f.reasons.join("; ")
                ));
            }
        }
        s
    };

    output(&report, meta_for(repo, snapshot_id, generation_id), human)
}
