import type { Asset, AssetFundamentals, QuoteSummary } from './types';

export interface WatchlistSummary {
  id: string;
  name: string;
  position: number;
  created_at: string;
  item_count: number;
}

export type ThesisStance = 'bullish' | 'neutral' | 'bearish' | 'watching';
export type Conviction = 'high' | 'medium' | 'low' | 'speculative' | 'pass';

export interface AssetThesis {
  asset_id: string;
  stance: ThesisStance;
  conviction: Conviction;
  fair_value?: string | null;
  body_md: string;
  updated_at: string;
}

export interface ThesisResponse {
  asset_id: string;
  thesis: AssetThesis | null;
}

export type NoteCategory =
  | 'trial_data'
  | 'filing'
  | 'dilution'
  | 'conference'
  | 'earnings'
  | 'thesis_update'
  | 'general';

export interface ResearchNote {
  id: string;
  asset_id: string;
  note_date: string;
  category: NoteCategory;
  title: string;
  body_md: string;
  filing_accession?: string | null;
  program_id?: string | null;
  catalyst_id?: string | null;
  created_at: string;
  updated_at: string;
}

export type AnalystAction =
  | 'initiated'
  | 'upgraded'
  | 'downgraded'
  | 'maintained'
  | 'reiterated';

export interface AnalystRating {
  id: string;
  asset_id: string;
  firm: string;
  rating: string;
  action: AnalystAction;
  price_target?: string | null;
  prior_price_target?: string | null;
  rating_date: string;
  source: string;
  external_id?: string | null;
  notes?: string | null;
  created_at: string;
}

export interface ResearchOverviewRow {
  asset: Asset;
  thesis: AssetThesis | null;
  note_count: number;
  analyst_rating_count: number;
  quote: QuoteSummary | null;
  fundamentals: AssetFundamentals | null;
}

export interface SettingField {
  value: string;
  env_override: boolean;
  is_set: boolean;
}

export interface AppSettings {
  sec_user_agent: SettingField;
  openfigi_api_key: SettingField;
  poller_enabled: SettingField;
  intraday_interval_minutes: SettingField;
  trials_interval_hours: SettingField;
  sec_auto_sync_enabled: SettingField;
  sec_held_interval_hours: SettingField;
  sec_watch_interval_hours: SettingField;
  funds_auto_sync_enabled: SettingField;
  weekly_digest_day: SettingField;
  weekly_digest_time: SettingField;
  weekly_digest_timezone: SettingField;
  weekly_digest_horizon_days: SettingField;
  catalyst_lead_days: SettingField;
  runway_warning_months: SettingField;
  price_spike_held_pct: SettingField;
  price_spike_watch_pct: SettingField;
  pr_keywords: SettingField;
}

// ---- Phase 6B: SEC EDGAR Filings, Cash Runway & Biotech Matrix ----

export type FilingCategory = 'financial' | 'material' | 'dilution' | 'ownership' | 'other';

export interface SecFiling {
  asset_id: string;
  accession_number: string;
  form_type: string;
  category: FilingCategory;
  filing_date: string;
  report_date?: string | null;
  primary_document?: string | null;
  description?: string | null;
  sec_url: string;
  source: string;
}

export interface AssetFilingsResponse {
  asset_id: string;
  cik?: string | null;
  entity_name?: string | null;
  synced_at?: string | null;
  filings: SecFiling[];
}

export interface FilingsSyncResponse {
  asset_id: string;
  cik: string;
  entity_name?: string | null;
  total_filings: number;
  new_filings: number;
  filings: SecFiling[];
}

export interface BiotechFinancials {
  asset_id: string;
  reporting_currency: string;
  cash_and_equivalents?: string | null;
  marketable_securities?: string | null;
  total_debt?: string | null;
  quarterly_operating_burn?: string | null;
  rd_expense_ttm?: string | null;
  shares_outstanding?: string | null;
  shares_1y_ago?: string | null;
  shares_3y_ago?: string | null;
  period_end_date?: string | null;
  xbrl_synced_at?: string | null;
  override_cash?: string | null;
  override_debt?: string | null;
  override_quarterly_burn?: string | null;
  stated_runway_note?: string | null;
  shelf_atm_notes?: string | null;
  override_updated_at?: string | null;
}

