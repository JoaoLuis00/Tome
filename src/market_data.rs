//! Market data types and the async provider port.

use std::collections::HashMap;
use std::future::Future;

use chrono::{DateTime, Utc};
use futures_util::future::try_join_all;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::domain::asset::Asset;
use crate::ids::AssetId;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MarketDataError {
    #[error("no market data available for asset {0}")]
    NotFound(AssetId),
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

/// Async market data port. Takes `&Asset` directly so providers can use
/// `asset.market_symbol()` without maintaining external ticker maps.
pub trait MarketDataProvider: Sync {
    fn price(
        &self,
        asset: &Asset,
    ) -> impl Future<Output = Result<MarketData, MarketDataError>> + Send;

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
}

/// In-memory provider for offline tests.
#[derive(Debug, Clone, Default)]
pub struct MockProvider {
    quotes: HashMap<AssetId, MarketData>,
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
}

impl MarketDataProvider for MockProvider {
    async fn price(&self, asset: &Asset) -> Result<MarketData, MarketDataError> {
        self.quotes
            .get(&asset.id())
            .cloned()
            .ok_or(MarketDataError::NotFound(asset.id()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::asset::{AssetType, Currency, Ticker};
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
    async fn prices_fetches_batch_concurrently() {
        let aapl = sample_asset("AAPL");
        let msft = sample_asset("MSFT");
        let provider = MockProvider::new()
            .with_price(aapl.id(), dec!(200))
            .with_price(msft.id(), dec!(400));

        let quotes = provider.prices(&[&aapl, &msft]).await.unwrap();
        assert_eq!(quotes.len(), 2);
        assert_eq!(quotes[&aapl.id()].price, dec!(200));
        assert_eq!(quotes[&msft.id()].price, dec!(400));
    }
}
