//! Phase 9B Feature #7 domain types: Modality-to-Target Fit Kill-Switch Matrix,
//! Genetic Directionality & PheWAS On-Target Toxicity Preview, and
//! Oncology Escape-Pathway Stress Tester.
//!
//! Pure data definitions only — zero I/O or business logic.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::clinical_evidence::TherapeuticArea;
use crate::domain::protocol_forensics::{ForensicsSeverity, RiskTier};
use crate::domain::research::DrugModality;
use crate::domain::safety_forensics::{ExpressionLevel, NormalTissueExpression};
use crate::domain::target_biology::{
    GeneticDirectionality, TargetActionType, TargetGeneticConstraint, TargetSafetyLiability,
};

// Modality-to-Target Fit Enums & Inputs

string_enum! {
    #[derive(Default)]
    pub enum ModalityFitVerdict {
        StrongFit => ("strong_fit", "Strong Fit"),
        ConditionalFit => ("conditional_fit", "Conditional Fit"),
        KillSwitchTriggered => ("kill_switch_triggered", "Kill-Switch Triggered"),
        #[default]
        InsufficientData => ("insufficient_data", "Insufficient Data"),
    }
    from_str: "unknown modality fit verdict";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetLocalization {
    CellSurface,
    Transmembrane,
    Secreted,
    IntracellularCytoplasmic,
    IntracellularNuclear,
    #[default]
    Unknown,
}

impl TargetLocalization {
    pub fn is_surface_accessible(self) -> bool {
        matches!(self, Self::CellSurface | Self::Transmembrane)
    }

    pub fn is_intracellular(self) -> bool {
        matches!(
            self,
            Self::IntracellularCytoplasmic | Self::IntracellularNuclear
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetFunctionClass {
    Enzymatic,
    ScaffoldingNonEnzymatic,
    ReceptorSignaling,
    IonChannel,
    TranscriptionFactor,
    Structural,
    #[default]
    Unknown,
}

string_enum! {
    pub enum AdcPayloadClass {
        Topo1Inhibitor => ("topo1_inhibitor", "Topo1 Inhibitor (DXd/SN-38)"),
        MicrotubuleMmae => ("microtubule_mmae", "Microtubule (MMAE)"),
        MicrotubuleDm1 => ("microtubule_dm1", "Microtubule (DM1/DM4)"),
        DnaAlkylatorPbd => ("dna_alkylator_pbd", "DNA Alkylator (PBD)"),
        Immunostimulatory => ("immunostimulatory", "Immunostimulatory"),
        Other => ("other", "Other Payload"),
    }
    no_display;
}

impl AdcPayloadClass {
    pub fn is_microtubule_family(self) -> bool {
        matches!(self, Self::MicrotubuleMmae | Self::MicrotubuleDm1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum E3LigaseClass {
    Crbn,
    Vhl,
    Mdm2,
    Iap,
    Other,
}

impl E3LigaseClass {
    pub fn label(self) -> &'static str {
        match self {
            Self::Crbn => "CRBN (Cereblon)",
            Self::Vhl => "VHL (Von Hippel-Lindau)",
            Self::Mdm2 => "MDM2",
            Self::Iap => "IAP",
            Self::Other => "Other E3 Ligase",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryTissueRoute {
    HepaticGalNac,
    CnsIntrathecal,
    LungInhaled,
    MuscleConjugate,
    OcularIntravitreal,
    TumorSystemic,
    SystemicOther,
}

impl DeliveryTissueRoute {
    pub fn label(self) -> &'static str {
        match self {
            Self::HepaticGalNac => "Hepatic (GalNAc)",
            Self::CnsIntrathecal => "CNS (Intrathecal)",
            Self::LungInhaled => "Lung (Inhaled)",
            Self::MuscleConjugate => "Muscle (TfR1/Antibody Conjugate)",
            Self::OcularIntravitreal => "Ocular (Intravitreal)",
            Self::TumorSystemic => "Tumor (Systemic Extra-Hepatic)",
            Self::SystemicOther => "Systemic (Other Extra-Hepatic)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MrnaTurnoverRate {
    Fast,
    Moderate,
    Slow,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TumorVsNormalExpression {
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub tumor_rna_tpm: Option<Decimal>,
    #[serde(default)]
    pub tumor_protein_level: Option<ExpressionLevel>,
    #[serde(default)]
    pub normal_tissues: Vec<NormalTissueExpression>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AdcFitParams {
    #[serde(default)]
    pub payload_class: Option<AdcPayloadClass>,
    #[serde(default)]
    pub prior_line_payload_classes: Vec<AdcPayloadClass>,
    #[serde(default)]
    pub internalization_rate: Option<ExpressionLevel>,
    #[serde(default)]
    pub soluble_shedding_present: Option<bool>,
    #[serde(default)]
    pub bystander_effect_expected: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ProtacFitParams {
    #[serde(default)]
    pub e3_ligase: Option<E3LigaseClass>,
    #[serde(default)]
    pub e3_ligase_tissue_expression: Option<ExpressionLevel>,
    #[serde(default)]
    pub hook_effect_risk: Option<bool>,
    #[serde(default)]
    pub ternary_complex_validated: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct OligoFitParams {
    #[serde(default)]
    pub delivery_route: Option<DeliveryTissueRoute>,
    #[serde(default)]
    pub target_organ: Option<String>,
    #[serde(default)]
    pub mrna_turnover: Option<MrnaTurnoverRate>,
    #[serde(default)]
    pub conjugate_or_carrier: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct BiologicFitParams {
    #[serde(default)]
    pub is_t_cell_engager: bool,
    #[serde(default)]
    pub soluble_decoy_or_shedding: Option<bool>,
    #[serde(default)]
    pub high_circulating_antigen_sink: Option<bool>,
    #[serde(default)]
    pub fc_effector_active: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KillSwitchCategory {
    NormalOrganAntigenSink,
    InternalizationOrShedding,
    PayloadCrossResistance,
    TargetLocalizationMismatch,
    TargetFunctionMismatch,
    E3LigaseExpressionGap,
    HookEffectOrDegradationConstraint,
    DeliveryFeasibilityBarrier,
    MrnaTurnoverMismatch,
    CytokineReleaseOrOffTumorSink,
    GeneticDirectionalityMismatch,
    HumanGeneticsSafetyLiability,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModalityKillSwitchFlag {
    pub category: KillSwitchCategory,
    pub severity: ForensicsSeverity,
    pub is_kill_switch: bool,
    pub title: String,
    pub detail: String,
}

// Genetic Directionality & PheWAS On-Target Toxicity Preview

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DirectionalityConcordance {
    Concordant,
    DiscordantKillSwitch,
    Unverified,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectionalityCheckResult {
    pub genetic_directionality: GeneticDirectionality,
    pub action_type: TargetActionType,
    pub concordance: DirectionalityConcordance,
    pub rationale: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhewasAssociation {
    pub phenotype: String,
    pub organ_system: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub p_value_neg_log10: Option<Decimal>,
    #[serde(default)]
    pub effect_direction: Option<String>,
    #[serde(default)]
    pub is_severe_adverse: bool,
    #[serde(default)]
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhewasToxSignal {
    pub organ_system: String,
    pub phenotype: String,
    pub severity: ForensicsSeverity,
    pub evidence_source: String,
    pub rationale: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhewasToxPreview {
    pub risk_tier: RiskTier,
    #[serde(default)]
    pub signals: Vec<PhewasToxSignal>,
    pub high_constraint_warning: bool,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModalityFitInput {
    pub target_symbol: String,
    pub modality: DrugModality,
    pub action_type: TargetActionType,
    pub therapeutic_area: TherapeuticArea,
    #[serde(default)]
    pub localization: TargetLocalization,
    #[serde(default)]
    pub function_class: TargetFunctionClass,
    #[serde(default)]
    pub expression: TumorVsNormalExpression,
    #[serde(default)]
    pub genetic_directionality: GeneticDirectionality,
    #[serde(default)]
    pub genetic_constraint: Option<TargetGeneticConstraint>,
    #[serde(default)]
    pub safety_liabilities: Vec<TargetSafetyLiability>,
    #[serde(default)]
    pub phewas_associations: Vec<PhewasAssociation>,
    #[serde(default)]
    pub adc: Option<AdcFitParams>,
    #[serde(default)]
    pub protac: Option<ProtacFitParams>,
    #[serde(default)]
    pub oligo: Option<OligoFitParams>,
    #[serde(default)]
    pub biologic: Option<BiologicFitParams>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModalityFitAssessment {
    pub target_symbol: String,
    pub modality: DrugModality,
    pub verdict: ModalityFitVerdict,
    #[serde(with = "rust_decimal::serde::str")]
    pub fit_score: Decimal,
    pub risk_tier: RiskTier,
    pub kill_switch_count: usize,
    #[serde(default)]
    pub flags: Vec<ModalityKillSwitchFlag>,
    pub directionality_check: DirectionalityCheckResult,
    pub phewas_tox_preview: PhewasToxPreview,
    pub summary: String,
}

// Oncology Escape-Pathway Stress Tester

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum PathwayEdgeKind {
    Activates,
    Inhibits,
    CompensatesParallel,
    FeedbackLoop,
    ComplexMember,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathwayInteractionEdge {
    pub source_symbol: String,
    pub target_symbol: String,
    pub edge_kind: PathwayEdgeKind,
    pub pathway_id: String,
    pub pathway_name: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub confidence: Option<Decimal>,
    pub source_database: String,
}

string_enum! {
    #[derive(PartialOrd, Ord)]
    pub enum EscapeRouteCategory {
        ParallelCompensatory => ("parallel_compensatory", "Parallel Compensatory Bypass"),
        DownstreamReactivation => ("downstream_reactivation", "Downstream Reactivation"),
        UpstreamFeedback => ("upstream_feedback", "Upstream Feedback Relief"),
    }
    no_display;
}

string_enum! {
    pub enum EscapeDefenseStatus {
        ComboDefended => ("combo_defended", "Combo-Defended"),
        BiomarkerExcluded => ("biomarker_excluded", "Biomarker-Excluded"),
        UndefendedEscape => ("undefended_escape", "Undefended Escape"),
    }
    no_display;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EscapeStressTestStatus {
    Evaluated,
    InsufficientData,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EscapeRouteRank {
    pub rank: u8,
    pub category: EscapeRouteCategory,
    pub node_path: Vec<String>,
    pub escape_gene: String,
    pub pathway_name: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub risk_score: Decimal,
    pub defense_status: EscapeDefenseStatus,
    pub defense_rationale: String,
    pub mechanism_summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EscapeStressTestInput {
    pub target_symbol: String,
    pub therapeutic_area: TherapeuticArea,
    #[serde(default)]
    pub edges: Vec<PathwayInteractionEdge>,
    #[serde(default)]
    pub combination_targets: Vec<String>,
    #[serde(default)]
    pub excluded_biomarkers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EscapePathwayStressTest {
    pub target_symbol: String,
    pub therapeutic_area: TherapeuticArea,
    pub status: EscapeStressTestStatus,
    #[serde(default)]
    pub insufficient_data_reason: Option<String>,
    #[serde(default)]
    pub top_routes: Vec<EscapeRouteRank>,
    pub overall_risk_tier: RiskTier,
    pub undefended_count: usize,
    pub summary: String,
}
