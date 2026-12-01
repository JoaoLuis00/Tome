//! Axum HTTP JSON API server (`sextant serve`).
//!
//! Exposes portfolios, assets (including Yahoo Finance search/lookup),
//! transactions, holdings, and live/cached multi-currency snapshots over REST.
//! All monetary values are serialized as decimal strings to preserve exact
//! `rust_decimal` precision for web and native clients.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::{Json, Router};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tower_http::cors::{Any, CorsLayer};

use crate::app::storage::{StorageError, Store};
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::portfolio::Portfolio;
use crate::domain::position::{Position, PositionValuation};
use crate::domain::transaction::{Transaction, TransactionType};
use crate::engine::portfolio_engine::{build_holdings, generate_snapshot};
use crate::errors::{AssetError, EngineError, Error, MarketDataError, TransactionError};
use crate::ids::{AssetId, PortfolioId, TransactionId};
use crate::market_data::{AssetMetadata, FxRates, MarketData, MarketDataProvider, SearchResult};

/// Shared server state. `Store` sits behind a standard `Mutex` and is only
/// ever locked for brief synchronous SQLite operations (never across `.await`).
pub struct AppState<P: MarketDataProvider> {
    store: Arc<Mutex<Store>>,
    provider: Arc<P>,
    default_cache_ttl: Duration,
}

impl<P: MarketDataProvider> Clone for AppState<P> {
    fn clone(&self) -> Self {
        Self {
            store: Arc::clone(&self.store),
            provider: Arc::clone(&self.provider),
            default_cache_ttl: self.default_cache_ttl,
        }
    }
}

impl<P: MarketDataProvider> AppState<P> {
    pub fn new(store: Store, provider: P, default_cache_ttl: Duration) -> Self {
        Self {
            store: Arc::new(Mutex::new(store)),
            provider: Arc::new(provider),
            default_cache_ttl,
        }
    }

    fn lock_store(&self) -> Result<std::sync::MutexGuard<'_, Store>, ApiError> {
        self.store
            .lock()
            .map_err(|_| ApiError::Internal("database lock poisoned".into()))
    }
}

#[derive(Debug, Error)]
pub enum ApiError {
    #[error("{0}")]
    BadRequest(String),

    #[error("{0}")]
    NotFound(String),

    #[error("{0}")]
    Conflict(String),

    #[error("{0}")]
    Unprocessable(String),

    #[error("{0}")]
    BadGateway(String),

    #[error("{0}")]
    Internal(String),
}

impl From<StorageError> for ApiError {
    fn from(err: StorageError) -> Self {
        match &err {
            StorageError::Sqlite(rusqlite::Error::SqliteFailure(sqlite_err, _))
                if sqlite_err.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                ApiError::Conflict(err.to_string())
            }
            _ => ApiError::Internal(err.to_string()),
        }
    }
}

impl From<TransactionError> for ApiError {
    fn from(err: TransactionError) -> Self {
        ApiError::BadRequest(err.to_string())
    }
}

impl From<AssetError> for ApiError {
    fn from(err: AssetError) -> Self {
        ApiError::BadRequest(err.to_string())
    }
}

impl From<EngineError> for ApiError {
    fn from(err: EngineError) -> Self {
        ApiError::Unprocessable(err.to_string())
    }
}

impl From<MarketDataError> for ApiError {
    fn from(err: MarketDataError) -> Self {
        match err {
            MarketDataError::NotFound(_) | MarketDataError::FxNotFound { .. } => {
                ApiError::Unprocessable(err.to_string())
            }
            MarketDataError::FetchFailed { .. } | MarketDataError::ProviderUnavailable(_) => {
                ApiError::BadGateway(err.to_string())
            }
        }
    }
}

impl From<Error> for ApiError {
    fn from(err: Error) -> Self {
        match err {
            Error::Domain(e) => ApiError::BadRequest(e.to_string()),
            Error::Engine(e) => e.into(),
            Error::MarketData(e) => e.into(),
            Error::Storage(e) => e.into(),
        }
    }
}

