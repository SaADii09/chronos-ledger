"""Task 2 acceptance tests: deterministic rule detectors.

The contract asserted here is the validator-pinned semantics from
`docs/superpowers/plans/2026-12-04-step5-forensics.md` (Task 2):

- `velocity_bursts` — debit_account_id only; sliding inclusive
  `[t, t + window_seconds]`; alert when the max in-window count EXCEEDS
  `max_transfers`; low `(max, 2*max]`, medium `(2*max, 3*max]`, high above.
- `structuring` — debit_account_id only; band
  `[threshold - band_below, threshold)`; calendar UTC day; trigger at 3+
  in-band transfers per account-day; low 3-4, medium 5-7, high >= 8.
- `round_amount_spikes` — debit_account_id only; exact multiple
  (`amount_minor % multiple == 0`); calendar UTC day; trigger on MORE than
  `min_cluster` per account-day; low `min_cluster..2*min_cluster`,
  medium `2*min_cluster..3*min_cluster`, high above.
- `ping_pong_loops` — a cycle is one A->B plus one B->A (two transfers);
  alert on the unordered `{A,B}` pair when completed cycles >= `min_cycles`;
  low == `min_cycles`, medium `min_cycles+1..min_cycles+2`, high above.

Every test is hermetic: no network, no clock reads (fixed datetimes only),
and no randomness except a locally seeded shuffle for order-independence.
"""

from __future__ import annotations

import datetime as dt
import random

import pytest

from app.detector import (
    ping_pong_loops,
    round_amount_spikes,
    structuring,
    velocity_bursts,
)
from app.schemas import Alert, TransferIn

# ---------------------------------------------------------------------------
# helpers
# ---------------------------------------------------------------------------

BASE_TS = dt.datetime(2026, 12, 4, 12, 0, 0, tzinfo=dt.timezone.utc)
DAY_D_1000 = dt.datetime(2026, 12, 4, 10, 0, 0, tzinfo=dt.timezone.utc)
DAY_EVE = dt.datetime(2026, 12, 4, 23, 0, 0, tzinfo=dt.timezone.utc)
NEXT_DAY_0001 = dt.datetime(2026, 12, 5, 0, 1, 0, tzinfo=dt.timezone.utc)

# Structuring band with plan defaults. The plan's literals use dollar-cents
# grouping: 10_000_00 == 1_000_000 minor ($10,000.00) and 500_00 == 50_000
# minor ($500.00), so the band is [950_000, 1_000_000).
REPORTING_THRESHOLD_MINOR = 10_000_00  # 1_000_000 minor == $10,000.00
BAND_BELOW_MINOR = 500_00  # 50_000 minor == $500.00
IN_BAND_LOW_EDGE = REPORTING_THRESHOLD_MINOR - BAND_BELOW_MINOR  # 950_000
IN_BAND_HIGH_EDGE = REPORTING_THRESHOLD_MINOR - 1  # 999_999

ROUND_MULTIPLE_MINOR = 1_000_00  # 100_000 minor == $1,000.00
MIN_CLUSTER = 5

# Deterministic in-band amounts (all strictly inside the plan's band).
IN_BAND_AMOUNTS = (
    950_000,
    950_001,
    999_998,
    999_999,
    975_000,
    960_000,
    981_234,
)


def _at(seconds: int, base: dt.datetime = BASE_TS) -> dt.datetime:
    """A fixed timestamp offset by whole seconds (no clock reads)."""
    return base + dt.timedelta(seconds=seconds)


def _transfer(
    transfer_id: str,
    *,
    debit: str = "acc-a",
    credit: str = "acc-b",
    amount_minor: int = 1_000_000,
    timestamp: dt.datetime | None = None,
) -> TransferIn:
    return TransferIn(
        transfer_id=transfer_id,
        debit_account_id=debit,
        credit_account_id=credit,
        amount_minor=amount_minor,
        timestamp=BASE_TS if timestamp is None else timestamp,
    )


def _velocity_burst(
    count: int,
    *,
    account: str = "acc-burst",
    start: int = 0,
    step_seconds: int = 1,
) -> list[TransferIn]:
    """`count` debits from one account spread `step_seconds` apart."""
    return [
        _transfer(
            f"burst-{i:03d}",
            debit=account,
            credit="acc-sink",
            amount_minor=100_000,
            timestamp=_at(start + i * step_seconds),
        )
        for i in range(count)
    ]


