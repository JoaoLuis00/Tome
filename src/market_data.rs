//! Market data types, FX rates, and the async provider port.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;

use chrono::{DateTime, NaiveDate, Utc};
use futures_util::future::try_join_all;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::ids::AssetId;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MarketDataError {
    #[error("no market data available for asset {0}")]
    NotFound(AssetId),
    #[error("no FX rate available for {from} -> {to}")]
    FxNotFound { from: Currency, to: Currency },
    #[error("failed to fetch market data for {symbol}: {reason}")]
    FetchFailed { symbol: String, reason: String },
    #[error("market data provider unavailable: {0}")]
    ProviderUnavailable(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketData {
    pub asset_id: AssetId,
    #[serde(with = "rust_decimal::serde::str")]
    pub price: Decimal,
    pub as_of: DateTime<Utc>,
}

impl MarketData {
    pub fn new(asset_id: AssetId, price: Decimal, as_of: DateTime<Utc>) -> Self {
        Self {
            asset_id,
            price,
            as_of,
        }
    }
}

/// Spot FX rates table mapping `(from, to)` currency pairs to a conversion
/// multiplier (`amount_in_to = amount_in_from * rate`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FxRates {
    rates: HashMap<(Currency, Currency), Decimal>,
    code_rates: HashMap<(String, String), Decimal>,
}

impl FxRates {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_rate(mut self, from: Currency, to: Currency, rate: Decimal) -> Self {
        self.insert(from, to, rate);
        self
    }

    pub fn insert(&mut self, from: Currency, to: Currency, rate: Decimal) {
        if from != to {
            self.rates.insert((from, to), rate);
            self.code_rates
                .insert((from.code().to_string(), to.code().to_string()), rate);
        }
    }

    /// Inserts a spot FX rate by 3-letter ISO currency code (e.g. `"DKK"`, `"USD"`),
    /// allowing research valuation math to handle reporting currencies beyond the core
    /// portfolio `Currency` enum.
    pub fn insert_code(&mut self, from: &str, to: &str, rate: Decimal) {
        let f = from.trim().to_ascii_uppercase();
        let t = to.trim().to_ascii_uppercase();
        if f.is_empty() || t.is_empty() || f == t {
            return;
        }
        self.code_rates.insert((f.clone(), t.clone()), rate);
        if let (Ok(fc), Ok(tc)) = (f.parse::<Currency>(), t.parse::<Currency>()) {
            self.rates.insert((fc, tc), rate);
        }
    }

    /// Returns the multiplier converting `from` -> `to`:
    /// - `1` when `from == to`
    /// - direct `(from, to)` rate if present
    /// - inverse `1 / rate(to, from)` if the reverse pair is present
    pub fn rate(&self, from: Currency, to: Currency) -> Option<Decimal> {
        if from == to {
            return Some(Decimal::ONE);
        }
        if let Some(&direct) = self.rates.get(&(from, to)) {
            return Some(direct);
        }
        if let Some(&inverse) = self.rates.get(&(to, from))
            && inverse > Decimal::ZERO
        {
            return Some(Decimal::ONE / inverse);
        }
        None
    }

    /// Returns the multiplier converting ISO currency code `from` -> `to`, checking both
    /// typed `Currency` pairs and dynamic code pairs (direct and inverse).
    pub fn rate_code(&self, from: &str, to: &str) -> Option<Decimal> {
        let f = from.trim().to_ascii_uppercase();
        let t = to.trim().to_ascii_uppercase();
        if f.is_empty() || t.is_empty() {
            return None;
        }
        if f == t {
            return Some(Decimal::ONE);
        }
        if let (Ok(fc), Ok(tc)) = (f.parse::<Currency>(), t.parse::<Currency>())
            && let Some(r) = self.rate(fc, tc)
        {
            return Some(r);
        }
        if let Some(&direct) = self.code_rates.get(&(f.clone(), t.clone())) {
            return Some(direct);
        }
        if let Some(&inverse) = self.code_rates.get(&(t, f))
            && inverse > Decimal::ZERO
        {
            return Some(Decimal::ONE / inverse);
        }
        None
    }

    /// Yahoo Finance FX ticker convention (e.g. `EUR` -> `USD` is `"EURUSD=X"`).
    pub fn yahoo_symbol(from: Currency, to: Currency) -> String {
        format!("{}{}=X", from.code(), to.code())
    }

    /// Yahoo Finance FX ticker convention for arbitrary ISO currency codes.
    pub fn yahoo_symbol_code(from: &str, to: &str) -> String {
        format!(
            "{}{}=X",
            from.trim().to_ascii_uppercase(),
            to.trim().to_ascii_uppercase()
        )
    }
}

/// Historical daily FX rates table mapping `(from, to)` currency pairs to
/// date-ordered conversion multipliers (`amount_in_to = amount_in_from * rate`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoricalFxRates {
    series: HashMap<(Currency, Currency), BTreeMap<NaiveDate, Decimal>>,
}