#[derive(Serialize)]
struct ErrorBody {
    error: String,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self {
            ApiError::BadRequest(_) => StatusCode::BAD_REQUEST,
            ApiError::NotFound(_) => StatusCode::NOT_FOUND,
            ApiError::Conflict(_) => StatusCode::CONFLICT,
            ApiError::Unprocessable(_) => StatusCode::UNPROCESSABLE_ENTITY,
            ApiError::BadGateway(_) => StatusCode::BAD_GATEWAY,
            ApiError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (
            status,
            Json(ErrorBody {
                error: self.to_string(),
            }),
        )
            .into_response()
    }
}

/// Builds the full Axum router with permissive CORS so local frontend dev
/// servers and external clients can talk to `/api/*` directly.
pub fn router<P>(state: AppState<P>) -> Router
where
    P: MarketDataProvider + Send + Sync + 'static,
{
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        .route("/", get(root_info))
        .route("/api/health", get(health))
        .route(
            "/api/portfolios",
            get(list_portfolios::<P>).post(create_portfolio::<P>),
        )
        .route(
            "/api/portfolios/{id}",
            get(get_portfolio::<P>).delete(delete_portfolio::<P>),
        )
        .route(
            "/api/portfolios/{id}/transactions",
            get(list_transactions::<P>).post(create_transaction::<P>),
        )
        .route(
            "/api/portfolios/{id}/transactions/{tx_id}",
            delete(delete_transaction::<P>),
        )
        .route("/api/portfolios/{id}/holdings", get(get_holdings::<P>))
        .route("/api/portfolios/{id}/snapshot", get(get_snapshot::<P>))
        .route("/api/assets", get(list_assets::<P>).post(create_asset::<P>))
        .route("/api/assets/search", get(search_assets::<P>))
        .route("/api/assets/lookup", get(lookup_asset::<P>))
        .route(
            "/api/assets/{id}",
            get(get_asset::<P>).delete(delete_asset::<P>),
        )
        .layer(cors)
        .with_state(state)
}

/// Starts the HTTP server on `addr` with graceful Ctrl+C shutdown.
pub async fn serve<P>(addr: SocketAddr, state: AppState<P>) -> Result<(), std::io::Error>
where
    P: MarketDataProvider + Send + Sync + 'static,
{
    if let Ok(store) = state.store.lock() {
        let _ = store.get_or_create_default_portfolio();
    }

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, router(state))
        .with_graceful_shutdown(shutdown_signal())
        .await
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

// ---- Health & Root ----

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
    version: &'static str,
}

async fn root_info() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
    })
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
    })
}

// ---- Portfolios ----

#[derive(Deserialize)]
struct CreatePortfolioRequest {
    name: String,
    #[serde(default = "default_usd")]
    base_currency: Currency,
}

fn default_usd() -> Currency {
    Currency::Usd
}

async fn list_portfolios<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<Vec<Portfolio>>, ApiError> {
    let store = state.lock_store()?;
    Ok(Json(store.list_portfolios()?))
}

async fn create_portfolio<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(req): Json<CreatePortfolioRequest>,
) -> Result<(StatusCode, Json<Portfolio>), ApiError> {
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::BadRequest(
            "portfolio name cannot be empty".into(),
        ));
    }

    let store = state.lock_store()?;
    if store.find_portfolio_by_name(&name)?.is_some() {
        return Err(ApiError::Conflict(format!(
            "portfolio '{name}' already exists"
        )));
    }
    let portfolio = Portfolio::with_base_currency(name, req.base_currency);
    store.upsert_portfolio(&portfolio)?;
    Ok((StatusCode::CREATED, Json(portfolio)))
}

async fn get_portfolio<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<PortfolioId>,
) -> Result<Json<Portfolio>, ApiError> {
    let store = state.lock_store()?;
    let portfolio = store
        .get_portfolio(id)?
        .ok_or_else(|| ApiError::NotFound(format!("portfolio {id} not found")))?;
    Ok(Json(portfolio))
}

async fn delete_portfolio<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<PortfolioId>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    if store.get_portfolio(id)?.is_none() {
        return Err(ApiError::NotFound(format!("portfolio {id} not found")));
    }
    store.delete_portfolio(id)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Assets ----

