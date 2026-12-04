"""Package entry point: `python -m app` runs uvicorn.

The listen port comes from `FORENSICS_PORT` (default 8000). The Dockerfile
CMD forwards the platform `PORT` (HF Spaces sets 7860, Render sets its own)
straight to uvicorn, so the same image deploys to both without edits
(SPEC §5; FALLBACKS.md: parameterize all ports via env).
"""
from __future__ import annotations

import os

import uvicorn

FORENSICS_PORT_DEFAULT = 8000


def main() -> None:
    port = int(os.environ.get("FORENSICS_PORT", str(FORENSICS_PORT_DEFAULT)))
    uvicorn.run("app.main:app", host="0.0.0.0", port=port)


if __name__ == "__main__":
    main()
