//! Target biology, Open Targets profiling, literature metadata, and
//! preclinical rigor domain types (Phase 7B).

use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::ids::{AssetId, BiologicalTargetId, DrugProgramId, LiteraturePaperId};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Normalize and validate an HGNC gene symbol (trimmed, uppercase, 1..=32
/// ASCII alphanumeric / hyphen / underscore chars).
pub fn normalize_hgnc_symbol(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().to_ascii_uppercase();
    if trimmed.is_empty() {
        return Err("HGNC symbol cannot be empty".into());
    }
    if trimmed.len() > 32 {
        return Err("HGNC symbol must be at most 32 characters".into());
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
    {
        return Err(format!(
            "invalid HGNC symbol '{trimmed}': expected alphanumeric, '-', '_', or '.'"
        ));
    }
    Ok(trimmed)
}

/// Normalize an optional Ensembl gene ID (e.g. `ENSG00000133703`).
pub fn normalize_ensembl_id(raw: Option<&str>) -> Option<String> {
    raw.map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
}

// ---------------------------------------------------------------------------
// Target Action Type & BiologicalTarget
// ---------------------------------------------------------------------------

/// Pharmacological mechanism by which a [`crate::domain::research::DrugProgram`]
/// engages a [`BiologicalTarget`]. Lives on the many-to-many join so bispecifics,
/// ADCs, and agonist-vs-antagonist rivalries on the same target are cleanly modeled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetActionType {
    #[default]
    Inhibitor,
    Agonist,
    Antagonist,
    Degrader,
    Modulator,
    Binder,
    Antibody,
    GeneSilencer,
    Other,
}

impl TargetActionType {
    pub const ALL: [TargetActionType; 9] = [
        TargetActionType::Inhibitor,
        TargetActionType::Agonist,
        TargetActionType::Antagonist,
        TargetActionType::Degrader,
        TargetActionType::Modulator,
        TargetActionType::Binder,
        TargetActionType::Antibody,
        TargetActionType::GeneSilencer,
        TargetActionType::Other,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            TargetActionType::Inhibitor => "inhibitor",
            TargetActionType::Agonist => "agonist",
            TargetActionType::Antagonist => "antagonist",
            TargetActionType::Degrader => "degrader",
            TargetActionType::Modulator => "modulator",
            TargetActionType::Binder => "binder",
            TargetActionType::Antibody => "antibody",
            TargetActionType::GeneSilencer => "gene_silencer",
            TargetActionType::Other => "other",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            TargetActionType::Inhibitor => "Inhibitor",
            TargetActionType::Agonist => "Agonist",
            TargetActionType::Antagonist => "Antagonist",
            TargetActionType::Degrader => "Degrader / PROTAC",
            TargetActionType::Modulator => "Modulator",
            TargetActionType::Binder => "Binder / ADC Target",
            TargetActionType::Antibody => "Blocking Antibody",
            TargetActionType::GeneSilencer => "Gene Silencer (RNAi/ASO)",
            TargetActionType::Other => "Other",
        }
    }
}

impl fmt::Display for TargetActionType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TargetActionType {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "inhibitor" => Ok(TargetActionType::Inhibitor),
            "agonist" => Ok(TargetActionType::Agonist),
            "antagonist" => Ok(TargetActionType::Antagonist),
            "degrader" | "protac" => Ok(TargetActionType::Degrader),
            "modulator" => Ok(TargetActionType::Modulator),
            "binder" | "adc_target" => Ok(TargetActionType::Binder),
            "antibody" => Ok(TargetActionType::Antibody),
            "gene_silencer" | "silencer" | "rnai" | "aso" => Ok(TargetActionType::GeneSilencer),
            "other" => Ok(TargetActionType::Other),
            other => Err(format!("unknown target action type: {other}")),
        }
    }
}

/// Persisted biological target (gene/protein) shared across tracked drug programs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BiologicalTarget {
    pub id: BiologicalTargetId,
    pub hgnc_symbol: String,
    pub name: String,
    #[serde(default)]
    pub ensembl_id: Option<String>,
    #[serde(default)]
    pub uniprot_id: Option<String>,
    #[serde(default)]
    pub biotype: Option<String>,
    #[serde(default)]
    pub pathway: Option<String>,
    #[serde(default)]
    pub biology_summary: String,
    #[serde(default)]
    pub open_targets_profile: Option<TargetBiologyProfile>,
    #[serde(default)]
    pub synced_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Many-to-many join linking a `DrugProgram` to a `BiologicalTarget` with its
