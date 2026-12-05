import type {
  Asset,
  AssetFundamentalsResponse,
  AssetHistoryResponse,
  AssetMetadata,
  AssetQuoteResponse,
  ChartRange,
  CreateTransactionPayload,
  Currency,
  HoldingsResponse,
  PerformanceRange,
  PerformanceResponse,
  Portfolio,
  SearchResult,
  SnapshotResponse,
  TransactionEntry,
  WatchlistItem,
} from './types';

export class ApiClientError extends Error {
  status: number;
  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}

export async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const headers = new Headers(init?.headers);
  if (init?.body && !headers.has('content-type')) {
    headers.set('content-type', 'application/json');
  }
  const res = await fetch(path, { ...init, headers });
  if (res.status === 204) return undefined as T;

  const text = await res.text();
  let parsed: unknown = null;
  if (text) {
    try {
      parsed = JSON.parse(text);
    } catch {
      parsed = { error: text };
    }
  }

  if (!res.ok) {
    const msg =
      typeof parsed === 'object' && parsed && 'error' in parsed
        ? String((parsed as { error: unknown }).error)
        : `HTTP ${res.status}`;
    throw new ApiClientError(res.status, msg);
  }
  return parsed as T;
}

export const api = {
  listPortfolios: () => request<Portfolio[]>('/api/portfolios'),

  createPortfolio: (name: string, base_currency: Currency) =>
    request<Portfolio>('/api/portfolios', {
      method: 'POST',
      body: JSON.stringify({ name, base_currency }),
    }),

  renamePortfolio: (id: string, name: string) =>
    request<Portfolio>(`/api/portfolios/${id}`, {
      method: 'PATCH',
      body: JSON.stringify({ name }),
    }),

  deletePortfolio: (id: string) =>
    request<void>(`/api/portfolios/${id}`, { method: 'DELETE' }),

  getHoldings: (portfolioId: string, includeClosed = false) =>
    request<HoldingsResponse>(
      `/api/portfolios/${portfolioId}/holdings?include_closed=${includeClosed}`,
    ),

  getSnapshot: (
    portfolioId: string,
    opts: { offline?: boolean; ttlSecs?: number } = {},
  ) => {
    const params = new URLSearchParams();
    if (opts.offline) params.set('offline', 'true');
    if (opts.ttlSecs !== undefined) params.set('ttl_secs', String(opts.ttlSecs));
    const qs = params.toString();
    return request<SnapshotResponse>(
      `/api/portfolios/${portfolioId}/snapshot${qs ? `?${qs}` : ''}`,
    );
  },

  getPerformance: (
    portfolioId: string,
    opts: { range?: PerformanceRange; offline?: boolean; ttlMins?: number } = {},
  ) => {
    const params = new URLSearchParams();
    if (opts.range) params.set('range', opts.range);
    if (opts.offline) params.set('offline', 'true');
    if (opts.ttlMins !== undefined) params.set('ttl_mins', String(opts.ttlMins));
    const qs = params.toString();
    return request<PerformanceResponse>(
      `/api/portfolios/${portfolioId}/performance${qs ? `?${qs}` : ''}`,
    );
  },

  listTransactions: (portfolioId: string, assetId?: string) => {
    const qs = assetId ? `?asset_id=${encodeURIComponent(assetId)}` : '';
    return request<TransactionEntry[]>(`/api/portfolios/${portfolioId}/transactions${qs}`);
  },

  createTransaction: (portfolioId: string, payload: CreateTransactionPayload) =>
    request<unknown>(`/api/portfolios/${portfolioId}/transactions`, {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  deleteTransaction: (portfolioId: string, txId: string) =>
    request<void>(`/api/portfolios/${portfolioId}/transactions/${txId}`, {
      method: 'DELETE',
    }),

  listAssets: () => request<Asset[]>('/api/assets'),

  searchAssets: (q: string, limit = 8) =>
    request<SearchResult[]>(
      `/api/assets/search?q=${encodeURIComponent(q)}&limit=${limit}`,
    ),

  lookupAsset: (symbol: string) =>
    request<AssetMetadata>(`/api/assets/lookup?symbol=${encodeURIComponent(symbol)}`),

  createAsset: (symbol: string) =>
    request<Asset>('/api/assets', {
      method: 'POST',
      body: JSON.stringify({ symbol }),
    }),

  getAssetQuote: (assetId: string, opts: { offline?: boolean; ttlSecs?: number } = {}) => {
    const params = new URLSearchParams();
    if (opts.offline) params.set('offline', 'true');
    if (opts.ttlSecs !== undefined) params.set('ttl_secs', String(opts.ttlSecs));
    const qs = params.toString();
    return request<AssetQuoteResponse>(
      `/api/assets/${assetId}/quote${qs ? `?${qs}` : ''}`,
    );
  },

  getAssetHistory: (assetId: string, range: ChartRange, offline = false) => {
    const params = new URLSearchParams({ range });
    if (offline) params.set('offline', 'true');
    return request<AssetHistoryResponse>(`/api/assets/${assetId}/history?${params}`);
  },

  getAssetFundamentals: (
    assetId: string,
    opts: { offline?: boolean; ttlSecs?: number } = {},
  ) => {
    const params = new URLSearchParams();
    if (opts.offline) params.set('offline', 'true');
    if (opts.ttlSecs !== undefined) params.set('ttl_secs', String(opts.ttlSecs));
    const qs = params.toString();
    return request<AssetFundamentalsResponse>(
      `/api/assets/${assetId}/fundamentals${qs ? `?${qs}` : ''}`,
    );
  },

  listWatchlist: (opts: { offline?: boolean; ttlSecs?: number } = {}) => {
    const params = new URLSearchParams();
    if (opts.offline) params.set('offline', 'true');
    if (opts.ttlSecs !== undefined) params.set('ttl_secs', String(opts.ttlSecs));
    const qs = params.toString();
    return request<WatchlistItem[]>(`/api/watchlist${qs ? `?${qs}` : ''}`);
  },

  addWatchlist: (payload: { asset_id?: string; symbol?: string }) =>
    request<WatchlistItem>('/api/watchlist', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  removeWatchlist: (assetId: string) =>
    request<void>(`/api/watchlist/${assetId}`, { method: 'DELETE' }),
};
