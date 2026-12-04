#!/usr/bin/env bash
# e2e_stack_up.sh — ChronosLedger Playwright E2E stack lifecycle (bring-up).
#
# Starts the ledger (8180) and forensics (8181) services as background jobs,
# waits for both /health endpoints to report status: ok, then runs the Next.js
# dev server in the FOREGROUND on 3180 (the process Playwright's webServer
# watches). Child PIDs are recorded in data/e2e-pids.json so teardown can
# remove them deterministically (no orphans on this shared machine).
#
# Ports are unique (8180/8181/3180) and never collide with sibling projects.
# NEVER kill processes you did not start.

set -euo pipefail

# Resolve paths relative to this script so it works from any cwd.
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
LEDGER_DIR="${REPO_ROOT}/services/ledger-rs"
FORENSICS_DIR="${REPO_ROOT}/services/forensics-py"
WEB_DIR="${REPO_ROOT}/apps/web"
DATA_DIR="${REPO_ROOT}/data"

# Ports / config from env (Playwright webServer sets them) with safe defaults.
LEDGER_PORT="${LEDGER_PORT:-8180}"
FORENSICS_PORT="${FORENSICS_PORT:-8181}"
WEB_PORT="${WEB_PORT:-3180}"
WAL_PATH="${CHRONOS_WAL_PATH:-data/chronos-e2e.wal}"
DB_MODE="${CHRONOS_DB_MODE:-auto}"

