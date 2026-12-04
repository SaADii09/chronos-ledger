import type { PlaywrightTestConfig } from '@playwright/test';
import { devices } from '@playwright/test';

const config: PlaywrightTestConfig = {
  testDir: './tests/e2e',
  fullyParallel: false,
  workers: 1,
  retries: process.env.CI ? 2 : 0,
  forbidOnly: !!process.env.CI,
  reporter: [['list'], ['html', { outputFolder: 'playwright-report' }]],
  use: {
    baseURL: 'http://127.0.0.1:3180',
    trace: 'on-first-retry',
    screenshot: 'only-on-failure',
    actionTimeout: 15_000,
    navigationTimeout: 30_000,
  },
  webServer: {
    // Playwright owns the stack lifecycle on BOTH platforms: one owner means no
    // double-start. Windows runs the PowerShell pair; Linux/macOS (GitHub
    // Actions runners) run the POSIX pair, which mirrors it exactly (isolated
    // WAL, PID recording, health gating, foreground next dev, safe teardown).
    command:
      process.platform === 'win32'
        ? 'powershell -NoProfile -ExecutionPolicy Bypass -File ../../scripts/e2e_stack_up.ps1'
        : 'bash ../../scripts/e2e_stack_up.sh',
    url: 'http://127.0.0.1:3180',
    reuseExistingServer: false,
    timeout: 180_000,
    env: {
      LEDGER_PORT: '8180',
      FORENSICS_PORT: '8181',
      WEB_PORT: '3180',
      NEXT_PUBLIC_LEDGER_URL: 'http://127.0.0.1:8180',
      NEXT_PUBLIC_FORENSICS_URL: 'http://127.0.0.1:8181',
      CHRONOS_WAL_PATH: 'data/chronos-e2e.wal',
      CHRONOS_DB_MODE: 'auto',
    },
  },
  projects: [
    {
      name: 'chromium',
      use: devices['Desktop Chrome'],
    },
  ],
};

export default config;
