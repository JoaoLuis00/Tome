//! Phase 9C Feature #10 domain types: Event-Driven Shockwave Hunter &
//! Big Pharma Shelf-Arbitrage Provenance Auditor.
//!
//! Pure data definitions only — zero I/O or business logic.

use std::fmt;
use std::str::FromStr;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::research::{DrugModality, ProgramStage};

// ---------------------------------------------------------------------------
// Part A: Event-Driven Shockwave Hunter
// ---------------------------------------------------------------------------

/// Outcome category of a catalyst clinical readout event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadoutOutcome {
    PositiveEfficacy,
    EfficacyFailure,
    OnTargetSafetyBlowup,
    OffTargetSafetyBlowup,
    PkFormulationFailure,
}

impl ReadoutOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PositiveEfficacy => "positive_efficacy",
            Self::EfficacyFailure => "efficacy_failure",
            Self::OnTargetSafetyBlowup => "on_target_safety_blowup",
            Self::OffTargetSafetyBlowup => "off_target_safety_blowup",
            Self::PkFormulationFailure => "pk_formulation_failure",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PositiveEfficacy => "Positive Efficacy",
            Self::EfficacyFailure => "Efficacy Failure",
            Self::OnTargetSafetyBlowup => "On-Target Safety Blowup",
            Self::OffTargetSafetyBlowup => "Off-Target Safety Blowup",
            Self::PkFormulationFailure => "PK / Formulation Failure",
        }
    }
}

impl fmt::Display for ReadoutOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ReadoutOutcome {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "positive_efficacy" => Ok(Self::PositiveEfficacy),
            "efficacy_failure" => Ok(Self::EfficacyFailure),
            "on_target_safety_blowup" => Ok(Self::OnTargetSafetyBlowup),
            "off_target_safety_blowup" => Ok(Self::OffTargetSafetyBlowup),
            "pk_formulation_failure" => Ok(Self::PkFormulationFailure),
            other => Err(format!("unknown readout outcome: {other}")),
        }
    }
}

/// Route of administration and tissue-distribution / PK profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryPkProfile {
    OralSystemic,
    OralCnsPenetrant,
    OralGutRestricted,
    IvSystemic,
    SubcutaneousDepot,
    IntrathecalCns,
    InhaledLocal,
    TargetedAdcConjugate,
    LipidNanoparticle,
    #[default]
    Other,
}

impl DeliveryPkProfile {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OralSystemic => "oral_systemic",
            Self::OralCnsPenetrant => "oral_cns_penetrant",
            Self::OralGutRestricted => "oral_gut_restricted",
            Self::IvSystemic => "iv_systemic",
            Self::SubcutaneousDepot => "subcutaneous_depot",
            Self::IntrathecalCns => "intrathecal_cns",
            Self::InhaledLocal => "inhaled_local",
            Self::TargetedAdcConjugate => "targeted_adc_conjugate",
            Self::LipidNanoparticle => "lipid_nanoparticle",
            Self::Other => "other",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::OralSystemic => "Oral Systemic",
            Self::OralCnsPenetrant => "Oral CNS-Penetrant",
            Self::OralGutRestricted => "Oral Gut-Restricted",
            Self::IvSystemic => "IV Systemic",
            Self::SubcutaneousDepot => "Subcutaneous Depot",
            Self::IntrathecalCns => "Intrathecal CNS",
            Self::InhaledLocal => "Inhaled Local",
            Self::TargetedAdcConjugate => "Targeted ADC Conjugate",
            Self::LipidNanoparticle => "Lipid Nanoparticle",
            Self::Other => "Other",
        }
    }

    /// True when the profile restricts exposure to a local compartment rather
    /// than broad systemic circulation.
    pub fn is_tissue_restricted(self) -> bool {
        matches!(
            self,
            Self::OralGutRestricted | Self::IntrathecalCns | Self::InhaledLocal
        )
    }
}

impl fmt::Display for DeliveryPkProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Degree of biological target/pathway overlap between the readout program and a peer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetPathwayOverlap {
    #[default]
    ExactTarget,
    SameTargetDistinctBinding,
    SamePathwayUpstreamDownstream,
    RelatedIndicationDistinctTarget,
}

impl TargetPathwayOverlap {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ExactTarget => "exact_target",
            Self::SameTargetDistinctBinding => "same_target_distinct_binding",
            Self::SamePathwayUpstreamDownstream => "same_pathway_upstream_downstream",
            Self::RelatedIndicationDistinctTarget => "related_indication_distinct_target",
        }
    }
}