export type RunwayStatus = 'burning' | 'cash_flow_positive' | 'unknown';
export type RunwayTier = 'critical' | 'watch' | 'healthy' | 'cash_flow_positive' | 'unknown';

export interface RunwaySummary {
  reporting_currency: string;
  total_cash?: string | null;
  cash_is_override: boolean;
  total_debt?: string | null;
  debt_is_override?: boolean;
  net_cash?: string | null;
  effective_quarterly_burn?: string | null;
  burn_is_override: boolean;
  monthly_burn?: string | null;
  runway_months?: string | null;
  reported_runway_months?: string | null;
  anchor_date?: string | null;
  elapsed_months?: string | null;
  cash_out_date?: string | null;
  status: RunwayStatus;
  tier: RunwayTier;
  dilution_1y_pct?: string | null;
  dilution_3y_pct?: string | null;
  rd_expense_ttm?: string | null;
  shares_outstanding?: string | null;
  period_end_date?: string | null;
}

export interface AssetRunwayResponse {
  asset_id: string;
  cik?: string | null;
  entity_name?: string | null;
  financials: BiotechFinancials | null;
  summary: RunwaySummary | null;
}

export type DrugModality =
  | 'small_molecule'
  | 'antibody'
  | 'adc'
  | 'mrna'
  | 'gene_therapy'
  | 'cell_therapy'
  | 'peptide'
  | 'rnai'
  | 'other';

export type ProgramStage =
  | 'preclinical'
  | 'phase1'
  | 'phase1_2'
  | 'phase2'
  | 'phase2_3'
  | 'phase3'
  | 'filed'
  | 'approved'
  | 'discontinued';

export type DatePrecision = 'exact' | 'month' | 'quarter' | 'half' | 'year';

export type CatalystType =
  | 'pdufa'
  | 'ad_com'
  | 'phase1_readout'
  | 'phase2_readout'
  | 'phase3_readout'
  | 'ind_filing'
  | 'nda_bla_filing'
  | 'conference'
  | 'earnings'
  | 'financing'
  | 'other';

export type CatalystImpact = 'binary' | 'high' | 'medium' | 'low';

export type CatalystOutcome = 'upcoming' | 'hit' | 'mixed' | 'miss' | 'delayed' | 'cancelled';

export interface DrugProgram {
  id: string;
  asset_id: string;
  name: string;
  modality: DrugModality;
  mechanism_of_action: string;
  indication: string;
  stage: ProgramStage;
  is_lead: boolean;
  partner_name?: string | null;
  peak_sales_usd?: string | null;
  probability_of_success?: string | null;
  ownership_pct?: string | null;
  peak_sales_multiple?: string | null;
  source: string;
  external_id?: string | null;
  notes: string;
  position: number;
  created_at: string;
  updated_at: string;
}

export interface ProgramValuation {
  program_id: string;
  included_in_total: boolean;
  effective_ownership_pct?: string | null;
  effective_multiple?: string | null;
  risk_adjusted_peak_sales_usd?: string | null;
  estimated_value_usd?: string | null;
}

export interface PipelineValuationSummary {
  active_program_count: number;
  valued_program_count: number;
  lead_stage?: ProgramStage | null;
  total_risk_adjusted_peak_sales_usd?: string | null;
  total_pipeline_value_usd?: string | null;
  enterprise_value_usd?: string | null;
  pipeline_to_ev_ratio?: string | null;
  programs: ProgramValuation[];
}

export interface AssetProgramsResponse {
  asset_id: string;
  programs: DrugProgram[];
  valuation: PipelineValuationSummary;
}

export interface TrialArmGroup {
  label: string;
  arm_type?: string | null;
  description?: string | null;
  intervention_names: string[];
}

export interface TrialOutcome {
  measure: string;
  time_frame?: string | null;
  description?: string | null;
}

export type EndpointHardness =
  | 'hard_clinical'
  | 'validated_surrogate'
  | 'exploratory_biomarker'
  | 'safety_pk'
  | 'unknown';

