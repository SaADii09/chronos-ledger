# e2e_stack_down.ps1 — ChronosLedger Playwright E2E stack lifecycle (teardown).
#
# Kills the background jobs recorded in data/e2e-pids.json, then removes any
# remaining listener on 8180/8181/3180 that we started (matched by recorded PID
# first, then by command line), and finally deletes data/chronos-e2e.wal and
# data/e2e-pids.json.
#
# Safety rule: never touch processes on ports we did not start.

$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Definition
$repoRoot = Resolve-Path (Join-Path $scriptDir '..')
$dataDir = Join-Path $repoRoot 'data'

# Resolve the SAME port set the bring-up script used, so this teardown reads its
# own PID file. The filename is port-scoped on purpose: a single shared
# data/e2e-pids.json let one run's teardown Stop-Process every PID the file
# happened to contain, which is how an overlapping or concurrent E2E run silently
# killed another run's ledger mid-suite. Per-run files make that impossible.
$ledgerPort = $env:LEDGER_PORT
if (-not $ledgerPort) { $ledgerPort = 8180 }
$forensicsPort = $env:FORENSICS_PORT
if (-not $forensicsPort) { $forensicsPort = 8181 }
$webPort = $env:WEB_PORT
if (-not $webPort) { $webPort = 3180 }
$pidsFile = Join-Path $dataDir "e2e-pids-$ledgerPort-$forensicsPort.json"

$ports = @(8180, 8181, 3180)

# PIDs we started (from the up-script), keyed by service name.
$recordedPidList = @()
if (Test-Path $pidsFile -PathType Leaf) {
  $recordedPids = Get-Content $pidsFile -Raw | ConvertFrom-Json
  foreach ($prop in $recordedPids.PSObject.Properties) {
    $recordedPidList += [int]$prop.Value
  }
}

# Known command-line markers for processes we start (so we never kill
# unrelated listeners on the same ports on this shared machine).
$ourMarkers = @('ledger-rs', 'python', 'uvicorn', 'node')

function Kill-ProcessById {
  param([int] $ProcessId, [string] $Reason)
  try {
    $proc = Get-Process -Id $ProcessId -ErrorAction Stop
    Write-Host ("Killing " + $Reason + " (PID " + $ProcessId + ", " + $proc.ProcessName + ")") -ForegroundColor Gray
    Stop-Process -Id $ProcessId -Force -ErrorAction Stop
    return $true
  } catch {
    Write-Host ("PID " + $ProcessId + " (" + $Reason + ") is not running or already gone: " + $_.Exception.Message) -ForegroundColor Yellow
    return $false
  }
}

# 1. Kill the recorded background PIDs.
foreach ($recordedPid in $recordedPidList) {
  Kill-ProcessById -ProcessId $recordedPid -Reason ("recorded PID " + $recordedPid)
}

# 2. Kill any remaining listener on our ports that we started.
foreach ($port in $ports) {
  $connections = Get-NetTCPConnection -LocalPort $port -State Listen -ErrorAction SilentlyContinue
  if (-not $connections) { continue }

  foreach ($conn in $connections) {
    $owningPid = [int]$conn.OwningProcess
    if ($owningPid -eq 0) { continue }

    $isRecorded = $false
    foreach ($rp in $recordedPidList) {
      if ($rp -eq $owningPid) { $isRecorded = $true; break }
    }

    if ($isRecorded) {
      Kill-ProcessById -ProcessId $owningPid -Reason ("listener on port " + $port + " (recorded)")
      continue
    }

    # Not recorded: only kill if the command line shows it is one of ours.
    $ours = $false
    $proc = Get-Process -Id $owningPid -ErrorAction SilentlyContinue
    if ($proc) {
      $procName = $proc.ProcessName
      $cmdLineParts = $proc | Select-Object -ExpandProperty CommandLine -ErrorAction SilentlyContinue
      $cmdLine = ''
      if ($cmdLineParts) { $cmdLine = ($cmdLineParts -join ' ') -replace '\s+', ' ' }
      $lower = (($procName + ' ' + $cmdLine)).ToLower()
      foreach ($marker in $ourMarkers) {
        if ($lower -like "*" + $marker + "*") { $ours = $true; break }
      }
      if ($ours) {
        Write-Host ("Killing orphaned listener on port " + $port + " (PID " + $owningPid + ", " + $procName + ") [command-line match]") -ForegroundColor Yellow
        Stop-Process -Id $owningPid -Force -ErrorAction SilentlyContinue
      } else {
        Write-Host ("Listener on port " + $port + " (PID " + $owningPid + ", " + $procName + ") is not a ChronosLedger process - leaving it untouched.") -ForegroundColor Yellow
      }
    } else {
      Write-Host ("Could not inspect listener on port " + $port + " (PID " + $owningPid + ") - leaving it untouched.") -ForegroundColor Yellow
    }
  }
}

# 3. Remove the isolated E2E state: the WAL plus the sqlite files derived from it
#    (the sqlite fallback DB path is the WAL path + ".db"/".db-wal"/".db-shm").
#    Leaving the .db behind would let the NEXT run inherit accounts from THIS run,
#    breaking the fresh-state determinism the suite depends on.
$filesToRemove = @(
  (Join-Path $dataDir 'chronos-e2e.wal'),
  (Join-Path $dataDir 'chronos-e2e.wal.db'),
  (Join-Path $dataDir 'chronos-e2e.wal.db-wal'),
  (Join-Path $dataDir 'chronos-e2e.wal.db-shm'),
  (Join-Path $dataDir 'e2e-pids.json')
)
foreach ($file in $filesToRemove) {
  if (Test-Path $file -PathType Leaf) {
    Remove-Item -Path $file -Force -ErrorAction SilentlyContinue
    Write-Host ("Removed " + $file) -ForegroundColor Gray
  }
}

Write-Host "=== e2e_stack_down complete ===" -ForegroundColor Cyan
