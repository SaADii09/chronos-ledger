"""FastAPI application for the ChronosLedger anomaly forensics service.

Step 5, Task 4 adds the analysis endpoints:

- `POST /analyze/batch` — a pydantic-validated list of `TransferIn` runs
  through all four rule detectors (`app.detector`) plus the seeded scorer
  (`app.scorer`), and the per-rule alerts are merged **per transfer_id** into
  `AnalysisResponse`.
- `POST /analyze/sample` — a deterministic synthetic stream (seed 42, a
  `random.Random(42)` generator, no clock/network): a clean baseline plus
  PLANTED anomalies of all four types. The query param `n_transfers`
  (default 200, `0 <= n <= 5000`) is bounds-checked by FastAPI, so an
  out-of-range value is rejected with 422.

Merging contract (binding, from the plan + orchestrator requirements)
--------------------------------------------------------------------
- One alert per `transfer_id`, however many rules flagged it.
- `reasons` — the union of the rule reason strings, deduplicated and sorted,
  so every rule name survives the merge and the list is deterministic.
- `risk_score` — the maximum rule risk score for that transfer (deliberately
  NOT blended with the ML score: the detector's documented range is
  [0.30, 0.99] and Task 5 asserts exact rule-driven scores).
- `severity` — the highest severity among the rules that flagged the transfer.
- `summary` — `total` (input transfers), `flagged` (merged alerts),
  `by_severity` (alerts per severity, all three keys always present) and
  `by_rule` (alerts whose merged reasons contain each rule name, all four
  keys always present — an alert carrying two rules counts in both).
- `alerts` — ordered by severity rank (high > medium > low), then
  `risk_score` descending, then `transfer_id` ascending.

Where the ML score goes
-----------------------
`app.scorer.score()` runs over every analysis request: it is the anomaly
signal behind the honest `detector` name and it is range-validated on every
call. It deliberately creates no alerts. `AnalysisResponse` has no field for
a per-transfer ML score, the plan pins alert creation to the four published
rule thresholds, and Task 5 asserts an exact false-positive bound on the
rule-driven stream, so inventing an ML alert threshold would silently
degrade that guarantee.

Determinism: the only randomness in this module is the seeded
`random.Random(42)` inside `_clean_baseline`. There are no clock reads, no
network access, and every collection is iterated in sorted order, so two
calls with the same input answer byte-identically.
"""

from __future__ import annotations

import math
import os
import random
from datetime import datetime, timedelta, timezone
from typing import Annotated

from fastapi import FastAPI, Query
from fastapi.middleware.cors import CORSMiddleware
from pydantic import BaseModel

from app.detector import (
    ping_pong_loops,
    round_amount_spikes,
    structuring,
    velocity_bursts,
)
from app.schemas import Alert, AnalysisResponse, TransferIn
from app.scorer import active_detector, score

SEED = 42

# --- /analyze/sample bounds (Task 4) ---------------------------------------
SAMPLE_DEFAULT_TRANSFERS = 200
SAMPLE_MAX_TRANSFERS = 5_000

# --- summary keys (always present, even when zero) -------------------------
SEVERITY_KEYS = ("low", "medium", "high")
RULE_NAMES = ("velocity_burst", "structuring", "round_amount", "ping_pong")

SEVERITY_RANK = {"low": 1, "medium": 2, "high": 3}

# ---------------------------------------------------------------------------
# synthetic stream constants (seed 42, integer arithmetic only)
# ---------------------------------------------------------------------------

# Fixed anchor: no clock reads anywhere in this module.
_BASE_TS = datetime(2026, 12, 4, 9, 0, 0, tzinfo=timezone.utc)

# Structuring band with plan defaults: the plan's dollar-cents literals read
# as 10_000_00 == 1_000_000 minor ($10,000.00), so the band is
# [950_000, 1_000_000) — NOT [500_000, 1_000_000).
STRUCTURING_BAND_MINOR = 950_000
STRUCTURING_THRESHOLD_MINOR = 1_000_000

# Round-amount multiple: 100_000 minor == $1,000.00.
ROUND_MULTIPLE_MINOR = 1_000_00

# Clean-baseline amounts stay strictly below the structuring band and are
# nudged off exact multiples of the round amount, so a clean baseline can
# never consume Task 5's false-positive budget.
_CLEAN_AMOUNT_MINOR = 5_000
_CLEAN_AMOUNT_MAX = 900_000

