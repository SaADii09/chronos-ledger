"""Deterministic rule detectors for the forensics service (Step 5, Task 2).

Four pure functions over a `list[TransferIn]`, each returning `list[Alert]`:

- `velocity_bursts` — too many debits from one account inside a sliding window.
- `structuring` — many debits just below a reporting threshold in one UTC day.
- `round_amount_spikes` — many exact-round-amount debits in one UTC day.
- `ping_pong_loops` — circular A->B / B->A activity between an account pair.

Determinism contract (identical input -> byte-identical output):

- Every timestamp is converted to integer epoch seconds ONCE, up front
  (`_epoch_seconds`). Naive datetimes (no `tzinfo`) are interpreted as UTC so
  the result never depends on the host timezone. There are no clock reads.
- Money is integer minor units throughout: thresholds, band edges, era
  arithmetic and all counts are `int`. The only float in this module is
  `Alert.risk_score`.
- All grouping containers are iterated in sorted key order, every result list
  is fully ordered by `(transfer_id, severity, risk_score, reasons)`, and the
  count-bearing reason strings make each alert uniquely keyed, so no dict/set
  iteration order, and no input ordering, can leak into the output.

Account scope: the three account-day / window rules look at
`debit_account_id` (outbound sender activity) only; credits are never counted.

Plan defaults (integer minor units; the plan's `10_000_00`-style literals read as
dollars-with-cents, i.e. `10_000_00` == 1_000_000 == $10,000.00):

    structuring  threshold 10_000_00 (1_000_000), band below 500_00 (50_000)
                 -> band [950_000, 1_000_000) == [$9,500.00, $10,000.00)
    round_amount multiple 1_000_00 (100_000) -> exact multiples of $1,000.00
    velocity     60s window, 10 transfers; ping_pong 3 cycles

Risk-score formula (the plan's only permitted float, always in [0, 1]):

    risk_score = round(base(severity) + 0.01 * min(9, count - floor), 6)

    base:   low = 0.30, medium = 0.60, high = 0.90
    floor:  the smallest count that lands in that severity band—

        velocity_bursts  low (max+1), medium (2*max+1), high (3*max+1)
        structuring      low 3,       medium 5,          high 8
        round_amount     low (min_cluster+1), medium (2*min_cluster+1),
                         high (3*min_cluster+1)
        ping_pong_loops  low min_cycles, medium min_cycles+1, high min_cycles+3

so the score rises by 0.01 for every transfer (or cycle) past the floor of its
severity band, is capped at base + 0.09 (0.99 for `high`), and therefore always
lies in [0.30, 0.99] and is strictly monotone with the underlying count inside
a severity band. Because it is derived from integers by a fixed expression, the
float is bit-for-bit reproducible.
"""

from __future__ import annotations

from datetime import timezone

from app.schemas import Alert, TransferIn

SECONDS_PER_DAY = 86_400

# --- risk-score constants (see the module docstring for the formula) --------
_SEVERITY_BASE = {"low": 0.30, "medium": 0.60, "high": 0.90}
_OVERSHOOT_STEP = 0.01
_MAX_OVERSHOOT_STEPS = 9

# --- structuring trigger (validator-pinned contract) ------------------------
STRUCTURING_MIN_TRIGGER = 3
STRUCTURING_MEDIUM_MIN = 5
STRUCTURING_HIGH_MIN = 8


# ---------------------------------------------------------------------------
# internal helpers
# ---------------------------------------------------------------------------


def _epoch_seconds(transfer: TransferIn) -> int:
    """Epoch seconds for a transfer's timestamp, as an int (naive == UTC)."""
    ts = transfer.timestamp
    if ts.tzinfo is None:
        ts = ts.replace(tzinfo=timezone.utc)
    return int(ts.timestamp())


def _utc_day(epoch: int) -> int:
    """Calendar-day index in UTC (`epoch // 86400`)."""
    return epoch // SECONDS_PER_DAY