/// pharmacological `action_type`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramTargetLink {
    pub program_id: DrugProgramId,
    pub target_id: BiologicalTargetId,
    pub action_type: TargetActionType,
    #[serde(default)]
    pub notes: String,
    pub created_at: DateTime<Utc>,
}

/// Compact joined badge describing a target linked to a program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramTargetBadge {
    pub target_id: BiologicalTargetId,
    pub hgnc_symbol: String,
    pub name: String,
    #[serde(default)]
    pub ensembl_id: Option<String>,
    #[serde(default)]
    pub uniprot_id: Option<String>,
    #[serde(default)]
    pub pathway: Option<String>,
    pub action_type: TargetActionType,
    #[serde(default)]
    pub notes: String,
}

// ---------------------------------------------------------------------------
// Open Targets GraphQL Profile DTOs
// ---------------------------------------------------------------------------

/// Live search hit from Open Targets (`search(entityNames: ["target"])`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenTargetsSearchHit {
    pub ensembl_id: String,
    pub approved_symbol: String,
    pub approved_name: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// Pathway reference from Open Targets (`target.pathways`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetPathwayRef {
    pub pathway_id: String,
    pub pathway: String,
    #[serde(default)]
    pub top_level_term: Option<String>,
}

/// Target–disease association with evidence datatype scores (0.0000 – 1.0000).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetDiseaseAssociation {
    pub disease_id: String,
    pub disease_name: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub overall_score: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub genetic_association: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub somatic_mutation: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub known_drug: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub animal_model: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub literature: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub affected_pathway: Option<Decimal>,
}

/// Druggability / tractability assessment bucket from Open Targets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetTractabilityBucket {
    /// Open Targets modality code (`SM`, `AB`, `PR`, `OC`).
    pub modality: String,
    pub label: String,
    pub value: bool,
}

/// Baseline RNA / protein tissue expression record from Open Targets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetBaselineExpression {
    #[serde(default)]
    pub tissue_id: Option<String>,
    pub tissue_name: String,
    pub datatype: String,
    pub datasource: String,
    pub unit: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub median: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub max: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub specificity_score: Option<Decimal>,
}

/// Direction & dosing of a target safety liability effect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetSafetyEffect {
    #[serde(default)]
    pub direction: Option<String>,
    #[serde(default)]
    pub dosing: Option<String>,
}

/// Target safety liability from Open Targets (`target.safetyLiabilities`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetSafetyLiability {
    pub event: String,
    #[serde(default)]
    pub event_id: Option<String>,
    #[serde(default)]
    pub datasource: Option<String>,
    #[serde(default)]
    pub literature: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub effects: Vec<TargetSafetyEffect>,
    #[serde(default)]
    pub tissues: Vec<String>,
}

/// Structured Open Targets Platform profile cached on a [`BiologicalTarget`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetBiologyProfile {
    pub ensembl_id: String,
    pub approved_symbol: String,
    pub approved_name: String,
    #[serde(default)]
    pub biotype: Option<String>,
    #[serde(default)]
    pub uniprot_id: Option<String>,
    #[serde(default)]
    pub function_descriptions: Vec<String>,
    #[serde(default)]
    pub pathways: Vec<TargetPathwayRef>,
    #[serde(default)]
    pub associated_diseases: Vec<TargetDiseaseAssociation>,
    #[serde(default)]
    pub tractability: Vec<TargetTractabilityBucket>,
    #[serde(default)]
    pub baseline_expressions: Vec<TargetBaselineExpression>,
    #[serde(default)]
    pub safety_liabilities: Vec<TargetSafetyLiability>,
    pub fetched_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// Engine Summaries for Target Biology
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeneticValidationTier {
    Strong,
    Moderate,
    Weak,
    None,
}

impl GeneticValidationTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            GeneticValidationTier::Strong => "strong",
            GeneticValidationTier::Moderate => "moderate",
            GeneticValidationTier::Weak => "weak",
            GeneticValidationTier::None => "none",
        }
    }
}

impl fmt::Display for GeneticValidationTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModalityTractabilitySummary {
    pub modality: String,
    pub modality_label: String,
    #[serde(default)]
    pub highest_evidence: Option<String>,
    #[serde(default)]
    pub positive_buckets: Vec<String>,
    pub is_tractable: bool,
}