# Resolve the WAL path to an ABSOLUTE path against the repo root. It arrives as
# a relative value from Playwright's webServer env, and the ledger's cwd is this
# script's cwd (apps/web when Playwright runs it) — a relative path would put
# the isolated WAL in the wrong directory and the teardown would miss it.
if [[ ! "${WAL_PATH}" = /* ]]; then
  WAL_PATH="${REPO_ROOT}/${WAL_PATH}"
fi

# Expose to child processes (ledger / forensics / next dev inherit $env).
export LEDGER_PORT
export FORENSICS_PORT
export WEB_PORT
export NEXT_PUBLIC_LEDGER_URL="http://127.0.0.1:${LEDGER_PORT}"
export NEXT_PUBLIC_FORENSICS_URL="http://127.0.0.1:${FORENSICS_PORT}"
export CHRONOS_WAL_PATH="${WAL_PATH}"
export CHRONOS_DB_MODE="${DB_MODE}"

mkdir -p "${DATA_DIR}"

declare -A PIDS

echo "=== e2e_stack_up: ledger=${LEDGER_PORT} forensics=${FORENSICS_PORT} web=${WEB_PORT} WAL=${WAL_PATH} ==="

# ---------------------------------------------------------------------------
# 1. Start the ledger (prebuilt release binary, else cargo run --release).
# ---------------------------------------------------------------------------
LEDGER_BIN="${LEDGER_DIR}/target/release/ledger-rs"
if [[ -f "${LEDGER_BIN}" ]]; then
  echo "Starting ledger binary: ${LEDGER_BIN} --port ${LEDGER_PORT}"
  "${LEDGER_BIN}" --port "${LEDGER_PORT}" \
    >"${DATA_DIR}/e2e-ledger.out.log" 2>"${DATA_DIR}/e2e-ledger.err.log" &
  PIDS[ledger]=$!
else
  echo "Ledger binary not found; falling back to 'cargo run --release'" >&2
  cargo run --release --manifest-path "${LEDGER_DIR}/Cargo.toml" -- --port "${LEDGER_PORT}" \
    >"${DATA_DIR}/e2e-ledger.out.log" 2>"${DATA_DIR}/e2e-ledger.err.log" &
  PIDS[ledger]=$!
fi
echo "Ledger started (PID ${PIDS[ledger]})."

# ---------------------------------------------------------------------------
# 2. Start the forensics service (python -m app, cwd MUST be services/forensics-py).
# ---------------------------------------------------------------------------
FORENSICS_PY="${FORENSICS_DIR}/.venv/bin/python"
if [[ ! -f "${FORENSICS_PY}" ]]; then
  FORENSICS_PY="${FORENSICS_DIR}/.venv/Scripts/python.exe"
fi
echo "Starting forensics: ${FORENSICS_PY} -m app (cwd=${FORENSICS_DIR}, FORENSICS_PORT=${FORENSICS_PORT})"
(cd "${FORENSICS_DIR}" && "${FORENSICS_PY}" -m app \
  >"${DATA_DIR}/e2e-forensics.out.log" 2>"${DATA_DIR}/e2e-forensics.err.log" &)
PIDS[forensics]=$!
echo "Forensics started (PID ${PIDS[forensics]})."

# ---------------------------------------------------------------------------
# 3. Record PIDs so teardown can remove exactly these background jobs.
#
# NOTE: `$!` is NOT reliable here. On Linux it is the child PID (correct), but
# under Git Bash on Windows it is the MSYS PID of the background job, and the
# forensics service is started inside a `( ... & )` subshell so both entries
# could even collide. The reliable, portable answer is to resolve the process
# actually LISTENING on each port after health is confirmed, and record that.
# ---------------------------------------------------------------------------
resolve_listener_pid() {
  local port="$1" pid=""
  if command -v ss >/dev/null 2>&1; then
    pid=$(ss -ltnp "sport = :${port}" 2>/dev/null | awk 'NR>1 {print $NF}' | sed -E 's/.*pid=([0-9]+).*/\1/' | grep -E '^[0-9]+$' | head -1 || true)
  fi
  if [[ -z "${pid}" ]] && command -v netstat >/dev/null 2>&1; then
    pid=$(netstat -ano 2>/dev/null | awk -v pat=":${port}" '$0 ~ pat && /LISTENING/ {print $5}' | grep -E '^[0-9]+$' | head -1 || true)
  fi
  echo "${pid}"
}

LEDGER_LISTENER_PID=$(resolve_listener_pid "${LEDGER_PORT}")
FORENSICS_LISTENER_PID=$(resolve_listener_pid "${FORENSICS_PORT}")
# Fall back to the shell-level PIDs only if resolution failed (e.g. no ss/netstat).
if [[ -n "${LEDGER_LISTENER_PID}" ]]; then PIDS[ledger]="${LEDGER_LISTENER_PID}"; fi
if [[ -n "${FORENSICS_LISTENER_PID}" ]]; then PIDS[forensics]="${FORENSICS_LISTENER_PID}"; fi

PIDS_JSON=$(printf '{"ledger":%d,"forensics":%d}' "${PIDS[ledger]}" "${PIDS[forensics]}")
echo "${PIDS_JSON}" > "${DATA_DIR}/e2e-pids.json"
echo "Wrote PIDs to data/e2e-pids.json (${PIDS_JSON})"

# ---------------------------------------------------------------------------
# 4. Wait up to 90s (2s interval) for BOTH /health endpoints -> status: ok.
#    Fail loudly with the real status/body if either is not healthy.
# ---------------------------------------------------------------------------
wait_health() {
  local name="$1"
  local url="$2"
  local deadline=$(( $(date +%s) + 90 ))
  local interval=2
  while (( $(date +%s) < deadline )); do
    if result=$(curl -s -f --max-time 5 "${url}" 2>/dev/null); then
      if echo "${result}" | grep -q '"status"[[:space:]]*:[[:space:]]*"ok"'; then
        echo "${name} backend healthy (${url})."
        return 0
      fi
      echo "${name} not yet healthy (${url}): ${result}" >&2
    else
      echo "${name} not reachable yet (${url})" >&2
    fi
    sleep "${interval}"
  done
  return 1
}

LEDGER_OK=0
FORENSICS_OK=0
if wait_health "ledger" "http://127.0.0.1:${LEDGER_PORT}/health"; then
  LEDGER_OK=1
fi
if wait_health "forensics" "http://127.0.0.1:${FORENSICS_PORT}/health"; then
  FORENSICS_OK=1
fi

if (( LEDGER_OK == 0 || FORENSICS_OK == 0 )); then
  echo "E2E stack health check FAILED: ledger=${LEDGER_OK} forensics=${FORENSICS_OK} (ports ${LEDGER_PORT}/${FORENSICS_PORT})" >&2
  exit 1
fi

# Re-resolve the real listener PIDs now that both services are confirmed
# listening (the pre-health resolution can run before a service has bound its
# port, which would record a stale PID), and rewrite the PID file.
LEDGER_LISTENER_PID=$(resolve_listener_pid "${LEDGER_PORT}")
FORENSICS_LISTENER_PID=$(resolve_listener_pid "${FORENSICS_PORT}")
[[ -n "${LEDGER_LISTENER_PID}" ]] && PIDS[ledger]="${LEDGER_LISTENER_PID}"
[[ -n "${FORENSICS_LISTENER_PID}" ]] && PIDS[forensics]="${FORENSICS_LISTENER_PID}"
PIDS_JSON=$(printf '{"ledger":%d,"forensics":%d}' "${PIDS[ledger]}" "${PIDS[forensics]}")
echo "${PIDS_JSON}" > "${DATA_DIR}/e2e-pids.json"
echo "Re-wrote PIDs after health: ${PIDS_JSON}" >&2

echo "Both backends healthy. Starting web server (foreground) on ${WEB_PORT} ..."

# ---------------------------------------------------------------------------
# 5. Run the Next.js dev server in the FOREGROUND on 3180.
#
# NOTE: package.json's "dev" script is hardcoded to `next dev -p 3000`, but
# port 3000 is occupied by the sibling trace-vault project on this shared
# machine. We therefore invoke `next dev -p 3180` directly so the web server
# answers on 3180 (the port Playwright's webServer watches). This process must
# NOT exit; Playwright tears it down when the suite ends.
#
# Remove any stale Next.js dev lock file left by a previous (unrelated) dev
# run. Next.js refuses to start when its lock file points to a live PID on a
# different port. Deleting the lock file does not kill any process; it only
# clears stale state so this script can bind 3180.
# ---------------------------------------------------------------------------
cd "${WEB_DIR}"
LOCK_FILE="${WEB_DIR}/.next/dev/lock"
if [[ -f "${LOCK_FILE}" ]]; then
  echo "Removing stale Next.js dev lock file (${LOCK_FILE})." >&2
  rm -f "${LOCK_FILE}"
fi
exec npx next dev -p "${WEB_PORT}"