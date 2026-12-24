//! Phase 9B Feature #6 domain types: Biomarker Surrogacy Registry,
//! 4-Link Translational Chain Auditor, and Preclinical Study Trap Rubric.
//!
//! Pure data definitions only — zero I/O or business logic.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

string_enum! {
    pub enum SurrogateTherapeuticArea {
        Oncology => ("oncology", "Oncology"),
        CnsNeurology => ("cns_neurology", "CNS / Neurology") | "cns" | "neurology",
        Cardiometabolic => ("cardiometabolic", "Cardiometabolic") | "cardiovascular" | "metabolic",
        Immunology => ("immunology", "Immunology") | "inflammation",
        RareDisease => ("rare_disease", "Rare Disease") | "rare",
        LiverMash => ("liver_mash", "Liver / MASH") | "mash" | "nash" | "liver",
    }
    all;
    from_str: "unknown surrogate therapeutic area";
}

string_enum! {
    #[derive(Default)]
    pub enum FdaPrecedentStrength {
        Validated => ("validated", "Validated"),
        ReasonablyLikely => ("reasonably_likely", "Reasonably Likely (AA)"),
        #[default]
        Exploratory => ("exploratory", "Exploratory"),
        FailedHistorical => ("failed_historical", "Failed Historical"),
    }
    from_str: "unknown FDA precedent strength";
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoricalClassMiss {
    pub drug_or_class: String,
    pub biomarker_outcome: String,
    pub clinical_outcome: String,
    #[serde(default)]
    pub year: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurrogateCalibrationEntry {
    pub id: String,
    pub biomarker_name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub therapeutic_area: SurrogateTherapeuticArea,
    pub indication_context: String,
    pub clinical_endpoint: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub r_squared_to_clinical: Decimal,
    pub fda_precedent_strength: FdaPrecedentStrength,
    #[serde(default)]
    pub historical_class_misses: Vec<HistoricalClassMiss>,
    pub rationale: String,
}

string_enum! {
    pub enum TranslationalLink {
        FreeDrugExposure => ("free_drug_exposure", "Link 1: Free Drug Exposure"),
        TargetEngagement => ("target_engagement", "Link 2: Disease-Tissue Target Engagement / RO"),
        PdBiomarkerModulation => ("pd_biomarker_modulation", "Link 3: PD Biomarker Modulation"),
        BiomarkerToClinicalSurrogacy => ("biomarker_to_clinical_surrogacy", "Link 4: Biomarker-to-Clinical Surrogacy"),
    }
    all;
}

string_enum! {
    #[derive(Default)]
    pub enum LinkStatus {
        Strong => "strong",
        Moderate => "moderate",
        Weak => "weak",
        Broken => "broken",
        #[default]
        Unverified => "unverified",
    }
}

string_enum! {
    #[derive(Default)]
    pub enum TranslationalConfidenceTier {
        High => "high",
        Moderate => "moderate",
        Low => "low",
        #[default]
        CriticalRisk => "critical_risk",
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link1ExposureInput {
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub cmin_u_over_ic90: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub cmin_u_over_ic50: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub tissue_kp_uu: Option<Decimal>,
    #[serde(default)]
    pub requires_cns_penetration: bool,
    #[serde(default)]
    pub measured_in_humans: bool,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link2TargetEngagementInput {
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub receptor_occupancy_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub target_threshold_pct: Option<Decimal>,
    #[serde(default)]
    pub direct_disease_tissue_assay: bool,
    #[serde(default)]
    pub measured_in_humans: bool,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link3PdBiomarkerInput {
    #[serde(default)]
    pub biomarker_name: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub observed_modulation_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub meaningful_threshold_pct: Option<Decimal>,
    #[serde(default)]
    pub dose_response_confirmed: bool,
    #[serde(default)]
    pub placebo_adjusted_stat_sig: bool,
    #[serde(default)]
    pub assay_reproducible: bool,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link4SurrogacyInput {
    #[serde(default)]
    pub surrogate_id_or_name: Option<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub r_squared_override: Option<Decimal>,
    #[serde(default)]
    pub fda_precedent_override: Option<FdaPrecedentStrength>,
    #[serde(default)]
    pub prior_class_biomarker_hits_with_clinical_miss: Vec<HistoricalClassMiss>,
    #[serde(default)]
    pub genetic_causal_validation: bool,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationalChainInput {
    pub program_name: String,
    pub link1_exposure: Link1ExposureInput,
    pub link2_target_engagement: Link2TargetEngagementInput,
    pub link3_pd_biomarker: Link3PdBiomarkerInput,
    pub link4_surrogacy: Link4SurrogacyInput,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationalLinkAssessment {
    pub link: TranslationalLink,
    #[serde(with = "rust_decimal::serde::str")]
    pub score: Decimal,
    pub status: LinkStatus,
    pub evidence_summary: String,
    #[serde(default)]
    pub gaps: Vec<String>,
}

string_enum! {
    pub enum AlertSeverity {
        Critical => "critical",
        High => "high",
        Moderate => "moderate",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationalAlertKind {
    PriorBiomarkerHitClinicalMiss,
    CnsExposureMismatch,
    PeripheralOnlyTargetEngagement,
    UnverifiedHumanTranslation,
    WeakSurrogateCorrelation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationalAlert {
    pub kind: TranslationalAlertKind,
    pub severity: AlertSeverity,
    pub title: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationalChainAudit {
    pub program_name: String,
    pub links: Vec<TranslationalLinkAssessment>,
    pub weakest_link: TranslationalLink,
    #[serde(with = "rust_decimal::serde::str")]
    pub weakest_link_score: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub overall_confidence_score: Decimal,
    pub overall_tier: TranslationalConfidenceTier,
    #[serde(default)]
    pub resolved_surrogate_id: Option<String>,
    #[serde(default)]
    pub alerts: Vec<TranslationalAlert>,
}

string_enum! {
    #[derive(Default)]
    pub enum PreclinicalDosingRegimen {
        TherapeuticEstablishedDisease => "therapeutic_established_disease",
        EarlyIntervention => "early_intervention",
        Prophylactic => "prophylactic",
        #[default]
        Unknown => "unknown",
    }
}

string_enum! {
    #[derive(Default)]
    pub enum PreclinicalAnimalModel {
        HumanizedTransgenic => "humanized_transgenic",
        Pdx => "pdx",
        Syngeneic => "syngeneic",
        Orthotopic => "orthotopic",
        SubcutaneousXenograft => "subcutaneous_xenograft",
        ChemicalInduced => "chemical_induced",
        InVitroOnly => "in_vitro_only",
        #[default]
        Unknown => "unknown",
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreclinicalStudyInput {
    pub study_label: String,
    #[serde(default)]
    pub dosing_regimen: PreclinicalDosingRegimen,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub mouse_to_human_auc_multiple: Option<Decimal>,
    #[serde(default)]
    pub animal_model: PreclinicalAnimalModel,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub species_target_homology_pct: Option<Decimal>,
    #[serde(default)]
    pub cross_reactivity_confirmed: Option<bool>,
    #[serde(default)]
    pub blinded: Option<bool>,
    #[serde(default)]
    pub randomized: Option<bool>,
    #[serde(default)]
    pub sample_size_per_arm: Option<u32>,
    #[serde(default)]
    pub power_calculation_reported: Option<bool>,
    #[serde(default)]
    pub vehicle_or_formulation_artifact: bool,
    #[serde(default)]
    pub vehicle_notes: String,
}

string_enum! {
    pub enum PreclinicalTrapKind {
        ProphylacticDosing => "prophylactic_dosing",
        ExcessiveExposureMultiple => "excessive_exposure_multiple",
        WeakAnimalModel => "weak_animal_model",
        SpeciesHomologyMismatch => "species_homology_mismatch",
        ExperimentalRigorDeficit => "experimental_rigor_deficit",
        VehicleFormulationArtifact => "vehicle_formulation_artifact",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreclinicalRedFlag {
    pub kind: PreclinicalTrapKind,
    pub severity: AlertSeverity,
    pub title: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreclinicalDomainScore {
    pub domain_key: String,
    pub label: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub score: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub max_score: Decimal,
    pub assessment: String,
}

string_enum! {
    #[derive(Default)]
    pub enum PreclinicalTranslatabilityTier {
        High => "high",
        Moderate => "moderate",
        Low => "low",
        #[default]
        HighTrapRisk => "high_trap_risk",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreclinicalTrapAudit {
    pub study_label: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub rubric_score: Decimal,
    pub translatability_tier: PreclinicalTranslatabilityTier,
    pub domain_scores: Vec<PreclinicalDomainScore>,
    #[serde(default)]
    pub red_flags: Vec<PreclinicalRedFlag>,
}
