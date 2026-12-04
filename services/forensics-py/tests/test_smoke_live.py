"""Live smoke test: a real uvicorn process, real HTTP, no TestClient.

Spawns `uvicorn app.main:app` on an ephemeral localhost port, hits `/health`
and `/analyze/sample` over real HTTP (urllib), asserts the documented
contracts, then tears the server down.

Skips cleanly when uvicorn is not installed (e.g. a minimal CI image).
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

import pytest

from app.schemas import AnalysisResponse
from app.scorer import active_detector

# --- contract constants -----------------------------------------------------

RULE_NAMES = ("velocity_burst", "structuring", "round_amount", "ping_pong")

# scikit-learn is absent on this machine (FALLBACKS.md: no prebuilt wheel /
# wheel build fails on Python 3.13+), so the honest detector in use is the
# deterministic numpy/scipy fallback. active_detector() confirms this at run
# time; the literal below is the pinned value the contract asserts on this
# machine.
EXPECTED_DETECTOR = "deterministic_fallback_plus_rules"

SAMPLE_N_TRANSFERS = 200
EXPECTED_FLAGGED = 5  # one alert per planted rule block (structuring fires twice)

STARTUP_TIMEOUT = 30.0
REQUEST_TIMEOUT = 10.0
POLL_INTERVAL = 0.25


# --- helpers ----------------------------------------------------------------


def _find_free_port() -> int:
    import socket

    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def _wait_for_health(proc: subprocess.Popen, port: int, timeout: float) -> str:
    """Poll /health until uvicorn answers or `timeout` elapses.

    Returns any captured server output (for the timeout error message).
    """
    url = f"http://127.0.0.1:{port}/health"
    deadline = time.time() + timeout
    last_error = None
    while time.time() < deadline:
        if proc.poll() is not None:
            out, _ = proc.communicate()
            return out or ""
        try:
            with urllib.request.urlopen(url, timeout=2.0) as resp:
                if resp.status == 200:
                    return ""
        except Exception as exc:  # connection refused while the server starts
            last_error = exc
        time.sleep(POLL_INTERVAL)
    # DEADLINE EXPIRED AND THE CHILD IS STILL RUNNING. `communicate()` waits for
    # the child to exit, so calling it here blocks pytest forever (measured: a
    # GitHub Actions runner where uvicorn's startup exceeded STARTUP_TIMEOUT hung
    # the whole job for 30+ minutes and had to be cancelled). Terminate the
    # child FIRST (bounded), then collect its output for the error message.
    proc.terminate()
    try:
        out, _ = proc.communicate(timeout=5.0)
    except subprocess.TimeoutExpired:
        proc.kill()
        out, _ = proc.communicate(timeout=5.0)
    # `text=True` makes communicate() return str; stay correct under both modes.
    detail = out or ""
    if isinstance(detail, bytes):
        detail = detail.decode("utf-8", "replace")
    detail = detail[-2000:]
    raise RuntimeError(
        f"uvicorn did not answer /health on port {port} within {timeout}s "
        f"(last error: {last_error})\nserver output:\n{detail}"
    )


def _request(method: str, url: str, timeout: float = REQUEST_TIMEOUT) -> dict:
    request = urllib.request.Request(
        url,
        data=b"" if method == "POST" else None,
        method=method,
        headers={"Content-Type": "application/json"},
    )
    with urllib.request.urlopen(request, timeout=timeout) as resp:
        body = resp.read()
    return json.loads(body.decode("utf-8"))


# --- fixture ----------------------------------------------------------------


@pytest.fixture
def live_server():
    """Base URL of a real uvicorn process serving `app.main:app` on a free port."""
    global proc_output  # noqa: PLW0603
    try:
        import uvicorn  # noqa: F401  -- availability gate (skip if missing)
    except ImportError:
        pytest.skip("uvicorn is not installed; live smoke test cannot run")

    service_root = Path(__file__).resolve().parent.parent
    port = _find_free_port()

    proc = subprocess.Popen(
        [sys.executable, "-m", "uvicorn", "app.main:app", "--host", "127.0.0.1", "--port", str(port)],
        cwd=str(service_root),
        env=os.environ.copy(),
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    try:
        _wait_for_health(proc, port, STARTUP_TIMEOUT)
        yield f"http://127.0.0.1:{port}"
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=5.0)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=5.0)


# --- tests -----------------------------------------------------------------


def test_health_contract(live_server):
    """GET /health reports the honest detector and the seed."""
    payload = _request("GET", f"{live_server}/health")
    assert payload == {
        "status": "ok",
        "detector": EXPECTED_DETECTOR,
        "seed": 42,
    }
    # cross-check against the scorer's own honest report
    assert payload["detector"] == active_detector()


def test_sample_endpoint_contract(live_server):
    """POST /analyze/sample returns a valid AnalysisResponse with all rules firing."""
    payload = _request("POST", f"{live_server}/analyze/sample?n_transfers={SAMPLE_N_TRANSFERS}")
    AnalysisResponse.model_validate(payload)

    assert payload["seed"] == 42
    assert payload["detector"] == EXPECTED_DETECTOR
    assert payload["detector"] == active_detector()

    summary = payload["summary"]
    assert summary["total"] == SAMPLE_N_TRANSFERS
    assert summary["flagged"] == EXPECTED_FLAGGED
    assert summary["flagged"] == len(payload["alerts"])

    by_rule = summary["by_rule"]
    assert set(by_rule) == set(RULE_NAMES)
    for name in RULE_NAMES:
        assert by_rule[name] >= 1, f"{name} must fire on the generated stream"
