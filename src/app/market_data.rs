//! Async `YahooFinanceProvider` and SQLite-backed quote/FX caching.

use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use chrono::{DateTime, Duration, Utc};
use rust_decimal::Decimal;
use tokio::sync::Mutex;
use yahoo_finance_api::{YahooConnector, YahooError};

use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency};
use crate::errors::Error;
use crate::ids::AssetId;
use crate::market_data::{
    AssetFundamentals, AssetMetadata, Candle, ChartRange, FxRates, MarketData, MarketDataError,
    MarketDataProvider, QuoteSummary, SearchResult,
};

fn finite_decimal(val: Option<f64>, dp: u32) -> Option<Decimal> {
    let v = val.filter(|x| x.is_finite())?;
    Decimal::from_f64_retain(v).map(|d| d.round_dp(dp))
}

fn ratio_to_pct(val: Option<f64>) -> Option<Decimal> {
    let v = val.filter(|x| x.is_finite())?;
    Decimal::from_f64_retain(v * 100.0).map(|d| d.round_dp(2))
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

        Ok(out)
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::asset::{AssetType, Ticker};
    use crate::market_data::MockProvider;
    use rust_decimal::dec;

    #[test]
    fn provider_constructs_cleanly() {
        assert!(YahooFinanceProvider::new().is_ok());
    }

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
}
