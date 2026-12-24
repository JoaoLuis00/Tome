use std::collections::HashMap;

use chrono::Utc;
use rust_decimal::Decimal;

use crate::domain::asset::{Asset, Currency};
use crate::domain::position::{Position, PositionValuation};
use crate::domain::snapshot::PortfolioSnapshot;
use crate::domain::transaction::{Transaction, TransactionType::*};
use crate::engine::errors::EngineError::{self, *};
use crate::ids::AssetId;
use crate::market_data::{FxRates, MarketData};

const Z: Decimal = Decimal::ZERO;

struct ReplayedAsset {
    position: Position,
    base_cost: Decimal,
    base_realized: Decimal,
    base_divs: Decimal,
    base_tax: Decimal,
}

/// Replays a transaction log into per-asset positions in each asset's native currency.
pub fn build_holdings(
    transactions: &[Transaction],
) -> Result<HashMap<AssetId, Position>, EngineError> {
    let mut by_a: HashMap<AssetId, Vec<&Transaction>> = HashMap::new();
    for tx in transactions {
        by_a.entry(tx.asset_id()).or_default().push(tx);
    }
    by_a.into_iter()
        .map(|(aid, mut txs)| {
            txs.sort_by_key(|tx| tx.ordering_key());
            replay_asset(aid, &txs, |_| Ok(Decimal::ONE)).map(|r| (aid, r.position))
        })
        .collect()
}

fn replay_asset<F: FnMut(&Transaction) -> Result<Decimal, EngineError>>(
    aid: AssetId,
    txs: &[&Transaction],
    mut tx_fx: F,
) -> Result<ReplayedAsset, EngineError> {
    let (mut qty, mut cb, mut rpnl, mut divs, mut tax) = (Z, Z, Z, Z, Z);
    let (mut bcb, mut brpnl, mut bdivs, mut btax) = (Z, Z, Z, Z);
    for tx in txs {
        match *tx.transaction_type() {
            Buy {
                quantity: q,
                price: p,
                fee,
            } => {
                let (fx, tot) = (tx_fx(tx)?, p * q + fee);
                cb += tot;
                bcb += tot * fx;
                qty += q;
            }
            Sell {
                quantity: sq,
                price: p,
                fee,
            } => {
                if sq > qty {
                    return Err(OversoldAsset {
                        asset_id: aid,
                        held: qty,
                        attempted: sq,
                    });
                }
                let (fx, proc) = (tx_fx(tx)?, p * sq - fee);
                let (cs, bcs) = if sq == qty {
                    (cb, bcb)
                } else {
                    ((cb * sq) / qty, (bcb * sq) / qty)
                };
                rpnl += proc - cs;
                cb -= cs;
                brpnl += proc * fx - bcs;
                bcb -= bcs;
                qty -= sq;
            }
            Dividend { amount, tax: t } => {
                let fx = tx_fx(tx)?;
                divs += amount;
                tax += t;
                bdivs += amount * fx;
                btax += t * fx;
            }
            Split { ratio } => qty *= ratio,
        }
    }
    Ok(ReplayedAsset {
        position: Position::new(aid, qty, cb, rpnl, divs, tax),
        base_cost: bcb,
        base_realized: brpnl,
        base_divs: bdivs,
        base_tax: btax,
    })
}

