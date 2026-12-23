//! CLI handlers for `tome watchlist list | add | remove`.

use std::collections::HashSet;
use std::io::Write;

use rust_decimal::Decimal;
use serde::Serialize;

use crate::app::storage::Store;
use crate::domain::research::Watchlist;
use crate::ids::{AssetId, WatchlistId};
use crate::market_data::MarketDataProvider;

use super::format::{Align, format_money};
use super::output::OutputOptions;
use super::{CliError, WatchlistCommand, require_existing_asset, resolve_or_register_asset};

#[derive(Serialize)]
struct WatchlistOverviewItem {
    id: WatchlistId,
    name: String,
    position: i64,
    member_count: usize,
}

#[derive(Serialize)]
struct WatchlistMemberItem {
    watchlist: String,
    ticker: String,
    name: String,
    exchange: String,
    currency: String,
    held: bool,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    price: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    day_change_pct: Option<Decimal>,
}

#[derive(Serialize)]
struct WatchlistMutationEntry {
    ticker: String,
    name: String,
    exchange: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    registered_new: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    removed: Option<bool>,
}

#[derive(Serialize)]
struct WatchlistMutationResponse {
    watchlist: String,
    watchlist_id: WatchlistId,
    items: Vec<WatchlistMutationEntry>,
}

pub(super) async fn handle_watchlist<P: MarketDataProvider, W: Write>(
    action: WatchlistCommand,
    store: &Store,
    provider: &P,
    output: &OutputOptions,
    out: &mut W,
) -> Result<(), CliError> {
    match action {
        WatchlistCommand::List {
            watchlist,
            all_lists,
            limit,
            json,
        } => handle_list(
            store,
            watchlist.as_deref(),
            all_lists,
            limit,
            json,
            output,
            out,
        ),
        WatchlistCommand::Add {
            tickers,
            watchlist,
            exchange,
            no_lookup,
            create,
            json,
        } => {
            handle_add(
                store,
                provider,
                tickers,
                watchlist.as_deref(),
                exchange.as_deref(),
                no_lookup,
                create,
                json,
                output,
                out,
            )
            .await
        }
        WatchlistCommand::Remove {
            tickers,
            watchlist,
            exchange,
            json,
        } => handle_remove(
            store,
            tickers,
            watchlist.as_deref(),
            exchange.as_deref(),
            json,
            output,
            out,
        ),
    }
}

fn resolve_watchlist(
    store: &Store,
    name: Option<&str>,
    create_if_missing: bool,
) -> Result<Watchlist, CliError> {
    let Some(raw) = name.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(store.get_or_create_default_watchlist()?);
    };

    let all = store.list_watchlists()?;
    if let Some(found) = all.into_iter().find(|w| w.name.eq_ignore_ascii_case(raw)) {
        return Ok(found);
    }

    if create_if_missing {
        return Ok(store.create_watchlist(raw)?);
    }

    Err(CliError::InvalidInput(format!(
        "watchlist '{raw}' not found (pass --create to create it)"
    )))
}

