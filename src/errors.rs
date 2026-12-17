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
