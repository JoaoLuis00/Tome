//! Phase 7C domain types: Statistical Readout Auditor, Animal-to-Human
//! Translational Fidelity Matrix, openFDA Class Safety & SoC Labels, and
//! Evidence-Anchored Probability of Success (PoS) Calibration.
//!
//! Pure data definitions only — zero I/O or business logic.

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::domain::research::ProgramStage;
use crate::ids::{AssetId, ClinicalTrialId, DrugProgramId, FdaLabelId, TrialReadoutId};

// ── Therapeutic Area (Phase × TA Base Rates) ───────────────────────────────

string_enum! {
    pub enum TherapeuticArea {
        Oncology => ("oncology", "Oncology"),
        NeurologyCns => ("neurology_cns", "Neurology / CNS") | "neurology" | "cns",
        Immunology => ("immunology", "Immunology") | "autoimmune",
        RareDisease => ("rare_disease", "Rare Disease") | "rare" | "orphan",
        Cardiometabolic => ("cardiometabolic", "Cardiometabolic") | "cardiovascular" | "metabolic",
        InfectiousDisease => ("infectious_disease", "Infectious Disease") | "infectious",
        Ophthalmology => ("ophthalmology", "Ophthalmology"),
        Hematology => ("hematology", "Hematology"),
        Other => ("other", "Other / All-Indication"),
    }
    all;
    from_str: "unknown therapeutic area";
}

// ── Statistical Readout Auditor ────────────────────────────────────────────

string_enum! {
    #[derive(Default)]
    pub enum ReadoutSource {
        CtgovResults => "ctgov_results" | "ctgov",
        PressRelease => "press_release" | "pr",
        ConferencePoster => "conference_poster" | "poster",
        Publication => "publication" | "paper",
        #[default]
        Manual => "manual",
    }
    from_str: "unknown readout source";
}

string_enum! {
    #[derive(Default)]
    pub enum ReadoutEndpointType {
        Binary => "binary" | "proportion",
        Continuous => "continuous" | "mean",
        TimeToEvent => "time_to_event" | "tte" | "survival",
        #[default]
        Other => "other",
    }
    from_str: "unknown readout endpoint type";
}

string_enum! {
    #[derive(Default)]
    pub enum ReadoutAnalysisPopulation {
        Itt => "itt",
        Mitt => "mitt",
        PerProtocol => "per_protocol" | "pp",
        PostHocSubgroup => "post_hoc_subgroup" | "post_hoc",
        #[default]
        Unknown => "unknown",
    }
    from_str: "unknown analysis population";
}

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DossierReadoutSummary {
    pub nct_id: String,
    pub program_name: Option<String>,
    pub readout: TrialReadout,
    pub audit: ReadoutAuditReport,
}

// ── 5-Pillar Animal-to-Human Translational Fidelity Matrix ─────────────────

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PosAdjustment {
    pub source: String,
    pub label: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub delta_pp: Decimal,
    pub rationale: String,
}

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

// ── Phase 9A: Multi-Endpoint & Adversarial Statistical Forensics ───────────

string_enum! {
    #[derive(Default)]
    pub enum EndpointHierarchy {
        #[default]
        Primary => "primary",
        CoPrimary => "co_primary" | "coprimary",
        KeySecondary => "key_secondary" | "secondary",
        BiomarkerSubgroup => "biomarker_subgroup" | "subgroup" | "biomarker",
    }
    from_str: "unknown endpoint hierarchy";
}