export interface TrialProtocolDetails {
  acronym?: string | null;
  sponsor?: string | null;
  sponsor_class?: string | null;
  collaborators: string[];
  study_type?: string | null;
  allocation?: string | null;
  intervention_model?: string | null;
  masking?: string | null;
  masked_roles: string[];
  primary_purpose?: string | null;
  enrollment_type?: string | null;
  start_date?: string | null;
  last_update_post_date?: string | null;
  why_stopped?: string | null;
  has_results: boolean;
  site_count?: number | null;
  countries: string[];
  arm_groups: TrialArmGroup[];
  primary_outcomes: TrialOutcome[];
  secondary_outcomes: TrialOutcome[];
  eligibility_sex?: string | null;
  eligibility_min_age?: string | null;
  eligibility_max_age?: string | null;
  healthy_volunteers?: boolean | null;
  eligibility_criteria?: string | null;
}

export interface TrialRigorDimension {
  key: string;
  label: string;
  score: string;
  max_score: string;
  detail: string;
}

export interface TrialRigorScore {
  total: string;
  grade: string;
  endpoint_hardness: EndpointHardness;
  endpoint_hardness_is_override: boolean;
  flags: string[];
  dimensions: TrialRigorDimension[];
}

export type TrialAmendmentKind =
  | 'status_changed'
  | 'primary_completion_changed'
  | 'enrollment_changed'
  | 'primary_endpoint_changed'
  | 'arms_changed'
  | 'results_posted'
  | 'why_stopped_added';

export type TrialAmendmentSeverity = 'info' | 'warning' | 'critical';

export interface TrialAmendment {
  kind: TrialAmendmentKind;
  field: string;
  old_value?: string | null;
  new_value?: string | null;
  severity: TrialAmendmentSeverity;
  summary: string;
}

export interface TrialRevision {
  id: string;
  trial_id: string;
  nct_id: string;
  detected_at: string;
  summary: string;
  amendments: TrialAmendment[];
}

export interface ClinicalTrial {
  id: string;
  asset_id: string;
  program_id?: string | null;
  nct_id: string;
  brief_title: string;
  phase: string;
  overall_status: string;
  conditions: string[];
  interventions: string[];
  enrollment?: number | null;
  primary_completion_date?: string | null;
  primary_completion_precision?: DatePrecision | null;
  completion_date?: string | null;
  prev_status?: string | null;
  prev_primary_completion_date?: string | null;
  protocol?: TrialProtocolDetails | null;
  endpoint_hardness_override?: EndpointHardness | null;
  rigor?: TrialRigorScore | null;
  revision_count?: number;
  source: string;
  external_id?: string | null;
  last_synced_at?: string | null;
  notes: string;
  created_at: string;
  updated_at: string;
}

export interface ClinicalTrialSearchHit {
  nct_id: string;
  brief_title: string;
  sponsor: string;
  phase: string;
  overall_status: string;
  conditions: string[];
  interventions: string[];
  enrollment?: number | null;
  primary_completion_date?: string | null;
  primary_completion_precision?: DatePrecision | null;
  completion_date?: string | null;
  protocol?: TrialProtocolDetails | null;
}

export interface TrialDiff {
  trial_id: string;
  nct_id: string;
  status_changed: boolean;
  old_status?: string | null;
  new_status: string;
  primary_completion_changed: boolean;
  old_primary_completion_date?: string | null;
  new_primary_completion_date?: string | null;
  amendments?: TrialAmendment[];
}

export interface LandscapeQuery {
  condition: string;
  terms: string;
  statuses: string[];
  phases: string[];
  limit: number;
}

export type StopReasonCategory =
  | 'efficacy_futility'
  | 'safety_toxicity'
  | 'enrollment_operational'
  | 'business_strategic'
  | 'other';

export interface StopReasonCount {
  category: StopReasonCategory;
  label: string;
  count: number;
}

export interface PhaseCount {
  phase: string;
  count: number;
}

export interface LandscapeSummary {
  total_hits: number;
  active_count: number;
  completed_count: number;
  graveyard_count: number;
  industry_count: number;
  with_results_count: number;
  earliest_active_completion?: string | null;
  by_phase: PhaseCount[];
  stop_reasons: StopReasonCount[];
}

export interface ProgramLandscapeResponse {
  query: LandscapeQuery;
  summary: LandscapeSummary;
  active_rivals: ClinicalTrialSearchHit[];
  graveyard: ClinicalTrialSearchHit[];
  completed: ClinicalTrialSearchHit[];
}

export interface TrialsSyncResponse {
  asset_id: string;
  synced: number;
  changed: number;
  errors: string[];
  diffs: TrialDiff[];
  trials: ClinicalTrial[];
}

