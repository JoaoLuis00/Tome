//! Async `YahooFinanceProvider` and SQLite-backed quote/FX caching.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::str::FromStr;

use chrono::{DateTime, Duration, NaiveDate, Utc};
use futures_util::future::try_join_all;
use rust_decimal::Decimal;
use tokio::sync::Mutex;
use yahoo_finance_api::{YahooConnector, YahooError};

use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency};
use crate::errors::Error;
use crate::ids::AssetId;
use crate::market_data::{
    AssetFundamentals, AssetMetadata, Candle, ChartRange, FxRates, HistoricalFxRates, MarketData,
    MarketDataError, MarketDataProvider, QuoteSummary, SearchResult,
};

fn finite_decimal(val: Option<f64>, dp: u32) -> Option<Decimal> {
    let v = val.filter(|x| x.is_finite())?;
    Decimal::from_f64_retain(v).map(|d| d.round_dp(dp))
}

fn positive_finite_decimal(val: Option<f64>, dp: u32) -> Option<Decimal> {
    finite_decimal(val.filter(|&x| x > 0.0), dp)
}

fn ratio_to_pct(val: Option<f64>) -> Option<Decimal> {
    let v = val.filter(|x| x.is_finite())?;
    Decimal::from_f64_retain(v * 100.0).map(|d| d.round_dp(2))
}

/// Converts Yahoo's split-adjusted daily closes back into unadjusted historical
/// trading closes so they match the ledger's as-traded share quantities and
/// explicit [`TransactionType::Split`] events.
pub(crate) fn unsplit_daily_closes(
    closes: &mut BTreeMap<NaiveDate, Decimal>,
    splits: &[(NaiveDate, Decimal)],
) {
    for &(split_date, ratio) in splits {
        if ratio <= Decimal::ZERO || ratio == Decimal::ONE {
            continue;
        }
        for (&bar_date, close) in closes.iter_mut() {
            if bar_date < split_date {
                *close = (*close * ratio).round_dp(6);
            }
        }
    }
}

pub struct YahooFinanceProvider {
    connector: YahooConnector,
    info_connector: Mutex<YahooConnector>,
}

impl YahooFinanceProvider {
    pub fn new() -> Result<Self, MarketDataError> {
        let connector = YahooConnector::new()
            .map_err(|e| MarketDataError::ProviderUnavailable(e.to_string()))?;
        let info_connector = YahooConnector::new()
            .map_err(|e| MarketDataError::ProviderUnavailable(e.to_string()))?;
        Ok(Self {
            connector,
            info_connector: Mutex::new(info_connector),
        })
    }

    /// Fetches the latest spot quote and timestamp for any Yahoo symbol
    /// (stocks, ETFs like `"VWCE.DE"`, or FX pairs like `"EURUSD=X"`).
    pub async fn quote_symbol(
        &self,
        symbol: &str,
    ) -> Result<(Decimal, DateTime<Utc>), MarketDataError> {
        let summary = self.quote_summary_symbol(symbol).await?;
        Ok((summary.price, summary.as_of))
    }