def _in_band(
    count: int,
    *,
    account: str = "acc-smurf",
    base: dt.datetime = DAY_D_1000,
    prefix: str = "smurf",
    amounts: tuple[int, ...] | None = None,
) -> list[TransferIn]:
    """`count` in-band (structuring-sized) debits from one account, one day."""
    pool = IN_BAND_AMOUNTS if amounts is None else amounts
    return [
        _transfer(
            f"{prefix}-{i:03d}",
            debit=account,
            credit="acc-sink",
            amount_minor=pool[i % len(pool)],
            timestamp=base + dt.timedelta(seconds=i),
        )
        for i in range(count)
    ]


def _round_batch(
    count: int,
    *,
    account: str = "acc-round",
    base: dt.datetime = DAY_D_1000,
    amount: int = ROUND_MULTIPLE_MINOR,
    prefix: str = "round",
) -> list[TransferIn]:
    """`count` round-amount debits from one account inside one UTC day."""
    return [
        _transfer(
            f"{prefix}-{i:03d}",
            debit=account,
            credit="acc-sink",
            amount_minor=amount,
            timestamp=base + dt.timedelta(seconds=i),
        )
        for i in range(count)
    ]


def _ping_pong(
    cycles: int,
    *,
    debit: str = "acc-alpha",
    credit: str = "acc-beta",
    prefix: str = "pp",
) -> list[TransferIn]:
    """`cycles` alternating A->B / B->A pairs over the whole batch."""
    out: list[TransferIn] = []
    for cycle in range(cycles):
        out.append(
            _transfer(
                f"{prefix}-{cycle}-ab",
                debit=debit,
                credit=credit,
                timestamp=_at(cycle * 10),
            )
        )
        out.append(
            _transfer(
                f"{prefix}-{cycle}-ba",
                debit=credit,
                credit=debit,
                timestamp=_at(cycle * 10 + 5),
            )
        )
    return out


def _dumps(alerts: list[Alert]) -> list[str]:
    """Byte-level serialization used for the determinism assertions."""
    return [alert.model_dump_json() for alert in alerts]


ALL_DETECTORS = [
    velocity_bursts,
    structuring,
    round_amount_spikes,
    ping_pong_loops,
]


def _mixed_batch() -> list[TransferIn]:
    """A batch carrying one planted anomaly of every rule type plus a baseline."""
    batch: list[TransferIn] = []
    # Velocity burst: 11 debits from one account inside one 60s window.
    batch.extend(_velocity_burst(11, account="acc-vel", start=0, step_seconds=1))
    # Structuring ladder: 5 in-band debits on one UTC calendar day.
    batch.extend(_in_band(5, account="acc-struct", base=DAY_D_1000, prefix="ladder"))
    # Round-amount cluster: 6 exact multiples on one UTC calendar day.
    batch.extend(_round_batch(6, account="acc-round", prefix="rnd"))
    # Ping-pong loop: 3 completed cycles between two accounts.
    batch.extend(_ping_pong(3, prefix="lp"))
    # Clean baseline: sparse, non-round, one-way traffic that must stay quiet.
    for i in range(5):
        batch.append(
            _transfer(
                f"clean-{i:03d}",
                debit="acc-clean",
                credit="acc-sink",
                amount_minor=123_457,
                timestamp=_at(3_600 + i * 600),
            )
        )
    return batch


# ---------------------------------------------------------------------------
# velocity_bursts
# ---------------------------------------------------------------------------


def test_velocity_burst_planted_fires_high_severity():
    transfers = _velocity_burst(31)  # 31 debits inside a 60s window
    alerts = velocity_bursts(transfers)

    assert len(alerts) == 1
    alert = alerts[0]
    assert isinstance(alert, Alert)
    assert alert.severity == "high"
    assert alert.reasons[0] == "velocity_burst"
    assert "velocity_burst" in alert.reasons
    assert "account=acc-burst" in alert.reasons
    assert "max_transfers_in_window=31" in alert.reasons
    assert "window_seconds=60" in alert.reasons
    assert "max_transfers=10" in alert.reasons
    # The alert is anchored to the first transfer of the busiest window.
    assert alert.transfer_id == "burst-000"
    assert 0.0 <= alert.risk_score <= 1.0
    # Alerts validate against the pydantic contract.
    assert Alert.model_validate(alert.model_dump()) == alert


