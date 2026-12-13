//! Phase 9A Feature #3 domain types: Head-to-Head Competitive Matrix &
//! Cross-Trial De-Biaser.
//!
//! Pure data definitions only — zero I/O or business logic.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

/// Efficacy response assessment methodology.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssessmentMethod {
    /// Investigator-assessed (historically 5–12 pts higher ORR than BICR in oncology).
    Inv,
    /// Blinded Independent Central Review (registrational gold standard).
    Bicr,
    Mixed,
    #[default]
    Unknown,
}

impl AssessmentMethod {
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Inv => "INV",
            Self::Bicr => "BICR",
            Self::Mixed => "Mixed",
            Self::Unknown => "Unknown",
        }
    }
}

/// Study randomization / blinding design.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudyDesignType {
    SingleArm,
    RandomizedOpenLabel,
    RandomizedDoubleBlind,
    #[default]
    Unknown,
}

impl StudyDesignType {
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SingleArm => "Single-Arm",
            Self::RandomizedOpenLabel => "RCT (Open-Label)",
            Self::RandomizedDoubleBlind => "RCT (Double-Blind)",
            Self::Unknown => "Unknown",
        }
    }

    #[must_use]
    pub fn is_randomized(&self) -> bool {
        matches!(
            self,
            Self::RandomizedOpenLabel | Self::RandomizedDoubleBlind
        )
    }
}

/// Geographic enrollment mix of a clinical trial.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeographyMix {
    Global,
    UsEuMajority,
    AsiaMajority,
    SingleRegion,
    #[default]
    Unknown,
}

impl GeographyMix {
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Global => "Global",
            Self::UsEuMajority => "US/EU Majority",
            Self::AsiaMajority => "Asia Majority",
            Self::SingleRegion => "Single-Region",
            Self::Unknown => "Unknown",
        }
    }
}

/// Therapeutic area weighting profile for the Cross-Trial Confounder Ledger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TherapeuticAreaWeighting {
    #[default]
    Oncology,
    Immunology,
    CnsGeneral,
}

/// Structured Table-1 baseline & trial-design confounder vector for cross-trial comparison.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TrialBaselineVector {
    /// Median prior lines of systemic therapy (lower generally favors efficacy in oncology/I&I).
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub median_prior_lines: Option<Decimal>,
    /// Share of enrolled patients with ECOG performance status 0 (%).
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ecog_0_pct: Option<Decimal>,
    /// Share of enrolled patients with baseline liver metastases (%).
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub liver_mets_pct: Option<Decimal>,
    /// Share of enrolled patients with baseline brain/CNS metastases (%).
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub brain_mets_pct: Option<Decimal>,
    /// Share of enrolled patients who are biologic-naive (%) — primary confounder in I&I.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub biologic_naive_pct: Option<Decimal>,
    /// Baseline disease severity score (e.g., mean PASI, EASI, Mayo, UPDRS).
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub baseline_severity_score: Option<Decimal>,
    #[serde(default)]
    pub assessment_method: AssessmentMethod,
    #[serde(default)]
    pub study_design: StudyDesignType,
    #[serde(default)]
    pub geography_mix: GeographyMix,
    /// Optional biomarker selection cutoff (e.g. `"PD-L1 TPS >= 50%"`, `"All-comers"`).
    #[serde(default)]
    pub biomarker_cutoff: Option<String>,
}

/// A single competing drug candidate or Standard-of-Care comparator in a
/// head-to-head competitive matrix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompetitiveProgramEntry {
    pub program_name: String,
    pub sponsor: String,
    pub trial_name: String,
    pub phase: String,
    /// Marks the focus candidate being evaluated against comparators.
    pub is_candidate: bool,
    pub endpoint_name: String,
    /// Headline efficacy metric (e.g., 55.0 for 55% PASI-90 or 48.0 for 48% ORR).
    #[serde(with = "rust_decimal::serde::str")]
    pub efficacy_value: Decimal,
    /// Unit of `efficacy_value` (e.g., `"%"`, `"months"`).
    pub efficacy_unit: String,
    pub higher_is_better: bool,
    pub sample_size_n: i64,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub grade3_plus_ae_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ae_discontinuation_pct: Option<Decimal>,
    /// Human-readable dosing schedule (e.g., `"PO QD"`, `"SC Q4W"`, `"IV Q3W"`).
    #[serde(default)]
    pub dosing_schedule: String,
    /// Optional 0–100 dosing convenience score (derived from `dosing_schedule` if omitted).
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub dosing_convenience_score: Option<Decimal>,
    #[serde(default)]
    pub estimated_launch_year: Option<i32>,
    #[serde(default)]
    pub baseline: TrialBaselineVector,
}

