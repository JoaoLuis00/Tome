import type { DevIssueContext, DevIssueErrorEntry, DevIssueTarget } from './types';

interface SvelteDevLoc {
  file?: string;
  line?: number;
  column?: number;
}

interface SvelteDevStackEntry {
  file?: string;
  line?: number;
  column?: number;
  loc?: SvelteDevLoc;
  parent?: SvelteDevStackEntry | null;
}

interface SvelteDevMeta {
  loc?: SvelteDevLoc;
  parent?: SvelteDevStackEntry | null;
}

interface ElementWithMeta extends Element {
  __svelte_meta?: SvelteDevMeta;
}

const MAX_ERRORS = 12;
const errorBuffer: DevIssueErrorEntry[] = [];
let trackerInstalled = false;

function pushError(entry: DevIssueErrorEntry) {
  errorBuffer.push(entry);
  if (errorBuffer.length > MAX_ERRORS) {
    errorBuffer.splice(0, errorBuffer.length - MAX_ERRORS);
  }
}

function formatUnknownError(val: unknown): string {
  if (val instanceof Error) {
    return val.message || val.name;
  }
  if (typeof val === 'string') return val;
  try {
    return JSON.stringify(val);
  } catch {
    return String(val);
  }
}

export function installErrorTracker(): void {
  if (trackerInstalled || typeof window === 'undefined') return;
  trackerInstalled = true;

  const origConsoleError = console.error.bind(console);
  console.error = (...args: unknown[]) => {
    try {
      const msg = args.map(formatUnknownError).join(' ').slice(0, 320);
      pushError({
        kind: 'console',
        message: msg,
        timestamp: new Date().toISOString(),
      });
    } catch {
      // Never break console.error
    }
    origConsoleError(...args);
  };

  window.addEventListener('error', (event) => {
    pushError({
      kind: 'window',
      message: (event.message || 'Uncaught window error').slice(0, 320),
      timestamp: new Date().toISOString(),
      url: event.filename || undefined,
    });
  });

  window.addEventListener('unhandledrejection', (event) => {
    pushError({
      kind: 'rejection',
      message: formatUnknownError(event.reason).slice(0, 320),
      timestamp: new Date().toISOString(),
    });
  });

  const isDevIssuesUrl = (url: string): boolean => {
    if (url.startsWith('/__tome-dev/')) return true;
    try {
      return new URL(url, window.location.origin).pathname.startsWith('/__tome-dev/');
    } catch {
      return false;
    }
  };

  const origFetch = window.fetch.bind(window);
  window.fetch = async (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
    const reqUrl =
      typeof input === 'string'
        ? input
        : input instanceof URL
          ? input.toString()
          : input.url;

    // Avoid self-referential loops on dev issue endpoints.
    if (isDevIssuesUrl(reqUrl)) {
      return origFetch(input, init);
    }

    try {
      const res = await origFetch(input, init);
      if (!res.ok) {
        pushError({
          kind: 'fetch',
          message: `HTTP ${res.status} ${res.statusText || ''} on ${reqUrl}`.trim().slice(0, 320),
          timestamp: new Date().toISOString(),
          url: reqUrl,
          status: res.status,
        });
      }
      return res;
    } catch (err) {
      pushError({
        kind: 'fetch',
        message: `Fetch failed on ${reqUrl}: ${formatUnknownError(err)}`.slice(0, 320),
        timestamp: new Date().toISOString(),
        url: reqUrl,
      });
      throw err;
    }
  };
}

export function getRecentErrors(): DevIssueErrorEntry[] {
  return errorBuffer.map((entry) => ({ ...entry }));
}

export function normalizeSvelteFile(rawFile: string | undefined | null): string | null {
  if (!rawFile) return null;
  let normalized = rawFile.replace(/\\/g, '/');
  const tomeWebIdx = normalized.indexOf('/web/src/');
  if (tomeWebIdx >= 0) {
    return normalized.slice(tomeWebIdx + 1);
  }
  const tomeRootMarker = '/Tome/';
  const rootIdx = normalized.indexOf(tomeRootMarker);
  if (rootIdx >= 0) {
    normalized = normalized.slice(rootIdx + tomeRootMarker.length);
  }
  if (normalized.startsWith('/')) {
    normalized = normalized.replace(/^\/+/, '');
  }
  if (normalized.startsWith('src/')) {
    return `web/${normalized}`;
  }
  const srcIdx = normalized.indexOf('/src/');
  if (srcIdx >= 0) {
    return `web/${normalized.slice(srcIdx + 1)}`;
  }
  return normalized;
}

