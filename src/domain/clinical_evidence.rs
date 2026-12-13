//! Phase 7C domain types: Statistical Readout Auditor, Animal-to-Human
//! Translational Fidelity Matrix, openFDA Class Safety & SoC Labels, and
//! Evidence-Anchored Probability of Success (PoS) Calibration.
//!
//! Pure data definitions only — zero I/O or business logic.

use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::research::ProgramStage;
use crate::ids::{AssetId, ClinicalTrialId, DrugProgramId, FdaLabelId, TrialReadoutId};

// ── Therapeutic Area (Phase × TA Base Rates) ───────────────────────────────

/// Therapeutic area classification for historical phase-transition PoS base rates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TherapeuticArea {
    Oncology,
    NeurologyCns,
    Immunology,
    RareDisease,
    Cardiometabolic,
    InfectiousDisease,
    Ophthalmology,
    Hematology,
    Other,
}

impl TherapeuticArea {
    pub const ALL: [TherapeuticArea; 9] = [
        TherapeuticArea::Oncology,
        TherapeuticArea::NeurologyCns,
        TherapeuticArea::Immunology,
        TherapeuticArea::RareDisease,
        TherapeuticArea::Cardiometabolic,
        TherapeuticArea::InfectiousDisease,
        TherapeuticArea::Ophthalmology,
        TherapeuticArea::Hematology,
        TherapeuticArea::Other,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            TherapeuticArea::Oncology => "oncology",
            TherapeuticArea::NeurologyCns => "neurology_cns",
            TherapeuticArea::Immunology => "immunology",
            TherapeuticArea::RareDisease => "rare_disease",
            TherapeuticArea::Cardiometabolic => "cardiometabolic",
            TherapeuticArea::InfectiousDisease => "infectious_disease",
            TherapeuticArea::Ophthalmology => "ophthalmology",
            TherapeuticArea::Hematology => "hematology",
            TherapeuticArea::Other => "other",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            TherapeuticArea::Oncology => "Oncology",
            TherapeuticArea::NeurologyCns => "Neurology / CNS",
            TherapeuticArea::Immunology => "Immunology",
            TherapeuticArea::RareDisease => "Rare Disease",
            TherapeuticArea::Cardiometabolic => "Cardiometabolic",
            TherapeuticArea::InfectiousDisease => "Infectious Disease",
            TherapeuticArea::Ophthalmology => "Ophthalmology",
            TherapeuticArea::Hematology => "Hematology",
            TherapeuticArea::Other => "Other / All-Indication",
        }
    }
}

impl fmt::Display for TherapeuticArea {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TherapeuticArea {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "oncology" => Ok(Self::Oncology),
            "neurology_cns" | "neurology" | "cns" => Ok(Self::NeurologyCns),
            "immunology" | "autoimmune" => Ok(Self::Immunology),
            "rare_disease" | "rare" | "orphan" => Ok(Self::RareDisease),
            "cardiometabolic" | "cardiovascular" | "metabolic" => Ok(Self::Cardiometabolic),
            "infectious_disease" | "infectious" => Ok(Self::InfectiousDisease),
            "ophthalmology" => Ok(Self::Ophthalmology),
            "hematology" => Ok(Self::Hematology),
            "other" => Ok(Self::Other),
            other => Err(format!("unknown therapeutic area: {other}")),
        }
    }
}

// ── Statistical Readout Auditor ────────────────────────────────────────────

/// Provenance of a structured clinical trial readout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadoutSource {
    CtgovResults,
    PressRelease,
    ConferencePoster,
    Publication,
    #[default]
    Manual,
}

impl ReadoutSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::CtgovResults => "ctgov_results",
            Self::PressRelease => "press_release",
            Self::ConferencePoster => "conference_poster",
            Self::Publication => "publication",
            Self::Manual => "manual",
        }
    }
}

impl fmt::Display for ReadoutSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ReadoutSource {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "ctgov_results" | "ctgov" => Ok(Self::CtgovResults),
            "press_release" | "pr" => Ok(Self::PressRelease),
            "conference_poster" | "poster" => Ok(Self::ConferencePoster),
            "publication" | "paper" => Ok(Self::Publication),
            "manual" => Ok(Self::Manual),
            other => Err(format!("unknown readout source: {other}")),
        }
    }
}

/// Statistical structure of the primary readout endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadoutEndpointType {
    Binary,
    Continuous,
    TimeToEvent,
    #[default]
    Other,
}

impl ReadoutEndpointType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Binary => "binary",
            Self::Continuous => "continuous",
            Self::TimeToEvent => "time_to_event",
            Self::Other => "other",
        }
    }
}

