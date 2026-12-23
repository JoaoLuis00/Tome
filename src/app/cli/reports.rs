use std::collections::{HashMap, HashSet};
use std::io::Write;

use chrono::{Duration, Utc};
use rust_decimal::Decimal;

use crate::app::market_data::CachedMarketData;
use crate::app::storage::Store;
use crate::domain::asset::{Asset, Currency};
use crate::domain::performance::PerformanceRange;
use crate::domain::portfolio::Portfolio;
use crate::domain::position::Position;
use crate::domain::snapshot::PortfolioSnapshot;
use crate::engine::performance::compute_performance;
use crate::engine::portfolio_engine::{build_holdings, generate_snapshot};
use crate::errors::EngineError;
use crate::ids::AssetId;
use crate::market_data::MarketDataProvider;

use super::format::{
    Align, format_money, format_pct, format_qty, format_signed_money, render_table,
};
use super::{CliError, resolve_portfolio};

use super::output::OutputOptions;

pub(super) fn handle_holdings<W: Write>(
    store: &Store,
    portfolio_name: &str,
    include_closed: bool,
    json: bool,
    output: &OutputOptions,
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
        return output.write_json(out, &payload);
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

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_snapshot<P: MarketDataProvider, W: Write>(
    store: &Store,
    provider: &P,
    portfolio_name: &str,
    offline: bool,
    ttl_mins: i64,
    json: bool,
    output: &OutputOptions,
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
        return output.write_json(out, &snapshot);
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
pub(super) async fn handle_performance<P: MarketDataProvider, W: Write>(
    store: &Store,
    provider: &P,
    portfolio_name: &str,
    range_raw: &str,
    offline: bool,
    ttl_mins: i64,
    json: bool,
    output: &OutputOptions,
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
        let daily_prices = cache
            .daily_prices(&referenced, first_tx_date, end_date)
            .await?;
        let daily_fx = cache
            .daily_fx_rates(&fx_pairs, first_tx_date, end_date)
            .await?;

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
        return output.write_json(out, &perf);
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
