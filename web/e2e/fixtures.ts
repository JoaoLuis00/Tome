import { test as base, expect, type APIRequestContext } from '@playwright/test';

/**
 * Matches Tome's intentional cache-first offline probes (`?offline=true`), which
 * return HTTP 422 before falling back to the live/synthetic provider fetch.
 */
const OFFLINE_CACHE_PROBE_RE =
  /^\/api\/(?:portfolios\/[^/]+\/(?:snapshot|performance)|assets\/[^/]+\/(?:quote|history|fundamentals))$/;

function isExpectedOfflineCacheProbe(urlStr: string, status: number): boolean {
  if (status !== 422) return false;
  try {
    const parsed = new URL(urlStr);
    return (
      parsed.searchParams.get('offline') === 'true' &&
      OFFLINE_CACHE_PROBE_RE.test(parsed.pathname)
    );
  } catch {
    return false;
  }
}

export interface SeededAsset {
  id: string;
  ticker: string;
  name: string;
  exchange: string;
  currency: string;
}

export interface SeededPortfolio {
  id: string;
  name: string;
  base_currency: string;
}

export interface SeededProgram {
  id: string;
  asset_id: string;
  name: string;
}

export interface SeededTrial {
  id: string;
  asset_id: string;
  nct_id: string;
}

export class ApiHelper {
  constructor(
    private readonly request: APIRequestContext,
    private readonly retryIndex: number,
  ) {}

  /** Generates a retry-safe ticker symbol (e.g. `BCTX` -> `BCTXR1` on retry 1). */
  uniqueTicker(base: string): string {
    return this.retryIndex === 0 ? base : `${base}R${this.retryIndex}`;
  }

  /** Generates a retry-safe display name (e.g. `E2E Portfolio` -> `E2E Portfolio (retry 1)`). */
  uniqueName(base: string): string {
    return this.retryIndex === 0 ? base : `${base} (retry ${this.retryIndex})`;
  }

  /** Generates a retry-safe ClinicalTrials.gov NCT ID from an 8-digit numeric base. */
  uniqueNctId(baseDigits: string): string {
    return `NCT${String(Number(baseDigits) + this.retryIndex).padStart(8, '0')}`;
  }

  async getDefaultPortfolio(): Promise<SeededPortfolio> {
    const res = await this.request.get('/api/portfolios');
    expect(res.ok(), `GET /api/portfolios failed: ${res.status()}`).toBe(true);
    const list = (await res.json()) as SeededPortfolio[];
    if (list.length > 0) return list[0];
    return this.createPortfolio('Default', 'USD');
  }

  async createPortfolio(name: string, baseCurrency = 'USD'): Promise<SeededPortfolio> {
    const res = await this.request.post('/api/portfolios', {
      data: { name, base_currency: baseCurrency },
    });
    expect(res.ok(), `POST /api/portfolios (${name}) failed: ${res.status()} ${await res.text()}`).toBe(true);
    return (await res.json()) as SeededPortfolio;
  }

  async createAsset(
    symbol: string,
    opts: { name?: string; exchange?: string; currency?: string; asset_type?: string } = {},
  ): Promise<SeededAsset> {
    const res = await this.request.post('/api/assets', {
      data: {
        symbol,
        name: opts.name ?? `${symbol} Therapeutics Inc.`,
        exchange: opts.exchange ?? 'NASDAQ',
        currency: opts.currency ?? 'USD',
        asset_type: opts.asset_type ?? 'stock',
        no_lookup: true,
      },
    });
    expect(res.ok(), `POST /api/assets (${symbol}) failed: ${res.status()} ${await res.text()}`).toBe(true);
    return (await res.json()) as SeededAsset;
  }

  async addToDefaultWatchlist(assetId: string): Promise<void> {
    const wlRes = await this.request.get('/api/watchlists');
    expect(wlRes.ok()).toBe(true);
    const watchlists = (await wlRes.json()) as Array<{ id: string }>;
    const wlId = watchlists[0].id;
    const res = await this.request.post(`/api/watchlists/${wlId}/items`, {
      data: { asset_id: assetId },
    });
    expect(res.ok(), `POST watchlist item failed: ${res.status()} ${await res.text()}`).toBe(true);
  }

  async createBuy(
    portfolioId: string,
    payload: { asset_id: string; quantity: string; price: string; date?: string; notes?: string },
  ): Promise<{ id: string }> {
    const res = await this.request.post(`/api/portfolios/${portfolioId}/transactions`, {
      data: {
        kind: 'buy',
        asset_id: payload.asset_id,
        quantity: payload.quantity,
        price: payload.price,
        fee: '0',
        date: payload.date ?? '2026-01-15',
        notes: payload.notes ?? '',
      },
    });
    expect(res.ok(), `POST buy tx failed: ${res.status()} ${await res.text()}`).toBe(true);
    return (await res.json()) as { id: string };
  }