impl HistoricalFxRates {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, from: Currency, to: Currency, series: BTreeMap<NaiveDate, Decimal>) {
        if from != to {
            self.series.insert((from, to), series);
        }
    }

    pub fn with_series(
        mut self,
        from: Currency,
        to: Currency,
        series: BTreeMap<NaiveDate, Decimal>,
    ) -> Self {
        self.insert(from, to, series);
        self
    }

    fn lookup_series(map: &BTreeMap<NaiveDate, Decimal>, date: NaiveDate) -> Option<Decimal> {
        map.range(..=date)
            .next_back()
            .map(|(_, v)| *v)
            .or_else(|| map.values().next().copied())
    }

    /// Returns the FX multiplier converting `from` -> `to` on `date`,
    /// forward-filling from the most recent prior bar (or falling back to the
    /// earliest available bar if `date` predates history).
    pub fn rate_on_or_before(
        &self,
        from: Currency,
        to: Currency,
        date: NaiveDate,
    ) -> Option<Decimal> {
        if from == to {
            return Some(Decimal::ONE);
        }
        if let Some(direct) = self.series.get(&(from, to))
            && let Some(rate) = Self::lookup_series(direct, date)
        {
            return Some(rate);
        }
        if let Some(inverse) = self.series.get(&(to, from))
            && let Some(rate) = Self::lookup_series(inverse, date)
            && rate > Decimal::ZERO
        {
            return Some(Decimal::ONE / rate);
        }
        None
    }
}

/// Lightweight search match returned by a market data provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResult {
    pub symbol: String,
    pub name: String,
    pub exchange: String,
    pub quote_type: String,
}

/// Descriptive asset metadata resolved from a market data provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetMetadata {
    pub symbol: String,
    pub name: String,
    pub exchange: String,
    pub currency: Currency,
    pub asset_type: AssetType,
}

impl AssetMetadata {
    /// Converts resolved metadata into a new [`Asset`]. Symbols carrying a
    /// Yahoo exchange suffix (e.g. `"VWCE.DE"`) store the bare ticker
    /// (`"VWCE"`) and preserve the full symbol in `yahoo_symbol`.
    pub fn into_asset(self) -> Asset {
        let symbol = self.symbol.trim().to_ascii_uppercase();
        let (ticker, yahoo_symbol) = match symbol.split_once('.') {
            Some((base, suffix)) if !base.is_empty() && !suffix.is_empty() => {
                (Ticker::new(base), Some(symbol))
            }
            _ => (Ticker::new(&symbol), None),
        };

        let asset = Asset::new(
            ticker,
            self.name,
            self.exchange,
            self.currency,
            self.asset_type,
        );
        match yahoo_symbol {
            Some(sym) => asset.with_yahoo_symbol(sym),
            None => asset,
        }
    }
}

