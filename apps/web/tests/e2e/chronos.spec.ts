/**
 * ChronosLedger Playwright E2E suite.
 *
 * Asserts REAL service behavior only: no mocks, no stubs, no sleeps.
 * Synchronization is exclusively Playwright auto-retrying `expect`.
 *
 * testid contract: docs/step6-testid-contract.md (pinned, grep-verified).
 * Plan: docs/superpowers/plans/2026-12-04-step7-e2e.md (corrections C1–C10,
 * V1–V6 are binding).
 */

import { test, expect } from '@playwright/test';

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

const HEX64 = /[0-9a-f]{64}/;
// TransferForm renders `JSON.stringify(data, null, 2)` (pretty: a space after
// the colon) while ChaosTrigger renders `JSON.stringify(data)` (compact), so
// the shared helper must match both.
const TRANSFER_ID_JSON = /"transfer_id":\s*"([0-9a-f]{64})"/;

type Page = import('@playwright/test').Page;

/**
 * Waits until both backend health pills report online. The banner mounts in
 * the warm-up section when the backends are still polling, so this covers
 * the full warm-up window (60s budget > the ~47s exhaustion bound).
 */
async function waitForHealthyBackends(page: Page): Promise<void> {
  await expect(page.getByTestId('health-status-ledger')).toHaveAttribute(
    'data-state',
    'online',
    { timeout: 60_000 },
  );
  await expect(page.getByTestId('health-status-forensics')).toHaveAttribute(
    'data-state',
    'online',
    { timeout: 60_000 },
  );
}

/** Opens the dashboard and waits until both backends are online. */
async function openHealthyDashboard(page: Page): Promise<void> {
  await page.goto('/');
  await expect(page.getByTestId('health-banner')).toBeVisible();
  await waitForHealthyBackends(page);
}

/** Fills and submits the account form, then waits for the row to appear. */
async function createAccount(
  page: Page,
  accountId: string,
  kind: 'USER' | 'ISSUANCE',
  balanceMinor: string,
): Promise<void> {
  const form = page.getByTestId('account-form');
  await form.locator('#account-form-account-id').fill(accountId);
  // `kind` is a native <select> — selectOption, not fill.
  await form.locator('#account-form-kind').selectOption(kind);
  await form.locator('#account-form-balance-minor').fill(balanceMinor);
  await form.getByRole('button', { name: 'Create account' }).click();
  await expect(page.getByTestId('account-table')).toContainText(accountId, {
    timeout: 30_000,
  });
}

/** Extracts every JSON transfer_id from a text blob. */
function transferIds(text: string): string[] {
  return [...text.matchAll(new RegExp(TRANSFER_ID_JSON.source, 'g'))].map(
    (m) => m[1] ?? '',
  );
}

// ---------------------------------------------------------------------------
// Test 1 — dashboard renders and both backends report healthy
// ---------------------------------------------------------------------------

test('dashboard renders and both backends report healthy', async ({ page }) => {
  await page.goto('/');
  await expect(page.getByTestId('health-banner')).toBeVisible();
  await waitForHealthyBackends(page);

  for (const anchor of ['#ledger', '#wal', '#benchmarks', '#forensics']) {
    await expect(page.locator(anchor)).toBeVisible();
  }
});

// ---------------------------------------------------------------------------
// Test 2 — create accounts, transfer, balances update, invariant preserved
// ---------------------------------------------------------------------------

