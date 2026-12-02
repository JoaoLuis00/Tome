//! Axum HTTP JSON API server (`tome serve`).
//!
//! Exposes portfolios, assets (including Yahoo Finance search/lookup),
//! transactions, holdings, and live/cached multi-currency snapshots over REST.
//! All monetary values are serialized as decimal strings to preserve exact
//! `rust_decimal` precision for web and native clients.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::{Json, Router};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use futures_util::future::{join_all, try_join_all};
use rust_decimal::Decimal;
use rust_embed::Embed;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tower_http::cors::{Any, CorsLayer};

#[derive(Embed)]
#[folder = "web/dist"]
struct WebAssets;

use crate::app::storage::{StorageError, Store};
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::performance::{PerformancePoint, PerformanceRange};
use crate::domain::portfolio::Portfolio;
use crate::domain::position::{Position, PositionValuation};
use crate::domain::transaction::{Transaction, TransactionType};
use crate::engine::performance::compute_performance;
use crate::engine::portfolio_engine::{build_holdings, generate_snapshot};
use crate::errors::{AssetError, EngineError, Error, MarketDataError, TransactionError};
use crate::ids::{AssetId, PortfolioId, TransactionId};
use crate::market_data::{
    AssetFundamentals, AssetMetadata, Candle, ChartRange, FxRates, HistoricalFxRates, MarketData,
    MarketDataProvider, QuoteSummary, SearchResult,
};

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
        .route(
            "/api/portfolios/{id}/performance",
            get(get_performance::<P>),
        )
        .route("/api/assets", get(list_assets::<P>).post(create_asset::<P>))
        .route("/api/assets/search", get(search_assets::<P>))
        .route("/api/assets/lookup", get(lookup_asset::<P>))
        .route(
            "/api/assets/{id}",
            get(get_asset::<P>).delete(delete_asset::<P>),
        )
        .route("/api/assets/{id}/quote", get(get_asset_quote::<P>))
        .route("/api/assets/{id}/history", get(get_asset_history::<P>))
        .route(
            "/api/assets/{id}/fundamentals",
            get(get_asset_fundamentals::<P>),
        )
        .route(
            "/api/watchlist",
            get(list_watchlist::<P>).post(add_watchlist_item::<P>),
        )
        .route(
            "/api/watchlist/{asset_id}",
            delete(remove_watchlist_item::<P>),
        )
        .fallback(serve_static)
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

// ---- Health & Embedded Frontend ----

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
    version: &'static str,
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
    })
}

async fn serve_static(uri: Uri) -> Response {
    let raw = uri.path().trim_start_matches('/');
    if raw == "api" || raw.starts_with("api/") {
        return ApiError::NotFound(format!("endpoint '/{raw}' not found")).into_response();
    }

    let path = if raw.is_empty() { "index.html" } else { raw };

    if let Some(file) = WebAssets::get(path) {
        return embedded_file_response(path, file.data.into_owned());
    }

    // SPA fallback: serve index.html for client-side routes if the web bundle was built.
    if !path.contains('.')
        && let Some(index) = WebAssets::get("index.html")
    {
        return embedded_file_response("index.html", index.data.into_owned());
    }

    if raw.is_empty() {
        return Json(HealthResponse {
            status: "ok",
            version: env!("CARGO_PKG_VERSION"),
        })
        .into_response();
    }

    StatusCode::NOT_FOUND.into_response()
}

fn embedded_file_response(path: &str, bytes: Vec<u8>) -> Response {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let cache = if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime.as_ref())
        .header(header::CACHE_CONTROL, cache)
        .body(Body::from(bytes))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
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
    ttl_secs: Option<i64>,
}

