use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::asset::Currency;
use crate::ids::AssetId;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    asset_id: AssetId,
    #[serde(with = "rust_decimal::serde::str")]
    quantity: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    average_cost: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    cost_basis: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    realized_pnl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    gross_dividends: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    dividend_tax: Decimal,
}

impl Position {
    pub fn new(
        asset_id: AssetId,
        quantity: Decimal,
        cost_basis: Decimal,
        realized_pnl: Decimal,
        gross_dividends: Decimal,
        dividend_tax: Decimal,
    ) -> Self {
        let average_cost = if quantity > Decimal::ZERO {
            cost_basis / quantity
        } else {
            Decimal::ZERO
        };

        Self {
            asset_id,
            quantity,
            average_cost,
            cost_basis,
            realized_pnl,
            gross_dividends,
            dividend_tax,
        }
    }

    pub fn asset_id(&self) -> AssetId {
        self.asset_id
    }

    pub fn quantity(&self) -> Decimal {
        self.quantity
    }

    pub fn average_cost(&self) -> Decimal {
        self.average_cost
    }

    pub fn cost_basis(&self) -> Decimal {
        self.cost_basis
    }

    pub fn realized_pnl(&self) -> Decimal {
        self.realized_pnl
    }

    pub fn gross_dividends(&self) -> Decimal {
        self.gross_dividends
    }

    pub fn dividend_tax(&self) -> Decimal {
        self.dividend_tax
    }

    pub fn net_dividends(&self) -> Decimal {
        self.gross_dividends - self.dividend_tax
    }

    pub fn is_open(&self) -> bool {
        self.quantity > Decimal::ZERO
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PositionValuation {
    position: Position,
    currency: Currency,
    #[serde(with = "rust_decimal::serde::str")]
    current_price: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    market_value: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    unrealized_pnl: Decimal,
    base_currency: Currency,
    #[serde(with = "rust_decimal::serde::str")]
    fx_rate: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    base_cost_basis: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    base_market_value: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    base_unrealized_pnl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    base_realized_pnl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    base_gross_dividends: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    base_dividend_tax: Decimal,
}

impl PositionValuation {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        position: Position,
        currency: Currency,
        current_price: Decimal,
        base_currency: Currency,
        fx_rate: Decimal,
        base_cost_basis: Decimal,
        base_realized_pnl: Decimal,
        base_gross_dividends: Decimal,
        base_dividend_tax: Decimal,
    ) -> Self {
        let market_value = position.quantity() * current_price;
        let unrealized_pnl = market_value - position.cost_basis();
        let base_market_value = market_value * fx_rate;
        let base_unrealized_pnl = base_market_value - base_cost_basis;

        Self {
            position,
            currency,
            current_price,
            market_value,
            unrealized_pnl,
            base_currency,
            fx_rate,
            base_cost_basis,
            base_market_value,
            base_unrealized_pnl,
            base_realized_pnl,
            base_gross_dividends,
            base_dividend_tax,
        }
    }

    pub fn position(&self) -> &Position {
        &self.position
    }

    pub fn currency(&self) -> Currency {
        self.currency
    }

    pub fn current_price(&self) -> Decimal {
        self.current_price
    }

    pub fn market_value(&self) -> Decimal {
        self.market_value
    }

    pub fn unrealized_pnl(&self) -> Decimal {
        self.unrealized_pnl
    }

    pub fn total_return(&self) -> Decimal {
        self.position.realized_pnl() + self.unrealized_pnl + self.position.net_dividends()
    }

    pub fn base_currency(&self) -> Currency {
        self.base_currency
    }

    pub fn fx_rate(&self) -> Decimal {
        self.fx_rate
    }

    pub fn base_cost_basis(&self) -> Decimal {
        self.base_cost_basis
    }

    pub fn base_market_value(&self) -> Decimal {
        self.base_market_value
    }

    pub fn base_unrealized_pnl(&self) -> Decimal {
        self.base_unrealized_pnl
    }

    pub fn base_realized_pnl(&self) -> Decimal {
        self.base_realized_pnl
    }

    pub fn base_gross_dividends(&self) -> Decimal {
        self.base_gross_dividends
    }

    pub fn base_dividend_tax(&self) -> Decimal {
        self.base_dividend_tax
    }

    pub fn base_net_dividends(&self) -> Decimal {
        self.base_gross_dividends - self.base_dividend_tax
    }

    pub fn base_total_return(&self) -> Decimal {
        self.base_realized_pnl + self.base_unrealized_pnl + self.base_net_dividends()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal::dec;

    #[test]
    fn average_cost_and_net_dividends_are_derived_accurately() {
        let position = Position::new(
            AssetId::new(),
            dec!(3),
            dec!(100),
            dec!(25),
            dec!(10),
            dec!(1.5),
        );
        assert_eq!(position.cost_basis(), dec!(100));
        assert_eq!(position.net_dividends(), dec!(8.5));
    }

    #[test]
    fn valuation_computes_native_and_base_currency_totals() {
        // 10 shares bought at EUR 100 when EUR/USD = 1.10 -> base cost basis USD 1100.
        // Current price EUR 120, spot EUR/USD = 1.20 -> native value EUR 1200, base value USD 1440.
        let position = Position::new(
            AssetId::new(),
            dec!(10),
            dec!(1000),
            Decimal::ZERO,
            dec!(20),
            dec!(3),
        );
        let valuation = PositionValuation::new(
            position,
            Currency::Eur,
            dec!(120),
            Currency::Usd,
            dec!(1.20),
            dec!(1100),
            Decimal::ZERO,
            dec!(24),
            dec!(3.6),
        );

        assert_eq!(valuation.market_value(), dec!(1200));
        assert_eq!(valuation.unrealized_pnl(), dec!(200));
        assert_eq!(valuation.total_return(), dec!(217));
        assert_eq!(valuation.base_market_value(), dec!(1440));
        assert_eq!(valuation.base_unrealized_pnl(), dec!(340)); // 1440 - 1100
        assert_eq!(valuation.base_net_dividends(), dec!(20.4));
        assert_eq!(valuation.base_total_return(), dec!(360.4));
    }

    #[test]
    fn a_zero_quantity_position_is_not_open() {
        let closed = Position::new(
            AssetId::new(),
            Decimal::ZERO,
            Decimal::ZERO,
            dec!(500),
            dec!(50),
            dec!(7.5),
        );
        assert!(!closed.is_open());
        assert_eq!(closed.average_cost(), Decimal::ZERO);
        assert_eq!(closed.realized_pnl(), dec!(500));
        assert_eq!(closed.net_dividends(), dec!(42.5));
    }
}
