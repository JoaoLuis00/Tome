#!/usr/bin/env node
/**
 * Reusable Playwright screenshot helper for Tome UI verification & PRs.
 *
 * Automatically launches `target/debug/tome demo` (in-memory, offline providers)
 * unless `--url` is provided, captures one or more `--view` specs, and exits cleanly.
 *
 * Examples:
 *   node web/scripts/capture-ui.mjs --out /tmp/tome-shots --view overview
 *   node web/scripts/capture-ui.mjs --out /tmp/tome-shots \
 *     --view ticker:VKTX:chart:catalysts \
 *     --view ticker:VKTX:research:filings \
 *     --view ticker:VKTX:research:catalysts \
 *     --view hub:biotech
 */

import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from '@playwright/test';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, '..', '..');

function printHelp() {
  console.log(`Usage: node web/scripts/capture-ui.mjs [options]

Options:
  --view <spec>       View to capture (repeatable; default: overview). Specs:
                        overview
                        ledger
                        hub[:<subtab>]
                        ticker:<SYM>[:chart|research[:<subtab>]]
  --out <dir>         Output directory for PNGs (default: /tmp/tome-shots)
  --viewport <WxH>    Viewport size (default: 1440x900)
  --full-page         Capture full scrollable page
  --wait <ms>         Extra settle delay before each shot (default: 400)
  --port <port>       Port for auto-launched tome demo (default: 18085)
  --url <url>         Reuse an already running Tome server instead of launching demo
  --bin <path>        Path to tome binary (default: target/debug/tome)
  --help              Show this help
`);
}

function parseArgs(argv) {
  const opts = {
    views: [],
    outDir: '/tmp/tome-shots',
    width: 1440,
    height: 900,
    fullPage: false,
    waitMs: 400,
    port: 18085,
    url: null,
    bin: path.join(repoRoot, 'target', 'debug', process.platform === 'win32' ? 'tome.exe' : 'tome'),
  };

  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === '--help' || arg === '-h') {
      printHelp();
      process.exit(0);
    } else if (arg === '--view') {
      opts.views.push(argv[++i]);
    } else if (arg === '--out') {
      opts.outDir = argv[++i];
    } else if (arg === '--viewport') {
      const [w, h] = (argv[++i] || '').split('x').map(Number);
      if (!Number.isFinite(w) || !Number.isFinite(h) || w < 200 || h < 200) {
        throw new Error('Invalid --viewport (expected WxH, e.g. 1440x900)');
      }
      opts.width = w;
      opts.height = h;
    } else if (arg === '--full-page') {
      opts.fullPage = true;
    } else if (arg === '--wait') {
      opts.waitMs = Number(argv[++i]);
    } else if (arg === '--port') {
      opts.port = Number(argv[++i]);
    } else if (arg === '--url') {
      opts.url = argv[++i];
    } else if (arg === '--bin') {
      opts.bin = argv[++i];
    } else {
      throw new Error(`Unknown option: ${arg}`);
    }
  }

  if (opts.views.length === 0) {
    opts.views.push('overview');
  }
  return opts;
}

async function waitForServer(url, timeoutMs = 15000) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    try {
      const res = await fetch(`${url}/api/health`);
      if (res.ok) return;
    } catch {
      // retry until ready
    }
    await new Promise((r) => setTimeout(r, 150));
  }
  throw new Error(`Timed out waiting for Tome server at ${url}`);
}

