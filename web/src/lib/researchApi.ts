import { del, patch, post, put, request, withQuery } from './api';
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
  FundActivityResponse,
  FundCategory,
  MarketCalendarScopeFilter,
  MarketCatalystCalendarResponse,
  MarketCatalystStage,
  MarketCatalystSyncResponse,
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

  createWatchlist: (name: string) => post<WatchlistSummary>('/api/watchlists', { name }),

  renameWatchlist: (id: string, name: string) =>
    patch<WatchlistSummary>(`/api/watchlists/${id}`, { name }),

  deleteWatchlist: (id: string) => del(`/api/watchlists/${id}`),

  listWatchlistItems: (
    watchlistId: string,
    opts: { offline?: boolean; ttlSecs?: number } = {},
  ) =>
    request<WatchlistItem[]>(
      withQuery(`/api/watchlists/${watchlistId}/items`, {
        offline: opts.offline || undefined,
        ttl_secs: opts.ttlSecs,
      }),
    ),

  addWatchlistItem: (
    watchlistId: string,
    payload: { asset_id?: string; symbol?: string; exchange?: string },
  ) => post<WatchlistItem>(`/api/watchlists/${watchlistId}/items`, payload),

  removeWatchlistItem: (watchlistId: string, assetId: string) =>
    del(`/api/watchlists/${watchlistId}/items/${assetId}`),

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
  ) => put<AssetThesis>(`/api/assets/${assetId}/thesis`, payload),

  // ---- Dated Research Journal ----
  listNotes: (assetId: string, category?: NoteCategory | 'all') =>
    request<ResearchNote[]>(
      withQuery(`/api/assets/${assetId}/notes`, {
        category: category && category !== 'all' ? category : undefined,
      }),
    ),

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
  ) => post<ResearchNote>(`/api/assets/${assetId}/notes`, payload),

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
  ) => patch<ResearchNote>(`/api/notes/${noteId}`, payload),

  deleteNote: (noteId: string) => del(`/api/notes/${noteId}`),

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
  ) => post<AnalystRating>(`/api/assets/${assetId}/analyst-ratings`, payload),

  deleteAnalystRating: (ratingId: string) => del(`/api/analyst-ratings/${ratingId}`),

  // ---- Research Hub Overview & Biotech Matrix ----
  getResearchOverview: () =>
    request<ResearchOverviewRow[]>('/api/research/overview'),

  getResearchMatrix: () =>
    request<BiotechMatrixRow[]>('/api/research/matrix'),

  // ---- Phase 6B: SEC EDGAR Filings, CIK & Cash Runway ----
  getFilings: (
    assetId: string,
    opts: { category?: FilingCategory | 'all'; limit?: number } = {},
  ) =>
    request<AssetFilingsResponse>(
      withQuery(`/api/assets/${assetId}/filings`, {
        category: opts.category && opts.category !== 'all' ? opts.category : undefined,
        limit: opts.limit,
      }),
    ),

  syncFilings: (assetId: string, cik?: string) =>
    post<FilingsSyncResponse>(`/api/assets/${assetId}/filings/sync`, cik ? { cik } : {}),

  getFilingDocuments: (assetId: string, accession: string) =>
    request<FilingDocumentsResponse>(
      `/api/assets/${assetId}/filings/${encodeURIComponent(accession)}/documents`,
    ),

  fetchFilingDocuments: (assetId: string, accession: string) =>
    post<FilingDocumentsResponse>(
      `/api/assets/${assetId}/filings/${encodeURIComponent(accession)}/fetch-documents`,
    ),

  extractFilingReadout: (
    assetId: string,
    accession: string,
    payload: ExtractFilingReadoutRequest,
  ) =>
    post<ExtractFilingReadoutResponse>(
      `/api/assets/${assetId}/filings/${encodeURIComponent(accession)}/extract-readout`,
      payload,
    ),

  setSecCik: (assetId: string, cik: string | null) =>
    put<{ asset_id: string; cik: string | null }>(
      `/api/assets/${assetId}/external-ids/sec-cik`,
      { cik },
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
  ) => put<AssetRunwayResponse>(`/api/assets/${assetId}/runway`, payload),

  syncRunway: (assetId: string, cik?: string) =>
    post<AssetRunwayResponse>(`/api/assets/${assetId}/runway/sync`, cik ? { cik } : {}),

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
  ) => post<DrugProgram>(`/api/assets/${assetId}/programs`, payload),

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
  ) => patch<DrugProgram>(`/api/programs/${programId}`, payload),

  deleteProgram: (programId: string) => del(`/api/programs/${programId}`),

  searchClinicalTrials: (opts: { q?: string; sponsor?: string; limit?: number }) =>
    request<ClinicalTrialSearchHit[]>(
      withQuery('/api/clinicaltrials/search', {
        q: opts.q?.trim(),
        sponsor: opts.sponsor?.trim(),
        limit: opts.limit,
      }),
    ),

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
  ) => post<ClinicalTrial>(`/api/assets/${assetId}/trials`, payload),

  updateTrial: (
    trialId: string,
    payload: {
      program_id?: string | null;
      endpoint_hardness_override?: EndpointHardness | null;
      notes?: string;
    },
  ) => patch<ClinicalTrial>(`/api/trials/${trialId}`, payload),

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
  ) =>
    request<ProgramLandscapeResponse>(
      withQuery(`/api/programs/${programId}/landscape`, {
        condition: opts.condition?.trim(),
        terms: opts.terms?.trim(),
        statuses: opts.statuses?.length ? opts.statuses.join(',') : undefined,
        phases: opts.phases?.length ? opts.phases.join(',') : undefined,
        limit: opts.limit,
      }),
    ),

  searchClinicalLandscape: (opts: {
    condition?: string;
    terms?: string;
    statuses?: string[];
    phases?: string[];
    limit?: number;
  }) =>
    request<ProgramLandscapeResponse>(
      withQuery('/api/clinicaltrials/landscape', {
        condition: opts.condition?.trim(),
        terms: opts.terms?.trim(),
        statuses: opts.statuses?.length ? opts.statuses.join(',') : undefined,
        phases: opts.phases?.length ? opts.phases.join(',') : undefined,
        limit: opts.limit,
      }),
    ),

  syncTrials: (assetId: string) =>
    post<TrialsSyncResponse>(`/api/assets/${assetId}/trials/sync`),

  deleteTrial: (trialId: string) => del(`/api/trials/${trialId}`),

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
  ) =>
    request<CrossPortfolioCatalystRow[]>(
      withQuery('/api/catalysts', {
        scope: opts.scope && opts.scope !== 'all' ? opts.scope : undefined,
        catalyst_type:
          opts.catalyst_type && opts.catalyst_type !== 'all' ? opts.catalyst_type : undefined,
        impact: opts.impact && opts.impact !== 'all' ? opts.impact : undefined,
        outcome: opts.outcome && opts.outcome !== 'all' ? opts.outcome : undefined,
        from: opts.from,
        to: opts.to,
        days: opts.days,
      }),
    ),

  getMarketCatalystCalendar: (
    opts: {
      scope?: MarketCalendarScopeFilter;
      stage?: MarketCatalystStage | 'all';
      catalyst_type?: CatalystType | 'all';
      days?: number | null;
      from?: string;
      to?: string;
      specialist_only?: boolean;
      min_specialist_funds?: number;
      fund?: string;
      public_only?: boolean;
      include_resolved?: boolean;
      q?: string;
      limit?: number;
    } = {},
  ) =>
    request<MarketCatalystCalendarResponse>(
      withQuery('/api/catalysts/market', {
        scope: opts.scope && opts.scope !== 'market' ? opts.scope : undefined,
        stage: opts.stage && opts.stage !== 'all' ? opts.stage : undefined,
        catalyst_type:
          opts.catalyst_type && opts.catalyst_type !== 'all' ? opts.catalyst_type : undefined,
        days: opts.days ?? undefined,
        from: opts.from,
        to: opts.to,
        specialist_only: opts.specialist_only ? 'true' : undefined,
        min_specialist_funds:
          opts.min_specialist_funds && opts.min_specialist_funds > 0
            ? opts.min_specialist_funds
            : undefined,
        fund: opts.fund?.trim() ? opts.fund.trim() : undefined,
        public_only: opts.public_only ? 'true' : undefined,
        include_resolved: opts.include_resolved ? 'true' : undefined,
        q: opts.q?.trim() ? opts.q.trim() : undefined,
        limit: opts.limit,
      }),
    ),

  syncMarketCatalystCalendar: () =>
    post<MarketCatalystSyncResponse>('/api/catalysts/market/sync'),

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
  ) => post<Catalyst>(`/api/assets/${assetId}/catalysts`, payload),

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
  ) => patch<Catalyst>(`/api/catalysts/${catalystId}`, payload),

  deleteCatalyst: (catalystId: string) => del(`/api/catalysts/${catalystId}`),

  // ---- Specialist Hedge Funds (13F) ----
  listFunds: () => request<TrackedFundSummary[]>('/api/funds'),

  createFund: (payload: {
    cik: string;
    name: string;
    short_name?: string;
    category?: FundCategory;
    enabled?: boolean;
  }) => post<TrackedFund>('/api/funds', payload),

  updateFund: (
    fundId: string,
    payload: {
      name?: string;
      short_name?: string;
      category?: FundCategory;
      enabled?: boolean;
    },
  ) => patch<TrackedFund>(`/api/funds/${fundId}`, payload),

  deleteFund: (fundId: string) => del(`/api/funds/${fundId}`),

  searchFunds: (q: string) =>
    request<FundSearchHit[]>(withQuery('/api/funds/search', { q })),

  syncFund: (fundId: string, quarters = 4) =>
    post<FundSyncResponse>(`/api/funds/${fundId}/sync?quarters=${quarters}`),

  getFundHoldings: (fundId: string, period?: string | null) =>
    request<FundHoldingsResponse>(withQuery(`/api/funds/${fundId}/holdings`, { period })),

  getFundActivity: (fundId: string, quarters = 4) =>
    request<FundActivityResponse>(withQuery(`/api/funds/${fundId}/activity`, { quarters })),

  getFundsConsensus: (equityOnly = true) =>
    request<SmartMoneyConsensusResponse>(`/api/funds/consensus?equity_only=${equityOnly}`),

  putCusipMapping: (
    cusip: string,
    payload: { ticker?: string | null; exchange?: string | null; name?: string | null },
  ) => put<CusipTickerMapping>(`/api/funds/cusip-map/${encodeURIComponent(cusip)}`, payload),

  getAssetFundOwnership: (assetId: string) =>
    request<TickerFundOwnershipSummary>(`/api/assets/${assetId}/fund-ownership`),

  // ---- Press Releases, Alerts, Digest & Channels (6E) ----
  listPressReleases: (assetId: string, limit = 50) =>
    request<AssetPressReleasesResponse>(`/api/assets/${assetId}/press-releases?limit=${limit}`),

  syncPressReleases: (assetId: string) =>
    post<PressReleaseSyncReport>(`/api/assets/${assetId}/press-releases/sync`),

  getAssetFeed: (assetId: string) => request<AssetFeed>(`/api/assets/${assetId}/feed`),

  putAssetFeed: (assetId: string, irRssUrl: string | null) =>
    put<AssetFeed>(`/api/assets/${assetId}/feed`, { ir_rss_url: irRssUrl }),

  listAlerts: (opts?: {
    unread_only?: boolean;
    kind?: AlertKind | '';
    scope?: AlertScope | '';
    limit?: number;
  }) =>
    request<AlertsListResponse>(
      withQuery('/api/alerts', {
        unread_only: opts?.unread_only || undefined,
        kind: opts?.kind,
        scope: opts?.scope,
        limit: opts?.limit,
      }),
    ),

  markAlertRead: (alertId: string) =>
    post<{ marked: number; unread_count: number }>(`/api/alerts/${alertId}/read`),

  markAllAlertsRead: () =>
    post<{ marked: number; unread_count: number }>('/api/alerts/read-all'),

  checkAlerts: (payload?: { notify?: boolean; sync_feeds?: boolean }) =>
    post<AlertCheckReport>('/api/alerts/check', payload ?? { notify: true, sync_feeds: true }),

  previewWeeklyDigest: (days?: number) =>
    request<WeeklyDigestReport>(withQuery('/api/alerts/digest', { days })),

  sendWeeklyDigest: (days?: number) =>
    post<WeeklyDigestReport>(withQuery('/api/alerts/digest/send', { days })),

  getAlertPolicies: () => request<{ policies: AlertPolicy[] }>('/api/alert-policies'),

  putAlertPolicies: (policies: AlertPolicy[]) =>
    put<{ policies: AlertPolicy[] }>('/api/alert-policies', { policies }),

  listNotificationChannels: () => request<NotificationChannel[]>('/api/notification-channels'),

  createNotificationChannel: (payload: {
    name: string;
    kind: NotificationChannelKind;
    config_json: string;
    enabled: boolean;
  }) => post<NotificationChannel>('/api/notification-channels', payload),

  updateNotificationChannel: (
    id: string,
    payload: { name?: string; config_json?: string; enabled?: boolean },
  ) => patch<NotificationChannel>(`/api/notification-channels/${id}`, payload),

  deleteNotificationChannel: (id: string) => del(`/api/notification-channels/${id}`),

  testNotificationChannel: (id: string) =>
    post<{ ok: boolean; message: string }>(`/api/notification-channels/${id}/test`),

  dossierExportUrl: (assetId: string, format: 'md' | 'json') =>
    `/api/assets/${assetId}/dossier?format=${format}`,

  // ---- Command Palette ----
  getCommandPalette: () => request<CommandPaletteIndex>('/api/command-palette'),

  // ---- App Settings ----
  getSettings: () => request<AppSettings>('/api/settings'),

  saveSettings: (payload: Partial<Record<keyof AppSettings, string>>) =>
    put<AppSettings>('/api/settings', payload),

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
  }) => post<TargetDetailResponse>('/api/targets', payload),

  updateTarget: (
    targetId: string,
    payload: {
      name?: string;
      ensembl_id?: string | null;
      uniprot_id?: string | null;
      pathway?: string | null;
      biology_summary?: string;
    },
  ) => patch<TargetDetailResponse>(`/api/targets/${targetId}`, payload),

  deleteTarget: (targetId: string) => del(`/api/targets/${targetId}`),

  searchOpenTargets: (q: string, limit = 10) =>
    request<OpenTargetsSearchHit[]>(withQuery('/api/opentargets/search', { q: q.trim(), limit })),

  syncTarget: (targetId: string) =>
    post<TargetDetailResponse>(`/api/targets/${targetId}/sync`),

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
  ) => post<ProgramTargetBadge[]>(`/api/programs/${programId}/targets`, payload),

  unlinkProgramTarget: (programId: string, targetId: string) =>
    del(`/api/programs/${programId}/targets/${targetId}`),

  // ---- Phase 7B: Literature (Europe PMC) & Preclinical Rigor ----
  searchLiterature: (q: string, limit = 15) =>
    request<LiteratureSearchHit[]>(withQuery('/api/literature/search', { q: q.trim(), limit })),

  listLiterature: (
    opts: {
      asset_id?: string;
      program_id?: string;
      target_id?: string;
      nct_id?: string;
      limit?: number;
    } = {},
  ) => request<LiteraturePaper[]>(withQuery('/api/literature', opts)),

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
  }) => post<LiteraturePaper>('/api/literature', payload),

  syncLiterature: (payload: {
    asset_id?: string;
    program_id?: string;
    target_id?: string;
    nct_id?: string;
    query?: string;
    limit?: number;
  }) => post<SyncLiteratureResponse>('/api/literature/sync', payload),

  updateLiteratureRigor: (paperId: string, preclinical_rigor: PreclinicalRigorChecklist | null) =>
    patch<LiteraturePaper>(`/api/literature/${paperId}`, { preclinical_rigor }),

  deleteLiterature: (paperId: string) => del(`/api/literature/${paperId}`),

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
  ) => post<TrialReadout>(`/api/trials/${trialId}/readouts`, payload),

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
  ) => patch<TrialReadout>(`/api/readouts/${readoutId}`, payload),

  deleteTrialReadout: (readoutId: string) => del(`/api/readouts/${readoutId}`),

  importCtGovReadouts: (trialId: string) =>
    post<ImportCtGovReadoutsResponse>(`/api/trials/${trialId}/readouts/import-ctgov`),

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
  ) => put<ProgramTranslationalResponse>(`/api/programs/${programId}/translational`, payload),

  searchOpenFda: (q: string, limit = 10) =>
    request<OpenFdaSearchResponse>(withQuery('/api/openfda/search', { q, limit })),

  listProgramFdaLabels: (programId: string) =>
    request<ProgramFdaLabelsResponse>(`/api/programs/${programId}/fda-labels`),

  pinProgramFdaLabel: (
    programId: string,
    payload: OpenFdaSearchHit & { is_soc_benchmark?: boolean; notes?: string },
  ) => post<FdaDrugLabel>(`/api/programs/${programId}/fda-labels`, payload),

  updateFdaLabel: (labelId: string, payload: { is_soc_benchmark?: boolean; notes?: string }) =>
    patch<FdaDrugLabel>(`/api/fda-labels/${labelId}`, payload),

  deleteFdaLabel: (labelId: string) => del(`/api/fda-labels/${labelId}`),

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
    put<InvestmentScorecard>(`/api/assets/${assetId}/scorecard/${encodeURIComponent(ruleKey)}`, payload),

  deleteScorecardOverride: (assetId: string, ruleKey: string) =>
    del<InvestmentScorecard>(`/api/assets/${assetId}/scorecard/${encodeURIComponent(ruleKey)}`),

  // ---- Opportunity Discovery Radar ----
  getDiscoveryRadar: (opts?: {
    feed?: DiscoveryFeedKind | 'all';
    window?: string;
    publicOnly?: boolean;
    includeHidden?: boolean;
  }) =>
    request<DiscoveryRadarResponse>(
      withQuery('/api/research/discover', {
        feed: opts?.feed && opts.feed !== 'all' ? opts.feed : undefined,
        window: opts?.window && opts.window !== 'all' ? opts.window : undefined,
        public_only: opts?.publicOnly || undefined,
        include_hidden: opts?.includeHidden || undefined,
      }),
    ),

  syncDiscoveryFeeds: () =>
    post<DiscoverySyncResponse>('/api/research/discover/sync'),

  quickScreenCandidate: (payload: QuickScreenRequest) =>
    post<QuickScreenResponse>('/api/research/discover/quick-screen', payload),

  setDiscoveryState: (candidateKey: string, payload: UpsertDiscoveryStateRequest) =>
    put<DiscoveryCandidateState>(
      `/api/research/discover/state/${encodeURIComponent(candidateKey)}`,
      payload,
    ),

  clearDiscoveryState: (candidateKey: string) =>
    del(`/api/research/discover/state/${encodeURIComponent(candidateKey)}`),
};
