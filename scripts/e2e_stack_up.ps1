# e2e_stack_up.ps1 — ChronosLedger Playwright E2E stack lifecycle (bring-up).
#
# Starts the ledger (8180) and forensics (8181) services as background jobs,
# waits for both /health endpoints to report status: ok, then builds the
# Next.js app for production and serves it in the FOREGROUND (the process
# Playwright's webServer watches). Child PIDs are recorded in
# data/e2e-pids.json so teardown can remove them deterministically (no
# orphans on this shared machine).
#
# Ports are unique (8180/8181/3180) and never collide with sibling projects.
# NEVER kill processes you did not start.

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

# Resolve paths relative to this script so it works from any cwd.
$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Definition
$repoRoot = Resolve-Path (Join-Path $scriptDir '..')
$ledgerDir = Join-Path $repoRoot 'services/ledger-rs'
$forensicsDir = Join-Path $repoRoot 'services/forensics-py'
$webDir = Join-Path $repoRoot 'apps/web'
$dataDir = Join-Path $repoRoot 'data'

# Ports / config from env (Playwright webServer sets them) with safe defaults.
# NOTE: PowerShell's `-or` is a boolean operator, so use explicit null checks
# instead of `env -or default` (which would coerce to $true/$false).
$ledgerPort = $env:LEDGER_PORT
if (-not $ledgerPort) { $ledgerPort = 8180 }
$forensicsPort = $env:FORENSICS_PORT
if (-not $forensicsPort) { $forensicsPort = 8181 }
$webPort = $env:WEB_PORT
if (-not $webPort) { $webPort = 3180 }
$walPath = $env:CHRONOS_WAL_PATH
if (-not $walPath) { $walPath = 'data/chronos-e2e.wal' }
# Resolve the WAL path to an ABSOLUTE path against the repo root. It arrives as
# a relative value from Playwright's webServer env, and the ledger's cwd is this
# script's cwd (apps/web when Playwright runs it) — a relative path would put
# the isolated WAL in the wrong directory and the teardown would miss it.
if (-not [System.IO.Path]::IsPathRooted($walPath)) {
  $walPath = Join-Path $repoRoot $walPath
}
$dbMode = $env:CHRONOS_DB_MODE
if (-not $dbMode) { $dbMode = 'auto' }

# Expose to child processes (ledger / forensics / Next.js build+start inherit $env).
$env:LEDGER_PORT = $ledgerPort
$env:FORENSICS_PORT = $forensicsPort
$env:WEB_PORT = $webPort
$env:NEXT_PUBLIC_LEDGER_URL = "http://127.0.0.1:$ledgerPort"
$env:NEXT_PUBLIC_FORENSICS_URL = "http://127.0.0.1:$forensicsPort"
$env:CHRONOS_WAL_PATH = $walPath
$env:CHRONOS_DB_MODE = $dbMode

if (!(Test-Path $dataDir -PathType Container)) {
  New-Item -ItemType Directory -Path $dataDir | Out-Null
}

# ---------------------------------------------------------------------------
# 0. Reset the isolated E2E ledger state.
#
# The E2E WAL path is FIXED, not per-run — "isolated" only means it is a separate
# file from the dev WAL, so it survives between runs. Any idempotency key the
# suite submits therefore persists, and on the SECOND and later run the server
# correctly reports `idempotent_replay: true` for a transfer the test expects to
# be fresh. That is right server behaviour against a wrong assumption in the
# harness, so the fix belongs here and NOT in the assertion.
#
# CI never caught this: a fresh checkout has no WAL, so the first run is always
# clean. Only repeat local runs diverge.
# ---------------------------------------------------------------------------
$walDbPath = "$walPath.db"
foreach ($target in @($walPath, $walDbPath)) {
  if (Test-Path $target) {
    Remove-Item -Path $target -Force
    Write-Host "Removed stale E2E ledger state: $target" -ForegroundColor DarkGray
  }
}

$pids = @{}

Write-Host "=== e2e_stack_up: ledger=$ledgerPort forensics=$forensicsPort web=$webPort WAL=$walPath ===" -ForegroundColor Cyan

# ---------------------------------------------------------------------------
# 1. Start the ledger (prebuilt release binary, else cargo run --release).
# ---------------------------------------------------------------------------
$ledgerBin = Join-Path $ledgerDir 'target/release/ledger-rs.exe'
if (Test-Path $ledgerBin -PathType Leaf) {
  Write-Host "Starting ledger binary: $ledgerBin --port $ledgerPort" -ForegroundColor Gray
  $ledgerProc = Start-Process -FilePath $ledgerBin -ArgumentList @('--port', $ledgerPort) -WorkingDirectory $repoRoot -PassThru `
    -RedirectStandardOutput (Join-Path $dataDir 'e2e-ledger.out.log') `
    -RedirectStandardError (Join-Path $dataDir 'e2e-ledger.err.log')
} else {
  Write-Host "Ledger binary not found; falling back to 'cargo run --release'" -ForegroundColor Yellow
  $ledgerProc = Start-Process -FilePath 'cargo' -ArgumentList @('run', '--release', '--manifest-path', (Join-Path $ledgerDir 'Cargo.toml'), '--', '--port', $ledgerPort) -WorkingDirectory $ledgerDir -PassThru `
    -RedirectStandardOutput (Join-Path $dataDir 'e2e-ledger.out.log') `
    -RedirectStandardError (Join-Path $dataDir 'e2e-ledger.err.log')
}
$pids['ledger'] = $ledgerProc.Id
Write-Host "Ledger started (PID $($ledgerProc.Id))." -ForegroundColor Gray