# Baseline cadence: with this many cycling debit accounts and this spacing,
# one account's debits are ~8 hours apart, so no 60-second velocity window
# and no same-UTC-day cluster can ever form across the baseline.
_BASELINE_ACCOUNT_POOL = 40
_BASELINE_STEP_SECONDS = 900

# Baseline debits and credits live in disjoint namespaces, so no baseline
# pair can ever appear in both directions (no accidental ping-pong).
_BASELINE_DEBIT_PREFIX = "acc-base-"
_BASELINE_CREDIT_PREFIX = "acc-sink-"

# In-band (structuring-sized) amounts: none is a multiple of the round
# amount, so the structuring ladder never doubles as a round cluster.
IN_BAND_AMOUNTS = (
    950_001,
    951_117,
    999_998,
    987_654,
    960_003,
    977_777,
    991_231,
    965_432,
)

# Planted cluster sizes: each one clears its rule's floor deterministically.
_PLANTED_VELOCITY_COUNT = 12  # > 10 debits inside 60 s -> low
_PLANTED_STRUCTURING_HIGH_COUNT = 8  # >= 8 in-band debits in one day -> high
_PLANTED_STRUCTURING_MEDIUM_COUNT = 6  # 5-7 in-band debits in one day -> medium
_PLANTED_ROUND_COUNT = 7  # > 5 exact-round debits in one day -> low
_PLANTED_PING_PONG_CYCLES = 3  # 3 completed cycles -> low


def _clean_amount(rng: random.Random) -> int:
    """A deterministic clean amount: below the band, not a round multiple."""
    amount = rng.randint(_CLEAN_AMOUNT_MINOR, _CLEAN_AMOUNT_MAX)
    if amount % ROUND_MULTIPLE_MINOR == 0:
        amount += 1  # never let a clean transfer trip the round-amount rule
    return amount


def _in_band_amount(index: int) -> int:
    """Deterministic in-band (structuring-sized) amount for `index`.

    Every element of `IN_BAND_AMOUNTS` is asserted to sit strictly inside the
    plan's band `[950_000, 1_000_000)` and never to be a multiple of the
    round-amount multiple, so the structuring ladder never doubles as a round
    cluster. The assertion keeps the planted anomaly really detectable.
    """
    amount = IN_BAND_AMOUNTS[index % len(IN_BAND_AMOUNTS)]
    assert STRUCTURING_BAND_MINOR <= amount < STRUCTURING_THRESHOLD_MINOR, amount
    assert amount % ROUND_MULTIPLE_MINOR != 0, amount
    return amount


def _at(hours: int, minutes: int = 0, seconds: int = 0) -> datetime:
    """A fixed timestamp relative to `_BASE_TS` (never the wall clock)."""
    return _BASE_TS + timedelta(hours=hours, minutes=minutes, seconds=seconds)


def _clean_baseline(count: int, rng: random.Random) -> list[TransferIn]:
    """A deterministic, rule-quiet ledger baseline of `count` transfers.

    Every property below is structural, not statistical, so the baseline is
    guaranteed false-positive-free: amounts below the structuring band and off
    the round multiple, one slow debit stream per cycling account, and a
    disjoint credit namespace that cannot form a reciprocal pair.
    """
    transfers: list[TransferIn] = []
    for index in range(count):
        amount = _clean_amount(rng)
        debit = f"{_BASELINE_DEBIT_PREFIX}{index % _BASELINE_ACCOUNT_POOL:02d}"
        credit = f"{_BASELINE_CREDIT_PREFIX}{index % _BASELINE_ACCOUNT_POOL:02d}"
        transfers.append(
            TransferIn(
                transfer_id=f"t-base-{index:05d}",
                debit_account_id=debit,
                credit_account_id=credit,
                amount_minor=amount,
                timestamp=_BASE_TS + timedelta(seconds=index * _BASELINE_STEP_SECONDS),
            )
        )
    return transfers


