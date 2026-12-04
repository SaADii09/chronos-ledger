"""Task 1 acceptance tests: pydantic v2 schemas + `/health` contract.

Covers, per the plan's validator-hardened contract:
- `TransferIn.amount_minor` rejects 0, negatives, floats, and > 2**63-1;
  accepts 1 and 2**63-1 (integer i64 money, minor units).
- `TransferIn.timestamp` accepts ISO-8601 strings (with and without timezone)
  and datetime objects; rejects garbage strings.
- `TransferIn.currency` defaults to "USD".
- `GET /health` returns status ok, a non-empty honest detector name, seed 42.
- `Alert` / `AnalysisResponse` validate their exact shapes via round-trips.
"""

from __future__ import annotations

import datetime as dt

import pytest
from pydantic import ValidationError

from app.schemas import Alert, AnalysisResponse, TransferIn

I64_MAX = 2**63 - 1


# ---------------------------------------------------------------------------
# TransferIn — amount_minor (integer money in minor units)
# ---------------------------------------------------------------------------


def _valid_transfer_kwargs() -> dict:
    return {
        "transfer_id": "t-1",
        "debit_account_id": "acc-a",
        "credit_account_id": "acc-b",
        "amount_minor": 1_000,
        "timestamp": "2026-12-04T12:00:00Z",
    }


@pytest.mark.parametrize("bad_amount", [0, -1, -10_000, 100.5, 2**63, 2**63 + 1])
def test_amount_minor_rejects_invalid(bad_amount):
    payload = _valid_transfer_kwargs()
    payload["amount_minor"] = bad_amount
    with pytest.raises(ValidationError):
        TransferIn.model_validate(payload)


@pytest.mark.parametrize("good_amount", [1, 1_000, I64_MAX])
def test_amount_minor_accepts_valid_boundaries(good_amount):
    payload = _valid_transfer_kwargs()
    payload["amount_minor"] = good_amount
    transfer = TransferIn.model_validate(payload)
    assert transfer.amount_minor == good_amount
    assert isinstance(transfer.amount_minor, int)


def test_amount_minor_is_required():
    payload = _valid_transfer_kwargs()
    del payload["amount_minor"]
    with pytest.raises(ValidationError):
        TransferIn.model_validate(payload)


# ---------------------------------------------------------------------------
# TransferIn — timestamp (ISO-8601 strings and datetime objects)
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    "iso_string",
    [
        "2026-12-04T12:00:00Z",  # with UTC timezone
        "2026-12-04T12:00:00+00:00",  # with explicit offset
        "2026-12-04T12:00:00-05:00",  # non-UTC offset
        "2026-12-04T12:00:00",  # naive (no timezone)
        "2026-12-04T12:00:00.123456Z",  # fractional seconds
        "2026-12-04",  # date only (pydantic parses to midnight)
    ],
)
def test_timestamp_accepts_iso8601_strings(iso_string):
    payload = _valid_transfer_kwargs()
    payload["timestamp"] = iso_string
    transfer = TransferIn.model_validate(payload)
    assert isinstance(transfer.timestamp, dt.datetime)


def test_timestamp_accepts_datetime_object():
    payload = _valid_transfer_kwargs()
    payload["timestamp"] = dt.datetime(2026, 12, 4, 12, 0, 0)
    transfer = TransferIn.model_validate(payload)
    assert transfer.timestamp == dt.datetime(2026, 12, 4, 12, 0, 0)


def test_timestamp_accepts_aware_datetime_object():
    payload = _valid_transfer_kwargs()
    payload["timestamp"] = dt.datetime(
        2026, 12, 4, 12, 0, 0, tzinfo=dt.timezone.utc
    )
    transfer = TransferIn.model_validate(payload)
    assert transfer.timestamp.tzinfo is not None


@pytest.mark.parametrize(
    "garbage",
    ["not-a-date", "2026-13-45T99:99:99", "yesterday", "", "12:00:00"],
)
def test_timestamp_rejects_garbage_strings(garbage):
    payload = _valid_transfer_kwargs()
    payload["timestamp"] = garbage
    with pytest.raises(ValidationError):
        TransferIn.model_validate(payload)


# ---------------------------------------------------------------------------
# TransferIn — currency default and required fields
# ---------------------------------------------------------------------------


def test_currency_defaults_to_usd():
    payload = _valid_transfer_kwargs()
    payload.pop("currency", None)  # absent -> schema default applies
    transfer = TransferIn.model_validate(payload)
    assert transfer.currency == "USD"


@pytest.mark.parametrize(
    "missing_field",
    ["transfer_id", "debit_account_id", "credit_account_id", "timestamp"],
)
def test_required_fields_enforced(missing_field):
    payload = _valid_transfer_kwargs()
    del payload[missing_field]
    with pytest.raises(ValidationError):
        TransferIn.model_validate(payload)


# ---------------------------------------------------------------------------
# /health contract (TestClient, in-process — no network)
# ---------------------------------------------------------------------------


def test_health_contract(client):
    response = client.get("/health")
    assert response.status_code == 200
    body = response.json()
    assert body["status"] == "ok"
    # Honest detector name: non-empty string; one of the two honest values
    # once Task 3 lands. "pending" is the documented interim placeholder.
    assert isinstance(body["detector"], str)
    assert body["detector"]
    assert body["detector"] in {
        "pending",
        "isolation_forest_plus_rules",
        "deterministic_fallback_plus_rules",
    }
    assert body["seed"] == 42


# ---------------------------------------------------------------------------
# Alert / AnalysisResponse exact shapes (round-trip through model_validate)
# ---------------------------------------------------------------------------


def test_alert_round_trip():
    alert = Alert.model_validate(
        {
            "transfer_id": "t-1",
            "risk_score": 0.87,
            "severity": "high",
            "reasons": ["velocity_burst", "structuring"],
        }
    )
    assert alert.severity == "high"
    assert alert.risk_score == 0.87
    assert alert.reasons == ["velocity_burst", "structuring"]
    # Round-trip: re-validating the serialized dict yields an equal model.
    assert Alert.model_validate(alert.model_dump()) == alert


@pytest.mark.parametrize("bad_severity", ["critical", "HIGH", "", None])
def test_alert_severity_literal(bad_severity):
    with pytest.raises(ValidationError):
        Alert.model_validate(
            {
                "transfer_id": "t-1",
                "risk_score": 0.1,
                "severity": bad_severity,
                "reasons": [],
            }
        )


def test_analysis_response_round_trip():
    payload = {
        "summary": {
            "total": 3,
            "flagged": 1,
            "by_severity": {"low": 0, "medium": 1, "high": 0},
            "by_rule": {"structuring": 1},
        },
        "alerts": [
            {
                "transfer_id": "t-2",
                "risk_score": 0.5,
                "severity": "medium",
                "reasons": ["structuring_ladder"],
            }
        ],
        "detector": "isolation_forest_plus_rules",
        "seed": 42,
    }
    response = AnalysisResponse.model_validate(payload)
    assert response.summary["total"] == 3
    assert len(response.alerts) == 1
    assert response.detector == "isolation_forest_plus_rules"
    assert response.seed == 42
    # Round-trip through model_validate on the serialized payload.
    assert AnalysisResponse.model_validate(response.model_dump()) == response


def test_analysis_response_rejects_missing_alerts():
    with pytest.raises(ValidationError):
        AnalysisResponse.model_validate({"summary": {}})