function formatStackEntry(file: string | undefined, line: number | undefined): string | null {
  const norm = normalizeSvelteFile(file);
  if (!norm) return null;
  return typeof line === 'number' && line > 0 ? `${norm}:${line}` : norm;
}

export function buildCssSelector(el: Element): string {
  const segments: string[] = [];
  let current: Element | null = el;

  while (current && current.nodeType === Node.ELEMENT_NODE && segments.length < 4) {
    const tag = current.tagName.toLowerCase();
    if (tag === 'html' || tag === 'body') break;

    if (current.id && !current.id.startsWith('tome-dev-')) {
      segments.unshift(`#${CSS.escape(current.id)}`);
      break;
    }

    const classes = Array.from(current.classList)
      .filter((c) => c && !c.startsWith('s-') && !c.startsWith('tome-dev-'))
      .slice(0, 2);

    let seg = tag;
    if (classes.length > 0) {
      seg += '.' + classes.map((c) => CSS.escape(c)).join('.');
    } else if (current.parentElement) {
      const sameTagSiblings = Array.from(current.parentElement.children).filter(
        (child) => child.tagName === current!.tagName,
      );
      if (sameTagSiblings.length > 1) {
        const index = sameTagSiblings.indexOf(current) + 1;
        seg += `:nth-of-type(${index})`;
      }
    }

    segments.unshift(seg);
    current = current.parentElement;
  }

  return segments.join(' > ') || el.tagName.toLowerCase();
}

export function inspectElement(el: Element): DevIssueTarget {
  let primaryLoc: SvelteDevLoc | null = null;
  const stack: string[] = [];
  const pushStack = (entry: string | null) => {
    if (entry && !stack.includes(entry) && stack.length < 8) {
      stack.push(entry);
    }
  };

  let cur: Element | null = el;
  while (cur) {
    const meta = (cur as ElementWithMeta).__svelte_meta;
    if (meta?.loc?.file) {
      if (!primaryLoc) {
        primaryLoc = meta.loc;
      }
      pushStack(formatStackEntry(meta.loc.file, meta.loc.line));

      let p: SvelteDevStackEntry | null | undefined = meta.parent;
      while (p && stack.length < 8) {
        const f = p.loc?.file ?? p.file;
        const l = p.loc?.line ?? p.line;
        pushStack(formatStackEntry(f, l));
        p = p.parent;
      }
    }
    cur = cur.parentElement;
  }

  const rect = el.getBoundingClientRect();
  const rawText = (el.textContent || '').replace(/\s+/g, ' ').trim();
  const textSnippet = rawText.length > 160 ? `${rawText.slice(0, 157)}...` : rawText;

  return {
    svelteFile: normalizeSvelteFile(primaryLoc?.file),
    svelteLine: typeof primaryLoc?.line === 'number' ? primaryLoc.line : null,
    svelteColumn: typeof primaryLoc?.column === 'number' ? primaryLoc.column : null,
    componentStack: stack,
    selector: buildCssSelector(el),
    tag: el.tagName.toLowerCase(),
    id: el.id || null,
    classes: Array.from(el.classList).filter(Boolean).slice(0, 6),
    textSnippet,
    rect: {
      x: Math.round(rect.x),
      y: Math.round(rect.y),
      width: Math.round(rect.width),
      height: Math.round(rect.height),
    },
  };
}

export function captureAppContext(): DevIssueContext {
  const activeTabEl = document.querySelector('.tabbar .tab.active');
  const portfolioSelect = document.querySelector('.portfolio-select') as HTMLSelectElement | null;
  const activePortfolio =
    portfolioSelect?.selectedOptions?.[0]?.textContent?.trim() || null;

  return {
    url: window.location.href,
    pathname: window.location.pathname,
    theme: document.documentElement.getAttribute('data-theme') || 'dark',
    viewport: {
      width: window.innerWidth,
      height: window.innerHeight,
    },
    activeTab: activeTabEl?.textContent?.replace(/\s+/g, ' ').trim() || null,
    activePortfolio,
    recentErrors: getRecentErrors(),
  };
}
