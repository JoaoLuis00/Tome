import { request } from './api';
import type { WatchlistItem } from './types';
import type {
  AlertCheckReport,
  AlertKind,
  AlertPolicy,
  AlertScope,
  AlertsListResponse,
  AnalystAction,
  AnalystRating,
  AppSettings,
  AssetCatalystRow,
  AssetFeed,
  AssetFilingsResponse,
  AssetPressReleasesResponse,
  AssetProgramsResponse,
  AssetRunwayResponse,
  AssetThesis,
  BiotechMatrixRow,
  Catalyst,
  CatalystImpact,
  CatalystOutcome,
  CatalystType,
  ClinicalTrial,
  ClinicalTrialSearchHit,
  CommandPaletteIndex,
  Conviction,
  CrossPortfolioCatalystRow,
  CusipTickerMapping,
  DatePrecision,
  DiscoveryCandidateState,
  DiscoveryFeedKind,
  DiscoveryRadarResponse,
  DiscoverySyncResponse,
  DrugModality,
  DrugProgram,
  EndpointHardness,
  ExtractFilingReadoutRequest,
  ExtractFilingReadoutResponse,
  FdaDrugLabel,
  FilingCategory,
  FilingDocumentsResponse,
  FilingsSyncResponse,
  FundCategory,
  FundHoldingsResponse,
  FundSearchHit,
  FundSyncResponse,
  ImportCtGovReadoutsResponse,
  InvestmentScorecard,
  LiteraturePaper,
  LiteratureSearchHit,
  NoteCategory,
  NotificationChannel,
  NotificationChannelKind,
  OpenFdaSearchHit,
  OpenFdaSearchResponse,
  OpenTargetsSearchHit,
  PreclinicalRigorChecklist,
  PressReleaseSyncReport,
  ProgramFdaLabelsResponse,
  ProgramLandscapeResponse,
  ProgramStage,
  ProgramTargetBadge,
  ProgramTranslationalResponse,
  PublicationSource,
  QuickScreenRequest,
  QuickScreenResponse,
  ReadoutAnalysisPopulation,
  ReadoutArmResult,
  ReadoutEndpointType,
  ReadoutSource,
  ResearchNote,
  ResearchOverviewRow,
  SmartMoneyConsensusResponse,
  SyncLiteratureResponse,
  TargetActionType,
  TargetDetailResponse,
  TargetHubResponse,
  TherapeuticArea,
  ThesisResponse,
  ThesisStance,
  TickerFundOwnershipSummary,
  TrackedFund,
  TrackedFundSummary,
  TrialProtocolDetails,
  TrialReadout,
  TrialReadoutsResponse,
  TrialRevision,
  TrialsSyncResponse,
  UpsertDiscoveryStateRequest,
  UpsertScorecardOverrideRequest,
  WatchlistSummary,
  WeeklyDigestReport,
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
      program_id?: string;
      catalyst_id?: string;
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
      filing_accession?: string;
      program_id?: string;
      catalyst_id?: string;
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

  getFilingDocuments: (assetId: string, accession: string) =>
    request<FilingDocumentsResponse>(
      `/api/assets/${assetId}/filings/${encodeURIComponent(accession)}/documents`,
    ),

  fetchFilingDocuments: (assetId: string, accession: string) =>
    request<FilingDocumentsResponse>(
      `/api/assets/${assetId}/filings/${encodeURIComponent(accession)}/fetch-documents`,
      { method: 'POST' },
    ),

  extractFilingReadout: (
    assetId: string,
    accession: string,
    payload: ExtractFilingReadoutRequest,
  ) =>
    request<ExtractFilingReadoutResponse>(
      `/api/assets/${assetId}/filings/${encodeURIComponent(accession)}/extract-readout`,
      {
        method: 'POST',
        body: JSON.stringify(payload),
      },
    ),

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
      override_debt?: string | null;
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

  // ---- Phase 6C: Drug Pipeline, ClinicalTrials.gov & Catalysts ----
  listPrograms: (assetId: string) =>
    request<AssetProgramsResponse>(`/api/assets/${assetId}/programs`),

  createProgram: (
    assetId: string,
    payload: {
      name: string;
      modality?: DrugModality;
      mechanism_of_action?: string;
      indication?: string;
      therapeutic_area?: TherapeuticArea | null;
      stage?: ProgramStage;
      is_lead?: boolean;
      partner_name?: string | null;
      peak_sales_usd?: string | null;
      probability_of_success?: string | null;
      ownership_pct?: string | null;
      peak_sales_multiple?: string | null;
      notes?: string;
    },
  ) =>
    request<DrugProgram>(`/api/assets/${assetId}/programs`, {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  updateProgram: (
    programId: string,
    payload: {
      name?: string;
      modality?: DrugModality;
      mechanism_of_action?: string;
      indication?: string;
      therapeutic_area?: TherapeuticArea | null;
      stage?: ProgramStage;
      is_lead?: boolean;
      partner_name?: string | null;
      peak_sales_usd?: string | null;
      probability_of_success?: string | null;
      ownership_pct?: string | null;
      peak_sales_multiple?: string | null;
      notes?: string;
    },
  ) =>
    request<DrugProgram>(`/api/programs/${programId}`, {
      method: 'PATCH',
      body: JSON.stringify(payload),
    }),

  deleteProgram: (programId: string) =>
    request<void>(`/api/programs/${programId}`, { method: 'DELETE' }),

  searchClinicalTrials: (opts: { q?: string; sponsor?: string; limit?: number }) => {
    const qs = new URLSearchParams();
    if (opts.q?.trim()) qs.set('q', opts.q.trim());
    if (opts.sponsor?.trim()) qs.set('sponsor', opts.sponsor.trim());
    if (opts.limit !== undefined) qs.set('limit', String(opts.limit));
    return request<ClinicalTrialSearchHit[]>(`/api/clinicaltrials/search?${qs}`);
  },

  listTrials: (assetId: string) =>
    request<ClinicalTrial[]>(`/api/assets/${assetId}/trials`),

  trackTrial: (
    assetId: string,
    payload: {
      nct_id: string;
      program_id?: string | null;
      brief_title?: string;
      phase?: string;
      overall_status?: string;
      conditions?: string[];
      interventions?: string[];
      enrollment?: number | null;
      primary_completion_date?: string | null;
      primary_completion_precision?: DatePrecision | null;
      completion_date?: string | null;
      protocol?: TrialProtocolDetails | null;
      notes?: string;
    },
  ) =>
    request<ClinicalTrial>(`/api/assets/${assetId}/trials`, {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  updateTrial: (
    trialId: string,
    payload: {
      program_id?: string | null;
      endpoint_hardness_override?: EndpointHardness | null;
      notes?: string;
    },
  ) =>
    request<ClinicalTrial>(`/api/trials/${trialId}`, {
      method: 'PATCH',
      body: JSON.stringify(payload),
    }),

  listTrialRevisions: (trialId: string, limit = 50) =>
    request<TrialRevision[]>(`/api/trials/${trialId}/revisions?limit=${limit}`),

  getProgramLandscape: (
    programId: string,
    opts: {
      condition?: string;
      terms?: string;
      statuses?: string[];
      phases?: string[];
      limit?: number;
    } = {},
  ) => {
    const qs = new URLSearchParams();
    if (opts.condition !== undefined) qs.set('condition', opts.condition.trim());
    if (opts.terms !== undefined) qs.set('terms', opts.terms.trim());
    if (opts.statuses && opts.statuses.length > 0) qs.set('statuses', opts.statuses.join(','));
    if (opts.phases && opts.phases.length > 0) qs.set('phases', opts.phases.join(','));
    if (opts.limit !== undefined) qs.set('limit', String(opts.limit));
    const suffix = qs.toString() ? `?${qs}` : '';
    return request<ProgramLandscapeResponse>(`/api/programs/${programId}/landscape${suffix}`);
  },

  searchClinicalLandscape: (opts: {
    condition?: string;
    terms?: string;
    statuses?: string[];
    phases?: string[];
    limit?: number;
  }) => {
    const qs = new URLSearchParams();
    if (opts.condition?.trim()) qs.set('condition', opts.condition.trim());
    if (opts.terms?.trim()) qs.set('terms', opts.terms.trim());
    if (opts.statuses && opts.statuses.length > 0) qs.set('statuses', opts.statuses.join(','));
    if (opts.phases && opts.phases.length > 0) qs.set('phases', opts.phases.join(','));
    if (opts.limit !== undefined) qs.set('limit', String(opts.limit));
    return request<ProgramLandscapeResponse>(`/api/clinicaltrials/landscape?${qs}`);
  },

  syncTrials: (assetId: string) =>
    request<TrialsSyncResponse>(`/api/assets/${assetId}/trials/sync`, {
      method: 'POST',
    }),

  deleteTrial: (trialId: string) =>
    request<void>(`/api/trials/${trialId}`, { method: 'DELETE' }),

  listCrossPortfolioCatalysts: (
    opts: {
      scope?: 'all' | 'held' | 'watchlist';
      catalyst_type?: CatalystType | 'all';
      impact?: CatalystImpact | 'all';
      outcome?: CatalystOutcome | 'all';
      from?: string;
      to?: string;
      days?: number;
    } = {},
  ) => {
    const qs = new URLSearchParams();
    if (opts.scope && opts.scope !== 'all') qs.set('scope', opts.scope);
    if (opts.catalyst_type && opts.catalyst_type !== 'all')
      qs.set('catalyst_type', opts.catalyst_type);
    if (opts.impact && opts.impact !== 'all') qs.set('impact', opts.impact);
    if (opts.outcome && opts.outcome !== 'all') qs.set('outcome', opts.outcome);
    if (opts.from) qs.set('from', opts.from);
    if (opts.to) qs.set('to', opts.to);
    if (opts.days !== undefined) qs.set('days', String(opts.days));
    const suffix = qs.toString() ? `?${qs}` : '';
    return request<CrossPortfolioCatalystRow[]>(`/api/catalysts${suffix}`);
  },

  listAssetCatalysts: (assetId: string) =>
    request<AssetCatalystRow[]>(`/api/assets/${assetId}/catalysts`),

  createCatalyst: (
    assetId: string,
    payload: {
      title: string;
      catalyst_type?: CatalystType;
      date_precision: DatePrecision;
      target_date?: string | null;
      date_label?: string | null;
      impact?: CatalystImpact;
      outcome?: CatalystOutcome;
      outcome_notes?: string;
      program_id?: string | null;
      trial_id?: string | null;
      notes?: string;
    },
  ) =>
    request<Catalyst>(`/api/assets/${assetId}/catalysts`, {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  updateCatalyst: (
    catalystId: string,
    payload: {
      title?: string;
      catalyst_type?: CatalystType;
      date_precision?: DatePrecision;
      target_date?: string | null;
      date_label?: string | null;
      impact?: CatalystImpact;
      outcome?: CatalystOutcome;
      outcome_notes?: string;
      program_id?: string | null;
      trial_id?: string | null;
      notes?: string;
    },
  ) =>
    request<Catalyst>(`/api/catalysts/${catalystId}`, {
      method: 'PATCH',
      body: JSON.stringify(payload),
    }),

  deleteCatalyst: (catalystId: string) =>
    request<void>(`/api/catalysts/${catalystId}`, { method: 'DELETE' }),

  // ---- Specialist Hedge Funds (13F) ----
  listFunds: () => request<TrackedFundSummary[]>('/api/funds'),

  createFund: (payload: {
    cik: string;
    name: string;
    short_name?: string;
    category?: FundCategory;
    enabled?: boolean;
  }) =>
    request<TrackedFund>('/api/funds', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  updateFund: (
    fundId: string,
    payload: {
      name?: string;
      short_name?: string;
      category?: FundCategory;
      enabled?: boolean;
    },
  ) =>
    request<TrackedFund>(`/api/funds/${fundId}`, {
      method: 'PATCH',
      body: JSON.stringify(payload),
    }),

  deleteFund: (fundId: string) =>
    request<void>(`/api/funds/${fundId}`, { method: 'DELETE' }),

  searchFunds: (q: string) =>
    request<FundSearchHit[]>(`/api/funds/search?q=${encodeURIComponent(q)}`),

  syncFund: (fundId: string, quarters = 4) =>
    request<FundSyncResponse>(`/api/funds/${fundId}/sync?quarters=${quarters}`, {
      method: 'POST',
    }),

  getFundHoldings: (fundId: string, period?: string | null) => {
    const qs = period ? `?period=${encodeURIComponent(period)}` : '';
    return request<FundHoldingsResponse>(`/api/funds/${fundId}/holdings${qs}`);
  },

  getFundsConsensus: (equityOnly = true) =>
    request<SmartMoneyConsensusResponse>(`/api/funds/consensus?equity_only=${equityOnly}`),

  putCusipMapping: (
    cusip: string,
    payload: { ticker?: string | null; exchange?: string | null; name?: string | null },
  ) =>
    request<CusipTickerMapping>(`/api/funds/cusip-map/${encodeURIComponent(cusip)}`, {
      method: 'PUT',
      body: JSON.stringify(payload),
    }),

  getAssetFundOwnership: (assetId: string) =>
    request<TickerFundOwnershipSummary>(`/api/assets/${assetId}/fund-ownership`),

  // ---- Press Releases, Alerts, Digest & Channels (6E) ----
  listPressReleases: (assetId: string, limit = 50) =>
    request<AssetPressReleasesResponse>(`/api/assets/${assetId}/press-releases?limit=${limit}`),

  syncPressReleases: (assetId: string) =>
    request<PressReleaseSyncReport>(`/api/assets/${assetId}/press-releases/sync`, {
      method: 'POST',
    }),

  getAssetFeed: (assetId: string) => request<AssetFeed>(`/api/assets/${assetId}/feed`),

  putAssetFeed: (assetId: string, irRssUrl: string | null) =>
    request<AssetFeed>(`/api/assets/${assetId}/feed`, {
      method: 'PUT',
      body: JSON.stringify({ ir_rss_url: irRssUrl }),
    }),

  listAlerts: (opts?: {
    unread_only?: boolean;
    kind?: AlertKind | '';
    scope?: AlertScope | '';
    limit?: number;
  }) => {
    const params = new URLSearchParams();
    if (opts?.unread_only) params.set('unread_only', 'true');
    if (opts?.kind) params.set('kind', opts.kind);
    if (opts?.scope) params.set('scope', opts.scope);
    if (opts?.limit) params.set('limit', String(opts.limit));
    const qs = params.toString();
    return request<AlertsListResponse>(`/api/alerts${qs ? `?${qs}` : ''}`);
  },

  markAlertRead: (alertId: string) =>
    request<{ marked: number; unread_count: number }>(`/api/alerts/${alertId}/read`, {
      method: 'POST',
    }),

  markAllAlertsRead: () =>
    request<{ marked: number; unread_count: number }>('/api/alerts/read-all', {
      method: 'POST',
    }),

  checkAlerts: (payload?: { notify?: boolean; sync_feeds?: boolean }) =>
    request<AlertCheckReport>('/api/alerts/check', {
      method: 'POST',
      body: JSON.stringify(payload ?? { notify: true, sync_feeds: true }),
    }),

  previewWeeklyDigest: (days?: number) => {
    const qs = days ? `?days=${days}` : '';
    return request<WeeklyDigestReport>(`/api/alerts/digest${qs}`);
  },

  sendWeeklyDigest: (days?: number) => {
    const qs = days ? `?days=${days}` : '';
    return request<WeeklyDigestReport>(`/api/alerts/digest/send${qs}`, { method: 'POST' });
  },

  getAlertPolicies: () => request<{ policies: AlertPolicy[] }>('/api/alert-policies'),

  putAlertPolicies: (policies: AlertPolicy[]) =>
    request<{ policies: AlertPolicy[] }>('/api/alert-policies', {
      method: 'PUT',
      body: JSON.stringify({ policies }),
    }),

  listNotificationChannels: () => request<NotificationChannel[]>('/api/notification-channels'),

  createNotificationChannel: (payload: {
    name: string;
    kind: NotificationChannelKind;
    config_json: string;
    enabled: boolean;
  }) =>
    request<NotificationChannel>('/api/notification-channels', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  updateNotificationChannel: (
    id: string,
    payload: { name?: string; config_json?: string; enabled?: boolean },
  ) =>
    request<NotificationChannel>(`/api/notification-channels/${id}`, {
      method: 'PATCH',
      body: JSON.stringify(payload),
    }),

  deleteNotificationChannel: (id: string) =>
    request<void>(`/api/notification-channels/${id}`, { method: 'DELETE' }),

  testNotificationChannel: (id: string) =>
    request<{ ok: boolean; message: string }>(`/api/notification-channels/${id}/test`, {
      method: 'POST',
    }),

  dossierExportUrl: (assetId: string, format: 'md' | 'json') =>
    `/api/assets/${assetId}/dossier?format=${format}`,

  // ---- Command Palette ----
  getCommandPalette: () => request<CommandPaletteIndex>('/api/command-palette'),

  // ---- App Settings ----
  getSettings: () => request<AppSettings>('/api/settings'),

  saveSettings: (payload: Partial<Record<keyof AppSettings, string>>) =>
    request<AppSettings>('/api/settings', {
      method: 'PUT',
      body: JSON.stringify(payload),
    }),

  // ---- Phase 7B: Target Biology (Open Targets) ----
  listTargets: () => request<TargetHubResponse>('/api/targets'),

  getTarget: (targetId: string) => request<TargetDetailResponse>(`/api/targets/${targetId}`),

  createTarget: (payload: {
    hgnc_symbol: string;
    name?: string;
    ensembl_id?: string | null;
    uniprot_id?: string | null;
    pathway?: string | null;
    biology_summary?: string;
    auto_sync?: boolean;
  }) =>
    request<TargetDetailResponse>('/api/targets', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  updateTarget: (
    targetId: string,
    payload: {
      name?: string;
      ensembl_id?: string | null;
      uniprot_id?: string | null;
      pathway?: string | null;
      biology_summary?: string;
    },
  ) =>
    request<TargetDetailResponse>(`/api/targets/${targetId}`, {
      method: 'PATCH',
      body: JSON.stringify(payload),
    }),

  deleteTarget: (targetId: string) =>
    request<void>(`/api/targets/${targetId}`, { method: 'DELETE' }),

  searchOpenTargets: (q: string, limit = 10) => {
    const qs = new URLSearchParams({ q: q.trim(), limit: String(limit) });
    return request<OpenTargetsSearchHit[]>(`/api/opentargets/search?${qs}`);
  },

  syncTarget: (targetId: string) =>
    request<TargetDetailResponse>(`/api/targets/${targetId}/sync`, {
      method: 'POST',
    }),

  listProgramTargets: (programId: string) =>
    request<ProgramTargetBadge[]>(`/api/programs/${programId}/targets`),

  linkProgramTarget: (
    programId: string,
    payload: {
      target_id?: string;
      hgnc_symbol?: string;
      name?: string;
      ensembl_id?: string;
      pathway?: string;
      action_type?: TargetActionType;
      notes?: string;
    },
  ) =>
    request<ProgramTargetBadge[]>(`/api/programs/${programId}/targets`, {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  unlinkProgramTarget: (programId: string, targetId: string) =>
    request<void>(`/api/programs/${programId}/targets/${targetId}`, {
      method: 'DELETE',
    }),

  // ---- Phase 7B: Literature (Europe PMC) & Preclinical Rigor ----
  searchLiterature: (q: string, limit = 15) => {
    const qs = new URLSearchParams({ q: q.trim(), limit: String(limit) });
    return request<LiteratureSearchHit[]>(`/api/literature/search?${qs}`);
  },

  listLiterature: (
    opts: {
      asset_id?: string;
      program_id?: string;
      target_id?: string;
      nct_id?: string;
      limit?: number;
    } = {},
  ) => {
    const qs = new URLSearchParams();
    if (opts.asset_id) qs.set('asset_id', opts.asset_id);
    if (opts.program_id) qs.set('program_id', opts.program_id);
    if (opts.target_id) qs.set('target_id', opts.target_id);
    if (opts.nct_id) qs.set('nct_id', opts.nct_id);
    if (opts.limit !== undefined) qs.set('limit', String(opts.limit));
    const suffix = qs.toString() ? `?${qs}` : '';
    return request<LiteraturePaper[]>(`/api/literature${suffix}`);
  },

  saveLiterature: (payload: {
    external_key?: string;
    asset_id?: string | null;
    program_id?: string | null;
    target_id?: string | null;
    nct_id?: string | null;
    pmid?: string | null;
    pmcid?: string | null;
    doi?: string | null;
    source?: PublicationSource;
    title: string;
    authors?: string;
    journal?: string | null;
    pub_year?: number | null;
    published_date?: string | null;
    abstract_text?: string | null;
    cited_by_count?: number;
    is_open_access?: boolean;
    is_preprint?: boolean;
    url?: string | null;
    query_tag?: string | null;
    preclinical_rigor?: PreclinicalRigorChecklist | null;
  }) =>
    request<LiteraturePaper>('/api/literature', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  syncLiterature: (payload: {
    asset_id?: string;
    program_id?: string;
    target_id?: string;
    nct_id?: string;
    query?: string;
    limit?: number;
  }) =>
    request<SyncLiteratureResponse>('/api/literature/sync', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  updateLiteratureRigor: (paperId: string, preclinical_rigor: PreclinicalRigorChecklist | null) =>
    request<LiteraturePaper>(`/api/literature/${paperId}`, {
      method: 'PATCH',
      body: JSON.stringify({ preclinical_rigor }),
    }),

  deleteLiterature: (paperId: string) =>
    request<void>(`/api/literature/${paperId}`, { method: 'DELETE' }),

  // ---- Phase 7C: Readout Auditor, Translational Matrix & openFDA ----
  listTrialReadouts: (trialId: string) =>
    request<TrialReadoutsResponse>(`/api/trials/${trialId}/readouts`),

  createTrialReadout: (
    trialId: string,
    payload: {
      title: string;
      readout_date?: string | null;
      source?: ReadoutSource;
      source_url?: string | null;
      is_interim?: boolean;
      primary_endpoint_name?: string;
      endpoint_type?: ReadoutEndpointType;
      analysis_population?: ReadoutAnalysisPopulation;
      effect_size_label?: string;
      hazard_ratio?: string | null;
      ci_lower?: string | null;
      ci_upper?: string | null;
      p_value?: string | null;
      p_value_is_nominal?: boolean;
      alpha_threshold?: string | null;
      multiplicity_adjusted?: boolean;
      primary_endpoint_met?: boolean | null;
      arms?: ReadoutArmResult[];
      raw_notes?: string;
    },
  ) =>
    request<TrialReadout>(`/api/trials/${trialId}/readouts`, {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  updateTrialReadout: (
    readoutId: string,
    payload: {
      title: string;
      readout_date?: string | null;
      source?: ReadoutSource;
      source_url?: string | null;
      is_interim?: boolean;
      primary_endpoint_name?: string;
      endpoint_type?: ReadoutEndpointType;
      analysis_population?: ReadoutAnalysisPopulation;
      effect_size_label?: string;
      hazard_ratio?: string | null;
      ci_lower?: string | null;
      ci_upper?: string | null;
      p_value?: string | null;
      p_value_is_nominal?: boolean;
      alpha_threshold?: string | null;
      multiplicity_adjusted?: boolean;
      primary_endpoint_met?: boolean | null;
      arms?: ReadoutArmResult[];
      raw_notes?: string;
    },
  ) =>
    request<TrialReadout>(`/api/readouts/${readoutId}`, {
      method: 'PATCH',
      body: JSON.stringify(payload),
    }),

  deleteTrialReadout: (readoutId: string) =>
    request<void>(`/api/readouts/${readoutId}`, { method: 'DELETE' }),

  importCtGovReadouts: (trialId: string) =>
    request<ImportCtGovReadoutsResponse>(`/api/trials/${trialId}/readouts/import-ctgov`, {
      method: 'POST',
    }),

  getProgramTranslational: (programId: string) =>
    request<ProgramTranslationalResponse>(`/api/programs/${programId}/translational`),

  putProgramTranslational: (
    programId: string,
    payload: {
      species_homology_score?: number | null;
      species_homology_notes?: string;
      pk_pd_engagement_score?: number | null;
      pk_pd_engagement_notes?: string;
      biomarker_bridge_score?: number | null;
      biomarker_bridge_notes?: string;
      human_genetics_score?: number | null;
      human_genetics_notes?: string;
      safety_margin_score?: number | null;
      safety_margin_notes?: string;
    },
  ) =>
    request<ProgramTranslationalResponse>(`/api/programs/${programId}/translational`, {
      method: 'PUT',
      body: JSON.stringify(payload),
    }),

  searchOpenFda: (q: string, limit = 10) => {
    const params = new URLSearchParams({ q, limit: String(limit) });
    return request<OpenFdaSearchResponse>(`/api/openfda/search?${params.toString()}`);
  },

  listProgramFdaLabels: (programId: string) =>
    request<ProgramFdaLabelsResponse>(`/api/programs/${programId}/fda-labels`),

  pinProgramFdaLabel: (
    programId: string,
    payload: OpenFdaSearchHit & { is_soc_benchmark?: boolean; notes?: string },
  ) =>
    request<FdaDrugLabel>(`/api/programs/${programId}/fda-labels`, {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  updateFdaLabel: (labelId: string, payload: { is_soc_benchmark?: boolean; notes?: string }) =>
    request<FdaDrugLabel>(`/api/fda-labels/${labelId}`, {
      method: 'PATCH',
      body: JSON.stringify(payload),
    }),

  deleteFdaLabel: (labelId: string) =>
    request<void>(`/api/fda-labels/${labelId}`, { method: 'DELETE' }),

  // ---- 7-Rule Biotech Investment Scorecard ----
  getScorecard: (assetId: string, syncLandscape = false) =>
    request<InvestmentScorecard>(
      `/api/assets/${assetId}/scorecard${syncLandscape ? '?sync_landscape=true' : ''}`,
    ),

  putScorecardOverride: (
    assetId: string,
    ruleKey: string,
    payload: UpsertScorecardOverrideRequest,
  ) =>
    request<InvestmentScorecard>(`/api/assets/${assetId}/scorecard/${encodeURIComponent(ruleKey)}`, {
      method: 'PUT',
      body: JSON.stringify(payload),
    }),

  deleteScorecardOverride: (assetId: string, ruleKey: string) =>
    request<InvestmentScorecard>(
      `/api/assets/${assetId}/scorecard/${encodeURIComponent(ruleKey)}`,
      { method: 'DELETE' },
    ),

  // ---- Opportunity Discovery Radar ----
  getDiscoveryRadar: (opts?: { feed?: DiscoveryFeedKind | 'all'; includeHidden?: boolean }) => {
    const qs = new URLSearchParams();
    if (opts?.feed && opts.feed !== 'all') qs.set('feed', opts.feed);
    if (opts?.includeHidden) qs.set('include_hidden', 'true');
    const q = qs.toString();
    return request<DiscoveryRadarResponse>(`/api/research/discover${q ? `?${q}` : ''}`);
  },

  syncDiscoveryFeeds: () =>
    request<DiscoverySyncResponse>('/api/research/discover/sync', { method: 'POST' }),

  quickScreenCandidate: (payload: QuickScreenRequest) =>
    request<QuickScreenResponse>('/api/research/discover/quick-screen', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  setDiscoveryState: (candidateKey: string, payload: UpsertDiscoveryStateRequest) =>
    request<DiscoveryCandidateState>(
      `/api/research/discover/state/${encodeURIComponent(candidateKey)}`,
      {
        method: 'PUT',
        body: JSON.stringify(payload),
      },
    ),

  clearDiscoveryState: (candidateKey: string) =>
    request<void>(`/api/research/discover/state/${encodeURIComponent(candidateKey)}`, {
      method: 'DELETE',
    }),
};
