import { defineConfig, devices } from '@playwright/test';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, '..');

const port = Number(process.env.TOME_E2E_PORT ?? 18080);
const baseURL = `http://127.0.0.1:${port}`;
const dbPath = process.env.TOME_E2E_DB ?? path.join(os.tmpdir(), `tome-e2e-${port}.db`);
const tomeBin = process.env.TOME_BIN ?? path.join(repoRoot, 'target', 'debug', 'tome');

export default defineConfig({
  testDir: './e2e',
  fullyParallel: false,
  workers: 1,
  forbidOnly: Boolean(process.env.CI),
  retries: process.env.CI ? 1 : 0,
  timeout: 30_000,
  expect: {
    timeout: 8_000,
  },
  reporter: process.env.CI
    ? [['github'], ['html', { open: 'never' }]]
    : [['list'], ['html', { open: 'never' }]],
  use: {
    baseURL,
    viewport: { width: 1440, height: 900 },
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
    video: 'off',
  },
  projects: [
    {
      name: 'chromium',
      use: { ...devices['Desktop Chrome'] },
    },
  ],
  webServer: {
    command: `rm -f "${dbPath}" "${dbPath}-wal" "${dbPath}-shm" && "${tomeBin}" --db "${dbPath}" serve --host 127.0.0.1 --port ${port} --mock-providers`,
    url: `${baseURL}/api/health`,
    reuseExistingServer: false,
    timeout: 30_000,
    stdout: 'pipe',
    stderr: 'pipe',
  },
});
