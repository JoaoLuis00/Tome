//! Phase 8C Feature #7b domain types: Unbound `Cmin,u / IC90` PK/PD Bridge,
//! Modality-Weighted Pre-BLA CMC Readiness Checklist, and OA Europe PMC
//! Methods Excerpts.
//!
//! Pure data definitions only — zero I/O or business logic.

use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::research::DrugModality;
use crate::ids::{DrugProgramId, LiteraturePaperId};

/// Translational PK/PD target-coverage tier derived from unbound trough vs IC90/IC50.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PkPdCoverageTier {
    SubTherapeutic,
    Marginal,
    Robust,
    #[default]
    Incomplete,
}

impl PkPdCoverageTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SubTherapeutic => "sub_therapeutic",
            Self::Marginal => "marginal",
            Self::Robust => "robust",
            Self::Incomplete => "incomplete",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::SubTherapeutic => "Sub-Therapeutic",
            Self::Marginal => "Marginal",
            Self::Robust => "Robust",
            Self::Incomplete => "Incomplete",
        }
    }
}

impl fmt::Display for PkPdCoverageTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for PkPdCoverageTier {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "sub_therapeutic" => Ok(Self::SubTherapeutic),
            "marginal" => Ok(Self::Marginal),
            "robust" => Ok(Self::Robust),
            "incomplete" => Ok(Self::Incomplete),
            other => Err(format!("unknown PK/PD coverage tier: {other}")),
        }
    }
}

/// Persisted & computed unbound `Cmin,u / IC90` PK/PD profile for a `DrugProgram`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramPkPdProfile {
    pub program_id: DrugProgramId,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub cmin_total_ng_ml: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub cmax_total_ng_ml: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub fu_plasma: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub mw_da: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ic50_nm: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ic90_nm: Option<Decimal>,
    #[serde(default)]
    pub notes: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub cmin_unbound_nm: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub cmin_u_over_ic50: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub cmin_u_over_ic90: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub peak_trough_ratio: Option<Decimal>,
    #[serde(default)]
    pub coverage_tier: PkPdCoverageTier,
    pub updated_at: DateTime<Utc>,
}

/// Readiness status of an individual pre-BLA CMC checklist item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CmcItemStatus {
    Pass,
    InProgress,
    Risk,
    NotApplicable,
    #[default]
    Unknown,
}

impl CmcItemStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::InProgress => "in_progress",
            Self::Risk => "risk",
            Self::NotApplicable => "not_applicable",
            Self::Unknown => "unknown",
        }
    }
}

impl fmt::Display for CmcItemStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CmcItemStatus {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pass" => Ok(Self::Pass),
            "in_progress" => Ok(Self::InProgress),
            "risk" => Ok(Self::Risk),
            "not_applicable" => Ok(Self::NotApplicable),
            "unknown" => Ok(Self::Unknown),
            other => Err(format!("unknown CMC item status: {other}")),
        }
    }
}

/// Single weighted item in a program's modality-specific CMC readiness checklist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmcChecklistItem {
    pub key: String,
    pub label: String,
    pub weight_pct: u8,
    #[serde(default)]
    pub status: CmcItemStatus,
    #[serde(default)]
    pub notes: String,
}

/// Persisted & scored pre-BLA CMC readiness checklist for a `DrugProgram`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramCmcChecklist {
    pub program_id: DrugProgramId,
    pub modality: DrugModality,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub readiness_score_pct: Option<Decimal>,
    pub readiness_tier: String,
    #[serde(default)]
    pub items: Vec<CmcChecklistItem>,
    pub updated_at: DateTime<Utc>,
}

/// Single methods excerpt extracted from an OA Europe PMC full-text XML or abstract fallback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MethodsHint {
    pub category: String,
    pub excerpt: String,
}

/// API response for `GET /api/literature/{id}/methods-hints`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiteratureMethodsHintsResponse {
    pub paper_id: LiteraturePaperId,
    #[serde(default)]
    pub pmcid: Option<String>,
    pub is_open_access: bool,
    pub source: String,
    #[serde(default)]
    pub hints: Vec<MethodsHint>,
}

fn default_hill_n() -> Decimal {
    Decimal::ONE
}

fn default_one() -> Decimal {
    Decimal::ONE
}

