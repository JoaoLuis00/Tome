import type { QuoteSummary } from '../types';
import type { FundCategory } from './funds';
import type { Catalyst, CatalystImpact, CatalystType, DatePrecision, ProgramStage } from './pipeline';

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
  | 'class_read_through'
  | 'operational_convergence'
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
  class_read_through: 'Class Read-Through (Shared Target)',
  operational_convergence: 'Operational Distress Convergence',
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