    /// Fetches the latest price plus intraday/52-week range metadata for a Yahoo symbol.
    pub async fn quote_summary_symbol(
        &self,
        symbol: &str,
    ) -> Result<QuoteSummary, MarketDataError> {
        let fetch_failed = |e: YahooError| MarketDataError::FetchFailed {
            symbol: symbol.to_string(),
            reason: e.to_string(),
        };

        // 5-day daily chart gives both current spot metadata and the prior session close.
        let response = self
            .connector
            .get_quote_range(symbol, "1d", "5d")
            .await
            .map_err(fetch_failed)?;

        let meta = response.metadata().map_err(fetch_failed)?;
        let quotes = response.quotes().unwrap_or_default();
        let last = quotes.last();

        let price = meta
            .regular_market_price
            .or_else(|| last.map(|q| q.close))
            .ok_or_else(|| MarketDataError::FetchFailed {
                symbol: symbol.to_string(),
                reason: "no quote price returned by Yahoo".into(),
            })?;

        let as_of = meta
            .regular_market_time
            .and_then(|ts| DateTime::from_timestamp(i64::from(ts), 0))
            .or_else(|| last.and_then(|q| DateTime::from_timestamp(q.timestamp, 0)))
            .unwrap_or_else(Utc::now);

        let previous_close = meta
            .previous_close
            .or_else(|| {
                if quotes.len() >= 2 {
                    Some(quotes[quotes.len() - 2].close)
                } else {
                    None
                }
            })
            .or(meta.chart_previous_close);

        let volume = meta
            .regular_market_volume
            .and_then(|v| v.to_string().split('.').next().and_then(|s| s.parse().ok()))
            .or_else(|| last.map(|q| q.volume));

        let mut summary = QuoteSummary::from_price(symbol.to_ascii_uppercase(), price, as_of);
        if let Some(prev) = previous_close {
            summary = summary.with_previous_close(prev);
        }
        summary.day_high = meta
            .regular_market_day_high
            .or_else(|| last.map(|q| q.high));
        summary.day_low = meta.regular_market_day_low.or_else(|| last.map(|q| q.low));
        summary.fifty_two_week_high = meta.fifty_two_week_high;
        summary.fifty_two_week_low = meta.fifty_two_week_low;
        summary.volume = volume;
        summary.first_trade_date = meta
            .first_trade_date
            .and_then(|ts| DateTime::from_timestamp(i64::from(ts), 0))
            .map(|dt| dt.date_naive());
        Ok(summary)
    }

    /// Fetches valuation & fundamental metrics (Market Cap, P/E, Forward P/E, EPS,
    /// Dividend Yield, Beta, P/B, P/S, margins, growth, sector/industry) via Yahoo's
    /// quoteSummary endpoint.
    pub async fn fundamentals_symbol(
        &self,
        symbol: &str,
    ) -> Result<AssetFundamentals, MarketDataError> {
        let fetch_failed = |e: YahooError| MarketDataError::FetchFailed {
            symbol: symbol.to_string(),
            reason: e.to_string(),
        };

        let response = {
            let mut conn = self.info_connector.lock().await;
            conn.get_ticker_info(symbol).await.map_err(fetch_failed)?
        };

        let mut out = AssetFundamentals::empty(symbol.to_ascii_uppercase(), Utc::now());
        let Some(data) = response
            .quote_summary
            .and_then(|qs| qs.result)
            .and_then(|mut results| results.drain(..).next())
        else {
            return Ok(out);
        };

        let detail = data.summary_detail.as_ref();
        let stats = data.default_key_statistics.as_ref();
        let fin = data.financial_data.as_ref();
        let profile = data.asset_profile.as_ref();

        out.market_cap = detail.and_then(|d| d.market_cap);
        out.trailing_pe = finite_decimal(detail.and_then(|d| d.trailing_pe), 2);
        out.forward_pe = finite_decimal(
            detail
                .and_then(|d| d.forward_pe)
                .or_else(|| stats.and_then(|s| s.forward_pe)),
            2,
        );
        out.trailing_eps = finite_decimal(stats.and_then(|s| s.trailing_eps), 2);
        // Yahoo's trailingAnnualDividendYield / yield / dividendYield are ratios (e.g. 0.0044 = 0.44%).
        out.dividend_yield_pct = ratio_to_pct(
            detail
                .and_then(|d| d.dividend_yield)
                .or_else(|| detail.and_then(|d| d.trailing_annual_dividend_yield))
                .or_else(|| detail.and_then(|d| d.yield_))
                .or_else(|| stats.and_then(|s| s._yield)),
        );
        out.beta = finite_decimal(
            detail
                .and_then(|d| d.beta)
                .or_else(|| stats.and_then(|s| s.beta)),
            2,
        );
        out.price_to_book = finite_decimal(stats.and_then(|s| s.price_to_book), 2);
        out.price_to_sales =
            finite_decimal(detail.and_then(|d| d.price_to_sales_trailing12months), 2);
        out.profit_margin_pct = ratio_to_pct(
            fin.and_then(|f| f.profit_margins)
                .or_else(|| stats.and_then(|s| s.profit_margins)),
        );
        out.revenue_growth_pct = ratio_to_pct(fin.and_then(|f| f.revenue_growth));
        out.average_volume = detail.and_then(|d| d.average_volume);
        out.sector = profile
            .and_then(|p| p.sector.clone())
            .filter(|s| !s.trim().is_empty());
        out.industry = profile
            .and_then(|p| p.industry.clone())
            .filter(|s| !s.trim().is_empty());
        out.target_low = positive_finite_decimal(fin.and_then(|f| f.target_low_price), 2);
        out.target_mean = positive_finite_decimal(fin.and_then(|f| f.target_mean_price), 2);
        out.target_median = positive_finite_decimal(fin.and_then(|f| f.target_median_price), 2);
        out.target_high = positive_finite_decimal(fin.and_then(|f| f.target_high_price), 2);
        out.recommendation_key = fin
            .and_then(|f| f.recommendation_key.as_deref())
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty() && s != "none");
        out.recommendation_mean =
            positive_finite_decimal(fin.and_then(|f| f.recommendation_mean), 2);
        out.analyst_count = fin
            .and_then(|f| f.number_of_analyst_opinions)
            .filter(|&n| n > 0);

