#!/usr/bin/env bash
set -euo pipefail

# Reproducible 15-second TraceWeave (ccc) live demo against this repository.
CCC_BIN="${CCC_BIN:-cargo run -q -p ccc-cli --}"
DEMO_DIR="$(mktemp -d)"
trap 'rm -rf "$DEMO_DIR"' EXIT

echo "==> 1. Initialize isolated data dir & index repository"
$CCC_BIN --data-dir "$DEMO_DIR" init
$CCC_BIN --data-dir "$DEMO_DIR" repo add .
$CCC_BIN --data-dir "$DEMO_DIR" index --repo .

echo ""
echo "==> 2. Audit AGENTS.md freshness"
$CCC_BIN --data-dir "$DEMO_DIR" rules audit --repo .

echo ""
echo "==> 3. Compile prompt-cache-stable context bundle (2000 tokens)"
JSON_OUT="$($CCC_BIN --data-dir "$DEMO_DIR" --json context compile \
  --repo . \
  --task "how does snapshot manifest hashing stay deterministic" \
  --budget 2000 \
  --cache-stable)"
BUNDLE_ID="$(printf '%s' "$JSON_OUT" | sed -n 's/.*"bundle_id":"\([^"]*\)".*/\1/p')"
echo "Compiled bundle: $BUNDLE_ID"

echo ""
echo "==> 4. Render dark-mode SVG Proof Card"
$CCC_BIN --data-dir "$DEMO_DIR" card bundle "$BUNDLE_ID" --format svg --output "$DEMO_DIR/proof-card.svg"

echo ""
echo "==> 5. Emit compact Subagent Context Handoff Pack"
$CCC_BIN --data-dir "$DEMO_DIR" context handoff "$BUNDLE_ID"

echo ""
echo "==> 6. Preview GitHub PR Impact & Freshness Card (HEAD~5..HEAD)"
$CCC_BIN --data-dir "$DEMO_DIR" card pr --repo . --base HEAD~5 --head HEAD

echo ""
echo "==> 7. Preview one-command Claude Code MCP install"
$CCC_BIN --data-dir "$DEMO_DIR" mcp install --client claude-code --dry-run
