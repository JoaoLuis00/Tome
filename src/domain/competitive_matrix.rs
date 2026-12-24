//! Phase 9A Feature #3 domain types: Head-to-Head Competitive Matrix &
//! Cross-Trial De-Biaser.
//!
//! Pure data definitions only — zero I/O or business logic.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

string_enum! {
    #[derive(Default)]
    pub enum AssessmentMethod {
        Inv => "INV",
        Bicr => "BICR",
        Mixed => "Mixed",
        #[default]
        Unknown => "Unknown",
    }
    no_display;
}

string_enum! {
    #[derive(Default)]
    pub enum StudyDesignType {
        SingleArm => "Single-Arm",
        RandomizedOpenLabel => "RCT (Open-Label)",
        RandomizedDoubleBlind => "RCT (Double-Blind)",
        #[default]
        Unknown => "Unknown",
    }
    no_display;
}

impl StudyDesignType {
    #[must_use]
    pub fn is_randomized(&self) -> bool {
        matches!(
            self,
            Self::RandomizedOpenLabel | Self::RandomizedDoubleBlind
        )
    }
}

string_enum! {
    #[derive(Default)]
    pub enum GeographyMix {
        Global => "Global",
        UsEuMajority => "US/EU Majority",
        AsiaMajority => "Asia Majority",
        SingleRegion => "Single-Region",
        #[default]
        Unknown => "Unknown",
    }
    no_display;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TherapeuticAreaWeighting {
    #[default]
    Oncology,
    Immunology,
    CnsGeneral,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TrialBaselineVector {
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub median_prior_lines: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ecog_0_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub liver_mets_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub brain_mets_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub biologic_naive_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub baseline_severity_score: Option<Decimal>,
    #[serde(default)]
    pub assessment_method: AssessmentMethod,
    #[serde(default)]
    pub study_design: StudyDesignType,
    #[serde(default)]
    pub geography_mix: GeographyMix,
    #[serde(default)]
    pub biomarker_cutoff: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompetitiveProgramEntry {
    pub program_name: String,
    pub sponsor: String,
    pub trial_name: String,
    pub phase: String,
    pub is_candidate: bool,
    pub endpoint_name: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub efficacy_value: Decimal,
    pub efficacy_unit: String,
    pub higher_is_better: bool,
    pub sample_size_n: i64,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub grade3_plus_ae_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ae_discontinuation_pct: Option<Decimal>,
    #[serde(default)]
    pub dosing_schedule: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub dosing_convenience_score: Option<Decimal>,
    #[serde(default)]
    pub estimated_launch_year: Option<i32>,
    #[serde(default)]
    pub baseline: TrialBaselineVector,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfounderTilt {
    FavorsCandidate,
    Neutral,
    FavorsComparator,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfounderLedgerItem {
    pub dimension: String,
    pub candidate_value: String,
    pub comparator_value: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub weight: Decimal,
    pub tilt: ConfounderTilt,
    #[serde(with = "rust_decimal::serde::str")]
    pub estimated_bias_pts: Decimal,
    pub rationale: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationHaircut {
    pub label: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub low_pts: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub mid_pts: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub high_pts: Decimal,
    pub rationale: String,
}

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
    #[serde(with = "rust_decimal::serde::str")]
    pub headline_delta: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub debiased_delta_low: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub debiased_delta_mid: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub debiased_delta_high: Decimal,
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