        Ok(out)
    }

    /// Fetches daily historical unadjusted close prices for `symbol` over `[start, end]`.
    pub async fn daily_closes_symbol(
        &self,
        symbol: &str,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<BTreeMap<NaiveDate, Decimal>, MarketDataError> {
        let fetch_failed = |reason: String| MarketDataError::FetchFailed {
            symbol: symbol.to_string(),
            reason,
        };

        let start_ts = start
            .and_hms_opt(0, 0, 0)
            .ok_or_else(|| fetch_failed("invalid start date".into()))?
            .and_utc()
            .timestamp();
        let end_ts = end
            .succ_opt()
            .unwrap_or(end)
            .and_hms_opt(23, 59, 59)
            .ok_or_else(|| fetch_failed("invalid end date".into()))?
            .and_utc()
            .timestamp();

        let start_dt = yahoo_finance_api::time::OffsetDateTime::from_unix_timestamp(start_ts)
            .map_err(|e| fetch_failed(e.to_string()))?;
        let end_dt = yahoo_finance_api::time::OffsetDateTime::from_unix_timestamp(end_ts)
            .map_err(|e| fetch_failed(e.to_string()))?;

        let response = self
            .connector
            .get_quote_history(symbol, start_dt, end_dt)
            .await
            .map_err(|e| fetch_failed(e.to_string()))?;

        let quotes = response.quotes().map_err(|e| fetch_failed(e.to_string()))?;
        let mut closes = BTreeMap::new();
        for q in quotes {
            if let Some(dt) = DateTime::from_timestamp(q.timestamp, 0) {
                let d = dt.date_naive();
                if d >= start && d <= end {
                    closes.insert(d, q.close);
                }
            }
        }

        let splits = response.splits().unwrap_or_default();
        let split_pairs: Vec<(NaiveDate, Decimal)> = splits
            .into_iter()
            .filter_map(|s| {
                let dt = DateTime::from_timestamp(s.date, 0)?;
                if s.numerator > Decimal::ZERO && s.denominator > Decimal::ZERO {
                    Some((dt.date_naive(), s.numerator / s.denominator))
                } else {
                    None
                }
            })
            .collect();

        unsplit_daily_closes(&mut closes, &split_pairs);
        Ok(closes)
    }
}

impl MarketDataProvider for YahooFinanceProvider {
    async fn price(&self, asset: &Asset) -> Result<MarketData, MarketDataError> {
        let (price, as_of) = self.quote_symbol(asset.market_symbol()).await?;
        Ok(MarketData::new(asset.id(), price, as_of))
    }

    async fn quote_summary(&self, asset: &Asset) -> Result<QuoteSummary, MarketDataError> {
        self.quote_summary_symbol(asset.market_symbol()).await
    }

