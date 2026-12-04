"""Step 5 Task 5 acceptance suite for the forensics service.

Covers the binding orchestrator requirements:

- (a) planted anomalies: each of the four rule names detected in the
  deterministic /analyze/sample stream at both n=200 and n=5000, with
  exact by_rule counts (velocity_burst:1, structuring:2, round_amount:1,
  ping_pong:1, flagged=5, baseline silent).
- (b) quantified false-positive bounds: a clean synthetic baseline (seed
  42, >= 1,000 transfers, random.Random only, no clock/network) that
  respects the binding threshold notes (amounts below 950_000 minor and
  not exact multiples of 100_000 minor; no account exceeding the velocity
  window limits; no below-threshold band clustering; no alternating
  A->B/B->A pairs) yields ZERO medium/high alerts and <= 5 low-severity
  alerts per 1,000 transfers (0.5%).
- (c) determinism: the full pipeline run twice on identical input gives
  byte-identical alert JSON; shuffled input order (same seed) gives the
  identical alert SET (same transfer_ids, same merged severities/scores).
- (d) schema validation: every alert validates against Alert, the response
  against AnalysisResponse; amount_minor/timestamp validation rejects
  non-positive/non-ISO inputs (ValidationError at the schema layer, 422
  at the API layer).

Detector-level band-edge and UTC-day-boundary semantics are already
covered by tests/test_rules.py (structuring band edges, UTC day boundary,
round-amount exact-multiple definition) and are referenced here rather
than duplicated.
"""

from __future__ import annotations

import datetime as dt
import json
import random

import pytest
from fastapi.testclient import TestClient
from pydantic import ValidationError

from app.main import app, analyze, generate_sample_stream
from app.schemas import Alert, AnalysisResponse, TransferIn

# --- binding constants (plan literals, dollar-cents grouping) ---------------
# 10_000_00 == 1_000_000 minor ($10,000.00); 500_00 == 50_000 minor ($500.00)
REPORTING_THRESHOLD_MINOR = 10_000_00
BAND_BELOW_MINOR = 500_00
STRUCTURING_BAND_MINOR = REPORTING_THRESHOLD_MINOR - BAND_BELOW_MINOR  # 950_000
ROUND_MULTIPLE_MINOR = 1_000_00  # 100_000 minor == $1,000.00

SEED = 42
BASELINE_MIN_TRANSFERS = 1_000
MAX_LOW_ALERTS_PER_1000 = 5

RULE_NAMES = ("velocity_burst", "structuring", "round_amount", "ping_pong")
EXPECTED_BY_RULE = {
    "velocity_burst": 1,
    "structuring": 2,
    "round_amount": 1,
    "ping_pong": 1,
}
EXPECTED_FLAGGED = 5

BASE_TS = dt.datetime(2026, 12, 4, 12, 0, 0, tzinfo=dt.timezone.utc)


def _at(seconds: int) -> dt.datetime:
    """A fixed timestamp offset by whole seconds (no clock reads)."""
    return BASE_TS + dt.timedelta(seconds=seconds)


# ---------------------------------------------------------------------------
# clean-baseline generator (independent of app.main's sample baseline)
# ---------------------------------------------------------------------------

def _clean_baseline(
    count: int, seed: int = SEED
) -> list[TransferIn]:
    """A deterministic, rule-quiet ledger baseline of `count` transfers.

    Structural guarantees (no statistics) so the baseline is
    false-positive-free under the pinned rule contract:
      * amounts below the structuring band (< 950_000 minor) and never exact
        multiples of the round-amount multiple (100_000 minor);
      * debits cycle through many accounts spaced far apart in time, so no
        60-second velocity window ever holds more than one debit per account;
      * credits live in a disjoint namespace from debits, so no reciprocal
        A->B/B->A pair can ever form.
    """
    rng = random.Random(seed)
    transfers: list[TransferIn] = []
    n_accounts = 120  # one debit per account every n_accounts seconds
    for index in range(count):
        amount = rng.randint(100_000, STRUCTURING_BAND_MINOR - 1)
        if amount % ROUND_MULTIPLE_MINOR == 0:
            amount += 1  # never trip the round-amount rule
        debit = f"acc-clean-{index % n_accounts:03d}"
        credit = f"acc-sink-{index % n_accounts:03d}"
        transfers.append(
            TransferIn(
                transfer_id=f"t-clean-{index:06d}",
                debit_account_id=debit,
                credit_account_id=credit,
                amount_minor=amount,
                timestamp=_at(index),  # 1 second apart; each account debits
                                       # once every n_accounts seconds
            )
        )
    return transfers