function escapeRegex(str) {
  return str.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function sanitizeFilename(spec) {
  return spec.toLowerCase().replace(/[^a-z0-9]+/g, '_').replace(/^_|_$/g, '') + '.png';
}

async function navigateToView(page, spec) {
  const parts = spec.split(':');
  const kind = parts[0].toLowerCase();
  const nav = page.getByRole('navigation', { name: 'Workspace navigation' });

  if (kind === 'overview') {
    await nav.getByRole('tab', { name: /^Overview/i }).click();
    return;
  }

  if (kind === 'ledger' || kind === 'transactions') {
    await nav.getByRole('tab', { name: /^Ledger/i }).click();
    return;
  }

  if (kind === 'hub' || kind === 'research') {
    await nav.getByRole('tab', { name: /^Research Hub/i }).click();
    const sub = parts[1];
    if (sub) {
      const re = new RegExp(`^${escapeRegex(sub)}`, 'i');
      const tabBtn = page.getByRole('tab', { name: re }).first();
      if (await tabBtn.isVisible().catch(() => false)) {
        await tabBtn.click();
      } else {
        await page.getByRole('button', { name: re }).first().click();
      }
    }
    return;
  }

  if (kind === 'ticker') {
    const sym = parts[1];
    if (!sym) throw new Error(`Missing ticker symbol in view "${spec}"`);
    const mode = (parts[2] || 'chart').toLowerCase();
    const sub = parts[3];

    const symRe = new RegExp(`\\b${escapeRegex(sym)}\\b`, 'i');
    const existingTab = nav.getByRole('tab', { name: symRe }).first();
    if (await existingTab.isVisible().catch(() => false)) {
      await existingTab.click();
    } else {
      const rail = page.getByRole('complementary', { name: 'Watchlist and holdings' });
      await rail.getByRole('button', { name: symRe }).first().click();
    }

    const modeTabs = page.getByRole('tablist', { name: 'Ticker workspace mode' });
    await modeTabs.waitFor({ state: 'visible', timeout: 8000 });
    const modeLabel = mode === 'research' ? /^Research$/i : /^Chart$/i;
    await modeTabs.getByRole('tab', { name: modeLabel }).click();

    if (sub) {
      const subRe = new RegExp(`^${escapeRegex(sub)}`, 'i');
      if (mode === 'chart') {
        const dock = page.locator('.ticker-dock, .dock-tabs').first();
        const dockBtn = dock.getByRole('button', { name: subRe }).first();
        if (await dockBtn.isVisible().catch(() => false)) {
          await dockBtn.click();
        } else {
          await page.getByRole('button', { name: subRe }).first().click();
        }
      } else {
        const subTab = page.getByRole('button', { name: subRe }).first();
        await subTab.waitFor({ state: 'visible', timeout: 8000 });
        await subTab.click();
      }
    }
    return;
  }

  throw new Error(`Unsupported view spec "${spec}". Run with --help for examples.`);
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  fs.mkdirSync(opts.outDir, { recursive: true });

  let serverChild = null;
  const baseUrl = opts.url || `http://127.0.0.1:${opts.port}`;

  try {
    if (!opts.url) {
      if (!fs.existsSync(opts.bin)) {
        throw new Error(
          `Tome binary not found at ${opts.bin}. Build it first with:\n` +
            `  npm --prefix web run build && touch src/app/server.rs && cargo build`,
        );
      }
      serverChild = spawn(
        opts.bin,
        ['demo', '--host', '127.0.0.1', '--port', String(opts.port)],
        { stdio: ['ignore', 'ignore', 'pipe'] },
      );
      let stderrBuf = '';
      serverChild.stderr.on('data', (chunk) => {
        stderrBuf += chunk.toString();
      });
      serverChild.on('exit', (code) => {
        if (code && code !== 0) {
          console.error(`tome demo exited with code ${code}:\n${stderrBuf}`);
        }
      });
      await waitForServer(baseUrl);
    }

    const browser = await chromium.launch();
    try {
      const context = await browser.newContext({
        viewport: { width: opts.width, height: opts.height },
      });
      const page = await context.newPage();
      await page.goto(baseUrl, { waitUntil: 'networkidle' });

      for (const spec of opts.views) {
        await navigateToView(page, spec);
        await page.waitForLoadState('networkidle').catch(() => {});
        if (opts.waitMs > 0) {
          await page.waitForTimeout(opts.waitMs);
        }
        const outPath = path.join(opts.outDir, sanitizeFilename(spec));
        await page.screenshot({ path: outPath, fullPage: opts.fullPage });
        console.log(outPath);
      }
    } finally {
      await browser.close();
    }
  } finally {
    if (serverChild && !serverChild.killed) {
      serverChild.kill('SIGTERM');
    }
  }
}

main().catch((err) => {
  console.error(err?.message || err);
  process.exit(1);
});
