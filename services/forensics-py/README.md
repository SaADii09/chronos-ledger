# ChronosLedger — Python Anomaly Forensics Service (Step 5)

Pure-Python FastAPI service with deterministic rule detectors (velocity
bursts, structuring/smurfing, round-amount spikes, ping-pong loops) and a
seeded anomaly scorer (scikit-learn `IsolationForest(random_state=42)` with a
deterministic numpy/scipy fallback), exposing `GET /health`,
`POST /analyze/batch` and `POST /analyze/sample`.

## Run locally

```powershell
cd services/forensics-py

# create the venv once (already done in this checkout)
.\.venv\Scripts\python -m venv .venv
.\.venv\Scripts\python -m pip install -r requirements.txt

# run the service (port from FORENSICS_PORT, default 8000)
.\.venv\Scripts\python -m uvicorn app.main:app --host 0.0.0.0 --port 8000

# equivalent package entry point
$env:FORENSICS_PORT=8000; .\.venv\Scripts\python -m app
```

Then open `http://127.0.0.1:8000/health` or POST to `http://127.0.0.1:8000/analyze/sample?n_transfers=200`.

## Detector contract — honest reporting, never silent degradation

`GET /health` returns:

```json
{
  "status": "ok",
  "detector": "<active detector name>",
  "seed": 42
}
```

`detector` is one of:

- `isolation_forest_plus_rules` — scikit-learn imported and
  `IsolationForest(random_state=42, n_estimators=200)` scores the batch.
- `deterministic_fallback_plus_rules` — scikit-learn unavailable; the
  documented fallback (pure numpy + scipy: per-feature z-score + MAD,
  IQR outlier masking, robust PCA via `scipy.linalg.svd`, reconstruction
  error, min-max normalized to [0, 1]) scores the batch.

On this machine scikit-learn has no prebuilt wheel for Python 3.13 (the
wheel build fails — see FALLBACKS.md), so the active detector is
`deterministic_fallback_plus_rules`. The exact import outcome is logged once
at service startup (`app.scorer.detector_reason()` exposes it), and analysis
responses echo the same name under `detector`. Nothing is silently degraded.

## Endpoints

| Endpoint | Method | Body / Query | Returns |
|---|---|---|---|
| `/health` | GET | — | `{"status","detector","seed"}` |
| `/analyze/batch` | POST | `{"transfers": [TransferIn, ...]}` | `AnalysisResponse` |
| `/analyze/sample` | POST | `?n_transfers=200` (0..5000) | `AnalysisResponse` (seed-42 synthetic stream with planted anomalies of all four rules) |

`TransferIn`: `transfer_id`, `debit_account_id`, `credit_account_id`,
`amount_minor` (int minor units, > 0), `currency` (default USD),
`timestamp` (ISO-8601). Invalid payloads are rejected with HTTP 422.

## Fallback behavior

Per FALLBACKS.md: scikit-learn is optional and attempted at runtime. When its
wheel cannot be imported, the scorer uses the deterministic
numpy/scipy z-score + MAD + robust-PCA/IQR anomaly detector with zero
C-extension build failure, and reports which detector is active. To force the
ML path on a machine with a working wheel:

```powershell
.\.venv\Scripts\python -m pip install scikit-learn
```

scikit-learn is intentionally not listed in `requirements.txt`.

## Docker / Hugging Face Spaces / Render

```powershell
docker build -t chronos-ledger-forensics services/forensics-py
docker run -p 8000:8000 chronos-ledger-forensics        # local: PORT=8000 (Dockerfile ENV default)
docker run -p 7860:7860 -e PORT=7860 chronos-ledger-forensics  # HF Spaces: PORT=7860
```

The Dockerfile (`ENV PORT=8000`, `EXPOSE 8000`,
`CMD uvicorn app.main:app --host 0.0.0.0 --port ${PORT:-8000}`) honors a
runtime `PORT` override, so Hugging Face Spaces (injects `PORT=7860`) and
Render (injects its own `PORT`) both work without edits. Base image:
`python:3.13-slim`, matching the development venv (Python 3.13).

```powershell
.\.venv\Scripts\python -m pytest -q
```

## Tests

```powershell
.\.venv\Scripts\python -m pytest -q            # whole suite: 189 passed + 7 skipped
.\.venv\Scripts\python -m pytest tests/test_smoke_live.py -v   # live uvicorn smoke test
```

The 7 skips are the scikit-learn ML-path tests, absent by design per
FALLBACKS.md.
