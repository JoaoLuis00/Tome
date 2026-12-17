import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const webDir = path.resolve(scriptDir, '..');
const repoRoot = path.resolve(webDir, '..');

const apiPort = Number(process.env.TOME_API_PORT || '8080');
const webPort = Number(process.env.TOME_WEB_PORT || '5173');
const extraDemoArgs = process.argv.slice(2);

if (!Number.isInteger(apiPort) || apiPort < 1 || apiPort > 65535) {
  console.error(`Invalid TOME_API_PORT: ${process.env.TOME_API_PORT}`);
  process.exit(1);
}
if (!Number.isInteger(webPort) || webPort < 1 || webPort > 65535) {
  console.error(`Invalid TOME_WEB_PORT: ${process.env.TOME_WEB_PORT}`);
  process.exit(1);
}

const debugBin = path.join(repoRoot, 'target', 'debug', 'tome');
const hasDebugBin = fs.existsSync(debugBin);
const demoArgs = ['demo', '--host', '127.0.0.1', '--port', String(apiPort), ...extraDemoArgs];

const children = [];
let shuttingDown = false;

function shutdown(exitCode = 0) {
  if (shuttingDown) return;
  shuttingDown = true;
  for (const child of children) {
    if (!child.killed) {
      child.kill('SIGTERM');
    }
  }
  setTimeout(() => process.exit(exitCode), 150).unref();
}

process.on('SIGINT', () => shutdown(0));
process.on('SIGTERM', () => shutdown(0));

const backendCmd = hasDebugBin ? debugBin : 'cargo';
const backendArgs = hasDebugBin ? demoArgs : ['run', '--', ...demoArgs];

console.log(
  `[dev:demo] Starting backend via ${hasDebugBin ? debugBin : 'cargo run'} on http://127.0.0.1:${apiPort}...`,
);

const backend = spawn(backendCmd, backendArgs, {
  cwd: repoRoot,
  stdio: 'inherit',
  env: process.env,
});
children.push(backend);

backend.on('error', (err) => {
  if (!shuttingDown) {
    console.error(`[dev:demo] Failed to start backend: ${err.message}`);
    shutdown(1);
  }
});

backend.on('exit', (code, signal) => {
  if (!shuttingDown) {
    console.error(`[dev:demo] Backend exited unexpectedly (code=${code}, signal=${signal})`);
    shutdown(code ?? 1);
  }
});

async function waitForHealth(url, timeoutMs = 60_000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (shuttingDown) return false;
    try {
      const res = await fetch(url);
      if (res.ok) return true;
    } catch {
      // Backend still starting up
    }
    await new Promise((r) => setTimeout(r, 300));
  }
  return false;
}

const healthy = await waitForHealth(`http://127.0.0.1:${apiPort}/api/health`);
if (!healthy) {
  console.error(`[dev:demo] Timed out waiting for http://127.0.0.1:${apiPort}/api/health`);
  shutdown(1);
  await new Promise(() => {});
}

const viteBin = path.join(webDir, 'node_modules', '.bin', 'vite');
const viteCmd = fs.existsSync(viteBin) ? viteBin : 'npx';
const viteArgs = fs.existsSync(viteBin)
  ? ['--host', '127.0.0.1', '--port', String(webPort)]
  : ['vite', '--host', '127.0.0.1', '--port', String(webPort)];

const frontend = spawn(viteCmd, viteArgs, {
  cwd: webDir,
  stdio: 'inherit',
  env: {
    ...process.env,
    TOME_API_TARGET: `http://127.0.0.1:${apiPort}`,
  },
});
children.push(frontend);

frontend.on('error', (err) => {
  if (!shuttingDown) {
    console.error(`[dev:demo] Failed to start Vite: ${err.message}`);
    shutdown(1);
  }
});

frontend.on('exit', (code, signal) => {
  if (!shuttingDown) {
    console.error(`[dev:demo] Vite exited unexpectedly (code=${code}, signal=${signal})`);
    shutdown(code ?? 1);
  }
});

console.log('');
console.log(`[dev:demo] Dev UI + Issue Picker: http://127.0.0.1:${webPort}`);
console.log(`[dev:demo] Demo API:              http://127.0.0.1:${apiPort}`);
console.log('');