impl fmt::Display for ReadoutEndpointType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ReadoutEndpointType {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "binary" | "proportion" => Ok(Self::Binary),
            "continuous" | "mean" => Ok(Self::Continuous),
            "time_to_event" | "tte" | "survival" => Ok(Self::TimeToEvent),
            "other" => Ok(Self::Other),
            other => Err(format!("unknown readout endpoint type: {other}")),
        }
    }
}

/// Statistical analysis population reported for the readout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadoutAnalysisPopulation {
    Itt,
    Mitt,
    PerProtocol,
    PostHocSubgroup,
    #[default]
    Unknown,
}

impl ReadoutAnalysisPopulation {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Itt => "itt",
            Self::Mitt => "mitt",
            Self::PerProtocol => "per_protocol",
            Self::PostHocSubgroup => "post_hoc_subgroup",
            Self::Unknown => "unknown",
        }
    }
}

impl fmt::Display for ReadoutAnalysisPopulation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ReadoutAnalysisPopulation {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "itt" => Ok(Self::Itt),
            "mitt" => Ok(Self::Mitt),
            "per_protocol" | "pp" => Ok(Self::PerProtocol),
            "post_hoc_subgroup" | "post_hoc" => Ok(Self::PostHocSubgroup),
            "unknown" => Ok(Self::Unknown),
            other => Err(format!("unknown analysis population: {other}")),
        }
    }
}

/// Per-arm numerical result within a `TrialReadout`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ReadoutArmResult {
    pub arm_name: String,
    #[serde(default)]
    pub is_control: bool,
    #[serde(default)]
    pub enrolled_n: Option<i64>,
    #[serde(default)]
    pub analyzed_n: Option<i64>,
    #[serde(default)]
    pub discontinued_n: Option<i64>,
    #[serde(default)]
    pub responder_n: Option<i64>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub response_rate_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub mean_change: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub sd: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub median_tte_months: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub sae_rate_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ae_discontinuation_pct: Option<Decimal>,
    #[serde(default)]
    pub ae_dropout_n: Option<i64>,
    #[serde(default)]
    pub lack_of_efficacy_dropout_n: Option<i64>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub baseline_age_mean: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub baseline_female_pct: Option<Decimal>,
}