/// Intraday quote and key market range metrics for an asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteSummary {
    pub symbol: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub price: Decimal,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub previous_close: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub day_change: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub day_change_pct: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub day_high: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub day_low: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub fifty_two_week_high: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub fifty_two_week_low: Option<Decimal>,
    pub volume: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_trade_date: Option<NaiveDate>,
    pub as_of: DateTime<Utc>,
}

impl QuoteSummary {
    pub fn from_price(symbol: impl Into<String>, price: Decimal, as_of: DateTime<Utc>) -> Self {
        Self {
            symbol: symbol.into(),
            price,
            previous_close: None,
            day_change: None,
            day_change_pct: None,
            day_high: None,
            day_low: None,
            fifty_two_week_high: None,
            fifty_two_week_low: None,
            volume: None,
            first_trade_date: None,
            as_of,
        }
    }

    pub fn with_previous_close(mut self, previous_close: Decimal) -> Self {
        if previous_close > Decimal::ZERO {
            let change = (self.price - previous_close).round_dp(4);
            let change_pct = ((change / previous_close) * Decimal::ONE_HUNDRED).round_dp(2);
            self.previous_close = Some(previous_close);
            self.day_change = Some(change);
            self.day_change_pct = Some(change_pct);
        }
        self
    }
}

/// Key valuation and fundamental metrics for an asset (cached separately from spot quotes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetFundamentals {
    pub symbol: String,
    pub market_cap: Option<u64>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub trailing_pe: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub forward_pe: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub trailing_eps: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub dividend_yield_pct: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub beta: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub price_to_book: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub price_to_sales: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub profit_margin_pct: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub revenue_growth_pct: Option<Decimal>,
    pub average_volume: Option<u64>,
    pub sector: Option<String>,
    pub industry: Option<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub target_low: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub target_mean: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub target_median: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub target_high: Option<Decimal>,
    #[serde(default)]
    pub recommendation_key: Option<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub recommendation_mean: Option<Decimal>,
    #[serde(default)]
    pub analyst_count: Option<u64>,
    pub as_of: DateTime<Utc>,
}

impl AssetFundamentals {
    pub fn empty(symbol: impl Into<String>, as_of: DateTime<Utc>) -> Self {
        Self {
            symbol: symbol.into(),
            market_cap: None,
            trailing_pe: None,
            forward_pe: None,
            trailing_eps: None,
            dividend_yield_pct: None,
            beta: None,
            price_to_book: None,
            price_to_sales: None,
            profit_margin_pct: None,
            revenue_growth_pct: None,
            average_volume: None,
            sector: None,
            industry: None,
            target_low: None,
            target_mean: None,
            target_median: None,
            target_high: None,
            recommendation_key: None,
            recommendation_mean: None,
            analyst_count: None,
            as_of,
        }
    }
}

/// Single OHLCV bar for candlestick and line charts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candle {
    pub timestamp: i64,
    #[serde(with = "rust_decimal::serde::str")]
    pub open: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub high: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub low: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub close: Decimal,
    pub volume: u64,
}

/// Supported chart timeframes for historical OHLCV queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChartRange {
    #[serde(rename = "1d")]
    Day1,
    #[serde(rename = "1w")]
    Week1,
    #[serde(rename = "1m")]
    Month1,
    #[serde(rename = "3m")]
    Month3,
    #[serde(rename = "6m")]
    Month6,
    #[serde(rename = "1y")]
    Year1,
    #[serde(rename = "all")]
    All,
}