/// Modality-specific PK/PD specification for deterministic steady-state unbound
/// exposure, receptor occupancy, and therapeutic-window simulation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "modality", rename_all = "snake_case")]
pub enum ModalityPkPdSpec {
    SmallMolecule {
        #[serde(with = "rust_decimal::serde::str")]
        fu_plasma: Decimal,
        #[serde(default = "default_one", with = "rust_decimal::serde::str")]
        kpuu: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        half_life_hours: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        dosing_interval_hours: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        cmax_total_nm: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        cmin_total_nm: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        biochemical_ic50_nm: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        cellular_ic50_nm: Decimal,
        #[serde(default = "default_hill_n", with = "rust_decimal::serde::str")]
        hill_n: Decimal,
        #[serde(default, with = "rust_decimal::serde::str_option")]
        free_noael_nm: Option<Decimal>,
        #[serde(default, with = "rust_decimal::serde::str_option")]
        herg_ic50_nm: Option<Decimal>,
    },
    MonoclonalAntibody {
        #[serde(default = "default_one", with = "rust_decimal::serde::str")]
        fu_plasma: Decimal,
        #[serde(default = "default_one", with = "rust_decimal::serde::str")]
        kpuu: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        fcrn_half_life_days: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        dosing_interval_hours: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        cmax_total_nm: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        cmin_total_nm: Decimal,
        #[serde(default, with = "rust_decimal::serde::str_option")]
        tmdd_threshold_nm: Option<Decimal>,
        #[serde(with = "rust_decimal::serde::str")]
        biochemical_ic50_nm: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        cellular_ic50_nm: Decimal,
        #[serde(default = "default_hill_n", with = "rust_decimal::serde::str")]
        hill_n: Decimal,
        #[serde(default, with = "rust_decimal::serde::str_option")]
        free_noael_nm: Option<Decimal>,
    },
    Adc {
        #[serde(with = "rust_decimal::serde::str")]
        fu_plasma: Decimal,
        #[serde(default = "default_one", with = "rust_decimal::serde::str")]
        kpuu: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        half_life_hours: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        dosing_interval_hours: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        cmax_total_nm: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        cmin_total_nm: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        dar: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        payload_free_ic50_nm: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        biochemical_ic50_nm: Decimal,
        #[serde(default = "default_hill_n", with = "rust_decimal::serde::str")]
        hill_n: Decimal,
        #[serde(default, with = "rust_decimal::serde::str_option")]
        free_noael_nm: Option<Decimal>,
        #[serde(default, with = "rust_decimal::serde::str_option")]
        herg_ic50_nm: Option<Decimal>,
    },
    Oligonucleotide {
        #[serde(with = "rust_decimal::serde::str")]
        fu_plasma: Decimal,
        #[serde(default = "default_one", with = "rust_decimal::serde::str")]
        kpuu: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        tissue_half_life_days: Decimal,
        #[serde(default = "default_one", with = "rust_decimal::serde::str")]
        hepatic_uptake_ratio: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        dosing_interval_hours: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        cmax_total_nm: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        cmin_total_nm: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        biochemical_ic50_nm: Decimal,
        #[serde(with = "rust_decimal::serde::str")]
        cellular_ic50_nm: Decimal,
        #[serde(default = "default_hill_n", with = "rust_decimal::serde::str")]
        hill_n: Decimal,
        #[serde(default, with = "rust_decimal::serde::str_option")]
        free_noael_nm: Option<Decimal>,
    },
}

/// Single point on the deterministic 1-compartment steady-state PK/PD curve over tau.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PkPdCurvePoint {
    pub step_index: u8,
    #[serde(with = "rust_decimal::serde::str")]
    pub time_hours: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub phase_fraction: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub total_conc_nm: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub unbound_plasma_nm: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub unbound_compartment_nm: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub receptor_occupancy_pct: Decimal,
}

/// Severity level for deterministic PK/PD translational window alerts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PkPdAlertSeverity {
    Info,
    Warning,
    Critical,
}

/// Deterministic alert surfaced by the PK/PD modality window simulator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PkPdWindowAlert {
    pub code: String,
    pub title: String,
    pub severity: PkPdAlertSeverity,
    pub message: String,
}

/// Output of the deterministic 1-compartment steady-state PK/PD modality window simulator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PkPdSimulationResult {
    pub modality: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub effective_half_life_hours: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub dosing_interval_hours: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub elimination_rate_ke_per_hour: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub accumulation_ratio: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub cmax_unbound_plasma_nm: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub cmin_unbound_plasma_nm: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub cmax_unbound_compartment_nm: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub cmin_unbound_compartment_nm: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub ro_peak_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub ro_trough_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub cmin_u_over_cellular_ic50: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub biochemical_to_cellular_shift: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ti_free_noael: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ti_free_herg: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ti_free_min: Option<Decimal>,
    pub ppb_compartment_mirage: bool,
    pub coverage_tier: PkPdCoverageTier,
    #[serde(default)]
    pub alerts: Vec<PkPdWindowAlert>,
    #[serde(default)]
    pub curve: Vec<PkPdCurvePoint>,
}

/// ChEMBL biochemical (`B`/binding) vs. cellular (`F`/functional) potency split.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ChEmblAssayPotencySplit {
    #[serde(default)]
    pub target_chembl_id: Option<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub biochemical_median_ic50_nm: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub biochemical_best_ic50_nm: Option<Decimal>,
    pub biochemical_sample_count: u32,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub cellular_median_ic50_nm: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub cellular_best_ic50_nm: Option<Decimal>,
    pub cellular_sample_count: u32,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub biochemical_to_cellular_shift: Option<Decimal>,
}

/// Qualitative BBB / CNS permeability tier derived from CNS MPO physicochemical descriptors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CnsPermeabilityTier {
    High,
    Moderate,
    #[default]
    Low,
}

/// Physicochemical properties fetched from PubChem PUG-REST with CNS MPO & BBB heuristic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PubChemCompoundProperties {
    pub cid: u64,
    pub query_name: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub molecular_weight_da: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub xlogp: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub tpsa: Option<Decimal>,
    #[serde(default)]
    pub hbond_donor_count: Option<u32>,
    #[serde(default)]
    pub hbond_acceptor_count: Option<u32>,
    #[serde(default)]
    pub canonical_smiles: Option<String>,
    #[serde(default)]
    pub inchikey: Option<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub cns_mpo_score: Option<Decimal>,
    #[serde(default)]
    pub bbb_permeability_tier: CnsPermeabilityTier,
    #[serde(with = "rust_decimal::serde::str")]
    pub estimated_kpuu: Decimal,
}
