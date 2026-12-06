#!/usr/bin/env bash
# e2e_stack_up.sh — ChronosLedger Playwright E2E stack lifecycle (bring-up).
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

# Expose to child processes (ledger / forensics / Next.js build+start inherit $env).
export LEDGER_PORT
export FORENSICS_PORT
export WEB_PORT
export NEXT_PUBLIC_LEDGER_URL="http://127.0.0.1:${LEDGER_PORT}"
export NEXT_PUBLIC_FORENSICS_URL="http://127.0.0.1:${FORENSICS_PORT}"
export CHRONOS_WAL_PATH="${WAL_PATH}"
export CHRONOS_DB_MODE="${DB_MODE}"

mkdir -p "${DATA_DIR}"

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
for wal_target in "${WAL_PATH}" "${WAL_PATH}.db"; do
  if [[ -e "${wal_target}" ]]; then
    rm -f "${wal_target}"
    echo "Removed stale E2E ledger state: ${wal_target}"
  fi
done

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
# 5. Build the Next.js app for production, then serve it in the FOREGROUND.
#
# DEV mode is not viable for this harness: Next.js treats `localhost` as its
# dev origin, so requests to http://127.0.0.1:${WEB_PORT} get dev resources
# (e.g. /_next/hmr) blocked as cross-origin and pages never hydrate in the
# browser. We therefore run `next build` and then `next start` in the
# FOREGROUND. The NEXT_PUBLIC_* env vars exported above are inlined by `next
# build`. We pass -p "${WEB_PORT}" (env WEB_PORT, default 3180) explicitly
# instead of relying on package.json scripts. This process must NOT exit;
# Playwright tears it down when the suite ends.
#
# NOTE: the `||` below disables `set -e` for the build command itself, so the
# explicit `exit 1` is what guarantees a failed build aborts the script (and
# the Playwright webServer command) loudly instead of starting a server from
# a stale build.
# ---------------------------------------------------------------------------
cd "${WEB_DIR}"
npx next build || {
  echo "next build failed; aborting E2E stack bring-up so Playwright reports the failure." >&2
  exit 1
}
echo "Build succeeded. Starting production web server (foreground) on ${WEB_PORT} ..."
exec npx next start -p "${WEB_PORT}"