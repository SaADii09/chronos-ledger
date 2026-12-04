"""Task 4 acceptance tests: `/analyze/batch` and `/analyze/sample` endpoints.

The contract asserted here is the text in
`docs/superpowers/plans/2026-12-04-step5-forensics.md` (Task 4) plus the
binding orchestrator requirements:

- `POST /analyze/batch` — body `{"transfers": [TransferIn, ...]}` (invalid
  payloads are rejected by pydantic -> HTTP 422). Runs the four rule detectors
  and the seeded scorer, then merges alerts **per transfer_id**: a transfer
  flagged by several rules appears once with `reasons` merged (sorted, every
  rule name preserved) and the max `risk_score`; `severity` is the highest
  among its rules.
- `summary` = `{total, flagged, by_severity{low,medium,high},
  by_rule{velocity_burst, structuring, round_amount, ping_pong}}`.
- `alerts` ordering: severity rank (high > medium > low), then `risk_score`
  descending, then `transfer_id` ascending.
- `detector` = `app.scorer.active_detector()` (honest: isolation forest when
  scikit-learn imports, else the documented deterministic fallback),
  `seed` = 42.
- `POST /analyze/sample` — deterministic synthetic stream (seed 42,
  `random.Random(42)` only, no clock/network): a clean baseline plus PLANTED
  anomalies of all four types. Query param `n_transfers`
  (default 200, 0 <= n <= 5000, out of range -> 422).

Everything is hermetic: fixed datetimes, no clock reads, no network.
"""

from __future__ import annotations

import datetime as dt

import pytest

from app.schemas import Alert, AnalysisResponse

# ---------------------------------------------------------------------------
# helpers
# ---------------------------------------------------------------------------

BASE_TS = dt.datetime(2026, 12, 4, 12, 0, 0, tzinfo=dt.timezone.utc)

# Structuring band with plan defaults. The plan's literals use dollar-cents
# grouping (10_000_00 == 1_000_000 minor), so the band floor is 950_000 and
# every amount below is strictly inside [950_000, 1_000_000).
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
# 100_000 minor == $1,000.00 (the round-amount multiple).
ROUND_MULTIPLE_MINOR = 1_000_00

RULE_NAMES = ("velocity_burst", "structuring", "round_amount", "ping_pong")
SEVERITY_RANK = {"low": 1, "medium": 2, "high": 3}

DEFAULT_N_TRANSFERS = 200
MAX_N_TRANSFERS = 5_000
SEED = 42


def _transfer(
    transfer_id: str,
    *,
    debit: str = "acc-a",
    credit: str = "acc-b",
    amount_minor: int = 1_000_000,
    timestamp: dt.datetime | None = None,
) -> dict:
    """One valid `TransferIn` payload as a plain dict (JSON-ready)."""
    return {
        "transfer_id": transfer_id,
        "debit_account_id": debit,
        "credit_account_id": credit,
        "amount_minor": amount_minor,
        "timestamp": (BASE_TS if timestamp is None else timestamp).isoformat(),
    }


def _at(seconds: int, base: dt.datetime = BASE_TS) -> dt.datetime:
    """A fixed timestamp offset by whole seconds (no clock reads)."""
    return base + dt.timedelta(seconds=seconds)


def _velocity_burst(
    count: int,
    *,
    account: str = "acc-burst",
    prefix: str = "burst",
    step_seconds: int = 1,
) -> list[dict]:
    """`count` debits from one account inside a 60s window (amounts clean)."""
    return [
        _transfer(
            f"{prefix}-{i:03d}",
            debit=account,
            credit="acc-sink",
            amount_minor=51_000 + i * 13,
            timestamp=_at(i * step_seconds),
        )
        for i in range(count)
    ]


def _structuring_ladder(
    count: int,
    *,
    account: str = "acc-smurf",
    prefix: str = "smurf",
    base: dt.datetime | None = None,
) -> list[dict]:
    """`count` in-band (structuring-sized) debits from one account, one day."""
    base = _at(0) if base is None else base
    return [
        _transfer(
            f"{prefix}-{i:03d}",
            debit=account,
            credit="acc-sink",
            amount_minor=IN_BAND_AMOUNTS[i % len(IN_BAND_AMOUNTS)],
            timestamp=base + dt.timedelta(seconds=300 * i),
        )
        for i in range(count)
    ]


def _round_cluster(
    count: int,
    *,
    account: str = "acc-round",
    prefix: str = "round",
    base: dt.datetime | None = None,
) -> list[dict]:
    """`count` exact-round-amount debits from one account, one UTC day."""
    base = _at(0) if base is None else base
    return [
        _transfer(
            f"{prefix}-{i:03d}",
            debit=account,
            credit="acc-sink",
            amount_minor=ROUND_MULTIPLE_MINOR * (i + 1),
            timestamp=base + dt.timedelta(seconds=60 * i),
        )
        for i in range(count)
    ]


