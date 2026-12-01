//! Stateless, deterministic portfolio engine supporting average cost basis,
//! fees, dividends (with withholding tax), stock splits, and multi-currency
//! valuation into a portfolio's base reporting currency.

use std::collections::HashMap;

use chrono::Utc;
use rust_decimal::Decimal;

use crate::domain::asset::{Asset, Currency};
use crate::domain::position::{Position, PositionValuation};
use crate::domain::snapshot::PortfolioSnapshot;
use crate::domain::transaction::{Transaction, TransactionType};
use crate::engine::errors::EngineError;
use crate::ids::AssetId;
use crate::market_data::{FxRates, MarketData};

struct ReplayedAsset {
    position: Position,
    base_cost_basis: Decimal,
    base_realized_pnl: Decimal,
    base_gross_dividends: Decimal,
    base_dividend_tax: Decimal,
}

/// Replays a transaction log into per-asset positions in each asset's native
/// currency.
///
/// Sorts each asset's transactions by [`Transaction::ordering_key`] internally
/// so callers do not need to pre-sort. Returns every asset present in the
/// history, including closed ones (`quantity == 0`), so their realized P&L and
/// dividend history remain accessible.
pub fn build_holdings(
    transactions: &[Transaction],
) -> Result<HashMap<AssetId, Position>, EngineError> {
    let mut by_asset: HashMap<AssetId, Vec<&Transaction>> = HashMap::new();
    for tx in transactions {
        by_asset.entry(tx.asset_id()).or_default().push(tx);
    }

    by_asset
        .into_iter()
        .map(|(asset_id, mut txs)| {
            txs.sort_by_key(|tx| tx.ordering_key());
            let replayed = replay_asset(asset_id, &txs, |_| Ok(Decimal::ONE))?;
            Ok((asset_id, replayed.position))
        })
        .collect()
}

/// Folds one asset's sorted transactions into both native-currency totals and
/// base-currency totals (resolved per transaction via `tx_fx`).
fn replay_asset<F>(
    asset_id: AssetId,
    transactions: &[&Transaction],
    mut tx_fx: F,
) -> Result<ReplayedAsset, EngineError>
where
    F: FnMut(&Transaction) -> Result<Decimal, EngineError>,
{
    let mut quantity = Decimal::ZERO;
    let mut cost_basis = Decimal::ZERO;
    let mut realized_pnl = Decimal::ZERO;
    let mut gross_dividends = Decimal::ZERO;
    let mut dividend_tax = Decimal::ZERO;

    let mut base_cost_basis = Decimal::ZERO;
    let mut base_realized_pnl = Decimal::ZERO;
    let mut base_gross_dividends = Decimal::ZERO;
    let mut base_dividend_tax = Decimal::ZERO;

    for tx in transactions {
        match *tx.transaction_type() {
            TransactionType::Buy {
                quantity: buy_qty,
                price,
                fee,
            } => {
                let fx = tx_fx(tx)?;
                let total_cost = price * buy_qty + fee;
                cost_basis += total_cost;
                base_cost_basis += total_cost * fx;
                quantity += buy_qty;
            }
            TransactionType::Sell {
                quantity: sell_qty,
                price,
                fee,
            } => {
                if sell_qty > quantity {
                    return Err(EngineError::OversoldAsset {
                        asset_id,
                        held: quantity,
                        attempted: sell_qty,
                    });
                }

                let fx = tx_fx(tx)?;
                let proceeds = price * sell_qty - fee;
                let (cost_of_sold, base_cost_of_sold) = if sell_qty == quantity {
                    // Full exit: consume remaining cost basis exactly with zero dust.
                    (cost_basis, base_cost_basis)
                } else {
                    (
                        (cost_basis * sell_qty) / quantity,
                        (base_cost_basis * sell_qty) / quantity,
                    )
                };

                realized_pnl += proceeds - cost_of_sold;
                cost_basis -= cost_of_sold;

                base_realized_pnl += proceeds * fx - base_cost_of_sold;
                base_cost_basis -= base_cost_of_sold;

                quantity -= sell_qty;
            }
            TransactionType::Dividend { amount, tax } => {
                let fx = tx_fx(tx)?;
                gross_dividends += amount;
                dividend_tax += tax;
                base_gross_dividends += amount * fx;
                base_dividend_tax += tax * fx;
            }
            TransactionType::Split { ratio } => {
                // Cost basis (native and base) stays unchanged; per-share average
                // cost automatically scales inversely with `quantity`.
                quantity *= ratio;
            }
        }
    }

    Ok(ReplayedAsset {
        position: Position::new(
            asset_id,
            quantity,
            cost_basis,
            realized_pnl,
            gross_dividends,
            dividend_tax,
        ),
        base_cost_basis,
        base_realized_pnl,
        base_gross_dividends,
        base_dividend_tax,
    })
}

