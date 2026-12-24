use std::collections::{BTreeMap, HashMap};

use chrono::{Datelike, NaiveDate, Weekday};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use crate::domain::asset::{Asset, Currency};
use crate::domain::performance::{PerformancePoint, PerformanceRange, PortfolioPerformance};
use crate::domain::transaction::{Transaction, TransactionType::*};
use crate::engine::errors::EngineError::{self, *};
use crate::ids::AssetId;
use crate::market_data::HistoricalFxRates;

const Z: Decimal = Decimal::ZERO;

#[derive(Default)]
struct AssetReplay {
    qty: Decimal,
    cost: Decimal,
    base_cost: Decimal,
    base_realized: Decimal,
    base_divs: Decimal,
    base_tax: Decimal,
    last_px: Option<Decimal>,
}

fn lookup_px(
    aid: AssetId,
    st: &AssetReplay,
    prices: &HashMap<AssetId, BTreeMap<NaiveDate, Decimal>>,
    d: NaiveDate,
) -> Result<Decimal, EngineError> {
    if let Some(s) = prices.get(&aid) {
        if let Some((_, &p)) = s.range(..=d).next_back() {
            return Ok(p);
        }
        if let Some(p) = st.last_px {
            return Ok(p);
        }
        if let Some(&p) = s.values().next() {
            return Ok(p);
        }
    } else if let Some(p) = st.last_px {
        return Ok(p);
    }
    Err(MissingMarketData(aid))
}

fn tx_fx(
    tx: &Transaction,
    from: Currency,
    base: Currency,
    fx: &HistoricalFxRates,
    d: NaiveDate,
) -> Result<Decimal, EngineError> {
    if from == base {
        return Ok(Decimal::ONE);
    }
    if let Some(h) = tx.fx_rate() {
        return Ok(h);
    }
    fx.rate_on_or_before(from, base, d)
        .ok_or(MissingFxRate { from, to: base })
}

