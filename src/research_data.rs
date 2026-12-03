//! Swappable research data provider traits and offline mocks.
//!
//! Mirrors `crate::market_data`: zero I/O in this module so future paid feeds
//! (e.g. FMP, Finnhub, Benzinga, BioPharmCatalyst) can plug in behind the same
//! traits without touching domain types, storage schemas, or UI components.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;

use thiserror::Error;

use crate::domain::asset::Asset;
use crate::domain::research::AnalystRating;
use crate::ids::AssetId;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ResearchDataError {
    #[error("provider not configured: {0}")]
    NotConfigured(String),
    #[error("failed to fetch research data from {provider}: {reason}")]
    FetchFailed { provider: String, reason: String },
    #[error("research provider unavailable: {0}")]
    ProviderUnavailable(String),
}

/// Optional per-bank analyst ratings & price targets provider.
///
/// Day 1 uses Yahoo consensus (already fetched via `MarketDataProvider::fundamentals`)
/// plus manual per-bank entries stored in `analyst_ratings`. Plugging in a paid
/// vendor (FMP, Finnhub, Benzinga, TipRanks) populates the same table using
/// `(asset_id, source, external_id)` upserts without overwriting manual rows.
pub trait AnalystRatingsProvider: Send + Sync {
    fn provider_key(&self) -> &'static str;

    fn fetch_ratings<'a>(
        &'a self,
        asset: &'a Asset,
    ) -> BoxFuture<'a, Result<Vec<AnalystRating>, ResearchDataError>>;
}

/// Default no-op provider when no paid per-bank analyst feed is configured.
#[derive(Debug, Default)]
pub struct NoopAnalystRatingsProvider;

impl AnalystRatingsProvider for NoopAnalystRatingsProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }

    fn fetch_ratings<'a>(
        &'a self,
        _asset: &'a Asset,
    ) -> BoxFuture<'a, Result<Vec<AnalystRating>, ResearchDataError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// In-memory mock provider for offline tests.
#[derive(Debug, Default, Clone)]
pub struct MockAnalystRatingsProvider {
    ratings: HashMap<AssetId, Vec<AnalystRating>>,
}

impl MockAnalystRatingsProvider {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_ratings(mut self, asset_id: AssetId, ratings: Vec<AnalystRating>) -> Self {
        self.ratings.insert(asset_id, ratings);
        self
    }
}

impl AnalystRatingsProvider for MockAnalystRatingsProvider {
    fn provider_key(&self) -> &'static str {
        "mock"
    }

    fn fetch_ratings<'a>(
        &'a self,
        asset: &'a Asset,
    ) -> BoxFuture<'a, Result<Vec<AnalystRating>, ResearchDataError>> {
        let items = self.ratings.get(&asset.id()).cloned().unwrap_or_default();
        Box::pin(async move { Ok(items) })
    }
}

#[cfg(test)]
mod tests {
    use chrono::{NaiveDate, Utc};
    use rust_decimal::dec;

    use super::*;
    use crate::domain::asset::{AssetType, Currency, Ticker};
    use crate::domain::research::AnalystAction;
    use crate::ids::AnalystRatingId;

    #[tokio::test]
    async fn noop_and_mock_analyst_ratings_providers_return_expected_rows() {
        let vktx = Asset::new(
            Ticker::new("VKTX"),
            "Viking Therapeutics",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        let other = Asset::new(
            Ticker::new("MRNA"),
            "Moderna",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );

        let noop = NoopAnalystRatingsProvider;
        assert_eq!(noop.provider_key(), "none");
        assert!(noop.fetch_ratings(&vktx).await.unwrap().is_empty());

        let rating = AnalystRating {
            id: AnalystRatingId::new(),
            asset_id: vktx.id(),
            firm: "Jefferies".into(),
            rating: "Buy".into(),
            action: AnalystAction::Maintained,
            price_target: Some(dec!(100)),
            prior_price_target: None,
            rating_date: NaiveDate::from_ymd_opt(2026, 3, 1).unwrap(),
            source: "mock".into(),
            external_id: Some("mock-1".into()),
            notes: None,
            created_at: Utc::now(),
        };
        let mock = MockAnalystRatingsProvider::new().with_ratings(vktx.id(), vec![rating.clone()]);
        assert_eq!(mock.provider_key(), "mock");
        assert_eq!(mock.fetch_ratings(&vktx).await.unwrap(), vec![rating]);
        assert!(mock.fetch_ratings(&other).await.unwrap().is_empty());
    }
}
