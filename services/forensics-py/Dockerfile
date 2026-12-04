# ChronosLedger Python anomaly forensics service — Step 5 runtime image.
#
# Honors the platform `PORT` at runtime (HF Spaces sets 7860, Render sets its
# own), so the same image deploys to both without edits (SPEC §5):
#   docker run -p 7860:7860 -e PORT=7860 chronos-ledger-forensics
FROM python:3.13-slim

ENV PORT=8000 \
    PYTHONDONTWRITEBYTECODE=1 \
    PYTHONUNBUFFERED=1

WORKDIR /app

# scikit-learn is intentionally NOT a dependency (FALLBACKS.md: its wheel
# build fails on Python 3.13+). The scorer attempts it at runtime and falls
# back to the deterministic numpy + scipy z-score + MAD + robust-PCA/IQR
# detector, reporting which one is active. Pin the versions resolved in the
# development venv (see requirements.txt).
COPY requirements.txt .
RUN pip install --no-cache-dir --upgrade pip && \
    pip install --no-cache-dir -r requirements.txt

COPY app ./app

EXPOSE 8000

# Shell form so ${PORT:-8000} is expanded by /bin/sh at container start,
# honoring a runtime PORT override (HF Spaces / Render) while defaulting to 8000.
CMD uvicorn app.main:app --host 0.0.0.0 --port ${PORT:-8000}
