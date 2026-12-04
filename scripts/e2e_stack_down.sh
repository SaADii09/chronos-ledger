#!/usr/bin/env bash
# e2e_stack_down.sh — ChronosLedger Playwright E2E stack lifecycle (teardown).
#
# Kills the background jobs recorded in data/e2e-pids.json, then removes any
# remaining listener on 8180/8181/3180 that we started (matched by recorded PID
# first, then by command line), and finally deletes data/chronos-e2e.wal and
# data/e2e-pids.json.
#
# Safety rule: never touch processes on ports we did not start.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
DATA_DIR="${REPO_ROOT}/data"
PIDS_FILE="${DATA_DIR}/e2e-pids.json"

PORTS=(8180 8181 3180)

# PIDs we started (from the up-script), keyed by service name.
RECORDED_PIDS=()
if [[ -f "${PIDS_FILE}" ]]; then
  # Extract PIDs from JSON (simple grep since jq may not be installed)
  RECORDED_PIDS=($(grep -oE '"(ledger|forensics)":[[:space:]]*[0-9]+' "${PIDS_FILE}" | sed -E 's/.*: ([0-9]+)/\1/'))
fi

# Known command-line markers for processes we start (so we never kill
# unrelated listeners on the same ports on this shared machine).
OUR_MARKERS=('ledger-rs' 'python' 'uvicorn' 'node')

kill_process_by_id() {
  local pid="$1"
  local reason="$2"
  if kill -0 "${pid}" 2>/dev/null; then
    local pname
    pname=$(ps -p "${pid}" -o comm= 2>/dev/null || echo "unknown")
    echo "Killing ${reason} (PID ${pid}, ${pname})"
    kill -TERM "${pid}" 2>/dev/null
    sleep 0.5
    if kill -0 "${pid}" 2>/dev/null; then
      kill -KILL "${pid}" 2>/dev/null
    fi
    return 0
  else
    # Git Bash on Windows: kill -0 on a Windows PID from an MSYS shell fails
    # even when the process exists, so fall back to the native killer.
    if command -v taskkill >/dev/null 2>&1; then
      if taskkill //F //PID "${pid}" >/dev/null 2>&1; then
        echo "Killing ${reason} (Windows PID ${pid}, via taskkill)"
        return 0
      fi
    fi
    echo "PID ${pid} (${reason}) is not running or already gone"
    return 1
  fi
}

# Resolve the PIDs listening on a port, on BOTH platforms. Linux CI has
# iproute2 `ss`; Git Bash on Windows does not, so fall back to `netstat -ano`.
# (The previous revision only tried `ss`, so on Windows the fallback silently
# found nothing and left the stack running.)
find_listener_pids() {
  local port="$1"
  local pids=""
  if command -v ss >/dev/null 2>&1; then
    pids=$(ss -ltnp "sport = :${port}" 2>/dev/null | awk 'NR>1 {print $NF}' | sed -E 's/.*pid=([0-9]+).*/\1/' | grep -E '^[0-9]+$' | sort -u || true)
  fi
  if [[ -z "${pids}" ]] && command -v netstat >/dev/null 2>&1; then
    pids=$(netstat -ano 2>/dev/null | awk -v pat=":${port}" '$0 ~ pat && /LISTENING/ {print $5}' | grep -E '^[0-9]+$' | sort -u || true)
  fi
  echo "${pids}"
}

# Command line of a PID, on both platforms: `ps -p` for POSIX, `wmic` for
# Windows (Git Bash's `ps` cannot see native Windows processes).
proc_cmdline() {
  local pid="$1"
  if command -v wmic >/dev/null 2>&1; then
    wmic process where "ProcessId=${pid}" get CommandLine 2>/dev/null | sed '1d' | sed '/^[[:space:]]*$/d' | tr -d '\r\n'
  else
    ps -p "${pid}" -o args= 2>/dev/null || true
  fi
}

# 1. Kill the recorded background PIDs.
for pid in "${RECORDED_PIDS[@]}"; do
  kill_process_by_id "${pid}" "recorded PID ${pid}" || true
done

# 2. Kill any remaining listener on our ports that we started.
for port in "${PORTS[@]}"; do
  listener_pids=$(find_listener_pids "${port}")
  if [[ -z "${listener_pids}" ]]; then
    continue
  fi
  for owning_pid in ${listener_pids}; do
    [[ "${owning_pid}" == "0" || -z "${owning_pid}" ]] && continue

    is_recorded=0
    for rp in "${RECORDED_PIDS[@]}"; do
      if [[ "${rp}" == "${owning_pid}" ]]; then
        is_recorded=1
        break
      fi
    done

    if (( is_recorded )); then
      kill_process_by_id "${owning_pid}" "listener on port ${port} (recorded)" || true
      continue
    fi

    # Not recorded (Git Bash records MSYS PIDs, not Windows PIDs): only kill if
    # the command line shows it is one of ours.
    proc_info=$(proc_cmdline "${owning_pid}")
    proc_lower=$(echo "${proc_info}" | tr '[:upper:]' '[:lower:]')
    ours=0
    for marker in "${OUR_MARKERS[@]}"; do
      if [[ "${proc_lower}" == *"${marker}"* ]]; then
        ours=1
        break
      fi
    done
    if (( ours )); then
      echo "Killing orphaned listener on port ${port} (PID ${owning_pid}) [command-line match]" >&2
      kill_process_by_id "${owning_pid}" "orphaned listener on port ${port}" || true
    else
      echo "Listener on port ${port} (PID ${owning_pid}) is not a ChronosLedger process - leaving it untouched." >&2
    fi
  done
done

# 3. Remove the isolated E2E state: the WAL plus the sqlite files derived from it
#    (the sqlite fallback DB path is the WAL path + ".db"/".db-wal"/".db-shm").
#    Leaving the .db behind would let the NEXT run inherit accounts from THIS run,
#    breaking the fresh-state determinism the suite depends on.
FILES_TO_REMOVE=(
  "${DATA_DIR}/chronos-e2e.wal"
  "${DATA_DIR}/chronos-e2e.wal.db"
  "${DATA_DIR}/chronos-e2e.wal.db-wal"
  "${DATA_DIR}/chronos-e2e.wal.db-shm"
  "${DATA_DIR}/e2e-pids.json"
)
for file in "${FILES_TO_REMOVE[@]}"; do
  if [[ -f "${file}" ]]; then
    rm -f "${file}"
    echo "Removed ${file}"
  fi
done

echo "=== e2e_stack_down complete ==="