import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';

const PREFIX = '/__tome-dev';
const MAX_BODY_BYTES = 6 * 1024 * 1024;
const SAFE_PARAM_RE = /^[a-zA-Z0-9._-]+$/;
const DATA_URL_RE = /^data:image\/(png|jpeg|webp);base64,([A-Za-z0-9+/=]+)$/;
const VALID_SEVERITIES = new Set(['bug', 'polish', 'question']);
const VALID_STATUSES = new Set(['open', 'resolved']);

const MIME_BY_EXT = {
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.webp': 'image/webp',
};

function isLoopbackHost(hostname) {
  return hostname === 'localhost' || hostname === '127.0.0.1' || hostname === '[::1]' || hostname === '::1';
}

function parseHostname(hostHeader) {
  if (!hostHeader || typeof hostHeader !== 'string') return '';
  try {
    return new URL(`http://${hostHeader}`).hostname;
  } catch {
    return '';
  }
}

function isSafeParam(val) {
  return (
    typeof val === 'string' &&
    val.length > 0 &&
    val !== '.' &&
    val !== '..' &&
    !val.includes('..') &&
    SAFE_PARAM_RE.test(val)
  );
}

function isAllowedRequest(req) {
  const hostName = parseHostname(req.headers.host);
  if (!isLoopbackHost(hostName)) return false;

  const secFetchSite = req.headers['sec-fetch-site'];
  if (secFetchSite !== undefined && secFetchSite !== 'same-origin' && secFetchSite !== 'none') {
    return false;
  }

  const origin = req.headers.origin;
  if (origin !== undefined) {
    try {
      const originHost = new URL(origin).hostname;
      if (!isLoopbackHost(originHost)) return false;
    } catch {
      return false;
    }
  }
  return true;
}

function sendJson(res, statusCode, payload) {
  const body = JSON.stringify(payload);
  res.statusCode = statusCode;
  res.setHeader('Content-Type', 'application/json; charset=utf-8');
  res.setHeader('Cache-Control', 'no-store');
  res.end(body);
}

function readJsonBody(req) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    let total = 0;
    let settled = false;

    req.on('data', (chunk) => {
      if (settled) return;
      total += chunk.length;
      if (total > MAX_BODY_BYTES) {
        settled = true;
        const err = new Error('Payload too large');
        err.statusCode = 413;
        reject(err);
        req.destroy();
        return;
      }
      chunks.push(chunk);
    });

    req.on('end', () => {
      if (settled) return;
      settled = true;
      const raw = Buffer.concat(chunks).toString('utf8').trim();
      if (!raw) {
        resolve({});
        return;
      }
      try {
        const parsed = JSON.parse(raw);
        if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
          const err = new Error('JSON body must be an object');
          err.statusCode = 400;
          reject(err);
          return;
        }
        resolve(parsed);
      } catch {
        const err = new Error('Invalid JSON body');
        err.statusCode = 400;
        reject(err);
      }
    });

    req.on('error', (err) => {
      if (settled) return;
      settled = true;
      reject(err);
    });
  });
}

function makeIssueId() {
  const now = new Date();
  const pad = (n) => String(n).padStart(2, '0');
  const datePart = `${now.getUTCFullYear()}${pad(now.getUTCMonth() + 1)}${pad(now.getUTCDate())}`;
  const timePart = `${pad(now.getUTCHours())}${pad(now.getUTCMinutes())}${pad(now.getUTCSeconds())}`;
  const hex = crypto.randomBytes(2).toString('hex');
  return `iss-${datePart}-${timePart}-${hex}`;
}