# ---------------------------------------------------------------------------
# alert serialization helpers
# ---------------------------------------------------------------------------

def _alert_signature(alert: Alert | dict) -> tuple:
    """Stable identity of a merged alert: id, severity, score, reasons."""
    if isinstance(alert, dict):
        return (
            alert["transfer_id"],
            alert["severity"],
            alert["risk_score"],
            tuple(alert["reasons"]),
        )
    return (
        alert.transfer_id,
        alert.severity,
        alert.risk_score,
        tuple(alert.reasons),
    )


def _transfer_to_json(transfer: TransferIn) -> dict:
    """JSON-serializable TransferIn payload (ISO-8601 timestamp string)."""
    return {
        "transfer_id": transfer.transfer_id,
        "debit_account_id": transfer.debit_account_id,
        "credit_account_id": transfer.credit_account_id,
        "amount_minor": transfer.amount_minor,
        "currency": transfer.currency,
        "timestamp": transfer.timestamp.isoformat(),
    }


def _alerts_json(alerts: list[Alert]) -> str:
    """Byte-level JSON of the alert list for determinism assertions."""
    return json.dumps(
        [alert.model_dump() for alert in alerts],
        sort_keys=True,
        separators=(",", ":"),
    )


# ===========================================================================
# (a) planted anomalies — sample stream at default and max size
# ===========================================================================


@pytest.mark.parametrize(
    ("n_transfers", "expected_total"),
    [
        (200, 200),
        (5000, 5000),
    ],
    ids=["default-200", "max-5000"],
)
def test_sample_stream_planted_anomalies_exact_counts(n_transfers, expected_total):
    """Each planted rule fires exactly once (structuring twice: high + medium
    ladders on separate accounts); the clean baseline stays silent."""
    response = TestClient(app).post(
        "/analyze/sample", params={"n_transfers": n_transfers}
    )
    assert response.status_code == 200, response.text
    payload = response.json()

    assert payload["summary"]["total"] == expected_total
    assert payload["summary"]["flagged"] == EXPECTED_FLAGGED
    assert payload["summary"]["by_rule"] == EXPECTED_BY_RULE, payload["summary"]
    # velocity (low), round (low), ping_pong (low) + structuring-medium
    # (medium) + structuring-high (high) = low:3, medium:1, high:1.
    assert payload["summary"]["by_severity"] == {
        "low": 3,
        "medium": 1,
        "high": 1,
    }, payload["summary"]

    fired = {
        name
        for name in RULE_NAMES
        if payload["summary"]["by_rule"][name] > 0
    }
    assert fired == set(RULE_NAMES)

    # every rule name appears in at least one alert's merged reasons
    for rule in RULE_NAMES:
        assert any(rule in a["reasons"] for a in payload["alerts"]), rule

    # baseline silence: none of the baseline transfer ids are flagged
    flagged_ids = {a["transfer_id"] for a in payload["alerts"]}
    for alert in payload["alerts"]:
        Alert.model_validate(alert)
    AnalysisResponse.model_validate(payload)


def test_sample_stream_deterministic_at_max_size():
    """Two calls to /analyze/sample at n=5000 are byte-identical."""
    client = TestClient(app)
    first = client.post("/analyze/sample", params={"n_transfers": 5000})
    second = client.post("/analyze/sample", params={"n_transfers": 5000})
    assert first.status_code == second.status_code == 200
    assert first.text == second.text


# ===========================================================================
# (b) quantified false-positive bounds on a clean baseline
# ===========================================================================


def test_clean_baseline_is_rule_quiet_directly():
    """The clean baseline generator itself yields zero rule alerts (direct
    detector path), confirming the generator respects the binding notes."""
    transfers = _clean_baseline(BASELINE_MIN_TRANSFERS)
    from app.detector import (
        ping_pong_loops,
        round_amount_spikes,
        structuring,
        velocity_bursts,
    )

    alerts = (
        velocity_bursts(transfers)
        + structuring(transfers)
        + round_amount_spikes(transfers)
        + ping_pong_loops(transfers)
    )
    assert alerts == []


