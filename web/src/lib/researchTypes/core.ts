import type { Asset, AssetFundamentals, QuoteSummary } from '../types';

export type IpoConfidence = 'confirmed' | 'heuristic';
export type IpoSignalSource =
  | 'sec_ipo_filing'
  | 'sec_reverse_merger'
  | 'market_first_trade'
  | 'first_13f_syndicate';

export interface IpoStatus {
  ipo_date?: string | null;
  days_since_ipo?: number | null;
  is_recent_ipo: boolean;
  is_ipo_debut_quarter: boolean;
  confidence: IpoConfidence;
  source: IpoSignalSource;
  label: string;
}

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