/// Persisted structured clinical trial readout (from CT.gov `resultsSection` or PR/poster).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialReadout {
    pub id: TrialReadoutId,
    pub trial_id: ClinicalTrialId,
    pub asset_id: AssetId,
    pub program_id: Option<DrugProgramId>,
    pub title: String,
    pub readout_date: Option<NaiveDate>,
    pub source: ReadoutSource,
    pub source_url: Option<String>,
    pub is_interim: bool,
    pub primary_endpoint_name: String,
    pub endpoint_type: ReadoutEndpointType,
    pub analysis_population: ReadoutAnalysisPopulation,
    pub effect_size_label: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub hazard_ratio: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ci_lower: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ci_upper: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub p_value: Option<Decimal>,
    pub p_value_is_nominal: bool,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub alpha_threshold: Option<Decimal>,
    pub multiplicity_adjusted: bool,
    pub primary_endpoint_met: Option<bool>,
    #[serde(default)]
    pub arms: Vec<ReadoutArmResult>,
    pub raw_notes: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Raw CT.gov `resultsSection` readout extracted by `ClinicalTrialsProvider`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CtGovResultReadout {
    pub title: String,
    pub readout_date: Option<NaiveDate>,
    pub primary_endpoint_name: String,
    pub endpoint_type: ReadoutEndpointType,
    pub effect_size_label: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub hazard_ratio: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ci_lower: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ci_upper: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub p_value: Option<Decimal>,
    pub arms: Vec<ReadoutArmResult>,
    pub raw_notes: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadoutFlagSeverity {
    Critical,
    Warning,
    Info,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadoutAuditFlag {
    pub code: String,
    pub severity: ReadoutFlagSeverity,
    pub title: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatisticalPowerEstimate {
    pub method: String,
    pub treatment_n: i64,
    pub control_n: i64,
    #[serde(with = "rust_decimal::serde::str")]
    pub observed_effect: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub estimated_power_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub mde_at_80_power: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub recomputed_p_value: Option<Decimal>,
    pub note: String,
}

/// Pure engine audit of a `TrialReadout`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadoutAuditReport {
    #[serde(with = "rust_decimal::serde::str")]
    pub credibility_score: Decimal,
    pub grade: String,
    pub statistical_verdict: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub max_dropout_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub dropout_imbalance_pp: Option<Decimal>,
    pub power_estimate: Option<StatisticalPowerEstimate>,
    pub flags: Vec<ReadoutAuditFlag>,
}

/// Dossier-friendly pairing of a readout, its trial NCT ID, and its audit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DossierReadoutSummary {
    pub nct_id: String,
    pub program_name: Option<String>,
    pub readout: TrialReadout,
    pub audit: ReadoutAuditReport,
}

// ── 5-Pillar Animal-to-Human Translational Fidelity Matrix ─────────────────

/// Persisted 5-pillar translational fidelity rubric for a `DrugProgram`.
/// Each pillar score is 0..=5 (None = not yet assessed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationalAssessment {
    pub program_id: DrugProgramId,
    pub asset_id: AssetId,
    pub species_homology_score: Option<u8>,
    pub species_homology_notes: String,
    pub pk_pd_engagement_score: Option<u8>,
    pub pk_pd_engagement_notes: String,
    pub biomarker_bridge_score: Option<u8>,
    pub biomarker_bridge_notes: String,
    pub human_genetics_score: Option<u8>,
    pub human_genetics_notes: String,
    pub safety_margin_score: Option<u8>,
    pub safety_margin_notes: String,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationalPillarKey {
    SpeciesHomology,
    PkPdEngagement,
    BiomarkerBridge,
    HumanGenetics,
    SafetyMargin,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationalPillarDetail {
    pub key: TranslationalPillarKey,
    pub label: String,
    pub score: Option<u8>,
    pub max_score: u8,
    pub weight_pct: u8,
    pub is_auto_suggested: bool,
    pub notes: String,
}

/// Pure engine summary of the 5-pillar Translational Fidelity Matrix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationalScoreSummary {
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub total_score: Option<Decimal>,
    pub grade: Option<String>,
    pub assessed_pillars: usize,
    pub pillars: Vec<TranslationalPillarDetail>,
    pub flags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DossierTranslationalSummary {
    pub program_id: DrugProgramId,
    pub program_name: String,
    pub summary: TranslationalScoreSummary,
}

// ── openFDA Class Safety & Approved SoC Labels ─────────────────────────────

/// Lightweight search hit from `api.fda.gov/drug/label.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenFdaSearchHit {
    pub set_id: String,
    pub brand_name: String,
    pub generic_name: String,
    pub manufacturer: Option<String>,
    pub application_number: Option<String>,
    #[serde(default)]
    pub pharm_class: Vec<String>,
    #[serde(default)]
    pub route: Vec<String>,
    pub indications_and_usage: Option<String>,
    pub boxed_warning: Option<String>,
    pub has_boxed_warning: bool,
    pub warnings_and_cautions: Option<String>,
    pub adverse_reactions_summary: Option<String>,
    #[serde(default)]
    pub clinical_pharmacology: Option<String>,
    #[serde(default)]
    pub clinical_studies: Option<String>,
    #[serde(default)]
    pub dosage_and_administration: Option<String>,
    pub effective_time: Option<String>,
}

/// Pinned FDA label linked to a `DrugProgram` (class safety comparator or approved SoC).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FdaDrugLabel {
    pub id: FdaLabelId,
    pub program_id: DrugProgramId,
    pub asset_id: AssetId,
    pub set_id: String,
    pub brand_name: String,
    pub generic_name: String,
    pub manufacturer: Option<String>,
    pub application_number: Option<String>,
    #[serde(default)]
    pub pharm_class: Vec<String>,
    #[serde(default)]
    pub route: Vec<String>,
    pub indications_and_usage: Option<String>,
    pub boxed_warning: Option<String>,
    pub has_boxed_warning: bool,
    pub warnings_and_cautions: Option<String>,
    pub adverse_reactions_summary: Option<String>,
    #[serde(default)]
    pub clinical_pharmacology: Option<String>,
    #[serde(default)]
    pub clinical_studies: Option<String>,
    #[serde(default)]
    pub dosage_and_administration: Option<String>,
    pub effective_time: Option<String>,
    pub is_soc_benchmark: bool,
    pub notes: String,
    pub fetched_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

// ── Evidence-Anchored PoS Calibration ──────────────────────────────────────

/// Single scientific evidence adjustment step contributing to calibrated PoS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PosAdjustment {
    pub source: String,
    pub label: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub delta_pp: Decimal,
    pub rationale: String,
}

/// Pure engine PoS calibration combining historical Phase × TA base rate with 7A/7B/7C evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PosCalibration {
    pub therapeutic_area: TherapeuticArea,
    pub therapeutic_area_inferred: bool,
    pub stage: ProgramStage,
    #[serde(with = "rust_decimal::serde::str")]
    pub base_rate_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub evidence_pos_pct: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub manual_pos_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub delta_vs_manual_pp: Option<Decimal>,
    pub confidence: String,
    pub evidence_streams_count: usize,
    pub adjustments: Vec<PosAdjustment>,
}
