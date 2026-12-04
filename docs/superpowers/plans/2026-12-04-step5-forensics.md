# Step 5 Python Anomaly Forensics Service Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development for implementation. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build `services/forensics-py` — a FastAPI service with deterministic rule detectors (velocity bursts, structuring/smurfing below reporting thresholds, round-amount spikes, circular A→B→A ping-pong loops) and a seeded anomaly scorer (scikit-learn `IsolationForest(random_state=42)` with a deterministic numpy/scipy z-score + MAD + IQR fallback when wheels fail), exposing `GET /health`, `POST /analyze/batch`, `POST /analyze/sample`, with a pytest suite proving planted anomalies are caught, normal baselines stay quiet, and results are reproducible across repeated runs.

**Architecture:** Pure-Python FastAPI app (`app/main.py`, `app/detector.py`, `app/schemas.py`) with pydantic schemas. Detectors are pure functions over a transfer list — deterministic, integer-safe (minor units), no I/O, no randomness except explicitly seeded synthetic-sample generation. The ML scorer is optional-but-attempted: the exact detector in use is logged and reported (`isolation_forest_plus_rules` vs `deterministic_fallback_plus_rules`), never silently degraded.

**Tech Stack:** Python 3.13, FastAPI, uvicorn, pydantic v2, numpy/scipy (always available), scikit-learn (attempted; fallback per `FALLBACKS.md`), pytest.

**Spec:** `SPEC.md` (§ "Python Forensics"), `STEPS.md` (Step 5), `FALLBACKS.md` (scikit-learn wheel-failure fallback), `PROGRESS.json`.

## Global Constraints

