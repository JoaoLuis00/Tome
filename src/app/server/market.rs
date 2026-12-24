use axum::Json;
use axum::extract::{Path, Query, State};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::domain::asset::Asset;
use crate::errors::MarketDataError;
use crate::ids::AssetId;
use crate::market_data::{AssetFundamentals, Candle, ChartRange, MarketDataProvider, QuoteSummary};

use super::{ApiError, AppState, require_asset};

#[derive(Deserialize)]
pub(super) struct QuoteQuery {
    #[serde(default)]
    pub(super) offline: bool,
    pub(super) ttl_secs: Option<i64>,
}

#[derive(Serialize)]
pub(super) struct AssetQuoteResponse {
    asset: Asset,
    quote: QuoteSummary,
}

pub(super) async fn get_asset_quote<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<AssetId>,
    Query(query): Query<QuoteQuery>,
) -> Result<Json<AssetQuoteResponse>, ApiError> {
    let ttl = Duration::seconds(query.ttl_secs.unwrap_or(60));
    let (asset, cached) = state.with_store(|s| {
        let a = require_asset(s, id)?;
        let c = s.get_cached_quote(a.market_symbol())?;
        Ok((a, c))
    })?;
    if let Some(q) = cached
        && (query.offline || Utc::now() - q.as_of <= ttl)
    {
        return Ok(Json(AssetQuoteResponse { asset, quote: q }));
    }
    if query.offline {
        return Err(MarketDataError::NotFound(asset.id()).into());
    }
    let quote = state.provider.quote_summary(&asset).await?;
    state.with_store(|s| Ok(s.upsert_cached_quote(asset.market_symbol(), &quote)?))?;
    Ok(Json(AssetQuoteResponse { asset, quote }))
}

#[derive(Deserialize)]
pub(super) struct HistoryQuery {
    #[serde(default = "default_chart_range")]
    range: String,
    #[serde(default)]
    offline: bool,
}

fn default_chart_range() -> String {
    "1y".into()
}

#[derive(Serialize)]
pub(super) struct AssetHistoryResponse {
    asset: Asset,
    range: ChartRange,
    as_of: DateTime<Utc>,
    candles: Vec<Candle>,
}

pub(super) async fn get_asset_history<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<AssetId>,
    Query(query): Query<HistoryQuery>,
) -> Result<Json<AssetHistoryResponse>, ApiError> {
    let range = ChartRange::parse(&query.range).ok_or_else(|| {
        ApiError::BadRequest(format!(
            "unsupported range '{}' (expected 1d, 1w, 1m, 3m, 6m, 1y, or all)",
            query.range
        ))
    })?;
    let ttl = Duration::minutes(if range.is_intraday() { 2 } else { 15 });
    let (asset, cached) = state.with_store(|s| {
        let a = require_asset(s, id)?;
        let c = s.get_cached_candles(a.market_symbol(), range.key())?;
        Ok((a, c))
    })?;
    if let Some(c) = cached
        && (query.offline || Utc::now() - c.as_of <= ttl)
    {
        return Ok(Json(AssetHistoryResponse {
            asset,
            range,
            as_of: c.as_of,
            candles: c.candles,
        }));
    }
    if query.offline {
        return Err(MarketDataError::NotFound(asset.id()).into());
    }
    let candles = state.provider.history(&asset, range).await?;
    let as_of = Utc::now();
    state.with_store(|s| {
        Ok(s.upsert_cached_candles(asset.market_symbol(), range.key(), &candles, as_of)?)
    })?;
    Ok(Json(AssetHistoryResponse {
        asset,
        range,
        as_of,
        candles,
    }))
}

#[derive(Serialize)]
pub(super) struct AssetFundamentalsResponse {
    asset: Asset,
    fundamentals: AssetFundamentals,
}

pub(super) async fn get_asset_fundamentals<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<AssetId>,
    Query(query): Query<QuoteQuery>,
) -> Result<Json<AssetFundamentalsResponse>, ApiError> {
    let ttl = Duration::seconds(query.ttl_secs.unwrap_or(21_600));
    let (asset, cached) = state.with_store(|s| {
        let a = require_asset(s, id)?;
        let c = s.get_cached_fundamentals(a.market_symbol())?;
        Ok((a, c))
    })?;
    if let Some(f) = cached
        && (query.offline || Utc::now() - f.as_of <= ttl)
    {
        return Ok(Json(AssetFundamentalsResponse {
            asset,
            fundamentals: f,
        }));
    }
    if query.offline {
        return Err(MarketDataError::NotFound(asset.id()).into());
    }
    let fundamentals = state.provider.fundamentals(&asset).await?;
    state
        .with_store(|s| Ok(s.upsert_cached_fundamentals(asset.market_symbol(), &fundamentals)?))?;
    Ok(Json(AssetFundamentalsResponse {
        asset,
        fundamentals,
    }))
}
