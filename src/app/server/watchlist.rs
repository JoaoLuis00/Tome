use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{DateTime, Duration, Utc};
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};

use crate::domain::asset::Asset;
use crate::domain::research::Watchlist;
use crate::ids::{AssetId, WatchlistId};
use crate::market_data::{MarketDataProvider, QuoteSummary};

use super::market::QuoteQuery;
use super::{ApiError, AppState, resolve_asset_for_tx};

#[derive(Deserialize)]
pub(super) struct CreateWatchlistRequest {
    name: String,
}

#[derive(Deserialize)]
pub(super) struct RenameWatchlistRequest {
    name: String,
}

#[derive(Serialize)]
pub(super) struct WatchlistSummary {
    id: WatchlistId,
    name: String,
    position: i64,
    created_at: DateTime<Utc>,
    item_count: usize,
}

impl WatchlistSummary {
    fn from_watchlist(wl: Watchlist, item_count: usize) -> Self {
        Self {
            id: wl.id,
            name: wl.name,
            position: wl.position,
            created_at: wl.created_at,
            item_count,
        }
    }
}

#[derive(Deserialize)]
pub(super) struct AddWatchlistRequest {
    asset_id: Option<AssetId>,
    symbol: Option<String>,
    exchange: Option<String>,
    #[serde(default)]
    no_lookup: bool,
}

#[derive(Serialize)]
pub(super) struct WatchlistItemResponse {
    asset: Asset,
    quote: Option<QuoteSummary>,
}

// ---- Multi-Watchlist Endpoints ----

pub(super) async fn list_watchlists<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<Vec<WatchlistSummary>>, ApiError> {
    let store = state.lock_store()?;
    let mut watchlists = store.list_watchlists()?;
    if watchlists.is_empty() {
        watchlists.push(store.get_or_create_default_watchlist()?);
    }
    let counts = store.count_watchlist_members()?;
    let out = watchlists
        .into_iter()
        .map(|wl| {
            let count = counts.get(&wl.id).copied().unwrap_or(0);
            WatchlistSummary::from_watchlist(wl, count)
        })
        .collect();
    Ok(Json(out))
}

pub(super) async fn create_watchlist<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(req): Json<CreateWatchlistRequest>,
) -> Result<(StatusCode, Json<WatchlistSummary>), ApiError> {
    let name = req.name.trim();
    if name.is_empty() {
        return Err(ApiError::BadRequest(
            "watchlist name cannot be empty".into(),
        ));
    }
    if name.chars().count() > 64 {
        return Err(ApiError::BadRequest(
            "watchlist name must be 64 characters or fewer".into(),
        ));
    }
    let store = state.lock_store()?;
    let wl = store.create_watchlist(name)?;
    Ok((
        StatusCode::CREATED,
        Json(WatchlistSummary::from_watchlist(wl, 0)),
    ))
}

pub(super) async fn rename_watchlist<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<WatchlistId>,
    Json(req): Json<RenameWatchlistRequest>,
) -> Result<Json<WatchlistSummary>, ApiError> {
    let name = req.name.trim();
    if name.is_empty() {
        return Err(ApiError::BadRequest(
            "watchlist name cannot be empty".into(),
        ));
    }
    if name.chars().count() > 64 {
        return Err(ApiError::BadRequest(
            "watchlist name must be 64 characters or fewer".into(),
        ));
    }
    let store = state.lock_store()?;
    if !store.rename_watchlist(id, name)? {
        return Err(ApiError::NotFound(format!("watchlist {id} not found")));
    }
    let wl = store
        .get_watchlist(id)?
        .ok_or_else(|| ApiError::NotFound(format!("watchlist {id} not found")))?;
    let counts = store.count_watchlist_members()?;
    let count = counts.get(&wl.id).copied().unwrap_or(0);
    Ok(Json(WatchlistSummary::from_watchlist(wl, count)))
}

pub(super) async fn delete_watchlist<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<WatchlistId>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    let all = store.list_watchlists()?;
    if !all.iter().any(|w| w.id == id) {
        return Err(ApiError::NotFound(format!("watchlist {id} not found")));
    }
    if all.len() <= 1 {
        return Err(ApiError::BadRequest(
            "cannot delete the last remaining watchlist".into(),
        ));
    }
    store.delete_watchlist(id)?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn list_watchlist_items<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<WatchlistId>,
    Query(query): Query<QuoteQuery>,
) -> Result<Json<Vec<WatchlistItemResponse>>, ApiError> {
    let assets = {
        let store = state.lock_store()?;
        if store.get_watchlist(id)?.is_none() {
            return Err(ApiError::NotFound(format!("watchlist {id} not found")));
        }
        store.list_watchlist_members(id)?
    };
    let items = hydrate_watchlist_items(&state, assets, &query).await?;
    Ok(Json(items))
}

pub(super) async fn add_watchlist_member<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<WatchlistId>,
    Json(req): Json<AddWatchlistRequest>,
) -> Result<(StatusCode, Json<WatchlistItemResponse>), ApiError> {
    {
        let store = state.lock_store()?;
        if store.get_watchlist(id)?.is_none() {
            return Err(ApiError::NotFound(format!("watchlist {id} not found")));
        }
    }

    let asset = resolve_asset_for_tx(
        &state,
        req.asset_id,
        req.symbol.as_deref(),
        req.exchange.as_deref(),
        !req.no_lookup,
    )
    .await?;

    let item = attach_and_quote(&state, id, asset).await?;
    Ok((StatusCode::CREATED, Json(item)))
}

