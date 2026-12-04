/**
 * Global teardown for the ChronosLedger Playwright E2E suite.
 *
 * Runs e2e_stack_down.ps1 to kill the background ledger/forensics/web jobs,
 * remove any listeners on ports 8180/8181/3180 that this work started, and
 * delete the isolated WAL and PID file. Orphan-safe: only processes we
 * started are touched; unrelated listeners on the same ports are left alone.
 */

import { execFileSync } from 'child_process';
import path from 'path';
import { fileURLToPath } from 'url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const scriptPath = path.resolve(__dirname, '../../../scripts/e2e_stack_down.ps1');

execFileSync('powershell', [
  '-NoProfile',
  '-ExecutionPolicy',
  'Bypass',
  '-File',
  scriptPath,
], { stdio: 'inherit' });
