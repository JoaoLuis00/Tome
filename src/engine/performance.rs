//! Pure historical portfolio performance replay: daily equity curve,
//! Time-Weighted Return (TWR), Money-Weighted Return (XIRR), and Max Drawdown.

use std::collections::{BTreeMap, HashMap};

use chrono::{Datelike, NaiveDate, Weekday};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use crate::domain::asset::{Asset, Currency};
use crate::domain::performance::{PerformancePoint, PerformanceRange, PortfolioPerformance};
use crate::domain::transaction::{Transaction, TransactionType};
use crate::engine::errors::EngineError;
use crate::ids::AssetId;
use crate::market_data::HistoricalFxRates;

#[derive(Default)]
struct AssetReplayState {
    quantity: Decimal,
    cost_basis: Decimal,
    realized_pnl: Decimal,
    gross_dividends: Decimal,
    dividend_tax: Decimal,
    base_cost_basis: Decimal,
    base_realized_pnl: Decimal,
    base_gross_dividends: Decimal,
    base_dividend_tax: Decimal,
    last_trade_price: Option<Decimal>,
}

fn is_weekday(d: NaiveDate) -> bool {
    !matches!(d.weekday(), Weekday::Sat | Weekday::Sun)
}

fn lookup_price(
    asset_id: AssetId,
    state: &AssetReplayState,
    daily_prices: &HashMap<AssetId, BTreeMap<NaiveDate, Decimal>>,
    date: NaiveDate,
) -> Result<Decimal, EngineError> {
    if let Some(series) = daily_prices.get(&asset_id) {
        if let Some((_, &price)) = series.range(..=date).next_back() {
            return Ok(price);
        }
        if let Some(price) = state.last_trade_price {
            return Ok(price);
        }
        if let Some(&earliest) = series.values().next() {
            return Ok(earliest);
        }
    } else if let Some(price) = state.last_trade_price {
        return Ok(price);
    }

    Err(EngineError::MissingMarketData(asset_id))
}

fn lookup_tx_fx(
    tx: &Transaction,
    asset_ccy: Currency,
    base_currency: Currency,
    daily_fx: &HistoricalFxRates,
    date: NaiveDate,
) -> Result<Decimal, EngineError> {
    if asset_ccy == base_currency {
        return Ok(Decimal::ONE);
    }
    if let Some(historical) = tx.fx_rate() {
        return Ok(historical);
    }
    daily_fx
        .rate_on_or_before(asset_ccy, base_currency, date)
        .ok_or(EngineError::MissingFxRate {
            from: asset_ccy,
            to: base_currency,
        })
}

fn lookup_valuation_fx(
    asset_ccy: Currency,
    base_currency: Currency,
    daily_fx: &HistoricalFxRates,
    date: NaiveDate,
) -> Result<Decimal, EngineError> {
    daily_fx
        .rate_on_or_before(asset_ccy, base_currency, date)
        .ok_or(EngineError::MissingFxRate {
            from: asset_ccy,
            to: base_currency,
        })
}