def _risk_score(severity: str, count: int, severity_floor: int) -> float:
    """Deterministic float in [0.30, 0.99] from severity + count multiple."""
    overshoot = min(_MAX_OVERSHOOT_STEPS, max(0, count - severity_floor))
    score = _SEVERITY_BASE[severity] + _OVERSHOOT_STEP * overshoot
    return round(min(1.0, score), 6)


def _alert(
    transfer_id: str, severity: str, count: int, severity_floor: int, reasons: list[str]
) -> Alert:
    """Build one validated `Alert` for a flagged account / pair / account-day."""
    return Alert(
        transfer_id=transfer_id,
        risk_score=_risk_score(severity, count, severity_floor),
        severity=severity,
        reasons=reasons,
    )


def _alert_sort_key(alert: Alert) -> tuple[str, str, float, tuple[str, ...]]:
    """Total order over alerts: deterministic regardless of input order."""
    return (
        alert.transfer_id,
        alert.severity,
        alert.risk_score,
        tuple(alert.reasons),
    )


def _ordered(alerts: list[Alert]) -> list[Alert]:
    """Sort alerts deterministically and drop exact duplicates."""
    ordered: list[Alert] = []
    for alert in sorted(alerts, key=_alert_sort_key):
        if ordered and _alert_sort_key(alert) == _alert_sort_key(ordered[-1]):
            continue
        ordered.append(alert)
    return ordered


def _entries_by_account(transfers: list[TransferIn]) -> dict[str, list[tuple[int, str]]]:
    """`(epoch, transfer_id)` per `debit_account_id`, each list sorted."""
    grouped: dict[str, list[tuple[int, str]]] = {}
    for transfer in transfers:
        grouped.setdefault(transfer.debit_account_id, []).append(
            (_epoch_seconds(transfer), transfer.transfer_id)
        )
    return {account: sorted(entries) for account, entries in grouped.items()}


def _in_band_by_account_day(
    transfers: list[TransferIn], lower: int, upper: int
) -> dict[tuple[str, int], list[tuple[int, str]]]:
    """`(epoch, transfer_id)` per (account, UTC day) for in-band debits."""
    grouped: dict[tuple[str, int], list[tuple[int, str]]] = {}
    for transfer in transfers:
        if lower <= transfer.amount_minor < upper:
            key = (transfer.debit_account_id, _utc_day(_epoch_seconds(transfer)))
            grouped.setdefault(key, []).append(
                (_epoch_seconds(transfer), transfer.transfer_id)
            )
    return {key: sorted(entries) for key, entries in grouped.items()}


# ---------------------------------------------------------------------------
# rule 1: velocity bursts
# ---------------------------------------------------------------------------


def _velocity_severity(count: int, max_transfers: int) -> str:
    if count <= 2 * max_transfers:
        return "low"
    if count <= 3 * max_transfers:
        return "medium"
    return "high"


def _velocity_floor(severity: str, max_transfers: int) -> int:
    if severity == "low":
        return max_transfers + 1
    if severity == "medium":
        return 2 * max_transfers + 1
    return 3 * max_transfers + 1