export function tomeDevIssuesPlugin() {
  return {
    name: 'tome-dev-issues',
    apply: 'serve',
    configureServer(server) {
      const repoRoot = path.resolve(server.config.root, '..');
      const devDir = path.join(repoRoot, '.tome-dev');
      const issuesPath = path.join(devDir, 'issues.json');
      const attachmentsDir = path.join(devDir, 'attachments');

      function readStore() {
        if (!fs.existsSync(issuesPath)) {
          return { version: 1, issues: [] };
        }
        const raw = fs.readFileSync(issuesPath, 'utf8');
        if (!raw.trim()) {
          return { version: 1, issues: [] };
        }
        const parsed = JSON.parse(raw);
        return {
          version: 1,
          issues: Array.isArray(parsed.issues) ? parsed.issues : [],
        };
      }

      function writeStore(data) {
        fs.mkdirSync(devDir, { recursive: true });
        const payload = JSON.stringify({ version: 1, issues: data.issues }, null, 2) + '\n';
        const tmpPath = path.join(
          devDir,
          `issues.json.${process.pid}.${crypto.randomBytes(4).toString('hex')}.tmp`,
        );
        fs.writeFileSync(tmpPath, payload, 'utf8');
        fs.renameSync(tmpPath, issuesPath);
      }

      function unlinkAttachment(attachmentPath) {
        if (!attachmentPath || typeof attachmentPath !== 'string') return;
        const filename = path.basename(attachmentPath);
        if (!isSafeParam(filename)) return;
        const fullPath = path.join(attachmentsDir, filename);
        try {
          if (fs.existsSync(fullPath)) fs.unlinkSync(fullPath);
        } catch {
          // Best-effort cleanup
        }
      }

      server.middlewares.use(async (req, res, next) => {
        const rawUrl = req.url || '';
        const qIndex = rawUrl.indexOf('?');
        const pathname = qIndex >= 0 ? rawUrl.slice(0, qIndex) : rawUrl;
        if (!pathname.startsWith(PREFIX)) {
          next();
          return;
        }

        if (!isAllowedRequest(req)) {
          sendJson(res, 403, { error: 'Forbidden: loopback host and origin required' });
          return;
        }

        const method = (req.method || 'GET').toUpperCase();
        const subpath = pathname.slice(PREFIX.length);

        try {
          // GET /__tome-dev/issues
          if (method === 'GET' && subpath === '/issues') {
            const store = readStore();
            sendJson(res, 200, store);
            return;
          }

          // POST /__tome-dev/issues
          if (method === 'POST' && subpath === '/issues') {
            const body = await readJsonBody(req);
            const prompt = typeof body.prompt === 'string' ? body.prompt.trim() : '';
            if (!prompt) {
              sendJson(res, 400, { error: 'prompt is required' });
              return;
            }

            const severity = VALID_SEVERITIES.has(body.severity) ? body.severity : 'bug';
            const id = makeIssueId();
            const nowIso = new Date().toISOString();

            let attachmentPath = null;
            if (typeof body.attachmentDataUrl === 'string' && body.attachmentDataUrl.length > 0) {
              const match = DATA_URL_RE.exec(body.attachmentDataUrl);
              if (!match) {
                sendJson(res, 400, { error: 'attachmentDataUrl must be a base64 png, jpeg, or webp image' });
                return;
              }
              const ext = match[1] === 'jpeg' ? 'jpg' : match[1];
              const filename = `${id}.${ext}`;
              fs.mkdirSync(attachmentsDir, { recursive: true });
              fs.writeFileSync(path.join(attachmentsDir, filename), Buffer.from(match[2], 'base64'));
              attachmentPath = `.tome-dev/attachments/${filename}`;
            }

            const issue = {
              id,
              status: 'open',
              severity,
              prompt,
              target: body.target ?? null,
              context: body.context ?? null,
              attachmentPath,
              createdAt: nowIso,
              updatedAt: nowIso,
              resolutionNote: null,
            };

            const store = readStore();
            store.issues.unshift(issue);
            writeStore(store);
            sendJson(res, 201, issue);
            return;
          }

          // DELETE /__tome-dev/issues/resolved
          if (method === 'DELETE' && subpath === '/issues/resolved') {
            const store = readStore();
            const kept = [];
            let removed = 0;
            for (const issue of store.issues) {
              if (issue.status === 'resolved') {
                unlinkAttachment(issue.attachmentPath);
                removed += 1;
              } else {
                kept.push(issue);
              }
            }
            if (removed > 0) {
              writeStore({ version: 1, issues: kept });
            }
            sendJson(res, 200, { removed });
            return;
          }

          // PATCH /__tome-dev/issues/:id | DELETE /__tome-dev/issues/:id
          if (subpath.startsWith('/issues/')) {
            const id = subpath.slice('/issues/'.length);
            if (!isSafeParam(id)) {
              sendJson(res, 400, { error: 'Invalid issue id' });
              return;
            }

            if (method === 'PATCH') {
              const body = await readJsonBody(req);
              const store = readStore();
              const idx = store.issues.findIndex((item) => item.id === id);
              if (idx === -1) {
                sendJson(res, 404, { error: 'Issue not found' });
                return;
              }

              const existing = store.issues[idx];
              const updated = { ...existing };

              if (body.status !== undefined) {
                if (!VALID_STATUSES.has(body.status)) {
                  sendJson(res, 400, { error: 'Invalid status' });
                  return;
                }
                updated.status = body.status;
              }
              if (body.severity !== undefined) {
                if (!VALID_SEVERITIES.has(body.severity)) {
                  sendJson(res, 400, { error: 'Invalid severity' });
                  return;
                }
                updated.severity = body.severity;
              }
              if (body.prompt !== undefined) {
                if (typeof body.prompt !== 'string' || !body.prompt.trim()) {
                  sendJson(res, 400, { error: 'prompt must be a non-empty string' });
                  return;
                }
                updated.prompt = body.prompt.trim();
              }
              if (body.resolutionNote !== undefined) {
                updated.resolutionNote =
                  body.resolutionNote === null ? null : String(body.resolutionNote);
              }

              updated.updatedAt = new Date().toISOString();
              store.issues[idx] = updated;
              writeStore(store);
              sendJson(res, 200, updated);
              return;
            }

            if (method === 'DELETE') {
              const store = readStore();
              const idx = store.issues.findIndex((item) => item.id === id);
              if (idx === -1) {
                sendJson(res, 404, { error: 'Issue not found' });
                return;
              }
              const [removedIssue] = store.issues.splice(idx, 1);
              unlinkAttachment(removedIssue?.attachmentPath);
              writeStore(store);
              sendJson(res, 200, { deleted: true });
              return;
            }
          }

          // GET /__tome-dev/attachments/:filename
          if (method === 'GET' && subpath.startsWith('/attachments/')) {
            const filename = subpath.slice('/attachments/'.length);
            if (!isSafeParam(filename)) {
              sendJson(res, 400, { error: 'Invalid filename' });
              return;
            }
            const fullPath = path.resolve(attachmentsDir, filename);
            if (!fullPath.startsWith(attachmentsDir + path.sep)) {
              sendJson(res, 400, { error: 'Invalid filename' });
              return;
            }
            let stat;
            try {
              stat = fs.statSync(fullPath);
            } catch {
              sendJson(res, 404, { error: 'Attachment not found' });
              return;
            }
            if (!stat.isFile()) {
              sendJson(res, 404, { error: 'Attachment not found' });
              return;
            }
            const ext = path.extname(filename).toLowerCase();
            res.statusCode = 200;
            res.setHeader('Content-Type', MIME_BY_EXT[ext] || 'application/octet-stream');
            res.setHeader('Cache-Control', 'no-store');
            const stream = fs.createReadStream(fullPath);
            stream.on('error', (streamErr) => {
              if (!res.headersSent) {
                sendJson(res, 500, { error: streamErr?.message || 'Failed to read attachment' });
              } else {
                res.destroy();
              }
            });
            stream.pipe(res);
            return;
          }

          sendJson(res, 404, { error: 'Not found' });
        } catch (err) {
          const status = err && typeof err.statusCode === 'number' ? err.statusCode : 500;
          sendJson(res, status, { error: err?.message || 'Internal error' });
        }
      });
    },
  };
}