export interface Catalyst {
  id: string;
  asset_id: string;
  program_id?: string | null;
  trial_id?: string | null;
  title: string;
  catalyst_type: CatalystType;
  date_precision: DatePrecision;
  target_date: string;
  date_label: string;
  impact: CatalystImpact;
  outcome: CatalystOutcome;
  outcome_notes: string;
  source: string;
  external_id?: string | null;
  notes: string;
  created_at: string;
  updated_at: string;
}

export interface AssetCatalystRow extends Catalyst {
  program_name?: string | null;
  trial_nct_id?: string | null;
  days_until: number;
}

export interface CrossPortfolioCatalystRow {
  catalyst: Catalyst;
  asset: Asset;
  is_held: boolean;
  is_watchlisted: boolean;
  program_name?: string | null;
  trial_nct_id?: string | null;
  days_until: number;
}

export type ResearchSubTab = 'thesis' | 'pipeline' | 'catalysts' | 'filings';

export interface TickerNavTarget {
  viewMode?: 'chart' | 'research';
  researchSubTab?: ResearchSubTab;
}

export interface CatalystDraft {
  title: string;
  catalyst_type: CatalystType;
  date_precision: DatePrecision;
  target_date?: string | null;
  date_label?: string | null;
  impact?: CatalystImpact;
  program_id?: string | null;
  trial_id?: string | null;
  notes?: string;
}

export interface BiotechMatrixRow {
  asset: Asset;
  is_held: boolean;
  is_watchlisted: boolean;
  cik?: string | null;
  thesis: AssetThesis | null;
  quote: QuoteSummary | null;
  fundamentals: AssetFundamentals | null;
  financials: BiotechFinancials | null;
  runway: RunwaySummary | null;
  filing_count: number;
  latest_filing_date?: string | null;
  note_count: number;
  analyst_rating_count: number;
  lead_stage?: ProgramStage | null;
  program_count: number;
  trial_count: number;
  lead_trial_rigor_score?: string | null;
  lead_trial_rigor_grade?: string | null;
  total_pipeline_value_usd?: string | null;
  enterprise_value_usd?: string | null;
  pipeline_to_ev_ratio?: string | null;
  next_catalyst?: Catalyst | null;
  next_catalyst_days?: number | null;
  overdue_catalyst_count?: number;
  tracked_funds_count: number;
  tracked_funds_added_count: number;
}

// ---- Phase 6D: Specialist Hedge Funds (SEC Form 13F-HR) ----

export type FundCategory =
  | 'biotech_specialist'
  | 'healthcare_generalist'
  | 'generalist'
  | 'activist'
  | 'other';

export type PutCall = 'equity' | 'call' | 'put';

export type AmendmentType = 'restatement' | 'new_holdings';

export type FundPositionAction = 'new' | 'added' | 'unchanged' | 'trimmed' | 'exited';

export interface TrackedFund {
  id: string;
  cik: string;
  name: string;
  short_name: string;
  category: FundCategory;
  enabled: boolean;
  created_at: string;
}

export interface TrackedFundSummary extends TrackedFund {
  filing_count: number;
  quarter_count: number;
  latest_period?: string | null;
  latest_filing_date?: string | null;
  latest_total_value_usd?: string | null;
  latest_position_count: number;
  last_synced_at?: string | null;
}

export interface FundSearchHit {
  cik: string;
  name: string;
}

export interface CusipTickerMapping {
  cusip: string;
  ticker?: string | null;
  exchange?: string | null;
  figi?: string | null;
  name?: string | null;
  source: string;
  updated_at: string;
}

export interface FundSyncResponse {
  fund_id: string;
  cik: string;
  filings_synced: number;
  quarters_synced: number;
  holdings_saved: number;
  cusips_resolved: number;
  unmapped_cusips: number;
  cusip_warning?: string | null;
}

export interface FundHoldingDiff {
  cusip: string;
  put_call: PutCall;
  issuer_name: string;
  title_of_class: string;
  ticker?: string | null;
  exchange?: string | null;
  asset_id?: string | null;
  shares: string;
  prior_shares: string;
  share_delta: string;
  share_delta_pct?: string | null;
  value_usd: string;
  prior_value_usd: string;
  value_delta_usd: string;
  portfolio_weight_pct: string;
  action: FundPositionAction;
}