/// Values a transaction history against current market quotes and FX rates.
pub fn generate_snapshot(
    base_currency: Currency,
    transactions: &[Transaction],
    assets: &HashMap<AssetId, Asset>,
    market_data: &HashMap<AssetId, MarketData>,
    fx_rates: &FxRates,
) -> Result<PortfolioSnapshot, EngineError> {
    let mut by_a: HashMap<AssetId, Vec<&Transaction>> = HashMap::new();
    for tx in transactions {
        by_a.entry(tx.asset_id()).or_default().push(tx);
    }
    let (mut t_rpnl, mut t_divs, mut t_tax, mut pos) = (Z, Z, Z, Vec::new());

    for (aid, mut txs) in by_a {
        txs.sort_by_key(|tx| tx.ordering_key());
        let acy = assets.get(&aid).ok_or(MissingAsset(aid))?.currency();
        let fx_l = || {
            fx_rates.rate(acy, base_currency).ok_or(MissingFxRate {
                from: acy,
                to: base_currency,
            })
        };
        let rep = replay_asset(aid, &txs, |tx| {
            if acy == base_currency {
                Ok(Decimal::ONE)
            } else if let Some(h) = tx.fx_rate() {
                Ok(h)
            } else {
                fx_l()
            }
        })?;
        t_rpnl += rep.base_realized;
        t_divs += rep.base_divs;
        t_tax += rep.base_tax;
        if rep.position.is_open() {
            let px = market_data
                .get(&aid)
                .map(|m| m.price)
                .ok_or(MissingMarketData(aid))?;
            pos.push(PositionValuation::new(
                rep.position,
                acy,
                px,
                base_currency,
                fx_l()?,
                rep.base_cost,
                rep.base_realized,
                rep.base_divs,
                rep.base_tax,
            ));
        }
    }
    pos.sort_by_key(|v| v.position().asset_id());
    let (cb, mv, upnl) = (
        pos.iter().map(|p| p.base_cost_basis()).sum(),
        pos.iter().map(|p| p.base_market_value()).sum(),
        pos.iter().map(|p| p.base_unrealized_pnl()).sum(),
    );
    Ok(PortfolioSnapshot::new(
        Utc::now(),
        base_currency,
        pos,
        cb,
        mv,
        t_rpnl,
        upnl,
        t_divs,
        t_tax,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::transaction::TransactionType as TT;
    use crate::engine::test_fixtures::{asset_ccy, ymd};
    use crate::ids::PortfolioId;
    use rust_decimal::dec;

    fn amap(ls: &[Asset]) -> HashMap<AssetId, Asset> {
        ls.iter().map(|a| (a.id(), a.clone())).collect()
    }
    fn am1(a: &Asset) -> HashMap<AssetId, Asset> {
        HashMap::from([(a.id(), a.clone())])
    }
    fn tx(a: AssetId, d: u32, k: TT) -> Transaction {
        Transaction::new(PortfolioId::new(), a, ymd(2024, 1, d), k, None).unwrap()
    }
    fn buy(a: AssetId, d: u32, q: Decimal, p: Decimal) -> Transaction {
        tx(a, d, TT::buy(q, p).unwrap())
    }
    fn sell(a: AssetId, d: u32, q: Decimal, p: Decimal) -> Transaction {
        tx(a, d, TT::sell(q, p).unwrap())
    }
    fn px_map(es: &[(AssetId, Decimal)]) -> HashMap<AssetId, MarketData> {
        es.iter()
            .map(|&(id, p)| (id, MarketData::new(id, p, Utc::now())))
            .collect()
    }

    #[test]
    fn buy_and_sell_fees_adjust_cost_basis_and_realized_pnl() {
        let a = AssetId::new();
        let h = build_holdings(&[
            tx(
                a,
                1,
                TT::buy_with_fee(dec!(10), dec!(100), dec!(10)).unwrap(),
            ),
            tx(
                a,
                2,
                TT::sell_with_fee(dec!(5), dec!(120), dec!(5)).unwrap(),
            ),
        ])
        .unwrap();
        let p = &h[&a];
        assert!(
            (
                p.quantity(),
                p.cost_basis(),
                p.average_cost(),
                p.realized_pnl()
            ) == (dec!(5), dec!(505), dec!(101), dec!(90))
        );
    }

    #[test]
    fn forward_and_reverse_splits_scale_quantity_while_preserving_cost_basis() {
        let a = AssetId::new();
        let h = build_holdings(&[
            buy(a, 1, dec!(10), dec!(1000)),
            tx(a, 2, TT::split(dec!(10)).unwrap()),
            sell(a, 3, dec!(25), dec!(120)),
        ])
        .unwrap();
        let p = &h[&a];
        assert!(
            (
                p.quantity(),
                p.cost_basis(),
                p.average_cost(),
                p.realized_pnl()
            ) == (dec!(75), dec!(7500), dec!(100), dec!(500))
        );
    }

    #[test]
    fn dividends_accumulate_gross_tax_and_net_even_after_position_is_closed() {
        let ap = asset_ccy("AAPL", Currency::Usd);
        let s = generate_snapshot(
            Currency::Usd,
            &[
                buy(ap.id(), 1, dec!(10), dec!(100)),
                sell(ap.id(), 2, dec!(10), dec!(110)),
                tx(ap.id(), 3, TT::dividend(dec!(20), dec!(3)).unwrap()),
            ],
            &am1(&ap),
            &HashMap::new(),
            &FxRates::new(),
        )
        .unwrap();
        assert!(
            s.is_empty()
                && (
                    s.total_realized_pnl(),
                    s.total_gross_dividends(),
                    s.total_dividend_tax(),
                    s.total_net_dividends(),
                    s.total_return()
                ) == (dec!(100), dec!(20), dec!(3), dec!(17), dec!(117))
        );
    }

    #[test]
    fn repeating_decimal_average_cost_does_not_drift_cost_basis() {
        let a = AssetId::new();
        assert_eq!(
            build_holdings(&[buy(a, 1, dec!(1), dec!(100)), buy(a, 2, dec!(2), dec!(101))])
                .unwrap()[&a]
                .cost_basis(),
            dec!(302)
        );
        let cl = build_holdings(&[
            buy(a, 1, dec!(1), dec!(100)),
            buy(a, 2, dec!(2), dec!(101)),
            sell(a, 3, dec!(3), dec!(110)),
        ])
        .unwrap();
        assert!((cl[&a].cost_basis(), cl[&a].realized_pnl()) == (Z, dec!(28)));
    }

    #[test]
    fn build_holdings_sorts_unsorted_transactions_internally() {
        let a = AssetId::new();
        let h = build_holdings(&[
            sell(a, 5, dec!(4), dec!(180)),
            buy(a, 1, dec!(10), dec!(100)),
        ])
        .unwrap();
        assert!((h[&a].quantity(), h[&a].realized_pnl()) == (dec!(6), dec!(320)));
    }

    #[test]
    fn selling_more_than_held_is_rejected() {
        let a = AssetId::new();
        assert_eq!(
            build_holdings(&[
                buy(a, 1, dec!(5), dec!(100)),
                sell(a, 2, dec!(10), dec!(150))
            ]),
            Err(OversoldAsset {
                asset_id: a,
                held: dec!(5),
                attempted: dec!(10)
            })
        );
    }

    #[test]
    fn multi_currency_snapshot_converts_eur_and_usd_to_usd_base_with_historical_fx() {
        let (ap, vw) = (
            asset_ccy("AAPL", Currency::Usd),
            asset_ccy("VWCE", Currency::Eur),
        );
        let txs = [
            buy(ap.id(), 1, dec!(10), dec!(150)),
            tx(ap.id(), 2, TT::dividend(dec!(20), dec!(3)).unwrap()),
            buy(vw.id(), 1, dec!(10), dec!(100))
                .with_fx_rate(dec!(1.10))
                .unwrap(),
        ];
        let sn = generate_snapshot(
            Currency::Usd,
            &txs,
            &amap(&[ap.clone(), vw.clone()]),
            &px_map(&[(ap.id(), dec!(200)), (vw.id(), dec!(100))]),
            &FxRates::new().with_rate(Currency::Eur, Currency::Usd, dec!(1.20)),
        )
        .unwrap();
        let vv = sn
            .positions()
            .iter()
            .find(|v| v.position().asset_id() == vw.id())
            .unwrap();
        assert!(
            (
                sn.base_currency(),
                sn.positions().len(),
                sn.total_cost_basis(),
                sn.total_market_value(),
                sn.total_unrealized_pnl(),
                sn.total_net_dividends(),
                sn.total_return()
            ) == (
                Currency::Usd,
                2,
                dec!(2600),
                dec!(3200),
                dec!(600),
                dec!(17),
                dec!(617)
            )
        );
        assert!(
            (vv.currency(), vv.unrealized_pnl(), vv.base_unrealized_pnl())
                == (Currency::Eur, Z, dec!(100))
        );
    }

    #[test]
    fn missing_fx_rate_for_foreign_currency_fails_loud() {
        let vw = asset_ccy("VWCE", Currency::Eur);
        assert_eq!(
            generate_snapshot(
                Currency::Usd,
                &[buy(vw.id(), 1, dec!(10), dec!(100))],
                &am1(&vw),
                &px_map(&[(vw.id(), dec!(110))]),
                &FxRates::new()
            ),
            Err(MissingFxRate {
                from: Currency::Eur,
                to: Currency::Usd
            })
        );
    }

    #[test]
    fn missing_asset_metadata_fails_loud() {
        let unk = AssetId::new();
        assert_eq!(
            generate_snapshot(
                Currency::Usd,
                &[buy(unk, 1, dec!(1), dec!(10))],
                &HashMap::new(),
                &HashMap::new(),
                &FxRates::new()
            ),
            Err(MissingAsset(unk))
        );
    }
}
