/**
 * Global setup for the ChronosLedger Playwright E2E suite.
 *
 * Verifies that both backend services are reachable and healthy before any
 * test runs. Uses Node's built-in fetch (Node 26). Throws with the real
 * HTTP status and response body if either service is not healthy, so the
 * suite fails fast with a diagnostic instead of obscure connection errors.
 */

async function checkHealth(url: string): Promise<void> {
  let res: Response;
  try {
    res = await fetch(url);
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    throw new Error(`Global setup: ${url} unreachable: ${message}`);
  }
  if (!res.ok) {
    const body = await res.text().catch(() => '<unreadable body>');
    throw new Error(
      `Global setup: ${url} returned ${res.status} ${res.statusText}: ${body}`,
    );
  }
}

export default async function globalSetup(): Promise<void> {
  await checkHealth('http://127.0.0.1:8180/health');
  await checkHealth('http://127.0.0.1:8181/health');
}