  async createProgram(
    assetId: string,
    payload: { name: string; stage?: string; modality?: string; indication?: string },
  ): Promise<SeededProgram> {
    const res = await this.request.post(`/api/assets/${assetId}/programs`, {
      data: {
        name: payload.name,
        stage: payload.stage ?? 'phase2',
        modality: payload.modality ?? 'small_molecule',
        indication: payload.indication ?? 'Oncology',
      },
    });
    expect(res.ok(), `POST program failed: ${res.status()} ${await res.text()}`).toBe(true);
    return (await res.json()) as SeededProgram;
  }

  async trackTrialOffline(
    assetId: string,
    payload: { nct_id: string; brief_title: string; program_id?: string; phase?: string; overall_status?: string },
  ): Promise<SeededTrial> {
    const res = await this.request.post(`/api/assets/${assetId}/trials`, {
      data: {
        nct_id: payload.nct_id,
        brief_title: payload.brief_title,
        program_id: payload.program_id,
        phase: payload.phase ?? 'PHASE2',
        overall_status: payload.overall_status ?? 'RECRUITING',
      },
    });
    expect(res.ok(), `POST trial failed: ${res.status()} ${await res.text()}`).toBe(true);
    return (await res.json()) as SeededTrial;
  }

  async saveThesis(
    assetId: string,
    payload: { stance: string; conviction: string; fair_value?: string | null; body_md: string },
  ): Promise<void> {
    const res = await this.request.put(`/api/assets/${assetId}/thesis`, { data: payload });
    expect(res.ok(), `PUT thesis failed: ${res.status()} ${await res.text()}`).toBe(true);
  }

  async createCatalyst(
    assetId: string,
    payload: {
      title: string;
      catalyst_type?: string;
      impact?: string;
      date_precision: string;
      exact_date?: string;
      date_label: string;
      sort_date: string;
    },
  ): Promise<{ id: string }> {
    const res = await this.request.post(`/api/assets/${assetId}/catalysts`, {
      data: {
        title: payload.title,
        catalyst_type: payload.catalyst_type ?? 'phase2_readout',
        impact: payload.impact ?? 'high',
        date_precision: payload.date_precision,
        exact_date: payload.exact_date ?? null,
        date_label: payload.date_label,
        sort_date: payload.sort_date,
        outcome: 'upcoming',
      },
    });
    expect(res.ok(), `POST catalyst failed: ${res.status()} ${await res.text()}`).toBe(true);
    return (await res.json()) as { id: string };
  }
}

export const test = base.extend<{ api: ApiHelper }>({
  api: async ({ request }, use, testInfo) => {
    await use(new ApiHelper(request, testInfo.retry));
  },

  page: async ({ page }, use) => {
    const pageErrors: string[] = [];
    const consoleErrors: string[] = [];
    const apiErrors: string[] = [];
    let expected422Probes = 0;
    let matched422ConsoleMessages = 0;
    const unmatched422ConsoleMessages: string[] = [];

    page.on('pageerror', (err) => {
      pageErrors.push(`${err.name}: ${err.message}`);
    });

    page.on('response', (res) => {
      const url = res.url();
      const status = res.status();
      if (status < 400) return;

      let pathname = '';
      try {
        pathname = new URL(url).pathname;
      } catch {
        return;
      }
      if (!pathname.startsWith('/api/')) return;

      if (isExpectedOfflineCacheProbe(url, status)) {
        expected422Probes += 1;
        return;
      }
      apiErrors.push(`${res.request().method()} ${pathname} -> HTTP ${status}`);
    });

    page.on('console', (msg) => {
      if (msg.type() !== 'error') return;
      const text = msg.text();
      // Chromium logs a console error whenever fetch() receives HTTP 422 on an
      // intentional offline=true cache probe. Match by URL when available, or
      // reconcile remaining budget against observed probes at teardown.
      if (text.includes('Failed to load resource') && text.includes('422')) {
        const locUrl = msg.location()?.url ?? '';
        if (locUrl && isExpectedOfflineCacheProbe(locUrl, 422)) {
          matched422ConsoleMessages += 1;
          return;
        }
        unmatched422ConsoleMessages.push(text);
        return;
      }
      consoleErrors.push(text);
    });

    await use(page);

    const remaining422Budget = Math.max(0, expected422Probes - matched422ConsoleMessages);
    if (unmatched422ConsoleMessages.length > remaining422Budget) {
      consoleErrors.push(...unmatched422ConsoleMessages.slice(remaining422Budget));
    }

    expect(pageErrors, `Uncaught page errors:\n${pageErrors.join('\n')}`).toEqual([]);
    expect(apiErrors, `Unexpected /api/* 4xx/5xx responses:\n${apiErrors.join('\n')}`).toEqual([]);
    expect(consoleErrors, `Console errors:\n${consoleErrors.join('\n')}`).toEqual([]);
  },
});

export { expect };