fn handle_list<W: Write>(
    store: &Store,
    watchlist_name: Option<&str>,
    all_lists: bool,
    limit: Option<usize>,
    as_json: bool,
    output: &OutputOptions,
    out: &mut W,
) -> Result<(), CliError> {
    if all_lists {
        let mut lists = store.list_watchlists()?;
        if lists.is_empty() {
            lists.push(store.get_or_create_default_watchlist()?);
        }
        let counts = store.count_watchlist_members()?;
        let mut rows: Vec<WatchlistOverviewItem> = lists
            .into_iter()
            .map(|w| WatchlistOverviewItem {
                member_count: counts.get(&w.id).copied().unwrap_or(0),
                id: w.id,
                name: w.name,
                position: w.position,
            })
            .collect();
        if let Some(lim) = limit
            && lim > 0
            && rows.len() > lim
        {
            rows.truncate(lim);
        }
        if as_json {
            return output.write_json(out, &rows);
        }
        let table_rows: Vec<Vec<String>> = rows
            .iter()
            .map(|r| vec![r.name.clone(), r.member_count.to_string(), r.id.to_string()])
            .collect();
        write!(
            out,
            "{}",
            output.render_table_or_tsv(
                &["WATCHLIST", "MEMBERS", "ID"],
                &[Align::Left, Align::Right, Align::Left],
                &table_rows,
            )
        )?;
        return Ok(());
    }

    let wl = resolve_watchlist(store, watchlist_name, false)?;
    let held_ids = store.list_held_asset_ids()?;
    let members = store.list_watchlist_members(wl.id)?;

    let mut items: Vec<WatchlistMemberItem> = members
        .into_iter()
        .map(|a| {
            let quote = store.get_cached_quote(a.market_symbol()).ok().flatten();
            WatchlistMemberItem {
                watchlist: wl.name.clone(),
                ticker: a.ticker().as_str().to_string(),
                name: a.name().to_string(),
                exchange: a.exchange().to_string(),
                currency: a.currency().to_string(),
                held: held_ids.contains(&a.id()),
                price: quote.as_ref().map(|q| q.price),
                day_change_pct: quote.as_ref().and_then(|q| q.day_change_pct),
            }
        })
        .collect();

    if let Some(lim) = limit
        && lim > 0
        && items.len() > lim
    {
        items.truncate(lim);
    }

    if as_json {
        return output.write_json(out, &items);
    }

    if items.is_empty() {
        writeln!(out, "Watchlist '{}' is empty.", wl.name)?;
        return Ok(());
    }

    let table_rows: Vec<Vec<String>> = items
        .iter()
        .map(|it| {
            let price_s = it
                .price
                .map(|p| format!("{} {}", format_money(p), it.currency))
                .unwrap_or_else(|| "—".to_string());
            let chg_s = it
                .day_change_pct
                .map(|p| {
                    let r = p.round_dp(2);
                    if r > Decimal::ZERO {
                        format!("+{r:.2}%")
                    } else {
                        format!("{r:.2}%")
                    }
                })
                .unwrap_or_else(|| "—".to_string());
            vec![
                it.ticker.clone(),
                it.exchange.clone(),
                price_s,
                chg_s,
                if it.held {
                    "HELD".into()
                } else {
                    "WATCH".into()
                },
                it.name.clone(),
            ]
        })
        .collect();

    if !output.compact {
        writeln!(out, "Watchlist: {} ({} member(s))", wl.name, items.len())?;
    }
    write!(
        out,
        "{}",
        output.render_table_or_tsv(
            &["TICKER", "EXCHANGE", "PRICE", "DAY%", "SCOPE", "NAME"],
            &[
                Align::Left,
                Align::Left,
                Align::Right,
                Align::Right,
                Align::Left,
                Align::Left,
            ],
            &table_rows,
        )
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn handle_add<P: MarketDataProvider, W: Write>(
    store: &Store,
    provider: &P,
    tickers: Vec<String>,
    watchlist_name: Option<&str>,
    exchange: Option<&str>,
    no_lookup: bool,
    create: bool,
    as_json: bool,
    output: &OutputOptions,
    out: &mut W,
) -> Result<(), CliError> {
    let unique = dedupe_tickers(tickers)?;
    let wl = resolve_watchlist(store, watchlist_name, create)?;
    let mut entries = Vec::with_capacity(unique.len());
    let mut seen_ids: HashSet<AssetId> = HashSet::new();
    let mut any_registered = false;

    for sym in unique {
        let (asset, registered_new) =
            resolve_or_register_asset(store, provider, &sym, exchange, no_lookup).await?;
        any_registered |= registered_new;
        if !seen_ids.insert(asset.id()) {
            continue;
        }
        store.add_watchlist_member(wl.id, asset.id())?;
        entries.push(WatchlistMutationEntry {
            ticker: asset.ticker().as_str().to_string(),
            name: asset.name().to_string(),
            exchange: asset.exchange().to_string(),
            registered_new: Some(registered_new),
            removed: None,
        });
    }

    if any_registered {
        let _ = store.relink_fund_holding_assets()?;
    }

    if as_json {
        return output.write_json(
            out,
            &WatchlistMutationResponse {
                watchlist: wl.name,
                watchlist_id: wl.id,
                items: entries,
            },
        );
    }

    for entry in &entries {
        if output.compact {
            writeln!(
                out,
                "ADDED\t{}\t{}\t{}",
                wl.name, entry.ticker, entry.exchange
            )?;
        } else {
            let note = if entry.registered_new == Some(true) {
                " (registered)"
            } else {
                ""
            };
            writeln!(
                out,
                "Added {} ({}) to watchlist '{}'{note}",
                entry.ticker, entry.name, wl.name
            )?;
        }
    }
    Ok(())
}

fn handle_remove<W: Write>(
    store: &Store,
    tickers: Vec<String>,
    watchlist_name: Option<&str>,
    exchange: Option<&str>,
    as_json: bool,
    output: &OutputOptions,
    out: &mut W,
) -> Result<(), CliError> {
    let unique = dedupe_tickers(tickers)?;
    let wl = resolve_watchlist(store, watchlist_name, false)?;
    let mut entries = Vec::with_capacity(unique.len());
    let mut seen_ids: HashSet<AssetId> = HashSet::new();

    for sym in unique {
        let asset = require_existing_asset(store, &sym, exchange)?;
        if !seen_ids.insert(asset.id()) {
            continue;
        }
        let removed = store.remove_watchlist_member(wl.id, asset.id())?;
        entries.push(WatchlistMutationEntry {
            ticker: asset.ticker().as_str().to_string(),
            name: asset.name().to_string(),
            exchange: asset.exchange().to_string(),
            registered_new: None,
            removed: Some(removed),
        });
    }

    if as_json {
        return output.write_json(
            out,
            &WatchlistMutationResponse {
                watchlist: wl.name,
                watchlist_id: wl.id,
                items: entries,
            },
        );
    }

    for entry in &entries {
        let was_removed = entry.removed == Some(true);
        if output.compact {
            writeln!(
                out,
                "{}\t{}\t{}",
                if was_removed {
                    "REMOVED"
                } else {
                    "NOT_IN_LIST"
                },
                wl.name,
                entry.ticker
            )?;
        } else if was_removed {
            writeln!(out, "Removed {} from watchlist '{}'", entry.ticker, wl.name)?;
        } else {
            writeln!(out, "{} was not in watchlist '{}'", entry.ticker, wl.name)?;
        }
    }
    Ok(())
}

fn dedupe_tickers(raw: Vec<String>) -> Result<Vec<String>, CliError> {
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
