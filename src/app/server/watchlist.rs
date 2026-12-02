use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{Duration, Utc};
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};

use crate::domain::asset::Asset;
use crate::ids::AssetId;
use crate::market_data::{MarketDataProvider, QuoteSummary};

use super::market::QuoteQuery;
use super::{ApiError, AppState, resolve_asset_for_tx};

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

pub(super) async fn list_watchlist<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(query): Query<QuoteQuery>,
) -> Result<Json<Vec<WatchlistItemResponse>>, ApiError> {
    let ttl = Duration::seconds(query.ttl_secs.unwrap_or(60));
    let now = Utc::now();

    let (assets, mut quotes, misses) = {
        let store = state.lock_store()?;
        let assets = store.list_watchlist()?;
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
        (assets, quotes, misses)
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

    let items = assets
        .into_iter()
        .map(|asset| {
            let quote = quotes.remove(&asset.id());
            WatchlistItemResponse { asset, quote }
        })
        .collect();

    Ok(Json(items))
}

pub(super) async fn add_watchlist_item<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(req): Json<AddWatchlistRequest>,
) -> Result<(StatusCode, Json<WatchlistItemResponse>), ApiError> {
    let asset = resolve_asset_for_tx(
        &state,
        req.asset_id,
        req.symbol.as_deref(),
        req.exchange.as_deref(),
        !req.no_lookup,
    )
    .await?;

    let cached_quote = {
        let store = state.lock_store()?;
        store.add_to_watchlist(asset.id())?;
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

    Ok((
        StatusCode::CREATED,
        Json(WatchlistItemResponse { asset, quote }),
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