    async fn fundamentals(&self, asset: &Asset) -> Result<AssetFundamentals, MarketDataError> {
        self.fundamentals_symbol(asset.market_symbol()).await
    }

    async fn history(
        &self,
        asset: &Asset,
        range: ChartRange,
    ) -> Result<Vec<Candle>, MarketDataError> {
        let symbol = asset.market_symbol();
        let (interval, yahoo_range) = range.yahoo_params();
        let fetch_failed = |e: YahooError| MarketDataError::FetchFailed {
            symbol: symbol.to_string(),
            reason: e.to_string(),
        };

        let response = self
            .connector
            .get_quote_range(symbol, interval, yahoo_range)
            .await
            .map_err(fetch_failed)?;

        let quotes = response.quotes().map_err(fetch_failed)?;
        let candles = quotes
            .into_iter()
            .map(|q| Candle {
                timestamp: q.timestamp,
                open: q.open,
                high: q.high,
                low: q.low,
                close: q.close,
                volume: q.volume,
            })
            .collect();
        Ok(candles)
    }

    async fn fx_rate(&self, from: Currency, to: Currency) -> Result<Decimal, MarketDataError> {
        if from == to {
            return Ok(Decimal::ONE);
        }
        let symbol = FxRates::yahoo_symbol(from, to);
        let (rate, _) = self.quote_symbol(&symbol).await?;
        Ok(rate)
    }

    async fn fx_rate_code(&self, from: &str, to: &str) -> Result<Decimal, MarketDataError> {
        let f = from.trim().to_ascii_uppercase();
        let t = to.trim().to_ascii_uppercase();
        if f.is_empty() || t.is_empty() {
            return Err(MarketDataError::FetchFailed {
                symbol: format!("{f}{t}=X"),
                reason: "currency code cannot be empty".into(),
            });
        }
        if f == t {
            return Ok(Decimal::ONE);
        }
        let symbol = FxRates::yahoo_symbol_code(&f, &t);
        let (rate, _) = self.quote_symbol(&symbol).await?;
        Ok(rate)
    }

    async fn search(&self, query: &str) -> Result<Vec<SearchResult>, MarketDataError> {
        let trimmed = query.trim();
        let response = self
            .connector
            .search_ticker_opt(trimmed)
            .await
            .map_err(|e| MarketDataError::FetchFailed {
                symbol: trimmed.to_string(),
                reason: e.to_string(),
            })?;

        let results = response
            .quotes
            .into_iter()
            .filter(|q| !q.symbol.is_empty())
            .map(|q| {
                let name = q
                    .long_name
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| q.short_name.filter(|s| !s.trim().is_empty()))
                    .unwrap_or_else(|| q.symbol.clone());
                SearchResult {
                    symbol: q.symbol,
                    name,
                    exchange: q.exchange,
                    quote_type: q.quote_type,
                }
            })
            .collect();

        Ok(results)
    }

    async fn lookup_asset(&self, symbol: &str) -> Result<AssetMetadata, MarketDataError> {
        let normalized = symbol.trim().to_ascii_uppercase();
        let fetch_failed = |reason: String| MarketDataError::FetchFailed {
            symbol: normalized.clone(),
            reason,
        };

        let response = self
            .connector
            .get_latest_quotes(&normalized, "1d")
            .await
            .map_err(|e| fetch_failed(e.to_string()))?;
        let meta = response
            .metadata()
            .map_err(|e| fetch_failed(e.to_string()))?;

        let currency_code = meta
            .currency
            .as_deref()
            .ok_or_else(|| fetch_failed("missing currency in Yahoo metadata".into()))?;
        let currency =
            Currency::from_str(currency_code).map_err(|e| fetch_failed(e.to_string()))?;
        let asset_type =
            AssetType::from_str(&meta.instrument_type).map_err(|e| fetch_failed(e.to_string()))?;

        let name = meta
            .long_name
            .filter(|s| !s.trim().is_empty())
            .or_else(|| meta.short_name.filter(|s| !s.trim().is_empty()))
            .unwrap_or_else(|| meta.symbol.clone());

        let exchange = if !meta.full_exchange_name.trim().is_empty() {
            meta.full_exchange_name
        } else if !meta.exchange_name.trim().is_empty() {
            meta.exchange_name
        } else {
            "UNKNOWN".to_string()
        };

        Ok(AssetMetadata {
            symbol: meta.symbol,
            name,
            exchange,
            currency,
            asset_type,
        })
    }

    async fn daily_closes(
        &self,
        asset: &Asset,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<BTreeMap<NaiveDate, Decimal>, MarketDataError> {
        self.daily_closes_symbol(asset.market_symbol(), start, end)
            .await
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
        let symbol = FxRates::yahoo_symbol(from, to);
        self.daily_closes_symbol(&symbol, start, end).await
    }
}

