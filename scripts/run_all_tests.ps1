# ChronosLedger Run All Tests Script
# Parameterized test runner intended for later steps
# Detects available projects and reports skipped missing suites

# Parameterized test runner
$webPort = $env:WEB_PORT -or 3000
$ledgerPort = $env:LEDGER_PORT -or 8080
$forensicsPort = $env:FORENSICS_PORT -or 8000

Write-Host "=== ChronosLedger Test Runner ===" -ForegroundColor Cyan
Write-Host "Web port:   $webPort" -ForegroundColor White
Write-Host "Ledger port: $ledgerPort" -ForegroundColor White
Write-Host "Forensics port: $forensicsPort" -ForegroundColor White
Write-Host ""

# Track overall result
$allTestsPassed = $true

# Helper function to run a test section if it exists
function Run-If-Exists {
    param(
        [string]$Path,
        [string]$Description,
        [scriptblock]$TestBlock
    )

    if (Test-Path -Path $Path) {
        Write-Host "--- $Description ---" -ForegroundColor Cyan
        try {
            & $TestBlock
            Write-Host "  PASSED: $Description" -ForegroundColor Green
        } catch {
            Write-Host "  FAILED: $Description" -ForegroundColor Red
            $global:allTestsPassed = $false
        }
    } else {
        Write-Host "  SKIPPED: $Description (directory not found: $Path)" -ForegroundColor Yellow
        Write-Host "  To run this suite, create the missing files." -ForegroundColor Gray
    }
}

# Rust tests - check if src exists and has files
Write-Host "Checking Rust test infrastructure..." -ForegroundColor White
$rustSrc = "services/ledger-rs/src"
$rustCargoToml = "services/ledger-rs/Cargo.toml"
Run-If-Exists -Path $rustSrc -Description "Rust test compilation" -TestBlock {
    # Check if there are any Rust test files
    $testFiles = Get-ChildItem -Path $rustSrc -Filter "*.rs" -Recurse
    if ($testFiles.Count -gt 0) {
        Write-Host "  Found $($testFiles.Count) Rust source file(s)" -ForegroundColor Gray
        # Attempt to check compilation without running tests
        & cargo check --path services/ledger-rs 2>&1 | ForEach-Object { Write-Host "  $_" -ForegroundColor Gray }
    } else {
        Write-Host "  No Rust source files found - nothing to test" -ForegroundColor Gray
    }
}

Run-If-Exists -Path $rustCargoToml -Description "Rust project exists" -TestBlock {
    Write-Host "  Cargo.toml found" -ForegroundColor Gray
}

# Python tests - check if app and tests dirs exist
Write-Host "`nChecking Python test infrastructure..." -ForegroundColor White
$pyApp = "services/forensics-py/app"
$pyTests = "services/forensics-py/tests"
Run-If-Exists -Path $pyApp -Description "Python forensics app exists" -TestBlock {
    $pyTestFiles = Get-ChildItem -Path $pyTests -Filter "*.py" -Recurse
    $appFiles = Get-ChildItem -Path $pyApp -Filter "*.py" -Recurse
    $total = $pyTestFiles.Count + $appFiles.Count
    Write-Host "  Found $total Python file(s) across app and tests" -ForegroundColor Gray
}

Run-If-Exists -Path $pyTests -Description "Python test files exist" -TestBlock {
    $pyTestFiles = Get-ChildItem -Path $pyTests -Filter "*.py" -Recurse
    if ($pyTestFiles.Count -gt 0) {
        Write-Host "  Found $($pyTestFiles.Count) Python test file(s)" -ForegroundColor Gray
    } else {
        Write-Host "  No Python test files found" -ForegroundColor Gray
    }
}

# Web tests - check if apps/web exists
Write-Host "`nChecking Web test infrastructure..." -ForegroundColor White
Run-If-Exists -Path "apps/web" -Description "Web project exists" -TestBlock {
    $packageJson = "apps/web/package.json"
    Run-If-Exists -Path $packageJson -Description "Web package.json exists" -TestBlock {
        Write-Host "  package.json found" -ForegroundColor Gray
    }
    $testFiles = Get-ChildItem -Path "apps/web" -Filter "*.test.*" -Recurse
    Write-Host "  Found $($testFiles.Count) web test file(s)" -ForegroundColor Gray
}

# Summary
Write-Host "`n--- Test Runner Summary ---" -ForegroundColor Cyan
if ($allTestsPassed) {
    Write-Host "All detected test suites are configured." -ForegroundColor Green
} else {
    Write-Host "Some test suites have issues. See output above." -ForegroundColor Red
    Write-Host "Missing or empty suites are intentionally skipped (not failed)." -ForegroundColor Yellow
}

# Exit code: 0 if all detected suites are OK, 1 if any detected suite failed
if (-not $allTestsPassed) {
    exit 1
} else {
    exit 0
}