/// Direction in which a baseline or trial-design confounder biases the headline comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfounderTilt {
    /// Confounder makes the candidate look artificially stronger than the comparator.
    FavorsCandidate,
    /// Balanced or clinically negligible difference.
    Neutral,
    /// Confounder makes the comparator look stronger (candidate faced a harder population).
    FavorsComparator,
}

/// One row of the pairwise Confounder Ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfounderLedgerItem {
    pub dimension: String,
    pub candidate_value: String,
    pub comparator_value: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub weight: Decimal,
    pub tilt: ConfounderTilt,
    /// Signed estimated bias in endpoint units (positive = inflates candidate's headline lead).
    #[serde(with = "rust_decimal::serde::str")]
    pub estimated_bias_pts: Decimal,
    pub rationale: String,
}

/// Transparent empirical translation haircut applied during cross-trial de-biasing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationHaircut {
    pub label: String,
    /// Lower bound of haircut (signed: positive subtracts from candidate lead).
    #[serde(with = "rust_decimal::serde::str")]
    pub low_pts: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub mid_pts: Decimal,
    /// Upper bound of haircut (signed: positive subtracts from candidate lead).
    #[serde(with = "rust_decimal::serde::str")]
    pub high_pts: Decimal,
    pub rationale: String,
}

/// Pairwise de-biased head-to-head comparison between the focus candidate and one comparator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DebiasedComparisonResult {
    pub candidate_name: String,
    pub comparator_name: String,
    pub therapeutic_area: TherapeuticAreaWeighting,
    pub endpoint_name: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub candidate_headline_efficacy: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub comparator_headline_efficacy: Decimal,
    /// Signed headline advantage for the candidate (`> 0` favors candidate).
    #[serde(with = "rust_decimal::serde::str")]
    pub headline_delta: Decimal,
    /// Conservative de-biased advantage (after applying upper-bound haircuts).
    #[serde(with = "rust_decimal::serde::str")]
    pub debiased_delta_low: Decimal,
    /// Central de-biased advantage (after applying mid-point haircuts).
    #[serde(with = "rust_decimal::serde::str")]
    pub debiased_delta_mid: Decimal,
    /// Optimistic de-biased advantage (after applying lower-bound haircuts).
    #[serde(with = "rust_decimal::serde::str")]
    pub debiased_delta_high: Decimal,
    /// 0–100 index measuring how heavily baseline/design confounders favor the candidate.
    #[serde(with = "rust_decimal::serde::str")]
    pub cherry_pick_index: Decimal,
    pub overall_tilt: ConfounderTilt,
    #[serde(default)]
    pub confounder_ledger: Vec<ConfounderLedgerItem>,
    #[serde(default)]
    pub applied_haircuts: Vec<TranslationHaircut>,
    pub advantage_survives_debiasing: bool,
    pub verdict: String,
}

/// Flattened row for the multi-program head-to-head competitive matrix table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompetitiveMatrixRow {
    pub program_name: String,
    pub sponsor: String,
    pub trial_name: String,
    pub phase: String,
    pub is_candidate: bool,
    pub endpoint_name: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub efficacy_value: Decimal,
    pub efficacy_unit: String,
    pub sample_size_n: i64,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub grade3_plus_ae_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ae_discontinuation_pct: Option<Decimal>,
    pub dosing_schedule: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub dosing_convenience_score: Decimal,
    #[serde(default)]
    pub estimated_launch_year: Option<i32>,
    pub study_design: StudyDesignType,
    pub assessment_method: AssessmentMethod,
}

/// Full multi-program Head-to-Head Competitive Matrix & Cross-Trial De-Biaser report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompetitiveMatrixReport {
    pub therapeutic_area: TherapeuticAreaWeighting,
    pub candidate_name: String,
    #[serde(default)]
    pub matrix_rows: Vec<CompetitiveMatrixRow>,
    #[serde(default)]
    pub pairwise_comparisons: Vec<DebiasedComparisonResult>,
    pub summary: String,
}
