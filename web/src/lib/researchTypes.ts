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
