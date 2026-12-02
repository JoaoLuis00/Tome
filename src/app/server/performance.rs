use std::collections::{HashMap, HashSet};

use axum::Json;
use axum::extract::{Path, Query, State};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use futures_util::future::try_join_all;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::asset::{Asset, Currency};
use crate::domain::performance::{PerformancePoint, PerformanceRange};
use crate::domain::portfolio::Portfolio;
use crate::engine::performance::compute_performance;
use crate::errors::{EngineError, MarketDataError};
use crate::ids::{AssetId, PortfolioId};
use crate::market_data::{FxRates, HistoricalFxRates, MarketDataProvider};

use super::{ApiError, AppState, require_portfolio};

#[derive(Deserialize)]
pub(super) struct PerformanceQuery {
    #[serde(default = "default_perf_range")]
    range: String,
    #[serde(default)]
    offline: bool,
    ttl_mins: Option<i64>,
}

fn default_perf_range() -> String {
    "1y".to_string()
}

#[derive(Serialize)]
pub(super) struct PerformanceResponse {
    portfolio: Portfolio,
    range: PerformanceRange,
    generated_at: DateTime<Utc>,
    base_currency: Currency,
    start_date: Option<NaiveDate>,
    end_date: NaiveDate,
    #[serde(with = "rust_decimal::serde::str_option")]
    twr_pct: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    xirr_pct: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    max_drawdown_pct: Option<Decimal>,
    series: Vec<PerformancePoint>,
}

