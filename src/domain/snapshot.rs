use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::asset::Currency;
use crate::domain::position::PositionValuation;

/// Point-in-time valuation of a portfolio in `base_currency`, regenerated on
/// demand from transaction history, market quotes, and FX rates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortfolioSnapshot {
    generated_at: DateTime<Utc>,
    base_currency: Currency,
    positions: Vec<PositionValuation>,
    #[serde(with = "rust_decimal::serde::str")]
    total_cost_basis: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    total_market_value: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    total_realized_pnl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    total_unrealized_pnl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    total_gross_dividends: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    total_dividend_tax: Decimal,
}

impl PortfolioSnapshot {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        generated_at: DateTime<Utc>,
        base_currency: Currency,
        positions: Vec<PositionValuation>,
        total_cost_basis: Decimal,
        total_market_value: Decimal,
        total_realized_pnl: Decimal,
        total_unrealized_pnl: Decimal,
        total_gross_dividends: Decimal,
        total_dividend_tax: Decimal,
    ) -> Self {
        Self {
            generated_at,
            base_currency,
            positions,
            total_cost_basis,
            total_market_value,
            total_realized_pnl,
            total_unrealized_pnl,
            total_gross_dividends,
            total_dividend_tax,
        }
    }

    pub fn generated_at(&self) -> DateTime<Utc> {
        self.generated_at
    }

    pub fn base_currency(&self) -> Currency {
        self.base_currency
    }

    pub fn positions(&self) -> &[PositionValuation] {
        &self.positions
    }

    pub fn total_cost_basis(&self) -> Decimal {
        self.total_cost_basis
    }

    pub fn total_market_value(&self) -> Decimal {
        self.total_market_value
    }

    /// Derived from the full transaction history, including fully closed assets.
    pub fn total_realized_pnl(&self) -> Decimal {
        self.total_realized_pnl
    }

    pub fn total_unrealized_pnl(&self) -> Decimal {
        self.total_unrealized_pnl
    }

    pub fn total_gross_dividends(&self) -> Decimal {
        self.total_gross_dividends
    }

    pub fn total_dividend_tax(&self) -> Decimal {
        self.total_dividend_tax
    }

    pub fn total_net_dividends(&self) -> Decimal {
        self.total_gross_dividends - self.total_dividend_tax
    }

    /// Realized + unrealized capital P&L (excluding dividends).
    pub fn total_pnl(&self) -> Decimal {
        self.total_realized_pnl + self.total_unrealized_pnl
    }

    /// Full portfolio return: realized P&L + unrealized P&L + net dividends.
    pub fn total_return(&self) -> Decimal {
        self.total_realized_pnl + self.total_unrealized_pnl + self.total_net_dividends()
    }

    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }
}
