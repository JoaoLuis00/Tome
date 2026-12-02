use std::collections::HashMap;
use std::io::Write;

use rust_decimal::Decimal;

use crate::app::storage::Store;
use crate::domain::asset::{Asset, Ticker};
use crate::domain::portfolio::Portfolio;
use crate::domain::transaction::TransactionType;
use crate::ids::AssetId;
use crate::market_data::MarketDataProvider;

use super::args::{AssetCommand, PortfolioCommand, TxCommand};
use super::format::{Align, format_money, format_qty, render_table, short_id};
use super::{CliError, require_existing_asset, resolve_portfolio, resolve_transaction_id};

pub(super) fn handle_portfolio<W: Write>(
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

pub(super) async fn handle_asset<P: MarketDataProvider, W: Write>(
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

pub(super) fn handle_tx<W: Write>(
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