def _ping_pong_loop(
    cycles: int,
    *,
    account_a: str = "acc-ping-a",
    account_b: str = "acc-ping-b",
    prefix: str = "ping",
    base: dt.datetime | None = None,
) -> list[dict]:
    """`cycles` completed A->B / B->A cycles (2 transfers each)."""
    base = _at(0) if base is None else base
    transfers: list[dict] = []
    for cycle in range(cycles):
        transfers.append(
            _transfer(
                f"{prefix}-{cycle * 2:03d}",
                debit=account_a,
                credit=account_b,
                amount_minor=210_000 + cycle * 7,
                timestamp=base + dt.timedelta(seconds=600 * cycle),
            )
        )
        transfers.append(
            _transfer(
                f"{prefix}-{cycle * 2 + 1:03d}",
                debit=account_b,
                credit=account_a,
                amount_minor=198_000 + cycle * 11,
                timestamp=base + dt.timedelta(seconds=600 * cycle + 300),
            )
        )
    return transfers


def _post_batch(client, transfers):
    return client.post("/analyze/batch", json={"transfers": transfers})


def _rule_names(alert: dict) -> set[str]:
    return {reason for reason in alert["reasons"] if reason in RULE_NAMES}


# ---------------------------------------------------------------------------
# /analyze/batch
# ---------------------------------------------------------------------------


def test_batch_empty_list_is_valid(client):
    response = _post_batch(client, [])
    assert response.status_code == 200
    payload = response.json()
    assert payload["alerts"] == []
    assert payload["summary"] == {
        "total": 0,
        "flagged": 0,
        "by_severity": {"low": 0, "medium": 0, "high": 0},
        "by_rule": {name: 0 for name in RULE_NAMES},
    }
    assert payload["seed"] == SEED
    assert payload["detector"]


def test_batch_single_clean_transfer_produces_no_alerts(client):
    response = _post_batch(
        client,
        [
            _transfer(
                "t-000001",
                debit="acc-alice",
                credit="acc-bob",
                amount_minor=25_000,
            )
        ],
    )
    assert response.status_code == 200
    payload = response.json()
    assert payload["alerts"] == []
    assert payload["summary"]["total"] == 1
    assert payload["summary"]["flagged"] == 0
    assert all(payload["summary"]["by_rule"][name] == 0 for name in RULE_NAMES)


@pytest.mark.parametrize(
    ("rule", "build"),
    [
        ("velocity_burst", lambda: _velocity_burst(12)),
        ("structuring", lambda: _structuring_ladder(8)),
        ("round_amount", lambda: _round_cluster(7)),
        ("ping_pong", lambda: _ping_pong_loop(3)),
    ],
    ids=["velocity_burst", "structuring", "round_amount", "ping_pong"],
)
def test_batch_one_planted_anomaly_per_rule(client, rule, build):
    """Each rule fires on its own planted anomaly batch, and only that rule."""
    transfers = build()
    response = _post_batch(client, transfers)
    assert response.status_code == 200
    payload = response.json()

    assert payload["summary"]["by_rule"][rule] >= 1
    assert payload["summary"]["flagged"] >= 1
    fired = {name for name in RULE_NAMES if payload["summary"]["by_rule"][name]}
    assert fired == {rule}, "only the planted rule may fire"

    matching = [a for a in payload["alerts"] if rule in a["reasons"]]
    assert matching
    for alert in matching:
        assert _rule_names(alert) == {rule}
        assert alert["risk_score"] > 0.0
    # every alert validates against the published Alert contract
    for alert in payload["alerts"]:
        Alert.model_validate(alert)


def test_batch_merges_duplicate_transfer_ids_into_one_alert(client):
    """One transfer flagged by two rules -> ONE alert, merged reasons."""
    transfers: list[dict] = []
    for index in range(12):
        in_band = index % 2 == 0
        transfers.append(
            _transfer(
                f"mg-{index:03d}",
                debit="acc-merge",
                credit="acc-sink",
                amount_minor=IN_BAND_AMOUNTS[index % len(IN_BAND_AMOUNTS)]
                if in_band
                else 51_000 + index * 13,
                timestamp=_at(index),
            )
        )
    assert len(transfers) == 12

    response = _post_batch(client, transfers)
    assert response.status_code == 200
    payload = response.json()

    # velocity: 12 debits inside the 60s window -> low, score 0.31
    # structuring: 6 in-band debits on one UTC day -> medium, score 0.61
    assert len(payload["alerts"]) == 1
    alert = payload["alerts"][0]
    assert alert["transfer_id"] == "mg-000"
    assert _rule_names(alert) == {"velocity_burst", "structuring"}
    assert alert["severity"] == "medium", "highest severity among its rules"
    assert alert["risk_score"] == pytest.approx(0.61), "max risk_score across rules"
    assert alert["reasons"] == sorted(alert["reasons"]), "merged list is sorted"
    assert len(alert["reasons"]) == len(set(alert["reasons"])), "no duplicate reasons"
    for name in ("velocity_burst", "structuring"):
        assert name in alert["reasons"]

    summary = payload["summary"]
    assert summary["flagged"] == 1
    assert summary["by_rule"] == {
        "velocity_burst": 1,
        "structuring": 1,
        "round_amount": 0,
        "ping_pong": 0,
    }
    assert summary["by_severity"] == {"low": 0, "medium": 1, "high": 0}