export interface FundQuarterSummary {
  period_of_report: string;
  filing_date: string;
  prior_period_of_report?: string | null;
  total_value_usd: string;
  prior_total_value_usd?: string | null;
  total_positions: number;
  new_count: number;
  added_count: number;
  unchanged_count: number;
  trimmed_count: number;
  exited_count: number;
  holdings: FundHoldingDiff[];
}

export interface FundHoldingsResponse {
  fund: TrackedFund;
  available_periods: string[];
  summary: FundQuarterSummary | null;
}

export interface ConsensusFundBrief {
  fund_id: string;
  short_name: string;
  action: FundPositionAction;
  value_usd: string;
  portfolio_weight_pct: string;
  share_delta_pct?: string | null;
}

export interface SmartMoneyConsensusRow {
  cusip: string;
  ticker?: string | null;
  issuer_name: string;
  asset_id?: string | null;
  holders_count: number;
  new_count: number;
  added_count: number;
  trimmed_count: number;
  exited_count: number;
  total_shares: string;
  total_value_usd: string;
  net_value_delta_usd: string;
  funds: ConsensusFundBrief[];
}

export interface SmartMoneyConsensusResponse {
  synced_funds_count: number;
  total_enabled_funds: number;
  rows: SmartMoneyConsensusRow[];
}

export interface TickerFundOwnershipRow {
  fund_id: string;
  fund_name: string;
  fund_short_name: string;
  fund_category: FundCategory;
  period_of_report: string;
  filing_date: string;
  cusip: string;
  put_call: PutCall;
  shares: string;
  value_usd: string;
  portfolio_weight_pct: string;
  pct_of_shares_outstanding?: string | null;
  share_delta: string;
  share_delta_pct?: string | null;
  action: FundPositionAction;
}

export interface TickerFundOwnershipSummary {
  holders_count: number;
  added_or_new_count: number;
  trimmed_or_exited_count: number;
  total_tracked_shares: string;
  total_tracked_value_usd: string;
  total_pct_of_shares_outstanding?: string | null;
  rows: TickerFundOwnershipRow[];
}

export const BIOTECH_THESIS_TEMPLATE = `## Overview
- Lead indication & clinical stage:
- Key upcoming catalysts:

## Mechanism of Action
- Target / modality & biological rationale:

## Clinical Data
- Efficacy highlights vs standard of care:
- Safety / tolerability profile:

## Competitive Landscape
- Direct competitors & differentiation:

## Bull Case
- Upside drivers & commercial TAM:

## Bear Case
- Clinical, regulatory, or financing risks:

## Key Risks / Kill Criteria
- What breaks the thesis?
`;

// ---- Phase 6E: Press Releases, Alerts, Weekly Digest & Channels ----

export interface PressRelease {
  asset_id: string;
  guid: string;
  source: string;
  title: string;
  url?: string | null;
  published_at: string;
  is_material_pr: boolean;
  fetched_at: string;
}

export interface AssetFeed {
  asset_id: string;
  ir_rss_url?: string | null;
  last_pr_synced_at?: string | null;
  updated_at: string;
}

export interface AssetPressReleasesResponse {
  asset_id: string;
  ir_rss_url?: string | null;
  last_pr_synced_at?: string | null;
  press_releases: PressRelease[];
}

export interface PressReleaseSyncReport {
  asset_id: string;
  fetched_count: number;
  inserted_count: number;
  was_first_sync: boolean;
  alerts_created: number;
}

export type AlertKind =
  | 'catalyst_upcoming'
  | 'press_release'
  | 'sec_material_8k'
  | 'sec_dilution'
  | 'trial_shift'
  | 'price_spike'
  | 'low_runway'
  | 'sec_financial'
  | 'sec_ownership'
  | 'fund_13f_update';

export type AlertDeliveryMode = 'off' | 'in_app' | 'weekly_digest' | 'instant_push';
export type AlertScope = 'held' | 'watchlist' | 'fund';
export type AlertSeverity = 'info' | 'warning' | 'critical';

export interface AlertPolicy {
  alert_kind: AlertKind;
  held_mode: AlertDeliveryMode;
  watchlist_mode: AlertDeliveryMode;
}