/// Replays transaction history day-by-day against daily prices and FX rates.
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
            return Err(MissingAsset(tx.asset_id()));
        }
    }
    let mut sorted: Vec<_> = transactions.iter().collect();
    sorted.sort_by_key(|tx| tx.ordering_key());

    let (first_d, last_d) = (sorted[0].date(), sorted[sorted.len() - 1].date());
    let (eff_end, win_start) = (
        end_date.max(last_d),
        range.start_date(first_d, end_date.max(last_d)),
    );
    let (mut states, mut ti): (HashMap<AssetId, AssetReplay>, usize) = (HashMap::new(), 0);
    let (mut twr, mut peak, mut max_dd, mut v_prev) = (Decimal::ONE, Decimal::ONE, Z, Z);
    let (mut xirr_f, mut series) = (Vec::new(), Vec::new());

    let mut day = first_d;
    while day <= eff_end {
        let (mut has_tx, mut buys_d, mut sells_d, mut ndivs_d) = (false, Z, Z, Z);
        while ti < sorted.len() && sorted[ti].date() == day {
            has_tx = true;
            let tx = sorted[ti];
            ti += 1;
            let (aid, ccy) = (tx.asset_id(), assets[&tx.asset_id()].currency());
            let st = states.entry(aid).or_default();
            match *tx.transaction_type() {
                Buy {
                    quantity: q,
                    price: p,
                    fee,
                } => {
                    let (fx, tot) = (tx_fx(tx, ccy, base_currency, daily_fx, day)?, p * q + fee);
                    st.cost += tot;
                    st.base_cost += tot * fx;
                    st.qty += q;
                    st.last_px = Some(p);
                    buys_d += tot * fx;
                }
                Sell {
                    quantity: sq,
                    price: p,
                    fee,
                } => {
                    if sq > st.qty {
                        return Err(OversoldAsset {
                            asset_id: aid,
                            held: st.qty,
                            attempted: sq,
                        });
                    }
                    let (fx, proc) = (tx_fx(tx, ccy, base_currency, daily_fx, day)?, p * sq - fee);
                    let (cs, bcs) = if sq == st.qty {
                        (st.cost, st.base_cost)
                    } else {
                        ((st.cost * sq) / st.qty, (st.base_cost * sq) / st.qty)
                    };
                    st.cost -= cs;
                    st.base_realized += proc * fx - bcs;
                    st.base_cost -= bcs;
                    st.qty -= sq;
                    st.last_px = Some(p);
                    sells_d += proc * fx;
                }
                Dividend { amount, tax } => {
                    let fx = tx_fx(tx, ccy, base_currency, daily_fx, day)?;
                    st.base_divs += amount * fx;
                    st.base_tax += tax * fx;
                    ndivs_d += (amount - tax) * fx;
                }
                Split { ratio } => {
                    st.qty *= ratio;
                    st.last_px = st.last_px.map(|lp| lp / ratio);
                }
            }
        }

        if day >= win_start {
            let (mut mv, mut cb, mut rpnl, mut ndiv) = (Z, Z, Z, Z);
            for (&aid, st) in &states {
                rpnl += st.base_realized;
                ndiv += st.base_divs - st.base_tax;
                if st.qty > Z {
                    let (px, ccy) = (
                        lookup_px(aid, st, daily_prices, day)?,
                        assets[&aid].currency(),
                    );
                    let fx = daily_fx.rate_on_or_before(ccy, base_currency, day).ok_or(
                        MissingFxRate {
                            from: ccy,
                            to: base_currency,
                        },
                    )?;
                    mv += st.qty * px * fx;
                    cb += st.base_cost;
                }
            }
            let (upnl, tret) = (mv - cb, rpnl + (mv - cb) + ndiv);
            if day == win_start && win_start > first_d {
                if mv > Z {
                    xirr_f.push((day, -mv));
                }
            } else {
                let (nf, cap) = (sells_d + ndivs_d - buys_d, v_prev + buys_d);
                if !nf.is_zero() {
                    xirr_f.push((day, nf));
                }
                if cap > Z {
                    twr *= (mv + sells_d + ndivs_d) / cap;
                }
            }
            v_prev = mv;
            peak = peak.max(twr);
            if peak > Z {
                max_dd = max_dd.min((twr - peak) / peak);
            }
            if day == win_start
                || day == eff_end
                || has_tx
                || !matches!(day.weekday(), Weekday::Sat | Weekday::Sun)
            {
                series.push(PerformancePoint {
                    date: day,
                    market_value: mv.round_dp(2),
                    cost_basis: cb.round_dp(2),
                    unrealized_pnl: upnl.round_dp(2),
                    realized_pnl: rpnl.round_dp(2),
                    net_dividends: ndiv.round_dp(2),
                    total_return: tret.round_dp(2),
                    twr_pct: ((twr - Decimal::ONE) * Decimal::ONE_HUNDRED).round_dp(2),
                });
            }
        }
        let Some(nd) = day.succ_opt() else { break };
        day = nd;
    }

    if v_prev > Z {
        xirr_f.push((eff_end, v_prev));
    }
    let (twr_pct, max_dd_pct) = if series.is_empty() {
        (None, None)
    } else {
        (
            Some(((twr - Decimal::ONE) * Decimal::ONE_HUNDRED).round_dp(2)),
            Some((max_dd * Decimal::ONE_HUNDRED).round_dp(2)),
        )
    };
    Ok(PortfolioPerformance {
        base_currency,
        range,
        start_date: Some(win_start),
        end_date: eff_end,
        twr_pct,
        xirr_pct: compute_xirr(&xirr_f),
        max_drawdown_pct: max_dd_pct,
        series,
    })
}