/// Values a transaction history against current market quotes and FX rates,
/// reporting portfolio totals in `base_currency` while preserving native
/// currency figures on every [`PositionValuation`].
pub fn generate_snapshot(
    base_currency: Currency,
    transactions: &[Transaction],
    assets: &HashMap<AssetId, Asset>,
    market_data: &HashMap<AssetId, MarketData>,
    fx_rates: &FxRates,
) -> Result<PortfolioSnapshot, EngineError> {
    let mut by_asset: HashMap<AssetId, Vec<&Transaction>> = HashMap::new();
    for tx in transactions {
        by_asset.entry(tx.asset_id()).or_default().push(tx);
    }

    let mut total_realized_pnl = Decimal::ZERO;
    let mut total_gross_dividends = Decimal::ZERO;
    let mut total_dividend_tax = Decimal::ZERO;
    let mut positions = Vec::new();

    for (asset_id, mut txs) in by_asset {
        txs.sort_by_key(|tx| tx.ordering_key());

        let asset = assets
            .get(&asset_id)
            .ok_or(EngineError::MissingAsset(asset_id))?;
        let asset_currency = asset.currency();

        let replayed = replay_asset(asset_id, &txs, |tx| {
            if asset_currency == base_currency {
                return Ok(Decimal::ONE);
            }
            if let Some(historical) = tx.fx_rate() {
                return Ok(historical);
            }
            fx_rates
                .rate(asset_currency, base_currency)
                .ok_or(EngineError::MissingFxRate {
                    from: asset_currency,
                    to: base_currency,
                })
        })?;

        total_realized_pnl += replayed.base_realized_pnl;
        total_gross_dividends += replayed.base_gross_dividends;
        total_dividend_tax += replayed.base_dividend_tax;

        if replayed.position.is_open() {
            let price = market_data
                .get(&asset_id)
                .map(|md| md.price)
                .ok_or(EngineError::MissingMarketData(asset_id))?;
            let spot_fx =
                fx_rates
                    .rate(asset_currency, base_currency)
                    .ok_or(EngineError::MissingFxRate {
                        from: asset_currency,
                        to: base_currency,
                    })?;

            positions.push(PositionValuation::new(
                replayed.position,
                asset_currency,
                price,
                base_currency,
                spot_fx,
                replayed.base_cost_basis,
                replayed.base_realized_pnl,
                replayed.base_gross_dividends,
                replayed.base_dividend_tax,
            ));
        }
    }

    positions.sort_by_key(|valuation| valuation.position().asset_id());

    let total_cost_basis = positions.iter().map(|p| p.base_cost_basis()).sum();
    let total_market_value = positions.iter().map(|p| p.base_market_value()).sum();
    let total_unrealized_pnl = positions.iter().map(|p| p.base_unrealized_pnl()).sum();

    Ok(PortfolioSnapshot::new(
        Utc::now(),
        base_currency,
        positions,
        total_cost_basis,
        total_market_value,
        total_realized_pnl,
        total_unrealized_pnl,
        total_gross_dividends,
        total_dividend_tax,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::asset::{AssetType, Ticker};
    use crate::ids::PortfolioId;
    use chrono::NaiveDate;
    use rust_decimal::dec;

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2024, 1, d).unwrap()
    }

    fn make_asset(ticker: &str, exchange: &str, currency: Currency) -> Asset {
        Asset::new(
            Ticker::new(ticker),
            ticker,
            exchange,
            currency,
            AssetType::Stock,
        )
    }

    fn asset_map(list: &[Asset]) -> HashMap<AssetId, Asset> {
        list.iter().map(|a| (a.id(), a.clone())).collect()
    }

    fn tx(asset: AssetId, d: u32, kind: TransactionType) -> Transaction {
        Transaction::new(PortfolioId::new(), asset, day(d), kind, None).unwrap()
    }

    fn buy(asset: AssetId, d: u32, qty: Decimal, price: Decimal) -> Transaction {
        tx(asset, d, TransactionType::buy(qty, price).unwrap())
    }

    fn sell(asset: AssetId, d: u32, qty: Decimal, price: Decimal) -> Transaction {
        tx(asset, d, TransactionType::sell(qty, price).unwrap())
    }

    fn prices(entries: &[(AssetId, Decimal)]) -> HashMap<AssetId, MarketData> {
        entries
            .iter()
            .map(|(id, price)| (*id, MarketData::new(*id, *price, Utc::now())))
            .collect()
    }

    // ---- cost basis, fees, splits, dividends ----

    #[test]
    fn buy_and_sell_fees_adjust_cost_basis_and_realized_pnl() {
        let asset = AssetId::new();
        // Buy 10 @ 100 + $10 fee -> cost basis 1010 (avg 101)
        // Sell 5 @ 120 - $5 fee -> proceeds 595, cost of sold 505 -> realized +90
        let holdings = build_holdings(&[
            tx(
                asset,
                1,
                TransactionType::buy_with_fee(dec!(10), dec!(100), dec!(10)).unwrap(),
            ),
            tx(
                asset,
                2,
                TransactionType::sell_with_fee(dec!(5), dec!(120), dec!(5)).unwrap(),
            ),
        ])
        .unwrap();

        let pos = &holdings[&asset];
        assert_eq!(pos.quantity(), dec!(5));
        assert_eq!(pos.cost_basis(), dec!(505));
        assert_eq!(pos.average_cost(), dec!(101));
        assert_eq!(pos.realized_pnl(), dec!(90));
    }

    #[test]
    fn forward_and_reverse_splits_scale_quantity_while_preserving_cost_basis() {
        let asset = AssetId::new();
        // Buy 10 @ 1000 (basis 10_000) -> 10:1 split -> 100 @ 100 (basis 10_000)
        // Sell 25 @ 120 -> proceeds 3000, cost 2500 -> realized +500, remaining 75 @ 100
        let holdings = build_holdings(&[
            buy(asset, 1, dec!(10), dec!(1000)),
            tx(asset, 2, TransactionType::split(dec!(10)).unwrap()),
            sell(asset, 3, dec!(25), dec!(120)),
        ])
        .unwrap();

        let pos = &holdings[&asset];
        assert_eq!(pos.quantity(), dec!(75));
        assert_eq!(pos.cost_basis(), dec!(7500));
        assert_eq!(pos.average_cost(), dec!(100));
        assert_eq!(pos.realized_pnl(), dec!(500));
    }

    #[test]
    fn dividends_accumulate_gross_tax_and_net_even_after_position_is_closed() {
        let apple = make_asset("AAPL", "NASDAQ", Currency::Usd);
        let txs = [
            buy(apple.id(), 1, dec!(10), dec!(100)),
            sell(apple.id(), 2, dec!(10), dec!(110)), // +100 realized, closed
            // Ex-div payout arrives after sell
            tx(
                apple.id(),
                3,
                TransactionType::dividend(dec!(20), dec!(3)).unwrap(),
            ),
        ];

        let snapshot = generate_snapshot(
            Currency::Usd,
            &txs,
            &asset_map(&[apple]),
            &HashMap::new(),
            &FxRates::new(),
        )
        .unwrap();

        assert!(snapshot.is_empty());
        assert_eq!(snapshot.total_realized_pnl(), dec!(100));
        assert_eq!(snapshot.total_gross_dividends(), dec!(20));
        assert_eq!(snapshot.total_dividend_tax(), dec!(3));
        assert_eq!(snapshot.total_net_dividends(), dec!(17));
        assert_eq!(snapshot.total_return(), dec!(117));
    }

    #[test]
    fn repeating_decimal_average_cost_does_not_drift_cost_basis() {
        let asset = AssetId::new();
        let holdings = build_holdings(&[
            buy(asset, 1, dec!(1), dec!(100)),
            buy(asset, 2, dec!(2), dec!(101)),
        ])
        .unwrap();
        assert_eq!(holdings[&asset].cost_basis(), dec!(302));

        let closed = build_holdings(&[
            buy(asset, 1, dec!(1), dec!(100)),
            buy(asset, 2, dec!(2), dec!(101)),
            sell(asset, 3, dec!(3), dec!(110)),
        ])
        .unwrap();
        assert_eq!(closed[&asset].cost_basis(), Decimal::ZERO);
        assert_eq!(closed[&asset].realized_pnl(), dec!(28));
    }

    #[test]
    fn build_holdings_sorts_unsorted_transactions_internally() {
        let asset = AssetId::new();
        let holdings = build_holdings(&[
            sell(asset, 5, dec!(4), dec!(180)),
            buy(asset, 1, dec!(10), dec!(100)),
        ])
        .unwrap();

        assert_eq!(holdings[&asset].quantity(), dec!(6));
        assert_eq!(holdings[&asset].realized_pnl(), dec!(320));
    }

    #[test]
    fn selling_more_than_held_is_rejected() {
        let asset = AssetId::new();
        let result = build_holdings(&[
            buy(asset, 1, dec!(5), dec!(100)),
            sell(asset, 2, dec!(10), dec!(150)),
        ]);

        assert_eq!(
            result,
            Err(EngineError::OversoldAsset {
                asset_id: asset,
                held: dec!(5),
                attempted: dec!(10),
            })
        );
    }

    // ---- multi-currency snapshot ----

    #[test]
    fn multi_currency_snapshot_converts_eur_and_usd_to_usd_base_with_historical_fx() {
        let apple = make_asset("AAPL", "NASDAQ", Currency::Usd);
        let vwce = make_asset("VWCE", "XETRA", Currency::Eur);

        // AAPL: 10 @ $150 = $1500 basis; spot $200 = $2000 value -> +$500 unrealized.
        //       Dividend $20 gross, $3 tax -> +$17 net.
        // VWCE: 10 @ €100 with historical EUR/USD = 1.10 -> €1000 native / $1100 base basis.
        //       Spot €100 with spot EUR/USD = 1.20 -> €1000 native / $1200 base value.
        //       Native unrealized = €0, Base unrealized = +$100 (pure FX gain!).
        let txs = [
            buy(apple.id(), 1, dec!(10), dec!(150)),
            tx(
                apple.id(),
                2,
                TransactionType::dividend(dec!(20), dec!(3)).unwrap(),
            ),
            buy(vwce.id(), 1, dec!(10), dec!(100))
                .with_fx_rate(dec!(1.10))
                .unwrap(),
        ];

        let assets = asset_map(&[apple.clone(), vwce.clone()]);
        let market = prices(&[(apple.id(), dec!(200)), (vwce.id(), dec!(100))]);
        let fx = FxRates::new().with_rate(Currency::Eur, Currency::Usd, dec!(1.20));

        let snapshot = generate_snapshot(Currency::Usd, &txs, &assets, &market, &fx).unwrap();

        assert_eq!(snapshot.base_currency(), Currency::Usd);
        assert_eq!(snapshot.positions().len(), 2);
        assert_eq!(snapshot.total_cost_basis(), dec!(2600)); // 1500 + 1100
        assert_eq!(snapshot.total_market_value(), dec!(3200)); // 2000 + 1200
        assert_eq!(snapshot.total_unrealized_pnl(), dec!(600)); // 500 + 100
        assert_eq!(snapshot.total_net_dividends(), dec!(17));
        assert_eq!(snapshot.total_return(), dec!(617));

        let vwce_val = snapshot
            .positions()
            .iter()
            .find(|v| v.position().asset_id() == vwce.id())
            .unwrap();
        assert_eq!(vwce_val.currency(), Currency::Eur);
        assert_eq!(vwce_val.unrealized_pnl(), Decimal::ZERO);
        assert_eq!(vwce_val.base_unrealized_pnl(), dec!(100));
    }

    #[test]
    fn missing_fx_rate_for_foreign_currency_fails_loud() {
        let vwce = make_asset("VWCE", "XETRA", Currency::Eur);
        let txs = [buy(vwce.id(), 1, dec!(10), dec!(100))];
        let assets = asset_map(std::slice::from_ref(&vwce));
        let market = prices(&[(vwce.id(), dec!(110))]);

        let result = generate_snapshot(Currency::Usd, &txs, &assets, &market, &FxRates::new());

        assert_eq!(
            result,
            Err(EngineError::MissingFxRate {
                from: Currency::Eur,
                to: Currency::Usd,
            })
        );
    }

    #[test]
    fn missing_asset_metadata_fails_loud() {
        let unknown = AssetId::new();
        let txs = [buy(unknown, 1, dec!(1), dec!(10))];

        let result = generate_snapshot(
            Currency::Usd,
            &txs,
            &HashMap::new(),
            &HashMap::new(),
            &FxRates::new(),
        );

        assert_eq!(result, Err(EngineError::MissingAsset(unknown)));
    }
}
