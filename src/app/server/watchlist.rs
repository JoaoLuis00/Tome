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
use super::{ApiError, AppState, require_asset, require_row, resolve_asset_for_tx};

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

fn validate_watchlist_name(raw: &str) -> Result<String, ApiError> {
    let name = raw.trim();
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
    Ok(name.to_string())
}

pub(super) async fn list_watchlists<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<Vec<WatchlistSummary>>, ApiError> {
    let store = state.lock_store()?;
    let mut watchlists = store.list_watchlists()?;
    if watchlists.is_empty() {
        watchlists.push(store.get_or_create_default_watchlist()?);
    }
    let counts = store.count_watchlist_members()?;
    Ok(Json(
        watchlists
            .into_iter()
            .map(|wl| {
                let c = counts.get(&wl.id).copied().unwrap_or(0);
                WatchlistSummary::from_watchlist(wl, c)
            })
            .collect(),
    ))
}

pub(super) async fn create_watchlist<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(req): Json<CreateWatchlistRequest>,
) -> Result<(StatusCode, Json<WatchlistSummary>), ApiError> {
    let name = validate_watchlist_name(&req.name)?;
    let store = state.lock_store()?;
    Ok((
        StatusCode::CREATED,
        Json(WatchlistSummary::from_watchlist(
            store.create_watchlist(&name)?,
            0,
        )),
    ))
}

pub(super) async fn rename_watchlist<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<WatchlistId>,
    Json(req): Json<RenameWatchlistRequest>,
) -> Result<Json<WatchlistSummary>, ApiError> {
    let name = validate_watchlist_name(&req.name)?;
    let store = state.lock_store()?;
    if !store.rename_watchlist(id, &name)? {
        return Err(ApiError::NotFound(format!("watchlist {id} not found")));
    }
    let wl = require_row(store.get_watchlist(id)?, "watchlist", id)?;
    let c = store
        .count_watchlist_members()?
        .get(&wl.id)
        .copied()
        .unwrap_or(0);
    Ok(Json(WatchlistSummary::from_watchlist(wl, c)))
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
    let assets = state.with_store(|s| {
        require_row(s.get_watchlist(id)?, "watchlist", id)?;
        Ok(s.list_watchlist_members(id)?)
    })?;
    Ok(Json(hydrate_watchlist_items(&state, assets, &query).await?))
}

pub(super) async fn add_watchlist_member<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<WatchlistId>,
    Json(req): Json<AddWatchlistRequest>,
) -> Result<(StatusCode, Json<WatchlistItemResponse>), ApiError> {
    state.with_store(|s| {
        require_row(s.get_watchlist(id)?, "watchlist", id)?;
        Ok(())
    })?;
    let asset = resolve_asset_for_tx(
        &state,
        req.asset_id,
        req.symbol.as_deref(),
        req.exchange.as_deref(),
        !req.no_lookup,
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(attach_and_quote(&state, id, asset).await?),
    ))
}

pub(super) async fn add_watchlist_member_by_path<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path((id, asset_id)): Path<(WatchlistId, AssetId)>,
) -> Result<(StatusCode, Json<WatchlistItemResponse>), ApiError> {
    let asset = state.with_store(|s| {
        require_row(s.get_watchlist(id)?, "watchlist", id)?;
        require_asset(s, asset_id)
    })?;
    Ok((
        StatusCode::CREATED,
        Json(attach_and_quote(&state, id, asset).await?),
    ))
}

pub(super) async fn remove_watchlist_member<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path((id, asset_id)): Path<(WatchlistId, AssetId)>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    require_row(store.get_watchlist(id)?, "watchlist", id)?;
    if !store.remove_watchlist_member(id, asset_id)? {
        return Err(ApiError::NotFound(format!(
            "asset {asset_id} is not on watchlist {id}"
        )));
    }
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn list_watchlist<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(query): Query<QuoteQuery>,
) -> Result<Json<Vec<WatchlistItemResponse>>, ApiError> {
    let assets = state.with_store(|s| Ok(s.list_watchlist()?))?;
    Ok(Json(hydrate_watchlist_items(&state, assets, &query).await?))
}

pub(super) async fn add_watchlist_item<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(req): Json<AddWatchlistRequest>,
) -> Result<(StatusCode, Json<WatchlistItemResponse>), ApiError> {
    let wl_id = state.with_store(|s| Ok(s.get_or_create_default_watchlist()?.id))?;
    let asset = resolve_asset_for_tx(
        &state,
        req.asset_id,
        req.symbol.as_deref(),
        req.exchange.as_deref(),
        !req.no_lookup,
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(attach_and_quote(&state, wl_id, asset).await?),
    ))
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

async fn hydrate_watchlist_items<P: MarketDataProvider>(
    state: &AppState<P>,
    assets: Vec<Asset>,
    query: &QuoteQuery,
) -> Result<Vec<WatchlistItemResponse>, ApiError> {
    let ttl = Duration::seconds(query.ttl_secs.unwrap_or(60));
    let now = Utc::now();
    let (mut quotes, misses) = state.with_store(|store| {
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
        Ok((quotes, misses))
    })?;

    if !misses.is_empty() {
        let provider = &state.provider;
        let fetched = join_all(
            misses
                .iter()
                .map(|a| async move { (a.clone(), provider.quote_summary(a).await) }),
        )
        .await;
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
    let cached = state.with_store(|store| {
        store.add_watchlist_member(watchlist_id, asset.id())?;
        Ok(store.get_cached_quote(asset.market_symbol())?)
    })?;
    let quote = match cached {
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
