//! Stateless, deterministic portfolio engine.

use std::collections::HashMap;

use chrono::Utc;
use rust_decimal::Decimal;

use crate::domain::position::{Position, PositionValuation};
use crate::domain::snapshot::PortfolioSnapshot;
use crate::domain::transaction::{Transaction, TransactionType};
use crate::engine::errors::EngineError;
use crate::ids::AssetId;
use crate::market_data::MarketData;

/// Replays a transaction log into per-asset positions.
///
/// Sorts each asset's transactions by [`Transaction::ordering_key`] internally
/// so callers do not need to pre-sort. Returns every asset present in the
/// history, including closed ones (`quantity == 0`), so their realized P&L is
/// preserved.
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
            Ok((asset_id, build_position(asset_id, &txs)?))
        })
        .collect()
}

/// Folds one asset's sorted transactions into a `Position` using average cost
/// basis. Tracks `cost_basis` directly during replay (instead of rounding
/// through `average_cost * quantity`) to avoid repeating-decimal drift.
fn build_position(
    asset_id: AssetId,
    transactions: &[&Transaction],
) -> Result<Position, EngineError> {
    let mut quantity = Decimal::ZERO;
    let mut cost_basis = Decimal::ZERO;
    let mut realized_pnl = Decimal::ZERO;

    for tx in transactions {
        match *tx.transaction_type() {
            TransactionType::Buy {
                quantity: buy_qty,
                price,
            } => {
                cost_basis += price * buy_qty;
                quantity += buy_qty;
            }
            TransactionType::Sell {
                quantity: sell_qty,
                price,
            } => {
                if sell_qty > quantity {
                    return Err(EngineError::OversoldAsset {
                        asset_id,
                        held: quantity,
                        attempted: sell_qty,
                    });
                }

                let proceeds = price * sell_qty;
                let cost_of_sold = if sell_qty == quantity {
                    // Full exit: consume remaining cost basis exactly with zero dust.
                    cost_basis
                } else {
                    (cost_basis * sell_qty) / quantity
                };

                realized_pnl += proceeds - cost_of_sold;
                cost_basis -= cost_of_sold;
                quantity -= sell_qty;
            }
        }
    }

    Ok(Position::new(asset_id, quantity, cost_basis, realized_pnl))
}