/// Wraps a [`Store`] and a [`MarketDataProvider`] to serve fresh cached quotes
/// and FX rates from SQLite, fetching only stale/missing symbols concurrently.
pub struct CachedMarketData<'a, P: MarketDataProvider> {
    store: &'a Store,
    provider: &'a P,
    ttl: Duration,
    offline: bool,
}

impl<'a, P: MarketDataProvider> CachedMarketData<'a, P> {
    pub fn new(store: &'a Store, provider: &'a P, ttl: Duration) -> Self {
        Self {
            store,
            provider,
            ttl,
            offline: false,
        }
    }

    /// When enabled, uses cached prices regardless of age and never calls the
    /// remote provider.
    pub fn with_offline(mut self, offline: bool) -> Self {
        self.offline = offline;
        self
    }

    pub async fn prices(&self, assets: &[&Asset]) -> Result<HashMap<AssetId, MarketData>, Error> {
        let now = Utc::now();
        let mut result = HashMap::new();
        let mut misses: Vec<&Asset> = Vec::new();

        for &asset in assets {
            if let Some(cached) = self.store.get_cached_price(asset.market_symbol())?
                && (self.offline || now - cached.as_of <= self.ttl)
            {
                result.insert(
                    asset.id(),
                    MarketData::new(asset.id(), cached.price, cached.as_of),
                );
                continue;
            }

            if self.offline {
                return Err(MarketDataError::NotFound(asset.id()).into());
            }
            misses.push(asset);
        }

        if !misses.is_empty() {
            let fetched = self.provider.prices(&misses).await?;
            for asset in misses {
                if let Some(md) = fetched.get(&asset.id()) {
                    self.store
                        .upsert_cached_price(asset.market_symbol(), md.price, md.as_of)?;
                    result.insert(asset.id(), md.clone());
                }
            }
        }

        Ok(result)
    }

    pub async fn fx_rates(&self, pairs: &[(Currency, Currency)]) -> Result<FxRates, Error> {
        let now = Utc::now();
        let mut rates = FxRates::new();
        let mut misses: Vec<(Currency, Currency)> = Vec::new();

        let unique: Vec<(Currency, Currency)> = pairs
            .iter()
            .copied()
            .filter(|(from, to)| from != to)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();

        for (from, to) in unique {
            let symbol = FxRates::yahoo_symbol(from, to);
            if let Some(cached) = self.store.get_cached_price(&symbol)?
                && (self.offline || now - cached.as_of <= self.ttl)
            {
                rates.insert(from, to, cached.price);
                continue;
            }

            if self.offline {
                return Err(MarketDataError::FxNotFound { from, to }.into());
            }
            misses.push((from, to));
        }

        if !misses.is_empty() {
            let fetched = self.provider.fx_rates(&misses).await?;
            let fetched_at = Utc::now();
            for (from, to) in misses {
                if let Some(rate) = fetched.rate(from, to) {
                    let symbol = FxRates::yahoo_symbol(from, to);
                    self.store.upsert_cached_price(&symbol, rate, fetched_at)?;
                    rates.insert(from, to, rate);
                }
            }
        }

        Ok(rates)
    }

