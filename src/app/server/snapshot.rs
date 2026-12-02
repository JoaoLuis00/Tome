use std::collections::{HashMap, HashSet};

use axum::Json;
use axum::extract::{Path, Query, State};
use chrono::{DateTime, Duration, Utc};
use futures_util::future::join_all;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::asset::{Asset, Currency};
use crate::domain::portfolio::Portfolio;
use crate::domain::position::{Position, PositionValuation};
use crate::engine::portfolio_engine::{build_holdings, generate_snapshot};
use crate::errors::{EngineError, MarketDataError};
use crate::ids::{AssetId, PortfolioId};
use crate::market_data::{FxRates, MarketData, MarketDataProvider, QuoteSummary};

use super::{ApiError, AppState, require_portfolio};

#[derive(Deserialize)]
pub(super) struct HoldingsQuery {
    #[serde(default)]
    include_closed: bool,
}

#[derive(Serialize)]
pub(super) struct HoldingEntry {
    asset: Asset,
    position: Position,
    #[serde(with = "rust_decimal::serde::str")]
    net_dividends: Decimal,
}

#[derive(Serialize)]
pub(super) struct HoldingsResponse {
    portfolio: Portfolio,
    positions: Vec<HoldingEntry>,
}

pub(super) async fn get_holdings<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(portfolio_id): Path<PortfolioId>,
    Query(query): Query<HoldingsQuery>,
) -> Result<Json<HoldingsResponse>, ApiError> {
    let store = state.lock_store()?;
    let portfolio = require_portfolio(&store, portfolio_id)?;
    let txs = store.list_transactions(Some(portfolio_id), None)?;
    let holdings = build_holdings(&txs)?;

    let assets: HashMap<AssetId, Asset> = store
        .list_assets()?
        .into_iter()
        .map(|a| (a.id(), a))
        .collect();

    let mut positions: Vec<HoldingEntry> = holdings
        .into_iter()
        .filter(|(_, pos)| query.include_closed || pos.is_open())
        .map(|(id, pos)| {
            let asset = assets
                .get(&id)
                .cloned()
                .ok_or(EngineError::MissingAsset(id))?;
            let net_dividends = pos.net_dividends();
            Ok::<_, ApiError>(HoldingEntry {
                asset,
                position: pos,
                net_dividends,
            })
        })
        .collect::<Result<_, _>>()?;

    positions.sort_by(|a, b| {
        a.asset
            .ticker()
            .cmp(b.asset.ticker())
            .then_with(|| a.asset.exchange().cmp(b.asset.exchange()))
    });

    Ok(Json(HoldingsResponse {
        portfolio,
        positions,
    }))
}

#[derive(Deserialize)]
pub(super) struct SnapshotQuery {
    #[serde(default)]
    offline: bool,
    ttl_mins: Option<i64>,
    ttl_secs: Option<i64>,
}

#[derive(Serialize)]
pub(super) struct SnapshotPositionEntry {
    asset: Asset,
    valuation: PositionValuation,
    quote: Option<QuoteSummary>,
    #[serde(with = "rust_decimal::serde::str")]
    net_dividends: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    total_return: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    base_net_dividends: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    base_total_return: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    allocation_pct: Decimal,
}

#[derive(Serialize)]
pub(super) struct SnapshotResponse {
    portfolio: Portfolio,
    generated_at: DateTime<Utc>,
    base_currency: Currency,
    #[serde(with = "rust_decimal::serde::str")]
    total_cost_basis: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    total_market_value: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    total_realized_pnl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    total_unrealized_pnl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    total_pnl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    total_gross_dividends: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    total_dividend_tax: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    total_net_dividends: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    total_return: Decimal,
    positions: Vec<SnapshotPositionEntry>,
}