impl ChartRange {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "1d" => Some(Self::Day1),
            "1w" | "5d" => Some(Self::Week1),
            "1m" | "1mo" => Some(Self::Month1),
            "3m" | "3mo" => Some(Self::Month3),
            "6m" | "6mo" => Some(Self::Month6),
            "1y" => Some(Self::Year1),
            "all" | "max" => Some(Self::All),
            _ => None,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Day1 => "1d",
            Self::Week1 => "1w",
            Self::Month1 => "1m",
            Self::Month3 => "3m",
            Self::Month6 => "6m",
            Self::Year1 => "1y",
            Self::All => "all",
        }
    }

    /// Maps a user-facing chart range to Yahoo Finance `(interval, range)`.
    pub fn yahoo_params(self) -> (&'static str, &'static str) {
        match self {
            Self::Day1 => ("5m", "1d"),
            Self::Week1 => ("30m", "5d"),
            Self::Month1 => ("1d", "1mo"),
            Self::Month3 => ("1d", "3mo"),
            Self::Month6 => ("1d", "6mo"),
            Self::Year1 => ("1d", "1y"),
            Self::All => ("1wk", "max"),
        }
    }

    pub fn is_intraday(self) -> bool {
        matches!(self, Self::Day1 | Self::Week1)
    }
}

/// Async market data port. Takes `&Asset` directly so providers can use
/// `asset.market_symbol()` without maintaining external ticker maps.
pub trait MarketDataProvider: Sync {
    fn price(
        &self,
        asset: &Asset,
    ) -> impl Future<Output = Result<MarketData, MarketDataError>> + Send;

    fn fx_rate(
        &self,
        from: Currency,
        to: Currency,
    ) -> impl Future<Output = Result<Decimal, MarketDataError>> + Send;

    fn quote_summary(
        &self,
        asset: &Asset,
    ) -> impl Future<Output = Result<QuoteSummary, MarketDataError>> + Send {
        async move {
            let md = self.price(asset).await?;
            Ok(QuoteSummary::from_price(
                asset.market_symbol(),
                md.price,
                md.as_of,
            ))
        }
    }

    fn history(
        &self,
        _asset: &Asset,
        _range: ChartRange,
    ) -> impl Future<Output = Result<Vec<Candle>, MarketDataError>> + Send {
        async {
            Err(MarketDataError::ProviderUnavailable(
                "historical candles are not supported by this provider".into(),
            ))
        }
    }

    fn fundamentals(
        &self,
        _asset: &Asset,
    ) -> impl Future<Output = Result<AssetFundamentals, MarketDataError>> + Send {
        async {
            Err(MarketDataError::ProviderUnavailable(
                "asset fundamentals are not supported by this provider".into(),
            ))
        }
    }

    /// Fetches a spot FX rate by 3-letter ISO currency code (e.g. `"DKK"` -> `"USD"`),
    /// enabling research valuation math to handle reporting currencies outside `Currency`.
    fn fx_rate_code(
        &self,
        from_code: &str,
        to_code: &str,
    ) -> impl Future<Output = Result<Decimal, MarketDataError>> + Send {
        let from_norm = from_code.trim().to_ascii_uppercase();
        let to_norm = to_code.trim().to_ascii_uppercase();
        async move {
            if from_norm.is_empty() || to_norm.is_empty() {
                return Err(MarketDataError::FetchFailed {
                    symbol: format!("{from_norm}{to_norm}=X"),
                    reason: "currency code cannot be empty".into(),
                });
            }
            if from_norm == to_norm {
                return Ok(Decimal::ONE);
            }
            if let (Ok(fc), Ok(tc)) = (from_norm.parse::<Currency>(), to_norm.parse::<Currency>()) {
                return self.fx_rate(fc, tc).await;
            }
            Err(MarketDataError::FetchFailed {
                symbol: FxRates::yahoo_symbol_code(&from_norm, &to_norm),
                reason: "non-core FX code lookup is not supported by this provider".into(),
            })
        }
    }

    fn search(
        &self,
        _query: &str,
    ) -> impl Future<Output = Result<Vec<SearchResult>, MarketDataError>> + Send {
        async {
            Err(MarketDataError::ProviderUnavailable(
                "ticker search is not supported by this provider".into(),
            ))
        }
    }

