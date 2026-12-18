//! Phase 9B Feature #6 domain types: Biomarker Surrogacy Registry,
//! 4-Link Translational Chain Auditor, and Preclinical Study Trap Rubric.
//!
//! Pure data definitions only — zero I/O or business logic.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// 1. Surrogate Calibration Registry
// ---------------------------------------------------------------------------

string_enum! {
    /// Broad therapeutic area for surrogate biomarker calibration.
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
    /// Strength of FDA / regulatory precedent for a surrogate endpoint.
    #[derive(Default)]
    pub enum FdaPrecedentStrength {
        /// Accepted for traditional (full) approval across multiple programs.
        Validated => ("validated", "Validated"),
        /// Accepted as "reasonably likely to predict clinical benefit" (Accelerated Approval).
        ReasonablyLikely => ("reasonably_likely", "Reasonably Likely (AA)"),
        /// Used in Phase 1/2 proof-of-concept; not accepted as a registrational surrogate.
        #[default]
        Exploratory => ("exploratory", "Exploratory"),
        /// Prior drugs hit the biomarker decisively yet failed clinical outcome trials.
        FailedHistorical => ("failed_historical", "Failed Historical"),
    }
    from_str: "unknown FDA precedent strength";
}

/// Documented historical case where a drug or class hit the biomarker but
/// failed to translate into clinical benefit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoricalClassMiss {
    pub drug_or_class: String,
    pub biomarker_outcome: String,
    pub clinical_outcome: String,
    #[serde(default)]
    pub year: Option<u16>,
}

/// Canonical calibration entry for a clinical or PD surrogate biomarker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurrogateCalibrationEntry {
    pub id: String,
    pub biomarker_name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub therapeutic_area: SurrogateTherapeuticArea,
    pub indication_context: String,
    pub clinical_endpoint: String,
    /// Trial-level R^2 (0.00..=1.00) correlating biomarker effect with clinical outcome.
    #[serde(with = "rust_decimal::serde::str")]
    pub r_squared_to_clinical: Decimal,
    pub fda_precedent_strength: FdaPrecedentStrength,
    #[serde(default)]
    pub historical_class_misses: Vec<HistoricalClassMiss>,
    pub rationale: String,
}

// ---------------------------------------------------------------------------
// 2. 4-Link Translational Chain Auditor
// ---------------------------------------------------------------------------

string_enum! {
    /// The four sequential links of the Morgan/Pfizer-style translational chain.
    pub enum TranslationalLink {
        FreeDrugExposure => ("free_drug_exposure", "Link 1: Free Drug Exposure"),
        TargetEngagement => ("target_engagement", "Link 2: Disease-Tissue Target Engagement / RO"),
        PdBiomarkerModulation => ("pd_biomarker_modulation", "Link 3: PD Biomarker Modulation"),
        BiomarkerToClinicalSurrogacy => ("biomarker_to_clinical_surrogacy", "Link 4: Biomarker-to-Clinical Surrogacy"),
    }
    all;
}

string_enum! {
    /// Qualitative status for a single link in the 4-link translational chain.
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
    /// Overall translational confidence tier derived from the 4-link audit.
    #[derive(Default)]
    pub enum TranslationalConfidenceTier {
        High => "high",
        Moderate => "moderate",
        Low => "low",
        #[default]
        CriticalRisk => "critical_risk",
    }
}

/// Link 1 input: unbound systemic/site-of-action drug exposure.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link1ExposureInput {
    /// Unbound trough concentration divided by cellular IC90.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub cmin_u_over_ic90: Option<Decimal>,
    /// Unbound trough concentration divided by cellular IC50 (fallback when IC90 absent).
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub cmin_u_over_ic50: Option<Decimal>,
    /// Unbound tissue-to-plasma partition coefficient (`Kp,uu`), critical for CNS/solid tumor.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub tissue_kp_uu: Option<Decimal>,
    #[serde(default)]
    pub requires_cns_penetration: bool,
    #[serde(default)]
    pub measured_in_humans: bool,
    #[serde(default)]
    pub notes: String,
}

/// Link 2 input: disease-tissue target engagement / receptor occupancy (RO).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link2TargetEngagementInput {
    /// Observed receptor occupancy / target engagement percentage (0..=100).
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub receptor_occupancy_pct: Option<Decimal>,
    /// Required target engagement threshold percentage (defaults to 80% if None).
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub target_threshold_pct: Option<Decimal>,
    /// True if measured directly in disease tissue (biopsy, PET RO, CSF); false if peripheral blood only.
    #[serde(default)]
    pub direct_disease_tissue_assay: bool,
    #[serde(default)]
    pub measured_in_humans: bool,
    #[serde(default)]
    pub notes: String,
}

/// Link 3 input: pharmacodynamic (PD) biomarker modulation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link3PdBiomarkerInput {
    #[serde(default)]
    pub biomarker_name: String,
    /// Observed biomarker modulation percentage (e.g. 75 = 75% reduction or target shift).
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub observed_modulation_pct: Option<Decimal>,
    /// Minimum biologically meaningful modulation threshold (defaults to 50% if None).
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