/// Computes annualized Money-Weighted Return (XIRR, in percent) from dated external cashflows.
pub fn compute_xirr(cashflows: &[(NaiveDate, Decimal)]) -> Option<Decimal> {
    if cashflows.is_empty() {
        return None;
    }
    let mut by_d: BTreeMap<NaiveDate, Decimal> = BTreeMap::new();
    for &(d, a) in cashflows {
        *by_d.entry(d).or_insert(Z) += a;
    }
    let flows: Vec<_> = by_d
        .into_iter()
        .filter(|(_, a)| !a.is_zero())
        .filter_map(|(d, a)| a.to_f64().map(|v| (d, v)))
        .collect();
    if flows.len() < 2
        || !flows.iter().any(|(_, v)| *v < 0.0)
        || !flows.iter().any(|(_, v)| *v > 0.0)
    {
        return None;
    }
    let origin = flows[0].0;
    if (flows[flows.len() - 1].0 - origin).num_days() < 1 {
        return None;
    }
    let terms: Vec<_> = flows
        .into_iter()
        .map(|(d, v)| ((d - origin).num_days() as f64 / 365.0, v))
        .collect();

    let eval = |r: f64, deriv: bool| -> f64 {
        let b = 1.0 + r;
        if b <= 0.0 {
            return f64::NAN;
        }
        if deriv {
            terms
                .iter()
                .map(|(t, cf)| -*t * cf * b.powf(-*t - 1.0))
                .sum()
        } else {
            terms.iter().map(|(t, cf)| cf * b.powf(-*t)).sum()
        }
    };
    let valid = |r: f64| {
        (r.is_finite() && r > -1.0 && r <= 1000.0)
            .then(|| Decimal::from_f64_retain(r * 100.0))
            .flatten()
            .map(|d| d.round_dp(2))
    };

    let mut r = 0.1_f64;
    for _ in 0..100 {
        let (f, df) = (eval(r, false), eval(r, true));
        if !f.is_finite() || !df.is_finite() || df.abs() < 1e-14 {
            break;
        }
        if f.abs() < 1e-7 {
            return valid(r);
        }
        let mut st = f / df;
        if r - st <= -0.9999 {
            st = (r + 0.9999) * 0.5;
        }
        let next = r - st;
        if (next - r).abs() < 1e-9 && eval(next, false).abs() < 1e-6 {
            return valid(next);
        }
        r = next;
    }

    for &(li, hi_i) in &[
        (-0.9999, -0.5),
        (-0.5, 0.0),
        (0.0, 0.5),
        (0.5, 2.0),
        (2.0, 10.0),
        (10.0, 100.0),
        (100.0, 1000.0),
    ] {
        let (mut lo, mut hi) = (li, hi_i);
        let (mut flo, fhi) = (eval(lo, false), eval(hi, false));
        if !flo.is_finite() || !fhi.is_finite() {
            continue;
        }
        if flo.abs() < 1e-7 {
            return valid(lo);
        }
        if fhi.abs() < 1e-7 {
            return valid(hi);
        }
        if flo * fhi > 0.0 {
            continue;
        }
        for _ in 0..100 {
            let (mid, fm) = (0.5 * (lo + hi), eval(0.5 * (lo + hi), false));
            if !fm.is_finite() {
                break;
            }
            if fm.abs() < 1e-7 || (hi - lo).abs() < 1e-9 {
                return valid(mid);
            }
            if flo * fm <= 0.0 {
                hi = mid;
            } else {
                lo = mid;
                flo = fm;
            }
        }
        return valid(0.5 * (lo + hi));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::transaction::TransactionType as TT;
    use crate::engine::test_fixtures::{asset_ccy, ymd};
    use crate::ids::PortfolioId;
    use rust_decimal::dec;

    fn am1(a: &Asset) -> HashMap<AssetId, Asset> {
        HashMap::from([(a.id(), a.clone())])
    }
    fn tx(
        p: PortfolioId,
        a: AssetId,
        d: NaiveDate,
        k: crate::domain::transaction::TransactionType,
    ) -> Transaction {
        Transaction::new(p, a, d, k, None).unwrap()
    }

    #[test]
    fn empty_portfolio_returns_empty_performance() {
        let end = ymd(2025, 6, 1);
        let p = compute_performance(
            Currency::Usd,
            &[],
            &HashMap::new(),
            &HashMap::new(),
            &HistoricalFxRates::new(),
            PerformanceRange::Year1,
            end,
        )
        .unwrap();
        assert!(
            p.series.is_empty()
                && p.start_date.is_none()
                && p.end_date == end
                && p.twr_pct.is_none()
                && p.xirr_pct.is_none()
                && p.max_drawdown_pct.is_none()
        );
    }

    #[test]
    fn single_buy_over_365_days_matches_exact_twr_xirr_and_drawdown() {
        let (pid, aapl, d0, d1, d2) = (
            PortfolioId::new(),
            asset_ccy("AAPL", Currency::Usd),
            ymd(2024, 1, 1),
            ymd(2024, 7, 1),
            ymd(2024, 12, 31),
        );
        let p = compute_performance(
            Currency::Usd,
            &[tx(
                pid,
                aapl.id(),
                d0,
                TT::buy(dec!(10), dec!(100)).unwrap(),
            )],
            &am1(&aapl),
            &HashMap::from([(
                aapl.id(),
                BTreeMap::from([(d0, dec!(100)), (d1, dec!(80)), (d2, dec!(110))]),
            )]),
            &HistoricalFxRates::new(),
            PerformanceRange::All,
            d2,
        )
        .unwrap();
        let last = p.series.last().unwrap();
        assert!(
            (
                p.start_date,
                p.end_date,
                p.twr_pct,
                p.xirr_pct,
                p.max_drawdown_pct
            ) == (
                Some(d0),
                d2,
                Some(dec!(10.00)),
                Some(dec!(10.00)),
                Some(dec!(-20.00))
            )
        );
        assert!(
            (
                last.date,
                last.market_value,
                last.cost_basis,
                last.unrealized_pnl,
                last.total_return
            ) == (d2, dec!(1100.00), dec!(1000.00), dec!(100.00), dec!(100.00))
        );
    }

    #[test]
    fn mid_period_deposit_leaves_twr_invariant_while_shifting_xirr() {
        let (pid, msft, d0, d1, d2) = (
            PortfolioId::new(),
            asset_ccy("MSFT", Currency::Usd),
            ymd(2024, 1, 1),
            ymd(2024, 7, 1),
            ymd(2024, 12, 31),
        );
        let txs = [
            tx(pid, msft.id(), d0, TT::buy(dec!(1), dec!(100)).unwrap()),
            tx(pid, msft.id(), d1, TT::buy(dec!(100), dec!(200)).unwrap()),
        ];
        let p = compute_performance(
            Currency::Usd,
            &txs,
            &am1(&msft),
            &HashMap::from([(
                msft.id(),
                BTreeMap::from([
                    (d0, dec!(100)),
                    (ymd(2024, 6, 30), dec!(200)),
                    (d1, dec!(200)),
                    (d2, dec!(200)),
                ]),
            )]),
            &HistoricalFxRates::new(),
            PerformanceRange::All,
            d2,
        )
        .unwrap();
        let xr = p.xirr_pct.unwrap();
        assert!(p.twr_pct == Some(dec!(100.00)) && xr > Z && xr < dec!(5.00));
    }

    #[test]
    fn full_exit_and_dividends_and_splits_preserve_accurate_twr() {
        let (pid, nvda, (d1, d2, d3, d4, d5)) = (
            PortfolioId::new(),
            asset_ccy("NVDA", Currency::Usd),
            (
                ymd(2024, 1, 2),
                ymd(2024, 1, 5),
                ymd(2024, 1, 10),
                ymd(2024, 1, 15),
                ymd(2024, 1, 20),
            ),
        );
        let txs = [
            tx(pid, nvda.id(), d1, TT::buy(dec!(1), dec!(100)).unwrap()),
            tx(pid, nvda.id(), d2, TT::split(dec!(2)).unwrap()),
            tx(pid, nvda.id(), d3, TT::dividend(dec!(11), dec!(1)).unwrap()),
            tx(pid, nvda.id(), d4, TT::sell(dec!(2), dec!(60)).unwrap()),
        ];
        let p = compute_performance(
            Currency::Usd,
            &txs,
            &am1(&nvda),
            &HashMap::from([(
                nvda.id(),
                BTreeMap::from([
                    (d1, dec!(100)),
                    (d2, dec!(55)),
                    (d3, dec!(55)),
                    (d4, dec!(60)),
                    (d5, dec!(65)),
                ]),
            )]),
            &HistoricalFxRates::new(),
            PerformanceRange::All,
            d5,
        )
        .unwrap();
        let last = p.series.last().unwrap();
        assert!(
            (
                p.twr_pct,
                p.max_drawdown_pct,
                last.market_value,
                last.realized_pnl,
                last.net_dividends,
                last.total_return
            ) == (
                Some(dec!(30.91)),
                Some(dec!(0.00)),
                dec!(0.00),
                dec!(20.00),
                dec!(10.00),
                dec!(30.00)
            )
        );
    }

    #[test]
    fn multi_currency_daily_fx_captures_fx_appreciation() {
        let (pid, vwce, d1, d2) = (
            PortfolioId::new(),
            asset_ccy("VWCE", Currency::Eur),
            ymd(2024, 3, 1),
            ymd(2024, 3, 10),
        );
        let fx = HistoricalFxRates::new().with_series(
            Currency::Eur,
            Currency::Usd,
            BTreeMap::from([(d1, dec!(1.10)), (d2, dec!(1.21))]),
        );
        let p = compute_performance(
            Currency::Usd,
            &[
                tx(pid, vwce.id(), d1, TT::buy(dec!(10), dec!(100)).unwrap())
                    .with_fx_rate(dec!(1.10))
                    .unwrap(),
            ],
            &am1(&vwce),
            &HashMap::from([(
                vwce.id(),
                BTreeMap::from([(d1, dec!(100)), (d2, dec!(100))]),
            )]),
            &fx,
            PerformanceRange::All,
            d2,
        )
        .unwrap();
        let last = p.series.last().unwrap();
        assert!(
            (
                p.twr_pct,
                last.market_value,
                last.cost_basis,
                last.unrealized_pnl
            ) == (
                Some(dec!(10.00)),
                dec!(1210.00),
                dec!(1100.00),
                dec!(110.00)
            )
        );
    }

    #[test]
    fn subwindow_range_anchors_twr_at_zero_and_measures_window_only() {
        let (pid, aapl, ds, dw, de) = (
            PortfolioId::new(),
            asset_ccy("AAPL", Currency::Usd),
            ymd(2024, 1, 1),
            ymd(2024, 12, 1),
            ymd(2024, 12, 31),
        );
        let p = compute_performance(
            Currency::Usd,
            &[tx(
                pid,
                aapl.id(),
                ds,
                TT::buy(dec!(10), dec!(100)).unwrap(),
            )],
            &am1(&aapl),
            &HashMap::from([(
                aapl.id(),
                BTreeMap::from([(ds, dec!(100)), (dw, dec!(200)), (de, dec!(220))]),
            )]),
            &HistoricalFxRates::new(),
            PerformanceRange::Month1,
            de,
        )
        .unwrap();
        let last = p.series.last().unwrap();
        assert!(
            (
                p.start_date,
                p.series[0].twr_pct,
                p.twr_pct,
                last.cost_basis,
                last.market_value
            ) == (
                Some(dw),
                dec!(0.00),
                Some(dec!(10.00)),
                dec!(1000.00),
                dec!(2200.00)
            )
        );
    }

    #[test]
    fn compute_xirr_handles_negative_returns_and_invalid_inputs() {
        let (d0, d1) = (ymd(2024, 1, 1), ymd(2024, 12, 31));
        assert_eq!(
            compute_xirr(&[(d0, dec!(-1000)), (d1, dec!(800))]),
            Some(dec!(-20.00))
        );
        assert_eq!(compute_xirr(&[(d0, dec!(-100)), (d1, dec!(-50))]), None);
        assert_eq!(compute_xirr(&[(d0, dec!(-100)), (d0, dec!(110))]), None);
    }
}
