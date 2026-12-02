use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::Deserialize;

use crate::app::storage::StorageError;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::ids::AssetId;
use crate::market_data::{AssetMetadata, MarketDataProvider, SearchResult};

use super::{ApiError, AppState};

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
    let meta = state.provider.lookup_asset(&query.symbol).await?;
    Ok(Json(meta))
}

pub(super) async fn create_asset<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(req): Json<CreateAssetRequest>,
) -> Result<(StatusCode, Json<Asset>), ApiError> {
    let symbol = req.symbol.trim();
    if symbol.is_empty() {
        return Err(ApiError::BadRequest("symbol cannot be empty".into()));
    }

    let asset = if req.no_lookup {
        let mut missing = Vec::new();
        if req.name.is_none() {
            missing.push("name");
        }
        if req.exchange.is_none() {
            missing.push("exchange");
        }
        if req.currency.is_none() {
            missing.push("currency");
        }
        if req.asset_type.is_none() {
            missing.push("asset_type");
        }
        if !missing.is_empty() {
            return Err(ApiError::BadRequest(format!(
                "missing required fields when no_lookup is true: {}",
                missing.join(", ")
            )));
        }

        let mut a = Asset::new(
            Ticker::new(symbol),
            req.name.unwrap(),
            req.exchange.unwrap(),
            req.currency.unwrap(),
            req.asset_type.unwrap(),
        );
        if let Some(ys) = req.yahoo_symbol {
            a = a.with_yahoo_symbol(ys);
        }
        if let Some(isin) = req.isin {
            a = a.with_isin(isin);
        }
        a
    } else {
        let mut meta = state.provider.lookup_asset(symbol).await?;
        if let Some(name) = req.name {
            meta.name = name;
        }
        if let Some(exchange) = req.exchange {
            meta.exchange = exchange;
        }
        if let Some(currency) = req.currency {
            meta.currency = currency;
        }
        if let Some(asset_type) = req.asset_type {
            meta.asset_type = asset_type;
        }
        let mut a = meta.into_asset();
        if let Some(ys) = req.yahoo_symbol {
            a = a.with_yahoo_symbol(ys);
        }
        if let Some(isin) = req.isin {
            a = a.with_isin(isin);
        }
        a
    };

    let store = state.lock_store()?;
    if store
        .find_asset_by_ticker_exchange(asset.ticker().as_str(), asset.exchange())?
        .is_some()
    {
        return Err(ApiError::Conflict(format!(
            "asset {} ({}) already exists",
            asset.ticker(),
            asset.exchange()
        )));
    }
    store.upsert_asset(&asset)?;
    Ok((StatusCode::CREATED, Json(asset)))
}

pub(super) async fn get_asset<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<AssetId>,
) -> Result<Json<Asset>, ApiError> {
    let store = state.lock_store()?;
    let asset = store
        .get_asset(id)?
        .ok_or_else(|| ApiError::NotFound(format!("asset {id} not found")))?;
    Ok(Json(asset))
}

pub(super) async fn delete_asset<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<AssetId>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    if store.get_asset(id)?.is_none() {
        return Err(ApiError::NotFound(format!("asset {id} not found")));
    }
    store.delete_asset(id).map_err(|err| match &err {
        StorageError::Sqlite(rusqlite::Error::SqliteFailure(sqlite_err, _))
            if sqlite_err.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            ApiError::Conflict(format!(
                "asset {id} cannot be deleted while referenced by transactions"
            ))
        }
        _ => err.into(),
    })?;
    Ok(StatusCode::NO_CONTENT)
}