#[derive(Serialize)]
struct SnapshotPositionEntry {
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

#[derive(Deserialize)]
struct PerformanceQuery {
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
struct PerformanceResponse {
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

async fn get_performance<P: MarketDataProvider>(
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

// ---- Asset Quote, History & Watchlist ----

#[derive(Deserialize)]
struct QuoteQuery {
    #[serde(default)]
    offline: bool,
    ttl_secs: Option<i64>,
}

#[derive(Serialize)]
struct AssetQuoteResponse {
    asset: Asset,
    quote: QuoteSummary,
}

async fn get_asset_quote<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<AssetId>,
    Query(query): Query<QuoteQuery>,
) -> Result<Json<AssetQuoteResponse>, ApiError> {
    let ttl = Duration::seconds(query.ttl_secs.unwrap_or(60));
    let (asset, cached) = {
        let store = state.lock_store()?;
        let asset = store
            .get_asset(id)?
            .ok_or_else(|| ApiError::NotFound(format!("asset {id} not found")))?;
        let cached = store.get_cached_quote(asset.market_symbol())?;
        (asset, cached)
    };

    let now = Utc::now();
    if let Some(q) = cached
        && (query.offline || now - q.as_of <= ttl)
    {
        return Ok(Json(AssetQuoteResponse { asset, quote: q }));
    }

    if query.offline {
        return Err(MarketDataError::NotFound(asset.id()).into());
    }

    let quote = state.provider.quote_summary(&asset).await?;
    {
        let store = state.lock_store()?;
        store.upsert_cached_quote(asset.market_symbol(), &quote)?;
    }

    Ok(Json(AssetQuoteResponse { asset, quote }))
}

#[derive(Deserialize)]
struct HistoryQuery {
    #[serde(default = "default_chart_range")]
    range: String,
    #[serde(default)]
    offline: bool,
}

fn default_chart_range() -> String {
    "1y".to_string()
}

#[derive(Serialize)]
struct AssetHistoryResponse {
    asset: Asset,
    range: ChartRange,
    as_of: DateTime<Utc>,
    candles: Vec<Candle>,
}

async fn get_asset_history<P: MarketDataProvider>(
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
    let ttl = if range.is_intraday() {
        Duration::minutes(2)
    } else {
        Duration::minutes(15)
    };

    let (asset, cached) = {
        let store = state.lock_store()?;
        let asset = store
            .get_asset(id)?
            .ok_or_else(|| ApiError::NotFound(format!("asset {id} not found")))?;
        let cached = store.get_cached_candles(asset.market_symbol(), range.key())?;
        (asset, cached)
    };

    let now = Utc::now();
    if let Some(cached) = cached
        && (query.offline || now - cached.as_of <= ttl)
    {
        return Ok(Json(AssetHistoryResponse {
            asset,
            range,
            as_of: cached.as_of,
            candles: cached.candles,
        }));
    }

    if query.offline {
        return Err(MarketDataError::NotFound(asset.id()).into());
    }

    let candles = state.provider.history(&asset, range).await?;
    let as_of = Utc::now();
    {
        let store = state.lock_store()?;
        store.upsert_cached_candles(asset.market_symbol(), range.key(), &candles, as_of)?;
    }

    Ok(Json(AssetHistoryResponse {
        asset,
        range,
        as_of,
        candles,
    }))
}

#[derive(Serialize)]
struct AssetFundamentalsResponse {
    asset: Asset,
    fundamentals: AssetFundamentals,
}

async fn get_asset_fundamentals<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<AssetId>,
    Query(query): Query<QuoteQuery>,
) -> Result<Json<AssetFundamentalsResponse>, ApiError> {
    // Fundamentals change slowly (earnings/quarterly), so cache for 6 hours by default.
    let ttl = Duration::seconds(query.ttl_secs.unwrap_or(21_600));
    let (asset, cached) = {
        let store = state.lock_store()?;
        let asset = store
            .get_asset(id)?
            .ok_or_else(|| ApiError::NotFound(format!("asset {id} not found")))?;
        let cached = store.get_cached_fundamentals(asset.market_symbol())?;
        (asset, cached)
    };

    let now = Utc::now();
    if let Some(f) = cached
        && (query.offline || now - f.as_of <= ttl)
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
    {
        let store = state.lock_store()?;
        store.upsert_cached_fundamentals(asset.market_symbol(), &fundamentals)?;
    }

    Ok(Json(AssetFundamentalsResponse {
        asset,
        fundamentals,
    }))
}

#[derive(Deserialize)]
struct AddWatchlistRequest {
    asset_id: Option<AssetId>,
    symbol: Option<String>,
    exchange: Option<String>,
    #[serde(default)]
    no_lookup: bool,
}

#[derive(Serialize)]
struct WatchlistItemResponse {
    asset: Asset,
    quote: Option<QuoteSummary>,
}

async fn list_watchlist<P: MarketDataProvider>(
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

async fn add_watchlist_item<P: MarketDataProvider>(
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

async fn remove_watchlist_item<P: MarketDataProvider>(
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
    use std::collections::BTreeMap;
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

    #[tokio::test]
    async fn watchlist_quote_and_history_endpoints_cache_and_serve_offline() {
        let store = Store::open_in_memory().unwrap();
        let aapl = Asset::new(
            Ticker::new("AAPL"),
            "Apple Inc.",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        let aapl_id = aapl.id();
        store.upsert_asset(&aapl).unwrap();

        let summary = QuoteSummary::from_price("AAPL", dec!(228.45), Utc::now())
            .with_previous_close(dec!(225.00));
        let candles = vec![
            Candle {
                timestamp: 1_700_000_000,
                open: dec!(220),
                high: dec!(226),
                low: dec!(219),
                close: dec!(225),
                volume: 50_000_000,
            },
            Candle {
                timestamp: 1_700_086_400,
                open: dec!(225),
                high: dec!(230),
                low: dec!(224),
                close: dec!(228.45),
                volume: 52_400_000,
            },
        ];

        let mut fundamentals = AssetFundamentals::empty("AAPL", Utc::now());
        fundamentals.market_cap = Some(3_450_000_000_000);
        fundamentals.trailing_pe = Some(dec!(34.12));
        fundamentals.forward_pe = Some(dec!(28.50));

        let provider = sample_provider()
            .with_quote_summary(aapl_id, summary)
            .with_fundamentals(aapl_id, fundamentals)
            .with_history(aapl_id, ChartRange::Year1, candles);
        let state = AppState::new(store, provider, Duration::minutes(15));
        let app = router(state.clone());

        // Add AAPL to watchlist (and auto-register VWCE.DE via symbol lookup)
        let (status, added) = send_json(
            &app,
            Method::POST,
            "/api/watchlist",
            Some(json!({ "symbol": "AAPL" })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(added["asset"]["ticker"], "AAPL");
        assert_eq!(added["quote"]["price"], "228.45");
        assert_eq!(added["quote"]["day_change_pct"], "1.53");

        let (status, added_eu) = send_json(
            &app,
            Method::POST,
            "/api/watchlist",
            Some(json!({ "symbol": "VWCE.DE" })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(added_eu["asset"]["yahoo_symbol"], "VWCE.DE");

        let (status, list) = send_json(&app, Method::GET, "/api/watchlist", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(list.as_array().unwrap().len(), 2);

        // Fetch quote & history, populating SQLite cache
        let (status, q) = send_json(
            &app,
            Method::GET,
            &format!("/api/assets/{aapl_id}/quote"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(q["quote"]["day_change"], "3.45");

        let (status, hist) = send_json(
            &app,
            Method::GET,
            &format!("/api/assets/{aapl_id}/history?range=1y"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(hist["range"], "1y");
        assert_eq!(hist["candles"].as_array().unwrap().len(), 2);

        let (status, fund) = send_json(
            &app,
            Method::GET,
            &format!("/api/assets/{aapl_id}/fundamentals"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(fund["fundamentals"]["trailing_pe"], "34.12");
        assert_eq!(fund["fundamentals"]["forward_pe"], "28.50");
        assert_eq!(fund["fundamentals"]["market_cap"], 3_450_000_000_000u64);

        // Invalid range -> 400
        let (status, _) = send_json(
            &app,
            Method::GET,
            &format!("/api/assets/{aapl_id}/history?range=99y"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        // Offline serves both quote and history from SQLite cache with an empty provider
        let offline_app = router(AppState {
            store: Arc::clone(&state.store),
            provider: Arc::new(MockProvider::new()),
            default_cache_ttl: Duration::seconds(0),
        });
        let (status, off_hist) = send_json(
            &offline_app,
            Method::GET,
            &format!("/api/assets/{aapl_id}/history?range=1y&offline=true"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(off_hist["candles"].as_array().unwrap().len(), 2);

        let (status, off_fund) = send_json(
            &offline_app,
            Method::GET,
            &format!("/api/assets/{aapl_id}/fundamentals?offline=true"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(off_fund["fundamentals"]["trailing_pe"], "34.12");

        // Remove from watchlist
        let (status, _) = send_json(
            &app,
            Method::DELETE,
            &format!("/api/watchlist/{aapl_id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);

        let (status, _) = send_json(
            &app,
            Method::DELETE,
            &format!("/api/watchlist/{aapl_id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        // Unknown API route returns JSON 404 (never HTML SPA fallback)
        let (status, not_found) = send_json(&app, Method::GET, "/api/does-not-exist", None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(not_found["error"].as_str().unwrap().contains("not found"));
    }

    #[tokio::test]
    async fn performance_endpoint_computes_caches_and_serves_offline() {
        let store = Store::open_in_memory().unwrap();
        let portfolio = store.get_or_create_default_portfolio().unwrap();
        let pid = portfolio.id().to_string();

        // Empty portfolio returns 200 with empty series
        let empty_app = router(AppState::new(
            store,
            sample_provider(),
            Duration::minutes(15),
        ));
        let (status, empty_perf) = send_json(
            &empty_app,
            Method::GET,
            &format!("/api/portfolios/{pid}/performance?range=1y"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(empty_perf["series"].as_array().unwrap().len(), 0);
        assert!(empty_perf["twr_pct"].is_null());

        // Invalid range -> 400
        let (status, _) = send_json(
            &empty_app,
            Method::GET,
            &format!("/api/portfolios/{pid}/performance?range=bad"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        // Populated multi-currency portfolio
        let store = Store::open_in_memory().unwrap();
        let portfolio = store.get_or_create_default_portfolio().unwrap();
        let pid = portfolio.id().to_string();
        let aapl = Asset::new(
            Ticker::new("AAPL"),
            "Apple Inc.",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        let vwce = Asset::new(
            Ticker::new("VWCE"),
            "Vanguard FTSE All-World",
            "XETRA",
            Currency::Eur,
            AssetType::Etf,
        )
        .with_yahoo_symbol("VWCE.DE");
        store.upsert_asset(&aapl).unwrap();
        store.upsert_asset(&vwce).unwrap();

        let d1 = Utc::now().date_naive() - Duration::days(30);
        let d2 = Utc::now().date_naive();
        store
            .upsert_transaction(
                &Transaction::new(
                    portfolio.id(),
                    aapl.id(),
                    d1,
                    TransactionType::buy(dec!(10), dec!(100)).unwrap(),
                    None,
                )
                .unwrap(),
            )
            .unwrap();
        store
            .upsert_transaction(
                &Transaction::new(
                    portfolio.id(),
                    vwce.id(),
                    d1,
                    TransactionType::buy(dec!(10), dec!(100)).unwrap(),
                    None,
                )
                .unwrap()
                .with_fx_rate(dec!(1.10))
                .unwrap(),
            )
            .unwrap();

        let provider = MockProvider::new()
            .with_daily_closes(aapl.id(), BTreeMap::from([(d1, dec!(100)), (d2, dec!(120))]))
            .with_daily_closes(vwce.id(), BTreeMap::from([(d1, dec!(100)), (d2, dec!(105))]))
            .with_daily_fx(
                Currency::Eur,
                Currency::Usd,
                BTreeMap::from([(d1, dec!(1.10)), (d2, dec!(1.20))]),
            );
        let state = AppState::new(store, provider, Duration::minutes(60));
        let app = router(state.clone());

        let (status, perf) = send_json(
            &app,
            Method::GET,
            &format!("/api/portfolios/{pid}/performance?range=all"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(perf["range"], "all");
        assert!(!perf["series"].as_array().unwrap().is_empty());
        let last = perf["series"].as_array().unwrap().last().unwrap();
        // End value: 10 * 120 + 10 * 105 * 1.20 = 1200 + 1260 = 2460
        assert_eq!(last["market_value"], "2460.00");

        // Offline serves cleanly from SQLite daily_price_cache
        let offline_app = router(AppState {
            store: Arc::clone(&state.store),
            provider: Arc::new(MockProvider::new()),
            default_cache_ttl: Duration::seconds(0),
        });
        let (status, off_perf) = send_json(
            &offline_app,
            Method::GET,
            &format!("/api/portfolios/{pid}/performance?range=all&offline=true"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(off_perf["twr_pct"], perf["twr_pct"]);
    }
}