def _planted_anomalies() -> list[TransferIn]:
    """The planted anomaly blocks: one cluster per rule, all deterministic."""
    transfers: list[TransferIn] = []

    # velocity: 12 debits from one account inside a single 60-second window.
    for index in range(_PLANTED_VELOCITY_COUNT):
        transfers.append(
            TransferIn(
                transfer_id=f"t-vel-{index:03d}",
                debit_account_id="acc-velocity",
                credit_account_id="acc-velocity-sink",
                amount_minor=51_000 + index * 13,
                timestamp=_at(1, seconds=index),
            )
        )

    # structuring: high (8) and medium (6) in-band ladders, separate accounts.
    for index in range(_PLANTED_STRUCTURING_HIGH_COUNT):
        transfers.append(
            TransferIn(
                transfer_id=f"t-smurf-high-{index:03d}",
                debit_account_id="acc-structuring-high",
                credit_account_id="acc-structuring-sink",
                amount_minor=_in_band_amount(index),
                timestamp=_at(2, seconds=index * 300),
            )
        )
    for index in range(_PLANTED_STRUCTURING_MEDIUM_COUNT):
        transfers.append(
            TransferIn(
                transfer_id=f"t-smurf-med-{index:03d}",
                debit_account_id="acc-structuring-medium",
                credit_account_id="acc-structuring-sink",
                amount_minor=_in_band_amount(index + 3),
                timestamp=_at(3, seconds=index * 300),
            )
        )

    # round amounts: 7 exact multiples of 100_000 minor in one UTC day.
    for index in range(_PLANTED_ROUND_COUNT):
        transfers.append(
            TransferIn(
                transfer_id=f"t-round-{index:03d}",
                debit_account_id="acc-round-amount",
                credit_account_id="acc-round-sink",
                amount_minor=ROUND_MULTIPLE_MINOR * (index + 1),
                timestamp=_at(4, seconds=index * 60),
            )
        )

    # ping-pong: 3 completed A->B / B->A cycles between one account pair.
    for cycle in range(_PLANTED_PING_PONG_CYCLES):
        transfers.append(
            TransferIn(
                transfer_id=f"t-ping-{cycle * 2:03d}",
                debit_account_id="acc-ping-a",
                credit_account_id="acc-ping-b",
                amount_minor=210_000 + cycle * 7,
                timestamp=_at(5, seconds=cycle * 600),
            )
        )
        transfers.append(
            TransferIn(
                transfer_id=f"t-ping-{cycle * 2 + 1:03d}",
                debit_account_id="acc-ping-b",
                credit_account_id="acc-ping-a",
                amount_minor=198_000 + cycle * 11,
                timestamp=_at(5, seconds=cycle * 600 + 300),
            )
        )

    return transfers


def generate_sample_stream(n_transfers: int) -> list[TransferIn]:
    """The deterministic synthetic stream: clean baseline + planted anomalies.

    The planted blocks always come first when `n_transfers` is at least their
    total size, so every planted rule fires for the default and larger sizes;
    smaller requests keep the leading slice, which still never crashes.
    """
    if n_transfers < 0:
        raise ValueError("n_transfers must be >= 0")

    planted = _planted_anomalies()
    if n_transfers <= len(planted):
        return planted[:n_transfers]

    rng = random.Random(SEED)
    baseline = _clean_baseline(n_transfers - len(planted), rng)
    return baseline + planted


# ---------------------------------------------------------------------------
# request models
# ---------------------------------------------------------------------------


class BatchRequest(BaseModel):
    """Body of `POST /analyze/batch`."""

    transfers: list[TransferIn]


# ---------------------------------------------------------------------------
# analysis pipeline
# ---------------------------------------------------------------------------


def _ml_signal(transfers: list[TransferIn]) -> dict[str, float]:
    """Run the seeded scorer and validate its output range (documented use).

    The scorer is part of every analysis request: it is the anomaly signal
    behind the honest `detector` name. Its per-transfer scores are validated
    in [0, 1] on every call, and it deliberately raises no alerts — see the
    "Where the ML score goes" section of the module docstring.
    """
    scores = score(transfers)
    for transfer_id, value in scores.items():
        if not math.isfinite(value) or not 0.0 <= value <= 1.0:
            raise RuntimeError(
                f"scorer returned a score outside [0, 1] for {transfer_id}: {value}"
            )
    return scores


