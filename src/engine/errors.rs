use rust_decimal::Decimal;
use thiserror::Error;

use crate::domain::asset::Currency;
use crate::domain::errors::DomainError;
use crate::ids::AssetId;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum EngineError {
    #[error("missing asset metadata for asset {0}")]
    MissingAsset(AssetId),

    #[error("no market data available for asset {0}")]
    MissingMarketData(AssetId),

    #[error("no FX rate available to convert {from} -> {to}")]
    MissingFxRate { from: Currency, to: Currency },

    #[error("asset {asset_id} oversold: tried to sell {attempted} with only {held} held")]
    OversoldAsset {
        asset_id: AssetId,
        held: Decimal,
        attempted: Decimal,
    },

    #[error(transparent)]
    Domain(#[from] DomainError),
}
