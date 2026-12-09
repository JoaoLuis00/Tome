//! Phase 8A domain types: Zero-Cost Operational Distress Convergence (Feature #7a).
//!
//! Pure data definitions only — zero I/O or business logic.

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::ids::AssetId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationalClusterKind {
    GovernanceTrialDrift,
    SerialSlippageShelf,
    SmartMoneyFlightWeakTrial,
}

impl OperationalClusterKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::GovernanceTrialDrift => "governance_trial_drift",
            Self::SerialSlippageShelf => "serial_slippage_shelf",
            Self::SmartMoneyFlightWeakTrial => "smart_money_flight_weak_trial",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::GovernanceTrialDrift => "Governance + Trial Drift",
            Self::SerialSlippageShelf => "Serial Slippage + Shelf Filing",
            Self::SmartMoneyFlightWeakTrial => "Smart-Money Flight into Weak Trial",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DistressLevel {
    Medium,
    High,
}

impl DistressLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationalSignalEvidence {
    pub source: String,
    pub date: NaiveDate,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationalConvergenceCluster {
    pub kind: OperationalClusterKind,
    pub severity: DistressLevel,
    pub title: String,
    pub summary: String,
    pub window_start: NaiveDate,
    pub window_end: NaiveDate,
    pub window_days: i64,
    pub fingerprint: String,
    #[serde(default)]
    pub evidence: Vec<String>,
    #[serde(default)]
    pub signals: Vec<OperationalSignalEvidence>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Material8kItem {
    pub accession_number: String,
    pub filing_date: NaiveDate,
    pub item_code: String,
    pub item_label: String,
    pub sec_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationalForensicsReport {
    pub asset_id: AssetId,
    pub distress_level: Option<DistressLevel>,
    #[serde(default)]
    pub clusters: Vec<OperationalConvergenceCluster>,
    #[serde(default)]
    pub recent_material_8k_items: Vec<Material8kItem>,
}