/// Pure engine summary derived from a [`TargetBiologyProfile`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetBiologySummary {
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub genetic_validation_score: Option<Decimal>,
    pub genetic_validation_tier: GeneticValidationTier,
    #[serde(default)]
    pub matched_disease: Option<String>,
    pub associated_disease_count: usize,
    #[serde(default)]
    pub tractability_summary: Vec<ModalityTractabilitySummary>,
    pub safety_liability_count: usize,
    #[serde(default)]
    pub critical_organ_risks: Vec<String>,
    #[serde(default)]
    pub flags: Vec<String>,
}

/// Compact target biology summary embedded in [`crate::domain::alerts::AssetDossier`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DossierTargetSummary {
    pub target_id: BiologicalTargetId,
    pub hgnc_symbol: String,
    pub name: String,
    #[serde(default)]
    pub ensembl_id: Option<String>,
    #[serde(default)]
    pub uniprot_id: Option<String>,
    #[serde(default)]
    pub pathway: Option<String>,
    #[serde(default)]
    pub linked_programs: Vec<String>,
    #[serde(default)]
    pub biology_summary: Option<TargetBiologySummary>,
}

// ---------------------------------------------------------------------------
// Literature (Europe PMC) & Preclinical Rigor Checklist
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublicationSource {
    #[default]
    PubMed,
    Pmc,
    BioRxiv,
    MedRxiv,
    Preprint,
    Other,
}

impl PublicationSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            PublicationSource::PubMed => "pub_med",
            PublicationSource::Pmc => "pmc",
            PublicationSource::BioRxiv => "bio_rxiv",
            PublicationSource::MedRxiv => "med_rxiv",
            PublicationSource::Preprint => "preprint",
            PublicationSource::Other => "other",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            PublicationSource::PubMed => "PubMed",
            PublicationSource::Pmc => "PMC",
            PublicationSource::BioRxiv => "bioRxiv",
            PublicationSource::MedRxiv => "medRxiv",
            PublicationSource::Preprint => "Preprint",
            PublicationSource::Other => "Journal",
        }
    }

    pub fn is_preprint(&self) -> bool {
        matches!(
            self,
            PublicationSource::BioRxiv | PublicationSource::MedRxiv | PublicationSource::Preprint
        )
    }
}

impl fmt::Display for PublicationSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for PublicationSource {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pub_med" | "pubmed" | "med" => Ok(PublicationSource::PubMed),
            "pmc" => Ok(PublicationSource::Pmc),
            "bio_rxiv" | "biorxiv" => Ok(PublicationSource::BioRxiv),
            "med_rxiv" | "medrxiv" => Ok(PublicationSource::MedRxiv),
            "preprint" | "ppr" => Ok(PublicationSource::Preprint),
            "other" => Ok(PublicationSource::Other),
            other => Err(format!("unknown publication source: {other}")),
        }
    }
}

/// Optional 7-item preclinical rigor checklist attached to a [`LiteraturePaper`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PreclinicalRigorChecklist {
    #[serde(default)]
    pub sample_size_justified: Option<bool>,
    #[serde(default)]
    pub randomized: Option<bool>,
    #[serde(default)]
    pub blinded_assessment: Option<bool>,
    #[serde(default)]
    pub independent_replication: Option<bool>,
    #[serde(default)]
    pub human_primary_cells_or_pdx: Option<bool>,
    #[serde(default)]
    pub dose_response_and_pk_pd: Option<bool>,
    #[serde(default)]
    pub peer_reviewed: Option<bool>,
    #[serde(default)]
    pub notes: String,
}

impl PreclinicalRigorChecklist {
    pub fn has_any_assessment(&self) -> bool {
        self.sample_size_justified.is_some()
            || self.randomized.is_some()
            || self.blinded_assessment.is_some()
            || self.independent_replication.is_some()
            || self.human_primary_cells_or_pdx.is_some()
            || self.dose_response_and_pk_pd.is_some()
            || self.peer_reviewed.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PreclinicalRigorGrade {
    A,
    B,
    C,
    D,
    F,
}

impl fmt::Display for PreclinicalRigorGrade {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PreclinicalRigorGrade::A => f.write_str("A"),
            PreclinicalRigorGrade::B => f.write_str("B"),
            PreclinicalRigorGrade::C => f.write_str("C"),
            PreclinicalRigorGrade::D => f.write_str("D"),
            PreclinicalRigorGrade::F => f.write_str("F"),
        }
    }
}

