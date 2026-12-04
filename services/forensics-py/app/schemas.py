"""Pydantic v2 schemas for the forensics service (Step 5, Task 1).

Contract notes:
- Money is integer minor units (i64). `amount_minor` must be > 0 and
  <= 2**63 - 1 — never a float, never zero or negative.
- `timestamp` is a `datetime`: pydantic v2 parses/validates ISO-8601 strings
  (with or without timezone) and datetime objects automatically. Detectors
  convert to epoch seconds via `.timestamp()` once, up front.
"""

from __future__ import annotations

from datetime import datetime
from typing import Annotated, Literal

from pydantic import BaseModel, Field

# i64 minor-unit ceiling for money amounts.
I64_MAX = 2**63 - 1


class TransferIn(BaseModel):
    """One ledger transfer submitted for forensic analysis."""

    transfer_id: str
    debit_account_id: str
    credit_account_id: str
    amount_minor: Annotated[int, Field(gt=0, le=I64_MAX)]
    currency: str = "USD"
    timestamp: datetime


class Alert(BaseModel):
    """One flagged transfer with the rules that fired and its risk score."""

    transfer_id: str
    risk_score: float
    severity: Literal["low", "medium", "high"]
    reasons: list[str]


class AnalysisResponse(BaseModel):
    """Forensic analysis result: honest detector name + seed + alerts."""

    summary: dict
    alerts: list[Alert]
    detector: str
    seed: int