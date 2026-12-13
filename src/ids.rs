use core::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AssetId(Uuid);

impl AssetId {
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl Default for AssetId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for AssetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl FromStr for AssetId {
    type Err = uuid::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Ok(Self(Uuid::from_str(value)?))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PortfolioId(Uuid);

impl PortfolioId {
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl Default for PortfolioId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for PortfolioId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl FromStr for PortfolioId {
    type Err = uuid::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Ok(Self(Uuid::from_str(value)?))
    }
}

/// Time-ordered UUIDv7 so sorting transactions by `(date, id)` deterministically
/// orders same-day entries by creation time. Must use `Uuid::now_v7()` (shared
/// monotonic counter) rather than `NoContext`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TransactionId(Uuid);

impl TransactionId {
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl Default for TransactionId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for TransactionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl FromStr for TransactionId {
    type Err = uuid::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Ok(Self(Uuid::from_str(value)?))
    }
}

macro_rules! define_uuid_id {
    ($name:ident) => {
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
        )]
        pub struct $name(Uuid);

        impl $name {
            pub fn new() -> Self {
                Self(Uuid::now_v7())
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }

        impl FromStr for $name {
            type Err = uuid::Error;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                Ok(Self(Uuid::from_str(value)?))
            }
        }
    };
}

define_uuid_id!(WatchlistId);
define_uuid_id!(ResearchNoteId);
define_uuid_id!(AnalystRatingId);
define_uuid_id!(DrugProgramId);
define_uuid_id!(ClinicalTrialId);
define_uuid_id!(CatalystId);
define_uuid_id!(TrackedFundId);
define_uuid_id!(FundFilingId);
define_uuid_id!(NotificationChannelId);
define_uuid_id!(ResearchAlertId);
define_uuid_id!(TrialRevisionId);
define_uuid_id!(BiologicalTargetId);
define_uuid_id!(LiteraturePaperId);
define_uuid_id!(TrialReadoutId);
define_uuid_id!(FdaLabelId);
define_uuid_id!(CatalystRubricId);
define_uuid_id!(RubricRevisionId);
define_uuid_id!(ProtocolComparisonId);
define_uuid_id!(ControlBenchmarkId);
define_uuid_id!(MoaHypothesisId);
define_uuid_id!(HypothesisUpdateId);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transaction_ids_are_time_ordered() {
        let ids: Vec<TransactionId> = (0..1_000).map(|_| TransactionId::new()).collect();

        for pair in ids.windows(2) {
            assert!(
                pair[0] < pair[1],
                "ids must be strictly increasing in creation order, got {} then {}",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn ids_round_trip_through_string_and_json() {
        let asset = AssetId::new();
        let portfolio = PortfolioId::new();
        let tx = TransactionId::new();

        assert_eq!(asset.to_string().parse::<AssetId>().unwrap(), asset);
        assert_eq!(
            portfolio.to_string().parse::<PortfolioId>().unwrap(),
            portfolio
        );
        assert_eq!(tx.to_string().parse::<TransactionId>().unwrap(), tx);

        let json = serde_json::to_string(&asset).unwrap();
        assert_eq!(serde_json::from_str::<AssetId>(&json).unwrap(), asset);
    }
}