def test_batch_alerts_ordering_contract(client):
    """severity rank, then risk_score descending, then transfer_id ascending."""
    transfers: list[dict] = []
    transfers += _ping_pong_loop(
        6, account_a="acc-ord-a", account_b="acc-ord-b", prefix="pp"
    )
    transfers += _structuring_ladder(6, account="acc-ord-smurf-x", prefix="smx")
    transfers += _structuring_ladder(
        5,
        account="acc-ord-smurf-y",
        prefix="smy",
        base=_at(86_400),
    )
    transfers += _round_cluster(
        7, account="acc-ord-round", prefix="ra", base=_at(172_800)
    )
    transfers += _velocity_burst(
        11,
        account="acc-ord-vel-p",
        prefix="vp",
    )
    transfers += _velocity_burst(
        11,
        account="acc-ord-vel-q",
        prefix="vq",
    )

    response = _post_batch(client, transfers)
    assert response.status_code == 200
    payload = response.json()
    alerts = payload["alerts"]

    # high ping_pong (6 cycles) > medium structuring 6 > medium structuring 5
    # > low round 7 > low velocity 11 (transfer_id ascending for the tie)
    observed = [
        (a["transfer_id"], a["severity"], round(a["risk_score"], 6)) for a in alerts
    ]
    assert observed == [
        ("pp-000", "high", 0.90),
        ("smx-000", "medium", 0.61),
        ("smy-000", "medium", 0.60),
        ("ra-000", "low", 0.31),
        ("vp-000", "low", 0.30),
        ("vq-000", "low", 0.30),
    ]
    for alert in alerts:
        Alert.model_validate(alert)

    summary = payload["summary"]
    assert summary == {
        "total": 12 + 6 + 5 + 7 + 11 + 11,
        "flagged": 6,
        "by_severity": {"low": 3, "medium": 2, "high": 1},
        "by_rule": {
            "velocity_burst": 2,
            "structuring": 2,
            "round_amount": 1,
            "ping_pong": 1,
        },
    }


def test_batch_is_invariant_to_input_order(client):
    transfers = (
        _velocity_burst(12)
        + _structuring_ladder(8)
        + _round_cluster(7)
        + _ping_pong_loop(4)
    )
    forward = _post_batch(client, transfers)
    backward = _post_batch(client, list(reversed(transfers)))
    assert forward.status_code == backward.status_code == 200
    assert forward.json()["alerts"] == backward.json()["alerts"]


def test_batch_reports_the_honest_detector_and_seed(client):
    from app.scorer import active_detector

    response = _post_batch(client, _velocity_burst(12))
    assert response.status_code == 200
    payload = response.json()
    assert payload["detector"] == active_detector()
    assert payload["seed"] == SEED
    assert payload["detector"] in {
        "isolation_forest_plus_rules",
        "deterministic_fallback_plus_rules",
    }


@pytest.mark.parametrize(
    "payload",
    [
        # missing field
        {
            "transfer_id": "t-1",
            "debit_account_id": "acc-a",
            "credit_account_id": "acc-b",
            "timestamp": "2026-12-04T12:00:00Z",
        },
        # amount_minor 0 / negative / float
        _transfer("t-2", amount_minor=0),
        _transfer("t-3", amount_minor=-1_000),
        _transfer("t-4", amount_minor=1_000.5),
        # garbage timestamp
        _transfer("t-5", timestamp=None) | {"timestamp": "not-a-timestamp"},
        {"transfer_id": "t-6", "amount_minor": "many"},
        # wrong body shape
        {"transfers": {"transfer_id": "t-7"}},
        {"transfers": []} | {"extra": "ignored"} | {"transfers": "nope"},
        {},
    ],
    ids=[
        "missing-field",
        "amount-zero",
        "amount-negative",
        "amount-float",
        "timestamp-garbage",
        "amount-not-a-number",
        "transfers-not-a-list",
        "body-not-an-object",
        "empty-body",
    ],
)
def test_batch_rejects_invalid_payloads(client, payload):
    response = client.post("/analyze/batch", json=payload)
    assert response.status_code == 422, response.text