@pytest.mark.parametrize(
    ("count", "expected"),
    [
        (11, "low"),  # (max, 2*max]
        (20, "low"),
        (21, "medium"),  # (2*max, 3*max]
        (30, "medium"),
        (31, "high"),  # above 3*max
        (40, "high"),
    ],
)
def test_velocity_burst_severity_bands(count, expected):
    alerts = velocity_bursts(_velocity_burst(count))
    assert len(alerts) == 1
    assert alerts[0].severity == expected


def test_velocity_burst_silent_at_exactly_max_transfers():
    transfers = _velocity_burst(10)  # count == max_transfers, not exceeding
    assert velocity_bursts(transfers) == []


def test_velocity_burst_clean_baseline_zero_alerts():
    transfers = _velocity_burst(10, account="acc-clean")
    transfers += [
        _transfer(
            f"sparse-{i:03d}",
            debit="acc-sparse",
            credit="acc-sink",
            amount_minor=100_000,
            timestamp=_at(600 + i * 120),
        )
        for i in range(20)
    ]
    assert velocity_bursts(transfers) == []


def test_velocity_burst_window_is_inclusive_at_upper_edge():
    transfers = _velocity_burst(10, start=0, step_seconds=1)  # t = 0..9
    transfers.append(
        _transfer(
            "edge-at-60",
            debit="acc-burst",
            credit="acc-sink",
            amount_minor=100_000,
            timestamp=_at(60),  # exactly at the window edge -> inside [0, 60]
        )
    )
    alerts = velocity_bursts(transfers)
    assert len(alerts) == 1
    assert alerts[0].severity == "low"
    assert "max_transfers_in_window=11" in alerts[0].reasons


def test_velocity_burst_window_excludes_beyond_window():
    transfers = _velocity_burst(10, start=0, step_seconds=1)  # t = 0..9
    transfers.append(
        _transfer(
            "edge-at-61",
            debit="acc-burst",
            credit="acc-sink",
            amount_minor=100_000,
            timestamp=_at(61),  # outside [0, 60]
        )
    )
    assert velocity_bursts(transfers) == []


def test_velocity_burst_sliding_window_detects_late_cluster():
    # Two later bursts separated so no single 60s window holds > 10.
    transfers = _velocity_burst(6, account="acc-slide", start=0, step_seconds=1)
    transfers += _velocity_burst(
        6, account="acc-slide", start=120, step_seconds=1
    )
    assert velocity_bursts(transfers) == []
    # A second later burst that overlaps the first edge DOES fire.
    transfers = _velocity_burst(6, account="acc-slide", start=0, step_seconds=1)
    transfers += _velocity_burst(
        6, account="acc-slide", start=55, step_seconds=1
    )
    alerts = velocity_bursts(transfers)
    assert len(alerts) == 1
    assert "max_transfers_in_window=12" in alerts[0].reasons


def test_velocity_burst_ignores_credit_side():
    # 40 inbound transfers to one account within 60s, spread over 40 senders.
    transfers = [
        _transfer(
            f"inbound-{i:03d}",
            debit=f"acc-sender-{i:03d}",
            credit="acc-victim",
            amount_minor=100_000,
            timestamp=_at(i),
        )
        for i in range(40)
    ]
    assert velocity_bursts(transfers) == []


def test_velocity_burst_flags_each_account_independently():
    transfers = _velocity_burst(11, account="acc-burst-x")
    transfers += _velocity_burst(11, account="acc-burst-y", start=500)
    alerts = velocity_bursts(transfers)
    assert len(alerts) == 2
    # Same first-transfer id in each account's window, but distinct accounts.
    assert {alert.transfer_id for alert in alerts} == {"burst-000"}
    assert {alert.reasons[1] for alert in alerts} == {
        "account=acc-burst-x",
        "account=acc-burst-y",
    }


def test_velocity_burst_custom_parameters():
    transfers = _velocity_burst(4, account="acc-tiny", step_seconds=1)
    alerts = velocity_bursts(transfers, window_seconds=10, max_transfers=2)
    assert len(alerts) == 1
    assert alerts[0].severity == "low"  # count 4 <= 2*max_transfers (4)
    assert "window_seconds=10" in alerts[0].reasons
    assert "max_transfers=2" in alerts[0].reasons