/// Replays transaction history day-by-day against daily historical prices and FX rates,
/// returning an equity curve in `base_currency` along with TWR, XIRR, and Max Drawdown.
pub fn compute_performance(
    base_currency: Currency,
    transactions: &[Transaction],
    assets: &HashMap<AssetId, Asset>,
    daily_prices: &HashMap<AssetId, BTreeMap<NaiveDate, Decimal>>,
    daily_fx: &HistoricalFxRates,
    range: PerformanceRange,
    end_date: NaiveDate,
) -> Result<PortfolioPerformance, EngineError> {
    if transactions.is_empty() {
        return Ok(PortfolioPerformance {
            base_currency,
            range,
            start_date: None,
            end_date,
            twr_pct: None,
            xirr_pct: None,
            max_drawdown_pct: None,
            series: Vec::new(),
        });
    }

    for tx in transactions {
        if !assets.contains_key(&tx.asset_id()) {
            return Err(EngineError::MissingAsset(tx.asset_id()));
        }
    }

    let mut sorted: Vec<&Transaction> = transactions.iter().collect();
    sorted.sort_by_key(|tx| tx.ordering_key());

    let first_tx_date = sorted[0].date();
    let last_tx_date = sorted[sorted.len() - 1].date();
    let effective_end = end_date.max(last_tx_date);
    let window_start = range.start_date(first_tx_date, effective_end);

    let mut states: HashMap<AssetId, AssetReplayState> = HashMap::new();
    let mut tx_idx = 0;

    let mut twr_factor = Decimal::ONE;
    let mut peak_factor = Decimal::ONE;
    let mut max_drawdown = Decimal::ZERO;
    let mut v_prev = Decimal::ZERO;

    let mut xirr_flows: Vec<(NaiveDate, Decimal)> = Vec::new();
    let mut series: Vec<PerformancePoint> = Vec::new();

    let mut day = first_tx_date;
    while day <= effective_end {
        let mut has_tx_today = false;
        let mut buys_d = Decimal::ZERO;
        let mut sells_d = Decimal::ZERO;
        let mut net_divs_d = Decimal::ZERO;

        while tx_idx < sorted.len() && sorted[tx_idx].date() == day {
            has_tx_today = true;
            let tx = sorted[tx_idx];
            tx_idx += 1;

            let asset_id = tx.asset_id();
            let asset_ccy = assets[&asset_id].currency();
            let state = states.entry(asset_id).or_default();

            match *tx.transaction_type() {
                TransactionType::Buy {
                    quantity: buy_qty,
                    price,
                    fee,
                } => {
                    let fx = lookup_tx_fx(tx, asset_ccy, base_currency, daily_fx, day)?;
                    let total_cost = price * buy_qty + fee;
                    state.cost_basis += total_cost;
                    state.base_cost_basis += total_cost * fx;
                    state.quantity += buy_qty;
                    state.last_trade_price = Some(price);
                    buys_d += total_cost * fx;
                }
                TransactionType::Sell {
                    quantity: sell_qty,
                    price,
                    fee,
                } => {
                    if sell_qty > state.quantity {
                        return Err(EngineError::OversoldAsset {
                            asset_id,
                            held: state.quantity,
                            attempted: sell_qty,
                        });
                    }
                    let fx = lookup_tx_fx(tx, asset_ccy, base_currency, daily_fx, day)?;
                    let proceeds = price * sell_qty - fee;
                    let (cost_of_sold, base_cost_of_sold) = if sell_qty == state.quantity {
                        (state.cost_basis, state.base_cost_basis)
                    } else {
                        (
                            (state.cost_basis * sell_qty) / state.quantity,
                            (state.base_cost_basis * sell_qty) / state.quantity,
                        )
                    };
                    state.realized_pnl += proceeds - cost_of_sold;
                    state.cost_basis -= cost_of_sold;
                    state.base_realized_pnl += proceeds * fx - base_cost_of_sold;
                    state.base_cost_basis -= base_cost_of_sold;
                    state.quantity -= sell_qty;
                    state.last_trade_price = Some(price);
                    sells_d += proceeds * fx;
                }
                TransactionType::Dividend { amount, tax } => {
                    let fx = lookup_tx_fx(tx, asset_ccy, base_currency, daily_fx, day)?;
                    state.gross_dividends += amount;
                    state.dividend_tax += tax;
                    state.base_gross_dividends += amount * fx;
                    state.base_dividend_tax += tax * fx;
                    net_divs_d += (amount - tax) * fx;
                }
                TransactionType::Split { ratio } => {
                    state.quantity *= ratio;
                    if let Some(lp) = state.last_trade_price {
                        state.last_trade_price = Some(lp / ratio);
                    }
                }
            }
        }

        if day >= window_start {
            let mut market_value = Decimal::ZERO;
            let mut cost_basis = Decimal::ZERO;
            let mut realized_pnl = Decimal::ZERO;
            let mut net_dividends = Decimal::ZERO;

            for (&asset_id, state) in &states {
                realized_pnl += state.base_realized_pnl;
                net_dividends += state.base_gross_dividends - state.base_dividend_tax;

                if state.quantity > Decimal::ZERO {
                    let price = lookup_price(asset_id, state, daily_prices, day)?;
                    let fx = lookup_valuation_fx(
                        assets[&asset_id].currency(),
                        base_currency,
                        daily_fx,
                        day,
                    )?;
                    market_value += state.quantity * price * fx;
                    cost_basis += state.base_cost_basis;
                }
            }

            let unrealized_pnl = market_value - cost_basis;
            let total_return = realized_pnl + unrealized_pnl + net_dividends;

            let is_subwindow_anchor = day == window_start && window_start > first_tx_date;
            if is_subwindow_anchor {
                if market_value > Decimal::ZERO {
                    xirr_flows.push((day, -market_value));
                }
            } else {
                let net_flow = sells_d + net_divs_d - buys_d;
                if !net_flow.is_zero() {
                    xirr_flows.push((day, net_flow));
                }

                let capital_start = v_prev + buys_d;
                if capital_start > Decimal::ZERO {
                    let value_end = market_value + sells_d + net_divs_d;
                    twr_factor *= value_end / capital_start;
                }
            }

            v_prev = market_value;

            if twr_factor > peak_factor {
                peak_factor = twr_factor;
            }
            if peak_factor > Decimal::ZERO {
                let dd = (twr_factor - peak_factor) / peak_factor;
                if dd < max_drawdown {
                    max_drawdown = dd;
                }
            }

            if day == window_start || day == effective_end || has_tx_today || is_weekday(day) {
                let twr_pct = ((twr_factor - Decimal::ONE) * Decimal::ONE_HUNDRED).round_dp(2);
                series.push(PerformancePoint {
                    date: day,
                    market_value: market_value.round_dp(2),
                    cost_basis: cost_basis.round_dp(2),
                    unrealized_pnl: unrealized_pnl.round_dp(2),
                    realized_pnl: realized_pnl.round_dp(2),
                    net_dividends: net_dividends.round_dp(2),
                    total_return: total_return.round_dp(2),
                    twr_pct,
                });
            }
        }

        let Some(next_day) = day.succ_opt() else {
            break;
        };
        day = next_day;
    }

    if v_prev > Decimal::ZERO {
        xirr_flows.push((effective_end, v_prev));
    }

    let twr_pct = if series.is_empty() {
        None
    } else {
        Some(((twr_factor - Decimal::ONE) * Decimal::ONE_HUNDRED).round_dp(2))
    };
    let max_drawdown_pct = if series.is_empty() {
        None
    } else {
        Some((max_drawdown * Decimal::ONE_HUNDRED).round_dp(2))
    };
    let xirr_pct = compute_xirr(&xirr_flows);

    Ok(PortfolioPerformance {
        base_currency,
        range,
        start_date: Some(window_start),
        end_date: effective_end,
        twr_pct,
        xirr_pct,
        max_drawdown_pct,
        series,
    })
}

