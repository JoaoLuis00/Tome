//! Phase 8C Feature #2 domain types: Forensic Second-Wave Arbitrage,
//! Signed Class Read-Through, Program MoA Differentiation Tags, and
//! EBI ChEMBL target-level class benchmarks.
//!
//! Pure data definitions only — zero I/O or business logic.

use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::target_biology::TargetActionType;
use crate::ids::{AssetId, BiologicalTargetId, DrugProgramId};

/// Structured MoA differentiation tag indicating a specific class flaw that a
/// second-wave program is engineered to fix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineeredFixTag {
    NarrowTherapeuticIndex,
    OffTargetToxicity,
    PoorPkTrough,
    ImmunogenicityAda,
    SuboptimalDeliveryCns,
    PayloadLinkerInstability,
    BiomarkerSelection,
    DosingSchedule,
}

impl EngineeredFixTag {
    pub const ALL: [EngineeredFixTag; 8] = [
        Self::NarrowTherapeuticIndex,
        Self::OffTargetToxicity,
        Self::PoorPkTrough,
        Self::ImmunogenicityAda,
        Self::SuboptimalDeliveryCns,
        Self::PayloadLinkerInstability,
        Self::BiomarkerSelection,
        Self::DosingSchedule,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::NarrowTherapeuticIndex => "narrow_therapeutic_index",
            Self::OffTargetToxicity => "off_target_toxicity",
            Self::PoorPkTrough => "poor_pk_trough",
            Self::ImmunogenicityAda => "immunogenicity_ada",
            Self::SuboptimalDeliveryCns => "suboptimal_delivery_cns",
            Self::PayloadLinkerInstability => "payload_linker_instability",
            Self::BiomarkerSelection => "biomarker_selection",
            Self::DosingSchedule => "dosing_schedule",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::NarrowTherapeuticIndex => "Narrow Therapeutic Index",
            Self::OffTargetToxicity => "Off-Target Toxicity",
            Self::PoorPkTrough => "Poor PK / Trough Coverage",
            Self::ImmunogenicityAda => "Immunogenicity / ADA",
            Self::SuboptimalDeliveryCns => "Suboptimal Delivery / CNS",
            Self::PayloadLinkerInstability => "Payload / Linker Instability",
            Self::BiomarkerSelection => "Biomarker Selection",
            Self::DosingSchedule => "Dosing Schedule",
        }
    }
}

impl fmt::Display for EngineeredFixTag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for EngineeredFixTag {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "narrow_therapeutic_index" => Ok(Self::NarrowTherapeuticIndex),
            "off_target_toxicity" => Ok(Self::OffTargetToxicity),
            "poor_pk_trough" => Ok(Self::PoorPkTrough),
            "immunogenicity_ada" => Ok(Self::ImmunogenicityAda),
            "suboptimal_delivery_cns" => Ok(Self::SuboptimalDeliveryCns),
            "payload_linker_instability" => Ok(Self::PayloadLinkerInstability),
            "biomarker_selection" => Ok(Self::BiomarkerSelection),
            "dosing_schedule" => Ok(Self::DosingSchedule),
            other => Err(format!("unknown engineered fix tag: {other}")),
        }
    }
}

/// Persisted MoA differentiation attributes for a [`crate::domain::research::DrugProgram`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramMoaAttributes {
    pub program_id: DrugProgramId,
    #[serde(default)]
    pub engineered_fix_for: Vec<EngineeredFixTag>,
    #[serde(default)]
    pub differentiation_notes: String,
    pub updated_at: DateTime<Utc>,
}

/// Root-cause classification of a rival clinical failure or trial halt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RivalFailureAttribution {
    BiologyRefuted,
    FixableModalityOrSafetyFlaw,
    TrialDesignFlaw,
    #[default]
    Indeterminate,
}

impl RivalFailureAttribution {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BiologyRefuted => "biology_refuted",
            Self::FixableModalityOrSafetyFlaw => "fixable_modality_or_safety_flaw",
            Self::TrialDesignFlaw => "trial_design_flaw",
            Self::Indeterminate => "indeterminate",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::BiologyRefuted => "Biology Refuted",
            Self::FixableModalityOrSafetyFlaw => "Fixable Modality / Safety Flaw",
            Self::TrialDesignFlaw => "Trial Design / Operational Flaw",
            Self::Indeterminate => "Indeterminate",
        }
    }
}

impl fmt::Display for RivalFailureAttribution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for RivalFailureAttribution {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "biology_refuted" => Ok(Self::BiologyRefuted),
            "fixable_modality_or_safety_flaw" => Ok(Self::FixableModalityOrSafetyFlaw),
            "trial_design_flaw" => Ok(Self::TrialDesignFlaw),
            "indeterminate" => Ok(Self::Indeterminate),
            other => Err(format!("unknown rival failure attribution: {other}")),
        }
    }
}

/// Signed read-through verdict for a peer program sharing a target or 1-hop pathway edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignedReadThroughKind {
    ValidationTailwind,
    CompetitiveClearance,
    ContagionRisk,
    #[default]
    OrthogonalNeutral,
}

