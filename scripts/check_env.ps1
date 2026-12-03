# ChronosLedger Environment Check Script
# Verifies that required tools are available and directory skeleton exists

# Exit on first error for gate commands
$exitCode = 0

function Check-Command {
    param(
        [string]$Name,
        [string]$Command,
        [bool]$IsGate = $false
    )

    Write-Host "Checking '$Name'..." -ForegroundColor Cyan

    $result = & $Command --version 2>$null
    if ($LASTEXITCODE -ne 0) {
        Write-Host "  NOT FOUND" -ForegroundColor Red
        if ($IsGate) {
            Write-Host "  ERROR: '$Name' is required but not found." -ForegroundColor Red
            $global:exitCode = 1
        } else {
            Write-Host "  WARNING: '$Name' not found, continuing..." -ForegroundColor Yellow
        }
    } else {
        Write-Host "  Found: $result" -ForegroundColor Green
    }
}

# Check exit-gate commands
Check-Command -Name "rustc" -Command "rustc" -IsGate $true
Check-Command -Name "cargo" -Command "cargo" -IsGate $true
Check-Command -Name "python" -Command "python" -IsGate $true
Check-Command -Name "node" -Command "node" -IsGate $true
Check-Command -Name "npm" -Command "npm" -IsGate $true
Check-Command -Name "git" -Command "git" -IsGate $true

# Check Docker as optional
Write-Host "`nChecking Docker..." -ForegroundColor Cyan
$dockerCmd = Get-Command docker -ErrorAction SilentlyContinue
if ($dockerCmd) {
    $versionOutput = & $dockerCmd --version 2>$null
    Write-Host "  Found: $versionOutput" -ForegroundColor Green
} else {
    Write-Host "  Docker not found - skipping (optional)" -ForegroundColor Yellow
    Write-Host "  To install Docker: https://docs.docker.com/engine/install/" -ForegroundColor Gray
}

# Check directory skeleton exists
Write-Host "`nChecking directory skeleton..." -ForegroundColor Cyan

$skeletonDirs = @(
    "services/ledger-rs/src",
    "services/forensics-py/app",
    "services/forensics-py/tests",
    "apps/web",
    "benchmarks",
    "scripts",
    "infra/aws-optional"
)

$skeletonOk = $true
foreach ($dir in $skeletonDirs) {
    if (Test-Path -Path $dir -PathType Container) {
        Write-Host "  OK: $dir" -ForegroundColor Green
    } else {
        Write-Host "  MISSING: $dir" -ForegroundColor Red
        $skeletonOk = $false
    }
}

if (-not $skeletonOk) {
    Write-Host "  ERROR: Directory skeleton is incomplete." -ForegroundColor Red
    $global:exitCode = 1
}

# Summary
Write-Host "`n--- Summary ---" -ForegroundColor Cyan
if ($global:exitCode -eq 0) {
    Write-Host "All exit-gate commands found and directory skeleton is complete." -ForegroundColor Green
} else {
    Write-Host "Some required checks failed. See output above." -ForegroundColor Red
}

exit $global:exitCode