def _merge_alerts(alerts: list[Alert]) -> list[Alert]:
    """Collapse per-rule alerts into one alert per transfer_id, ordered.

    Ordering: severity rank (high > medium > low), then `risk_score`
    descending, then `transfer_id` ascending. `reasons` are the sorted union
    of the merged alerts' reason strings (every rule name preserved,
    duplicates dropped), `risk_score` is the maximum and `severity` is the
    highest among the rules that flagged the transfer.
    """
    grouped: dict[str, list[Alert]] = {}
    for alert in alerts:
        grouped.setdefault(alert.transfer_id, []).append(alert)

    merged: list[Alert] = []
    for transfer_id in sorted(grouped):
        group = grouped[transfer_id]
        severity = max(
            (alert.severity for alert in group),
            key=SEVERITY_RANK.__getitem__,
        )
        reasons = sorted({reason for alert in group for reason in alert.reasons})
        merged.append(
            Alert(
                transfer_id=transfer_id,
                risk_score=max((alert.risk_score for alert in group), default=0.0),
                severity=severity,
                reasons=reasons,
            )
        )
    merged.sort(
        key=lambda alert: (
            -SEVERITY_RANK[alert.severity],
            -alert.risk_score,
            alert.transfer_id,
        )
    )
    return merged


def _rule_alerts(transfers: list[TransferIn]) -> list[Alert]:
    """Every alert the four rule detectors produce over the batch."""
    alerts: list[Alert] = []
    alerts.extend(velocity_bursts(transfers))
    alerts.extend(structuring(transfers))
    alerts.extend(round_amount_spikes(transfers))
    alerts.extend(ping_pong_loops(transfers))
    return alerts


def empty_summary() -> dict:
    """A zeroed summary: every documented key present, with no input."""
    return {
        "total": 0,
        "flagged": 0,
        "by_severity": {key: 0 for key in SEVERITY_KEYS},
        "by_rule": {name: 0 for name in RULE_NAMES},
    }


def summarize(total: int, alerts: list[Alert]) -> dict:
    """Build the `summary` block for `total` transfers and merged `alerts`."""
    summary = empty_summary()
    summary["total"] = int(total)
    summary["flagged"] = len(alerts)
    for alert in alerts:
        severity = alert.severity
        if severity not in summary["by_severity"]:
            continue
        summary["by_severity"][severity] += 1
        for reason in alert.reasons:
            if reason in summary["by_rule"]:
                summary["by_rule"][reason] += 1
    return summary


def analyze(transfers: list[TransferIn]) -> AnalysisResponse:
    """Run the full deterministic pipeline: rules + scorer -> merged response."""
    alerts = _merge_alerts(_rule_alerts(transfers))
    _ml_signal(transfers)  # documented use: honest detector name + range check
    return AnalysisResponse(
        summary=summarize(len(transfers), alerts),
        alerts=alerts,
        detector=active_detector(),
        seed=SEED,
    )


app = FastAPI(title="ChronosLedger Anomaly Forensics", version="0.1.0")

app.add_middleware(
    CORSMiddleware,
    allow_origins=os.environ.get("ALLOWED_ORIGINS", "*").split(","),
    allow_methods=["*"],
    allow_headers=["*"],
)


@app.get("/health")
def health() -> dict:
    return {"status": "ok", "detector": active_detector(), "seed": SEED}


@app.post("/analyze/batch", response_model=AnalysisResponse)
def analyze_batch(request: BatchRequest) -> AnalysisResponse:
    """Analyze a caller-supplied batch of transfers.

    Returns `AnalysisResponse`: one merged alert per flagged `transfer_id`,
    the deterministic `summary`, the honest `detector` name and `seed`.
    """
    return analyze(request.transfers)


@app.post("/analyze/sample", response_model=AnalysisResponse)
def analyze_sample(
    n_transfers: Annotated[
        int,
        Query(
            ge=0,
            le=SAMPLE_MAX_TRANSFERS,
            description=f"Stream size (0..{SAMPLE_MAX_TRANSFERS})",
        ),
    ] = SAMPLE_DEFAULT_TRANSFERS,
) -> AnalysisResponse:
    """Analyze the deterministic synthetic stream (seed 42).

    A clean baseline plus planted anomalies of all four rule types. `0`
    returns an empty but otherwise valid response; `n_transfers` above
    `SAMPLE_MAX_TRANSFERS` (or negative) is rejected with 422.
    """
    return analyze(generate_sample_stream(n_transfers))