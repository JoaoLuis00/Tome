//! Market data types, FX rates, and the async provider port.

use std::collections::{HashMap, HashSet};
use std::future::Future;

use chrono::{DateTime, Utc};
use futures_util::future::try_join_all;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::domain::asset::{Asset, Currency};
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

    /// Yahoo Finance FX ticker convention (e.g. `EUR` -> `USD` is `"EURUSD=X"`).
    pub fn yahoo_symbol(from: Currency, to: Currency) -> String {
        format!("{}{}=X", from.code(), to.code())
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
    fx: FxRates,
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

    pub fn with_fx_rate(mut self, from: Currency, to: Currency, rate: Decimal) -> Self {
        self.fx.insert(from, to, rate);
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
    async fn returns_configured_price_for_known_asset() {
        let apple = sample_asset("AAPL");
        let provider = MockProvider::new().with_price(apple.id(), dec!(200));

        let quote = provider.price(&apple).await.unwrap();
        assert_eq!(quote.asset_id, apple.id());
        assert_eq!(quote.price, dec!(200));
    }

    #[tokio::test]
    async fn returns_not_found_for_unknown_asset() {
        let missing = sample_asset("MISSING");
        let provider = MockProvider::new();

        assert_eq!(
            provider.price(&missing).await,
            Err(MarketDataError::NotFound(missing.id()))
        );
    }

    #[tokio::test]
    async fn prices_and_fx_rates_fetch_batches_concurrently() {
        let aapl = sample_asset("AAPL");
        let msft = sample_asset("MSFT");
        let provider = MockProvider::new()
            .with_price(aapl.id(), dec!(200))
            .with_price(msft.id(), dec!(400))
            .with_fx_rate(Currency::Eur, Currency::Usd, dec!(1.10));

        let quotes = provider.prices(&[&aapl, &msft]).await.unwrap();
        assert_eq!(quotes.len(), 2);
        assert_eq!(quotes[&aapl.id()].price, dec!(200));
        assert_eq!(quotes[&msft.id()].price, dec!(400));

        let fx = provider
            .fx_rates(&[
                (Currency::Usd, Currency::Usd),
                (Currency::Eur, Currency::Usd),
                (Currency::Eur, Currency::Usd),
            ])
            .await
            .unwrap();
        assert_eq!(fx.rate(Currency::Eur, Currency::Usd), Some(dec!(1.10)));
    }
}
