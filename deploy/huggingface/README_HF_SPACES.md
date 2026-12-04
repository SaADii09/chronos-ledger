# ChronosLedger Forensics on Hugging Face Spaces
# Deploy the Python forensics service as a HF Space (free tier).
# This guide complements the existing services/forensics-py/Dockerfile,
# which already honors PORT=7860 for HF Spaces.

## Overview
The forensics FastAPI service (`app/main.py`) listens on `PORT` env var.
- Render sets its own `$PORT` at runtime.
- Hugging Face Spaces sets `PORT=7860`.
- The same Docker image deploys to both without edits (see Dockerfile
  `CMD uvicorn app.main:app --host 0.0.0.0 --port ${PORT:-8000}`).

## Deploy Steps
1. **Build the Docker image** (or use the existing one):
   ```bash
   docker build -t chronos-ledger-forensics ./services/forensics-py
   ```

2. **Push to Hub Container Registry**:
   ```bash
   docker tag chronos-ledger-forensics your-username/chronos-ledger-forensics:latest
   docker push your-username/chronos-ledger-forensics:latest
   ```

3. **Create a new HF Space**:
   - Go to https://huggingface.co/new-space
   - Choose a name and click "Create space".
   - Select "Docker" as the space type.

4. **Configure the Space**:
   In the Space Settings → Settings, add the environment variable:
   ```
   PORT=7860
   ```
   This is the HF Spaces default; the Dockerfile CMD forwards it to uvicorn.

   Alternatively, you can set it via the Space's `space.cfg`:
   ```
   [app]
   port = 7860
   ```

5. **The service will be available at**:
   `https://your-space-name.hf.space`

   The `/health` endpoint returns:
   ```json
   {"status": "ok", "detector": "deterministic_fallback_plus_rules", "seed": 42}
   ```

   The analysis endpoints:
   - `POST /analyze/sample` — deterministic synthetic stream (seed 42)
   - `POST /analyze/batch` — analyze a batch of transfers

## Honest Cold-Start Behavior
- HF Spaces free tier puts the container to sleep after ~30 minutes of inactivity.
- On the first request after wake-up, there is a **30–50 second cold start** while the container initializes and uvicorn starts serving.
- The web console (`apps/web`) implements a non-blocking health-ping retry with exponential backoff and shows a status pill:
  `"Warming up free-tier service..."` while the backend is not yet healthy.
- After the backend is healthy, the banner clears and the forensics panel operates normally.
- This warm-up banner is the mitigation documented in FALLBACKS.md line 14.

## Notes
- The forensics service does **not** require a WAL; it is a read-only analysis API.
- No database or persistence is needed for the basic forensics service.
- If you need persistent storage (e.g., for uploaded datasets), mount an HF Space storage volume or use an external bucket.
- The `FORENSICS_PORT` env var (default 8000) is used by `python -m app` locally; HF Spaces overrides it via the `PORT` env var that the Dockerfile already honors.