    fn lookup_asset(
        &self,
        _symbol: &str,
    ) -> impl Future<Output = Result<AssetMetadata, MarketDataError>> + Send {
        async {
            Err(MarketDataError::ProviderUnavailable(
                "asset metadata lookup is not supported by this provider".into(),
            ))
        }
    }

    fn daily_closes(
        &self,
        _asset: &Asset,
        _start: NaiveDate,
        _end: NaiveDate,
    ) -> impl Future<Output = Result<BTreeMap<NaiveDate, Decimal>, MarketDataError>> + Send {
        async {
            Err(MarketDataError::ProviderUnavailable(
                "daily historical closes are not supported by this provider".into(),
            ))
        }
    }

    fn daily_fx_rates(
        &self,
        _from: Currency,
        _to: Currency,
        _start: NaiveDate,
        _end: NaiveDate,
    ) -> impl Future<Output = Result<BTreeMap<NaiveDate, Decimal>, MarketDataError>> + Send {
        async {
            Err(MarketDataError::ProviderUnavailable(
                "daily historical FX rates are not supported by this provider".into(),
            ))
        }
    }

    /// Fetches quotes for all given assets concurrently.
    fn prices(
        &self,
        assets: &[&Asset],
    ) -> impl Future<Output = Result<HashMap<AssetId, MarketData>, MarketDataError>> + Send {
        async move {
            let futures = assets.iter().map(|asset| async move {
                let data = self.price(asset).await?;
                Ok::<_, MarketDataError>((asset.id(), data))
            });
            let pairs = try_join_all(futures).await?;
            Ok(pairs.into_iter().collect())
        }
    }

    /// Fetches all unique non-identity FX pairs concurrently.
    fn fx_rates(
        &self,
        pairs: &[(Currency, Currency)],
    ) -> impl Future<Output = Result<FxRates, MarketDataError>> + Send {
        async move {
            let unique: Vec<(Currency, Currency)> = pairs
                .iter()
                .copied()
                .filter(|(from, to)| from != to)
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();

            let futures = unique.into_iter().map(|(from, to)| async move {
                let rate = self.fx_rate(from, to).await?;
                Ok::<_, MarketDataError>((from, to, rate))
            });

            let resolved = try_join_all(futures).await?;
            let mut table = FxRates::new();
            for (from, to, rate) in resolved {
                table.insert(from, to, rate);
            }
            Ok(table)
        }
    }
}

/// In-memory provider for offline tests.
#[derive(Debug, Clone, Default)]
pub struct MockProvider {
    quotes: HashMap<AssetId, MarketData>,
    summaries: HashMap<AssetId, QuoteSummary>,
    summaries_by_symbol: HashMap<String, QuoteSummary>,
    fundamentals: HashMap<AssetId, AssetFundamentals>,
    fundamentals_by_symbol: HashMap<String, AssetFundamentals>,
    histories: HashMap<(AssetId, ChartRange), Vec<Candle>>,
    daily_prices: HashMap<AssetId, BTreeMap<NaiveDate, Decimal>>,
    daily_fx: HashMap<(Currency, Currency), BTreeMap<NaiveDate, Decimal>>,
    fx: FxRates,
    search_results: Vec<SearchResult>,
    metadata: HashMap<String, AssetMetadata>,
}

impl MockProvider {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_price(mut self, asset_id: AssetId, price: Decimal) -> Self {
        self.quotes
            .insert(asset_id, MarketData::new(asset_id, price, Utc::now()));
        self
    }

    pub fn with_market_data(mut self, data: MarketData) -> Self {
        self.quotes.insert(data.asset_id, data);
        self
    }

    pub fn with_quote_summary(mut self, asset_id: AssetId, summary: QuoteSummary) -> Self {
        self.quotes.insert(
            asset_id,
            MarketData::new(asset_id, summary.price, summary.as_of),
        );
        self.summaries.insert(asset_id, summary);
        self
    }