string_enum! {
    #[derive(Default)]
    pub enum EndpointType {
        #[default]
        Binary => "binary" | "proportion",
        TimeToEvent => "time_to_event" | "tte" | "survival",
        Continuous => "continuous" | "mean",
    }
    from_str: "unknown endpoint type";
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadoutEndpoint {
    #[serde(default = "Uuid::now_v7")]
    pub id: Uuid,
    #[serde(default = "TrialReadoutId::new")]
    pub readout_id: TrialReadoutId,
    pub endpoint_name: String,
    #[serde(default)]
    pub hierarchy: EndpointHierarchy,
    #[serde(default)]
    pub endpoint_type: EndpointType,
    #[serde(default)]
    pub subgroup_label: Option<String>,
    #[serde(default = "default_true")]
    pub higher_is_better: bool,
    #[serde(default)]
    pub drug_n: Option<i64>,
    #[serde(default)]
    pub drug_events: Option<i64>,
    #[serde(default)]
    pub ctrl_n: Option<i64>,
    #[serde(default)]
    pub ctrl_events: Option<i64>,
    #[serde(default)]
    pub drug_censored: Option<i64>,
    #[serde(default)]
    pub ctrl_censored: Option<i64>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub hazard_ratio: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ci_low: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ci_high: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub p_value: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub effect_size: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub standard_error: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub alpha_threshold: Option<Decimal>,
    #[serde(default)]
    pub planned_phase3_n: Option<i64>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub planned_phase3_alpha: Option<Decimal>,
    #[serde(default)]
    pub notes: String,
}

impl Default for ReadoutEndpoint {
    fn default() -> Self {
        Self {
            id: Uuid::now_v7(),
            readout_id: TrialReadoutId::new(),
            endpoint_name: String::new(),
            hierarchy: EndpointHierarchy::Primary,
            endpoint_type: EndpointType::Binary,
            subgroup_label: None,
            higher_is_better: true,
            drug_n: None,
            drug_events: None,
            ctrl_n: None,
            ctrl_events: None,
            drug_censored: None,
            ctrl_censored: None,
            hazard_ratio: None,
            ci_low: None,
            ci_high: None,
            p_value: None,
            effect_size: None,
            standard_error: None,
            alpha_threshold: None,
            planned_phase3_n: None,
            planned_phase3_alpha: None,
            notes: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FragilityResult {
    pub fragility_index: u32,
    #[serde(with = "rust_decimal::serde::str")]
    pub fragility_quotient: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub baseline_p_value: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub perturbed_p_value: Decimal,
    pub total_n: i64,
    pub unstable_signal: bool,
    pub exceeds_censored_flag: bool,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CensoringScenario {
    #[serde(with = "rust_decimal::serde::str")]
    pub excess_event_assumption_pct: Decimal,
    pub imputed_drug_events: i64,
    #[serde(with = "rust_decimal::serde::str")]
    pub adjusted_p_value: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub adjusted_hazard_ratio: Option<Decimal>,
    pub significance_broken: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CensoringTippingPointCell {
    #[serde(with = "rust_decimal::serde::str")]
    pub drug_assumption_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub ctrl_assumption_pct: Decimal,
    pub imputed_drug_events: i64,
    pub imputed_ctrl_events: i64,
    #[serde(with = "rust_decimal::serde::str")]
    pub adjusted_p_value: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub adjusted_hazard_ratio: Option<Decimal>,
    pub significance_broken: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CensoringTippingPoint {
    pub drug_censored: i64,
    pub ctrl_censored: i64,
    pub differential_censored: i64,
    pub excess_scenarios: Vec<CensoringScenario>,
    pub grid: Vec<CensoringTippingPointCell>,
    pub tipping_point_reached: bool,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub min_breaking_excess_pct: Option<Decimal>,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WinnersCurseShrinkage {
    pub effect_metric: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub observed_effect_size: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub debiased_effect_size: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub shrinkage_factor: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub observed_z_score: Decimal,
    pub true_required_phase3_n_80: i64,
    pub true_required_phase3_n_90: i64,
    pub planned_phase3_n: Option<i64>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub implied_phase3_power: Option<Decimal>,
    pub underpowered_phase3_flag: bool,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatForensicsReport {
    pub endpoint_id: Uuid,
    pub readout_id: TrialReadoutId,
    pub endpoint_name: String,
    pub hierarchy: EndpointHierarchy,
    pub endpoint_type: EndpointType,
    pub subgroup_label: Option<String>,
    pub fragility: Option<FragilityResult>,
    pub censoring_tipping_point: Option<CensoringTippingPoint>,
    pub winners_curse: Option<WinnersCurseShrinkage>,
    pub flags: Vec<ReadoutAuditFlag>,
    pub overall_risk_grade: String,
}
