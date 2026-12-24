//! Ergonomic terminal interface (`clap`) over SQLite storage, the pure
//! portfolio engine, and live cached market data.

mod alerts;
mod args;
mod brief;
mod format;
mod funds;
mod manage;
mod market_calendar;
mod output;
mod quick_screen;
mod reports;
mod research;
#[cfg(test)]
mod tests;
mod watchlist;

use std::collections::HashSet;
use std::io::Write;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use chrono::{Duration, NaiveDate, Utc};
use rust_decimal::Decimal;
use thiserror::Error;

use crate::app::demo::{DemoStoreInit, open_demo_store, prime_demo_market_cache};
use crate::app::market_data::YahooFinanceProvider;
use crate::app::server::{self, AppState, ResearchServices};
use crate::app::storage::{StorageError, Store};
use crate::app::synthetic_market_data::SyntheticMarketDataProvider;
use crate::domain::asset::Asset;
use crate::domain::portfolio::Portfolio;
use crate::domain::transaction::{Transaction, TransactionType};
use crate::engine::portfolio_engine::build_holdings;
use crate::errors::{AssetError, EngineError, Error, MarketDataError, TransactionError};
use crate::ids::{AssetId, PortfolioId, TransactionId};
use crate::market_data::MarketDataProvider;
use crate::research_data::ResearchDataError;

pub use args::{
    AlertsCommand, AssetCommand, Cli, Command, FundsCommand, PortfolioCommand, ResearchCommand,
    TxCommand, WatchlistCommand,
};

use format::{format_money, format_qty, short_id};

