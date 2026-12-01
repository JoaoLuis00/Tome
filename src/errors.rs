//! Top-level error composition across all layers.

use thiserror::Error;

pub use crate::app::storage::StorageError;
pub use crate::domain::errors::{AssetError, DomainError, TransactionError};
pub use crate::engine::errors::EngineError;
pub use crate::market_data::MarketDataError;

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    Domain(#[from] DomainError),

    #[error(transparent)]
    Engine(#[from] EngineError),

    #[error(transparent)]
    MarketData(#[from] MarketDataError),

    #[error(transparent)]
    Storage(#[from] StorageError),
}

impl From<TransactionError> for Error {
    fn from(err: TransactionError) -> Self {
        Error::Domain(DomainError::Transaction(err))
    }
}

impl From<AssetError> for Error {
    fn from(err: AssetError) -> Self {
        Error::Domain(DomainError::Asset(err))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transaction_errors_widen_to_top_level_error() {
        let err: Error = TransactionError::NonPositiveQuantity.into();
        assert!(matches!(
            err,
            Error::Domain(DomainError::Transaction(
                TransactionError::NonPositiveQuantity
            ))
        ));
        assert_eq!(err.to_string(), "quantity must be positive");
    }

    #[test]
    fn storage_errors_widen_to_top_level_error() {
        let err: Error = StorageError::InvalidData("bad row".into()).into();
        assert!(matches!(err, Error::Storage(StorageError::InvalidData(_))));
        assert_eq!(err.to_string(), "invalid stored data: bad row");
    }
}