# ---------------------------------------------------------------------------
# structuring
# ---------------------------------------------------------------------------


def test_structuring_planted_fires_medium_severity():
    transfers = _in_band(5)  # 5 in-band transfers on one UTC day
    alerts = structuring(transfers)

    assert len(alerts) == 1
    alert = alerts[0]
    assert alert.severity == "medium"
    assert alert.reasons[0] == "structuring"
    assert "structuring" in alert.reasons
    assert "account=acc-smurf" in alert.reasons
    assert "in_band_transfers=5" in alert.reasons
    assert "band_minor=950000-999999" in alert.reasons
    expected_day = int(DAY_D_1000.timestamp()) // 86_400
    assert f"utc_day={expected_day}" in alert.reasons
    assert alert.transfer_id == "smurf-000"
    assert 0.0 <= alert.risk_score <= 1.0


@pytest.mark.parametrize(
    ("count", "expected"),
    [
        (3, "low"),
        (4, "low"),
        (5, "medium"),
        (6, "medium"),
        (7, "medium"),
        (8, "high"),
        (12, "high"),
    ],
)
def test_structuring_severity_bands(count, expected):
    alerts = structuring(_in_band(count))
    assert len(alerts) == 1
    assert alerts[0].severity == expected


def test_structuring_below_trigger_count_is_silent():
    assert structuring(_in_band(2)) == []


def test_structuring_clean_baseline_zero_alerts():
    transfers = _in_band(2, account="acc-clean", prefix="clean-in")
    # At exactly the reporting threshold -> outside the half-open band.
    transfers += [
        _transfer(
            f"clean-thr-{i}",
            debit="acc-clean",
            credit="acc-sink",
            amount_minor=REPORTING_THRESHOLD_MINOR,
            timestamp=DAY_D_1000 + dt.timedelta(seconds=i),
        )
        for i in range(3)
    ]
    # Far above the threshold.
    transfers.append(
        _transfer(
            "clean-above",
            debit="acc-clean",
            credit="acc-sink",
            amount_minor=25_000_00,
            timestamp=DAY_D_1000,
        )
    )
    assert structuring(transfers) == []


def test_structuring_band_edges_are_integer_exact():
    base_ts = DAY_D_1000

    def batch(amounts: list[int], account: str = "acc-edge") -> list[TransferIn]:
        return [
            _transfer(
                f"edge-{i:03d}",
                debit=account,
                credit="acc-sink",
                amount_minor=amount,
                timestamp=base_ts + dt.timedelta(seconds=i),
            )
            for i, amount in enumerate(amounts)
        ]

    # Exactly at the lower edge (threshold - band_below) is IN the band.
    low_edge = structuring(batch([IN_BAND_LOW_EDGE] * 3))
    assert len(low_edge) == 1
    assert low_edge[0].severity == "low"

    # One minor unit below the lower edge is OUT of the band.
    assert structuring(batch([IN_BAND_LOW_EDGE - 1] * 3)) == []

    # Exactly at the reporting threshold is OUT (the band is half-open).
    assert structuring(batch([REPORTING_THRESHOLD_MINOR] * 3)) == []

    # One minor unit below the threshold is IN.
    high_edge = structuring(batch([IN_BAND_HIGH_EDGE] * 3))
    assert len(high_edge) == 1

    # Mixed batch: only the in-band transfers count toward the trigger.
    mixed = batch([IN_BAND_LOW_EDGE, IN_BAND_HIGH_EDGE, REPORTING_THRESHOLD_MINOR])
    assert structuring(mixed) == []  # 2 in band < trigger of 3


def test_structuring_utc_day_boundary():
    # Three in-band transfers in the last minute of day D -> one alert.
    eve = _in_band(3, account="acc-eve", base=DAY_EVE, prefix="eve")
    alerts = structuring(eve)
    assert len(alerts) == 1
    assert alerts[0].severity == "low"
    day_d = int(DAY_EVE.timestamp()) // 86_400
    assert f"utc_day={day_d}" in alerts[0].reasons

    # Two transfers at 23:59 UTC plus two just after midnight -> no alert:
    # the calendar-UTC-day grouping is not a sliding window.
    split = _in_band(2, account="acc-split", base=DAY_EVE, prefix="late")
    split += _in_band(
        2,
        account="acc-split",
        base=NEXT_DAY_0001 + dt.timedelta(minutes=1),
        prefix="early",
    )
    assert structuring(split) == []

    # Same four transfers, rebalanced 2/2 -> both days below the trigger.
    # With 3/3 across the boundary, each day fires on its own.
    both_days = _in_band(3, account="acc-both", base=DAY_EVE, prefix="late")
    both_days += _in_band(
        3,
        account="acc-both",
        base=NEXT_DAY_0001 + dt.timedelta(minutes=1),
        prefix="early",
    )
    alerts = structuring(both_days)
    assert len(alerts) == 2
    assert {alert.severity for alert in alerts} == {"low"}
    assert {alert.transfer_id for alert in alerts} == {"late-000", "early-000"}


