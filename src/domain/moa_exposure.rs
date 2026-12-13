//! Phase 8A domain types: Portfolio MoA Concentration, Structural Biological Overlap,
//! Biological Shock Stress Testing, and Pre-Trade Overlap Guardrails.
//!
//! Pure data definitions only — zero I/O or business logic.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::ids::{AssetId, CatalystId, PortfolioId};

/// Aggregated NAV exposure along a single biological or modality dimension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoaExposureBucket {
    pub key: String,
    pub label: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub nav_usd: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub nav_pct: Decimal,
    #[serde(default)]
    pub asset_ids: Vec<AssetId>,
    #[serde(default)]
    pub tickers: Vec<String>,
}

/// Upcoming direct or indirect (unheld rival sharing a held target) catalyst event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalystWindowEvent {
    pub catalyst_id: CatalystId,
    pub asset_id: AssetId,
    pub ticker: String,
    pub title: String,
    pub target_date: NaiveDate,
    pub days_until: i64,
    pub date_label: String,
    pub is_rival_indirect: bool,
    #[serde(default)]
    pub shared_targets: Vec<String>,
    #[serde(with = "rust_decimal::serde::str")]
    pub nav_at_risk_pct: Decimal,
}

/// Portfolio NAV exposed to catalysts within a single rolling horizon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalystWindowSummary {
    pub horizon_days: i64,
    #[serde(with = "rust_decimal::serde::str")]
    pub direct_nav_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub indirect_rival_nav_pct: Decimal,
    #[serde(default)]
    pub events: Vec<CatalystWindowEvent>,
}

/// 30 / 90 / 180-day direct and indirect catalyst exposure breakdown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalystExposureWindows {
    pub days_30: CatalystWindowSummary,
    pub days_90: CatalystWindowSummary,
    pub days_180: CatalystWindowSummary,
}

/// Deterministic structural biological overlap between two held biotech assets.
/// Opposite `TargetActionType` pairs (e.g., Agonist vs Antagonist) yield `0.00` overlap
/// and set `opposite_action_neutralized = true`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BiologicalOverlapPair {
    pub asset_a_id: AssetId,
    pub ticker_a: String,
    pub asset_b_id: AssetId,
    pub ticker_b: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub overlap_score: Decimal,
    pub reason: String,
    #[serde(default)]
    pub shared_targets: Vec<String>,
    #[serde(default)]
    pub shared_pathways: Vec<String>,
    pub opposite_action_neutralized: bool,
}

/// Full portfolio MoA concentration, effective independent bets, and overlap report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortfolioMoaExposure {
    pub portfolio_id: PortfolioId,
    #[serde(with = "rust_decimal::serde::str")]
    pub total_nav_usd: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub biotech_nav_usd: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub biotech_nav_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub effective_independent_bets: Decimal,
    pub nominal_biotech_count: usize,
    #[serde(default)]
    pub by_target: Vec<MoaExposureBucket>,
    #[serde(default)]
    pub by_pathway: Vec<MoaExposureBucket>,
    #[serde(default)]
    pub by_modality: Vec<MoaExposureBucket>,
    #[serde(default)]
    pub by_ta: Vec<MoaExposureBucket>,
    pub catalyst_windows: CatalystExposureWindows,
    #[serde(default)]
    pub overlap_pairs: Vec<BiologicalOverlapPair>,
}

/// Deterministic biological shock scenario selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BiologicalShockKind {
    TargetFailure,
    ModalityWarning,
    RivalReadoutMiss,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BiologicalShockSpec {
    pub kind: BiologicalShockKind,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShockAffectedHolding {
    pub asset_id: AssetId,
    pub ticker: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub current_value_usd: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub drawdown_usd: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub drawdown_pct: Decimal,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BiologicalShockResult {
    pub shock_label: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub total_drawdown_usd: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub total_drawdown_pct: Decimal,
    #[serde(default)]
    pub affected_holdings: Vec<ShockAffectedHolding>,
}

/// Pre-trade biological overlap guardrail result returned for `TradeModal`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TradeMoaOverlapCheck {
    pub asset_id: AssetId,
    pub symbol: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub proposed_weight_pct: Decimal,
    pub has_warning: bool,
    pub warning_summary: Option<String>,
    #[serde(default)]
    pub overlapping_targets: Vec<String>,
    #[serde(default)]
    pub overlapping_pathways: Vec<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub projected_target_nav_pct: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str")]
    pub projected_effective_bets: Decimal,
}