# ---------------------------------------------------------------------------
# 2. Start the forensics service (python -m app, cwd MUST be services/forensics-py).
# ---------------------------------------------------------------------------
$forensicsPy = Join-Path $forensicsDir '.venv/Scripts/python.exe'
if (!(Test-Path $forensicsPy -PathType Leaf)) {
  $forensicsPy = Join-Path $forensicsDir '.venv/Scripts/python'
}
Write-Host "Starting forensics: $forensicsPy -m app (cwd=$forensicsDir, FORENSICS_PORT=$forensicsPort)" -ForegroundColor Gray
$forensicsProc = Start-Process -FilePath $forensicsPy -ArgumentList @('-m', 'app') -WorkingDirectory $forensicsDir -PassThru `
  -RedirectStandardOutput (Join-Path $dataDir 'e2e-forensics.out.log') `
  -RedirectStandardError (Join-Path $dataDir 'e2e-forensics.err.log')
$pids['forensics'] = $forensicsProc.Id
Write-Host "Forensics started (PID $($forensicsProc.Id))." -ForegroundColor Gray

# ---------------------------------------------------------------------------
# 3. Record PIDs so teardown can remove exactly these background jobs.
# ---------------------------------------------------------------------------
$pidsJson = $pids | ConvertTo-Json -Depth 5
Set-Content -Path (Join-Path $dataDir "e2e-pids-$ledgerPort-$forensicsPort.json") -Value $pidsJson -Encoding UTF8
Write-Host "Wrote PIDs to data/e2e-pids-$ledgerPort-$forensicsPort.json" -ForegroundColor Gray

# ---------------------------------------------------------------------------
# 4. Wait up to 90s (2s interval) for BOTH /health endpoints -> status: ok.
#    Fail loudly with the real status/body if either is not healthy.
# ---------------------------------------------------------------------------
function Wait-Health {
  param([string] $Name, [string] $Url)
  $deadline = (Get-Date).AddSeconds(90)
  $interval = 2
  while ((Get-Date) -lt $deadline) {
    try {
      $result = Invoke-RestMethod -Uri $Url -TimeoutSec 5 -ContentType 'application/json'
      if ($result -and $result.status -eq 'ok') {
        Write-Host "$Name backend healthy ($Url)." -ForegroundColor Green
        return $true
      }
      Write-Host "$Name not yet healthy ($Url): $($result | Out-String)" -ForegroundColor Yellow
    } catch {
      Write-Host "$Name not reachable yet ($Url): $($_.Exception.Message)" -ForegroundColor Yellow
    }
    Start-Sleep -Seconds $interval
  }
  return $false
}

$ledgerOk = Wait-Health -Name 'ledger' -Url "http://127.0.0.1:$ledgerPort/health"
$forensicsOk = Wait-Health -Name 'forensics' -Url "http://127.0.0.1:$forensicsPort/health"

if (-not $ledgerOk -or -not $forensicsOk) {
  $msg = "E2E stack health check FAILED: ledger=$ledgerOk forensics=$forensicsOk (ports $ledgerPort/$forensicsPort)"
  Write-Host $msg -ForegroundColor Red
  throw $msg
}

Write-Host "Both backends healthy. Starting web server (foreground) on $webPort ..." -ForegroundColor Cyan

# ---------------------------------------------------------------------------
# 5. Build the Next.js app for production, then serve it in the FOREGROUND.
#
# DEV mode is not viable for this harness: Next.js treats `localhost` as its
# dev origin, so requests to http://127.0.0.1:<webPort> get dev resources
# (e.g. /_next/hmr) blocked as cross-origin and pages never hydrate in the
# browser. We therefore run `next build` and then `next start` in the
# FOREGROUND. The NEXT_PUBLIC_* env vars set above are inlined by `next
# build`. We pass -p $webPort (env WEB_PORT, default 3180) explicitly instead
# of relying on package.json scripts. This process must NOT exit; Playwright
# tears it down when the suite ends.
#
# NOTE: PowerShell does NOT turn a non-zero native-command exit code into a
# terminating error, so $ErrorActionPreference = 'Stop' alone would let a
# failed build fall through and serve a stale build (false green). The
# explicit $LASTEXITCODE check below aborts the script loudly on build
# failure so Playwright reports it.
# ---------------------------------------------------------------------------
Set-Location $webDir
& npx next build
if ($LASTEXITCODE -ne 0) {
  throw "next build failed with exit code $LASTEXITCODE; aborting E2E stack bring-up so Playwright reports the failure."
}
Write-Host "Build succeeded. Starting production web server (foreground) on $webPort ..." -ForegroundColor Cyan
& npx next start -p $webPort