pub(super) async fn get_performance<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(portfolio_id): Path<PortfolioId>,
    Query(query): Query<PerformanceQuery>,
) -> Result<Json<PerformanceResponse>, ApiError> {
    let range = PerformanceRange::parse(&query.range).ok_or_else(|| {
        ApiError::BadRequest(format!(
            "unsupported range '{}' (expected 1m, 3m, 6m, ytd, 1y, or all)",
            query.range
        ))
    })?;
    let ttl = Duration::minutes(query.ttl_mins.unwrap_or(60));
    let now = Utc::now();
    let today = now.date_naive();

    // Phase 1: Read portfolio, transactions, assets, and cached daily series.
    let (
        portfolio,
        txs,
        assets,
        buffered_start,
        end_date,
        mut daily_prices,
        price_misses,
        mut fx_map,
        fx_misses,
    ) = {
        let store = state.lock_store()?;
        let portfolio = require_portfolio(&store, portfolio_id)?;
        let txs = store.list_transactions(Some(portfolio_id), None)?;
        if txs.is_empty() {
            return Ok(Json(PerformanceResponse {
                base_currency: portfolio.base_currency(),
                portfolio,
                range,
                generated_at: now,
                start_date: None,
                end_date: today,
                twr_pct: None,
                xirr_pct: None,
                max_drawdown_pct: None,
                series: Vec::new(),
            }));
        }

        let assets: HashMap<AssetId, Asset> = store
            .list_assets()?
            .into_iter()
            .map(|a| (a.id(), a))
            .collect();

        let first_tx_date = txs.iter().map(|t| t.date()).min().unwrap();
        let last_tx_date = txs.iter().map(|t| t.date()).max().unwrap();
        let end_date = today.max(last_tx_date);
        let buffered_start = first_tx_date - Duration::days(7);

        let mut referenced_assets = Vec::new();
        let mut seen_assets = HashSet::new();
        let mut needed_fx = HashSet::new();
        let base_ccy = portfolio.base_currency();

        for tx in &txs {
            if seen_assets.insert(tx.asset_id()) {
                let asset = assets
                    .get(&tx.asset_id())
                    .cloned()
                    .ok_or(EngineError::MissingAsset(tx.asset_id()))?;
                if asset.currency() != base_ccy {
                    needed_fx.insert((asset.currency(), base_ccy));
                }
                referenced_assets.push(asset);
            }
        }

        let mut daily_prices = HashMap::new();
        let mut price_misses = Vec::new();
        for asset in referenced_assets {
            let sym = asset.market_symbol();
            let cached = store.get_daily_prices(sym, buffered_start, end_date)?;
            if query.offline {
                if !cached.is_empty() {
                    daily_prices.insert(asset.id(), cached);
                    continue;
                }
                return Err(MarketDataError::NotFound(asset.id()).into());
            }
            if let Some(meta) = store.get_daily_price_meta(sym)?
                && meta.earliest_date <= buffered_start
                && meta.latest_date >= end_date
                && now - meta.as_of <= ttl
                && !cached.is_empty()
            {
                daily_prices.insert(asset.id(), cached);
                continue;
            }
            price_misses.push(asset);
        }

        let mut fx_map = HashMap::new();
        let mut fx_misses = Vec::new();
        for (from, to) in needed_fx {
            let sym = FxRates::yahoo_symbol(from, to);
            let cached = store.get_daily_prices(&sym, buffered_start, end_date)?;
            if query.offline {
                if !cached.is_empty() {
                    fx_map.insert((from, to), cached);
                    continue;
                }
                return Err(MarketDataError::FxNotFound { from, to }.into());
            }
            if let Some(meta) = store.get_daily_price_meta(&sym)?
                && meta.earliest_date <= buffered_start
                && meta.latest_date >= end_date
                && now - meta.as_of <= ttl
                && !cached.is_empty()
            {
                fx_map.insert((from, to), cached);
                continue;
            }
            fx_misses.push((from, to));
        }

        (
            portfolio,
            txs,
            assets,
            buffered_start,
            end_date,
            daily_prices,
            price_misses,
            fx_map,
            fx_misses,
        )
    };

    // Phase 2: Concurrently fetch missing daily closes and FX series without holding the DB lock.
    let provider = &state.provider;
    let fetched_prices = if !price_misses.is_empty() {
        let futures = price_misses.iter().map(|asset| async move {
            let series = provider
                .daily_closes(asset, buffered_start, end_date)
                .await?;
            Ok::<_, MarketDataError>((asset.clone(), series))
        });
        try_join_all(futures).await?
    } else {
        Vec::new()
    };

    let fetched_fx = if !fx_misses.is_empty() {
        let futures = fx_misses.iter().map(|&(from, to)| async move {
            let series = provider
                .daily_fx_rates(from, to, buffered_start, end_date)
                .await?;
            Ok::<_, MarketDataError>((from, to, series))
        });
        try_join_all(futures).await?
    } else {
        Vec::new()
    };

    // Phase 3: Persist newly fetched history and overlay today's spot prices/FX.
    {
        let store = state.lock_store()?;
        let fetched_at = Utc::now();

        for (asset, series) in fetched_prices {
            store.upsert_daily_prices(
                asset.market_symbol(),
                &series,
                buffered_start,
                end_date,
                fetched_at,
            )?;
            daily_prices.insert(asset.id(), series);
        }
        for (from, to, series) in fetched_fx {
            let sym = FxRates::yahoo_symbol(from, to);
            store.upsert_daily_prices(&sym, &series, buffered_start, end_date, fetched_at)?;
            fx_map.insert((from, to), series);
        }

        if end_date >= today {
            for asset_id in daily_prices.keys().copied().collect::<Vec<_>>() {
                if let Some(asset) = assets.get(&asset_id)
                    && let Some(spot) = store.get_cached_price(asset.market_symbol())?
                    && spot.as_of.date_naive() == today
                {
                    daily_prices
                        .entry(asset_id)
                        .or_default()
                        .insert(today, spot.price);
                }
            }
            for ((from, to), series) in &mut fx_map {
                let sym = FxRates::yahoo_symbol(*from, *to);
                if let Some(spot) = store.get_cached_price(&sym)?
                    && spot.as_of.date_naive() == today
                {
                    series.insert(today, spot.price);
                }
            }
        }
    }

    let mut daily_fx = HistoricalFxRates::new();
    for ((from, to), series) in fx_map {
        daily_fx.insert(from, to, series);
    }

    let perf = compute_performance(
        portfolio.base_currency(),
        &txs,
        &assets,
        &daily_prices,
        &daily_fx,
        range,
        end_date,
    )?;

    Ok(Json(PerformanceResponse {
        portfolio,
        range: perf.range,
        generated_at: Utc::now(),
        base_currency: perf.base_currency,
        start_date: perf.start_date,
        end_date: perf.end_date,
        twr_pct: perf.twr_pct,
        xirr_pct: perf.xirr_pct,
        max_drawdown_pct: perf.max_drawdown_pct,
        series: perf.series,
    }))
}
