use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::position::PositionValuation;

/// Point-in-time valuation of a portfolio, regenerated on demand from history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortfolioSnapshot {
    generated_at: DateTime<Utc>,
    positions: Vec<PositionValuation>,
    #[serde(with = "rust_decimal::serde::str")]
    total_cost_basis: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    total_market_value: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    total_realized_pnl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    total_unrealized_pnl: Decimal,
}

impl PortfolioSnapshot {
    pub fn new(
        generated_at: DateTime<Utc>,
        positions: Vec<PositionValuation>,
        total_cost_basis: Decimal,
        total_market_value: Decimal,
        total_realized_pnl: Decimal,
        total_unrealized_pnl: Decimal,
    ) -> Self {
        Self {
            generated_at,
            positions,
            total_cost_basis,
            total_market_value,
            total_realized_pnl,
            total_unrealized_pnl,
        }
    }

    pub fn generated_at(&self) -> DateTime<Utc> {
        self.generated_at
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

    pub fn total_pnl(&self) -> Decimal {
        self.total_realized_pnl + self.total_unrealized_pnl
    }

    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }
}