def test_structuring_counts_accounts_separately():
    transfers = _in_band(2, account="acc-one", prefix="one")
    transfers += _in_band(2, account="acc-two", prefix="two")
    assert structuring(transfers) == []


def test_structuring_custom_threshold_parameters():
    transfers = [
        _transfer(
            f"custom-{i}",
            debit="acc-custom",
            credit="acc-sink",
            amount_minor=250_00,  # 25_000 minor
            timestamp=DAY_D_1000 + dt.timedelta(seconds=i),
        )
        for i in range(3)
    ]
    # Default band [950_000, 1_000_000): 25_000 is out of band.
    assert structuring(transfers) == []
    # Band [25_000, 50_000): 25_000 sits exactly on the lower edge.
    alerts = structuring(
        transfers, reporting_threshold_minor=500_00, band_below_minor=250_00
    )
    assert len(alerts) == 1
    assert alerts[0].severity == "low"
    assert "band_minor=25000-49999" in alerts[0].reasons


# ---------------------------------------------------------------------------
# round_amount_spikes
# ---------------------------------------------------------------------------


def test_round_amount_planted_fires_low_severity():
    transfers = _round_batch(6)  # 6 exact multiples in one account-day
    alerts = round_amount_spikes(transfers)

    assert len(alerts) == 1
    alert = alerts[0]
    assert alert.severity == "low"
    assert alert.reasons[0] == "round_amount"
    assert "round_amount" in alert.reasons
    assert "account=acc-round" in alert.reasons
    assert "round_transfers=6" in alert.reasons
    assert "round_multiple_minor=100000" in alert.reasons
    assert "min_cluster=5" in alert.reasons
    assert alert.transfer_id == "round-000"
    assert 0.0 <= alert.risk_score <= 1.0


@pytest.mark.parametrize(
    ("count", "expected"),
    [
        (5, None),  # exactly min_cluster -> not MORE than min_cluster
        (6, "low"),  # min_cluster..2*min_cluster
        (10, "low"),
        (11, "medium"),  # 2*min_cluster..3*min_cluster
        (15, "medium"),
        (16, "high"),  # above 3*min_cluster
    ],
)
def test_round_amount_severity_bands(count, expected):
    alerts = round_amount_spikes(_round_batch(count))
    if expected is None:
        assert alerts == []
    else:
        assert len(alerts) == 1
        assert alerts[0].severity == expected


def test_round_amount_clean_baseline_zero_alerts():
    transfers = _round_batch(5, account="acc-clean", prefix="clean-round")
    transfers += [
        _transfer(
            f"clean-odd-{i:03d}",
            debit="acc-clean",
            credit="acc-sink",
            amount_minor=100_001 + i * 7,
            timestamp=DAY_D_1000 + dt.timedelta(seconds=i),
        )
        for i in range(10)
    ]
    assert round_amount_spikes(transfers) == []


def test_round_amount_exact_multiple_definition():
    # 2 * multiple is an exact multiple -> round.
    assert len(round_amount_spikes(_round_batch(6, amount=2_000_00))) == 1
    # Half a multiple is not round at all.
    assert round_amount_spikes(_round_batch(6, amount=150_000)) == []
    # One minor unit below a multiple is not round.
    assert round_amount_spikes(_round_batch(6, amount=99_999)) == []
    # A multiple of a smaller unit, tested against a custom multiple.
    small = [
        _transfer(
            f"small-{i}",
            debit="acc-small",
            credit="acc-sink",
            amount_minor=250_00,
            timestamp=DAY_D_1000 + dt.timedelta(seconds=i),
        )
        for i in range(6)
    ]
    assert round_amount_spikes(small, round_multiple_minor=250_00) != []
    assert round_amount_spikes(small, round_multiple_minor=500_00) == []