    pub fn with_quote_summary_for_symbol(
        mut self,
        symbol: impl Into<String>,
        summary: QuoteSummary,
    ) -> Self {
        self.summaries_by_symbol
            .insert(symbol.into().trim().to_ascii_uppercase(), summary);
        self
    }

    pub fn with_history(
        mut self,
        asset_id: AssetId,
        range: ChartRange,
        candles: Vec<Candle>,
    ) -> Self {
        self.histories.insert((asset_id, range), candles);
        self
    }

    pub fn with_fundamentals(mut self, asset_id: AssetId, fundamentals: AssetFundamentals) -> Self {
        self.fundamentals.insert(asset_id, fundamentals);
        self
    }

    pub fn with_fundamentals_for_symbol(
        mut self,
        symbol: impl Into<String>,
        fundamentals: AssetFundamentals,
    ) -> Self {
        self.fundamentals_by_symbol
            .insert(symbol.into().trim().to_ascii_uppercase(), fundamentals);
        self
    }

    pub fn with_fx_rate(mut self, from: Currency, to: Currency, rate: Decimal) -> Self {
        self.fx.insert(from, to, rate);
        self
    }

    pub fn with_fx_rate_code(mut self, from: &str, to: &str, rate: Decimal) -> Self {
        self.fx.insert_code(from, to, rate);
        self
    }

    pub fn with_search_results(mut self, results: Vec<SearchResult>) -> Self {
        self.search_results = results;
        self
    }

    pub fn with_metadata(mut self, meta: AssetMetadata) -> Self {
        self.metadata
            .insert(meta.symbol.trim().to_ascii_uppercase(), meta);
        self
    }

    pub fn with_daily_closes(
        mut self,
        asset_id: AssetId,
        series: BTreeMap<NaiveDate, Decimal>,
    ) -> Self {
        self.daily_prices.insert(asset_id, series);
        self
    }

    pub fn with_daily_fx(
        mut self,
        from: Currency,
        to: Currency,
        series: BTreeMap<NaiveDate, Decimal>,
    ) -> Self {
        if from != to {
            self.daily_fx.insert((from, to), series);
        }
        self
    }
}

impl MarketDataProvider for MockProvider {
    async fn price(&self, asset: &Asset) -> Result<MarketData, MarketDataError> {
        self.quotes
            .get(&asset.id())
            .cloned()
            .ok_or(MarketDataError::NotFound(asset.id()))
    }

    async fn fx_rate(&self, from: Currency, to: Currency) -> Result<Decimal, MarketDataError> {
        self.fx
            .rate(from, to)
            .ok_or(MarketDataError::FxNotFound { from, to })
    }

    async fn fx_rate_code(&self, from: &str, to: &str) -> Result<Decimal, MarketDataError> {
        self.fx
            .rate_code(from, to)
            .ok_or_else(|| MarketDataError::FetchFailed {
                symbol: FxRates::yahoo_symbol_code(from, to),
                reason: "FX rate not configured in MockProvider".into(),
            })
    }

    async fn quote_summary(&self, asset: &Asset) -> Result<QuoteSummary, MarketDataError> {
        if let Some(summary) = self.summaries.get(&asset.id()) {
            return Ok(summary.clone());
        }
        let sym = asset.market_symbol().trim().to_ascii_uppercase();
        if let Some(summary) = self
            .summaries_by_symbol
            .get(&sym)
            .or_else(|| self.summaries_by_symbol.get(asset.ticker().as_str()))
        {
            return Ok(summary.clone());
        }
        let md = self.price(asset).await?;
        Ok(QuoteSummary::from_price(
            asset.market_symbol(),
            md.price,
            md.as_of,
        ))
    }

    async fn history(
        &self,
        asset: &Asset,
        range: ChartRange,
    ) -> Result<Vec<Candle>, MarketDataError> {
        self.histories
            .get(&(asset.id(), range))
            .cloned()
            .ok_or(MarketDataError::NotFound(asset.id()))
    }

