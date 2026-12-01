use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::errors::TransactionError;
use crate::ids::{AssetId, PortfolioId, TransactionId};

/// Data-carrying enum so each event type carries only the fields it needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TransactionType {
    Buy {
        #[serde(with = "rust_decimal::serde::str")]
        quantity: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        price: Decimal,
    },
    Sell {
        #[serde(with = "rust_decimal::serde::str")]
        quantity: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        price: Decimal,
    },
}

impl TransactionType {
    pub fn buy(quantity: Decimal, price: Decimal) -> Result<Self, TransactionError> {
        Self::validate(quantity, price)?;
        Ok(Self::Buy { quantity, price })
    }

    pub fn sell(quantity: Decimal, price: Decimal) -> Result<Self, TransactionError> {
        Self::validate(quantity, price)?;
        Ok(Self::Sell { quantity, price })
    }

    fn validate(quantity: Decimal, price: Decimal) -> Result<(), TransactionError> {
        if quantity <= Decimal::ZERO {
            return Err(TransactionError::NonPositiveQuantity);
        }
        if price <= Decimal::ZERO {
            return Err(TransactionError::NonPositivePrice);
        }
        Ok(())
    }

    fn validate_self(&self) -> Result<(), TransactionError> {
        match self {
            Self::Buy { quantity, price } | Self::Sell { quantity, price } => {
                Self::validate(*quantity, *price)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transaction {
    id: TransactionId,
    portfolio_id: PortfolioId,
    asset_id: AssetId,
    date: NaiveDate,
    transaction_type: TransactionType,
    notes: Option<String>,
}

impl Transaction {
    pub fn new(
        portfolio_id: PortfolioId,
        asset_id: AssetId,
        date: NaiveDate,
        transaction_type: TransactionType,
        notes: Option<String>,
    ) -> Result<Self, TransactionError> {
        transaction_type.validate_self()?;
        Ok(Self {
            id: TransactionId::new(),
            portfolio_id,
            asset_id,
            date,
            transaction_type,
            notes,
        })
    }

    pub(crate) fn from_stored(
        id: TransactionId,
        portfolio_id: PortfolioId,
        asset_id: AssetId,
        date: NaiveDate,
        transaction_type: TransactionType,
        notes: Option<String>,
    ) -> Self {
        Self {
            id,
            portfolio_id,
            asset_id,
            date,
            transaction_type,
            notes,
        }
    }

    pub fn id(&self) -> TransactionId {
        self.id
    }

    pub fn portfolio_id(&self) -> PortfolioId {
        self.portfolio_id
    }

    pub fn asset_id(&self) -> AssetId {
        self.asset_id
    }

    pub fn date(&self) -> NaiveDate {
        self.date
    }

    pub fn transaction_type(&self) -> &TransactionType {
        &self.transaction_type
    }

    pub fn notes(&self) -> Option<&str> {
        self.notes.as_deref()
    }

    /// Sort key giving deterministic replay order (date, then UUIDv7 creation order).
    pub fn ordering_key(&self) -> (NaiveDate, TransactionId) {
        (self.date, self.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal::dec;

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2024, 1, 15).unwrap()
    }

    #[test]
    fn buy_rejects_non_positive_quantity() {
        assert_eq!(
            TransactionType::buy(Decimal::ZERO, dec!(100)),
            Err(TransactionError::NonPositiveQuantity)
        );
        assert_eq!(
            TransactionType::buy(dec!(-5), dec!(100)),
            Err(TransactionError::NonPositiveQuantity)
        );
    }

    #[test]
    fn buy_rejects_non_positive_price() {
        assert_eq!(
            TransactionType::buy(dec!(10), Decimal::ZERO),
            Err(TransactionError::NonPositivePrice)
        );
    }

    #[test]
    fn sell_applies_the_same_validation_as_buy() {
        assert_eq!(
            TransactionType::sell(dec!(-1), dec!(100)),
            Err(TransactionError::NonPositiveQuantity)
        );
        assert_eq!(
            TransactionType::sell(dec!(1), dec!(-100)),
            Err(TransactionError::NonPositivePrice)
        );
    }

    #[test]
    fn new_propagates_validation_failures() {
        let bad = TransactionType::Buy {
            quantity: Decimal::ZERO,
            price: dec!(100),
        };
        assert_eq!(
            Transaction::new(PortfolioId::new(), AssetId::new(), date(), bad, None),
            Err(TransactionError::NonPositiveQuantity)
        );
    }

    #[test]
    fn same_day_transactions_order_by_creation_time() {
        let portfolio = PortfolioId::new();
        let asset = AssetId::new();
        let transactions: Vec<Transaction> = (0..100)
            .map(|_| {
                Transaction::new(
                    portfolio,
                    asset,
                    date(),
                    TransactionType::buy(dec!(1), dec!(1)).unwrap(),
                    None,
                )
                .unwrap()
            })
            .collect();

        for pair in transactions.windows(2) {
            assert!(pair[0].ordering_key() < pair[1].ordering_key());
        }
    }

    #[test]
    fn transaction_round_trips_through_json_without_float_drift() {
        let tx = Transaction::new(
            PortfolioId::new(),
            AssetId::new(),
            date(),
            TransactionType::buy(dec!(3.12345678), dec!(149.99)).unwrap(),
            Some("test".to_string()),
        )
        .unwrap();

        let json = serde_json::to_string(&tx).unwrap();
        let decoded: Transaction = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, tx);
    }
}
