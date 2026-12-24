import type {
  CatalystImpact,
  CatalystOutcome,
  CatalystType,
  DatePrecision,
} from './pipeline';

export type MarketCatalystSource =
  | 'tracked'
  | 'fda_pdufa_wire'
  | 'clinical_trials_gov'
  | 'conference_wire';

export type MarketCatalystStage =
  | 'pdufa'
  | 'phase3'
  | 'phase2'
  | 'phase1'
  | 'conference'
  | 'corporate';

export type MarketCatalystScope = 'held' | 'watchlist' | 'tracked' | 'market';

export type MarketCalendarScopeFilter =
  | 'market'
  | 'unheld'
  | 'tracked'
  | 'held'
  | 'watchlist';

export interface MarketCatalystEvent {
  event_key: string;
  ticker: string | null;
  company_name: string;
  asset_id: string | null;
  catalyst_id: string | null;
  scope: MarketCatalystScope;
  is_held: boolean;
  is_watchlisted: boolean;
  source: MarketCatalystSource;
  catalyst_type: CatalystType;
  stage: MarketCatalystStage;
  date_precision: DatePrecision;
  target_date: string;
  date_label: string;
  days_until: number;
  impact: CatalystImpact;
  outcome: CatalystOutcome;
  title: string;
  drug_name: string | null;
  indication: string | null;
  conference_name: string | null;
  presentation_type: string | null;
  nct_id: string | null;
  enrollment: number | null;
  application_type: string | null;
  source_label: string | null;
  source_url: string | null;
  notes: string | null;
  specialist_fund_count: number;
  specialist_funds: string[];
  max_specialist_weight_pct: string | null;
  has_activist_13d: boolean;
}

export interface MarketCatalystCounts {
  total: number;
  fda_regulatory: number;
  phase3: number;
  phase2: number;
  phase1: number;
  conference: number;
  corporate: number;
  held: number;
  watchlist: number;
  tracked: number;
  market_only: number;
  specialist_backed: number;
}

export interface MarketCatalystFreshness {
  last_pdufa_sync_at: string | null;
  last_trials_sync_at: string | null;
  last_conferences_sync_at: string | null;
  last_13f_sync_at: string | null;
}

export interface MarketCatalystCalendarResponse {
  as_of: string;
  events: MarketCatalystEvent[];
  counts: MarketCatalystCounts;
  freshness: MarketCatalystFreshness;
}

export interface MarketCatalystSyncResponse {
  synced_pdufa_count: number;
  synced_trials_count: number;
  synced_conferences_count: number;
  warnings: string[];
  calendar: MarketCatalystCalendarResponse;
}
