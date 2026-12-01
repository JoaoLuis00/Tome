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
        #[serde(default, with = "rust_decimal::serde::str")]
        fee: Decimal,
    },
    Sell {
        #[serde(with = "rust_decimal::serde::str")]
        quantity: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        price: Decimal,
        #[serde(default, with = "rust_decimal::serde::str")]
        fee: Decimal,
    },
    Dividend {
        #[serde(with = "rust_decimal::serde::str")]
        amount: Decimal,
        #[serde(default, with = "rust_decimal::serde::str")]
        tax: Decimal,
    },
    Split {
        #[serde(with = "rust_decimal::serde::str")]
        ratio: Decimal,
    },
}

impl TransactionType {
    pub fn buy(quantity: Decimal, price: Decimal) -> Result<Self, TransactionError> {
        Self::buy_with_fee(quantity, price, Decimal::ZERO)
    }

    pub fn buy_with_fee(
        quantity: Decimal,
        price: Decimal,
        fee: Decimal,
    ) -> Result<Self, TransactionError> {
        Self::validate_trade(quantity, price, fee)?;
        Ok(Self::Buy {
            quantity,
            price,
            fee,
        })
    }

    pub fn sell(quantity: Decimal, price: Decimal) -> Result<Self, TransactionError> {
        Self::sell_with_fee(quantity, price, Decimal::ZERO)
    }

    pub fn sell_with_fee(
        quantity: Decimal,
        price: Decimal,
        fee: Decimal,
    ) -> Result<Self, TransactionError> {
        Self::validate_trade(quantity, price, fee)?;
        Ok(Self::Sell {
            quantity,
            price,
            fee,
        })
    }

    pub fn dividend(amount: Decimal, tax: Decimal) -> Result<Self, TransactionError> {
        Self::validate_dividend(amount, tax)?;
        Ok(Self::Dividend { amount, tax })
    }

    pub fn split(ratio: Decimal) -> Result<Self, TransactionError> {
        if ratio <= Decimal::ZERO {
            return Err(TransactionError::NonPositiveSplitRatio);
        }
        Ok(Self::Split { ratio })
    }

    fn validate_trade(
        quantity: Decimal,
        price: Decimal,
        fee: Decimal,
    ) -> Result<(), TransactionError> {
        if quantity <= Decimal::ZERO {
            return Err(TransactionError::NonPositiveQuantity);
        }
        if price <= Decimal::ZERO {
            return Err(TransactionError::NonPositivePrice);
        }
        if fee < Decimal::ZERO {
            return Err(TransactionError::NegativeFee);
        }
        Ok(())
    }

    fn validate_dividend(amount: Decimal, tax: Decimal) -> Result<(), TransactionError> {
        if amount <= Decimal::ZERO {
            return Err(TransactionError::NonPositiveAmount);
        }
        if tax < Decimal::ZERO {
            return Err(TransactionError::NegativeTax);
        }
        if tax > amount {
            return Err(TransactionError::TaxExceedsDividend);
        }
        Ok(())
    }

    fn validate_self(&self) -> Result<(), TransactionError> {
        match *self {
            Self::Buy {
                quantity,
                price,
                fee,
            }
            | Self::Sell {
                quantity,
                price,
                fee,
            } => Self::validate_trade(quantity, price, fee),
            Self::Dividend { amount, tax } => Self::validate_dividend(amount, tax),
            Self::Split { ratio } => {
                if ratio <= Decimal::ZERO {
                    return Err(TransactionError::NonPositiveSplitRatio);
                }
                Ok(())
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
    /// Optional historical FX rate from the asset's native currency to the
    /// portfolio's base currency on `date`. When absent, the engine falls back
    /// to the spot FX rate provided at valuation time.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    fx_rate: Option<Decimal>,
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
            fx_rate: None,
            notes,
        })
    }

