"""FastAPI application for the ChronosLedger anomaly forensics service.

Step 5, Task 1: `/health` contract + CORS. `/analyze/*` endpoints land in
Task 4 (they depend on Task 2 detectors and Task 3 scorer).

Detector reporting is honest: `/health` reports the detector actually in use.
Until Task 3's `app.scorer.active_detector()` exists, this endpoint imports it
lazily and falls back to the documented placeholder ``"pending"`` so the
service boots and answers `/health` before Task 3 lands (never fabricates a
detector name). Task 4 replaces this lazy import with the real call when
building analysis metadata.
"""

from __future__ import annotations

import os

from fastapi import FastAPI
from fastapi.middleware.cors import CORSMiddleware

SEED = 42

# Interim honest placeholder: Task 3 delivers app.scorer.active_detector()
# returning "isolation_forest_plus_rules" or "deterministic_fallback_plus_rules".
_DETECTOR_PENDING = "pending"


def current_detector() -> str:
    """Honest name of the detector currently in use.

    Task 4 will call `app.scorer.active_detector()` directly. Until then the
    scorer module may not exist; the lazy import plus fallback guarantees
    `/health` never crashes before Task 3 lands.
    """
    try:
        from app.scorer import active_detector  # Task 3 (lazy on purpose)
    except Exception:
        return _DETECTOR_PENDING
    return active_detector()


app = FastAPI(title="ChronosLedger Anomaly Forensics", version="0.1.0")

app.add_middleware(
    CORSMiddleware,
    allow_origins=os.environ.get("ALLOWED_ORIGINS", "*").split(","),
    allow_methods=["*"],
    allow_headers=["*"],
)


@app.get("/health")
def health() -> dict:
    return {"status": "ok", "detector": current_detector(), "seed": SEED}