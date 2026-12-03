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