    async fn fundamentals(&self, asset: &Asset) -> Result<AssetFundamentals, MarketDataError> {
        if let Some(fund) = self.fundamentals.get(&asset.id()) {
            return Ok(fund.clone());
        }
        let sym = asset.market_symbol().trim().to_ascii_uppercase();
        if let Some(fund) = self
            .fundamentals_by_symbol
            .get(&sym)
            .or_else(|| self.fundamentals_by_symbol.get(asset.ticker().as_str()))
        {
            return Ok(fund.clone());
        }
        Err(MarketDataError::NotFound(asset.id()))
    }

    async fn search(&self, query: &str) -> Result<Vec<SearchResult>, MarketDataError> {
        let q = query.trim().to_ascii_lowercase();
        Ok(self
            .search_results
            .iter()
            .filter(|r| {
                r.symbol.to_ascii_lowercase().contains(&q)
                    || r.name.to_ascii_lowercase().contains(&q)
            })
            .cloned()
            .collect())
    }

    async fn lookup_asset(&self, symbol: &str) -> Result<AssetMetadata, MarketDataError> {
        let key = symbol.trim().to_ascii_uppercase();
        self.metadata
            .get(&key)
            .cloned()
            .ok_or_else(|| MarketDataError::FetchFailed {
                symbol: key,
                reason: "not configured in MockProvider".into(),
            })
    }

