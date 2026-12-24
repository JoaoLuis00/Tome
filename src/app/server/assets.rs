use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::Deserialize;

use crate::app::storage::StorageError;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::ids::AssetId;
use crate::market_data::{AssetMetadata, MarketDataProvider, SearchResult};

use super::{ApiError, AppState, opt_trimmed, require_asset};

#[derive(Deserialize)]
pub(super) struct SearchAssetsQuery {
    q: String,
    #[serde(default = "default_search_limit")]
    limit: usize,
}

fn default_search_limit() -> usize {
    10
}

#[derive(Deserialize)]
pub(super) struct LookupAssetQuery {
    symbol: String,
}

#[derive(Deserialize)]
pub(super) struct CreateAssetRequest {
    symbol: String,
    name: Option<String>,
    exchange: Option<String>,
    currency: Option<Currency>,
    asset_type: Option<AssetType>,
    yahoo_symbol: Option<String>,
    isin: Option<String>,
    #[serde(default)]
    no_lookup: bool,
}

pub(super) async fn list_assets<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<Vec<Asset>>, ApiError> {
    let store = state.lock_store()?;
    Ok(Json(store.list_assets()?))
}

pub(super) async fn search_assets<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(query): Query<SearchAssetsQuery>,
) -> Result<Json<Vec<SearchResult>>, ApiError> {
    if query.q.trim().is_empty() {
        return Err(ApiError::BadRequest(
            "query parameter `q` cannot be empty".into(),
        ));
    }
    let mut results = state.provider.search(&query.q).await?;
    results.truncate(query.limit);
    Ok(Json(results))
}

pub(super) async fn lookup_asset<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(query): Query<LookupAssetQuery>,
) -> Result<Json<AssetMetadata>, ApiError> {
    if query.symbol.trim().is_empty() {
        return Err(ApiError::BadRequest(
            "query parameter `symbol` cannot be empty".into(),
        ));
    }
    Ok(Json(state.provider.lookup_asset(&query.symbol).await?))
}

pub(super) async fn create_asset<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(req): Json<CreateAssetRequest>,
) -> Result<(StatusCode, Json<Asset>), ApiError> {
    let symbol = opt_trimmed(Some(&req.symbol))
        .ok_or_else(|| ApiError::BadRequest("symbol cannot be empty".into()))?;
    let mut a = if req.no_lookup {
        let missing: Vec<_> = [
            req.name.is_none().then_some("name"),
            req.exchange.is_none().then_some("exchange"),
            req.currency.is_none().then_some("currency"),
            req.asset_type.is_none().then_some("asset_type"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if !missing.is_empty() {
            return Err(ApiError::BadRequest(format!(
                "missing required fields when no_lookup is true: {}",
                missing.join(", ")
            )));
        }
        Asset::new(
            Ticker::new(&symbol),
            req.name.unwrap(),
            req.exchange.unwrap(),
            req.currency.unwrap(),
            req.asset_type.unwrap(),
        )
    } else {
        let mut meta = state.provider.lookup_asset(&symbol).await?;
        meta.name = req.name.unwrap_or(meta.name);
        meta.exchange = req.exchange.unwrap_or(meta.exchange);
        meta.currency = req.currency.unwrap_or(meta.currency);
        meta.asset_type = req.asset_type.unwrap_or(meta.asset_type);
        meta.into_asset()
    };
    if let Some(ys) = req.yahoo_symbol {
        a = a.with_yahoo_symbol(ys);
    }
    if let Some(isin) = req.isin {
        a = a.with_isin(isin);
    }

    let store = state.lock_store()?;
    if store
        .find_asset_by_ticker_exchange(a.ticker().as_str(), a.exchange())?
        .is_some()
    {
        return Err(ApiError::Conflict(format!(
            "asset {} ({}) already exists",
            a.ticker(),
            a.exchange()
        )));
    }
    store.upsert_asset(&a)?;
    Ok((StatusCode::CREATED, Json(a)))
}

pub(super) async fn get_asset<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<AssetId>,
) -> Result<Json<Asset>, ApiError> {
    let store = state.lock_store()?;
    Ok(Json(require_asset(&store, id)?))
}

pub(super) async fn delete_asset<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<AssetId>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    require_asset(&store, id)?;
    store.delete_asset(id).map_err(|err| match &err {
        StorageError::Sqlite(rusqlite::Error::SqliteFailure(se, _))
            if se.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            ApiError::Conflict(format!(
                "asset {id} cannot be deleted while referenced by transactions"
            ))
        }
        _ => err.into(),
    })?;
    Ok(StatusCode::NO_CONTENT)
}
