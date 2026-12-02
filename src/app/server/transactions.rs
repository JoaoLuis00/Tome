use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::asset::{Asset, Currency};
use crate::domain::transaction::{Transaction, TransactionType};
use crate::engine::portfolio_engine::build_holdings;
use crate::ids::{AssetId, PortfolioId, TransactionId};
use crate::market_data::MarketDataProvider;

use super::{ApiError, AppState, ensure_portfolio_exists, resolve_asset_for_tx};

#[derive(Deserialize)]
pub(super) struct ListTransactionsQuery {
    asset_id: Option<AssetId>,
}

#[derive(Deserialize)]
pub(super) struct CreateTransactionRequest {
    asset_id: Option<AssetId>,
    symbol: Option<String>,
    exchange: Option<String>,
    #[serde(default)]
    no_lookup: bool,
    date: Option<NaiveDate>,
    fx_rate: Option<Decimal>,
    notes: Option<String>,
    #[serde(flatten)]
    details: CreateTransactionKind,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum CreateTransactionKind {
    Buy {
        quantity: Decimal,
        price: Decimal,
        #[serde(default)]
        fee: Decimal,
    },
    Sell {
        quantity: Decimal,
        price: Decimal,
        #[serde(default)]
        fee: Decimal,
    },
    Dividend {
        amount: Decimal,
        #[serde(default)]
        tax: Decimal,
    },
    Split {
        ratio: Decimal,
    },
}

#[derive(Serialize)]
pub(super) struct TransactionEntry {
    #[serde(flatten)]
    transaction: Transaction,
    asset_ticker: String,
    asset_currency: Currency,
}

pub(super) async fn list_transactions<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(portfolio_id): Path<PortfolioId>,
    Query(query): Query<ListTransactionsQuery>,
) -> Result<Json<Vec<TransactionEntry>>, ApiError> {
    let store = state.lock_store()?;
    ensure_portfolio_exists(&store, portfolio_id)?;

    let txs = store.list_transactions(Some(portfolio_id), query.asset_id)?;
    let assets: HashMap<AssetId, Asset> = store
        .list_assets()?
        .into_iter()
        .map(|a| (a.id(), a))
        .collect();

    let entries = txs
        .into_iter()
        .map(|tx| {
            let asset = assets.get(&tx.asset_id());
            TransactionEntry {
                asset_ticker: asset
                    .map(|a| a.ticker().to_string())
                    .unwrap_or_else(|| tx.asset_id().to_string()),
                asset_currency: asset.map(|a| a.currency()).unwrap_or(Currency::Usd),
                transaction: tx,
            }
        })
        .collect();

    Ok(Json(entries))
}

pub(super) async fn create_transaction<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(portfolio_id): Path<PortfolioId>,
    Json(req): Json<CreateTransactionRequest>,
) -> Result<(StatusCode, Json<Transaction>), ApiError> {
    {
        let store = state.lock_store()?;
        ensure_portfolio_exists(&store, portfolio_id)?;
    }

    let is_buy = matches!(req.details, CreateTransactionKind::Buy { .. });
    let tx_type = match req.details {
        CreateTransactionKind::Buy {
            quantity,
            price,
            fee,
        } => TransactionType::buy_with_fee(quantity, price, fee)?,
        CreateTransactionKind::Sell {
            quantity,
            price,
            fee,
        } => TransactionType::sell_with_fee(quantity, price, fee)?,
        CreateTransactionKind::Dividend { amount, tax } => TransactionType::dividend(amount, tax)?,
        CreateTransactionKind::Split { ratio } => TransactionType::split(ratio)?,
    };

    let asset = resolve_asset_for_tx(
        &state,
        req.asset_id,
        req.symbol.as_deref(),
        req.exchange.as_deref(),
        is_buy && !req.no_lookup,
    )
    .await?;

    let date = req.date.unwrap_or_else(|| Utc::now().date_naive());
    let mut tx = Transaction::new(portfolio_id, asset.id(), date, tx_type, req.notes)?;
    if let Some(rate) = req.fx_rate {
        tx = tx.with_fx_rate(rate)?;
    }

    let store = state.lock_store()?;
    let mut existing = store.list_transactions(Some(portfolio_id), Some(asset.id()))?;
    existing.push(tx.clone());
    build_holdings(&existing)?;
    store.upsert_transaction(&tx)?;

    Ok((StatusCode::CREATED, Json(tx)))
}

pub(super) async fn delete_transaction<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path((portfolio_id, tx_id)): Path<(PortfolioId, TransactionId)>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    ensure_portfolio_exists(&store, portfolio_id)?;

    let tx = store
        .get_transaction(tx_id)?
        .filter(|t| t.portfolio_id() == portfolio_id)
        .ok_or_else(|| ApiError::NotFound(format!("transaction {tx_id} not found")))?;

    store.delete_transaction(tx.id())?;
    Ok(StatusCode::NO_CONTENT)
}
