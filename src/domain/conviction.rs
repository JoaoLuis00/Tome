//! Phase 8C Feature #8a domain types: Causal 4-Factor Conviction Tree
//! (`P(Success) = P(H_bio) * P(H_drug) * P(H_trial) * P(H_reg)`),
//! append-only `HypothesisUpdateRecord` audit log, what-if simulation,
//! and Coarse Brier Calibration Scorecard (`N >= 10` gated).
//!
//! Pure data definitions only — zero I/O or business logic.

use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::target_biology::TargetActionType;
use crate::ids::{BiologicalTargetId, DrugProgramId, HypothesisUpdateId, MoaHypothesisId};

/// One of the four multiplicative causal factors in Tome's PoS decomposition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CausalFactorKey {
    HBio,
    HDrug,
    HTrial,
    HReg,
}

impl CausalFactorKey {
    pub const ALL: [CausalFactorKey; 4] = [Self::HBio, Self::HDrug, Self::HTrial, Self::HReg];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::HBio => "h_bio",
            Self::HDrug => "h_drug",
            Self::HTrial => "h_trial",
            Self::HReg => "h_reg",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::HBio => "Target Biology (H_bio)",
            Self::HDrug => "Drug / Modality (H_drug)",
            Self::HTrial => "Trial Execution (H_trial)",
            Self::HReg => "Regulatory / CMC (H_reg)",
        }
    }
}

impl fmt::Display for CausalFactorKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CausalFactorKey {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "h_bio" | "bio" | "biology" => Ok(Self::HBio),
            "h_drug" | "drug" | "modality" => Ok(Self::HDrug),
            "h_trial" | "trial" => Ok(Self::HTrial),
            "h_reg" | "reg" | "regulatory" => Ok(Self::HReg),
            other => Err(format!("unknown causal factor key: {other}")),
        }
    }
}

/// Persisted 4-factor causal hypothesis for a program (with `H_bio` keyed by
/// `(target_id, action_type, disease_cluster)` for cross-program sharing).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoaHypothesis {
    pub id: MoaHypothesisId,
    #[serde(default)]
    pub program_id: Option<DrugProgramId>,
    #[serde(default)]
    pub target_id: Option<BiologicalTargetId>,
    #[serde(default)]
    pub action_type: Option<TargetActionType>,
    #[serde(default)]
    pub disease_cluster: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub h_bio_prob: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub h_drug_prob: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub h_trial_prob: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub h_reg_prob: Decimal,
    pub updated_at: DateTime<Utc>,
}

/// Append-only audit record for a bounded log-odds update applied to one causal factor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HypothesisUpdateRecord {
    pub id: HypothesisUpdateId,
    pub hypothesis_id: MoaHypothesisId,
    pub factor_key: CausalFactorKey,
    #[serde(with = "rust_decimal::serde::str")]
    pub delta_log_odds: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub prior_prob: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub posterior_prob: Decimal,
    pub event_label: String,
    #[serde(default)]
    pub rationale: String,
    pub created_at: DateTime<Utc>,
}

/// Evaluated causal factor node in a program's 4-factor conviction tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CausalFactorNode {
    pub factor_key: CausalFactorKey,
    pub label: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub probability: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub probability_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub evidence_delta_log_odds: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub bottleneck_rnpv_sensitivity: Decimal,
    pub is_top_bottleneck: bool,
    pub is_shared_biology: bool,
    #[serde(default)]
    pub evidence_notes: Vec<String>,
}

/// API response for `GET /api/programs/{id}/conviction-tree`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConvictionTreeResponse {
    pub program_id: DrugProgramId,
    pub hypothesis_id: MoaHypothesisId,
    #[serde(with = "rust_decimal::serde::str")]
    pub composite_pos_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub evidence_pos_pct: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub manual_pos_pct: Option<Decimal>,
    pub top_bottleneck: CausalFactorKey,
    pub top_bottleneck_summary: String,
    pub factors: Vec<CausalFactorNode>,
    #[serde(default)]
    pub recent_updates: Vec<HypothesisUpdateRecord>,
}

/// API response for `POST /api/hypotheses/{id}/what-if`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhatIfSimulationResponse {
    pub hypothesis_id: MoaHypothesisId,
    #[serde(with = "rust_decimal::serde::str")]
    pub before_pos_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub after_pos_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub delta_pp: Decimal,
    pub factors: Vec<CausalFactorNode>,
    #[serde(default)]
    pub persisted_update: Option<HypothesisUpdateRecord>,
}

/// Coarse calibration scorecard bucket key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalibrationBucketKey {
    Global,
    Early,
    Pivotal,
    Oncology,
    NonOncology,
}

impl CalibrationBucketKey {
    pub const ALL: [CalibrationBucketKey; 5] = [
        Self::Global,
        Self::Early,
        Self::Pivotal,
        Self::Oncology,
        Self::NonOncology,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Early => "early",
            Self::Pivotal => "pivotal",
            Self::Oncology => "oncology",
            Self::NonOncology => "non_oncology",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Global => "Global",
            Self::Early => "Early (Preclin / Ph1–2)",
            Self::Pivotal => "Pivotal (Ph2/3–Filed)",
            Self::Oncology => "Oncology",
            Self::NonOncology => "Non-Oncology",
        }
    }
}

/// One coarse bucket in the Brier Calibration Scorecard (`N >= 10` gated).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalibrationBucket {
    pub bucket: CalibrationBucketKey,
    pub label: String,
    pub resolved_count: usize,
    pub is_unlocked: bool,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub manual_brier: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub evidence_brier: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub skill_delta: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub hit_rate_pct: Option<Decimal>,
}

/// API response for `GET /api/research/calibration-scorecard`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalibrationScorecardResponse {
    pub min_required_n: usize,
    pub total_resolved: usize,
    pub is_unlocked: bool,
    pub buckets: Vec<CalibrationBucket>,
}