def velocity_bursts(
    transfers: list[TransferIn], window_seconds: int = 60, max_transfers: int = 10
) -> list[Alert]:
    """Flag debit accounts exceeding `max_transfers` debits in a sliding window.

    The window is inclusive `[t, t + window_seconds]` at epoch-second
    granularity. Per account, its debits are sorted by `(epoch, transfer_id)`
    and scanned with two pointers, so the reported count is the maximum number
    of debits in any such window.
    """
    if window_seconds < 0:
        raise ValueError("window_seconds must be >= 0")
    if max_transfers < 0:
        raise ValueError("max_transfers must be >= 0")

    grouped = _entries_by_account(transfers)
    alerts: list[Alert] = []
    for account_id in sorted(grouped):
        entries = grouped[account_id]
        # Two-pointer scan for the widest in-window count; ties keep the
        # earliest window (strict `>` on count) so the anchor is deterministic.
        best_count = 0
        best_start = 0
        left = 0
        for right in range(len(entries)):
            while entries[right][0] - entries[left][0] > window_seconds:
                left += 1
            in_window = right - left + 1
            if in_window > best_count:
                best_count = in_window
                best_start = left
        if best_count <= max_transfers:
            continue

        severity = _velocity_severity(best_count, max_transfers)
        first_id = entries[best_start][1]
        reasons = [
            "velocity_burst",
            f"account={account_id}",
            f"max_transfers_in_window={best_count}",
            f"window_seconds={window_seconds}",
            f"max_transfers={max_transfers}",
            f"first_transfer_id={first_id}",
        ]
        alerts.append(
            _alert(first_id, severity, best_count, _velocity_floor(severity, max_transfers), reasons)
        )
    return _ordered(alerts)


# ---------------------------------------------------------------------------
# rule 2: structuring (smurfing just below a reporting threshold)
# ---------------------------------------------------------------------------


def _structuring_severity(count: int) -> str:
    if count < STRUCTURING_MEDIUM_MIN:
        return "low"
    if count < STRUCTURING_HIGH_MIN:
        return "medium"
    return "high"


def _structuring_floor(severity: str) -> int:
    if severity == "low":
        return STRUCTURING_MIN_TRIGGER
    if severity == "medium":
        return STRUCTURING_MEDIUM_MIN
    return STRUCTURING_HIGH_MIN


def structuring(
    transfers: list[TransferIn],
    reporting_threshold_minor: int = 10_000_00,
    band_below_minor: int = 500_00,
) -> list[Alert]:
    """Flag debit accounts with 3+ in-band transfers in one UTC calendar day.

    The band is the half-open integer interval
    `[reporting_threshold_minor - band_below_minor, reporting_threshold_minor)`;
    all comparisons are integer-only. One alert per (account, UTC day).
    """
    lower = reporting_threshold_minor - band_below_minor
    upper = reporting_threshold_minor

    alerts: list[Alert] = []
    buckets = _in_band_by_account_day(transfers, lower, upper)
    for account_id, day in sorted(buckets):
        entries = buckets[(account_id, day)]
        count = len(entries)
        if count < STRUCTURING_MIN_TRIGGER:
            continue

        severity = _structuring_severity(count)
        first_id = entries[0][1]
        reasons = [
            "structuring",
            f"account={account_id}",
            f"in_band_transfers={count}",
            f"utc_day={day}",
            f"band_minor={lower}-{upper - 1}",
            f"reporting_threshold_minor={reporting_threshold_minor}",
            f"first_transfer_id={first_id}",
        ]
        alerts.append(
            _alert(first_id, severity, count, _structuring_floor(severity), reasons)
        )
    return _ordered(alerts)


# ---------------------------------------------------------------------------
# rule 3: round-amount spikes
# ---------------------------------------------------------------------------


def _round_severity(count: int, min_cluster: int) -> str:
    if count <= 2 * min_cluster:
        return "low"
    if count <= 3 * min_cluster:
        return "medium"
    return "high"


def _round_floor(severity: str, min_cluster: int) -> int:
    if severity == "low":
        return min_cluster + 1
    if severity == "medium":
        return 2 * min_cluster + 1
    return 3 * min_cluster + 1