/// Pure engine score computed from a [`PreclinicalRigorChecklist`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreclinicalRigorSummary {
    #[serde(with = "rust_decimal::serde::str")]
    pub score: Decimal,
    pub grade: PreclinicalRigorGrade,
    pub evaluated_count: u8,
    pub passed_count: u8,
    pub total_criteria: u8,
    #[serde(default)]
    pub red_flags: Vec<String>,
}

/// Live search hit from Europe PMC REST API.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiteratureSearchHit {
    pub external_key: String,
    #[serde(default)]
    pub pmid: Option<String>,
    #[serde(default)]
    pub pmcid: Option<String>,
    #[serde(default)]
    pub doi: Option<String>,
    pub source: PublicationSource,
    pub title: String,
    #[serde(default)]
    pub authors: String,
    #[serde(default)]
    pub journal: Option<String>,
    #[serde(default)]
    pub pub_year: Option<i32>,
    #[serde(default)]
    pub published_date: Option<NaiveDate>,
    #[serde(default)]
    pub abstract_text: Option<String>,
    #[serde(default)]
    pub cited_by_count: u32,
    #[serde(default)]
    pub is_open_access: bool,
    #[serde(default)]
    pub is_preprint: bool,
    #[serde(default)]
    pub url: Option<String>,
}

/// Persisted PubMed / PMC / bioRxiv / medRxiv literature paper linked to a drug,
/// target, asset, or clinical trial NCT ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiteraturePaper {
    pub id: LiteraturePaperId,
    pub external_key: String,
    #[serde(default)]
    pub asset_id: Option<AssetId>,
    #[serde(default)]
    pub program_id: Option<DrugProgramId>,
    #[serde(default)]
    pub target_id: Option<BiologicalTargetId>,
    #[serde(default)]
    pub nct_id: Option<String>,
    #[serde(default)]
    pub pmid: Option<String>,
    #[serde(default)]
    pub pmcid: Option<String>,
    #[serde(default)]
    pub doi: Option<String>,
    pub source: PublicationSource,
    pub title: String,
    #[serde(default)]
    pub authors: String,
    #[serde(default)]
    pub journal: Option<String>,
    #[serde(default)]
    pub pub_year: Option<i32>,
    #[serde(default)]
    pub published_date: Option<NaiveDate>,
    #[serde(default)]
    pub abstract_text: Option<String>,
    #[serde(default)]
    pub cited_by_count: u32,
    #[serde(default)]
    pub is_open_access: bool,
    #[serde(default)]
    pub is_preprint: bool,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub query_tag: Option<String>,
    #[serde(default)]
    pub preclinical_rigor: Option<PreclinicalRigorChecklist>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl LiteraturePaper {
    /// Returns `true` if either the explicit `is_preprint` flag is set or the
    /// paper's [`PublicationSource`] is a preprint server (`bioRxiv`, `medRxiv`, `Preprint`).
    #[must_use]
    pub fn effective_is_preprint(&self) -> bool {
        self.is_preprint || self.source.is_preprint()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hgnc_normalization_trims_and_uppercases() {
        assert_eq!(normalize_hgnc_symbol(" kras ").unwrap(), "KRAS");
        assert_eq!(normalize_hgnc_symbol("hla-drb1").unwrap(), "HLA-DRB1");
        assert!(normalize_hgnc_symbol("   ").is_err());
        assert!(normalize_hgnc_symbol("BAD SYMBOL").is_err());
    }

    #[test]
    fn target_action_type_round_trip() {
        for kind in TargetActionType::ALL {
            let parsed = TargetActionType::from_str(kind.as_str()).expect("valid action");
            assert_eq!(parsed, kind);
            let json = serde_json::to_value(kind).expect("serialize");
            assert_eq!(json, serde_json::Value::String(kind.as_str().to_string()));
            let back: TargetActionType = serde_json::from_value(json).expect("deserialize");
            assert_eq!(back, kind);
        }
    }

    #[test]
    fn publication_source_round_trip() {
        let all = [
            PublicationSource::PubMed,
            PublicationSource::Pmc,
            PublicationSource::BioRxiv,
            PublicationSource::MedRxiv,
            PublicationSource::Preprint,
            PublicationSource::Other,
        ];
        for src in all {
            let parsed = PublicationSource::from_str(src.as_str()).expect("valid source");
            assert_eq!(parsed, src);
        }
        assert!(PublicationSource::BioRxiv.is_preprint());
        assert!(PublicationSource::MedRxiv.is_preprint());
        assert!(!PublicationSource::PubMed.is_preprint());
    }
}
