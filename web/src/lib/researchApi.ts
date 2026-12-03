import { request } from './api';
import type { WatchlistItem } from './types';
import type {
  AnalystAction,
  AnalystRating,
  AppSettings,
  AssetFilingsResponse,
  AssetRunwayResponse,
  AssetThesis,
  BiotechMatrixRow,
  Conviction,
  FilingCategory,
  FilingsSyncResponse,
  NoteCategory,
  ResearchNote,
  ResearchOverviewRow,
  ThesisResponse,
  ThesisStance,
  WatchlistSummary,
} from './researchTypes';

export const researchApi = {
  // ---- Multiple Watchlists ----
  listWatchlists: () => request<WatchlistSummary[]>('/api/watchlists'),

  createWatchlist: (name: string) =>
    request<WatchlistSummary>('/api/watchlists', {
      method: 'POST',
      body: JSON.stringify({ name }),
    }),

  renameWatchlist: (id: string, name: string) =>
    request<WatchlistSummary>(`/api/watchlists/${id}`, {
      method: 'PATCH',
      body: JSON.stringify({ name }),
    }),

  deleteWatchlist: (id: string) =>
    request<void>(`/api/watchlists/${id}`, { method: 'DELETE' }),

  listWatchlistItems: (
    watchlistId: string,
    opts: { offline?: boolean; ttlSecs?: number } = {},
  ) => {
    const qs = new URLSearchParams();
    if (opts.offline) qs.set('offline', 'true');
    if (opts.ttlSecs !== undefined) qs.set('ttl_secs', String(opts.ttlSecs));
    const suffix = qs.toString() ? `?${qs}` : '';
    return request<WatchlistItem[]>(`/api/watchlists/${watchlistId}/items${suffix}`);
  },

  addWatchlistItem: (
    watchlistId: string,
    payload: { asset_id?: string; symbol?: string; exchange?: string },
  ) =>
    request<WatchlistItem>(`/api/watchlists/${watchlistId}/items`, {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  removeWatchlistItem: (watchlistId: string, assetId: string) =>
    request<void>(`/api/watchlists/${watchlistId}/items/${assetId}`, {
      method: 'DELETE',
    }),

  // ---- Living Thesis ----
  getThesis: (assetId: string) =>
    request<ThesisResponse>(`/api/assets/${assetId}/thesis`),

  saveThesis: (
    assetId: string,
    payload: {
      stance: ThesisStance;
      conviction: Conviction;
      fair_value?: string | null;
      body_md: string;
    },
  ) =>
    request<AssetThesis>(`/api/assets/${assetId}/thesis`, {
      method: 'PUT',
      body: JSON.stringify(payload),
    }),

  // ---- Dated Research Journal ----
  listNotes: (assetId: string, category?: NoteCategory | 'all') => {
    const qs = category && category !== 'all' ? `?category=${encodeURIComponent(category)}` : '';
    return request<ResearchNote[]>(`/api/assets/${assetId}/notes${qs}`);
  },

  createNote: (
    assetId: string,
    payload: {
      note_date?: string;
      category: NoteCategory;
      title: string;
      body_md: string;
      filing_accession?: string;
    },
  ) =>
    request<ResearchNote>(`/api/assets/${assetId}/notes`, {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  updateNote: (
    noteId: string,
    payload: {
      note_date?: string;
      category?: NoteCategory;
      title?: string;
      body_md?: string;
    },
  ) =>
    request<ResearchNote>(`/api/notes/${noteId}`, {
      method: 'PATCH',
      body: JSON.stringify(payload),
    }),

  deleteNote: (noteId: string) =>
    request<void>(`/api/notes/${noteId}`, { method: 'DELETE' }),

  // ---- Per-Bank Analyst Ratings ----
  listAnalystRatings: (assetId: string) =>
    request<AnalystRating[]>(`/api/assets/${assetId}/analyst-ratings`),

  createAnalystRating: (
    assetId: string,
    payload: {
      firm: string;
      rating: string;
      action: AnalystAction;
      price_target?: string | null;
      prior_price_target?: string | null;
      rating_date?: string;
      notes?: string;
    },
  ) =>
    request<AnalystRating>(`/api/assets/${assetId}/analyst-ratings`, {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  deleteAnalystRating: (ratingId: string) =>
    request<void>(`/api/analyst-ratings/${ratingId}`, { method: 'DELETE' }),

  // ---- Research Hub Overview & Biotech Matrix ----
  getResearchOverview: () =>
    request<ResearchOverviewRow[]>('/api/research/overview'),

  getResearchMatrix: () =>
    request<BiotechMatrixRow[]>('/api/research/matrix'),

  // ---- Phase 6B: SEC EDGAR Filings, CIK & Cash Runway ----
  getFilings: (
    assetId: string,
    opts: { category?: FilingCategory | 'all'; limit?: number } = {},
  ) => {
    const qs = new URLSearchParams();
    if (opts.category && opts.category !== 'all') qs.set('category', opts.category);
    if (opts.limit !== undefined) qs.set('limit', String(opts.limit));
    const suffix = qs.toString() ? `?${qs}` : '';
    return request<AssetFilingsResponse>(`/api/assets/${assetId}/filings${suffix}`);
  },

  syncFilings: (assetId: string, cik?: string) =>
    request<FilingsSyncResponse>(`/api/assets/${assetId}/filings/sync`, {
      method: 'POST',
      body: JSON.stringify(cik ? { cik } : {}),
    }),

  setSecCik: (assetId: string, cik: string | null) =>
    request<{ asset_id: string; cik: string | null }>(
      `/api/assets/${assetId}/external-ids/sec-cik`,
      {
        method: 'PUT',
        body: JSON.stringify({ cik }),
      },
    ),

  getRunway: (assetId: string) =>
    request<AssetRunwayResponse>(`/api/assets/${assetId}/runway`),

  saveRunwayOverrides: (
    assetId: string,
    payload: {
      reporting_currency?: string | null;
      override_cash?: string | null;
      override_quarterly_burn?: string | null;
      stated_runway_note?: string | null;
      shelf_atm_notes?: string | null;
    },
  ) =>
    request<AssetRunwayResponse>(`/api/assets/${assetId}/runway`, {
      method: 'PUT',
      body: JSON.stringify(payload),
    }),

  syncRunway: (assetId: string, cik?: string) =>
    request<AssetRunwayResponse>(`/api/assets/${assetId}/runway/sync`, {
      method: 'POST',
      body: JSON.stringify(cik ? { cik } : {}),
    }),

  // ---- App Settings ----
  getSettings: () => request<AppSettings>('/api/settings'),

  saveSettings: (payload: { sec_user_agent?: string; openfigi_api_key?: string }) =>
    request<AppSettings>('/api/settings', {
      method: 'PUT',
      body: JSON.stringify(payload),
    }),
};