/// Computes annualized Money-Weighted Return (XIRR, in percent) from dated external cashflows.
///
/// Outflows (purchases / initial portfolio value) are negative; inflows (sales / dividends /
/// terminal market value) are positive. Returns `None` when the span is under 1 day, cashflows
/// do not change sign, or no finite annualized rate in `(-99.99%, 100_000%]` solves NPV = 0.
pub fn compute_xirr(cashflows: &[(NaiveDate, Decimal)]) -> Option<Decimal> {
    if cashflows.is_empty() {
        return None;
    }

    let mut by_date: BTreeMap<NaiveDate, Decimal> = BTreeMap::new();
    for &(date, amount) in cashflows {
        *by_date.entry(date).or_insert(Decimal::ZERO) += amount;
    }

    let flows: Vec<(NaiveDate, f64)> = by_date
        .into_iter()
        .filter(|(_, amt)| !amt.is_zero())
        .filter_map(|(d, amt)| amt.to_f64().map(|v| (d, v)))
        .collect();

    if flows.len() < 2 {
        return None;
    }

    let has_neg = flows.iter().any(|(_, v)| *v < 0.0);
    let has_pos = flows.iter().any(|(_, v)| *v > 0.0);
    if !has_neg || !has_pos {
        return None;
    }

    let origin = flows[0].0;
    let last = flows[flows.len() - 1].0;
    let span_days = (last - origin).num_days();
    if span_days < 1 {
        return None;
    }

    let terms: Vec<(f64, f64)> = flows
        .into_iter()
        .map(|(d, v)| ((d - origin).num_days() as f64 / 365.0, v))
        .collect();

    let npv = |r: f64| -> f64 {
        let base = 1.0 + r;
        if base <= 0.0 {
            return f64::NAN;
        }
        terms.iter().map(|(t, cf)| cf * base.powf(-*t)).sum()
    };

    let dnpv = |r: f64| -> f64 {
        let base = 1.0 + r;
        if base <= 0.0 {
            return f64::NAN;
        }
        terms
            .iter()
            .map(|(t, cf)| -*t * cf * base.powf(-*t - 1.0))
            .sum()
    };

    let valid_rate = |r: f64| -> Option<Decimal> {
        if !r.is_finite() || r <= -1.0 || r > 1000.0 {
            return None;
        }
        Decimal::from_f64_retain(r * 100.0).map(|d| d.round_dp(2))
    };

    // 1. Damped Newton-Raphson from a sensible starting guess.
    let mut r = 0.1_f64;
    for _ in 0..100 {
        let f = npv(r);
        let df = dnpv(r);
        if !f.is_finite() || !df.is_finite() || df.abs() < 1e-14 {
            break;
        }
        if f.abs() < 1e-7 {
            return valid_rate(r);
        }
        let mut step = f / df;
        // Clamp step so candidate stays strictly inside domain r > -1.0
        if r - step <= -0.9999 {
            step = (r + 0.9999) * 0.5;
        }
        let next = r - step;
        if (next - r).abs() < 1e-9 && npv(next).abs() < 1e-6 {
            return valid_rate(next);
        }
        r = next;
    }

    // 2. Fallback: bracketed bisection across ordered rate intervals.
    const BRACKETS: &[(f64, f64)] = &[
        (-0.9999, -0.5),
        (-0.5, 0.0),
        (0.0, 0.5),
        (0.5, 2.0),
        (2.0, 10.0),
        (10.0, 100.0),
        (100.0, 1000.0),
    ];

    for &(lo_init, hi_init) in BRACKETS {
        let mut lo = lo_init;
        let mut hi = hi_init;
        let mut f_lo = npv(lo);
        let f_hi = npv(hi);
        if !f_lo.is_finite() || !f_hi.is_finite() {
            continue;
        }
        if f_lo.abs() < 1e-7 {
            return valid_rate(lo);
        }
        if f_hi.abs() < 1e-7 {
            return valid_rate(hi);
        }
        if f_lo * f_hi > 0.0 {
            continue;
        }

        for _ in 0..100 {
            let mid = 0.5 * (lo + hi);
            let f_mid = npv(mid);
            if !f_mid.is_finite() {
                break;
            }
            if f_mid.abs() < 1e-7 || (hi - lo).abs() < 1e-9 {
                return valid_rate(mid);
            }
            if f_lo * f_mid <= 0.0 {
                hi = mid;
            } else {
                lo = mid;
                f_lo = f_mid;
            }
        }
        return valid_rate(0.5 * (lo + hi));
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::asset::{AssetType, Ticker};
    use crate::ids::PortfolioId;
    use rust_decimal::dec;

    fn ymd(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn make_asset(ticker: &str, currency: Currency) -> Asset {
        Asset::new(
            Ticker::new(ticker),
            ticker,
            "NASDAQ",
            currency,
            AssetType::Stock,
        )
    }

    fn asset_map(list: &[Asset]) -> HashMap<AssetId, Asset> {
        list.iter().map(|a| (a.id(), a.clone())).collect()
    }

    fn tx(
        portfolio: PortfolioId,
        asset: AssetId,
        date: NaiveDate,
        kind: TransactionType,
    ) -> Transaction {
        Transaction::new(portfolio, asset, date, kind, None).unwrap()
    }

    #[test]
    fn empty_portfolio_returns_empty_performance() {
        let end = ymd(2025, 6, 1);
        let perf = compute_performance(
            Currency::Usd,
            &[],
            &HashMap::new(),
            &HashMap::new(),
            &HistoricalFxRates::new(),
            PerformanceRange::Year1,
            end,
        )
        .unwrap();

        assert!(perf.series.is_empty());
        assert_eq!(perf.start_date, None);
        assert_eq!(perf.end_date, end);
        assert_eq!(perf.twr_pct, None);
        assert_eq!(perf.xirr_pct, None);
        assert_eq!(perf.max_drawdown_pct, None);
    }

    #[test]
    fn single_buy_over_365_days_matches_exact_twr_xirr_and_drawdown() {
        let pid = PortfolioId::new();
        let aapl = make_asset("AAPL", Currency::Usd);
        let start = ymd(2024, 1, 1);
        let mid = ymd(2024, 7, 1);
        let end = ymd(2024, 12, 31); // 2024 is leap year -> 365 days between Jan 1 and Dec 31

        let txs = [tx(
            pid,
            aapl.id(),
            start,
            TransactionType::buy(dec!(10), dec!(100)).unwrap(),
        )];
        let daily_prices = HashMap::from([(
            aapl.id(),
            BTreeMap::from([(start, dec!(100)), (mid, dec!(80)), (end, dec!(110))]),
        )]);

        let perf = compute_performance(
            Currency::Usd,
            &txs,
            &asset_map(&[aapl]),
            &daily_prices,
            &HistoricalFxRates::new(),
            PerformanceRange::All,
            end,
        )
        .unwrap();

        assert_eq!(perf.start_date, Some(start));
        assert_eq!(perf.end_date, end);
        assert_eq!(perf.twr_pct, Some(dec!(10.00)));
        assert_eq!(perf.xirr_pct, Some(dec!(10.00)));
        assert_eq!(perf.max_drawdown_pct, Some(dec!(-20.00)));

        let last = perf.series.last().unwrap();
        assert_eq!(last.date, end);
        assert_eq!(last.market_value, dec!(1100.00));
        assert_eq!(last.cost_basis, dec!(1000.00));
        assert_eq!(last.unrealized_pnl, dec!(100.00));
        assert_eq!(last.total_return, dec!(100.00));
    }

    #[test]
    fn mid_period_deposit_leaves_twr_invariant_while_shifting_xirr() {
        let pid = PortfolioId::new();
        let msft = make_asset("MSFT", Currency::Usd);
        let d0 = ymd(2024, 1, 1);
        let d1 = ymd(2024, 7, 1);
        let d2 = ymd(2024, 12, 31);

        // Price doubles from 100 -> 200 over first half, then stays flat at 200 in second half.
        // Buy 1 @ 100 on d0, then deposit 100x more (buy 100 @ 200) on d1.
        // TWR only sees the 2x price appreciation (+100.00%), completely unaffected by deposit size!
        // XIRR reflects that most capital was invested at 200 with 0% return, so XIRR << 100%.
        let txs = [
            tx(
                pid,
                msft.id(),
                d0,
                TransactionType::buy(dec!(1), dec!(100)).unwrap(),
            ),
            tx(
                pid,
                msft.id(),
                d1,
                TransactionType::buy(dec!(100), dec!(200)).unwrap(),
            ),
        ];
        let daily_prices = HashMap::from([(
            msft.id(),
            BTreeMap::from([
                (d0, dec!(100)),
                (ymd(2024, 6, 30), dec!(200)),
                (d1, dec!(200)),
                (d2, dec!(200)),
            ]),
        )]);

        let perf = compute_performance(
            Currency::Usd,
            &txs,
            &asset_map(&[msft]),
            &daily_prices,
            &HistoricalFxRates::new(),
            PerformanceRange::All,
            d2,
        )
        .unwrap();

        assert_eq!(perf.twr_pct, Some(dec!(100.00)));
        let xirr = perf.xirr_pct.unwrap();
        assert!(xirr > Decimal::ZERO && xirr < dec!(5.00), "xirr was {xirr}");
    }

    #[test]
    fn full_exit_and_dividends_and_splits_preserve_accurate_twr() {
        let pid = PortfolioId::new();
        let nvda = make_asset("NVDA", Currency::Usd);
        let d1 = ymd(2024, 1, 2);
        let d2 = ymd(2024, 1, 5);
        let d3 = ymd(2024, 1, 10);
        let d4 = ymd(2024, 1, 15);
        let d5 = ymd(2024, 1, 20);

        // d1: Buy 1 @ 100
        // d2: 2:1 split -> 2 shares, unadjusted price on d2 = 55 -> value 110 (+10%)
        // d3: Dividend $11 gross, $1 tax ($10 net); price = 55 -> (110 + 10) / 110 = 1.090909.. (+20% cumulative!)
        // d4: Sell all 2 @ 60 -> proceeds $120; cumulative factor = 1.2 * (120 / 110) = 1.3090909.. (+30.91%)
        // d5: Cash idle (0 held) -> TWR stays +30.91%, no false -100% drawdown!
        let txs = [
            tx(
                pid,
                nvda.id(),
                d1,
                TransactionType::buy(dec!(1), dec!(100)).unwrap(),
            ),
            tx(pid, nvda.id(), d2, TransactionType::split(dec!(2)).unwrap()),
            tx(
                pid,
                nvda.id(),
                d3,
                TransactionType::dividend(dec!(11), dec!(1)).unwrap(),
            ),
            tx(
                pid,
                nvda.id(),
                d4,
                TransactionType::sell(dec!(2), dec!(60)).unwrap(),
            ),
        ];
        let daily_prices = HashMap::from([(
            nvda.id(),
            BTreeMap::from([
                (d1, dec!(100)),
                (d2, dec!(55)),
                (d3, dec!(55)),
                (d4, dec!(60)),
                (d5, dec!(65)),
            ]),
        )]);

        let perf = compute_performance(
            Currency::Usd,
            &txs,
            &asset_map(&[nvda]),
            &daily_prices,
            &HistoricalFxRates::new(),
            PerformanceRange::All,
            d5,
        )
        .unwrap();

        assert_eq!(perf.twr_pct, Some(dec!(30.91)));
        assert_eq!(perf.max_drawdown_pct, Some(dec!(0.00)));
        let last = perf.series.last().unwrap();
        assert_eq!(last.market_value, dec!(0.00));
        assert_eq!(last.realized_pnl, dec!(20.00));
        assert_eq!(last.net_dividends, dec!(10.00));
        assert_eq!(last.total_return, dec!(30.00));
    }

    #[test]
    fn multi_currency_daily_fx_captures_fx_appreciation() {
        let pid = PortfolioId::new();
        let vwce = make_asset("VWCE", Currency::Eur);
        let d1 = ymd(2024, 3, 1);
        let d2 = ymd(2024, 3, 10);

        // Buy 10 @ EUR 100 when EUR/USD = 1.10 -> USD 1100
        // On d2: price stays EUR 100, EUR/USD rises to 1.21 -> USD 1210 (+10.00% FX gain!)
        let txs = [tx(
            pid,
            vwce.id(),
            d1,
            TransactionType::buy(dec!(10), dec!(100)).unwrap(),
        )
        .with_fx_rate(dec!(1.10))
        .unwrap()];
        let daily_prices = HashMap::from([(
            vwce.id(),
            BTreeMap::from([(d1, dec!(100)), (d2, dec!(100))]),
        )]);
        let fx = HistoricalFxRates::new().with_series(
            Currency::Eur,
            Currency::Usd,
            BTreeMap::from([(d1, dec!(1.10)), (d2, dec!(1.21))]),
        );

        let perf = compute_performance(
            Currency::Usd,
            &txs,
            &asset_map(&[vwce]),
            &daily_prices,
            &fx,
            PerformanceRange::All,
            d2,
        )
        .unwrap();

        assert_eq!(perf.twr_pct, Some(dec!(10.00)));
        let last = perf.series.last().unwrap();
        assert_eq!(last.market_value, dec!(1210.00));
        assert_eq!(last.cost_basis, dec!(1100.00));
        assert_eq!(last.unrealized_pnl, dec!(110.00));
    }

    #[test]
    fn subwindow_range_anchors_twr_at_zero_and_measures_window_only() {
        let pid = PortfolioId::new();
        let aapl = make_asset("AAPL", Currency::Usd);
        let d_start = ymd(2024, 1, 1);
        let d_window = ymd(2024, 12, 1);
        let d_end = ymd(2024, 12, 31); // 30 days after Dec 1 -> Month1 starts Dec 1

        // Price doubled from 100 -> 200 before Dec 1, then rose 200 -> 220 (+10%) during Dec.
        let txs = [tx(
            pid,
            aapl.id(),
            d_start,
            TransactionType::buy(dec!(10), dec!(100)).unwrap(),
        )];
        let daily_prices = HashMap::from([(
            aapl.id(),
            BTreeMap::from([
                (d_start, dec!(100)),
                (d_window, dec!(200)),
                (d_end, dec!(220)),
            ]),
        )]);

        let perf = compute_performance(
            Currency::Usd,
            &txs,
            &asset_map(&[aapl]),
            &daily_prices,
            &HistoricalFxRates::new(),
            PerformanceRange::Month1,
            d_end,
        )
        .unwrap();

        assert_eq!(perf.start_date, Some(d_window));
        assert_eq!(perf.series.first().unwrap().twr_pct, dec!(0.00));
        assert_eq!(perf.twr_pct, Some(dec!(10.00)));
        // Cost basis remains historical ($1000) while window market value goes $2000 -> $2200
        assert_eq!(perf.series.last().unwrap().cost_basis, dec!(1000.00));
        assert_eq!(perf.series.last().unwrap().market_value, dec!(2200.00));
    }

    #[test]
    fn compute_xirr_handles_negative_returns_and_invalid_inputs() {
        let d0 = ymd(2024, 1, 1);
        let d1 = ymd(2024, 12, 31);
        assert_eq!(
            compute_xirr(&[(d0, dec!(-1000)), (d1, dec!(800))]),
            Some(dec!(-20.00))
        );
        // Same sign only -> None
        assert_eq!(compute_xirr(&[(d0, dec!(-100)), (d1, dec!(-50))]), None);
        // Zero day span -> None
        assert_eq!(compute_xirr(&[(d0, dec!(-100)), (d0, dec!(110))]), None);
    }
}
