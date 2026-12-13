//! Change-impact analysis (FR-046–048, SDD §12).

use crate::{meta_for, output, output_envelope_as_human, resolve_repo, AppContext, OpOutput};
use ccc_domain::CccError;
use ccc_impact::{analyze_cross_repo_impact, render_impact_markdown, ImpactAnalyzer};
use ccc_repository::{GitCli, GitProvider};
use ccc_storage::RepositoryStore;
use std::path::PathBuf;

pub async fn impact_analyze(
    ctx: &AppContext,
    repo_path: Option<&std::path::Path>,
    base: &str,
    head: Option<&str>,
    format: &str,
) -> Result<OpOutput, CccError> {
    let store = &ctx.store;
    let repo = resolve_repo(store, repo_path).await?;
    impact_analyze_record(ctx, &repo, base, head, format).await
}

/// The impact operation against an already-resolved repository record.
pub async fn impact_analyze_record(
    ctx: &AppContext,
    repo: &ccc_domain::RepositoryRecord,
    base: &str,
    head: Option<&str>,
    format: &str,
) -> Result<OpOutput, CccError> {
    let store = &ctx.store;
    let root = PathBuf::from(&repo.root_path);
    let key = ccc_jobs::idempotency_key(&[
        "impact_analyze",
        &repo.repository_id.to_string(),
        base,
        head.unwrap_or("working_tree"),
    ]);
    let job =
        ccc_jobs::begin_job(&**store, repo.repository_id, "impact_analyze", &key, None).await?;

    let analyzer = ImpactAnalyzer::new(&**store, &**store, &**store, &GitCli, 3);
    match analyzer
        .analyze(repo.repository_id, &root, base, head)
        .await
    {
        Ok(report) => {
            let _job = if job.state.is_terminal() {
                // Idempotent replay: the logical job already completed.
                job
            } else {
                ccc_jobs::finish_success(&**store, job, Some(&report.impact_id)).await?
            };
            let out = if format == "markdown" {
                let human = render_impact_markdown(&report);
                output(&report, meta_for(repo, None, None), human)?
            } else {
                output_envelope_as_human(&report, meta_for(repo, None, None))?
            };
            Ok(out)
        }
        Err(e) => {
            ccc_jobs::finish_failure(&**store, job, &e).await?;
            Err(e)
        }
    }
}

/// Cross-repository contract impact analysis (Step 8 T3, SDD §22).
pub async fn impact_cross_repo(
    ctx: &AppContext,
    repo_path: Option<&std::path::Path>,
    base: &str,
    head: Option<&str>,
) -> Result<OpOutput, CccError> {
    let repo = resolve_repo(&ctx.store, repo_path).await?;
    impact_cross_repo_record(ctx, &repo, base, head).await
}

/// Cross-repository contract impact analysis against an already-resolved repository.
pub async fn impact_cross_repo_record(
    ctx: &AppContext,
    repo: &ccc_domain::RepositoryRecord,
    base: &str,
    head: Option<&str>,
) -> Result<OpOutput, CccError> {
    let root = PathBuf::from(&repo.root_path);
    let diff = GitCli
        .diff_name_status(&root, base, head)
        .unwrap_or_default();
    let changed_paths: Vec<String> = diff.into_iter().map(|d| d.path).collect();
    let all_repos = ctx.store.list_repositories().await?;
    let report = analyze_cross_repo_impact(
        repo,
        &all_repos,
        base,
        head.unwrap_or("working_tree"),
        &changed_paths,
    );
    let mut human = format!(
        "Cross-repo contract impact for {} ({}..{})\n",
        report.upstream_root_path, report.base, report.head
    );
    human.push_str(&format!(
        "Scanned {} registered repositories; {} changed contract(s), {} impacted downstream repo(s).\n",
        report.scanned_repositories,
        report.changed_contracts.len(),
        report.impacted_repos.len()
    ));
    for r in &report.impacted_repos {
        human.push_str(&format!(
            "  - {} ({}) — {}\n",
            r.repository_id, r.root_path, r.reason
        ));
    }
    output(&report, meta_for(repo, None, None), human)
}