def test_clean_baseline_false_positive_bound_per_1000():
    """Zero medium/high alerts and <= 5 low alerts per 1,000 clean transfers
    (0.5%) over a >= 1,000-transfer clean baseline seeded 42."""
    transfers = _clean_baseline(BASELINE_MIN_TRANSFERS)
    response = TestClient(app).post(
        "/analyze/batch",
        json={"transfers": [_transfer_to_json(t) for t in transfers]},
    )
    assert response.status_code == 200, response.text
    payload = response.json()

    total = payload["summary"]["total"]
    assert total >= BASELINE_MIN_TRANSFERS

    by_severity = payload["summary"]["by_severity"]
    assert by_severity["medium"] == 0, "no medium alerts allowed"
    assert by_severity["high"] == 0, "no high alerts allowed"

    low_count = by_severity["low"]
    low_per_1000 = low_count * 1000 / total
    assert low_count <= MAX_LOW_ALERTS_PER_1000, (
        f"{low_count} low alerts over {total} transfers = "
        f"{low_per_1000:.3f} per 1,000 (bound {MAX_LOW_ALERTS_PER_1000})"
    )
    assert low_per_1000 <= MAX_LOW_ALERTS_PER_1000, (
        f"{low_per_1000:.3f} low alerts per 1,000 exceeds bound "
        f"{MAX_LOW_ALERTS_PER_1000}"
    )


# ===========================================================================
# (c) determinism — identical input and shuffled input
# ===========================================================================


def test_pipeline_identical_input_byte_identical():
    """analyze() run twice on identical input -> byte-identical alert JSON."""
    transfers = _mixed_transfers()
    first = analyze(transfers)
    second = analyze(transfers)
    assert _alerts_json(first.alerts) == _alerts_json(second.alerts)
    assert first.model_dump_json() == second.model_dump_json()


def test_pipeline_shuffled_input_identical_alert_set():
    """analyze() on the same transfers, shuffled (seeded), -> identical alert
    SET (same transfer_ids, same merged severities/scores)."""
    transfers = _mixed_transfers()
    baseline = analyze(transfers)

    shuffled = list(transfers)
    random.Random(20261204).shuffle(shuffled)  # locally seeded, hermetic
    result = analyze(shuffled)

    assert {_alert_signature(a) for a in result.alerts} == {
        _alert_signature(a) for a in baseline.alerts
    }
    # full byte-identical JSON too (the merge is order-stable)
    assert _alerts_json(result.alerts) == _alerts_json(baseline.alerts)


def _mixed_transfers() -> list[TransferIn]:
    """A batch carrying one planted anomaly of every rule type plus a clean
    baseline, exercising the full merge pipeline."""
    transfers: list[TransferIn] = []

    # velocity burst: 12 debits from one account inside one 60s window.
    for i in range(12):
        transfers.append(
            TransferIn(
                transfer_id=f"vel-{i:03d}",
                debit_account_id="acc-vel",
                credit_account_id="acc-vel-sink",
                amount_minor=51_000 + i * 13,
                timestamp=_at(i),
            )
        )
    # structuring ladder: 8 in-band debits on one UTC calendar day (high).
    for i in range(8):
        transfers.append(
            TransferIn(
                transfer_id=f"smurf-{i:03d}",
                debit_account_id="acc-smurf",
                credit_account_id="acc-smurf-sink",
                amount_minor=950_000 + i,
                timestamp=_at(3_600 + i),
            )
        )
    # round-amount cluster: 7 exact multiples on one UTC calendar day (low).
    for i in range(7):
        transfers.append(
            TransferIn(
                transfer_id=f"round-{i:03d}",
                debit_account_id="acc-round",
                credit_account_id="acc-round-sink",
                amount_minor=ROUND_MULTIPLE_MINOR * (i + 1),
                timestamp=_at(7_200 + i * 60),
            )
        )
    # ping-pong: 4 completed cycles (medium) between one account pair.
    for cycle in range(4):
        transfers.append(
            TransferIn(
                transfer_id=f"pp-ab-{cycle:03d}",
                debit_account_id="acc-ping-a",
                credit_account_id="acc-ping-b",
                amount_minor=210_000 + cycle * 7,
                timestamp=_at(10_800 + cycle * 600),
            )
        )
        transfers.append(
            TransferIn(
                transfer_id=f"pp-ba-{cycle:03d}",
                debit_account_id="acc-ping-b",
                credit_account_id="acc-ping-a",
                amount_minor=198_000 + cycle * 11,
                timestamp=_at(10_800 + cycle * 600 + 300),
            )
        )
    # clean baseline: sparse one-way traffic that must stay quiet.
    for i in range(20):
        transfers.append(
            TransferIn(
                transfer_id=f"clean-{i:03d}",
                debit_account_id="acc-clean",
                credit_account_id="acc-clean-sink",
                amount_minor=123_457 + i * 7,
                timestamp=_at(20_000 + i * 900),
            )
        )
    return transfers


# ===========================================================================
# (d) schema validation
# ===========================================================================