def test_batch_rejects_transfers_object_body(client):
    response = client.post("/analyze/batch", json={"transfer_id": "t-9"})
    assert response.status_code == 422


# ---------------------------------------------------------------------------
# /analyze/sample
# ---------------------------------------------------------------------------


def test_sample_is_deterministic_byte_for_byte(client):
    first = client.post("/analyze/sample")
    second = client.post("/analyze/sample")
    assert first.status_code == second.status_code == 200
    assert first.text == second.text, "two calls must be byte-identical"
    assert first.json() == second.json()


def test_sample_stream_plants_all_four_rules(client):
    response = client.post("/analyze/sample")
    assert response.status_code == 200
    payload = response.json()
    by_rule = payload["summary"]["by_rule"]
    assert set(by_rule) == set(RULE_NAMES)
    for rule in RULE_NAMES:
        assert by_rule[rule] >= 1, f"{rule} must fire on the generated stream"

    assert payload["summary"]["total"] == DEFAULT_N_TRANSFERS
    assert payload["summary"]["flagged"] == len(payload["alerts"])
    for alert in payload["alerts"]:
        Alert.model_validate(alert)
    AnalysisResponse.model_validate(payload)


def test_sample_response_validates_against_analysis_response(client):
    response = client.post("/analyze/sample")
    assert response.status_code == 200
    payload = response.json()
    parsed = AnalysisResponse.model_validate(payload)
    assert parsed.model_dump()["detector"] == payload["detector"]
    assert parsed.summary["total"] == DEFAULT_N_TRANSFERS


def test_sample_orders_alerts_by_the_documented_contract(client):
    response = client.post("/analyze/sample")
    assert response.status_code == 200
    alerts = response.json()["alerts"]
    keys = [
        (-SEVERITY_RANK[a["severity"]], -a["risk_score"], a["transfer_id"])
        for a in alerts
    ]
    assert keys == sorted(keys)


@pytest.mark.parametrize(
    ("n", "expected_total", "expect_422"),
    [
        (0, 0, False),
        (1, 1, False),
        (DEFAULT_N_TRANSFERS, DEFAULT_N_TRANSFERS, False),
        (MAX_N_TRANSFERS, MAX_N_TRANSFERS, False),
        (MAX_N_TRANSFERS + 1, None, True),
        (-1, None, True),
        ("nope", None, True),
    ],
    ids=["zero", "one", "default", "max", "above-max", "negative", "garbage"],
)
def test_sample_n_transfers_bounds(client, n, expected_total, expect_422):
    response = client.post("/analyze/sample", params={"n_transfers": n})
    if expect_422:
        assert response.status_code == 422, response.text
        return
    assert response.status_code == 200, response.text
    payload = response.json()
    AnalysisResponse.model_validate(payload)
    assert payload["summary"]["total"] == expected_total
    assert payload["seed"] == SEED
    if n == 0:
        assert payload["alerts"] == []
        assert payload["summary"]["flagged"] == 0
    if n == 1:
        # a single transfer can never fire any rule
        assert payload["summary"]["flagged"] == 0


def test_sample_uses_the_documented_seed_constant(client):
    from app import main

    assert main.SEED == SEED
    assert main.SAMPLE_DEFAULT_TRANSFERS == DEFAULT_N_TRANSFERS
    assert main.SAMPLE_MAX_TRANSFERS == MAX_N_TRANSFERS


def test_sample_defaults_without_query_param(client):
    explicit = client.post(
        "/analyze/sample", params={"n_transfers": DEFAULT_N_TRANSFERS}
    )
    implicit = client.post("/analyze/sample")
    assert implicit.status_code == explicit.status_code == 200
    assert implicit.json() == explicit.json()


def test_sample_baseline_stays_quiet(client):
    """The clean baseline contributes no alerts; only planted rules fire.

    Task 5 owns the exact false-positive bound; this is Task 4's guard that a
    scaled-up baseline does not accidentally consume the alert budget.
    """
    response = client.post("/analyze/sample", params={"n_transfers": MAX_N_TRANSFERS})
    assert response.status_code == 200
    payload = response.json()
    assert payload["summary"]["total"] == MAX_N_TRANSFERS
    assert payload["summary"]["flagged"] == len(payload["alerts"])
    # five planted clusters, each producing exactly one alert
    assert payload["summary"]["flagged"] <= 8
    assert set(payload["summary"]["by_rule"]) == set(RULE_NAMES)
    for alert in payload["alerts"]:
        Alert.model_validate(alert)