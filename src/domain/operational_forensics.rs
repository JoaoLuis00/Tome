//! Phase 8A domain types: Zero-Cost Operational Distress Convergence (Feature #7a).
//!
//! Pure data definitions only — zero I/O or business logic.

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::ids::AssetId;

string_enum! {
    pub enum OperationalClusterKind {
        GovernanceTrialDrift => ("governance_trial_drift", "Governance + Trial Drift"),
        SerialSlippageShelf => ("serial_slippage_shelf", "Serial Slippage + Shelf Filing"),
        SmartMoneyFlightWeakTrial => ("smart_money_flight_weak_trial", "Smart-Money Flight into Weak Trial"),
    }
    no_display;
}

string_enum! {
    #[derive(PartialOrd, Ord)]
    pub enum DistressLevel {
        Medium => "medium",
        High => "high",
    }
    no_display;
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