    pub fn with_fx_rate(mut self, rate: Decimal) -> Result<Self, TransactionError> {
        if rate <= Decimal::ZERO {
            return Err(TransactionError::NonPositiveFxRate);
        }
        self.fx_rate = Some(rate);
        Ok(self)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn from_stored(
        id: TransactionId,
        portfolio_id: PortfolioId,
        asset_id: AssetId,
        date: NaiveDate,
        transaction_type: TransactionType,
        fx_rate: Option<Decimal>,
        notes: Option<String>,
    ) -> Self {
        Self {
            id,
            portfolio_id,
            asset_id,
            date,
            transaction_type,
            fx_rate,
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

    pub fn fx_rate(&self) -> Option<Decimal> {
        self.fx_rate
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
    fn buy_and_sell_reject_invalid_values() {
        assert_eq!(
            TransactionType::buy(Decimal::ZERO, dec!(100)),
            Err(TransactionError::NonPositiveQuantity)
        );
        assert_eq!(
            TransactionType::buy(dec!(10), Decimal::ZERO),
            Err(TransactionError::NonPositivePrice)
        );
        assert_eq!(
            TransactionType::buy_with_fee(dec!(10), dec!(100), dec!(-1)),
            Err(TransactionError::NegativeFee)
        );
        assert_eq!(
            TransactionType::sell_with_fee(dec!(10), dec!(100), dec!(-0.5)),
            Err(TransactionError::NegativeFee)
        );
    }

    #[test]
    fn dividend_and_split_validate_inputs() {
        assert_eq!(
            TransactionType::dividend(Decimal::ZERO, Decimal::ZERO),
            Err(TransactionError::NonPositiveAmount)
        );
        assert_eq!(
            TransactionType::dividend(dec!(10), dec!(-1)),
            Err(TransactionError::NegativeTax)
        );
        assert_eq!(
            TransactionType::dividend(dec!(10), dec!(15)),
            Err(TransactionError::TaxExceedsDividend)
        );
        assert_eq!(
            TransactionType::split(Decimal::ZERO),
            Err(TransactionError::NonPositiveSplitRatio)
        );
        assert_eq!(
            TransactionType::split(dec!(-2)),
            Err(TransactionError::NonPositiveSplitRatio)
        );
    }

    #[test]
    fn fx_rate_must_be_positive() {
        let tx = Transaction::new(
            PortfolioId::new(),
            AssetId::new(),
            date(),
            TransactionType::buy(dec!(1), dec!(100)).unwrap(),
            None,
        )
        .unwrap();

        assert_eq!(
            tx.clone().with_fx_rate(Decimal::ZERO),
            Err(TransactionError::NonPositiveFxRate)
        );
        assert_eq!(
            tx.with_fx_rate(dec!(1.08)).unwrap().fx_rate(),
            Some(dec!(1.08))
        );
    }

    #[test]
    fn new_propagates_validation_failures() {
        let bad = TransactionType::Buy {
            quantity: Decimal::ZERO,
            price: dec!(100),
            fee: Decimal::ZERO,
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
    fn all_transaction_variants_round_trip_through_json() {
        let portfolio = PortfolioId::new();
        let asset = AssetId::new();
        let samples = [
            Transaction::new(
                portfolio,
                asset,
                date(),
                TransactionType::buy_with_fee(dec!(3.12345678), dec!(149.99), dec!(1.25)).unwrap(),
                Some("buy".to_string()),
            )
            .unwrap()
            .with_fx_rate(dec!(1.085))
            .unwrap(),
            Transaction::new(
                portfolio,
                asset,
                date(),
                TransactionType::dividend(dec!(42.50), dec!(6.38)).unwrap(),
                None,
            )
            .unwrap(),
            Transaction::new(
                portfolio,
                asset,
                date(),
                TransactionType::split(dec!(10)).unwrap(),
                None,
            )
            .unwrap(),
        ];

        for tx in samples {
            let json = serde_json::to_string(&tx).unwrap();
            let decoded: Transaction = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, tx);
        }
    }
}
