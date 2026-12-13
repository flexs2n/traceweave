//! `ccc-cards` — deterministic Proof Cards (SVG / HTML) and GitHub PR Impact &
//! Freshness Cards with Mermaid blast-radius graphs (FR-115, SDD §16.9, TIS §13.6).
//!
//! Portable by construction: never includes local filesystem `root_path`s.

use ccc_memory::rules::{RuleSectionStatus, RulesAuditReport};
use ccc_schema::BundleDto;
use serde_json::Value;

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(max.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

/// Renders a dark-mode SVG Proof Card for a compiled context bundle.
pub fn render_bundle_svg(bundle: &BundleDto) -> String {
    let mut sym_tokens = 0u64;
    let mut dep_tokens = 0u64;
    let mut test_tokens = 0u64;
    let mut mem_tokens = 0u64;
    let mut stale_count = 0usize;
    let mut cache_stable = false;

    for item in &bundle.items {
        if item.evidence_status == "stale" || item.evidence_status == "conflicted" {
            stale_count += 1;
        }
        if item.cache_zone.is_some() {
            cache_stable = true;
        }
        match item.channel.as_str() {
            "symbol" | "lexical" => sym_tokens += item.token_cost,
            "test" => test_tokens += item.token_cost,
            "memory" => mem_tokens += item.token_cost,
            _ => dep_tokens += item.token_cost,
        }
    }

    let total_budget = bundle.budget_tokens.max(1);
    let bar_width = 720.0f64;
    let w_sym = (sym_tokens as f64 / total_budget as f64 * bar_width).min(bar_width);
    let w_dep = (dep_tokens as f64 / total_budget as f64 * bar_width).min(bar_width - w_sym);
    let w_test =
        (test_tokens as f64 / total_budget as f64 * bar_width).min(bar_width - w_sym - w_dep);
    let w_mem = (mem_tokens as f64 / total_budget as f64 * bar_width)
        .min(bar_width - w_sym - w_dep - w_test);

    let x_dep = 40.0 + w_sym;
    let x_test = x_dep + w_dep;
    let x_mem = x_test + w_test;

    let title = xml_escape(&truncate_chars(&bundle.task.original_text, 68));
    let bundle_short = xml_escape(&truncate_chars(&bundle.bundle_id, 13));
    let snap_short = xml_escape(&truncate_chars(&bundle.snapshot_id, 13));
    let task_type = xml_escape(&bundle.task.task_type);
    let cache_badge = if cache_stable { " · cache-stable" } else { "" };

    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="320" viewBox="0 0 800 320" role="img" aria-label="TraceWeave Context Proof Card">
  <rect width="800" height="320" rx="16" fill="#09090B" stroke="#27272A" stroke-width="1.5"/>
  <text x="40" y="44" fill="#A1A1AA" font-family="ui-monospace, SFMono-Regular, Menlo, monospace" font-size="12" font-weight="600">TRACEWEAVE (ccc) · CONTEXT PROOF CARD · {bundle_short}{cache_badge}</text>
  <text x="40" y="78" fill="#FAFAFA" font-family="system-ui, -apple-system, sans-serif" font-size="20" font-weight="700">{title}</text>
  <text x="40" y="104" fill="#A1A1AA" font-family="ui-monospace, SFMono-Regular, Menlo, monospace" font-size="12">task: {task_type} · snapshot: {snap_short} · items: {items} · omissions: {omissions} · conflicts: {conflicts}</text>

  <text x="40" y="142" fill="#E4E4E7" font-family="ui-monospace, SFMono-Regular, Menlo, monospace" font-size="13" font-weight="600">Token Budget: {est} / {budget} ({basis})</text>
  <rect x="40" y="156" width="720" height="24" rx="6" fill="#18181B" stroke="#27272A"/>
  <rect x="40" y="156" width="{w_sym:.1}" height="24" rx="4" fill="#3B82F6"/>
  <rect x="{x_dep:.1}" y="156" width="{w_dep:.1}" height="24" fill="#8B5CF6"/>
  <rect x="{x_test:.1}" y="156" width="{w_test:.1}" height="24" fill="#10B981"/>
  <rect x="{x_mem:.1}" y="156" width="{w_mem:.1}" height="24" fill="#F59E0B"/>

  <text x="40" y="206" fill="#93C5FD" font-family="ui-monospace, SFMono-Regular, Menlo, monospace" font-size="12">■ Symbol/Lexical: {sym_tokens}</text>
  <text x="230" y="206" fill="#C4B5FD" font-family="ui-monospace, SFMono-Regular, Menlo, monospace" font-size="12">■ Deps: {dep_tokens}</text>
  <text x="380" y="206" fill="#6EE7B7" font-family="ui-monospace, SFMono-Regular, Menlo, monospace" font-size="12">■ Tests: {test_tokens}</text>
  <text x="530" y="206" fill="#FCD34D" font-family="ui-monospace, SFMono-Regular, Menlo, monospace" font-size="12">■ Memory: {mem_tokens}</text>

  <rect x="40" y="232" width="720" height="52" rx="8" fill="#111114" stroke="#27272A"/>
  <text x="56" y="263" fill="#E4E4E7" font-family="ui-monospace, SFMono-Regular, Menlo, monospace" font-size="13">Freshness: {stale_count} stale/conflicted · Stopping: {stopping} · Policy: {policy}</text>
</svg>
"##,
        items = bundle.items.len(),
        omissions = bundle.omissions.len(),
        conflicts = bundle.conflicts.len(),
        est = bundle.estimated_tokens,
        budget = bundle.budget_tokens,
        basis = xml_escape(&bundle.token_estimate_basis),
        stopping = xml_escape(&bundle.stopping_reason),
        policy = xml_escape(&bundle.retrieval_policy_version),
    )
}