pub(super) async fn get_snapshot<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(portfolio_id): Path<PortfolioId>,
    Query(query): Query<SnapshotQuery>,
) -> Result<Json<SnapshotResponse>, ApiError> {
    let ttl = query
        .ttl_secs
        .map(Duration::seconds)
        .or_else(|| query.ttl_mins.map(Duration::minutes))
        .unwrap_or(state.default_cache_ttl);

    // Phase 1 (lock held briefly): read portfolio, transactions, assets, and cached quotes/FX.
    let (
        portfolio,
        txs,
        assets,
        mut market_data,
        mut quote_summaries,
        price_misses,
        mut fx_rates,
        fx_misses,
    ) = {
        let store = state.lock_store()?;
        let portfolio = require_portfolio(&store, portfolio_id)?;
        let txs = store.list_transactions(Some(portfolio_id), None)?;
        let holdings = build_holdings(&txs)?;

        let assets: HashMap<AssetId, Asset> = store
            .list_assets()?
            .into_iter()
            .map(|a| (a.id(), a))
            .collect();

        let open_assets: Vec<Asset> = holdings
            .iter()
            .filter(|(_, pos)| pos.is_open())
            .map(|(id, _)| {
                assets
                    .get(id)
                    .cloned()
                    .ok_or(EngineError::MissingAsset(*id))
            })
            .collect::<Result<_, _>>()?;

        let base_currency = portfolio.base_currency();
        let mut needed_fx: HashSet<(Currency, Currency)> = HashSet::new();
        for asset in &open_assets {
            if asset.currency() != base_currency {
                needed_fx.insert((asset.currency(), base_currency));
            }
        }
        for tx in &txs {
            if tx.fx_rate().is_none()
                && let Some(asset) = assets.get(&tx.asset_id())
                && asset.currency() != base_currency
            {
                needed_fx.insert((asset.currency(), base_currency));
            }
        }

        let now = Utc::now();
        let mut market_data = HashMap::new();
        let mut quote_summaries = HashMap::new();
        let mut price_misses = Vec::new();
        for asset in open_assets {
            if let Some(cached) = store.get_cached_quote(asset.market_symbol())?
                && (query.offline || now - cached.as_of <= ttl)
            {
                market_data.insert(
                    asset.id(),
                    MarketData::new(asset.id(), cached.price, cached.as_of),
                );
                quote_summaries.insert(asset.id(), cached);
                continue;
            }
            if query.offline {
                return Err(MarketDataError::NotFound(asset.id()).into());
            }
            price_misses.push(asset);
        }

        let mut fx_rates = FxRates::new();
        let mut fx_misses = Vec::new();
        for (from, to) in needed_fx {
            let symbol = FxRates::yahoo_symbol(from, to);
            if let Some(cached) = store.get_cached_price(&symbol)?
                && (query.offline || now - cached.as_of <= ttl)
            {
                fx_rates.insert(from, to, cached.price);
                continue;
            }
            if query.offline {
                return Err(MarketDataError::FxNotFound { from, to }.into());
            }
            fx_misses.push((from, to));
        }

        (
            portfolio,
            txs,
            assets,
            market_data,
            quote_summaries,
            price_misses,
            fx_rates,
            fx_misses,
        )
    };

    // Phase 2 (no lock held): fetch any cache misses concurrently from the provider.
    let provider = &state.provider;
    let fetched_quotes: Vec<(Asset, QuoteSummary)> = if !price_misses.is_empty() {
        let futures = price_misses.iter().map(|asset| async move {
            let summary = provider.quote_summary(asset).await?;
            Ok::<_, MarketDataError>((asset.clone(), summary))
        });
        let results = join_all(futures).await;
        results
            .into_iter()
            .collect::<Result<Vec<_>, MarketDataError>>()?
    } else {
        Vec::new()
    };

    let fetched_fx = if !fx_misses.is_empty() {
        state.provider.fx_rates(&fx_misses).await?
    } else {
        FxRates::new()
    };

    // Phase 3 (lock held briefly): persist fetched quotes/FX into SQLite cache.
    if !fetched_quotes.is_empty() || !fx_misses.is_empty() {
        let store = state.lock_store()?;
        for (asset, summary) in fetched_quotes {
            store.upsert_cached_quote(asset.market_symbol(), &summary)?;
            market_data.insert(
                asset.id(),
                MarketData::new(asset.id(), summary.price, summary.as_of),
            );
            quote_summaries.insert(asset.id(), summary);
        }
        let fetched_at = Utc::now();
        for (from, to) in &fx_misses {
            if let Some(rate) = fetched_fx.rate(*from, *to) {
                let symbol = FxRates::yahoo_symbol(*from, *to);
                store.upsert_cached_price(&symbol, rate, fetched_at)?;
                fx_rates.insert(*from, *to, rate);
            }
        }
    }

    let snapshot = generate_snapshot(
        portfolio.base_currency(),
        &txs,
        &assets,
        &market_data,
        &fx_rates,
    )?;

    let total_mv = snapshot.total_market_value();
    let mut positions: Vec<SnapshotPositionEntry> = snapshot
        .positions()
        .iter()
        .map(|val| {
            let asset_id = val.position().asset_id();
            let asset = assets
                .get(&asset_id)
                .cloned()
                .ok_or(EngineError::MissingAsset(asset_id))?;
            let allocation_pct = if total_mv > Decimal::ZERO {
                ((val.base_market_value() / total_mv) * Decimal::ONE_HUNDRED).round_dp(2)
            } else {
                Decimal::ZERO
            };
            Ok::<_, ApiError>(SnapshotPositionEntry {
                asset,
                quote: quote_summaries.get(&asset_id).cloned(),
                net_dividends: val.position().net_dividends(),
                total_return: val.total_return(),
                base_net_dividends: val.base_net_dividends(),
                base_total_return: val.base_total_return(),
                allocation_pct,
                valuation: val.clone(),
            })
        })
        .collect::<Result<_, _>>()?;

    positions.sort_by(|a, b| {
        a.asset
            .ticker()
            .cmp(b.asset.ticker())
            .then_with(|| a.asset.exchange().cmp(b.asset.exchange()))
    });

    Ok(Json(SnapshotResponse {
        portfolio,
        generated_at: snapshot.generated_at(),
        base_currency: snapshot.base_currency(),
        total_cost_basis: snapshot.total_cost_basis(),
        total_market_value: snapshot.total_market_value(),
        total_realized_pnl: snapshot.total_realized_pnl(),
        total_unrealized_pnl: snapshot.total_unrealized_pnl(),
        total_pnl: snapshot.total_pnl(),
        total_gross_dividends: snapshot.total_gross_dividends(),
        total_dividend_tax: snapshot.total_dividend_tax(),
        total_net_dividends: snapshot.total_net_dividends(),
        total_return: snapshot.total_return(),
        positions,
    }))
}
