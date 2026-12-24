// ---- Phase 6D: Specialist Hedge Funds (SEC Form 13F-HR) ----

import type { IpoStatus } from './core';

export type FundCategory =
  | 'biotech_specialist'
  | 'healthcare_generalist'
  | 'generalist'
  | 'activist'
  | 'other';

export type PutCall = 'equity' | 'call' | 'put';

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
  latest_new_count?: number;
  latest_added_count?: number;
  latest_trimmed_count?: number;
  latest_exited_count?: number;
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

export interface FundActivityResponse {
  fund: TrackedFund;
  available_periods: string[];
  top10_weight_pct?: string | null;
  quarters: FundQuarterSummary[];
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
  ipo_status?: IpoStatus | null;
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
  ipo_status?: IpoStatus | null;
  rows: TickerFundOwnershipRow[];
}