/// Renders a self-contained dark-mode HTML Proof Card for a compiled context bundle.
pub fn render_bundle_html(bundle: &BundleDto) -> String {
    let svg = render_bundle_svg(bundle);
    let mut rows = String::new();
    for item in &bundle.items {
        rows.push_str(&format!(
            "<tr><td>{}</td><td><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td></tr>\n",
            item.position + 1,
            xml_escape(&item.path),
            xml_escape(&item.channel),
            xml_escape(&item.evidence_status),
            item.token_cost
        ));
    }
    format!(
        r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8"/>
<title>TraceWeave Proof Card — {id}</title>
<style>
body {{ background:#09090B; color:#FAFAFA; font-family:system-ui,-apple-system,sans-serif; margin:32px auto; max-width:820px; padding:0 16px; }}
table {{ width:100%; border-collapse:collapse; margin-top:20px; font-size:13px; }}
th, td {{ border-bottom:1px solid #27272A; text-align:left; padding:8px 10px; }}
th {{ color:#A1A1AA; font-family:ui-monospace,monospace; font-size:12px; }}
code {{ font-family:ui-monospace,monospace; color:#93C5FD; }}
</style>
</head>
<body>
{svg}
<table>
<thead><tr><th>#</th><th>Path</th><th>Channel</th><th>Evidence</th><th>Tokens</th></tr></thead>
<tbody>
{rows}
</tbody>
</table>
</body>
</html>
"##,
        id = xml_escape(&bundle.bundle_id),
    )
}

/// Renders a GitHub PR Impact & Freshness Card (Markdown + Mermaid blast-radius graph).
pub fn render_pr_comment_markdown(impact: &Value, rules: Option<&RulesAuditReport>) -> String {
    let changed = impact
        .get("changed_files")
        .and_then(Value::as_array)
        .map(|a| a.len())
        .unwrap_or(0);
    let affected = impact
        .get("affected_artifacts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let confirmed = affected
        .iter()
        .filter(|a| a["confidence"] == "confirmed")
        .count();
    let candidate = affected.len().saturating_sub(confirmed);
    let checks = impact
        .get("advisory_checks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut md = String::new();
    md.push_str("## TraceWeave (`ccc`) — PR Impact & Freshness Card\n\n");
    md.push_str("| Metric | Value |\n| --- | --- |\n");
    md.push_str(&format!("| Changed files | **{changed}** |\n"));
    md.push_str(&format!(
        "| Blast radius | **{}** artifacts ({confirmed} confirmed, {candidate} candidate) |\n",
        affected.len()
    ));
    md.push_str(&format!("| Suggested checks | **{}** |\n", checks.len()));
    if let Some(r) = rules {
        md.push_str(&format!(
            "| Agent rules (`AGENTS.md`/`CLAUDE.md`) | **{}** stale, **{}** broken ({} scanned) |\n",
            r.stale_count,
            r.broken_count,
            r.rule_files_scanned.len()
        ));
    }
    md.push('\n');

    // Mermaid blast-radius graph (capped to top 12 nodes for readability).
    if !affected.is_empty() {
        md.push_str("<details open>\n<summary>Blast-Radius Graph (Mermaid)</summary>\n\n```mermaid\nflowchart LR\n");
        md.push_str("  CHG[\"Changed Files\"]\n");
        for (i, item) in affected.iter().take(12).enumerate() {
            let label = item["symbol_name"]
                .as_str()
                .or_else(|| item["path"].as_str())
                .unwrap_or("artifact")
                .replace('"', "'");
            let conf = item["confidence"].as_str().unwrap_or("candidate");
            md.push_str(&format!("  N{i}[\"{label} ({conf})\"]\n  CHG --> N{i}\n"));
        }
        md.push_str("```\n</details>\n\n");
    }

    if let Some(r) = rules {
        if r.stale_count > 0 || r.broken_count > 0 {
            md.push_str("### Stale or Broken Agent Rules Detected\n\n");
            for f in &r.findings {
                if matches!(
                    f.status,
                    RuleSectionStatus::Stale | RuleSectionStatus::BrokenReference
                ) {
                    let badge = if f.status == RuleSectionStatus::BrokenReference {
                        "BROKEN"
                    } else {
                        "STALE"
                    };
                    md.push_str(&format!(
                        "- **[{badge}]** `{}:{}-{}` (*{}*): {}\n",
                        f.file_path,
                        f.start_line,
                        f.end_line,
                        f.heading,
                        f.reasons.join("; ")
                    ));
                }
            }
            md.push('\n');
        }
    }

    md.push_str("---\n*Compiled with [TraceWeave (`ccc`)](https://github.com/traceweave/traceweave) · provenance-backed context & freshness*\n");
    md
}

#[cfg(test)]
mod tests {
    use super::*;
    use ccc_schema::*;
    use std::collections::BTreeMap;

    fn sample_bundle() -> BundleDto {
        BundleDto {
            schema_version: SCHEMA_VERSION.into(),
            bundle_id: "01a26cd4-1234-7000-8000-000000000001".into(),
            repository_id: "01a26cd4-0000-7000-8000-000000000001".into(),
            snapshot_id: "01a26cd4-9999-7000-8000-000000000001".into(),
            generation_id: "01a26cd4-8888-7000-8000-000000000001".into(),
            task: TaskDto {
                original_text: "Investigate config loading & caching".into(),
                task_type: "exploration".into(),
                constraints: vec![],
                suspected_files: None,
                suspected_symbols: None,
                target_subsystem: None,
            },
            retrieval_policy_version: "policy-v1".into(),
            weights_millis: BTreeMap::new(),
            budget_tokens: 2000,
            estimated_tokens: 420,
            token_estimate_basis: "approximate_chars_div4".into(),
            stopping_reason: "candidates_exhausted".into(),
            items: vec![BundleItem {
                position: 0,
                entity_id: "sym-1".into(),
                item_kind: "symbol".into(),
                title: "crate::util::read_config".into(),
                path: "src/util.rs".into(),
                span: None,
                excerpt: "pub fn read_config() {}".into(),
                selection_reason: "symbol".into(),
                channel: "symbol".into(),
                evidence_status: "candidate".into(),
                token_cost: 420,
                rank: 0,
                cache_zone: Some("stable_prefix".into()),
                provenance: ItemProvenance {
                    repository_id: "repo".into(),
                    snapshot_id: "snap".into(),
                    generation_id: "gen".into(),
                    content_hash: "abc".into(),
                    extraction_method: "tree_sitter".into(),
                    resolution_status: Some("resolved".into()),
                },
            }],
            dependency_paths: vec![],
            omissions: vec![],
            limitations: vec![],
            conflicts: vec![],
            created_at: "2026-12-13T00:00:00Z".into(),
        }
    }

    #[test]
    fn renders_svg_and_html_proof_cards_with_xml_escaping() {
        let b = sample_bundle();
        let svg = render_bundle_svg(&b);
        assert!(svg.starts_with("<svg"));
        assert!(svg.contains("Investigate config loading &amp; caching"));
        assert!(svg.contains("cache-stable"));
        assert!(svg.contains("420 / 2000"));

        let html = render_bundle_html(&b);
        assert!(html.contains("<!doctype html>"));
        assert!(html.contains("src/util.rs"));
    }

    #[test]
    fn renders_pr_comment_with_mermaid_and_stale_rules() {
        let impact = serde_json::json!({
            "changed_files": ["src/lib.rs"],
            "affected_artifacts": [
                {"symbol_name": "crate::run_app", "confidence": "confirmed"}
            ],
            "advisory_checks": ["cargo test"]
        });
        let md = render_pr_comment_markdown(&impact, None);
        assert!(md.contains("```mermaid"));
        assert!(md.contains("crate::run_app (confirmed)"));
        assert!(md.contains("TraceWeave (`ccc`)"));
    }
}
