//! Phase 8B Feature #6 domain types: Intra-Trial Toxicity Cliff, AE-vs-LoE
//! Dropout Asymmetry, Target-Organ Overlap (Open Targets + FAERS), and
//! User-Pinned Curated Control Stress Tester.
//!
//! Pure data definitions only — zero I/O or business logic.

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::protocol_forensics::{ForensicsSeverity, RiskTier};
use crate::ids::{ClinicalTrialId, ControlBenchmarkId, DrugProgramId, TrialReadoutId};

/// Per-arm intra-trial disposition, adverse event, baseline, and efficacy slice.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ArmSafetySlice {
    pub arm_name: String,
    #[serde(default)]
    pub dose_label: Option<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub dose_numeric: Option<Decimal>,
    #[serde(default)]
    pub dose_unit: Option<String>,
    #[serde(default)]
    pub started_n: Option<i64>,
    #[serde(default)]
    pub completed_n: Option<i64>,
    #[serde(default)]
    pub ae_dropout_n: Option<i64>,
    #[serde(default)]
    pub lack_of_efficacy_dropout_n: Option<i64>,
    #[serde(default)]
    pub other_dropout_n: Option<i64>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ae_dropout_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub loe_dropout_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub sae_rate_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub other_ae_rate_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub mortality_rate_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub efficacy_value: Option<Decimal>,
    #[serde(default)]
    pub efficacy_unit: Option<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub baseline_age_mean: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub baseline_female_pct: Option<Decimal>,
}

/// Persisted structured safety & disposition profile parsed from CT.gov `resultsSection`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialSafetyProfile {
    pub trial_id: ClinicalTrialId,
    pub nct_id: String,
    #[serde(default)]
    pub arms: Vec<ArmSafetySlice>,
    #[serde(default)]
    pub sae_terms: Vec<String>,
    pub source: String,
    pub fetched_at: DateTime<Utc>,
}

/// Category of intra-trial safety / disposition forensic signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SafetyForensicsFlagKind {
    ToxicityCliff,
    NonMonotonicDoseResponse,
    AeDropoutAsymmetry,
    LoeDropoutSurge,
    BaselineArmImbalance,
    TargetOrganOverlap,
}

impl SafetyForensicsFlagKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ToxicityCliff => "toxicity_cliff",
            Self::NonMonotonicDoseResponse => "non_monotonic_dose_response",
            Self::AeDropoutAsymmetry => "ae_dropout_asymmetry",
            Self::LoeDropoutSurge => "loe_dropout_surge",
            Self::BaselineArmImbalance => "baseline_arm_imbalance",
            Self::TargetOrganOverlap => "target_organ_overlap",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SafetyForensicsFlag {
    pub kind: SafetyForensicsFlagKind,
    pub severity: ForensicsSeverity,
    pub title: String,
    pub detail: String,
}

/// Top adverse reaction count returned by a lightweight openFDA FAERS count query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FaersReactionCount {
    pub term: String,
    pub count: u64,
}

/// User-pinned external Standard-of-Care or peer-trial control benchmark.
/// Control stress testing runs strictly against user-pinned benchmarks to avoid
/// automated CT.gov cross-trial reporting bias.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuratedControlBenchmark {
    pub id: ControlBenchmarkId,
    pub program_id: DrugProgramId,
    pub label: String,
    #[serde(default)]
    pub source_citation: String,
    pub endpoint_name: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub timepoint_weeks: Option<Decimal>,
    #[serde(default)]
    pub line_of_therapy: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub control_rate_or_mean: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub control_sd: Option<Decimal>,
    pub control_n: i64,
    pub is_binary_rate: bool,
    pub higher_is_better: bool,
    pub created_at: DateTime<Utc>,
}

/// Statistical test method applied in a curated control stress test.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlStressTestMethod {
    TwoProportionZ,
    WelchT,
    InsufficientData,
}

/// Verdict summarizing whether an active readout survives substitution of a curated SoC control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlStressVerdict {
    Holds,
    Weakens,
    FlipsNegative,
    InsufficientData,
}

/// Recomputed statistical stress test against one user-pinned [`CuratedControlBenchmark`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlStressTestResult {
    pub benchmark_id: ControlBenchmarkId,
    pub benchmark_label: String,
    pub readout_id: TrialReadoutId,
    pub endpoint_name: String,
    pub active_arm_name: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub active_value: Decimal,
    pub active_n: i64,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub trial_control_value: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str")]
    pub curated_control_value: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub delta_vs_curated: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub recomputed_p_value: Option<Decimal>,
    pub test_method: ControlStressTestMethod,
    pub flips_significance: bool,
    pub verdict: ControlStressVerdict,
    pub summary: String,
}

/// Response envelope for `GET /api/trials/{id}/safety-forensics`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialSafetyForensicsResponse {
    pub trial_id: ClinicalTrialId,
    pub nct_id: String,
    #[serde(default)]
    pub program_id: Option<DrugProgramId>,
    pub has_structured_safety: bool,
    #[serde(default)]
    pub arms: Vec<ArmSafetySlice>,
    #[serde(default)]
    pub flags: Vec<SafetyForensicsFlag>,
    #[serde(default)]
    pub faers_top_reactions: Vec<FaersReactionCount>,
    #[serde(default)]
    pub overlapping_organs: Vec<String>,
    #[serde(default)]
    pub curated_benchmarks: Vec<CuratedControlBenchmark>,
    #[serde(default)]
    pub control_stress_tests: Vec<ControlStressTestResult>,
    pub overall_risk_tier: RiskTier,
    pub summary: String,
}
