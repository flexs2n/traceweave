# Reproducible 15-second TraceWeave (ccc) live demo against this repository.
$ErrorActionPreference = "Stop"

$ccc = Join-Path $PSScriptRoot "..\target\debug\ccc.exe"
if (-not (Test-Path $ccc)) {
    cargo build -p ccc-cli
}

$dataDir = Join-Path $env:TEMP ("ccc-demo-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
try {
    Write-Host "==> 1. Initialize isolated data dir & index repository" -ForegroundColor Cyan
    & $ccc --data-dir $dataDir init
    & $ccc --data-dir $dataDir repo add .
    & $ccc --data-dir $dataDir index --repo .

    Write-Host "`n==> 2. Audit AGENTS.md freshness" -ForegroundColor Cyan
    & $ccc --data-dir $dataDir rules audit --repo .

    Write-Host "`n==> 3. Compile prompt-cache-stable context bundle (2000 tokens)" -ForegroundColor Cyan
    $jsonOut = & $ccc --data-dir $dataDir --json context compile `
        --repo . `
        --task "how does snapshot manifest hashing stay deterministic" `
        --budget 2000 `
        --cache-stable
    $bundleId = ($jsonOut | ConvertFrom-Json).data.bundle_id
    Write-Host "Compiled bundle: $bundleId"

    Write-Host "`n==> 4. Render dark-mode SVG Proof Card" -ForegroundColor Cyan
    & $ccc --data-dir $dataDir card bundle $bundleId --format svg --output (Join-Path $dataDir "proof-card.svg")

    Write-Host "`n==> 5. Emit compact Subagent Context Handoff Pack" -ForegroundColor Cyan
    & $ccc --data-dir $dataDir context handoff $bundleId

    Write-Host "`n==> 6. Preview GitHub PR Impact & Freshness Card (HEAD~5..HEAD)" -ForegroundColor Cyan
    & $ccc --data-dir $dataDir card pr --repo . --base HEAD~5 --head HEAD

    Write-Host "`n==> 7. Preview one-command Claude Code MCP install" -ForegroundColor Cyan
    & $ccc --data-dir $dataDir mcp install --client claude-code --dry-run
} finally {
    Remove-Item -Recurse -Force $dataDir -ErrorAction SilentlyContinue
}
