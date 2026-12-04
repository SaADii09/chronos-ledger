"""Shared pytest fixtures for the forensics test suite.

No network calls, no clock dependence: every fixture is deterministic so the
whole suite runs offline and byte-identically across machines.
"""

from __future__ import annotations

import pytest
from fastapi.testclient import TestClient

from app.main import app


@pytest.fixture(scope="session")
def client() -> TestClient:
    """FastAPI TestClient hitting the real ASGI app in-process (no network)."""
    return TestClient(app)


@pytest.fixture()
def sample_transfer_dict() -> dict:
    """A minimal valid TransferIn payload as a plain dict."""
    return {
        "transfer_id": "t-000001",
        "debit_account_id": "acc-alice",
        "credit_account_id": "acc-bob",
        "amount_minor": 25_000,
        "currency": "USD",
        "timestamp": "2026-12-04T12:00:00Z",
    }