impl fmt::Display for TargetPathwayOverlap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Classification of a peer program following a catalyst readout shockwave.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShockwavePeerClassification {
    SympathyCrashOpportunity,
    ValidationTailwind,
    ReadThroughRisk,
    #[default]
    NeutralPeer,
}

impl ShockwavePeerClassification {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SympathyCrashOpportunity => "sympathy_crash_opportunity",
            Self::ValidationTailwind => "validation_tailwind",
            Self::ReadThroughRisk => "read_through_risk",
            Self::NeutralPeer => "neutral_peer",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::SympathyCrashOpportunity => "Sympathy-Crash Opportunity",
            Self::ValidationTailwind => "Validation Tailwind",
            Self::ReadThroughRisk => "Read-Through Risk",
            Self::NeutralPeer => "Neutral Peer",
        }
    }
}

impl fmt::Display for ShockwavePeerClassification {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Peer program evaluated in response to a catalyst readout shockwave.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShockwavePeerInput {
    pub ticker: String,
    pub company_name: String,
    pub program_name: String,
    pub target: String,
    pub pathway: String,
    pub indication: String,
    pub modality: DrugModality,
    pub delivery_pk: DeliveryPkProfile,
    pub target_overlap: TargetPathwayOverlap,
    /// Post-readout stock price move in percent (negative = drawdown, e.g. `-22.5`).
    pub stock_drawdown_pct: Decimal,
    /// Fold-selectivity ratio over the implicated off-target/paralogue (e.g. `100` for 100x).
    #[serde(default)]
    pub selectivity_ratio: Option<Decimal>,
    #[serde(default)]
    pub differentiation_notes: Vec<String>,
}

/// Input payload for [`crate::engine::shockwave_arbitrage::scan_readout_shockwave`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShockwaveEventInput {
    pub event_ticker: String,
    pub event_program: String,
    pub target: String,
    pub pathway: String,
    pub indication: String,
    pub outcome: ReadoutOutcome,
    pub event_modality: DrugModality,
    pub event_delivery_pk: DeliveryPkProfile,
    /// Baseline selectivity ratio of the readout drug over the implicated off-target.
    #[serde(default)]
    pub event_selectivity_ratio: Option<Decimal>,
    #[serde(default)]
    pub failure_mechanism_notes: Option<String>,
    #[serde(default)]
    pub peers: Vec<ShockwavePeerInput>,
}

/// Per-peer shockwave classification and deterministic alpha scoring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShockwavePeerAssessment {
    pub ticker: String,
    pub company_name: String,
    pub program_name: String,
    pub classification: ShockwavePeerClassification,
    pub stock_drawdown_pct: Decimal,
    /// 0–100 mechanistic insulation / selectivity mismatch score.
    pub selectivity_mismatch_score: Decimal,
    /// 0–100 actionable long-alpha opportunity score.
    pub shockwave_alpha_score: Decimal,
    pub mechanistic_rationale: Vec<String>,
}

/// Output report from [`crate::engine::shockwave_arbitrage::scan_readout_shockwave`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShockwaveScanReport {
    pub event_ticker: String,
    pub event_program: String,
    pub target: String,
    pub pathway: String,
    pub indication: String,
    pub outcome: ReadoutOutcome,
    pub sympathy_crash_count: usize,
    pub validation_tailwind_count: usize,
    pub read_through_risk_count: usize,
    pub neutral_peer_count: usize,
    pub top_alpha_opportunity: Option<String>,
    pub assessments: Vec<ShockwavePeerAssessment>,
}

// ---------------------------------------------------------------------------
// Part B: Big Pharma Shelf-Arbitrage Provenance Auditor
// ---------------------------------------------------------------------------

/// Source channel that linked a clinical asset to an ancestral Big Pharma originator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProvenanceSignalSource {
    #[serde(rename = "pubchem_inchikey")]
    PubChemInchiKey,
    #[serde(rename = "pubchem_synonym")]
    PubChemSynonym,
    ClinicalTrialsOtherName,
    ClinicalTrialsPriorSponsor,
    UsptoPatentAssignment,
}

impl ProvenanceSignalSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PubChemInchiKey => "pubchem_inchikey",
            Self::PubChemSynonym => "pubchem_synonym",
            Self::ClinicalTrialsOtherName => "clinical_trials_other_name",
            Self::ClinicalTrialsPriorSponsor => "clinical_trials_prior_sponsor",
            Self::UsptoPatentAssignment => "uspto_patent_assignment",
        }
    }
}

impl fmt::Display for ProvenanceSignalSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Single provenance link tracing an asset to an ancestral Big Pharma sponsor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProvenanceEvidence {
    pub source: ProvenanceSignalSource,
    pub matched_sponsor: String,
    pub canonical_big_pharma: String,
    pub identifier: String,
    pub detail: String,
}