- NVIDIA-only agent models; no provider edits.
- Deterministic: same input → byte-identical output (seeded RNG only where spec'd: `random_state=42`, sample stream seed 42).
- Integer money: amounts are `i64` minor units; thresholds in minor units; never floats for money math (risk scores may be floats).
- Tests must run offline; no network calls; no cloud credentials.
- Venv at `services/forensics-py/.venv` (gitignored).
- Do not modify the Rust service or any other repo area.
- The detector actually used must be reported honestly in `/health` and analysis metadata.

## Review Focus

- Detectors that fire on anything (no threshold), or that miss the planted anomaly they claim to catch.
- Non-determinism anywhere (unseeded RNG, dict/set ordering leaking into output, timestamps in responses).
- Structuring threshold logic that is off-by-one or uses floats on money.
- IsolationForest used without the documented seed, or fallback silently substituted without being reported.
- Tests asserting nothing, or depending on order/parallelism.
- Floats in ledger arithmetic; money represented as float anywhere.
- `/analyze/sample` generating a stream whose anomalies are not actually detectable by the detectors (planted anomalies must be real).

---

### Task 1: Service Skeleton, Health, and Schemas

**Files:**
- Create the full directory tree (none of it exists yet): `services/forensics-py/`, `services/forensics-py/app/`, `services/forensics-py/tests/`
- Create: `services/forensics-py/app/__init__.py`, `services/forensics-py/app/schemas.py`, `services/forensics-py/app/main.py`
- Create: `services/forensics-py/requirements.txt` (seed with known-good versions for Python 3.13: fastapi, uvicorn[standard], pydantic>=2, numpy, scipy, pytest, httpx; scikit-learn attempted at runtime per FALLBACKS)
- Create: `services/forensics-py/tests/__init__.py`, `services/forensics-py/tests/conftest.py`
- Test: `services/forensics-py/tests/test_schemas.py`

**Interfaces:**
- Produces: pydantic v2 models:
  - `TransferIn { transfer_id: str, debit_account_id: str, credit_account_id: str, amount_minor: Annotated[int, Field(gt=0, le=2**63-1)], currency: str = "USD", timestamp: datetime }` (`timestamp` is a `datetime` so pydantic parses/validates ISO-8601 automatically; detectors convert to epoch seconds via `.timestamp()`)
  - `Alert { transfer_id: str, risk_score: float, severity: Literal["low","medium","high"], reasons: list[str] }`
  - `AnalysisResponse { summary: dict, alerts: list[Alert], detector: str, seed: int }` (the honest detector name + seed 42, per the plan — SPEC.md's hardcoded `isolation_forest_plus_rules` in `/health` is outdated)
- FastAPI app with `GET /health` → `{"status":"ok","detector":<current>,"seed":42}`, `CORSMiddleware(allow_origins=os.environ.get("ALLOWED_ORIGINS","*").split(","), allow_methods=["*"], allow_headers=["*"])` (dev-permissive, env-configurable for the Step 6 web console).

- [ ] **Step 1: Write failing tests** for schema validation (amount_minor rejects float/negative, timestamp parses ISO-8601, required fields) and `/health` contract (status ok, detector string one of the two honest values, seed == 42).
- [ ] **Step 2: Verify RED** (`.venv\Scripts\python -m pytest tests/test_schemas.py`).
- [ ] **Step 3: Implement** schemas + minimal app + health.
- [ ] **Step 4: Gates**: pytest green; `uvicorn` boots and `/health` answers (TestClient, no network).

### Task 2: Deterministic Rule Detectors

**Files:**
- Create: `services/forensics-py/app/detector.py`
- Test: `services/forensics-py/tests/test_rules.py`

**Interfaces:**
- Consumes: Task 1 schemas.
- Produces: pure functions, each returning `list[Alert]` for the subset it owns. **Exact semantics (validator-mandated; these definitions are the contract the tests assert):**

  1. `velocity_bursts(transfers, window_seconds=60, max_transfers=10)`
     - Account scope: **`debit_account_id` only** (outbound/sender activity; credits are not counted).
     - Window: **sliding**, epoch-second granularity, inclusive `[t, t+window_seconds]` (sort each account's outbound transfers by epoch second, two-pointer scan).
     - Alert: one per debit account whose max in-window count **exceeds** `max_transfers`.
     - Severity: `low` if count in `(max_transfers, 2*max_transfers]`, `medium` in `(2*max_transfers, 3*max_transfers]`, `high` above that.
  2. `structuring(transfers, reporting_threshold_minor=10_000_00, band_below_minor=500_00)`
     - Account scope: **`debit_account_id` only**.
     - Band: `reporting_threshold_minor - band_below_minor <= amount_minor < reporting_threshold_minor` (integer comparisons only; never floats).
     - Day window: **calendar day UTC** (`floor(epoch / 86400)`), counting transfers in-band per account per day.
     - Minimum count to trigger: **3** in-band transfers in one account-day.
     - Severity: `low` 3–4, `medium` 5–7, `high` >= 8.
  3. `round_amount_spikes(transfers, round_multiple_minor=1_000_00, min_cluster=5)`
     - Account scope: **`debit_account_id` only**; day window: **calendar day UTC**.
     - Round definition: `amount_minor % round_multiple_minor == 0` (exact multiple).
     - Trigger: more than `min_cluster` round transfers per account-day.
     - Severity: `low` `min_cluster..2*min_cluster`, `medium` `2*min_cluster..3*min_cluster`, `high` above.
  4. `ping_pong_loops(transfers, min_cycles=3)`
     - A **cycle** = one A→B plus one B→A (two transfers): alternating `(debit=A, credit=B)`, `(debit=B, credit=A)` pairs over the whole batch (no sliding window).
     - Alert on the unordered pair `{A,B}` when completed cycles >= `min_cycles`.
     - Severity: `low` == `min_cycles`, `medium` `min_cycles+1..min_cycles+2`, `high` above.

  Timestamps: ISO-8601 → epoch seconds as `int` once, up front. Money stays integer everywhere. Severity bands above are the exact contract — tests assert them, not "some severity".

- [ ] **Step 1: Write failing tests** — one planted case per detector (fires with the EXACT expected severity per the bands above, and the expected rule name in ) and one clean baseline (zero alerts); integer thresholds; determinism (same input → identical alerts twice, byte-identical serialization).
- [ ] **Step 2: Verify RED.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Gates**: pytest green.

### Task 3: Seeded ML Scorer with Honest Fallback

**Files:**
- Create: `services/forensics-py/app/scorer.py`
- Test: `services/forensics-py/tests/test_scorer.py`

**Interfaces:**
- Consumes: Task 1 schemas; numpy/scipy always; scikit-learn attempted.
- Produces: `active_detector() -> str` returning `"isolation_forest_plus_rules"` when scikit-learn imports successfully, else `"deterministic_fallback_plus_rules"` (logged once at import with the exact reason, per FALLBACKS.md); `score(transfers) -> dict[transfer_id, float]`:
  - ML path: `IsolationForest(random_state=42, n_estimators=200)` over a fixed integer feature vector (amount_minor, per-account out/in counts, hour-of-day, round-amount flag), scores min-max normalized to [0,1].
  - Fallback path (FALLBACKS.md's exact wording): per-feature **z-score + MAD** with **robust PCA via `scipy.linalg.svd`** and **IQR outlier masking** — reconstruction error of the robustly-scaled features, min-max normalized to [0,1].
  - Scores in [0,1]; identical input → identical scores; money stays integer (features are derived, never mutated).
  - Test-selectable: the fallback path is explicitly selectable in tests via an injected import-failure hook (documented in the module), so both paths are covered, not just the available one.

- [ ] **Step 1: Write failing tests** — determinism (same batch → identical scores twice), range [0,1], fallback path explicitly selectable in test (force-import-error simulation), and that the reported detector name matches the implementation actually used.
- [ ] **Step 2: Verify RED.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Gates**: pytest green under BOTH paths (skip-if-unavailable must not mask a broken default path — parametrize both).

### Task 4: `/analyze/batch` and `/analyze/sample` Endpoints

**Files:**
- Modify: `services/forensics-py/app/main.py`
- Test: `services/forensics-py/tests/test_api.py`

**Interfaces:**
- Produces:
  - `POST /analyze/batch` — pydantic-validated transfers → merged rule + ML alerts → `AnalysisResponse` with `summary { total, flagged, by_severity, by_rule }`; alerts sorted deterministically (severity rank, then risk_score desc, then transfer_id); duplicate reasons merged per transfer.
  - `POST /analyze/sample` — deterministic synthetic stream (seed 42): a normal baseline (integer amounts, plausible accounts) plus PLANTED anomalies of each rule type (a velocity burst cluster, a structuring ladder just under the threshold, round-amount cluster, a ping-pong cycle). Returns the same `AnalysisResponse`; `n_transfers` query param (default 200, bounds-checked).

- [ ] **Step 1: Write failing tests** — batch: empty list (valid, zero alerts), single transfer (no false alerts), planted anomaly batch (fires), schema violations → 422; sample: deterministic (two calls → identical alerts), planted anomalies of all four types present in the stream are flagged, no crashes at n=0/1/max.
- [ ] **Step 2: Verify RED.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Gates**: pytest green.

### Task 5: False-Positive Bounds, Reproducibility, and Full Suite

**Files:**
- Create: `services/forensics-py/tests/test_forensics.py`
- Test: `services/forensics-py/tests/test_forensics.py`

**Interfaces:**
- Produces: the acceptance suite — (a) planted anomalies: each of the four types detected in the sample stream with the expected rule name; (b) **false-positive bounds (quantified)**: a large clean synthetic baseline (seed 42, >= 1,000 transfers) produces **ZERO medium/high alerts and ≤ 5 low-severity alerts per 1,000 clean transfers (0.5% rate)** — an asserted number, not "few"; (c) determinism: full pipeline run twice (and with shuffled input order) → identical alert sets; (d) schema validation: every alert validates against `Alert`, the response against `AnalysisResponse`, and `amount_minor`/`timestamp` validation rejects non-positive/non-ISO inputs (422 at the API layer, ValidationError at the schema layer).

- [ ] **Step 1: Write failing tests** (the acceptance suite above; clean-baseline false-positive rate asserted as an explicit number, not "few").
- [ ] **Step 2: Verify RED.**
- [ ] **Step 3: Fix implementation** until green (no test weakening — if a planted anomaly is missed or a clean baseline fires, the DETECTOR is wrong, not the test).
- [ ] **Step 4: Gates**: `.venv\Scripts\python -m pytest -v` — 100% pass.

### Task 6: Runtime Files, Smoke Run, and Pinning

**Files:**
- Create: `services/forensics-py/app/__main__.py` (uvicorn entry, port from `FORENSICS_PORT` default 8000)
- Create: `services/forensics-py/Dockerfile` — `ENV PORT=8000`, `EXPOSE 8000`, `CMD uvicorn app.main:app --host 0.0.0.0 --port ${PORT:-8000}` so Hugging Face Spaces (PORT=7860) and Render both work without edits (SPEC §5)
- Create: `services/forensics-py/README.md` (run instructions, detector reporting, fallback behavior)
- Modify: `services/forensics-py/requirements.txt` (pinned versions actually resolved in the venv — record the exact scikit-learn outcome)
- Test: smoke script `services/forensics-py/tests/test_smoke_live.py` (spawns uvicorn on an ephemeral port, curls `/health` + `/analyze/sample`, asserts contracts, kills the server; skipped if uvicorn missing)

- [ ] **Step 1: Write failing smoke test.**
- [ ] **Step 2: Verify RED.**
- [ ] **Step 3: Implement** runtime files; run the REAL smoke: `uvicorn app.main:app --port 8000` + real HTTP calls; record the actual detector name reported.
- [ ] **Step 4: Gates**: full pytest green + live smoke green; PROGRESS updated by the orchestrator afterwards.

## Approved Parallel Execution Batches

### Batch 1 (sequential gate)
- `coder` — Task 1 (skeleton, health, schemas)

### Batch 2 (after Task 1)
- `coder` — Task 2 (rule detectors; depends on schemas only)
- `coder` — Task 3 (scorer; depends on schemas only — file-disjoint from Task 2)

### Batch 3 (after Batch 2)
- `coder` — Task 4 (endpoints; depends on detector + scorer APIs)

### Batch 4 (after Task 4)
- `coder` — Task 5 (acceptance suite; may require detector fixes)

### Batch 5 (after Task 5)
- `coder` — Task 6 (runtime files, smoke, pinning)

Single-folder-first applies: parallel batches use isolated worktrees (file-disjoint: `detector.py` vs `scorer.py`); everything else runs in the single folder.