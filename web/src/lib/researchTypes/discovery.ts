import type { Asset } from '../types';
import type { IpoStatus } from './core';
import type { ConsensusFundBrief } from './funds';
import type { InvestmentScorecard, ScorecardCompactSummary } from './scorecard';

// ---- Opportunity Discovery Radar ----

export type DiscoveryFeedKind =
  | 'conviction_cluster'
  | 'schedule_13dg'
  | 'trial_inflection'
  | 'fda_pdufa'
  | 'specialist_dislocation';

export type DiscoveryStateKind = 'dismissed' | 'snoozed';

export type TrialInflectionKind =
  | 'new_randomized_p2b3'
  | 'imminent_readout_0_to_90d'
  | 'pivotal_window_3_to_12m';

export interface DiscoveryCandidateState {
  candidate_key: string;
  ticker: string | null;
  state: DiscoveryStateKind;
  snooze_until: string | null;
  reason: string;
  updated_at: string;
}

export interface Discovery13dgFiling {
  accession_number: string;
  fund_id: string;
  fund_short_name: string;
  form_type: string;
  filing_date: string;
  subject_company: string;
  subject_cik?: string | null;
  cusip: string | null;
  ticker: string | null;
  ownership_pct: string | null;
  is_activist: boolean;
  sec_url: string;
  fetched_at: string;
}

export interface DiscoveryTrialInflection {
  nct_id: string;
  brief_title: string;
  sponsor_name: string;
  ticker: string | null;
  phase: string;
  overall_status: string;
  inflection_kind: TrialInflectionKind;
  conditions: string[];
  interventions: string[];
  enrollment: number | null;
  start_date: string | null;
  primary_completion_date: string | null;
  allocation: string | null;
  fetched_at: string;
}

export interface ConvictionClusterDetail {
  cusip: string;
  specialist_holders_count: number;
  new_or_big_add_count: number;
  high_conviction_count: number;
  max_fund_weight_pct: string;
  total_specialist_value_usd: string;
  ipo_status?: IpoStatus | null;
  funds: ConsensusFundBrief[];
}

export interface Schedule13dgDetail {
  filings: Discovery13dgFiling[];
  latest_filing_date: string;
  max_ownership_pct: string | null;
  has_activist_13d: boolean;
  days_since_latest: number;
}

export interface DiscoveryPdufaEvent {
  event_key: string;
  company_name: string;
  ticker: string | null;
  drug_name: string | null;
  application_type: string | null;
  pdufa_date: string;
  headline: string;
  source: string;
  source_url: string | null;
  published_at: string;
  fetched_at: string;
}

export interface FdaPdufaDetail {
  events: DiscoveryPdufaEvent[];
  nearest_pdufa_date: string;
  days_until_nearest: number;
}

export interface TrialInflectionDetail {
  trials: DiscoveryTrialInflection[];
  nearest_primary_completion: string | null;
  has_new_randomized_p2b3: boolean;
  has_imminent_readout?: boolean;
  has_pivotal_window: boolean;
}

export interface DislocationDetail {
  return_90d_pct: string;
  drawdown_from_90d_high_pct: string | null;
  latest_price: string;
  price_90d_ago: string;
  runway_months: string | null;
  is_cash_flow_positive: boolean;
  specialist_holders_count: number;
  max_fund_weight_pct: string;
  forensics_distress: string;
}

export interface DiscoveryCandidate {
  candidate_key: string;
  ticker: string | null;
  cusip: string | null;
  name: string;
  asset_id: string | null;
  is_held: boolean;
  in_watchlist: boolean;
  primary_feed: DiscoveryFeedKind;
  feeds: DiscoveryFeedKind[];
  signal_score: number;
  headline: string;
  conviction_cluster: ConvictionClusterDetail | null;
  schedule_13dg: Schedule13dgDetail | null;
  trial_inflection: TrialInflectionDetail | null;
  fda_pdufa?: FdaPdufaDetail | null;
  dislocation: DislocationDetail | null;
  nearest_catalyst_date?: string | null;
  hidden_state: DiscoveryCandidateState | null;
  scorecard: ScorecardCompactSummary | null;
  ipo_status?: IpoStatus | null;
}

export interface DiscoveryFeedCounts {
  total: number;
  conviction_cluster: number;
  schedule_13dg: number;
  trial_inflection: number;
  fda_pdufa?: number;
  specialist_dislocation: number;
  hidden_count: number;
}

export interface DiscoveryRadarResponse {
  as_of: string;
  last_13dg_sync_at: string | null;
  last_trials_sync_at: string | null;
  last_pdufa_sync_at?: string | null;
  counts: DiscoveryFeedCounts;
  candidates: DiscoveryCandidate[];
}

export interface DiscoverySyncResponse {
  synced_13dg_count: number;
  synced_trials_count: number;
  synced_pdufa_count?: number;
  warnings: string[];
  radar: DiscoveryRadarResponse;
}

export interface UpsertDiscoveryStateRequest {
  state: DiscoveryStateKind;
  snooze_days?: number;
  snooze_until?: string;
  ticker?: string;
  reason?: string;
}

export interface QuickScreenRequest {
  ticker: string;
  exchange?: string;
  asset_id?: string;
  watchlist_id?: string;
  cik?: string;
  sponsor_name?: string;
  nct_id?: string;
}

export interface QuickScreenSyncSummary {
  quote_synced: boolean;
  fundamentals_synced: boolean;
  filings_count: number;
  filing_docs_cached: number;
  xbrl_synced: boolean;
  trials_tracked: number;
  warnings: string[];
}

export interface QuickScreenResponse {
  asset: Asset;
  watchlist_id: string;
  watchlist_name: string;
  scorecard: InvestmentScorecard;
  sync_summary: QuickScreenSyncSummary;
}
