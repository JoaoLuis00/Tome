//! Phase 8C Feature #2 domain types: Forensic Second-Wave Arbitrage,
//! Signed Class Read-Through, Program MoA Differentiation Tags, and
//! EBI ChEMBL target-level class benchmarks.
//!
//! Pure data definitions only — zero I/O or business logic.

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::target_biology::TargetActionType;
use crate::ids::{AssetId, BiologicalTargetId, DrugProgramId};

string_enum! {
    /// Structured MoA differentiation tag indicating a specific class flaw that a
    /// second-wave program is engineered to fix.
    #[derive(PartialOrd, Ord)]
    pub enum EngineeredFixTag {
        NarrowTherapeuticIndex => ("narrow_therapeutic_index", "Narrow Therapeutic Index"),
        OffTargetToxicity => ("off_target_toxicity", "Off-Target Toxicity"),
        PoorPkTrough => ("poor_pk_trough", "Poor PK / Trough Coverage"),
        ImmunogenicityAda => ("immunogenicity_ada", "Immunogenicity / ADA"),
        SuboptimalDeliveryCns => ("suboptimal_delivery_cns", "Suboptimal Delivery / CNS"),
        PayloadLinkerInstability => ("payload_linker_instability", "Payload / Linker Instability"),
        BiomarkerSelection => ("biomarker_selection", "Biomarker Selection"),
        DosingSchedule => ("dosing_schedule", "Dosing Schedule"),
    }
    all;
    from_str: "unknown engineered fix tag";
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

string_enum! {
    /// Root-cause classification of a rival clinical failure or trial halt.
    #[derive(Default)]
    pub enum RivalFailureAttribution {
        BiologyRefuted => ("biology_refuted", "Biology Refuted"),
        FixableModalityOrSafetyFlaw => ("fixable_modality_or_safety_flaw", "Fixable Modality / Safety Flaw"),
        TrialDesignFlaw => ("trial_design_flaw", "Trial Design / Operational Flaw"),
        #[default]
        Indeterminate => ("indeterminate", "Indeterminate"),
    }
    from_str: "unknown rival failure attribution";
}

string_enum! {
    /// Signed read-through verdict for a peer program sharing a target or 1-hop pathway edge.
    #[derive(Default)]
    pub enum SignedReadThroughKind {
        ValidationTailwind => "validation_tailwind" | "tailwind",
        CompetitiveClearance => "competitive_clearance" | "clearance",
        ContagionRisk => "contagion_risk" | "contagion",
        #[default]
        OrthogonalNeutral => "orthogonal_neutral" | "orthogonal",
    }
    from_str: "unknown signed read-through kind";
}

impl SignedReadThroughKind {
    pub fn short_label(self) -> &'static str {
        match self {
            Self::ValidationTailwind => "Tailwind",
            Self::CompetitiveClearance => "Clearance",
            Self::ContagionRisk => "Contagion",
            Self::OrthogonalNeutral => "Orthogonal",
        }
    }
}

string_enum! {
    /// Class of rival event being simulated or propagated across peers.
    #[derive(Default)]
    pub enum ReadThroughEventKind {
        #[default]
        RivalFailure => "rival_failure" | "failure" | "miss",
        RivalPositiveReadout => "rival_positive_readout" | "positive" | "hit",
        RivalTrialHalt => "rival_trial_halt" | "halt" | "terminated",
        RivalSafetyHold => "rival_safety_hold" | "safety_hold" | "safety",
    }
    from_str: "unknown read-through event kind";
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