def test_round_amount_utc_day_boundary():
    # Six multiples on one UTC day fire; the same 3/3 split does not.
    asserts = round_amount_spikes(_round_batch(6, account="acc-eve", prefix="eve"))
    assert len(asserts) == 1

    split = _round_batch(3, account="acc-split", base=DAY_EVE, prefix="late")
    split += _round_batch(
        3, account="acc-split", base=NEXT_DAY_0001, prefix="early"
    )
    assert round_amount_spikes(split) == []


def test_round_amount_rejects_zero_multiple():
    with pytest.raises(ValueError):
        round_amount_spikes(_round_batch(1), round_multiple_minor=0)


# ---------------------------------------------------------------------------
# ping_pong_loops
# ---------------------------------------------------------------------------


def test_ping_pong_planted_fires_low_severity():
    transfers = _ping_pong(3)  # 3 completed cycles
    alerts = ping_pong_loops(transfers)

    assert len(alerts) == 1
    alert = alerts[0]
    assert alert.severity == "low"
    assert alert.reasons[0] == "ping_pong"
    assert "ping_pong" in alert.reasons
    assert "pair=acc-alpha|acc-beta" in alert.reasons
    assert "cycles=3" in alert.reasons
    assert "min_cycles=3" in alert.reasons
    assert "a_to_b=3" in alert.reasons
    assert "b_to_a=3" in alert.reasons
    assert alert.transfer_id == "pp-0-ab"
    assert 0.0 <= alert.risk_score <= 1.0


@pytest.mark.parametrize(
    ("cycles", "expected"),
    [
        (3, "low"),  # == min_cycles
        (4, "medium"),  # min_cycles+1..min_cycles+2
        (5, "medium"),
        (6, "high"),  # above min_cycles+2
        (9, "high"),
    ],
)
def test_ping_pong_severity_bands(cycles, expected):
    alerts = ping_pong_loops(_ping_pong(cycles))
    assert len(alerts) == 1
    assert alerts[0].severity == expected


def test_ping_pong_below_min_cycles_is_silent():
    assert ping_pong_loops(_ping_pong(2)) == []  # min_cycles - 1
    assert ping_pong_loops(_ping_pong(1)) == []


def test_ping_pong_exactly_min_cycles_fires():
    assert len(ping_pong_loops(_ping_pong(3))) == 1


def test_ping_pong_clean_baseline_zero_alerts():
    transfers = [
        _transfer(
            f"oneway-{i:02d}",
            debit="acc-alpha",
            credit="acc-beta",
            timestamp=_at(i),
        )
        for i in range(20)
    ]
    assert ping_pong_loops(transfers) == []


def test_ping_pong_requires_both_directions():
    # 5 A->B but only 2 B->A -> only 2 completed cycles.
    transfers = _ping_pong(2, prefix="mix")
    transfers += [
        _transfer(
            f"extra-ab-{i}",
            debit="acc-alpha",
            credit="acc-beta",
            timestamp=_at(100 + i),
        )
        for i in range(3)
    ]
    assert ping_pong_loops(transfers) == []

    # 5 A->B and 3 B->A -> 3 completed cycles -> fires.
    transfers = _ping_pong(3, prefix="mix")
    transfers += [
        _transfer(
            f"extra-ab-{i}",
            debit="acc-alpha",
            credit="acc-beta",
            timestamp=_at(100 + i),
        )
        for i in range(2)
    ]
    alerts = ping_pong_loops(transfers)
    assert len(alerts) == 1
    assert "cycles=3" in alerts[0].reasons
    assert "a_to_b=5" in alerts[0].reasons
    assert "b_to_a=3" in alerts[0].reasons


def test_ping_pong_ignores_self_transfers():
    transfers = [
        _transfer(f"self-{i:02d}", debit="acc-alpha", credit="acc-alpha", timestamp=_at(i))
        for i in range(10)
    ]
    assert ping_pong_loops(transfers) == []


