import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, '..', '..');

const rawPort = process.env.TOME_E2E_PORT?.trim() || '18080';
const port = Number(rawPort);
if (!Number.isInteger(port) || port < 1 || port > 65535) {
  console.error(`Invalid TOME_E2E_PORT="${rawPort}" (expected integer 1..65535).`);
  process.exit(1);
}

const explicitDb = Boolean(process.env.TOME_E2E_DB?.trim());
const dbPath =
  process.env.TOME_E2E_DB?.trim() || path.join(os.tmpdir(), `tome-e2e-${port}.db`);
const defaultBinName = process.platform === 'win32' ? 'tome.exe' : 'tome';
const tomeBin =
  process.env.TOME_BIN?.trim() || path.join(repoRoot, 'target', 'debug', defaultBinName);

if (!fs.existsSync(tomeBin)) {
  console.error(
    `Tome binary not found at ${tomeBin}.\n` +
      `Build it first with:\n` +
      `  npm --prefix web run build && touch src/app/server.rs && cargo build`,
  );
  process.exit(1);
}

const cleanupDb = () => {
  for (const suffix of ['', '-wal', '-shm']) {
    fs.rmSync(`${dbPath}${suffix}`, { force: true });
  }
};

cleanupDb();

const child = spawn(
  tomeBin,
  ['--db', dbPath, 'serve', '--host', '127.0.0.1', '--port', String(port), '--mock-providers'],
  { stdio: 'inherit' },
);

const forwardSignal = (signal) => {
  if (!child.killed) {
    child.kill(signal);
  }
};

process.on('SIGINT', () => forwardSignal('SIGINT'));
process.on('SIGTERM', () => forwardSignal('SIGTERM'));

child.on('error', (err) => {
  console.error(`Failed to launch ${tomeBin}:`, err);
  if (!explicitDb) cleanupDb();
  process.exit(1);
});

child.on('exit', (code, signal) => {
  if (!explicitDb) cleanupDb();
  if (signal) {
    process.kill(process.pid, signal);
    return;
  }
  process.exit(code ?? 0);
});