/// Primary reason an ancestral Big Pharma originator shelved or out-licensed an asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShelvingReason {
    NonScientificShelving,
    ScientificFailure,
    #[default]
    Unknown,
}

impl ShelvingReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NonScientificShelving => "non_scientific_shelving",
            Self::ScientificFailure => "scientific_failure",
            Self::Unknown => "unknown",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::NonScientificShelving => "Non-Scientific Shelving",
            Self::ScientificFailure => "Scientific Failure",
            Self::Unknown => "Unknown",
        }
    }
}

impl fmt::Display for ShelvingReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Specific non-scientific corporate driver behind Big Pharma shelving.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NonScientificDriver {
    MergerPortfolioOverlap,
    TherapeuticAreaExit,
    FtcDivestiture,
    CommercialSizingOrPatentLife,
    StrategicReprioritization,
}

impl NonScientificDriver {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MergerPortfolioOverlap => "merger_portfolio_overlap",
            Self::TherapeuticAreaExit => "therapeutic_area_exit",
            Self::FtcDivestiture => "ftc_divestiture",
            Self::CommercialSizingOrPatentLife => "commercial_sizing_or_patent_life",
            Self::StrategicReprioritization => "strategic_reprioritization",
        }
    }
}

impl fmt::Display for NonScientificDriver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Patent assignment transfer hop extracted from USPTO Patent Assignment records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatentTransferHop {
    pub patent_or_application_id: String,
    pub assignor: String,
    pub assignee: String,
    #[serde(default)]
    pub recorded_date: Option<String>,
    #[serde(default)]
    pub conveyance_text: String,
}

/// Historical ClinicalTrials.gov trial record linked to the compound or its synonyms.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriorClinicalTrialRecord {
    pub nct_id: String,
    pub lead_sponsor: String,
    #[serde(default)]
    pub collaborators: Vec<String>,
    #[serde(default)]
    pub other_names: Vec<String>,
    pub max_phase: ProgramStage,
    #[serde(default)]
    pub overall_status: String,
    #[serde(default)]
    pub why_stopped: Option<String>,
}

/// Input payload for [`crate::engine::shockwave_arbitrage::evaluate_shelf_arbitrage`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShelfProvenanceInput {
    pub current_ticker: String,
    pub current_sponsor: String,
    pub program_name: String,
    #[serde(default)]
    pub inchikey: Option<String>,
    #[serde(default)]
    pub synonyms: Vec<String>,
    #[serde(default)]
    pub prior_trials: Vec<PriorClinicalTrialRecord>,
    #[serde(default)]
    pub patent_transfers: Vec<PatentTransferHop>,
    pub current_stage: ProgramStage,
    /// Optional explicit phase reached before shelving; otherwise inferred from `prior_trials`.
    #[serde(default)]
    pub highest_derisked_phase_at_shelving: Option<ProgramStage>,
    #[serde(default)]
    pub shelving_notes: Vec<String>,
    pub is_focused_biotech_acquirer: bool,
    #[serde(default)]
    pub upfront_deal_value_usd_m: Option<Decimal>,
}

/// Output report from [`crate::engine::shockwave_arbitrage::evaluate_shelf_arbitrage`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShelfArbitrageReport {
    pub current_ticker: String,
    pub current_sponsor: String,
    pub program_name: String,
    pub big_pharma_origin_detected: bool,
    pub ancestral_big_pharma: Vec<String>,
    pub matched_evidence: Vec<ProvenanceEvidence>,
    pub shelving_reason: ShelvingReason,
    pub non_scientific_drivers: Vec<NonScientificDriver>,
    pub highest_derisked_phase: ProgramStage,
    /// 0–100 deterministic shelf-arbitrage attractiveness score.
    pub shelf_arbitrage_score: Decimal,
    pub rationale: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provenance_signal_source_serde_matches_as_str() {
        let variants = [
            ProvenanceSignalSource::PubChemInchiKey,
            ProvenanceSignalSource::PubChemSynonym,
            ProvenanceSignalSource::ClinicalTrialsOtherName,
            ProvenanceSignalSource::ClinicalTrialsPriorSponsor,
            ProvenanceSignalSource::UsptoPatentAssignment,
        ];
        for variant in variants {
            let serialized = serde_json::to_string(&variant).expect("serialize");
            assert_eq!(serialized, format!("\"{}\"", variant.as_str()));
            let round_tripped: ProvenanceSignalSource =
                serde_json::from_str(&serialized).expect("deserialize");
            assert_eq!(round_tripped, variant);
        }
    }
}
