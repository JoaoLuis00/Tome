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
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub median_follow_up_months: Option<Decimal>,
    #[serde(default)]
    pub dose_reductions_n: Option<i64>,
    #[serde(default)]
    pub dose_interruptions_n: Option<i64>,
    #[serde(default)]
    pub non_pd_consent_withdrawals_n: Option<i64>,
}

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

impl TrialSafetyProfile {
    #[must_use]
    pub fn effective_median_follow_up_months(&self) -> Option<Decimal> {
        let mut vals: Vec<Decimal> = self
            .arms
            .iter()
            .filter_map(|a| a.median_follow_up_months)
            .filter(|&m| m > Decimal::ZERO)
            .collect();
        if vals.is_empty() {
            return None;
        }
        vals.sort();
        let mid = vals.len() / 2;
        if vals.len() % 2 == 1 {
            Some(vals[mid])
        } else {
            Some(((vals[mid - 1] + vals[mid]) / Decimal::from(2)).round_dp(2))
        }
    }

    #[must_use]
    pub fn total_dose_reductions_n(&self) -> Option<i64> {
        let mut any = false;
        let mut sum = 0i64;
        for arm in &self.arms {
            if let Some(n) = arm.dose_reductions_n {
                any = true;
                sum += n.max(0);
            }
        }
        any.then_some(sum)
    }

    #[must_use]
    pub fn total_dose_interruptions_n(&self) -> Option<i64> {
        let mut any = false;
        let mut sum = 0i64;
        for arm in &self.arms {
            if let Some(n) = arm.dose_interruptions_n {
                any = true;
                sum += n.max(0);
            }
        }
        any.then_some(sum)
    }

    #[must_use]
    pub fn total_non_pd_consent_withdrawals_n(&self) -> Option<i64> {
        let mut any = false;
        let mut sum = 0i64;
        for arm in &self.arms {
            if let Some(n) = arm.non_pd_consent_withdrawals_n {
                any = true;
                sum += n.max(0);
            }
        }
        any.then_some(sum)
    }
}

string_enum! {
    pub enum SafetyForensicsFlagKind {
        ToxicityCliff => "toxicity_cliff",
        NonMonotonicDoseResponse => "non_monotonic_dose_response",
        AeDropoutAsymmetry => "ae_dropout_asymmetry",
        LoeDropoutSurge => "loe_dropout_surge",
        BaselineArmImbalance => "baseline_arm_imbalance",
        TargetOrganOverlap => "target_organ_overlap",
        ImmatureSafetyWindow => "immature_safety_window",
    }
    no_display;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SafetyForensicsFlag {
    pub kind: SafetyForensicsFlagKind,
    pub severity: ForensicsSeverity,
    pub title: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FaersReactionCount {
    pub term: String,
    pub count: u64,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlStressTestMethod {
    TwoProportionZ,
    WelchT,
    InsufficientData,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlStressVerdict {
    Holds,
    Weakens,
    FlipsNegative,
    InsufficientData,
}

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

// Phase 9A Feature #2: Exposure-Normalized Tolerability, Follow-Up Maturity,
// and Normal-Tissue AE Organ Origin Deconvolution

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExposureNormalizedTolerability {
    pub arm_name: String,
    pub started_n: i64,
    #[serde(with = "rust_decimal::serde::str")]
    pub median_follow_up_months: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub patient_years_exposure: Decimal,
    pub dose_reductions_n: i64,
    pub dose_interruptions_n: i64,
    pub ae_discontinuations_n: i64,
    pub non_pd_consent_withdrawals_n: i64,
    pub total_tolerability_events: i64,
    #[serde(with = "rust_decimal::serde::str")]
    pub events_per_patient_year: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub discontinuation_plus_withdrawal_per_py: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub raw_composite_rate_pct: Decimal,
    pub risk_tier: RiskTier,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrugClassOnsetBenchmark {
    pub drug_class: String,
    pub sentinel_toxicity: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub median_time_to_onset_months: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub recommended_maturity_months: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowUpMaturityAssessment {
    pub drug_class: String,
    pub sentinel_toxicity: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub observed_median_follow_up_months: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub benchmark_onset_months: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub recommended_maturity_months: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub maturity_ratio: Decimal,
    pub is_immature: bool,
    #[serde(default)]
    pub flag: Option<SafetyForensicsFlag>,
    pub summary: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExpressionLevel {
    None,
    Low,
    Medium,
    High,
}

impl ExpressionLevel {
    #[must_use]
    pub fn is_elevated(&self) -> bool {
        matches!(self, Self::Medium | Self::High)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NormalTissueExpression {
    pub gene_symbol: String,
    pub organ: String,
    pub tissue_name: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub rna_tpm: Option<Decimal>,
    #[serde(default)]
    pub protein_level: Option<ExpressionLevel>,
    pub source: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AeOriginTag {
    OnTargetClassCeiling,
    OffTargetChemicalLiability,
    Indeterminate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AeOrganDeconvolution {
    pub ae_term: String,
    #[serde(default)]
    pub mapped_organs: Vec<String>,
    #[serde(default)]
    pub matched_tissues: Vec<NormalTissueExpression>,
    #[serde(default)]
    pub matched_knockout_phenotypes: Vec<String>,
    pub origin_tag: AeOriginTag,
    pub rationale: String,
}
