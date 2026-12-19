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

export function withQuery(
  path: string,
  params?: Record<string, string | number | boolean | null | undefined>,
): string {
  if (!params) return path;
  const qs = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) {
    if (v !== undefined && v !== null && v !== '') qs.set(k, String(v));
  }
  const s = qs.toString();
  return s ? `${path}?${s}` : path;
}

const send = <T>(method: string, path: string, body?: unknown): Promise<T> =>
  request<T>(path, body === undefined ? { method } : { method, body: JSON.stringify(body) });

export const post = <T>(path: string, body?: unknown) => send<T>('POST', path, body);
export const put = <T>(path: string, body?: unknown) => send<T>('PUT', path, body);
export const patch = <T>(path: string, body?: unknown) => send<T>('PATCH', path, body);
export const del = <T = void>(path: string) => send<T>('DELETE', path);

export const api = {
  listPortfolios: () => request<Portfolio[]>('/api/portfolios'),

  createPortfolio: (name: string, base_currency: Currency) =>
    post<Portfolio>('/api/portfolios', { name, base_currency }),

  renamePortfolio: (id: string, name: string) =>
    patch<Portfolio>(`/api/portfolios/${id}`, { name }),

  deletePortfolio: (id: string) => del(`/api/portfolios/${id}`),

  getHoldings: (portfolioId: string, includeClosed = false) =>
    request<HoldingsResponse>(
      `/api/portfolios/${portfolioId}/holdings?include_closed=${includeClosed}`,
    ),

  getSnapshot: (
    portfolioId: string,
    opts: { offline?: boolean; ttlSecs?: number } = {},
  ) =>
    request<SnapshotResponse>(
      withQuery(`/api/portfolios/${portfolioId}/snapshot`, {
        offline: opts.offline || undefined,
        ttl_secs: opts.ttlSecs,
      }),
    ),

  getPerformance: (
    portfolioId: string,
    opts: { range?: PerformanceRange; offline?: boolean; ttlMins?: number } = {},
  ) =>
    request<PerformanceResponse>(
      withQuery(`/api/portfolios/${portfolioId}/performance`, {
        range: opts.range,
        offline: opts.offline || undefined,
        ttl_mins: opts.ttlMins,
      }),
    ),

  listTransactions: (portfolioId: string, assetId?: string) =>
    request<TransactionEntry[]>(
      withQuery(`/api/portfolios/${portfolioId}/transactions`, { asset_id: assetId }),
    ),

  createTransaction: (portfolioId: string, payload: CreateTransactionPayload) =>
    post<unknown>(`/api/portfolios/${portfolioId}/transactions`, payload),

  deleteTransaction: (portfolioId: string, txId: string) =>
    del(`/api/portfolios/${portfolioId}/transactions/${txId}`),

  listAssets: () => request<Asset[]>('/api/assets'),

  searchAssets: (q: string, limit = 8) =>
    request<SearchResult[]>(withQuery('/api/assets/search', { q, limit })),

  lookupAsset: (symbol: string) =>
    request<AssetMetadata>(withQuery('/api/assets/lookup', { symbol })),

  createAsset: (symbol: string) => post<Asset>('/api/assets', { symbol }),

  getAssetQuote: (assetId: string, opts: { offline?: boolean; ttlSecs?: number } = {}) =>
    request<AssetQuoteResponse>(
      withQuery(`/api/assets/${assetId}/quote`, {
        offline: opts.offline || undefined,
        ttl_secs: opts.ttlSecs,
      }),
    ),

  getAssetHistory: (assetId: string, range: ChartRange, offline = false) =>
    request<AssetHistoryResponse>(
      withQuery(`/api/assets/${assetId}/history`, { range, offline: offline || undefined }),
    ),

  getAssetFundamentals: (
    assetId: string,
    opts: { offline?: boolean; ttlSecs?: number } = {},
  ) =>
    request<AssetFundamentalsResponse>(
      withQuery(`/api/assets/${assetId}/fundamentals`, {
        offline: opts.offline || undefined,
        ttl_secs: opts.ttlSecs,
      }),
    ),

  listWatchlist: (opts: { offline?: boolean; ttlSecs?: number } = {}) =>
    request<WatchlistItem[]>(
      withQuery('/api/watchlist', {
        offline: opts.offline || undefined,
        ttl_secs: opts.ttlSecs,
      }),
    ),

  addWatchlist: (payload: { asset_id?: string; symbol?: string }) =>
    post<WatchlistItem>('/api/watchlist', payload),

  removeWatchlist: (assetId: string) => del(`/api/watchlist/${assetId}`),
};
