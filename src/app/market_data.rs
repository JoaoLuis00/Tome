//! Async `YahooFinanceProvider` backed by `yahoo_finance_api`.

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use yahoo_finance_api::{YahooConnector, YahooError};

use crate::domain::asset::Asset;
use crate::market_data::{MarketData, MarketDataError, MarketDataProvider};

pub struct YahooFinanceProvider {
    connector: YahooConnector,
}

impl YahooFinanceProvider {
    pub fn new() -> Result<Self, MarketDataError> {
        let connector = YahooConnector::new()
            .map_err(|e| MarketDataError::ProviderUnavailable(e.to_string()))?;
        Ok(Self { connector })
    }

    /// Fetches the latest spot quote and timestamp for any Yahoo symbol
    /// (stocks, ETFs like `"VWCE.DE"`, or FX pairs like `"EURUSD=X"`).
    pub async fn quote_symbol(
        &self,
        symbol: &str,
    ) -> Result<(Decimal, DateTime<Utc>), MarketDataError> {
        let fetch_failed = |e: YahooError| MarketDataError::FetchFailed {
            symbol: symbol.to_string(),
            reason: e.to_string(),
        };

        let response = self
            .connector
            .get_latest_quotes(symbol, "1d")
            .await
            .map_err(fetch_failed)?;

        let quote = response.last_quote().map_err(fetch_failed)?;
        let as_of = DateTime::from_timestamp(quote.timestamp, 0).unwrap_or_else(Utc::now);

        Ok((quote.close, as_of))
    }
}

impl MarketDataProvider for YahooFinanceProvider {
    async fn price(&self, asset: &Asset) -> Result<MarketData, MarketDataError> {
        let (price, as_of) = self.quote_symbol(asset.market_symbol()).await?;
        Ok(MarketData::new(asset.id(), price, as_of))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::asset::{AssetType, Currency, Ticker};

    #[test]
    fn provider_constructs_cleanly() {
        assert!(YahooFinanceProvider::new().is_ok());
    }

    // Hits the real Yahoo Finance API. Run with `cargo test -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn price_fetches_a_real_quote_for_a_known_asset() {
        let apple = Asset::new(
            Ticker::new("AAPL"),
            "Apple Inc.",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        let provider = YahooFinanceProvider::new().unwrap();
        let quote = provider.price(&apple).await.unwrap();

        assert!(quote.price > Decimal::ZERO);
    }
}