test('create accounts, transfer, balances update, invariant preserved', async ({
  page,
}) => {
  await openHealthyDashboard(page);

  // alice +10,000, bob 0, and the offsetting issuance float −10,000 keeps
  // net_sum_minor at 0 (the domain allows negative balances for ISSUANCE).
  await createAccount(page, 'e2e-alice', 'USER', '10000');
  await createAccount(page, 'e2e-bob', 'USER', '0');
  await createAccount(page, 'e2e-issuance', 'ISSUANCE', '-10000');

  const transferForm = page.getByTestId('transfer-form');
  await transferForm.locator('#transfer-form-idempotency-key').fill('e2e-transfer-0001');
  await transferForm.locator('#transfer-form-debit').fill('e2e-alice');
  await transferForm.locator('#transfer-form-credit').fill('e2e-bob');
  await transferForm.locator('#transfer-form-amount').fill('2500');
  // Currency stays at its USD default (native <select>).
  await transferForm.getByRole('button', { name: 'Submit transfer' }).click();

  // The receipt <pre> renders INSIDE the transfer form (correction C3).
  // The receipt <pre> renders only after the POST resolves — wait for it with
  // an auto-retrying expect, then read the text once (this file's pinned rule:
  // synchronization is exclusively Playwright auto-retrying expect).
  await expect(transferForm).toContainText(TRANSFER_ID_JSON, {
    timeout: 30_000,
  });
  const receiptText = await transferForm.textContent();
  const receiptIds = transferIds(receiptText ?? '');
  expect(receiptIds.length).toBe(1);
  expect(receiptIds[0]).toMatch(HEX64);
  expect(receiptText).toMatch(/"idempotent_replay":\s*false/);

  // Balances render via balance_minor.toLocaleString() — comma form (V3).
  const accountTable = page.getByTestId('account-table');
  await expect(accountTable).toContainText('7,500', { timeout: 30_000 });
  await expect(accountTable).toContainText('2,500');

  // The invariant pill reads OK and the ledger net sum is exactly zero (C2).
  await expect(page.getByTestId('invariant-badge')).toContainText('OK');
  await expect(accountTable).toContainText('net_sum_minor=0');
});

// ---------------------------------------------------------------------------
// Test 3 — duplicate idempotency key replays; conflicting payload surfaces 409
// ---------------------------------------------------------------------------

test('duplicate idempotency key replays; conflicting payload surfaces 409', async ({
  page,
}) => {
  await openHealthyDashboard(page);

  // ChaosTrigger has exactly ONE button (correction C1) that runs all four
  // vectors in order (a)→(b)→(c)→(d).
  const chaosSection = page.getByTestId('chaos-trigger');
  await chaosSection.getByRole('button', { name: 'Run chaos sequence' }).click();

  // (a) duplicate: both POSTs (original + replay) report 200 and return the
  // SAME transfer_id; the replay is flagged idempotent_replay:true.
  const dup = page.getByTestId('chaos-result-duplicate');
  await expect(dup).toHaveAttribute('data-status-code', '200', { timeout: 30_000 });
  await expect(dup).toContainText(TRANSFER_ID_JSON, { timeout: 30_000 });
  const dupText = (await dup.textContent()) ?? '';
  const dupIds = transferIds(dupText);
  expect(dupIds.length).toBeGreaterThanOrEqual(2);
  expect(new Set(dupIds).size).toBe(1); // replay returns the SAME transfer_id
  expect(dupText).toMatch(/"idempotent_replay":\s*true/);

  // (b) same key, different payload → 409 IdempotencyConflict.
  const conflict = page.getByTestId('chaos-result-conflict');
  await expect(conflict).toHaveAttribute('data-status-code', '409', { timeout: 30_000 });
  await expect(conflict).toContainText('idempotency conflict', { timeout: 30_000 });

  // (c) self-transfer (debit == credit) → 400.
  await expect(page.getByTestId('chaos-result-self')).toHaveAttribute(
    'data-status-code',
    '400',
    { timeout: 30_000 },
  );

  // (d) over-balance transfer → 409 InsufficientFunds.
  await expect(page.getByTestId('chaos-result-funds')).toHaveAttribute(
    'data-status-code',
    '409',
    { timeout: 30_000 },
  );

  // The chaos seed creates an offsetting ISSUANCE account (−10,000), so the
  // displayed double-entry invariant must still hold after all four vectors.
  await expect(page.getByTestId('invariant-badge')).toContainText('OK', {
    timeout: 30_000,
  });
  await expect(page.getByTestId('account-table')).toContainText('net_sum_minor=0', {
    timeout: 30_000,
  });
});
