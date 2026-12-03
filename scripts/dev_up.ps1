# ChronosLedger Development Environment Setup
# Native fallback mode - no Docker required
# Does not start anything; only prints setup commands

# Parameterized ports from env with defaults
$webPort = $env:WEB_PORT -or 3000
$ledgerPort = $env:LEDGER_PORT -or 8080
$forensicsPort = $env:FORENSICS_PORT -or 8000

Write-Host "=== ChronosLedger Development Environment ===" -ForegroundColor Cyan
Write-Host "Web port:   $webPort" -ForegroundColor White
Write-Host "Ledger port: $ledgerPort" -ForegroundColor White
Write-Host "Forensics port: $forensicsPort" -ForegroundColor White
Write-Host ""

# Native fallback mode info
Write-Host "--- Native Fallback Mode ---" -ForegroundColor Yellow
Write-Host "No Docker required. Services will be started manually." -ForegroundColor White
Write-Host ""

# Rust ledger service setup commands
Write-Host "--- Rust Ledger Service ---" -ForegroundColor Gray
Write-Host "1. Build: cd services/ledger-rs && cargo build"
Write-Host "2. Run:   cd services/ledger-rs && cargo run -- --port $ledgerPort"
Write-Host ""

# Python forensics service setup commands
Write-Host "--- Python Forensics Service ---" -ForegroundColor Gray
Write-Host "1. Install deps: cd services/forensics-py && pip install -r requirements.txt"
Write-Host "2. Run:   cd services/forensics-py && python -m uvicorn app:app --port $forensicsPort"
Write-Host ""

# Web application setup commands
Write-Host "--- Web Application ---" -ForegroundColor Gray
Write-Host "1. Install deps: cd apps/web && npm install"
Write-Host "2. Build:   cd apps/web && npm run build"
Write-Host "3. Run:   cd apps/web && next dev --port $webPort"
Write-Host ""

Write-Host "--- Quick Start ---" -ForegroundColor Cyan
Write-Host "Run: powershell -ExecutionPolicy Bypass -File scripts\\check_env.ps1"
Write-Host "Then start services individually using the commands above."
Write-Host ""

# Verify directory skeleton
Write-Host "--- Directory Skeleton Verification ---" -ForegroundColor Cyan
$skeletonDirs = @(
    "services/ledger-rs/src",
    "services/forensics-py/app",
    "services/forensics-py/tests",
    "apps/web",
    "benchmarks",
    "scripts",
    "infra/aws-optional"
)

foreach ($dir in $skeletonDirs) {
    if (Test-Path -Path $dir -PathType Container) {
        Write-Host "  OK: $dir" -ForegroundColor Green
    } else {
        Write-Host "  MISSING: $dir" -ForegroundColor Red
    }
}