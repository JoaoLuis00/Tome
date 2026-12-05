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
  quarterly_operating_burn?: string | null;
  rd_expense_ttm?: string | null;
  shares_outstanding?: string | null;
  shares_1y_ago?: string | null;
  shares_3y_ago?: string | null;
  period_end_date?: string | null;
  xbrl_synced_at?: string | null;
  override_cash?: string | null;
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
  effective_quarterly_burn?: string | null;
  burn_is_override: boolean;
  monthly_burn?: string | null;
  runway_months?: string | null;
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
  total_pipeline_value_usd?: string | null;
  enterprise_value_usd?: string | null;
  pipeline_to_ev_ratio?: string | null;
  next_catalyst?: Catalyst | null;
  next_catalyst_days?: number | null;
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