    pub async fn daily_prices(
        &self,
        assets: &[&Asset],
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<HashMap<AssetId, BTreeMap<NaiveDate, Decimal>>, Error> {
        let now = Utc::now();
        let today = now.date_naive();
        let buffered_start = start - Duration::days(7);
        let fetch_end = today.max(end);

        let mut result = HashMap::new();
        let mut misses: Vec<&Asset> = Vec::new();

        for &asset in assets {
            let sym = asset.market_symbol();
            let cached_rows = self.store.get_daily_prices(sym, buffered_start, end)?;
            if self.offline {
                if !cached_rows.is_empty() {
                    result.insert(asset.id(), cached_rows);
                    continue;
                }
                return Err(MarketDataError::NotFound(asset.id()).into());
            }

            if let Some(meta) = self.store.get_daily_price_meta(sym)?
                && meta.earliest_date <= buffered_start
                && meta.latest_date >= end
                && now - meta.as_of <= self.ttl
                && !cached_rows.is_empty()
            {
                result.insert(asset.id(), cached_rows);
                continue;
            }
            misses.push(asset);
        }

        if !misses.is_empty() {
            let futures = misses.iter().map(|asset| async move {
                let series = self
                    .provider
                    .daily_closes(asset, buffered_start, fetch_end)
                    .await?;
                Ok::<_, MarketDataError>((asset, series))
            });
            let fetched = try_join_all(futures).await?;
            let fetched_at = Utc::now();
            for (asset, series) in fetched {
                let sym = asset.market_symbol();
                self.store.upsert_daily_prices(
                    sym,
                    &series,
                    buffered_start,
                    fetch_end,
                    fetched_at,
                )?;
                let trimmed = series
                    .range(buffered_start..=end)
                    .map(|(&d, &p)| (d, p))
                    .collect();
                result.insert(asset.id(), trimmed);
            }
        }

        // Overlay latest spot quote onto today so the equity curve endpoint aligns with live snapshots.
        if end >= today {
            for &asset in assets {
                Self::overlay_today_spot(
                    self.store,
                    asset.market_symbol(),
                    result.entry(asset.id()).or_default(),
                    today,
                )?;
            }
        }

        Ok(result)
    }

    fn overlay_today_spot(
        store: &Store,
        symbol: &str,
        series: &mut BTreeMap<NaiveDate, Decimal>,
        today: NaiveDate,
    ) -> Result<(), Error> {
        if let Some(spot) = store.get_cached_price(symbol)?
            && spot.as_of.date_naive() == today
        {
            series.insert(today, spot.price);
        }
        Ok(())
    }

    pub async fn daily_fx_rates(
        &self,
        pairs: &[(Currency, Currency)],
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<HistoricalFxRates, Error> {
        let now = Utc::now();
        let today = now.date_naive();
        let buffered_start = start - Duration::days(7);
        let fetch_end = today.max(end);

        let unique: Vec<(Currency, Currency)> = pairs
            .iter()
            .copied()
            .filter(|(from, to)| from != to)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();

        let mut fx_map: HashMap<(Currency, Currency), BTreeMap<NaiveDate, Decimal>> =
            HashMap::new();
        let mut misses: Vec<(Currency, Currency)> = Vec::new();

        for &(from, to) in &unique {
            let symbol = FxRates::yahoo_symbol(from, to);
            let cached_rows = self.store.get_daily_prices(&symbol, buffered_start, end)?;
            if self.offline {
                if !cached_rows.is_empty() {
                    fx_map.insert((from, to), cached_rows);
                    continue;
                }
                return Err(MarketDataError::FxNotFound { from, to }.into());
            }

            if let Some(meta) = self.store.get_daily_price_meta(&symbol)?
                && meta.earliest_date <= buffered_start
                && meta.latest_date >= end
                && now - meta.as_of <= self.ttl
                && !cached_rows.is_empty()
            {
                fx_map.insert((from, to), cached_rows);
                continue;
            }
            misses.push((from, to));
        }

        if !misses.is_empty() {
            let futures = misses.iter().map(|&(from, to)| async move {
                let series = self
                    .provider
                    .daily_fx_rates(from, to, buffered_start, fetch_end)
                    .await?;
                Ok::<_, MarketDataError>((from, to, series))
            });
            let fetched = try_join_all(futures).await?;
            let fetched_at = Utc::now();
            for (from, to, series) in fetched {
                let symbol = FxRates::yahoo_symbol(from, to);
                self.store.upsert_daily_prices(
                    &symbol,
                    &series,
                    buffered_start,
                    fetch_end,
                    fetched_at,
                )?;
                let trimmed: BTreeMap<NaiveDate, Decimal> = series
                    .range(buffered_start..=end)
                    .map(|(&d, &r)| (d, r))
                    .collect();
                fx_map.insert((from, to), trimmed);
            }
        }

        let mut fx = HistoricalFxRates::new();
        for ((from, to), mut series) in fx_map {
            if end >= today {
                let symbol = FxRates::yahoo_symbol(from, to);
                Self::overlay_today_spot(self.store, &symbol, &mut series, today)?;
            }
            fx.insert(from, to, series);
        }

        Ok(fx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::asset::{AssetType, Ticker};
    use crate::market_data::MockProvider;
    use rust_decimal::dec;

    #[tokio::test]
    async fn cached_market_data_persists_fetches_and_serves_offline() {
        let store = Store::open_in_memory().unwrap();
        let apple = Asset::new(
            Ticker::new("AAPL"),
            "Apple Inc.",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        let vwce = Asset::new(
            Ticker::new("VWCE"),
            "Vanguard FTSE All-World",
            "XETRA",
            Currency::Eur,
            AssetType::Etf,
        )
        .with_yahoo_symbol("VWCE.DE");

        let online_provider = MockProvider::new()
            .with_price(apple.id(), dec!(210))
            .with_price(vwce.id(), dec!(125))
            .with_fx_rate(Currency::Eur, Currency::Usd, dec!(1.10));

        let cache = CachedMarketData::new(&store, &online_provider, Duration::minutes(15));
        let quotes = cache.prices(&[&apple, &vwce]).await.unwrap();
        let fx = cache
            .fx_rates(&[(Currency::Eur, Currency::Usd)])
            .await
            .unwrap();
        assert_eq!(quotes[&apple.id()].price, dec!(210));
        assert_eq!(quotes[&vwce.id()].price, dec!(125));
        assert_eq!(fx.rate(Currency::Eur, Currency::Usd), Some(dec!(1.10)));

        // An empty provider in offline mode still serves the cached entries.
        let empty = MockProvider::new();
        let offline_cache =
            CachedMarketData::new(&store, &empty, Duration::seconds(0)).with_offline(true);
        let cached_quotes = offline_cache.prices(&[&apple, &vwce]).await.unwrap();
        let cached_fx = offline_cache
            .fx_rates(&[(Currency::Eur, Currency::Usd)])
            .await
            .unwrap();
        assert_eq!(cached_quotes[&apple.id()].price, dec!(210));
        assert_eq!(cached_quotes[&vwce.id()].price, dec!(125));
        assert_eq!(
            cached_fx.rate(Currency::Eur, Currency::Usd),
            Some(dec!(1.10))
        );
    }

    // Hits the real Yahoo Finance API. Run with `cargo test -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn price_and_fx_fetch_real_quotes() {
        let apple = Asset::new(
            Ticker::new("AAPL"),
            "Apple Inc.",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        let provider = YahooFinanceProvider::new().unwrap();
        let quote = provider.price(&apple).await.unwrap();
        let eur_usd = provider
            .fx_rate(Currency::Eur, Currency::Usd)
            .await
            .unwrap();

        assert!(quote.price > Decimal::ZERO);
        assert!(eur_usd > Decimal::ZERO);
    }

    #[tokio::test]
    #[ignore]
    async fn fundamentals_fetch_real_metrics() {
        let provider = YahooFinanceProvider::new().unwrap();
        let aapl = provider.fundamentals_symbol("AAPL").await.unwrap();
        println!("AAPL fundamentals: {aapl:#?}");
        assert!(aapl.market_cap.is_some());
        assert!(aapl.trailing_pe.is_some());
        assert!(aapl.forward_pe.is_some());
    }

    #[test]
    fn unsplit_daily_closes_reverts_forward_and_reverse_splits() {
        let d1 = NaiveDate::from_ymd_opt(2020, 8, 28).unwrap();
        let split_day = NaiveDate::from_ymd_opt(2020, 8, 31).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2020, 9, 1).unwrap();

        // Forward 4:1 split on Aug 31: Yahoo shows $125 pre-split -> unadjusted was $500
        let mut closes = BTreeMap::from([(d1, dec!(125)), (split_day, dec!(129)), (d2, dec!(134))]);
        unsplit_daily_closes(&mut closes, &[(split_day, dec!(4))]);
        assert_eq!(closes[&d1], dec!(500));
        assert_eq!(closes[&split_day], dec!(129));
        assert_eq!(closes[&d2], dec!(134));

        // Reverse 1:10 split (ratio = 0.1): Yahoo shows $20 pre-split -> unadjusted was $2
        let mut rev = BTreeMap::from([(d1, dec!(20)), (split_day, dec!(19))]);
        unsplit_daily_closes(&mut rev, &[(split_day, dec!(0.1))]);
        assert_eq!(rev[&d1], dec!(2));
        assert_eq!(rev[&split_day], dec!(19));
    }

    #[tokio::test]
    async fn cached_daily_prices_and_fx_persist_and_serve_offline() {
        let store = Store::open_in_memory().unwrap();
        let apple = Asset::new(
            Ticker::new("AAPL"),
            "Apple Inc.",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        let d1 = NaiveDate::from_ymd_opt(2024, 5, 1).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2024, 5, 2).unwrap();

        let provider = MockProvider::new()
            .with_daily_closes(
                apple.id(),
                BTreeMap::from([(d1, dec!(170)), (d2, dec!(175))]),
            )
            .with_daily_fx(
                Currency::Eur,
                Currency::Usd,
                BTreeMap::from([(d1, dec!(1.07)), (d2, dec!(1.08))]),
            );

        let cache = CachedMarketData::new(&store, &provider, Duration::hours(1));
        let prices = cache.daily_prices(&[&apple], d1, d2).await.unwrap();
        let fx = cache
            .daily_fx_rates(&[(Currency::Eur, Currency::Usd)], d1, d2)
            .await
            .unwrap();

        assert_eq!(prices[&apple.id()][&d1], dec!(170));
        assert_eq!(prices[&apple.id()][&d2], dec!(175));
        assert_eq!(
            fx.rate_on_or_before(Currency::Eur, Currency::Usd, d2),
            Some(dec!(1.08))
        );

        let empty = MockProvider::new();
        let offline =
            CachedMarketData::new(&store, &empty, Duration::seconds(0)).with_offline(true);
        let cached_prices = offline.daily_prices(&[&apple], d1, d2).await.unwrap();
        let cached_fx = offline
            .daily_fx_rates(&[(Currency::Eur, Currency::Usd)], d1, d2)
            .await
            .unwrap();

        assert_eq!(cached_prices[&apple.id()][&d1], dec!(170));
        assert_eq!(
            cached_fx.rate_on_or_before(Currency::Eur, Currency::Usd, d1),
            Some(dec!(1.07))
        );
    }

    #[test]
    fn positive_finite_decimal_filters_non_positive_and_non_finite() {
        assert_eq!(positive_finite_decimal(None, 2), None);
        assert_eq!(positive_finite_decimal(Some(0.0), 2), None);
        assert_eq!(positive_finite_decimal(Some(-12.5), 2), None);
        assert_eq!(positive_finite_decimal(Some(f64::NAN), 2), None);
        assert_eq!(positive_finite_decimal(Some(f64::INFINITY), 2), None);
        assert_eq!(positive_finite_decimal(Some(98.456), 2), Some(dec!(98.46)));
    }
}
