#!/usr/bin/env python3
"""
TraceWeave (ccc) — Offline External Benchmark Harness (Step 7 T5, PRD §11.3, SDD §20.4).

Evaluates `ccc context compile --json` against SWE-bench Verified / Multilingual
or ContextBench JSONL task files without making any external LLM API calls.

Each input JSONL row expects:
  {
    "instance_id": "repo__issue-123",
    "repo_path": "/path/to/local/git/checkout",
    "problem_statement": "...",
    "expected_paths": ["src/foo.rs", "src/bar.rs"],
    "budget": 4000
  }

Usage:
  python eval/bench_runner.py --dataset cases.jsonl --ccc-bin ccc --cache-stable
"""

import argparse
import json
import subprocess
import sys
import time
from pathlib import Path


def run_case(ccc_bin: str, case: dict, cache_stable: bool) -> dict:
    repo = case["repo_path"]
    task = case["problem_statement"]
    budget = str(case.get("budget", 4000))
    expected = set(case.get("expected_paths", []))

    cmd = [
        ccc_bin,
        "--json",
        "context",
        "compile",
        "--repo",
        repo,
        "--task",
        task,
        "--budget",
        budget,
    ]
    if cache_stable:
        cmd.append("--cache-stable")

    started = time.perf_counter()
    proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
    elapsed_ms = int((time.perf_counter() - started) * 1000)

    if proc.returncode != 0:
        return {
            "instance_id": case.get("instance_id", "unknown"),
            "ok": False,
            "error": proc.stderr.strip() or proc.stdout.strip(),
            "latency_ms": elapsed_ms,
        }

    env = json.loads(proc.stdout)
    bundle = env.get("data", {})
    items = bundle.get("items", [])
    retrieved_paths = [i.get("path", "") for i in items]
    retrieved_set = set(retrieved_paths)

    hits = len(expected & retrieved_set)
    recall = (hits / len(expected)) if expected else 1.0
    mrr = 0.0
    for rank, path in enumerate(retrieved_paths, start=1):
        if path in expected:
            mrr = 1.0 / rank
            break
    stale = sum(1 for i in items if i.get("evidence_status") in ("stale", "conflicted"))

    return {
        "instance_id": case.get("instance_id", "unknown"),
        "ok": True,
        "bundle_id": bundle.get("bundle_id"),
        "recall": round(recall, 4),
        "mrr": round(mrr, 4),
        "estimated_tokens": bundle.get("estimated_tokens", 0),
        "stale_items": stale,
        "latency_ms": elapsed_ms,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="TraceWeave offline benchmark runner")
    parser.add_argument("--dataset", required=True, type=Path, help="Path to JSONL benchmark file")
    parser.add_argument("--ccc-bin", default="ccc", help="Path to ccc binary")
    parser.add_argument("--cache-stable", action="store_true", help="Enable ADR-009 prefix ordering")
    parser.add_argument("--output", type=Path, help="Optional JSON summary output path")
    args = parser.parse_args()

    cases = [
        json.loads(line)
        for line in args.dataset.read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    results = [run_case(args.ccc_bin, c, args.cache_stable) for c in cases]
    ok_results = [r for r in results if r.get("ok")]

    summary = {
        "cases_total": len(cases),
        "cases_ok": len(ok_results),
        "avg_recall": round(
            sum(r["recall"] for r in ok_results) / max(len(ok_results), 1), 4
        ),
        "avg_mrr": round(
            sum(r["mrr"] for r in ok_results) / max(len(ok_results), 1), 4
        ),
        "avg_tokens": round(
            sum(r["estimated_tokens"] for r in ok_results) / max(len(ok_results), 1), 1
        ),
        "results": results,
    }
    text = json.dumps(summary, indent=2)
    if args.output:
        args.output.write_text(text + "\n", encoding="utf-8")
    else:
        print(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