/// Link 4 input: biomarker-to-clinical surrogacy calibration.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link4SurrogacyInput {
    /// Surrogate registry ID, biomarker name, or alias (resolved against `seeded_surrogate_registry`).
    #[serde(default)]
    pub surrogate_id_or_name: Option<String>,
    /// Optional explicit R^2 override (0.00..=1.00) when evaluating a bespoke biomarker.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub r_squared_override: Option<Decimal>,
    /// Optional explicit FDA precedent override.
    #[serde(default)]
    pub fda_precedent_override: Option<FdaPrecedentStrength>,
    /// Additional program- or class-specific historical cases where biomarker hit but clinical missed.
    #[serde(default)]
    pub prior_class_biomarker_hits_with_clinical_miss: Vec<HistoricalClassMiss>,
    /// True if human genetics / Mendelian randomization supports causal link to clinical outcome.
    #[serde(default)]
    pub genetic_causal_validation: bool,
    #[serde(default)]
    pub notes: String,
}

/// Complete input bundle for the 4-Link Translational Chain Auditor.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationalChainInput {
    pub program_name: String,
    pub link1_exposure: Link1ExposureInput,
    pub link2_target_engagement: Link2TargetEngagementInput,
    pub link3_pd_biomarker: Link3PdBiomarkerInput,
    pub link4_surrogacy: Link4SurrogacyInput,
}

/// Scored assessment of a single link in the translational chain.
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
    /// Severity level for translational alerts and preclinical trap flags.
    pub enum AlertSeverity {
        Critical => "critical",
        High => "high",
        Moderate => "moderate",
    }
}

/// Deterministic alert categories emitted by the 4-Link Translational Chain Auditor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationalAlertKind {
    PriorBiomarkerHitClinicalMiss,
    CnsExposureMismatch,
    PeripheralOnlyTargetEngagement,
    UnverifiedHumanTranslation,
    WeakSurrogateCorrelation,
}

/// A deterministic translational risk alert emitted during chain auditing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationalAlert {
    pub kind: TranslationalAlertKind,
    pub severity: AlertSeverity,
    pub title: String,
    pub detail: String,
}

/// Output of `evaluate_translational_chain`.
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

// ---------------------------------------------------------------------------
// 3. Structured Preclinical Study Trap Rubric
// ---------------------------------------------------------------------------

string_enum! {
    /// Timing of drug administration relative to disease establishment in preclinical studies.
    #[derive(Default)]
    pub enum PreclinicalDosingRegimen {
        /// Dosing begins only after established, measurable disease pathology.
        TherapeuticEstablishedDisease => "therapeutic_established_disease",
        /// Dosing begins at early/minimal disease onset.
        EarlyIntervention => "early_intervention",
        /// Dosing begins before or concurrent with disease induction (major translational trap).
        Prophylactic => "prophylactic",
        #[default]
        Unknown => "unknown",
    }
}

string_enum! {
    /// Preclinical disease model class.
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

/// Input parameters for the Structured Preclinical Study Trap Rubric.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreclinicalStudyInput {
    pub study_label: String,
    #[serde(default)]
    pub dosing_regimen: PreclinicalDosingRegimen,
    /// Ratio of efficacious preclinical (mouse/rat) free AUC to projected human clinical free AUC.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub mouse_to_human_auc_multiple: Option<Decimal>,
    #[serde(default)]
    pub animal_model: PreclinicalAnimalModel,
    /// Sequence/structural target homology percentage between animal species and human (0..=100).
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub species_target_homology_pct: Option<Decimal>,
    /// Whether functional drug cross-reactivity against the host species target is confirmed.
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
    /// True if efficacy may be confounded by vehicle toxicity, non-translatable solvent, or formulation artifact.
    #[serde(default)]
    pub vehicle_or_formulation_artifact: bool,
    #[serde(default)]
    pub vehicle_notes: String,
}

string_enum! {
    /// Categories of preclinical translational traps.
    pub enum PreclinicalTrapKind {
        ProphylacticDosing => "prophylactic_dosing",
        ExcessiveExposureMultiple => "excessive_exposure_multiple",
        WeakAnimalModel => "weak_animal_model",
        SpeciesHomologyMismatch => "species_homology_mismatch",
        ExperimentalRigorDeficit => "experimental_rigor_deficit",
        VehicleFormulationArtifact => "vehicle_formulation_artifact",
    }
}

/// A red flag detected by the Preclinical Study Trap Rubric.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreclinicalRedFlag {
    pub kind: PreclinicalTrapKind,
    pub severity: AlertSeverity,
    pub title: String,
    pub detail: String,
}

/// Score breakdown for a single rubric domain.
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
    /// Overall translatability tier for a preclinical study.
    #[derive(Default)]
    pub enum PreclinicalTranslatabilityTier {
        High => "high",
        Moderate => "moderate",
        Low => "low",
        #[default]
        HighTrapRisk => "high_trap_risk",
    }
}

/// Output of `audit_preclinical_study`.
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
