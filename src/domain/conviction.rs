//! Phase 8C Feature #8a domain types: Causal 4-Factor Conviction Tree
//! (`P(Success) = P(H_bio) * P(H_drug) * P(H_trial) * P(H_reg)`),
//! append-only `HypothesisUpdateRecord` audit log, what-if simulation,
//! and Coarse Brier Calibration Scorecard (`N >= 10` gated).
//!
//! Pure data definitions only — zero I/O or business logic.

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::target_biology::TargetActionType;
use crate::ids::{BiologicalTargetId, DrugProgramId, HypothesisUpdateId, MoaHypothesisId};

string_enum! {
    /// One of the four multiplicative causal factors in Tome's PoS decomposition.
    #[derive(PartialOrd, Ord)]
    pub enum CausalFactorKey {
        HBio => ("h_bio", "Target Biology (H_bio)") | "bio" | "biology",
        HDrug => ("h_drug", "Drug / Modality (H_drug)") | "drug" | "modality",
        HTrial => ("h_trial", "Trial Execution (H_trial)") | "trial",
        HReg => ("h_reg", "Regulatory / CMC (H_reg)") | "reg" | "regulatory",
    }
    all;
    from_str: "unknown causal factor key";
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

string_enum! {
    /// Coarse calibration scorecard bucket key.
    pub enum CalibrationBucketKey {
        Global => ("global", "Global"),
        Early => ("early", "Early (Preclin / Ph1–2)"),
        Pivotal => ("pivotal", "Pivotal (Ph2/3–Filed)"),
        Oncology => ("oncology", "Oncology"),
        NonOncology => ("non_oncology", "Non-Oncology"),
    }
    all;
    no_display;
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