impl SignedReadThroughKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ValidationTailwind => "validation_tailwind",
            Self::CompetitiveClearance => "competitive_clearance",
            Self::ContagionRisk => "contagion_risk",
            Self::OrthogonalNeutral => "orthogonal_neutral",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::ValidationTailwind => "Tailwind",
            Self::CompetitiveClearance => "Clearance",
            Self::ContagionRisk => "Contagion",
            Self::OrthogonalNeutral => "Orthogonal",
        }
    }
}

impl fmt::Display for SignedReadThroughKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SignedReadThroughKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "validation_tailwind" | "tailwind" => Ok(Self::ValidationTailwind),
            "competitive_clearance" | "clearance" => Ok(Self::CompetitiveClearance),
            "contagion_risk" | "contagion" => Ok(Self::ContagionRisk),
            "orthogonal_neutral" | "orthogonal" => Ok(Self::OrthogonalNeutral),
            other => Err(format!("unknown signed read-through kind: {other}")),
        }
    }
}

/// Class of rival event being simulated or propagated across peers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadThroughEventKind {
    #[default]
    RivalFailure,
    RivalPositiveReadout,
    RivalTrialHalt,
    RivalSafetyHold,
}

impl ReadThroughEventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RivalFailure => "rival_failure",
            Self::RivalPositiveReadout => "rival_positive_readout",
            Self::RivalTrialHalt => "rival_trial_halt",
            Self::RivalSafetyHold => "rival_safety_hold",
        }
    }
}

impl fmt::Display for ReadThroughEventKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ReadThroughEventKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "rival_failure" | "failure" | "miss" => Ok(Self::RivalFailure),
            "rival_positive_readout" | "positive" | "hit" => Ok(Self::RivalPositiveReadout),
            "rival_trial_halt" | "halt" | "terminated" => Ok(Self::RivalTrialHalt),
            "rival_safety_hold" | "safety_hold" | "safety" => Ok(Self::RivalSafetyHold),
            other => Err(format!("unknown read-through event kind: {other}")),
        }
    }
}

/// Normalized rival clinical event input to the pure signed read-through engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadThroughEvent {
    pub kind: ReadThroughEventKind,
    pub source_program_id: DrugProgramId,
    pub source_program_name: String,
    pub source_asset_ticker: String,
    pub source_target_id: BiologicalTargetId,
    pub source_target_symbol: String,
    pub source_action_type: TargetActionType,
    #[serde(default)]
    pub failure_attribution: Option<RivalFailureAttribution>,
    #[serde(default)]
    pub readout_grade: Option<String>,
    #[serde(default)]
    pub clean_efficacy_futility: bool,
    #[serde(default)]
    pub corroborating_flaws: Vec<EngineeredFixTag>,
    #[serde(default)]
    pub summary: String,
}

/// Pure engine output evaluating a rival event's signed read-through onto one peer program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedReadThroughAssessment {
    pub peer_program_id: DrugProgramId,
    pub peer_program_name: String,
    pub peer_asset_id: AssetId,
    pub peer_asset_ticker: String,
    pub target_id: BiologicalTargetId,
    pub target_symbol: String,
    pub source_action_type: TargetActionType,
    pub peer_action_type: TargetActionType,
    pub hop_distance: u8,
    #[serde(default)]
    pub interaction_source: Option<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub interaction_score: Option<Decimal>,
    pub outcome: SignedReadThroughKind,
    pub short_label: String,
    pub attribution: RivalFailureAttribution,
    pub clearance_guard_triggered: bool,
    #[serde(default)]
    pub matched_fix_tags: Vec<EngineeredFixTag>,
    #[serde(with = "rust_decimal::serde::str")]
    pub confidence_weight: Decimal,
    pub rationale: String,
}

/// API response envelope for `GET /api/programs/{id}/read-through-sim`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadThroughSimResponse {
    pub program_id: DrugProgramId,
    pub event_kind: ReadThroughEventKind,
    #[serde(default)]
    pub assessments: Vec<SignedReadThroughAssessment>,
}

/// Compact drug warning record fetched from EBI ChEMBL `/drug_warning.json`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ChEmblDrugWarning {
    pub molecule_chembl_id: String,
    pub warning_type: String,
    #[serde(default)]
    pub warning_class: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

/// Target-level class precedent & tool-compound potency benchmark cached from EBI ChEMBL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChEmblTargetBenchmark {
    pub target_chembl_id: String,
    pub hgnc_symbol: String,
    pub pref_name: String,
    pub approved_drug_count: u32,
    pub clinical_mechanism_count: u32,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub median_ic50_nm: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub best_ic50_nm: Option<Decimal>,
    #[serde(default)]
    pub mechanism_actions: Vec<String>,
    #[serde(default)]
    pub drug_warnings: Vec<ChEmblDrugWarning>,
    pub fetched_at: DateTime<Utc>,
}