def round_amount_spikes(
    transfers: list[TransferIn], round_multiple_minor: int = 1_000_00, min_cluster: int = 5
) -> list[Alert]:
    """Flag debit accounts with MORE than `min_cluster` exact-round debits.

    "Round" means `amount_minor % round_multiple_minor == 0` (exact multiple,
    integer arithmetic). Grouping is per (account, UTC calendar day); one alert
    per account-day that exceeds `min_cluster`.
    """
    if round_multiple_minor < 1:
        raise ValueError("round_multiple_minor must be >= 1")
    if min_cluster < 0:
        raise ValueError("min_cluster must be >= 0")

    buckets: dict[tuple[str, int], list[tuple[int, str]]] = {}
    for transfer in transfers:
        if transfer.amount_minor % round_multiple_minor != 0:
            continue
        key = (transfer.debit_account_id, _utc_day(_epoch_seconds(transfer)))
        buckets.setdefault(key, []).append(
            (_epoch_seconds(transfer), transfer.transfer_id)
        )
    buckets = {key: sorted(entries) for key, entries in buckets.items()}

    alerts: list[Alert] = []
    for account_id, day in sorted(buckets):
        entries = buckets[(account_id, day)]
        count = len(entries)
        if count <= min_cluster:
            continue

        severity = _round_severity(count, min_cluster)
        first_id = entries[0][1]
        reasons = [
            "round_amount",
            f"account={account_id}",
            f"round_transfers={count}",
            f"utc_day={day}",
            f"round_multiple_minor={round_multiple_minor}",
            f"min_cluster={min_cluster}",
            f"first_transfer_id={first_id}",
        ]
        alerts.append(
            _alert(first_id, severity, count, _round_floor(severity, min_cluster), reasons)
        )
    return _ordered(alerts)


# ---------------------------------------------------------------------------
# rule 4: ping-pong (circular A->B / B->A) loops
# ---------------------------------------------------------------------------


def _ping_pong_severity(cycles: int, min_cycles: int) -> str:
    if cycles <= min_cycles:
        return "low"
    if cycles <= min_cycles + 2:
        return "medium"
    return "high"


def _ping_pong_floor(severity: str, min_cycles: int) -> int:
    if severity == "low":
        return min_cycles
    if severity == "medium":
        return min_cycles + 1
    return min_cycles + 3


def ping_pong_loops(transfers: list[TransferIn], min_cycles: int = 3) -> list[Alert]:
    """Flag unordered account pairs with at least `min_cycles` full cycles.

    A **cycle** is one A->B transfer plus one B->A transfer (two transfers), so
    for the unordered pair `{A, B}` the number of completed cycles is
    `min(count(A->B), count(B->A))` — order-independent over the whole batch,
    with no sliding window. Self-transfers (debit == credit) can never form a
    two-account cycle and are ignored.
    """
    if min_cycles < 1:
        raise ValueError("min_cycles must be >= 1")

    direction_counts: dict[tuple[str, str], dict[tuple[str, str], int]] = {}
    firsts: dict[tuple[str, str], tuple[int, str]] = {}
    for transfer in transfers:
        debit, credit = transfer.debit_account_id, transfer.credit_account_id
        if debit == credit:
            continue
        pair = (debit, credit) if debit < credit else (credit, debit)
        counts = direction_counts.setdefault(pair, {})
        counts[(debit, credit)] = counts.get((debit, credit), 0) + 1
        entry = (_epoch_seconds(transfer), transfer.transfer_id)
        if pair not in firsts or entry < firsts[pair]:
            firsts[pair] = entry

    alerts: list[Alert] = []
    for first, second in sorted(direction_counts):
        counts = direction_counts[(first, second)]
        forward = counts.get((first, second), 0)
        backward = counts.get((second, first), 0)
        cycles = min(forward, backward)
        if cycles < min_cycles:
            continue

        severity = _ping_pong_severity(cycles, min_cycles)
        first_id = firsts[(first, second)][1]
        reasons = [
            "ping_pong",
            f"pair={first}|{second}",
            f"cycles={cycles}",
            f"min_cycles={min_cycles}",
            f"a_to_b={forward}",
            f"b_to_a={backward}",
            f"first_transfer_id={first_id}",
        ]
        alerts.append(
            _alert(
                first_id,
                severity,
                cycles,
                _ping_pong_floor(severity, min_cycles),
                reasons,
            )
        )
    return _ordered(alerts)