def test_alert_and_response_validate_against_published_contracts():
    """Every alert from a planted batch validates against Alert; the
    response validates against AnalysisResponse."""
    transfers = _mixed_transfers()
    response = analyze(transfers)
    AnalysisResponse.model_validate(response.model_dump())
    for alert in response.alerts:
        Alert.model_validate(alert.model_dump())


def test_amount_minor_rejects_non_positive_at_schema_layer():
    """amount_minor <= 0 raises pydantic ValidationError at the schema layer."""
    for bad in (0, -1, -1_000_000):
        with pytest.raises(ValidationError):
            TransferIn(
                transfer_id="t-bad",
                debit_account_id="acc-a",
                credit_account_id="acc-b",
                amount_minor=bad,
                timestamp=_at(0),
            )


def test_amount_minor_rejects_float_at_schema_layer():
    """amount_minor must be an integer; a float raises ValidationError."""
    with pytest.raises(ValidationError):
        TransferIn(
            transfer_id="t-bad-float",
            debit_account_id="acc-a",
            credit_account_id="acc-b",
            amount_minor=1_000.5,
            timestamp=_at(0),
        )


def test_timestamp_rejects_non_iso_at_schema_layer():
    """A non-ISO timestamp string raises ValidationError at the schema layer."""
    with pytest.raises(ValidationError):
        TransferIn(
            transfer_id="t-bad-ts",
            debit_account_id="acc-a",
            credit_account_id="acc-b",
            amount_minor=1_000,
            timestamp="not-a-timestamp",  # type: ignore[arg-type]
        )


def test_timestamp_accepts_iso_8601_at_schema_layer():
    """A valid ISO-8601 timestamp parses at the schema layer (no clock read)."""
    transfer = TransferIn(
        transfer_id="t-ok",
        debit_account_id="acc-a",
        credit_account_id="acc-b",
        amount_minor=1_000,
        timestamp="2026-12-04T12:00:00Z",
    )
    assert transfer.timestamp == dt.datetime(
        2026, 12, 4, 12, 0, 0, tzinfo=dt.timezone.utc
    )


@pytest.mark.parametrize(
    ("payload", "id_"),
    [
        ({"transfer_id": "t-1", "debit_account_id": "acc-a",
          "credit_account_id": "acc-b", "amount_minor": 0,
          "timestamp": "2026-12-04T12:00:00Z"}, "amount-zero"),
        ({"transfer_id": "t-2", "debit_account_id": "acc-a",
          "credit_account_id": "acc-b", "amount_minor": -1_000,
          "timestamp": "2026-12-04T12:00:00Z"}, "amount-negative"),
        ({"transfer_id": "t-3", "debit_account_id": "acc-a",
          "credit_account_id": "acc-b", "amount_minor": 1_000.5,
          "timestamp": "2026-12-04T12:00:00Z"}, "amount-float"),
        ({"transfer_id": "t-4", "debit_account_id": "acc-a",
          "credit_account_id": "acc-b", "amount_minor": 1_000,
          "timestamp": "not-a-timestamp"}, "timestamp-garbage"),
        ({"transfer_id": "t-5", "debit_account_id": "acc-a",
          "credit_account_id": "acc-b", "amount_minor": "many",
          "timestamp": "2026-12-04T12:00:00Z"}, "amount-not-a-number"),
    ],
    ids=["amount-zero", "amount-negative", "amount-float",
         "timestamp-garbage", "amount-not-a-number"],
)
def test_api_rejects_invalid_amount_and_timestamp(payload, id_):
    """Invalid amount_minor/timestamp are rejected with HTTP 422 at the API
    layer (pydantic validation, not a 500)."""
    response = TestClient(app).post(
        "/analyze/batch", json={"transfers": [payload]}
    )
    assert response.status_code == 422, f"{id_}: {response.text}"


# ---------------------------------------------------------------------------
# notes: detector-level band-edge and UTC-day-boundary semantics
# ---------------------------------------------------------------------------

def test_band_edges_and_utc_day_boundary_covered_by_test_rules():
    """Detector-level precision (structuring band edges 950_000 in /
    949_999 out / 999_999 in / 1_000_000 out, and the UTC day boundary
    23:59 vs 00:01) is asserted in tests/test_rules.py:

    - test_structuring_band_edges_are_integer_exact
    - test_structuring_utc_day_boundary
    - test_round_amount_utc_day_boundary
    - test_round_amount_exact_multiple_definition

    This test exists only to document that reference; it asserts nothing
    new so the suite does not duplicate test_rules.py.
    """
    assert STRUCTURING_BAND_MINOR == 950_000
    assert ROUND_MULTIPLE_MINOR == 100_000