/// Values a transaction history against current market prices.
pub fn generate_snapshot(
    transactions: &[Transaction],
    market_data: &HashMap<AssetId, MarketData>,
) -> Result<PortfolioSnapshot, EngineError> {
    let holdings = build_holdings(transactions)?;

    let total_realized_pnl = holdings.values().map(|p| p.realized_pnl()).sum();

    let mut positions = holdings
        .into_values()
        .filter(Position::is_open)
        .map(|position| {
            let price = market_data
                .get(&position.asset_id())
                .map(|md| md.price)
                .ok_or(EngineError::MissingMarketData(position.asset_id()))?;
            Ok(PositionValuation::new(position, price))
        })
        .collect::<Result<Vec<PositionValuation>, EngineError>>()?;

    positions.sort_by_key(|valuation| valuation.position().asset_id());

    let total_cost_basis = positions.iter().map(|p| p.position().cost_basis()).sum();
    let total_market_value = positions.iter().map(|p| p.market_value()).sum();
    let total_unrealized_pnl = positions.iter().map(|p| p.unrealized_pnl()).sum();

    Ok(PortfolioSnapshot::new(
        Utc::now(),
        positions,
        total_cost_basis,
        total_market_value,
        total_realized_pnl,
        total_unrealized_pnl,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::PortfolioId;
    use chrono::NaiveDate;
    use rust_decimal::dec;

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2024, 1, d).unwrap()
    }

    fn buy(asset: AssetId, d: u32, quantity: Decimal, price: Decimal) -> Transaction {
        Transaction::new(
            PortfolioId::new(),
            asset,
            day(d),
            TransactionType::buy(quantity, price).unwrap(),
            None,
        )
        .unwrap()
    }

    fn sell(asset: AssetId, d: u32, quantity: Decimal, price: Decimal) -> Transaction {
        Transaction::new(
            PortfolioId::new(),
            asset,
            day(d),
            TransactionType::sell(quantity, price).unwrap(),
            None,
        )
        .unwrap()
    }

    fn prices(entries: &[(AssetId, Decimal)]) -> HashMap<AssetId, MarketData> {
        entries
            .iter()
            .map(|(id, price)| (*id, MarketData::new(*id, *price, Utc::now())))
            .collect()
    }

    // ---- cost basis ----

    #[test]
    fn single_buy_sets_average_cost_to_the_purchase_price() {
        let asset = AssetId::new();
        let holdings = build_holdings(&[buy(asset, 1, dec!(10), dec!(150))]).unwrap();
        let position = &holdings[&asset];

        assert_eq!(position.quantity(), dec!(10));
        assert_eq!(position.average_cost(), dec!(150));
        assert_eq!(position.cost_basis(), dec!(1500));
    }

    #[test]
    fn repeated_buys_produce_a_weighted_average_cost() {
        let asset = AssetId::new();
        let holdings = build_holdings(&[
            buy(asset, 1, dec!(10), dec!(100)),
            buy(asset, 2, dec!(30), dec!(200)),
        ])
        .unwrap();
        let position = &holdings[&asset];

        assert_eq!(position.quantity(), dec!(40));
        assert_eq!(position.average_cost(), dec!(175));
        assert_eq!(position.cost_basis(), dec!(7000));
    }

    #[test]
    fn repeating_decimal_average_cost_does_not_drift_cost_basis() {
        let asset = AssetId::new();
        // 1 @ 100 + 2 @ 101 = 302 total across 3 shares (avg = 100.6666...)
        let holdings = build_holdings(&[
            buy(asset, 1, dec!(1), dec!(100)),
            buy(asset, 2, dec!(2), dec!(101)),
        ])
        .unwrap();
        let position = &holdings[&asset];

        assert_eq!(position.quantity(), dec!(3));
        assert_eq!(position.cost_basis(), dec!(302));

        // Full exit must realize exact gain with zero leftover dust.
        let closed = build_holdings(&[
            buy(asset, 1, dec!(1), dec!(100)),
            buy(asset, 2, dec!(2), dec!(101)),
            sell(asset, 3, dec!(3), dec!(110)),
        ])
        .unwrap();
        assert_eq!(closed[&asset].cost_basis(), Decimal::ZERO);
        assert_eq!(closed[&asset].realized_pnl(), dec!(28)); // 330 - 302
    }

    #[test]
    fn a_sell_does_not_change_average_cost_of_the_remainder() {
        let asset = AssetId::new();
        let holdings = build_holdings(&[
            buy(asset, 1, dec!(10), dec!(100)),
            sell(asset, 2, dec!(4), dec!(180)),
        ])
        .unwrap();
        let position = &holdings[&asset];

        assert_eq!(position.quantity(), dec!(6));
        assert_eq!(position.average_cost(), dec!(100));
        assert_eq!(position.cost_basis(), dec!(600));
    }

    #[test]
    fn a_full_exit_resets_average_cost_and_starts_a_fresh_cycle() {
        let asset = AssetId::new();
        let holdings = build_holdings(&[
            buy(asset, 1, dec!(10), dec!(100)),
            sell(asset, 2, dec!(10), dec!(180)),
            buy(asset, 3, dec!(5), dec!(50)),
        ])
        .unwrap();
        let position = &holdings[&asset];

        assert_eq!(position.average_cost(), dec!(50));
        assert_eq!(position.quantity(), dec!(5));
        assert_eq!(position.cost_basis(), dec!(250));
    }

    // ---- ordering ----

    #[test]
    fn build_holdings_sorts_unsorted_transactions_internally() {
        let asset = AssetId::new();
        // Sell appears before buy in the slice, but has a later date.
        let holdings = build_holdings(&[
            sell(asset, 5, dec!(4), dec!(180)),
            buy(asset, 1, dec!(10), dec!(100)),
        ])
        .unwrap();

        let position = &holdings[&asset];
        assert_eq!(position.quantity(), dec!(6));
        assert_eq!(position.realized_pnl(), dec!(320));
    }

    // ---- realized P&L ----

    #[test]
    fn realized_pnl_is_gain_over_average_cost_times_quantity_sold() {
        let asset = AssetId::new();
        let holdings = build_holdings(&[
            buy(asset, 1, dec!(10), dec!(100)),
            sell(asset, 2, dec!(4), dec!(180)),
        ])
        .unwrap();

        assert_eq!(holdings[&asset].realized_pnl(), dec!(320));
    }

    #[test]
    fn realized_pnl_can_be_negative() {
        let asset = AssetId::new();
        let holdings = build_holdings(&[
            buy(asset, 1, dec!(10), dec!(100)),
            sell(asset, 2, dec!(10), dec!(60)),
        ])
        .unwrap();

        assert_eq!(holdings[&asset].realized_pnl(), dec!(-400));
    }

    #[test]
    fn realized_pnl_accumulates_across_close_and_reopen_cycles() {
        let asset = AssetId::new();
        let holdings = build_holdings(&[
            buy(asset, 1, dec!(10), dec!(100)),
            sell(asset, 2, dec!(10), dec!(150)),
            buy(asset, 3, dec!(10), dec!(200)),
            sell(asset, 4, dec!(10), dec!(250)),
        ])
        .unwrap();

        assert_eq!(holdings[&asset].realized_pnl(), dec!(1000));
        assert!(!holdings[&asset].is_open());
    }

    // ---- oversell guard ----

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

    #[test]
    fn selling_with_nothing_held_is_rejected() {
        let asset = AssetId::new();
        let result = build_holdings(&[sell(asset, 1, dec!(1), dec!(100))]);

        assert!(matches!(result, Err(EngineError::OversoldAsset { .. })));
    }

    // ---- holdings aggregation & snapshot ----

    #[test]
    fn holdings_are_grouped_per_asset() {
        let apple = AssetId::new();
        let msft = AssetId::new();
        let holdings = build_holdings(&[
            buy(apple, 1, dec!(10), dec!(100)),
            buy(msft, 1, dec!(5), dec!(200)),
            sell(apple, 2, dec!(4), dec!(120)),
        ])
        .unwrap();

        assert_eq!(holdings.len(), 2);
        assert_eq!(holdings[&apple].quantity(), dec!(6));
        assert_eq!(holdings[&msft].quantity(), dec!(5));
    }

    #[test]
    fn snapshot_sums_totals_across_open_positions_and_preserves_closed_realized_pnl() {
        let apple = AssetId::new();
        let msft = AssetId::new();
        let transactions = [
            buy(apple, 1, dec!(10), dec!(100)),
            sell(apple, 2, dec!(10), dec!(150)), // +500 realized, closed
            buy(msft, 1, dec!(5), dec!(200)),
        ];
        let market = prices(&[(msft, dec!(220))]);

        let snapshot = generate_snapshot(&transactions, &market).unwrap();

        assert_eq!(snapshot.positions().len(), 1);
        assert_eq!(snapshot.positions()[0].position().asset_id(), msft);
        assert_eq!(snapshot.total_cost_basis(), dec!(1000));
        assert_eq!(snapshot.total_market_value(), dec!(1100));
        assert_eq!(snapshot.total_realized_pnl(), dec!(500));
        assert_eq!(snapshot.total_unrealized_pnl(), dec!(100));
        assert_eq!(snapshot.total_pnl(), dec!(600));
    }

    #[test]
    fn a_held_asset_without_market_data_fails_loud() {
        let asset = AssetId::new();
        let transactions = [buy(asset, 1, dec!(1), dec!(1))];

        let result = generate_snapshot(&transactions, &HashMap::new());

        assert_eq!(result, Err(EngineError::MissingMarketData(asset)));
    }

    #[test]
    fn an_empty_history_produces_an_empty_snapshot() {
        let snapshot = generate_snapshot(&[], &HashMap::new()).unwrap();

        assert!(snapshot.is_empty());
        assert_eq!(snapshot.total_market_value(), Decimal::ZERO);
        assert_eq!(snapshot.total_cost_basis(), Decimal::ZERO);
        assert_eq!(snapshot.total_realized_pnl(), Decimal::ZERO);
        assert_eq!(snapshot.total_unrealized_pnl(), Decimal::ZERO);
    }

    #[test]
    fn positions_come_out_in_a_stable_order() {
        let a = AssetId::new();
        let b = AssetId::new();
        let transactions = [buy(a, 1, dec!(1), dec!(10)), buy(b, 1, dec!(1), dec!(10))];
        let market = prices(&[(a, dec!(10)), (b, dec!(10))]);

        let first = generate_snapshot(&transactions, &market).unwrap();
        let second = generate_snapshot(&transactions, &market).unwrap();

        let ids = |s: &PortfolioSnapshot| -> Vec<AssetId> {
            s.positions()
                .iter()
                .map(|p| p.position().asset_id())
                .collect()
        };
        assert_eq!(ids(&first), ids(&second));
    }
}
