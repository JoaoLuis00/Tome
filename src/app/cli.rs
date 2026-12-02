//! Ergonomic terminal interface (`clap`) over SQLite storage, the pure
//! portfolio engine, and live cached market data.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::str::FromStr;

use chrono::{Duration, NaiveDate, Utc};
use clap::{Parser, Subcommand};
use rust_decimal::Decimal;
use thiserror::Error;

use crate::app::market_data::{CachedMarketData, YahooFinanceProvider};
use crate::app::server::{self, AppState};
use crate::app::storage::{StorageError, Store};
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::performance::PerformanceRange;
use crate::domain::portfolio::Portfolio;
use crate::domain::position::Position;
use crate::domain::snapshot::PortfolioSnapshot;
use crate::domain::transaction::{Transaction, TransactionType};
use crate::engine::performance::compute_performance;
use crate::engine::portfolio_engine::{build_holdings, generate_snapshot};
use crate::errors::{AssetError, EngineError, Error, MarketDataError, TransactionError};
use crate::ids::{AssetId, TransactionId};
use crate::market_data::MarketDataProvider;

const DEFAULT_PORTFOLIO_NAME: &str = "Default";

#[derive(Debug, Error)]
pub enum CliError {
    #[error(transparent)]
    Core(#[from] Error),

    #[error("portfolio '{0}' not found (create it with `tome portfolio create {0}`)")]
    PortfolioNotFound(String),

    #[error("portfolio '{0}' already exists")]
    PortfolioAlreadyExists(String),

    #[error("asset '{0}' not found (register it with `tome asset add {0}` or omit `--no-lookup`)")]
    AssetNotFound(String),

    #[error("multiple assets match '{ticker}': {matches} (specify `--exchange`)")]
    AmbiguousAsset { ticker: String, matches: String },

    #[error("asset {ticker} ({exchange}) is already registered")]
    AssetAlreadyExists { ticker: String, exchange: String },

    #[error("missing required fields with `--no-lookup`: {0}")]
    MissingAssetFields(String),

    #[error("transaction '{0}' not found")]
    TransactionNotFound(String),

    #[error("transaction id fragment '{0}' is ambiguous; provide more characters")]
    AmbiguousTransactionId(String),

    #[error("unsupported performance range '{0}' (expected 1m, 3m, 6m, ytd, 1y, or all)")]
    InvalidPerformanceRange(String),

    #[error("JSON serialization failed: {0}")]
    Json(#[from] serde_json::Error),

    #[error("output error: {0}")]
    Io(#[from] std::io::Error),
}

impl From<StorageError> for CliError {
    fn from(err: StorageError) -> Self {
        CliError::Core(err.into())
    }
}

impl From<TransactionError> for CliError {
    fn from(err: TransactionError) -> Self {
        CliError::Core(err.into())
    }
}

impl From<AssetError> for CliError {
    fn from(err: AssetError) -> Self {
        CliError::Core(err.into())
    }
}

impl From<EngineError> for CliError {
    fn from(err: EngineError) -> Self {
        CliError::Core(err.into())
    }
}

impl From<MarketDataError> for CliError {
    fn from(err: MarketDataError) -> Self {
        CliError::Core(err.into())
    }
}

#[derive(Debug, Parser)]
#[command(name = "tome", version, about = "Personal investment platform")]
pub struct Cli {
    /// Path to the SQLite database file.
    #[arg(long, global = true, env = "TOME_DB", default_value = "tome.db")]
    pub db: PathBuf,

    /// Target portfolio name.
    #[arg(
        short = 'p',
        long,
        global = true,
        env = "TOME_PORTFOLIO",
        default_value = DEFAULT_PORTFOLIO_NAME
    )]
    pub portfolio: String,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Manage portfolios.
    Portfolio {
        #[command(subcommand)]
        action: PortfolioCommand,
    },

    /// Search, add, and list tracked assets.
    Asset {
        #[command(subcommand)]
        action: AssetCommand,
    },

    /// Record a buy transaction (auto-registers unknown assets via Yahoo Finance).
    Buy {
        /// Ticker or Yahoo symbol (e.g. AAPL, VWCE.DE).
        ticker: String,
        /// Number of shares/units purchased.
        quantity: Decimal,
        /// Execution price per unit in the asset's native currency.
        price: Decimal,
        /// Trade date (YYYY-MM-DD, defaults to today UTC).
        #[arg(long)]
        date: Option<NaiveDate>,
        /// Commission / broker fee in the asset's native currency.
        #[arg(long, default_value = "0")]
        fee: Decimal,
        /// Historical FX rate (asset currency -> portfolio base currency).
        #[arg(long)]
        fx_rate: Option<Decimal>,
        /// Exchange disambiguator (e.g. XETRA, NASDAQ).
        #[arg(long)]
        exchange: Option<String>,
        /// Optional free-form notes.
        #[arg(long)]
        notes: Option<String>,
        /// Do not query Yahoo Finance if the asset is not yet registered.
        #[arg(long)]
        no_lookup: bool,
    },

    /// Record a sell transaction.
    Sell {
        /// Ticker or Yahoo symbol.
        ticker: String,
        /// Number of shares/units sold.
        quantity: Decimal,
        /// Execution price per unit in the asset's native currency.
        price: Decimal,
        /// Trade date (YYYY-MM-DD, defaults to today UTC).
        #[arg(long)]
        date: Option<NaiveDate>,
        /// Commission / broker fee in the asset's native currency.
        #[arg(long, default_value = "0")]
        fee: Decimal,
        /// Historical FX rate (asset currency -> portfolio base currency).
        #[arg(long)]
        fx_rate: Option<Decimal>,
        /// Exchange disambiguator.
        #[arg(long)]
        exchange: Option<String>,
        /// Optional free-form notes.
        #[arg(long)]
        notes: Option<String>,
    },

    /// Record a cash dividend (with optional withholding tax).
    Dividend {
        /// Ticker or Yahoo symbol.
        ticker: String,
        /// Gross dividend amount in the asset's native currency.
        amount: Decimal,
        /// Withholding tax in the asset's native currency.
        #[arg(long, default_value = "0")]
        tax: Decimal,
        /// Payment date (YYYY-MM-DD, defaults to today UTC).
        #[arg(long)]
        date: Option<NaiveDate>,
        /// Historical FX rate (asset currency -> portfolio base currency).
        #[arg(long)]
        fx_rate: Option<Decimal>,
        /// Exchange disambiguator.
        #[arg(long)]
        exchange: Option<String>,
        /// Optional free-form notes.
        #[arg(long)]
        notes: Option<String>,
    },

    /// Record a stock split (e.g. 4 for a 4:1 forward split, 0.2 for a 1:5 reverse split).
    Split {
        /// Ticker or Yahoo symbol.
        ticker: String,
        /// Split multiplier applied to held shares.
        ratio: Decimal,
        /// Effective date (YYYY-MM-DD, defaults to today UTC).
        #[arg(long)]
        date: Option<NaiveDate>,
        /// Exchange disambiguator.
        #[arg(long)]
        exchange: Option<String>,
        /// Optional free-form notes.
        #[arg(long)]
        notes: Option<String>,
    },

    /// Inspect or delete recorded transactions.
    Tx {
        #[command(subcommand)]
        action: TxCommand,
    },

    /// Display current holdings replayed from transaction history (no network required).
    Holdings {
        /// Include closed positions (quantity == 0) that have realized P&L or dividends.
        #[arg(long)]
        all: bool,
        /// Output as JSON instead of a formatted table.
        #[arg(long)]
        json: bool,
    },

    /// Value the portfolio using live cached quotes and FX rates.
    Snapshot {
        /// Use cached quotes/FX only without making network requests.
        #[arg(long)]
        offline: bool,
        /// Cache freshness TTL in minutes before re-fetching from Yahoo Finance.
        #[arg(long, default_value_t = 15)]
        ttl_mins: i64,
        /// Output as JSON instead of a formatted table.
        #[arg(long)]
        json: bool,
    },

    /// Compute historical portfolio equity curve, TWR, XIRR, and Max Drawdown.
    Performance {
        /// Time range (1m, 3m, 6m, ytd, 1y, or all).
        #[arg(long, default_value = "1y")]
        range: String,
        /// Use cached daily prices/FX only without making network requests.
        #[arg(long)]
        offline: bool,
        /// Cache freshness TTL in minutes before re-fetching from Yahoo Finance.
        #[arg(long, default_value_t = 60)]
        ttl_mins: i64,
        /// Output as JSON instead of a formatted summary.
        #[arg(long)]
        json: bool,
    },

    /// Start the self-hosted HTTP API server.
    Serve {
        /// Bind address (use 0.0.0.0 to listen on the local network).
        #[arg(long, env = "TOME_HOST", default_value = "127.0.0.1")]
        host: IpAddr,
        /// Port to listen on.
        #[arg(long, env = "TOME_PORT", default_value_t = 3000)]
        port: u16,
        /// Default market quote/FX cache freshness TTL in minutes.
        #[arg(long, default_value_t = 15)]
        ttl_mins: i64,
    },
}

#[derive(Debug, Subcommand)]
pub enum PortfolioCommand {
    /// List all portfolios.
    List,
    /// Create a new portfolio.
    Create {
        /// Unique portfolio name.
        name: String,
        /// Base reporting currency (USD, EUR, GBP, CHF, JPY).
        #[arg(short, long, default_value = "USD")]
        currency: Currency,
    },
}

#[derive(Debug, Subcommand)]
pub enum AssetCommand {
    /// Search Yahoo Finance for matching tickers and symbols.
    Search {
        /// Search term (company name, ticker, or symbol).
        query: String,
        /// Maximum number of matches to display.
        #[arg(short, long, default_value_t = 10)]
        limit: usize,
    },
    /// Register an asset (auto-populates metadata from Yahoo unless `--no-lookup` is set).
    Add {
        /// Ticker or Yahoo symbol (e.g. AAPL, VWCE.DE).
        symbol: String,
        /// Asset display name (overrides Yahoo lookup).
        #[arg(long)]
        name: Option<String>,
        /// Listing exchange (overrides Yahoo lookup).
        #[arg(long)]
        exchange: Option<String>,
        /// Trading currency (USD, EUR, GBP, CHF, JPY; overrides Yahoo lookup).
        #[arg(long)]
        currency: Option<Currency>,
        /// Asset type (stock or etf; overrides Yahoo lookup).
        #[arg(long = "type")]
        asset_type: Option<AssetType>,
        /// Explicit Yahoo Finance symbol if different from ticker (e.g. VWCE.DE).
        #[arg(long)]
        yahoo_symbol: Option<String>,
        /// Optional ISIN identifier.
        #[arg(long)]
        isin: Option<String>,
        /// Skip Yahoo Finance lookup and require all metadata flags manually.
        #[arg(long)]
        no_lookup: bool,
    },
    /// List all registered assets.
    List,
}

#[derive(Debug, Subcommand)]
pub enum TxCommand {
    /// List transactions in the selected portfolio.
    List {
        /// Filter by ticker or Yahoo symbol.
        #[arg(long)]
        ticker: Option<String>,
        /// Exchange disambiguator when filtering by `--ticker`.
        #[arg(long)]
        exchange: Option<String>,
        /// Show only the N most recent transactions.
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Delete a transaction by full UUID or unique prefix/suffix (as shown in `tx list`).
    Delete {
        /// Full transaction UUID or unambiguous prefix/suffix.
        id: String,
    },
}

/// Runs the CLI against the SQLite file specified by `--db` and Yahoo Finance.
pub async fn run(cli: Cli) -> Result<(), CliError> {
    let store = Store::open(&cli.db)?;
    let provider = YahooFinanceProvider::new()?;

    if let Command::Serve {
        host,
        port,
        ttl_mins,
    } = cli.command
    {
        let addr = SocketAddr::new(host, port);
        println!("Tome API listening on http://{addr}");
        let state = AppState::new(store, provider, Duration::minutes(ttl_mins));
        server::serve(addr, state).await?;
        return Ok(());
    }

    let mut stdout = std::io::stdout().lock();
    execute_with(cli, &store, &provider, &mut stdout).await
}

/// Core CLI dispatcher with injected store, market data provider, and output
/// writer for fast, offline end-to-end testing.
pub async fn execute_with<P: MarketDataProvider, W: Write>(
    cli: Cli,
    store: &Store,
    provider: &P,
    out: &mut W,
) -> Result<(), CliError> {
    match cli.command {
        Command::Portfolio { action } => handle_portfolio(action, store, out),
        Command::Asset { action } => handle_asset(action, store, provider, out).await,
        Command::Buy {
            ticker,
            quantity,
            price,
            date,
            fee,
            fx_rate,
            exchange,
            notes,
            no_lookup,
        } => {
            let portfolio = resolve_portfolio(store, &cli.portfolio)?;
            let (asset, created) =
                resolve_or_register_asset(store, provider, &ticker, exchange.as_deref(), no_lookup)
                    .await?;
            if created {
                writeln!(out, "Registered asset: {asset} [{}]", asset.currency())?;
            }
            let tx_type = TransactionType::buy_with_fee(quantity, price, fee)?;
            let tx = build_transaction(portfolio.id(), asset.id(), date, tx_type, fx_rate, notes)?;
            validate_and_store_tx(store, &tx)?;
            writeln!(
                out,
                "Recorded BUY {} {} @ {} {} (fee {} {}) on {} [id: {}]",
                format_qty(quantity),
                asset.ticker(),
                format_money(price),
                asset.currency(),
                format_money(fee),
                asset.currency(),
                tx.date(),
                short_id(tx.id()),
            )?;
            Ok(())
        }
        Command::Sell {
            ticker,
            quantity,
            price,
            date,
            fee,
            fx_rate,
            exchange,
            notes,
        } => {
            let portfolio = resolve_portfolio(store, &cli.portfolio)?;
            let asset = require_existing_asset(store, &ticker, exchange.as_deref())?;
            let tx_type = TransactionType::sell_with_fee(quantity, price, fee)?;
            let tx = build_transaction(portfolio.id(), asset.id(), date, tx_type, fx_rate, notes)?;
            validate_and_store_tx(store, &tx)?;
            writeln!(
                out,
                "Recorded SELL {} {} @ {} {} (fee {} {}) on {} [id: {}]",
                format_qty(quantity),
                asset.ticker(),
                format_money(price),
                asset.currency(),
                format_money(fee),
                asset.currency(),
                tx.date(),
                short_id(tx.id()),
            )?;
            Ok(())
        }
        Command::Dividend {
            ticker,
            amount,
            tax,
            date,
            fx_rate,
            exchange,
            notes,
        } => {
            let portfolio = resolve_portfolio(store, &cli.portfolio)?;
            let asset = require_existing_asset(store, &ticker, exchange.as_deref())?;
            let tx_type = TransactionType::dividend(amount, tax)?;
            let tx = build_transaction(portfolio.id(), asset.id(), date, tx_type, fx_rate, notes)?;
            validate_and_store_tx(store, &tx)?;
            writeln!(
                out,
                "Recorded DIVIDEND {} {} (tax {} {}) for {} on {} [id: {}]",
                format_money(amount),
                asset.currency(),
                format_money(tax),
                asset.currency(),
                asset.ticker(),
                tx.date(),
                short_id(tx.id()),
            )?;
            Ok(())
        }
        Command::Split {
            ticker,
            ratio,
            date,
            exchange,
            notes,
        } => {
            let portfolio = resolve_portfolio(store, &cli.portfolio)?;
            let asset = require_existing_asset(store, &ticker, exchange.as_deref())?;
            let tx_type = TransactionType::split(ratio)?;
            let tx = build_transaction(portfolio.id(), asset.id(), date, tx_type, None, notes)?;
            validate_and_store_tx(store, &tx)?;
            writeln!(
                out,
                "Recorded SPLIT {}x for {} on {} [id: {}]",
                format_qty(ratio),
                asset.ticker(),
                tx.date(),
                short_id(tx.id()),
            )?;
            Ok(())
        }
        Command::Tx { action } => handle_tx(action, store, &cli.portfolio, out),
        Command::Holdings { all, json } => handle_holdings(store, &cli.portfolio, all, json, out),
        Command::Snapshot {
            offline,
            ttl_mins,
            json,
        } => {
            handle_snapshot(
                store,
                provider,
                &cli.portfolio,
                offline,
                ttl_mins,
                json,
                out,
            )
            .await
        }
        Command::Performance {
            range,
            offline,
            ttl_mins,
            json,
        } => {
            handle_performance(
                store,
                provider,
                &cli.portfolio,
                &range,
                offline,
                ttl_mins,
                json,
                out,
            )
            .await
        }
        Command::Serve { .. } => {
            writeln!(out, "Use `cli::run` to start the HTTP server.")?;
            Ok(())
        }
    }
}

// ---- Command Handlers ----

fn handle_portfolio<W: Write>(
    action: PortfolioCommand,
    store: &Store,
    out: &mut W,
) -> Result<(), CliError> {
    match action {
        PortfolioCommand::List => {
            let portfolios = store.list_portfolios()?;
            if portfolios.is_empty() {
                writeln!(
                    out,
                    "No portfolios yet. Run any trade command or `tome portfolio create <name>`."
                )?;
                return Ok(());
            }
            let rows: Vec<Vec<String>> = portfolios
                .iter()
                .map(|p| {
                    vec![
                        p.name().to_string(),
                        p.base_currency().to_string(),
                        p.id().to_string(),
                    ]
                })
                .collect();
            write!(
                out,
                "{}",
                render_table(
                    &["Portfolio", "Base", "ID"],
                    &[Align::Left, Align::Left, Align::Left],
                    &rows,
                )
            )?;
            Ok(())
        }
        PortfolioCommand::Create { name, currency } => {
            if store.find_portfolio_by_name(&name)?.is_some() {
                return Err(CliError::PortfolioAlreadyExists(name));
            }
            let portfolio = Portfolio::with_base_currency(name, currency);
            store.upsert_portfolio(&portfolio)?;
            writeln!(
                out,
                "Created portfolio '{}' (base: {}, id: {})",
                portfolio.name(),
                portfolio.base_currency(),
                portfolio.id(),
            )?;
            Ok(())
        }
    }
}

async fn handle_asset<P: MarketDataProvider, W: Write>(
    action: AssetCommand,
    store: &Store,
    provider: &P,
    out: &mut W,
) -> Result<(), CliError> {
    match action {
        AssetCommand::Search { query, limit } => {
            let mut results = provider.search(&query).await?;
            if results.is_empty() {
                writeln!(out, "No matches found for '{query}'.")?;
                return Ok(());
            }
            results.truncate(limit);
            let rows: Vec<Vec<String>> = results
                .iter()
                .map(|r| {
                    vec![
                        r.symbol.clone(),
                        r.exchange.clone(),
                        r.quote_type.clone(),
                        r.name.clone(),
                    ]
                })
                .collect();
            write!(
                out,
                "{}",
                render_table(
                    &["Symbol", "Exchange", "Type", "Name"],
                    &[Align::Left, Align::Left, Align::Left, Align::Left],
                    &rows,
                )
            )?;
            Ok(())
        }
        AssetCommand::Add {
            symbol,
            name,
            exchange,
            currency,
            asset_type,
            yahoo_symbol,
            isin,
            no_lookup,
        } => {
            let asset = if no_lookup {
                let mut missing = Vec::new();
                if name.is_none() {
                    missing.push("--name");
                }
                if exchange.is_none() {
                    missing.push("--exchange");
                }
                if currency.is_none() {
                    missing.push("--currency");
                }
                if asset_type.is_none() {
                    missing.push("--type");
                }
                if !missing.is_empty() {
                    return Err(CliError::MissingAssetFields(missing.join(", ")));
                }
                let mut a = Asset::new(
                    Ticker::new(&symbol),
                    name.unwrap(),
                    exchange.unwrap(),
                    currency.unwrap(),
                    asset_type.unwrap(),
                );
                if let Some(ys) = yahoo_symbol {
                    a = a.with_yahoo_symbol(ys);
                }
                if let Some(code) = isin {
                    a = a.with_isin(code);
                }
                a
            } else {
                let mut meta = provider.lookup_asset(&symbol).await?;
                if let Some(n) = name {
                    meta.name = n;
                }
                if let Some(ex) = exchange {
                    meta.exchange = ex;
                }
                if let Some(ccy) = currency {
                    meta.currency = ccy;
                }
                if let Some(at) = asset_type {
                    meta.asset_type = at;
                }
                let mut a = meta.into_asset();
                if let Some(ys) = yahoo_symbol {
                    a = a.with_yahoo_symbol(ys);
                }
                if let Some(code) = isin {
                    a = a.with_isin(code);
                }
                a
            };

            if store
                .find_asset_by_ticker_exchange(asset.ticker().as_str(), asset.exchange())?
                .is_some()
            {
                return Err(CliError::AssetAlreadyExists {
                    ticker: asset.ticker().to_string(),
                    exchange: asset.exchange().to_string(),
                });
            }

            store.upsert_asset(&asset)?;
            writeln!(
                out,
                "Added asset: {} [{} {}] (market symbol: {})",
                asset,
                asset.asset_type(),
                asset.currency(),
                asset.market_symbol(),
            )?;
            Ok(())
        }
        AssetCommand::List => {
            let assets = store.list_assets()?;
            if assets.is_empty() {
                writeln!(
                    out,
                    "No assets registered. Use `tome asset add <SYMBOL>` or record a `buy`."
                )?;
                return Ok(());
            }
            let rows: Vec<Vec<String>> = assets
                .iter()
                .map(|a| {
                    vec![
                        a.ticker().to_string(),
                        a.exchange().to_string(),
                        a.currency().to_string(),
                        a.asset_type().to_string(),
                        a.market_symbol().to_string(),
                        a.name().to_string(),
                    ]
                })
                .collect();
            write!(
                out,
                "{}",
                render_table(
                    &["Ticker", "Exchange", "Ccy", "Type", "Yahoo", "Name"],
                    &[
                        Align::Left,
                        Align::Left,
                        Align::Left,
                        Align::Left,
                        Align::Left,
                        Align::Left,
                    ],
                    &rows,
                )
            )?;
            Ok(())
        }
    }
}

fn handle_tx<W: Write>(
    action: TxCommand,
    store: &Store,
    portfolio_name: &str,
    out: &mut W,
) -> Result<(), CliError> {
    let portfolio = resolve_portfolio(store, portfolio_name)?;
    match action {
        TxCommand::List {
            ticker,
            exchange,
            limit,
        } => {
            let asset_filter = match ticker.as_deref() {
                Some(t) => Some(require_existing_asset(store, t, exchange.as_deref())?.id()),
                None => None,
            };
            let mut txs = store.list_transactions(Some(portfolio.id()), asset_filter)?;
            if txs.is_empty() {
                writeln!(out, "No transactions in portfolio '{}'.", portfolio.name())?;
                return Ok(());
            }
            if let Some(n) = limit
                && txs.len() > n
            {
                txs = txs.split_off(txs.len() - n);
            }

            let assets: HashMap<AssetId, Asset> = store
                .list_assets()?
                .into_iter()
                .map(|a| (a.id(), a))
                .collect();

            let rows: Vec<Vec<String>> = txs
                .iter()
                .map(|tx| {
                    let asset = assets.get(&tx.asset_id());
                    let ticker = asset
                        .map(|a| a.ticker().to_string())
                        .unwrap_or_else(|| tx.asset_id().to_string());
                    let ccy = asset.map(|a| a.currency().code()).unwrap_or("");

                    let (kind, details, extra) = match *tx.transaction_type() {
                        TransactionType::Buy {
                            quantity,
                            price,
                            fee,
                        } => (
                            "BUY",
                            format!("{} @ {} {}", format_qty(quantity), format_money(price), ccy),
                            if fee > Decimal::ZERO {
                                format!("fee {} {}", format_money(fee), ccy)
                            } else {
                                String::new()
                            },
                        ),
                        TransactionType::Sell {
                            quantity,
                            price,
                            fee,
                        } => (
                            "SELL",
                            format!("{} @ {} {}", format_qty(quantity), format_money(price), ccy),
                            if fee > Decimal::ZERO {
                                format!("fee {} {}", format_money(fee), ccy)
                            } else {
                                String::new()
                            },
                        ),
                        TransactionType::Dividend { amount, tax } => (
                            "DIV",
                            format!("{} {}", format_money(amount), ccy),
                            if tax > Decimal::ZERO {
                                format!("tax {} {}", format_money(tax), ccy)
                            } else {
                                String::new()
                            },
                        ),
                        TransactionType::Split { ratio } => {
                            ("SPLIT", format!("{}x", format_qty(ratio)), String::new())
                        }
                    };

                    let fx = tx.fx_rate().map(format_qty).unwrap_or_default();
                    let notes = tx.notes().unwrap_or("").to_string();

                    vec![
                        short_id(tx.id()),
                        tx.date().to_string(),
                        kind.to_string(),
                        ticker,
                        details,
                        extra,
                        fx,
                        notes,
                    ]
                })
                .collect();

            write!(
                out,
                "{}",
                render_table(
                    &[
                        "ID", "Date", "Kind", "Ticker", "Details", "Fee/Tax", "FX", "Notes"
                    ],
                    &[
                        Align::Left,
                        Align::Left,
                        Align::Left,
                        Align::Left,
                        Align::Right,
                        Align::Right,
                        Align::Right,
                        Align::Left,
                    ],
                    &rows,
                )
            )?;
            Ok(())
        }
        TxCommand::Delete { id } => {
            let target = resolve_transaction_id(store, portfolio.id(), &id)?;
            store.delete_transaction(target)?;
            writeln!(out, "Deleted transaction {target}")?;
            Ok(())
        }
    }
}

fn handle_holdings<W: Write>(
    store: &Store,
    portfolio_name: &str,
    include_closed: bool,
    json: bool,
    out: &mut W,
) -> Result<(), CliError> {
    let portfolio = resolve_portfolio(store, portfolio_name)?;
    let txs = store.list_transactions(Some(portfolio.id()), None)?;
    let holdings = build_holdings(&txs)?;

    let assets: HashMap<AssetId, Asset> = store
        .list_assets()?
        .into_iter()
        .map(|a| (a.id(), a))
        .collect();

    let mut positions: Vec<(&Asset, Position)> = holdings
        .into_iter()
        .filter(|(_, pos)| include_closed || pos.is_open())
        .filter_map(|(id, pos)| assets.get(&id).map(|asset| (asset, pos)))
        .collect();

    positions.sort_by(|(a, _), (b, _)| {
        a.ticker()
            .cmp(b.ticker())
            .then_with(|| a.exchange().cmp(b.exchange()))
    });

    if json {
        let payload: Vec<&Position> = positions.iter().map(|(_, p)| p).collect();
        writeln!(out, "{}", serde_json::to_string_pretty(&payload)?)?;
        return Ok(());
    }

    writeln!(
        out,
        "Portfolio: {} (base: {})",
        portfolio.name(),
        portfolio.base_currency()
    )?;
    if positions.is_empty() {
        writeln!(out, "No open holdings.")?;
        return Ok(());
    }

    let rows: Vec<Vec<String>> = positions
        .iter()
        .map(|(asset, pos)| {
            vec![
                asset.ticker().to_string(),
                asset.exchange().to_string(),
                asset.currency().to_string(),
                format_qty(pos.quantity()),
                format_money(pos.average_cost()),
                format_money(pos.cost_basis()),
                format_signed_money(pos.realized_pnl()),
                format_money(pos.net_dividends()),
            ]
        })
        .collect();

    write!(
        out,
        "{}",
        render_table(
            &[
                "Ticker",
                "Exchange",
                "Ccy",
                "Qty",
                "Avg Cost",
                "Cost Basis",
                "Realized P&L",
                "Net Divs",
            ],
            &[
                Align::Left,
                Align::Left,
                Align::Left,
                Align::Right,
                Align::Right,
                Align::Right,
                Align::Right,
                Align::Right,
            ],
            &rows,
        )
    )?;
    Ok(())
}

async fn handle_snapshot<P: MarketDataProvider, W: Write>(
    store: &Store,
    provider: &P,
    portfolio_name: &str,
    offline: bool,
    ttl_mins: i64,
    json: bool,
    out: &mut W,
) -> Result<(), CliError> {
    let portfolio = resolve_portfolio(store, portfolio_name)?;
    let txs = store.list_transactions(Some(portfolio.id()), None)?;
    let holdings = build_holdings(&txs)?;

    let assets: HashMap<AssetId, Asset> = store
        .list_assets()?
        .into_iter()
        .map(|a| (a.id(), a))
        .collect();

    let open_assets: Vec<&Asset> = holdings
        .iter()
        .filter(|(_, pos)| pos.is_open())
        .map(|(id, _)| assets.get(id).ok_or(EngineError::MissingAsset(*id)))
        .collect::<Result<_, _>>()?;

    let base_currency = portfolio.base_currency();
    let mut fx_pairs: HashSet<(Currency, Currency)> = HashSet::new();
    for asset in &open_assets {
        if asset.currency() != base_currency {
            fx_pairs.insert((asset.currency(), base_currency));
        }
    }
    for tx in &txs {
        if tx.fx_rate().is_none()
            && let Some(asset) = assets.get(&tx.asset_id())
            && asset.currency() != base_currency
        {
            fx_pairs.insert((asset.currency(), base_currency));
        }
    }
    let fx_pair_list: Vec<(Currency, Currency)> = fx_pairs.into_iter().collect();

    let cache =
        CachedMarketData::new(store, provider, Duration::minutes(ttl_mins)).with_offline(offline);
    let market_data = cache.prices(&open_assets).await?;
    let fx_rates = cache.fx_rates(&fx_pair_list).await?;

    let snapshot = generate_snapshot(base_currency, &txs, &assets, &market_data, &fx_rates)?;

    if json {
        writeln!(out, "{}", serde_json::to_string_pretty(&snapshot)?)?;
        return Ok(());
    }

    render_snapshot(&portfolio, &snapshot, &assets, offline, out)?;
    Ok(())
}

fn render_snapshot<W: Write>(
    portfolio: &Portfolio,
    snapshot: &PortfolioSnapshot,
    assets: &HashMap<AssetId, Asset>,
    offline: bool,
    out: &mut W,
) -> Result<(), CliError> {
    let base = snapshot.base_currency();
    let mode = if offline {
        "offline cache"
    } else {
        "live/cached"
    };
    writeln!(
        out,
        "Portfolio: {} (base: {}, {}, as of {})",
        portfolio.name(),
        base,
        mode,
        snapshot.generated_at().format("%Y-%m-%d %H:%M UTC"),
    )?;

    if snapshot.is_empty() {
        writeln!(out, "No open positions.")?;
    } else {
        let mut valuations: Vec<_> = snapshot.positions().iter().collect();
        valuations.sort_by(|a, b| {
            let a_asset = assets.get(&a.position().asset_id());
            let b_asset = assets.get(&b.position().asset_id());
            let a_key = a_asset.map(|x| (x.ticker().as_str(), x.exchange()));
            let b_key = b_asset.map(|x| (x.ticker().as_str(), x.exchange()));
            a_key.cmp(&b_key)
        });

        let rows: Vec<Vec<String>> = valuations
            .iter()
            .map(|v| {
                let ticker = assets
                    .get(&v.position().asset_id())
                    .map(|a| a.ticker().to_string())
                    .unwrap_or_else(|| v.position().asset_id().to_string());
                vec![
                    ticker,
                    v.currency().to_string(),
                    format_qty(v.position().quantity()),
                    format_money(v.current_price()),
                    format_money(v.market_value()),
                    format_money(v.base_market_value()),
                    format_money(v.base_cost_basis()),
                    format_signed_money(v.base_unrealized_pnl()),
                    format_pct(v.base_unrealized_pnl(), v.base_cost_basis()),
                    format_money(v.base_net_dividends()),
                    format_signed_money(v.base_total_return()),
                ]
            })
            .collect();

        let base_val_hdr = format!("Value ({base})");
        let base_cost_hdr = format!("Cost ({base})");
        let base_pnl_hdr = format!("Unrealized ({base})");
        let base_div_hdr = format!("Net Divs ({base})");
        let base_ret_hdr = format!("Total Ret ({base})");

        write!(
            out,
            "{}",
            render_table(
                &[
                    "Ticker",
                    "Ccy",
                    "Qty",
                    "Price",
                    "Native Val",
                    &base_val_hdr,
                    &base_cost_hdr,
                    &base_pnl_hdr,
                    "P&L %",
                    &base_div_hdr,
                    &base_ret_hdr,
                ],
                &[
                    Align::Left,
                    Align::Left,
                    Align::Right,
                    Align::Right,
                    Align::Right,
                    Align::Right,
                    Align::Right,
                    Align::Right,
                    Align::Right,
                    Align::Right,
                    Align::Right,
                ],
                &rows,
            )
        )?;
    }

    writeln!(out)?;
    writeln!(
        out,
        "Market Value:    {} {}",
        format_money(snapshot.total_market_value()),
        base
    )?;
    writeln!(
        out,
        "Cost Basis:      {} {}",
        format_money(snapshot.total_cost_basis()),
        base
    )?;
    writeln!(
        out,
        "Unrealized P&L:  {} {} ({})",
        format_signed_money(snapshot.total_unrealized_pnl()),
        base,
        format_pct(snapshot.total_unrealized_pnl(), snapshot.total_cost_basis()),
    )?;
    writeln!(
        out,
        "Realized P&L:    {} {}",
        format_signed_money(snapshot.total_realized_pnl()),
        base
    )?;
    writeln!(
        out,
        "Net Dividends:   {} {} (gross {}, tax {})",
        format_money(snapshot.total_net_dividends()),
        base,
        format_money(snapshot.total_gross_dividends()),
        format_money(snapshot.total_dividend_tax()),
    )?;
    writeln!(
        out,
        "Total Return:    {} {}",
        format_signed_money(snapshot.total_return()),
        base
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn handle_performance<P: MarketDataProvider, W: Write>(
    store: &Store,
    provider: &P,
    portfolio_name: &str,
    range_raw: &str,
    offline: bool,
    ttl_mins: i64,
    json: bool,
    out: &mut W,
) -> Result<(), CliError> {
    let range = PerformanceRange::parse(range_raw)
        .ok_or_else(|| CliError::InvalidPerformanceRange(range_raw.to_string()))?;
    let portfolio = resolve_portfolio(store, portfolio_name)?;
    let txs = store.list_transactions(Some(portfolio.id()), None)?;
    let today = Utc::now().date_naive();

    let perf = if txs.is_empty() {
        compute_performance(
            portfolio.base_currency(),
            &txs,
            &HashMap::new(),
            &HashMap::new(),
            &Default::default(),
            range,
            today,
        )?
    } else {
        let assets: HashMap<AssetId, Asset> = store
            .list_assets()?
            .into_iter()
            .map(|a| (a.id(), a))
            .collect();

        let first_tx_date = txs.iter().map(|t| t.date()).min().unwrap();
        let last_tx_date = txs.iter().map(|t| t.date()).max().unwrap();
        let end_date = today.max(last_tx_date);

        let mut referenced = Vec::new();
        let mut seen = HashSet::new();
        let mut fx_pairs = Vec::new();
        let base_ccy = portfolio.base_currency();

        for tx in &txs {
            if seen.insert(tx.asset_id()) {
                let asset = assets
                    .get(&tx.asset_id())
                    .ok_or(EngineError::MissingAsset(tx.asset_id()))?;
                if asset.currency() != base_ccy {
                    fx_pairs.push((asset.currency(), base_ccy));
                }
                referenced.push(asset);
            }
        }

        let cache = CachedMarketData::new(store, provider, Duration::minutes(ttl_mins))
            .with_offline(offline);
        let daily_prices = cache.daily_prices(&referenced, first_tx_date, end_date).await?;
        let daily_fx = cache.daily_fx_rates(&fx_pairs, first_tx_date, end_date).await?;

        compute_performance(
            base_ccy,
            &txs,
            &assets,
            &daily_prices,
            &daily_fx,
            range,
            end_date,
        )?
    };

    if json {
        writeln!(out, "{}", serde_json::to_string_pretty(&perf)?)?;
        return Ok(());
    }

    let base = portfolio.base_currency();
    writeln!(
        out,
        "Performance: {} (base: {}, range: {})",
        portfolio.name(),
        base,
        perf.range.key()
    )?;

    if perf.series.is_empty() {
        writeln!(out, "No transaction history.")?;
        return Ok(());
    }

    let first = perf.series.first().unwrap();
    let last = perf.series.last().unwrap();
    let fmt_opt_pct = |p: Option<Decimal>| {
        p.map(|v| {
            let sign = if v > Decimal::ZERO { "+" } else { "" };
            format!("{sign}{:.2}%", v)
        })
        .unwrap_or_else(|| "—".to_string())
    };

    let rows = vec![
        vec![
            "Period".to_string(),
            format!("{} .. {}", first.date, last.date),
        ],
        vec![
            "Start Value".to_string(),
            format!("{} {}", format_money(first.market_value), base),
        ],
        vec![
            "End Value".to_string(),
            format!("{} {}", format_money(last.market_value), base),
        ],
        vec![
            "Cost Basis".to_string(),
            format!("{} {}", format_money(last.cost_basis), base),
        ],
        vec![
            "Total Return".to_string(),
            format!("{} {}", format_signed_money(last.total_return), base),
        ],
        vec!["TWR".to_string(), fmt_opt_pct(perf.twr_pct)],
        vec!["XIRR".to_string(), fmt_opt_pct(perf.xirr_pct)],
        vec![
            "Max Drawdown".to_string(),
            fmt_opt_pct(perf.max_drawdown_pct),
        ],
        vec!["Data Points".to_string(), perf.series.len().to_string()],
    ];

    write!(
        out,
        "{}",
        render_table(&["Metric", "Value"], &[Align::Left, Align::Right], &rows)
    )?;
    Ok(())
}

// ---- Resolution & Validation Helpers ----

fn resolve_portfolio(store: &Store, name: &str) -> Result<Portfolio, CliError> {
    if name == DEFAULT_PORTFOLIO_NAME {
        return Ok(store.get_or_create_default_portfolio()?);
    }
    store
        .find_portfolio_by_name(name)?
        .ok_or_else(|| CliError::PortfolioNotFound(name.to_string()))
}

fn resolve_existing_asset(
    store: &Store,
    ticker_or_symbol: &str,
    exchange: Option<&str>,
) -> Result<Option<Asset>, CliError> {
    if let Some(ex) = exchange {
        return Ok(store.find_asset_by_ticker_exchange(ticker_or_symbol, ex)?);
    }

    if let Some(by_yahoo) = store.find_asset_by_yahoo_symbol(ticker_or_symbol)? {
        return Ok(Some(by_yahoo));
    }

    let matches = store.find_assets_by_ticker(ticker_or_symbol)?;
    match matches.len() {
        0 => Ok(None),
        1 => Ok(Some(matches.into_iter().next().unwrap())),
        _ => {
            let desc = matches
                .iter()
                .map(|a| format!("{} ({})", a.ticker(), a.exchange()))
                .collect::<Vec<_>>()
                .join(", ");
            Err(CliError::AmbiguousAsset {
                ticker: ticker_or_symbol.to_string(),
                matches: desc,
            })
        }
    }
}

fn require_existing_asset(
    store: &Store,
    ticker_or_symbol: &str,
    exchange: Option<&str>,
) -> Result<Asset, CliError> {
    resolve_existing_asset(store, ticker_or_symbol, exchange)?
        .ok_or_else(|| CliError::AssetNotFound(ticker_or_symbol.to_string()))
}

async fn resolve_or_register_asset<P: MarketDataProvider>(
    store: &Store,
    provider: &P,
    ticker_or_symbol: &str,
    exchange: Option<&str>,
    no_lookup: bool,
) -> Result<(Asset, bool), CliError> {
    if let Some(existing) = resolve_existing_asset(store, ticker_or_symbol, exchange)? {
        return Ok((existing, false));
    }

    if no_lookup {
        return Err(CliError::AssetNotFound(ticker_or_symbol.to_string()));
    }

    let mut meta = provider.lookup_asset(ticker_or_symbol).await?;
    if let Some(ex) = exchange {
        meta.exchange = ex.to_string();
    }
    let asset = meta.into_asset();

    if let Some(existing) =
        store.find_asset_by_ticker_exchange(asset.ticker().as_str(), asset.exchange())?
    {
        return Ok((existing, false));
    }

    store.upsert_asset(&asset)?;
    Ok((asset, true))
}

fn build_transaction(
    portfolio_id: crate::ids::PortfolioId,
    asset_id: AssetId,
    date: Option<NaiveDate>,
    tx_type: TransactionType,
    fx_rate: Option<Decimal>,
    notes: Option<String>,
) -> Result<Transaction, CliError> {
    let date = date.unwrap_or_else(|| Utc::now().date_naive());
    let mut tx = Transaction::new(portfolio_id, asset_id, date, tx_type, notes)?;
    if let Some(rate) = fx_rate {
        tx = tx.with_fx_rate(rate)?;
    }
    Ok(tx)
}

/// Validates that adding `tx` keeps the asset's replay history consistent
/// (e.g. rejects overselling) before writing it to SQLite.
fn validate_and_store_tx(store: &Store, tx: &Transaction) -> Result<(), CliError> {
    let mut existing = store.list_transactions(Some(tx.portfolio_id()), Some(tx.asset_id()))?;
    existing.push(tx.clone());
    build_holdings(&existing)?;
    store.upsert_transaction(tx)?;
    Ok(())
}

fn resolve_transaction_id(
    store: &Store,
    portfolio_id: crate::ids::PortfolioId,
    raw: &str,
) -> Result<TransactionId, CliError> {
    let query = raw.trim().to_ascii_lowercase();
    if let Ok(full_id) = TransactionId::from_str(&query) {
        if let Some(tx) = store.get_transaction(full_id)?
            && tx.portfolio_id() == portfolio_id
        {
            return Ok(full_id);
        }
        return Err(CliError::TransactionNotFound(raw.to_string()));
    }

    let txs = store.list_transactions(Some(portfolio_id), None)?;
    let matches: Vec<TransactionId> = txs
        .into_iter()
        .map(|tx| tx.id())
        .filter(|id| {
            let s = id.to_string();
            s.starts_with(&query) || s.ends_with(&query)
        })
        .collect();

    match matches.len() {
        0 => Err(CliError::TransactionNotFound(raw.to_string())),
        1 => Ok(matches[0]),
        _ => Err(CliError::AmbiguousTransactionId(raw.to_string())),
    }
}

// ---- Formatting Helpers ----

#[derive(Clone, Copy)]
enum Align {
    Left,
    Right,
}

fn render_table(headers: &[&str], alignments: &[Align], rows: &[Vec<String>]) -> String {
    let cols = headers.len();
    let mut widths: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    for row in rows {
        for (i, cell) in row.iter().enumerate().take(cols) {
            widths[i] = widths[i].max(cell.chars().count());
        }
    }

    let mut out = String::new();
    format_row(&mut out, headers, alignments, &widths);

    for (i, w) in widths.iter().enumerate() {
        if i > 0 {
            out.push_str("  ");
        }
        for _ in 0..*w {
            out.push('-');
        }
    }
    out.push('\n');

    for row in rows {
        let cells: Vec<&str> = row.iter().map(String::as_str).collect();
        format_row(&mut out, &cells, alignments, &widths);
    }

    out
}

fn format_row(out: &mut String, cells: &[&str], alignments: &[Align], widths: &[usize]) {
    for (i, cell) in cells.iter().enumerate() {
        if i > 0 {
            out.push_str("  ");
        }
        let width = widths[i];
        let len = cell.chars().count();
        let pad = width.saturating_sub(len);
        match alignments[i] {
            Align::Left => {
                out.push_str(cell);
                for _ in 0..pad {
                    out.push(' ');
                }
            }
            Align::Right => {
                for _ in 0..pad {
                    out.push(' ');
                }
                out.push_str(cell);
            }
        }
    }
    out.push('\n');
}

fn format_money(value: Decimal) -> String {
    format!("{:.2}", value.round_dp(2))
}

fn format_signed_money(value: Decimal) -> String {
    let rounded = value.round_dp(2);
    if rounded > Decimal::ZERO {
        format!("+{:.2}", rounded)
    } else {
        format!("{:.2}", rounded)
    }
}

fn format_qty(value: Decimal) -> String {
    value.normalize().to_string()
}

fn format_pct(numerator: Decimal, denominator: Decimal) -> String {
    if denominator.is_zero() {
        return "-".to_string();
    }
    let pct = ((numerator / denominator) * Decimal::ONE_HUNDRED).round_dp(2);
    if pct > Decimal::ZERO {
        format!("+{:.2}%", pct)
    } else {
        format!("{:.2}%", pct)
    }
}

/// Uses the trailing random hex characters of the UUIDv7 (not the leading
/// timestamp bits) so transactions recorded in the same second stay distinct.
fn short_id(id: TransactionId) -> String {
    let full = id.to_string();
    full[full.len().saturating_sub(8)..].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::market_data::{AssetMetadata, MockProvider, SearchResult};
    use rust_decimal::dec;

    async fn run_cmd(
        store: &Store,
        provider: &MockProvider,
        args: &[&str],
    ) -> Result<String, CliError> {
        let cli = Cli::try_parse_from(args).expect("CLI args should parse");
        let mut buf = Vec::new();
        execute_with(cli, store, provider, &mut buf).await?;
        Ok(String::from_utf8(buf).unwrap())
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
    async fn end_to_end_cli_workflow_with_auto_registration_multi_currency_and_snapshot() {
        let store = Store::open_in_memory().unwrap();
        let base_provider = sample_provider();

        // 1. Search tickers
        let search_out = run_cmd(
            &store,
            &base_provider,
            &["tome", "asset", "search", "vanguard"],
        )
        .await
        .unwrap();
        assert!(search_out.contains("VWCE.DE"));
        assert!(search_out.contains("Vanguard FTSE All-World"));

        // 2. Buy AAPL and VWCE.DE — auto-registers both assets on first buy
        let buy_aapl = run_cmd(
            &store,
            &base_provider,
            &[
                "tome",
                "buy",
                "AAPL",
                "10",
                "150",
                "--fee",
                "1",
                "--date",
                "2024-01-10",
            ],
        )
        .await
        .unwrap();
        assert!(buy_aapl.contains("Registered asset: AAPL"));
        assert!(buy_aapl.contains("Recorded BUY 10 AAPL @ 150.00 USD"));

        let buy_vwce = run_cmd(
            &store,
            &base_provider,
            &[
                "tome",
                "buy",
                "VWCE.DE",
                "10",
                "100",
                "--fx-rate",
                "1.10",
                "--date",
                "2024-01-15",
            ],
        )
        .await
        .unwrap();
        assert!(buy_vwce.contains("Registered asset: VWCE"));

        // 3. Subsequent trade can reference VWCE by bare ticker without re-registering
        let div_out = run_cmd(
            &store,
            &base_provider,
            &[
                "tome",
                "dividend",
                "AAPL",
                "20",
                "--tax",
                "3",
                "--date",
                "2024-03-01",
            ],
        )
        .await
        .unwrap();
        assert!(div_out.contains("Recorded DIVIDEND 20.00 USD (tax 3.00 USD)"));

        // 4. Split + partial sell
        run_cmd(
            &store,
            &base_provider,
            &["tome", "split", "AAPL", "2", "--date", "2024-04-01"],
        )
        .await
        .unwrap();
        run_cmd(
            &store,
            &base_provider,
            &["tome", "sell", "AAPL", "5", "100", "--date", "2024-05-01"],
        )
        .await
        .unwrap();

        // 5. Holdings (offline, no prices needed)
        let holdings_out = run_cmd(&store, &base_provider, &["tome", "holdings"])
            .await
            .unwrap();
        assert!(holdings_out.contains("AAPL"));
        assert!(holdings_out.contains("VWCE"));

        // 6. Snapshot with live quotes + FX conversion
        let aapl = store.find_assets_by_ticker("AAPL").unwrap().pop().unwrap();
        let vwce = store.find_assets_by_ticker("VWCE").unwrap().pop().unwrap();
        let priced_provider = sample_provider()
            .with_price(aapl.id(), dec!(110))
            .with_price(vwce.id(), dec!(120))
            .with_fx_rate(Currency::Eur, Currency::Usd, dec!(1.20));

        let snap_json = run_cmd(&store, &priced_provider, &["tome", "snapshot", "--json"])
            .await
            .unwrap();
        let snapshot: PortfolioSnapshot = serde_json::from_str(&snap_json).unwrap();
        assert_eq!(snapshot.base_currency(), Currency::Usd);
        assert_eq!(snapshot.positions().len(), 2);
        // AAPL: 15 shares @ $110 = $1650; VWCE: 10 shares @ €120 * 1.20 = $1440 => $3090 total
        assert_eq!(snapshot.total_market_value(), dec!(3090));
        assert_eq!(snapshot.total_net_dividends(), dec!(17));

        // 7. Offline snapshot serves from SQLite price_cache using an empty provider
        let empty = MockProvider::new();
        let offline_table = run_cmd(&store, &empty, &["tome", "snapshot", "--offline"])
            .await
            .unwrap();
        assert!(offline_table.contains("offline cache"));
        assert!(offline_table.contains("3090.00 USD"));
    }

    #[tokio::test]
    async fn oversell_is_rejected_before_persisting() {
        let store = Store::open_in_memory().unwrap();
        let provider = sample_provider();

        run_cmd(&store, &provider, &["tome", "buy", "AAPL", "5", "100"])
            .await
            .unwrap();

        let err = run_cmd(&store, &provider, &["tome", "sell", "AAPL", "6", "120"])
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            CliError::Core(Error::Engine(EngineError::OversoldAsset { .. }))
        ));

        let portfolio = store.get_or_create_default_portfolio().unwrap();
        assert_eq!(
            store
                .list_transactions(Some(portfolio.id()), None)
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn tx_delete_accepts_unique_prefix_and_removes_transaction() {
        let store = Store::open_in_memory().unwrap();
        let provider = sample_provider();

        run_cmd(&store, &provider, &["tome", "buy", "AAPL", "5", "100"])
            .await
            .unwrap();

        let portfolio = store.get_or_create_default_portfolio().unwrap();
        let txs = store.list_transactions(Some(portfolio.id()), None).unwrap();
        assert_eq!(txs.len(), 1);
        let prefix = short_id(txs[0].id());

        let del_out = run_cmd(&store, &provider, &["tome", "tx", "delete", &prefix])
            .await
            .unwrap();
        assert!(del_out.contains("Deleted transaction"));
        assert!(
            store
                .list_transactions(Some(portfolio.id()), None)
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn manual_asset_add_offline_and_custom_portfolio_work() {
        let store = Store::open_in_memory().unwrap();
        let empty = MockProvider::new();

        run_cmd(
            &store,
            &empty,
            &["tome", "portfolio", "create", "Euro", "--currency", "EUR"],
        )
        .await
        .unwrap();

        run_cmd(
            &store,
            &empty,
            &[
                "tome",
                "asset",
                "add",
                "IWDA",
                "--no-lookup",
                "--name",
                "iShares Core MSCI World",
                "--exchange",
                "AMS",
                "--currency",
                "EUR",
                "--type",
                "etf",
                "--yahoo-symbol",
                "IWDA.AS",
                "--isin",
                "IE00B4L5Y983",
            ],
        )
        .await
        .unwrap();

        let out = run_cmd(
            &store,
            &empty,
            &[
                "tome",
                "--portfolio",
                "Euro",
                "buy",
                "IWDA",
                "20",
                "95",
                "--no-lookup",
            ],
        )
        .await
        .unwrap();
        assert!(out.contains("Recorded BUY 20 IWDA @ 95.00 EUR"));

        let missing = run_cmd(&store, &empty, &["tome", "-p", "Nope", "holdings"])
            .await
            .unwrap_err();
        assert!(matches!(missing, CliError::PortfolioNotFound(_)));
    }

    #[tokio::test]
    async fn ambiguous_ticker_requires_exchange_and_closed_positions_show_with_all() {
        let store = Store::open_in_memory().unwrap();
        let empty = MockProvider::new();

        let xetra = Asset::new(
            Ticker::new("VWCE"),
            "Vanguard FTSE All-World",
            "XETRA",
            Currency::Eur,
            AssetType::Etf,
        )
        .with_yahoo_symbol("VWCE.DE");
        let milan = Asset::new(
            Ticker::new("VWCE"),
            "Vanguard FTSE All-World",
            "MIB",
            Currency::Eur,
            AssetType::Etf,
        )
        .with_yahoo_symbol("VWCE.MI");
        store.upsert_asset(&xetra).unwrap();
        store.upsert_asset(&milan).unwrap();

        // Bare ticker is ambiguous across exchanges
        let err = run_cmd(
            &store,
            &empty,
            &["tome", "buy", "VWCE", "5", "100", "--no-lookup"],
        )
        .await
        .unwrap_err();
        assert!(matches!(err, CliError::AmbiguousAsset { .. }));

        // Yahoo symbol or `--exchange` resolves unambiguously
        run_cmd(
            &store,
            &empty,
            &["tome", "buy", "VWCE.DE", "5", "100", "--date", "2024-01-01"],
        )
        .await
        .unwrap();
        run_cmd(
            &store,
            &empty,
            &[
                "tome",
                "sell",
                "VWCE",
                "5",
                "120",
                "--exchange",
                "XETRA",
                "--date",
                "2024-02-01",
            ],
        )
        .await
        .unwrap();

        let tx_out = run_cmd(
            &store,
            &empty,
            &[
                "tome",
                "tx",
                "list",
                "--ticker",
                "VWCE",
                "--exchange",
                "XETRA",
            ],
        )
        .await
        .unwrap();
        assert!(tx_out.contains("BUY"));
        assert!(tx_out.contains("SELL"));

        let open_only = run_cmd(&store, &empty, &["tome", "holdings"])
            .await
            .unwrap();
        assert!(open_only.contains("No open holdings."));

        let with_closed = run_cmd(&store, &empty, &["tome", "holdings", "--all"])
            .await
            .unwrap();
        assert!(with_closed.contains("VWCE"));
        assert!(with_closed.contains("+100.00"));
    }

    #[tokio::test]
    async fn performance_command_prints_metrics_and_json_and_serves_offline() {
        use std::collections::BTreeMap;

        let store = Store::open_in_memory().unwrap();
        let aapl = Asset::new(
            Ticker::new("AAPL"),
            "Apple Inc.",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        store.upsert_asset(&aapl).unwrap();

        let d1 = Utc::now().date_naive() - Duration::days(30);
        let d2 = Utc::now().date_naive();
        let empty = MockProvider::new();

        run_cmd(
            &store,
            &empty,
            &[
                "tome",
                "buy",
                "AAPL",
                "10",
                "100",
                "--date",
                &d1.to_string(),
                "--no-lookup",
            ],
        )
        .await
        .unwrap();

        let provider = MockProvider::new()
            .with_daily_closes(aapl.id(), BTreeMap::from([(d1, dec!(100)), (d2, dec!(125))]));

        let text = run_cmd(&store, &provider, &["tome", "performance", "--range", "all"])
            .await
            .unwrap();
        assert!(text.contains("TWR"));
        assert!(text.contains("+25.00%"));
        assert!(text.contains("1250.00 USD"));

        let json_out = run_cmd(
            &store,
            &empty,
            &["tome", "performance", "--range", "all", "--offline", "--json"],
        )
        .await
        .unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json_out).unwrap();
        assert_eq!(parsed["twr_pct"], "25.00");
        assert!(!parsed["series"].as_array().unwrap().is_empty());
    }
}