#[derive(Deserialize)]
struct SearchAssetsQuery {
    q: String,
    #[serde(default = "default_search_limit")]
    limit: usize,
}

fn default_search_limit() -> usize {
    10
}

#[derive(Deserialize)]
struct LookupAssetQuery {
    symbol: String,
}

#[derive(Deserialize)]
struct CreateAssetRequest {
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

async fn list_assets<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<Vec<Asset>>, ApiError> {
    let store = state.lock_store()?;
    Ok(Json(store.list_assets()?))
}

async fn search_assets<P: MarketDataProvider>(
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

async fn lookup_asset<P: MarketDataProvider>(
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

async fn create_asset<P: MarketDataProvider>(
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

async fn get_asset<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<AssetId>,
) -> Result<Json<Asset>, ApiError> {
    let store = state.lock_store()?;
    let asset = store
        .get_asset(id)?
        .ok_or_else(|| ApiError::NotFound(format!("asset {id} not found")))?;
    Ok(Json(asset))
}

async fn delete_asset<P: MarketDataProvider>(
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

// ---- Transactions ----

#[derive(Deserialize)]
struct ListTransactionsQuery {
    asset_id: Option<AssetId>,
}

#[derive(Deserialize)]
struct CreateTransactionRequest {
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
struct TransactionEntry {
    #[serde(flatten)]
    transaction: Transaction,
    asset_ticker: String,
    asset_currency: Currency,
}

async fn list_transactions<P: MarketDataProvider>(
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

async fn create_transaction<P: MarketDataProvider>(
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

async fn delete_transaction<P: MarketDataProvider>(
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

// ---- Holdings & Snapshot ----

#[derive(Deserialize)]
struct HoldingsQuery {
    #[serde(default)]
    include_closed: bool,
}

#[derive(Serialize)]
struct HoldingEntry {
    asset: Asset,
    position: Position,
    #[serde(with = "rust_decimal::serde::str")]
    net_dividends: Decimal,
}

#[derive(Serialize)]
struct HoldingsResponse {
    portfolio: Portfolio,
    positions: Vec<HoldingEntry>,
}

async fn get_holdings<P: MarketDataProvider>(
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
struct SnapshotQuery {
    #[serde(default)]
    offline: bool,
    ttl_mins: Option<i64>,
}

#[derive(Serialize)]
struct SnapshotPositionEntry {
    asset: Asset,
    valuation: PositionValuation,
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
struct SnapshotResponse {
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

async fn get_snapshot<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(portfolio_id): Path<PortfolioId>,
    Query(query): Query<SnapshotQuery>,
) -> Result<Json<SnapshotResponse>, ApiError> {
    let ttl = query
        .ttl_mins
        .map(Duration::minutes)
        .unwrap_or(state.default_cache_ttl);

    // Phase 1 (lock held briefly): read portfolio, transactions, assets, and cached prices/FX.
    let (portfolio, txs, assets, mut market_data, price_misses, mut fx_rates, fx_misses) = {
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
        let mut price_misses = Vec::new();
        for asset in open_assets {
            if let Some(cached) = store.get_cached_price(asset.market_symbol())?
                && (query.offline || now - cached.as_of <= ttl)
            {
                market_data.insert(
                    asset.id(),
                    MarketData::new(asset.id(), cached.price, cached.as_of),
                );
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
            price_misses,
            fx_rates,
            fx_misses,
        )
    };

    // Phase 2 (no lock held): fetch any cache misses concurrently from the provider.
    let fetched_prices = if !price_misses.is_empty() {
        let refs: Vec<&Asset> = price_misses.iter().collect();
        state.provider.prices(&refs).await?
    } else {
        HashMap::new()
    };

    let fetched_fx = if !fx_misses.is_empty() {
        state.provider.fx_rates(&fx_misses).await?
    } else {
        FxRates::new()
    };

    // Phase 3 (lock held briefly): persist fetched quotes/FX into SQLite cache.
    if !fetched_prices.is_empty() || !fx_misses.is_empty() {
        let store = state.lock_store()?;
        for asset in &price_misses {
            if let Some(md) = fetched_prices.get(&asset.id()) {
                store.upsert_cached_price(asset.market_symbol(), md.price, md.as_of)?;
                market_data.insert(asset.id(), md.clone());
            }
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

// ---- Helpers ----

fn require_portfolio(store: &Store, id: PortfolioId) -> Result<Portfolio, ApiError> {
    store
        .get_portfolio(id)?
        .ok_or_else(|| ApiError::NotFound(format!("portfolio {id} not found")))
}

fn ensure_portfolio_exists(store: &Store, id: PortfolioId) -> Result<(), ApiError> {
    require_portfolio(store, id).map(|_| ())
}

async fn resolve_asset_for_tx<P: MarketDataProvider>(
    state: &AppState<P>,
    asset_id: Option<AssetId>,
    symbol: Option<&str>,
    exchange: Option<&str>,
    allow_auto_register: bool,
) -> Result<Asset, ApiError> {
    if let Some(id) = asset_id {
        let store = state.lock_store()?;
        return store
            .get_asset(id)?
            .ok_or_else(|| ApiError::NotFound(format!("asset {id} not found")));
    }

    let sym = symbol
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::BadRequest("either `asset_id` or `symbol` is required".into()))?;

    {
        let store = state.lock_store()?;
        if let Some(ex) = exchange {
            if let Some(found) = store.find_asset_by_ticker_exchange(sym, ex)? {
                return Ok(found);
            }
        } else {
            if let Some(found) = store.find_asset_by_yahoo_symbol(sym)? {
                return Ok(found);
            }
            let matches = store.find_assets_by_ticker(sym)?;
            if matches.len() == 1 {
                return Ok(matches.into_iter().next().unwrap());
            }
            if matches.len() > 1 {
                let list = matches
                    .iter()
                    .map(|a| format!("{} ({})", a.ticker(), a.exchange()))
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(ApiError::BadRequest(format!(
                    "multiple assets match '{sym}': {list} (provide `exchange` or `asset_id`)"
                )));
            }
        }
    }

    if !allow_auto_register {
        return Err(ApiError::NotFound(format!("asset '{sym}' not found")));
    }

    let mut meta = state.provider.lookup_asset(sym).await?;
    if let Some(ex) = exchange {
        meta.exchange = ex.to_string();
    }
    let asset = meta.into_asset();

    let store = state.lock_store()?;
    if let Some(existing) =
        store.find_asset_by_ticker_exchange(asset.ticker().as_str(), asset.exchange())?
    {
        return Ok(existing);
    }
    store.upsert_asset(&asset)?;
    Ok(asset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::market_data::MockProvider;
    use axum::body::{Body, to_bytes};
    use axum::http::{Method, Request};
    use rust_decimal::dec;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    async fn send_json(
        app: &Router,
        method: Method,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        let req_body = if let Some(payload) = body {
            builder = builder.header("content-type", "application/json");
            Body::from(payload.to_string())
        } else {
            Body::empty()
        };

        let response = app
            .clone()
            .oneshot(builder.body(req_body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let json = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, json)
    }

    fn sample_provider() -> MockProvider {
        MockProvider::new()
            .with_search_results(vec![
                SearchResult {
                    symbol: "AAPL".into(),
                    name: "Apple Inc.".into(),
                    exchange: "NMS".into(),
                    quote_type: "EQUITY".into(),
                },
                SearchResult {
                    symbol: "VWCE.DE".into(),
                    name: "Vanguard FTSE All-World UCITS ETF".into(),
                    exchange: "GER".into(),
                    quote_type: "ETF".into(),
                },
            ])
            .with_metadata(AssetMetadata {
                symbol: "AAPL".into(),
                name: "Apple Inc.".into(),
                exchange: "NASDAQ".into(),
                currency: Currency::Usd,
                asset_type: AssetType::Stock,
            })
            .with_metadata(AssetMetadata {
                symbol: "VWCE.DE".into(),
                name: "Vanguard FTSE All-World UCITS ETF".into(),
                exchange: "XETRA".into(),
                currency: Currency::Eur,
                asset_type: AssetType::Etf,
            })
    }

    #[tokio::test]
    async fn health_and_portfolio_crud_endpoints_work() {
        let store = Store::open_in_memory().unwrap();
        let app = router(AppState::new(
            store,
            sample_provider(),
            Duration::minutes(15),
        ));

        let (status, health) = send_json(&app, Method::GET, "/api/health", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(health["status"], "ok");

        // Create default USD portfolio
        let (status, created) = send_json(
            &app,
            Method::POST,
            "/api/portfolios",
            Some(json!({ "name": "Main" })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(created["name"], "Main");
        assert_eq!(created["base_currency"], "USD");
        let id = created["id"].as_str().unwrap().to_string();

        // Duplicate name -> 409 Conflict
        let (status, _) = send_json(
            &app,
            Method::POST,
            "/api/portfolios",
            Some(json!({ "name": "Main", "base_currency": "EUR" })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);

        // Fetch and list
        let (status, fetched) =
            send_json(&app, Method::GET, &format!("/api/portfolios/{id}"), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(fetched["id"], id);

        let (status, list) = send_json(&app, Method::GET, "/api/portfolios", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(list.as_array().unwrap().len(), 1);

        // Delete -> 204, then GET -> 404
        let (status, _) =
            send_json(&app, Method::DELETE, &format!("/api/portfolios/{id}"), None).await;
        assert_eq!(status, StatusCode::NO_CONTENT);

        let (status, _) =
            send_json(&app, Method::GET, &format!("/api/portfolios/{id}"), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn end_to_end_api_multi_currency_transactions_holdings_and_cached_snapshot() {
        let store = Store::open_in_memory().unwrap();
        let portfolio = store.get_or_create_default_portfolio().unwrap();
        let pid = portfolio.id().to_string();

        // Pre-seed provider with quotes once we know the created asset IDs
        let state = AppState::new(store, sample_provider(), Duration::minutes(15));
        let app = router(state.clone());

        // 1. Search and lookup
        let (status, search) =
            send_json(&app, Method::GET, "/api/assets/search?q=vanguard", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(search[0]["symbol"], "VWCE.DE");

        let (status, meta) =
            send_json(&app, Method::GET, "/api/assets/lookup?symbol=AAPL", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(meta["currency"], "USD");

        // 2. Buy AAPL (auto-registers asset) and VWCE.DE (with historical FX rate)
        let (status, aapl_tx) = send_json(
            &app,
            Method::POST,
            &format!("/api/portfolios/{pid}/transactions"),
            Some(json!({
                "symbol": "AAPL",
                "kind": "buy",
                "quantity": "10",
                "price": "150",
                "fee": "0",
                "date": "2024-01-10"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        let aapl_id: AssetId = aapl_tx["asset_id"].as_str().unwrap().parse().unwrap();

        let (status, vwce_tx) = send_json(
            &app,
            Method::POST,
            &format!("/api/portfolios/{pid}/transactions"),
            Some(json!({
                "symbol": "VWCE.DE",
                "kind": "buy",
                "quantity": "10",
                "price": "100",
                "fx_rate": "1.10",
                "date": "2024-01-15"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        let vwce_id: AssetId = vwce_tx["asset_id"].as_str().unwrap().parse().unwrap();

        // 3. Dividend on AAPL
        let (status, _) = send_json(
            &app,
            Method::POST,
            &format!("/api/portfolios/{pid}/transactions"),
            Some(json!({
                "asset_id": aapl_id,
                "kind": "dividend",
                "amount": "20",
                "tax": "3",
                "date": "2024-03-01"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);

        // 4. Oversell rejected with 422
        let (status, err) = send_json(
            &app,
            Method::POST,
            &format!("/api/portfolios/{pid}/transactions"),
            Some(json!({
                "asset_id": aapl_id,
                "kind": "sell",
                "quantity": "50",
                "price": "200"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(err["error"].as_str().unwrap().contains("oversold"));

        // 5. Deleting a referenced asset returns 409 Conflict
        let (status, _) = send_json(
            &app,
            Method::DELETE,
            &format!("/api/assets/{aapl_id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);

        // 6. Enriched holdings endpoint
        let (status, holdings) = send_json(
            &app,
            Method::GET,
            &format!("/api/portfolios/{pid}/holdings"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(holdings["positions"].as_array().unwrap().len(), 2);
        assert_eq!(holdings["positions"][0]["asset"]["ticker"], "AAPL");
        assert_eq!(holdings["positions"][0]["net_dividends"], "17");

        // 7. Live snapshot with priced provider, populating SQLite cache
        let priced = sample_provider()
            .with_price(aapl_id, dec!(200))
            .with_price(vwce_id, dec!(100))
            .with_fx_rate(Currency::Eur, Currency::Usd, dec!(1.20));
        let priced_state = AppState {
            store: Arc::clone(&state.store),
            provider: Arc::new(priced),
            default_cache_ttl: Duration::minutes(15),
        };
        let priced_app = router(priced_state);

        // AAPL: 10 @ $200 = $2000 (basis $1500, +$500 unreal, +$17 net div)
        // VWCE: 10 @ €100 * 1.20 = $1200 (basis $1100, +$100 FX unreal)
        // Total MV = $3200, Cost = $2600, Unreal = $600, Total Return = $617
        let (status, snap) = send_json(
            &priced_app,
            Method::GET,
            &format!("/api/portfolios/{pid}/snapshot"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let parse_dec = |v: &Value| v.as_str().unwrap().parse::<Decimal>().unwrap();
        assert_eq!(snap["base_currency"], "USD");
        assert_eq!(parse_dec(&snap["total_market_value"]), dec!(3200));
        assert_eq!(parse_dec(&snap["total_cost_basis"]), dec!(2600));
        assert_eq!(parse_dec(&snap["total_unrealized_pnl"]), dec!(600));
        assert_eq!(parse_dec(&snap["total_net_dividends"]), dec!(17));
        assert_eq!(parse_dec(&snap["total_return"]), dec!(617));
        assert_eq!(
            parse_dec(&snap["positions"][0]["allocation_pct"]),
            dec!(62.5)
        );
        assert_eq!(
            parse_dec(&snap["positions"][1]["allocation_pct"]),
            dec!(37.5)
        );

        // 8. Offline snapshot serves cleanly from cache using an empty MockProvider
        let offline_state = AppState {
            store: Arc::clone(&state.store),
            provider: Arc::new(MockProvider::new()),
            default_cache_ttl: Duration::seconds(0),
        };
        let offline_app = router(offline_state);
        let (status, offline_snap) = send_json(
            &offline_app,
            Method::GET,
            &format!("/api/portfolios/{pid}/snapshot?offline=true"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(parse_dec(&offline_snap["total_market_value"]), dec!(3200));

        // 9. List & delete transaction
        let (status, txs) = send_json(
            &app,
            Method::GET,
            &format!("/api/portfolios/{pid}/transactions"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(txs.as_array().unwrap().len(), 3);
        let tx_to_del = txs[2]["id"].as_str().unwrap();

        let (status, _) = send_json(
            &app,
            Method::DELETE,
            &format!("/api/portfolios/{pid}/transactions/{tx_to_del}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn manual_asset_creation_validates_required_fields() {
        let store = Store::open_in_memory().unwrap();
        let app = router(AppState::new(
            store,
            MockProvider::new(),
            Duration::minutes(15),
        ));

        let (status, err) = send_json(
            &app,
            Method::POST,
            "/api/assets",
            Some(json!({ "symbol": "IWDA", "no_lookup": true })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(
            err["error"]
                .as_str()
                .unwrap()
                .contains("missing required fields")
        );

        let (status, asset) = send_json(
            &app,
            Method::POST,
            "/api/assets",
            Some(json!({
                "symbol": "IWDA",
                "no_lookup": true,
                "name": "iShares Core MSCI World",
                "exchange": "AMS",
                "currency": "EUR",
                "asset_type": "etf",
                "yahoo_symbol": "IWDA.AS"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(asset["ticker"], "IWDA");
        assert_eq!(asset["yahoo_symbol"], "IWDA.AS");
    }
}