const KEY_SEC_USER_AGENT: &str = "sec_user_agent";
const ENV_SEC_USER_AGENT: &str = "TOME_SEC_USER_AGENT";
const KEY_OPENFIGI_API_KEY: &str = "openfigi_api_key";
const ENV_OPENFIGI_API_KEY: &str = "TOME_OPENFIGI_API_KEY";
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

    #[error("{0}")]
    InvalidInput(String),

    #[error("notification delivery failed: {0}")]
    NotificationFailed(String),

    #[error(transparent)]
    Research(#[from] ResearchDataError),

    #[error("JSON serialization failed: {0}")]
    Json(#[from] serde_json::Error),

    #[error("output error: {0}")]
    Io(#[from] std::io::Error),
}

macro_rules! impl_core_from {
    ($($t:ty),* $(,)?) => {
        $(
            impl From<$t> for CliError {
                fn from(err: $t) -> Self {
                    CliError::Core(err.into())
                }
            }
        )*
    };
}

impl_core_from!(
    StorageError,
    TransactionError,
    AssetError,
    EngineError,
    MarketDataError,
);

/// Runs the CLI against the SQLite file specified by `--db` and Yahoo Finance.
pub async fn run(cli: Cli) -> Result<(), CliError> {
    if let Command::Demo {
        host,
        port,
        ttl_mins,
        persist,
        reset,
        live_providers,
    } = cli.command
    {
        return run_demo(
            host,
            port,
            ttl_mins,
            persist,
            reset,
            live_providers,
            &cli.db,
        )
        .await;
    }

    let store = Store::open(&cli.db)?;

    if let Command::Serve {
        host,
        port,
        ttl_mins,
        mock_providers,
    } = cli.command
    {
        let addr = SocketAddr::new(host, port);
        println!("Tome API listening on http://{addr}");
        return serve_with_mode(store, addr, ttl_mins, !mock_providers, !mock_providers).await;
    }

    let provider = YahooFinanceProvider::new()?;
    let research_services = ResearchServices::live();
    let mut stdout = std::io::stdout().lock();
    execute_with_research(cli, &store, &provider, &research_services, &mut stdout).await
}

async fn serve_with_mode(
    store: Store,
    addr: SocketAddr,
    ttl_mins: i64,
    live_providers: bool,
    enable_poller: bool,
) -> Result<(), CliError> {
    let ttl = Duration::minutes(ttl_mins);
    if live_providers {
        let provider = YahooFinanceProvider::new()?;
        let state =
            AppState::new(store, provider, ttl).with_research_services(ResearchServices::live());
        if enable_poller {
            server::serve(addr, state).await?;
        } else {
            server::serve_with_poller(addr, state, false).await?;
        }
    } else {
        let state = AppState::new(store, SyntheticMarketDataProvider, ttl);
        server::serve_with_poller(addr, state, false).await?;
    }
    Ok(())
}

async fn run_demo(
    host: IpAddr,
    port: u16,
    ttl_mins: i64,
    persist: Option<PathBuf>,
    reset: bool,
    live_providers: bool,
    default_db: &Path,
) -> Result<(), CliError> {
    if let Some(ref path) = persist {
        if path.as_os_str().is_empty() || path.is_dir() {
            return Err(CliError::InvalidInput(format!(
                "invalid --persist path '{}': provide a dedicated SQLite file path like --persist /tmp/tome-demo.db",
                path.display()
            )));
        }
        if crate::app::demo::targets_default_db(path, default_db) {
            return Err(CliError::InvalidInput(format!(
                "refusing to use '{}' for demo mode; omit --persist for an in-memory demo or pass a dedicated path like --persist /tmp/tome-demo.db",
                path.display()
            )));
        }
    }

    let DemoStoreInit { store, seeded } = open_demo_store(persist.as_deref(), reset)?;
    let addr = SocketAddr::new(host, port);

    println!("Tome Demo Mode listening on http://{addr}");
    match (&persist, &seeded) {
        (Some(p), None) => println!(
            "  Storage:   {} (resumed existing demo DB; pass --reset to re-seed)",
            p.display()
        ),
        (_, Some(s)) => {
            if let Some(p) = &persist {
                println!("  Storage:   {} (newly seeded)", p.display());
            } else {
                println!(
                    "  Storage:   in-memory (ephemeral; {} untouched)",
                    default_db.display()
                );
            }
            println!(
                "  Seeded:    {} assets, {} transactions, {} programs, {} trial, {} readout, {} catalysts",
                s.assets, s.transactions, s.programs, s.trials, s.readouts, s.catalysts
            );
        }
        (None, None) => {}
    }

    if live_providers {
        println!("  Providers: live Yahoo Finance & research APIs");
    } else {
        println!("  Providers: synthetic offline market data (no network calls)");
        prime_demo_market_cache(&store).await?;
    }
    serve_with_mode(store, addr, ttl_mins, live_providers, false).await
}

/// Core CLI dispatcher with injected store, market data provider, and output
/// writer for fast, offline end-to-end testing.
pub async fn execute_with<P: MarketDataProvider, W: Write>(
    cli: Cli,
    store: &Store,
    provider: &P,
    out: &mut W,
) -> Result<(), CliError> {
    let services = ResearchServices::default();
    execute_with_research(cli, store, provider, &services, out).await
}

/// CLI dispatcher with injected research providers for offline testing of
/// `tome research ...` commands.
pub async fn execute_with_research<P: MarketDataProvider, W: Write>(
    cli: Cli,
    store: &Store,
    provider: &P,
    research_services: &ResearchServices,
    out: &mut W,
) -> Result<(), CliError> {
    let output = output::OutputOptions::from_cli(cli.compact, cli.fields.as_deref());
    match cli.command {
        Command::Portfolio { action } => manage::handle_portfolio(action, store, out),
        Command::Asset { action } => manage::handle_asset(action, store, provider, out).await,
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
        Command::Tx { action } => manage::handle_tx(action, store, &cli.portfolio, out),
        Command::Holdings { all, json } => {
            reports::handle_holdings(store, &cli.portfolio, all, json, &output, out)
        }
        Command::Snapshot {
            offline,
            ttl_mins,
            json,
        } => {
            reports::handle_snapshot(
                store,
                provider,
                &cli.portfolio,
                offline,
                ttl_mins,
                json,
                &output,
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
            reports::handle_performance(
                store,
                provider,
                &cli.portfolio,
                &range,
                offline,
                ttl_mins,
                json,
                &output,
                out,
            )
            .await
        }
        Command::Research { action } => {
            research::handle_research(action, store, provider, research_services, &output, out)
                .await
        }
        Command::Catalysts {
            held,
            market,
            stage,
            specialist_only,
            min_funds,
            fund,
            public_only,
            search,
            sync,
            days,
            all,
            limit,
            summary,
            json,
        } => {
            let use_market = market
                || sync
                || stage.is_some()
                || specialist_only
                || min_funds.is_some()
                || fund.is_some()
                || public_only
                || search.is_some();
            if use_market {
                market_calendar::handle_market_catalysts(
                    store,
                    research_services,
                    market_calendar::MarketCatalystsCliOptions {
                        held_only: held,
                        days,
                        include_all: all,
                        stage,
                        specialist_only,
                        min_funds,
                        fund,
                        public_only,
                        search,
                        sync,
                        limit,
                        summary,
                        as_json: json,
                    },
                    &output,
                    out,
                )
                .await
            } else {
                research::handle_catalysts(
                    store, held, days, all, limit, summary, json, &output, out,
                )
            }
        }
        Command::Watchlist { action } => {
            watchlist::handle_watchlist(action, store, provider, &output, out).await
        }
        Command::Funds { action } => {
            funds::handle_funds(action, store, research_services, &output, out).await
        }
        Command::Alerts { action } => {
            alerts::handle_alerts(action, store, provider, research_services, &output, out).await
        }
        Command::Serve { .. } => {
            writeln!(out, "Use `cli::run` to start the HTTP server.")?;
            Ok(())
        }
        Command::Demo { .. } => {
            writeln!(out, "Use `cli::run` to start the demo HTTP server.")?;
            Ok(())
        }
    }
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
    portfolio_id: PortfolioId,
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

pub(crate) fn dedupe_tickers(raw: Vec<String>) -> Result<Vec<String>, CliError> {
    let mut seen = HashSet::new();
    let unique: Vec<String> = raw
        .into_iter()
        .map(|t| t.trim().to_ascii_uppercase())
        .filter(|t| !t.is_empty() && seen.insert(t.clone()))
        .collect();
    if unique.is_empty() {
        return Err(CliError::InvalidInput(
            "provide at least one ticker symbol".into(),
        ));
    }
    Ok(unique)
}

pub(crate) fn truncate_opt<T>(items: &mut Vec<T>, limit: Option<usize>) {
    if let Some(lim) = limit
        && lim > 0
        && items.len() > lim
    {
        items.truncate(lim);
    }
}

pub(crate) fn resolve_env_or_setting(
    store: &Store,
    env_key: &str,
    db_key: &str,
) -> Result<Option<String>, CliError> {
    if let Ok(val) = std::env::var(env_key) {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return Ok(Some(trimmed.to_string()));
        }
    }
    Ok(store
        .get_setting(db_key)?
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty()))
}

pub(crate) fn resolve_sec_user_agent_cli(store: &Store) -> Result<String, CliError> {
    resolve_env_or_setting(store, ENV_SEC_USER_AGENT, KEY_SEC_USER_AGENT)?.ok_or_else(|| {
        CliError::Research(ResearchDataError::NotConfigured(
            "SEC User-Agent is not configured. Set TOME_SEC_USER_AGENT or configure it in the web UI Settings.".into(),
        ))
    })
}

pub(crate) fn resolve_openfigi_key_cli(store: &Store) -> Result<Option<String>, CliError> {
    resolve_env_or_setting(store, ENV_OPENFIGI_API_KEY, KEY_OPENFIGI_API_KEY)
}

fn resolve_transaction_id(
    store: &Store,
    portfolio_id: PortfolioId,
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