pub(super) async fn add_watchlist_member_by_path<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path((id, asset_id)): Path<(WatchlistId, AssetId)>,
) -> Result<(StatusCode, Json<WatchlistItemResponse>), ApiError> {
    let asset = {
        let store = state.lock_store()?;
        if store.get_watchlist(id)?.is_none() {
            return Err(ApiError::NotFound(format!("watchlist {id} not found")));
        }
        store
            .get_asset(asset_id)?
            .ok_or_else(|| ApiError::NotFound(format!("asset {asset_id} not found")))?
    };

    let item = attach_and_quote(&state, id, asset).await?;
    Ok((StatusCode::CREATED, Json(item)))
}

pub(super) async fn remove_watchlist_member<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path((id, asset_id)): Path<(WatchlistId, AssetId)>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    if store.get_watchlist(id)?.is_none() {
        return Err(ApiError::NotFound(format!("watchlist {id} not found")));
    }
    if !store.remove_watchlist_member(id, asset_id)? {
        return Err(ApiError::NotFound(format!(
            "asset {asset_id} is not on watchlist {id}"
        )));
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---- Legacy Default-Watchlist Endpoints (`/api/watchlist`) ----

pub(super) async fn list_watchlist<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(query): Query<QuoteQuery>,
) -> Result<Json<Vec<WatchlistItemResponse>>, ApiError> {
    let assets = {
        let store = state.lock_store()?;
        store.list_watchlist()?
    };
    let items = hydrate_watchlist_items(&state, assets, &query).await?;
    Ok(Json(items))
}

pub(super) async fn add_watchlist_item<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(req): Json<AddWatchlistRequest>,
) -> Result<(StatusCode, Json<WatchlistItemResponse>), ApiError> {
    let wl_id = {
        let store = state.lock_store()?;
        store.get_or_create_default_watchlist()?.id
    };
    let asset = resolve_asset_for_tx(
        &state,
        req.asset_id,
        req.symbol.as_deref(),
        req.exchange.as_deref(),
        !req.no_lookup,
    )
    .await?;

    let item = attach_and_quote(&state, wl_id, asset).await?;
    Ok((StatusCode::CREATED, Json(item)))
}

pub(super) async fn remove_watchlist_item<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    if !store.remove_from_watchlist(asset_id)? {
        return Err(ApiError::NotFound(format!(
            "asset {asset_id} is not on the watchlist"
        )));
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---- Helpers ----

async fn hydrate_watchlist_items<P: MarketDataProvider>(
    state: &AppState<P>,
    assets: Vec<Asset>,
    query: &QuoteQuery,
) -> Result<Vec<WatchlistItemResponse>, ApiError> {
    let ttl = Duration::seconds(query.ttl_secs.unwrap_or(60));
    let now = Utc::now();

    let (mut quotes, misses) = {
        let store = state.lock_store()?;
        let mut quotes = HashMap::new();
        let mut misses = Vec::new();
        for asset in &assets {
            if let Some(cached) = store.get_cached_quote(asset.market_symbol())? {
                let fresh = query.offline || now - cached.as_of <= ttl;
                quotes.insert(asset.id(), cached);
                if fresh {
                    continue;
                }
            }
            if !query.offline {
                misses.push(asset.clone());
            }
        }
        (quotes, misses)
    };

    if !misses.is_empty() {
        let provider = &state.provider;
        let futures = misses.iter().map(|asset| async move {
            let res = provider.quote_summary(asset).await;
            (asset.clone(), res)
        });
        let fetched = join_all(futures).await;
        let store = state.lock_store()?;
        for (asset, result) in fetched {
            if let Ok(summary) = result {
                let _ = store.upsert_cached_quote(asset.market_symbol(), &summary);
                quotes.insert(asset.id(), summary);
            }
        }
    }

    Ok(assets
        .into_iter()
        .map(|asset| {
            let quote = quotes.remove(&asset.id());
            WatchlistItemResponse { asset, quote }
        })
        .collect())
}

async fn attach_and_quote<P: MarketDataProvider>(
    state: &AppState<P>,
    watchlist_id: WatchlistId,
    asset: Asset,
) -> Result<WatchlistItemResponse, ApiError> {
    let cached_quote = {
        let store = state.lock_store()?;
        store.add_watchlist_member(watchlist_id, asset.id())?;
        store.get_cached_quote(asset.market_symbol())?
    };

    let quote = match cached_quote {
        Some(q) if Utc::now() - q.as_of <= Duration::seconds(60) => Some(q),
        fallback => match state.provider.quote_summary(&asset).await {
            Ok(fresh) => {
                if let Ok(store) = state.lock_store() {
                    let _ = store.upsert_cached_quote(asset.market_symbol(), &fresh);
                }
                Some(fresh)
            }
            Err(_) => fallback,
        },
    };

    Ok(WatchlistItemResponse { asset, quote })
}
