//! Phase 8A domain types: Pre-Catalyst Kill-Switch TPP Rubric & Goalpost-Drift
//! Detector (Feature #8b).
//!
//! Pure data definitions only — zero I/O or business logic.

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::ids::{
    AssetId, CatalystId, CatalystRubricId, ClinicalTrialId, DrugProgramId, RubricRevisionId,
    TrialReadoutId,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RubricVerdict {
    #[default]
    Pending,
    ThesisConfirmed,
    MixedBoundary,
    KillSwitchTripped,
}

impl RubricVerdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::ThesisConfirmed => "thesis_confirmed",
            Self::MixedBoundary => "mixed_boundary",
            Self::KillSwitchTripped => "kill_switch_tripped",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => "Pending Readout",
            Self::ThesisConfirmed => "Thesis Confirmed",
            Self::MixedBoundary => "Mixed / Boundary",
            Self::KillSwitchTripped => "Kill-Switch Tripped",
        }
    }
}

/// Pre-catalyst Target Product Profile (TPP) & Kill-Switch rubric locked before readout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalystKillSwitchRubric {
    pub id: CatalystRubricId,
    pub catalyst_id: CatalystId,
    pub asset_id: AssetId,
    pub program_id: Option<DrugProgramId>,
    pub trial_id: Option<ClinicalTrialId>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub min_delta_pp: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub max_hr: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub max_p_value: Option<Decimal>,
    pub require_itt: bool,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub max_sae_rate_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub max_ae_discontinuation_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub max_dropout_imbalance_pp: Option<Decimal>,
    pub action_on_hit: String,
    pub action_on_mixed: String,
    pub action_on_kill: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub locked_manual_pos_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub locked_evidence_pos_pct: Option<Decimal>,
    pub notes: String,
    pub locked_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Append-only audit revision recorded whenever a locked rubric is mutated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RubricRevision {
    pub id: RubricRevisionId,
    pub rubric_id: CatalystRubricId,
    pub catalyst_id: CatalystId,
    pub changed_at: DateTime<Utc>,
    pub summary: String,
    #[serde(rename = "is_softening")]
    pub softened_threshold: bool,
    pub days_before_catalyst: Option<i64>,
    pub post_readout: bool,
    pub diff_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RubricBreach {
    pub metric: String,
    pub threshold: String,
    pub observed: String,
    pub detail: String,
    pub severity: String,
}

/// Deterministic evaluation of a locked rubric against its linked trial readout + revision log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RubricEvaluation {
    pub verdict: RubricVerdict,
    pub readout_id: Option<TrialReadoutId>,
    pub readout_title: Option<String>,
    #[serde(default)]
    pub breaches: Vec<RubricBreach>,
    pub goalpost_drift_detected: bool,
    #[serde(default)]
    pub drift_reasons: Vec<String>,
}

/// Dossier-friendly summary of a catalyst kill-switch rubric and its evaluation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DossierRubricSummary {
    pub catalyst_title: String,
    pub rubric: CatalystKillSwitchRubric,
    pub evaluation: RubricEvaluation,
}
