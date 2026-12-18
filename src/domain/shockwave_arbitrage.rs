//! Phase 9C Feature #10 domain types: Event-Driven Shockwave Hunter &
//! Big Pharma Shelf-Arbitrage Provenance Auditor.
//!
//! Pure data definitions only — zero I/O or business logic.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::research::{DrugModality, ProgramStage};

// ---------------------------------------------------------------------------
// Part A: Event-Driven Shockwave Hunter
// ---------------------------------------------------------------------------

string_enum! {
    /// Outcome category of a catalyst clinical readout event.
    pub enum ReadoutOutcome {
        PositiveEfficacy => ("positive_efficacy", "Positive Efficacy"),
        EfficacyFailure => ("efficacy_failure", "Efficacy Failure"),
        OnTargetSafetyBlowup => ("on_target_safety_blowup", "On-Target Safety Blowup"),
        OffTargetSafetyBlowup => ("off_target_safety_blowup", "Off-Target Safety Blowup"),
        PkFormulationFailure => ("pk_formulation_failure", "PK / Formulation Failure"),
    }
    from_str: "unknown readout outcome";
}

string_enum! {
    /// Route of administration and tissue-distribution / PK profile.
    #[derive(Default)]
    pub enum DeliveryPkProfile {
        OralSystemic => ("oral_systemic", "Oral Systemic"),
        OralCnsPenetrant => ("oral_cns_penetrant", "Oral CNS-Penetrant"),
        OralGutRestricted => ("oral_gut_restricted", "Oral Gut-Restricted"),
        IvSystemic => ("iv_systemic", "IV Systemic"),
        SubcutaneousDepot => ("subcutaneous_depot", "Subcutaneous Depot"),
        IntrathecalCns => ("intrathecal_cns", "Intrathecal CNS"),
        InhaledLocal => ("inhaled_local", "Inhaled Local"),
        TargetedAdcConjugate => ("targeted_adc_conjugate", "Targeted ADC Conjugate"),
        LipidNanoparticle => ("lipid_nanoparticle", "Lipid Nanoparticle"),
        #[default]
        Other => ("other", "Other"),
    }
}

impl DeliveryPkProfile {
    /// True when the profile restricts exposure to a local compartment rather
    /// than broad systemic circulation.
    pub fn is_tissue_restricted(self) -> bool {
        matches!(
            self,
            Self::OralGutRestricted | Self::IntrathecalCns | Self::InhaledLocal
        )
    }
}

string_enum! {
    /// Degree of biological target/pathway overlap between the readout program and a peer.
    #[derive(Default)]
    pub enum TargetPathwayOverlap {
        #[default]
        ExactTarget => "exact_target",
        SameTargetDistinctBinding => "same_target_distinct_binding",
        SamePathwayUpstreamDownstream => "same_pathway_upstream_downstream",
        RelatedIndicationDistinctTarget => "related_indication_distinct_target",
    }
}

string_enum! {
    /// Classification of a peer program following a catalyst readout shockwave.
    #[derive(Default)]
    pub enum ShockwavePeerClassification {
        SympathyCrashOpportunity => ("sympathy_crash_opportunity", "Sympathy-Crash Opportunity"),
        ValidationTailwind => ("validation_tailwind", "Validation Tailwind"),
        ReadThroughRisk => ("read_through_risk", "Read-Through Risk"),
        #[default]
        NeutralPeer => ("neutral_peer", "Neutral Peer"),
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

string_enum! {
    /// Source channel that linked a clinical asset to an ancestral Big Pharma originator.
    #[derive(PartialOrd, Ord)]
    pub enum ProvenanceSignalSource {
        #[serde(rename = "pubchem_inchikey")]
        PubChemInchiKey => "pubchem_inchikey",
        #[serde(rename = "pubchem_synonym")]
        PubChemSynonym => "pubchem_synonym",
        ClinicalTrialsOtherName => "clinical_trials_other_name",
        ClinicalTrialsPriorSponsor => "clinical_trials_prior_sponsor",
        UsptoPatentAssignment => "uspto_patent_assignment",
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

string_enum! {
    /// Primary reason an ancestral Big Pharma originator shelved or out-licensed an asset.
    #[derive(Default)]
    pub enum ShelvingReason {
        NonScientificShelving => ("non_scientific_shelving", "Non-Scientific Shelving"),
        ScientificFailure => ("scientific_failure", "Scientific Failure"),
        #[default]
        Unknown => ("unknown", "Unknown"),
    }
}

string_enum! {
    /// Specific non-scientific corporate driver behind Big Pharma shelving.
    #[derive(PartialOrd, Ord)]
    pub enum NonScientificDriver {
        MergerPortfolioOverlap => "merger_portfolio_overlap",
        TherapeuticAreaExit => "therapeutic_area_exit",
        FtcDivestiture => "ftc_divestiture",
        CommercialSizingOrPatentLife => "commercial_sizing_or_patent_life",
        StrategicReprioritization => "strategic_reprioritization",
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