    async fn daily_closes(
        &self,
        asset: &Asset,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<BTreeMap<NaiveDate, Decimal>, MarketDataError> {
        let series = self
            .daily_prices
            .get(&asset.id())
            .ok_or(MarketDataError::NotFound(asset.id()))?;
        Ok(series.range(start..=end).map(|(&d, &p)| (d, p)).collect())
    }

    async fn daily_fx_rates(
        &self,
        from: Currency,
        to: Currency,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<BTreeMap<NaiveDate, Decimal>, MarketDataError> {
        if from == to {
            return Ok(BTreeMap::new());
        }
        if let Some(series) = self.daily_fx.get(&(from, to)) {
            return Ok(series.range(start..=end).map(|(&d, &r)| (d, r)).collect());
        }
        if let Some(inverse) = self.daily_fx.get(&(to, from)) {
            return Ok(inverse
                .range(start..=end)
                .filter(|(_, r)| **r > Decimal::ZERO)
                .map(|(&d, &r)| (d, Decimal::ONE / r))
                .collect());
        }
        Err(MarketDataError::FxNotFound { from, to })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::asset::{AssetType, Ticker};
    use rust_decimal::dec;

    fn sample_asset(ticker: &str) -> Asset {
        Asset::new(
            Ticker::new(ticker),
            ticker,
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        )
    }

    #[test]
    fn fx_rates_handles_identity_direct_and_inverse_pairs() {
        let fx = FxRates::new().with_rate(Currency::Eur, Currency::Usd, dec!(1.25));

        assert_eq!(fx.rate(Currency::Usd, Currency::Usd), Some(Decimal::ONE));
        assert_eq!(fx.rate(Currency::Eur, Currency::Usd), Some(dec!(1.25)));
        assert_eq!(fx.rate(Currency::Usd, Currency::Eur), Some(dec!(0.8)));
        assert_eq!(fx.rate(Currency::Gbp, Currency::Usd), None);
        assert_eq!(
            FxRates::yahoo_symbol(Currency::Eur, Currency::Usd),
            "EURUSD=X"
        );
    }

    #[tokio::test]
    async fn prices_and_fx_rates_fetch_batches_concurrently() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CountingProvider {
            inner: MockProvider,
            price_calls: AtomicUsize,
            fx_calls: AtomicUsize,
        }

        impl MarketDataProvider for CountingProvider {
            async fn price(&self, asset: &Asset) -> Result<MarketData, MarketDataError> {
                self.price_calls.fetch_add(1, Ordering::Relaxed);
                self.inner.price(asset).await
            }

            async fn fx_rate(
                &self,
                from: Currency,
                to: Currency,
            ) -> Result<Decimal, MarketDataError> {
                self.fx_calls.fetch_add(1, Ordering::Relaxed);
                self.inner.fx_rate(from, to).await
            }
        }

        let aapl = sample_asset("AAPL");
        let msft = sample_asset("MSFT");
        let provider = CountingProvider {
            inner: MockProvider::new()
                .with_price(aapl.id(), dec!(200))
                .with_price(msft.id(), dec!(400))
                .with_fx_rate(Currency::Eur, Currency::Usd, dec!(1.10)),
            price_calls: AtomicUsize::new(0),
            fx_calls: AtomicUsize::new(0),
        };

        let quotes = provider.prices(&[&aapl, &msft]).await.unwrap();
        assert_eq!(quotes.len(), 2);
        assert_eq!(quotes[&aapl.id()].price, dec!(200));
        assert_eq!(quotes[&msft.id()].price, dec!(400));
        assert_eq!(provider.price_calls.load(Ordering::Relaxed), 2);

        let fx = provider
            .fx_rates(&[
                (Currency::Usd, Currency::Usd),
                (Currency::Eur, Currency::Usd),
                (Currency::Eur, Currency::Usd),
            ])
            .await
            .unwrap();
        assert_eq!(fx.rate(Currency::Eur, Currency::Usd), Some(dec!(1.10)));
        assert_eq!(
            provider.fx_calls.load(Ordering::Relaxed),
            1,
            "identity (USD/USD) and duplicate (EUR/USD) pairs must not issue redundant fx_rate calls"
        );
    }

    #[test]
    fn asset_metadata_splits_yahoo_exchange_suffix_into_ticker_and_yahoo_symbol() {
        let eu = AssetMetadata {
            symbol: "vwce.de".into(),
            name: "Vanguard FTSE All-World".into(),
            exchange: "XETRA".into(),
            currency: Currency::Eur,
            asset_type: AssetType::Etf,
        }
        .into_asset();
        assert_eq!(eu.ticker().as_str(), "VWCE");
        assert_eq!(eu.yahoo_symbol(), Some("VWCE.DE"));
        assert_eq!(eu.market_symbol(), "VWCE.DE");

        let us = AssetMetadata {
            symbol: "AAPL".into(),
            name: "Apple Inc.".into(),
            exchange: "NASDAQGS".into(),
            currency: Currency::Usd,
            asset_type: AssetType::Stock,
        }
        .into_asset();
        assert_eq!(us.ticker().as_str(), "AAPL");
        assert_eq!(us.yahoo_symbol(), None);
        assert_eq!(us.market_symbol(), "AAPL");
    }

    #[test]
    fn historical_fx_rates_forward_fills_inverts_and_falls_back_to_earliest() {
        let d1 = NaiveDate::from_ymd_opt(2025, 1, 6).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2025, 1, 8).unwrap();
        let weekend = NaiveDate::from_ymd_opt(2025, 1, 7).unwrap();
        let before = NaiveDate::from_ymd_opt(2025, 1, 3).unwrap();

        let series = BTreeMap::from([(d1, dec!(1.10)), (d2, dec!(1.25))]);
        let fx = HistoricalFxRates::new().with_series(Currency::Eur, Currency::Usd, series);

        assert_eq!(
            fx.rate_on_or_before(Currency::Usd, Currency::Usd, d1),
            Some(Decimal::ONE)
        );
        assert_eq!(
            fx.rate_on_or_before(Currency::Eur, Currency::Usd, weekend),
            Some(dec!(1.10))
        );
        assert_eq!(
            fx.rate_on_or_before(Currency::Eur, Currency::Usd, before),
            Some(dec!(1.10))
        );
        assert_eq!(
            fx.rate_on_or_before(Currency::Usd, Currency::Eur, d2),
            Some(dec!(0.8))
        );
        assert_eq!(fx.rate_on_or_before(Currency::Gbp, Currency::Usd, d1), None);
    }
}
