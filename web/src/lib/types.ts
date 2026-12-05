export type Currency = 'USD' | 'EUR' | 'GBP' | 'CHF' | 'JPY';
export type AssetType = 'stock' | 'etf' | 'fund' | 'bond' | 'cash' | 'crypto';
export type ChartRange = '1d' | '1w' | '1m' | '3m' | '6m' | '1y' | 'all';
export type PerformanceRange = '1m' | '3m' | '6m' | 'ytd' | '1y' | 'all';

export interface Portfolio {
  id: string;
  name: string;
  base_currency: Currency;
}

export interface Asset {
  id: string;
  ticker: string;
  name: string;
  exchange: string;
  currency: Currency;
  asset_type: AssetType;
  yahoo_symbol?: string | null;
  isin?: string | null;
  sector?: string | null;
  industry?: string | null;
  country?: string | null;
}

export interface SearchResult {
  symbol: string;
  name: string;
  exchange: string;
  quote_type: string;
}

export interface AssetMetadata {
  symbol: string;
  name: string;
  exchange: string;
  currency: Currency;
  asset_type: AssetType;
}

export interface QuoteSummary {
  symbol: string;
  price: string;
  previous_close?: string | null;
  day_change?: string | null;
  day_change_pct?: string | null;
  day_high?: string | null;
  day_low?: string | null;
  fifty_two_week_high?: string | null;
  fifty_two_week_low?: string | null;
  volume?: number | null;
  as_of: string;
}

export interface AssetFundamentals {
  symbol: string;
  market_cap?: number | null;
  trailing_pe?: string | null;
  forward_pe?: string | null;
  trailing_eps?: string | null;
  dividend_yield_pct?: string | null;
  beta?: string | null;
  price_to_book?: string | null;
  price_to_sales?: string | null;
  profit_margin_pct?: string | null;
  revenue_growth_pct?: string | null;
  average_volume?: number | null;
  sector?: string | null;
  industry?: string | null;
  target_low?: string | null;
  target_mean?: string | null;
  target_median?: string | null;
  target_high?: string | null;
  recommendation_key?: string | null;
  recommendation_mean?: string | null;
  analyst_count?: number | null;
  as_of: string;
}

export interface AssetFundamentalsResponse {
  asset: Asset;
  fundamentals: AssetFundamentals;
}

export interface Candle {
  timestamp: number;
  open: string;
  high: string;
  low: string;
  close: string;
  volume: number;
}

export interface Position {
  asset_id: string;
  quantity: string;
  cost_basis: string;
  realized_pnl: string;
  gross_dividends: string;
  dividend_tax: string;
}

export interface PositionValuation {
  position: Position;
  market_price: string;
  market_value: string;
  unrealized_pnl: string;
  base_currency: Currency;
  spot_fx_rate: string;
  base_cost_basis: string;
  base_market_value: string;
  base_unrealized_pnl: string;
  base_realized_pnl: string;
  base_gross_dividends: string;
  base_dividend_tax: string;
}

export interface SnapshotPositionEntry {
  asset: Asset;
  valuation: PositionValuation;
  quote?: QuoteSummary | null;
  net_dividends: string;
  total_return: string;
  base_net_dividends: string;
  base_total_return: string;
  allocation_pct: string;
}

export interface SnapshotResponse {
  portfolio: Portfolio;
  generated_at: string;
  base_currency: Currency;
  total_cost_basis: string;
  total_market_value: string;
  total_realized_pnl: string;
  total_unrealized_pnl: string;
  total_pnl: string;
  total_gross_dividends: string;
  total_dividend_tax: string;
  total_net_dividends: string;
  total_return: string;
  positions: SnapshotPositionEntry[];
}

export interface HoldingEntry {
  asset: Asset;
  position: Position;
  net_dividends: string;
}

export interface HoldingsResponse {
  portfolio: Portfolio;
  positions: HoldingEntry[];
}

// Mirrors the backend's internally tagged serde enum (`#[serde(tag = "kind")]`).
export type TransactionTypePayload =
  | { kind: 'buy'; quantity: string; price: string; fee: string }
  | { kind: 'sell'; quantity: string; price: string; fee: string }
  | { kind: 'dividend'; amount: string; tax: string }
  | { kind: 'split'; ratio: string };

export interface TransactionEntry {
  id: string;
  portfolio_id: string;
  asset_id: string;
  date: string;
  transaction_type: TransactionTypePayload;
  fx_rate?: string | null;
  notes?: string | null;
  asset_ticker: string;
  asset_currency: Currency;
}

export interface WatchlistItem {
  asset: Asset;
  quote?: QuoteSummary | null;
}

export interface AssetQuoteResponse {
  asset: Asset;
  quote: QuoteSummary;
}

export interface AssetHistoryResponse {
  asset: Asset;
  range: ChartRange;
  as_of: string;
  candles: Candle[];
}

export interface PerformancePoint {
  date: string;
  market_value: string;
  cost_basis: string;
  unrealized_pnl: string;
  realized_pnl: string;
  net_dividends: string;
  total_return: string;
  twr_pct: string;
}

export interface PerformanceResponse {
  portfolio: Portfolio;
  range: PerformanceRange;
  generated_at: string;
  base_currency: Currency;
  start_date?: string | null;
  end_date: string;
  twr_pct?: string | null;
  xirr_pct?: string | null;
  max_drawdown_pct?: string | null;
  series: PerformancePoint[];
}

export type CreateTransactionPayload =
  | {
      asset_id?: string;
      symbol?: string;
      exchange?: string;
      date?: string;
      fx_rate?: string;
      notes?: string;
      kind: 'buy' | 'sell';
      quantity: string;
      price: string;
      fee?: string;
    }
  | {
      asset_id?: string;
      symbol?: string;
      exchange?: string;
      date?: string;
      fx_rate?: string;
      notes?: string;
      kind: 'dividend';
      amount: string;
      tax?: string;
    }
  | {
      asset_id?: string;
      symbol?: string;
      exchange?: string;
      date?: string;
      notes?: string;
      kind: 'split';
      ratio: string;
    };
