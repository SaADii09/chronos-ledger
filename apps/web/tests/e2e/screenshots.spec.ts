import { test, expect } from '@playwright/test';
import fs from 'fs';
import path from 'path';

// Resolved from the apps/web cwd: apps/web -> repo root -> docs/screenshots
const SCREENSHOT_DIR = path.join(process.cwd(), '..', '..', 'docs', 'screenshots');

async function waitForHealthyBackends(): Promise<void> {
  for (const url of [
    'http://127.0.0.1:8180/health',
    'http://127.0.0.1:8181/health',
  ]) {
    const res = await fetch(url);
    if (!res.ok) {
      const body = await res.text().catch(() => '<unreadable body>');
      throw new Error(
        `waitForHealthyBackends: ${url} returned ${res.status} ${res.statusText}: ${body}`,
      );
    }
  }
}

function shot(name: string): string {
  return path.join(SCREENSHOT_DIR, name);
}

test.describe('screenshots', () => {
  test.beforeAll(() => {
    fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
  });

  test('01-home — healthy console home, all four panels visible, banner online', async ({
    page,
  }) => {
    await waitForHealthyBackends();
    await page.goto('/');
    await expect(page.getByTestId('health-banner')).toBeVisible();
    await expect(page.getByTestId('health-status-ledger')).toHaveAttribute(
      'data-state',
      'online',
    );
    await expect(page.getByTestId('health-status-forensics')).toHaveAttribute(
      'data-state',
      'online',
    );
    await expect(page.getByTestId('health-banner')).toHaveAttribute(
      'data-health-ledger',
      'online',
    );
    await expect(page.getByTestId('health-banner')).toHaveAttribute(
      'data-health-forensics',
      'online',
    );
    await expect(page.locator('#ledger')).toBeVisible();
    await expect(page.locator('#wal')).toBeVisible();
    await expect(page.locator('#benchmarks')).toBeVisible();
    await expect(page.locator('#forensics')).toBeVisible();
    await page.screenshot({ path: shot('01-home.png'), fullPage: true });
  });

  test(
    '02-coldstart — warm-up banner state (route-abort simulation, screenshot only)',
    async ({ page }) => {
      await waitForHealthyBackends();
      // Block both /health routes before navigating so the banner stays in warm-up.
      await page.route('**/health', (route) => route.abort());
      await page.goto('/');
      await expect(page.getByTestId('health-banner')).toBeVisible();
      await expect(
        page.getByRole('heading', { name: /Warming up/ }),
      ).toBeVisible();
      // The route-abort makes the hook's FIRST poll fail immediately, so the
      // deterministic state is "offline" (measured: the locator resolves to
      // data-state="offline"). "checking" is only the sub-millisecond
      // pre-response render and is not assertable.
      await expect(page.getByTestId('health-status-ledger')).toHaveAttribute(
        'data-state',
        'offline',
      );
      await page.screenshot({ path: shot('02-coldstart.png'), fullPage: true });
      // Restore health probing and re-navigate so this context ends healthy.
      await page.unroute('**/health');
      await page.goto('/');
      await expect(page.getByTestId('health-status-ledger')).toHaveAttribute(
        'data-state',
        'online',
      );
    },
  );

  test('03-ledger — live ledger panel with shot-prefixed accounts', async ({
    page,
  }) => {
    await waitForHealthyBackends();
    await page.goto('/');

    const create = async (
      id: string,
      kind: 'USER' | 'ISSUANCE',
      balance: number,
    ): Promise<void> => {
      await page.getByTestId('account-form').getByLabel('Account ID').fill(id);
      await page.getByTestId('account-form').getByLabel('Kind').selectOption(kind);
      await page
        .getByTestId('account-form')
        .getByLabel('Initial balance (minor units, optional)')
        .fill(String(balance));
      await page.getByTestId('account-form').getByRole('button', { name: 'Create account' }).click();
    };

    await create('shot-alice', 'USER', 10000);
    await create('shot-bob', 'USER', 0);
    await create('shot-issuance', 'ISSUANCE', -10000);

    await expect(page.getByTestId('account-table').locator('text=shot-alice')).toBeVisible();
    await expect(page.getByTestId('account-table').locator('text=shot-bob')).toBeVisible();
    await expect(page.getByTestId('account-table').locator('text=shot-issuance')).toBeVisible();
    await expect(page.getByTestId('invariant-badge')).toHaveText('OK');
    await page.screenshot({ path: shot('03-ledger.png'), fullPage: true });
  });

  test('04-transfer — transfer receipt state with 64-hex transfer_id', async ({
    page,
  }) => {
    await waitForHealthyBackends();
    await page.goto('/');

    const form = page.getByTestId('transfer-form');
    await form.getByLabel('Debit account ID').fill('shot-alice');
    await form.getByLabel('Credit account ID').fill('shot-bob');
    await form.getByLabel('Amount (minor units)').fill('2500');
    await form.getByLabel('Idempotency key (8–128 chars, in body)').fill('shot-transfer-0001');
    await form.getByRole('button', { name: 'Submit transfer' }).click();

    await expect(form).toContainText(/[0-9a-f]{64}/);
    await page.screenshot({ path: shot('04-transfer.png'), fullPage: true });
  });

  test('05-chaos — all four chaos-vector verdicts carry data-status-code', async ({
    page,
  }) => {
    await waitForHealthyBackends();
    await page.goto('/');

    await page
      .getByTestId('chaos-trigger')
      .getByRole('button', { name: 'Run chaos sequence' })
      .click();

    await expect(page.getByTestId('chaos-result-duplicate')).toHaveAttribute(
      'data-status-code',
      '200',
    );
    await expect(page.getByTestId('chaos-result-conflict')).toHaveAttribute(
      'data-status-code',
      '409',
    );
    await expect(page.getByTestId('chaos-result-self')).toHaveAttribute(
      'data-status-code',
      '400',
    );
    await expect(page.getByTestId('chaos-result-funds')).toHaveAttribute(
      'data-status-code',
      '409',
    );
    await page.screenshot({ path: shot('05-chaos.png'), fullPage: true });
  });

  test('06-replay — WAL replay verdict SHADOW == LIVE', async ({ page }) => {
    await waitForHealthyBackends();
    await page.goto('/');

    await page.getByTestId('replay-verify-button').click();
    await expect(page.getByTestId('replay-match')).toContainText('SHADOW == LIVE');
    await page.screenshot({ path: shot('06-replay.png'), fullPage: true });
  });

  test('07-benchmarks — benchmark chart with measured series + reference bands', async ({
    page,
  }) => {
    await waitForHealthyBackends();
    await page.goto('/');

    // The plot SVG carries role="img"; the legend's marker glyphs and the
    // published-band swatches are aria-hidden decorative SVGs inside the same
    // section. Select the plot explicitly — a bare `locator('svg')` resolved to
    // six elements once the legend gained marker shapes, and strict mode
    // rejected the ambiguity. This is a TIGHTER assertion, not a weaker one:
    // it pins the chart plot itself rather than "some svg somewhere".
    await expect(
      page.getByTestId('benchmark-chart').locator('svg[role="img"]'),
    ).toBeVisible();
    await expect(page.getByTestId('benchmark-reference-legend')).toBeVisible();
    await page.screenshot({ path: shot('07-benchmarks.png'), fullPage: true });
  });

  test('08-forensics — forensics planted alerts', async ({ page }) => {
    await waitForHealthyBackends();
    await page.goto('/');

    await page.getByTestId('forensics-sample-button').click();
    await expect(
      page.getByTestId('forensics-alerts-table').locator('tbody tr'),
    ).toHaveCount(5);
    await page.screenshot({ path: shot('08-forensics.png'), fullPage: true });
  });

  test('09-forensics-offline — offline captured-snapshot state', async ({
    page,
  }) => {
    await waitForHealthyBackends();
    await page.goto('/');

    await page.route('**/analyze/**', (route) => route.abort());
    await page.reload();
    await page.getByTestId('forensics-sample-button').click();
    await expect(page.getByText(/OFFLINE — captured snapshot/)).toBeVisible();
    await page.screenshot({ path: shot('09-forensics-offline.png'), fullPage: true });
    await page.unroute('**/analyze/**');
  });
});