export const ALERT_KIND_LABELS: Record<AlertKind, string> = {
  catalyst_upcoming: 'Upcoming Catalyst (Held 1d auto-push)',
  press_release: 'Material Press Release / IR RSS',
  sec_material_8k: 'SEC Material Event (8-K / 6-K)',
  sec_dilution: 'SEC Dilution (S-3 / 424B5 / S-1)',
  trial_shift: 'Clinical Trial Status / Date Shift',
  price_spike: 'Intraday Price Spike',
  low_runway: 'Low Cash Runway',
  sec_financial: 'SEC Financial Filing (10-K / 10-Q)',
  sec_ownership: 'SEC Ownership (Form 4 / 13D / 13G)',
  fund_13f_update: 'Tracked Hedge Fund 13F Update',
};

export type NotificationChannelKind = 'ntfy' | 'discord' | 'telegram' | 'webhook';

export interface NotificationChannel {
  id: string;
  name: string;
  kind: NotificationChannelKind;
  config_json: string;
  enabled: boolean;
  last_sent_at?: string | null;
  last_error?: string | null;
  created_at: string;
  updated_at: string;
}

export interface ResearchAlert {
  id: string;
  asset_id?: string | null;
  fund_id?: string | null;
  scope: AlertScope;
  dedupe_key: string;
  kind: AlertKind;
  delivery_mode: AlertDeliveryMode;
  severity: AlertSeverity;
  title: string;
  body: string;
  link_target?: string | null;
  triggered_at: string;
  read_at?: string | null;
  notified_at?: string | null;
  ticker?: string | null;
  fund_name?: string | null;
}

export interface AlertsListResponse {
  unread_count: number;
  alerts: ResearchAlert[];
}

export interface AlertCheckReport {
  checked_assets: number;
  prs_synced: number;
  new_alerts: number;
  pushed_count: number;
  push_errors: string[];
  alerts: ResearchAlert[];
}

export interface DigestCatalystItem {
  asset_id: string;
  ticker: string;
  asset_name: string;
  scope: AlertScope;
  title: string;
  date_label: string;
  target_date: string;
  days_until: number;
  impact: string;
  is_fuzzy_window: boolean;
}

export interface DigestRunwayItem {
  asset_id: string;
  ticker: string;
  asset_name: string;
  scope: AlertScope;
  runway_months: string;
  cash_out_date?: string | null;
}

export interface DigestAlertItem {
  alert_id: string;
  asset_id?: string | null;
  ticker?: string | null;
  scope: AlertScope;
  kind: AlertKind;
  severity: AlertSeverity;
  title: string;
  body: string;
  triggered_at: string;
}

export interface DigestSection {
  catalysts: DigestCatalystItem[];
  low_runway: DigestRunwayItem[];
  alerts: DigestAlertItem[];
}

export interface WeeklyDigest {
  generated_at: string;
  as_of_date: string;
  horizon_days: number;
  held: DigestSection;
  watchlist: DigestSection;
  fund_updates: DigestAlertItem[];
}

export interface WeeklyDigestReport {
  digest: WeeklyDigest;
  markdown: string;
  dispatched_channels: number;
  push_errors: string[];
}

// ---- Command Palette (Ctrl+K) ----

export interface PaletteAssetEntry {
  asset_id: string;
  is_held: boolean;
  is_watchlisted: boolean;
  has_biotech: boolean;
  lead_stage?: ProgramStage | null;
  next_catalyst_type?: CatalystType | null;
  next_catalyst_title?: string | null;
  next_catalyst_date?: string | null;
  program_names: string[];
  trial_nct_ids: string[];
  cached_quote?: QuoteSummary | null;
}

export interface PaletteCatalystEntry {
  id: string;
  asset_id: string;
  symbol: string;
  asset_name: string;
  title: string;
  catalyst_type: CatalystType;
  date_precision: DatePrecision;
  target_date: string;
  date_label: string;
  impact: CatalystImpact;
  program_name?: string | null;
  trial_nct_id?: string | null;
  is_held: boolean;
  is_watchlisted: boolean;
  days_until: number;
}

export interface PaletteFundEntry {
  id: string;
  name: string;
  short_name: string;
  cik: string;
  category: FundCategory;
  enabled: boolean;
}

export interface CommandPaletteIndex {
  assets: PaletteAssetEntry[];
  catalysts: PaletteCatalystEntry[];
  funds: PaletteFundEntry[];
  unread_alerts: number;
}