def test_ping_pong_separates_independent_pairs():
    transfers = _ping_pong(3, debit="acc-alpha", credit="acc-beta", prefix="ab")
    transfers += _ping_pong(3, debit="acc-alpha", credit="acc-gamma", prefix="ac")
    transfers += _ping_pong(3, debit="acc-delta", credit="acc-beta", prefix="db")
    alerts = ping_pong_loops(transfers)
    assert len(alerts) == 3
    assert {alert.transfer_id for alert in alerts} == {"ab-0-ab", "ac-0-ab", "db-0-ab"}
    assert {alert.reasons[1] for alert in alerts} == {
        "pair=acc-alpha|acc-beta",
        "pair=acc-alpha|acc-gamma",
        "pair=acc-beta|acc-delta",
    }


def test_ping_pong_custom_min_cycles():
    assert ping_pong_loops(_ping_pong(2), min_cycles=2)[0].severity == "low"
    assert ping_pong_loops(_ping_pong(1), min_cycles=2) == []


# ---------------------------------------------------------------------------
# determinism, ordering, and shared invariants
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("detector", ALL_DETECTORS, ids=lambda fn: fn.__name__)
def test_empty_input_returns_empty_list(detector):
    assert detector([]) == []


@pytest.mark.parametrize("detector", ALL_DETECTORS, ids=lambda fn: fn.__name__)
def test_single_transfer_is_silent(detector):
    assert detector([_transfer("solo-1")]) == []


@pytest.mark.parametrize("detector", ALL_DETECTORS, ids=lambda fn: fn.__name__)
def test_identical_input_yields_byte_identical_output(detector):
    batch = _mixed_batch()
    first = detector(batch)
    second = detector(batch)
    assert first == second
    assert _dumps(first) == _dumps(second)


@pytest.mark.parametrize("detector", ALL_DETECTORS, ids=lambda fn: fn.__name__)
def test_shuffled_input_order_yields_identical_alerts(detector):
    batch = _mixed_batch()
    baseline = detector(batch)

    shuffled = list(batch)
    random.Random(20261204).shuffle(shuffled)  # locally seeded, hermetic
    result = detector(shuffled)

    assert _dumps(result) == _dumps(baseline)
    assert result == baseline


def test_determinism_across_a_large_mixed_batch():
    batch = _mixed_batch()
    batch += _velocity_burst(21, account="acc-vel-2", start=1_000)
    batch += _in_band(8, account="acc-struct-2", base=DAY_EVE, prefix="ladder2")
    batch += _round_batch(12, account="acc-round-2", prefix="rnd2")
    batch += _ping_pong(5, debit="acc-omega", credit="acc-sigma", prefix="lp2")

    for detector in ALL_DETECTORS:
        assert _dumps(detector(batch)) == _dumps(detector(batch))


def test_risk_score_formula_is_documented_and_bounded():
    # low: severity floor, no overshoot -> 0.30
    low = velocity_bursts(_velocity_burst(11))[0]
    assert low.risk_score == pytest.approx(0.30)
    # medium: severity floor, no overshoot -> 0.60
    medium = velocity_bursts(_velocity_burst(21))[0]
    assert medium.risk_score == pytest.approx(0.60)
    # high: severity floor, no overshoot -> 0.90
    high = velocity_bursts(_velocity_burst(31))[0]
    assert high.risk_score == pytest.approx(0.90)
    # high + 9 steps of overshoot -> 0.99, capped (larger counts stay at 0.99)
    over = velocity_bursts(_velocity_burst(40))[0]
    assert over.risk_score == pytest.approx(0.99)
    assert velocity_bursts(_velocity_burst(60))[0].risk_score == pytest.approx(0.99)
    # Monotone inside a severity band.
    scores = [velocity_bursts(_velocity_burst(n))[0].risk_score for n in (11, 12, 15, 19)]
    assert scores == sorted(scores) and len(set(scores)) == len(scores)
    # Every score is a float strictly inside [0, 1].
    for score in scores + [low.risk_score, high.risk_score, over.risk_score]:
        assert isinstance(score, float)
        assert 0.0 < score < 1.0


def test_money_stays_integer_and_reasons_are_strings():
    alerts = (
        velocity_bursts(_velocity_burst(31))
        + structuring(_in_band(5))
        + round_amount_spikes(_round_batch(6))
        + ping_pong_loops(_ping_pong(3))
    )
    assert len(alerts) == 4
    for alert in alerts:
        assert isinstance(alert.reasons, list)
        assert all(isinstance(reason, str) for reason in alert.reasons)
        assert alert.reasons[0] in {
            "velocity_burst",
            "structuring",
            "round_amount",
            "ping_pong",
        }