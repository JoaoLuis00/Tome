//! Research hub domain types (zero I/O, exact `Decimal`).

use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Datelike, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::clinical_evidence::{PosCalibration, TherapeuticArea};
use crate::ids::{
    AnalystRatingId, AssetId, CatalystId, ClinicalTrialId, DrugProgramId, ResearchNoteId,
    TrialRevisionId, WatchlistId,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Watchlist {
    pub id: WatchlistId,
    pub name: String,
    pub position: i64,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThesisStance {
    Bullish,
    Neutral,
    Bearish,
    #[default]
    Watching,
}

impl ThesisStance {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bullish => "bullish",
            Self::Neutral => "neutral",
            Self::Bearish => "bearish",
            Self::Watching => "watching",
        }
    }
}

impl fmt::Display for ThesisStance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ThesisStance {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "bullish" => Ok(Self::Bullish),
            "neutral" => Ok(Self::Neutral),
            "bearish" => Ok(Self::Bearish),
            "watching" => Ok(Self::Watching),
            other => Err(format!("invalid thesis stance: '{other}'")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Conviction {
    High,
    #[default]
    Medium,
    Low,
    Speculative,
    Pass,
}

impl Conviction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
            Self::Speculative => "speculative",
            Self::Pass => "pass",
        }
    }
}

impl fmt::Display for Conviction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Conviction {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "high" => Ok(Self::High),
            "medium" => Ok(Self::Medium),
            "low" => Ok(Self::Low),
            "speculative" => Ok(Self::Speculative),
            "pass" => Ok(Self::Pass),
            other => Err(format!("invalid conviction: '{other}'")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetThesis {
    pub asset_id: AssetId,
    pub stance: ThesisStance,
    pub conviction: Conviction,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub fair_value: Option<Decimal>,
    pub body_md: String,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteCategory {
    TrialData,
    Filing,
    Dilution,
    Conference,
    Earnings,
    ThesisUpdate,
    #[default]
    General,
}

impl NoteCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TrialData => "trial_data",
            Self::Filing => "filing",
            Self::Dilution => "dilution",
            Self::Conference => "conference",
            Self::Earnings => "earnings",
            Self::ThesisUpdate => "thesis_update",
            Self::General => "general",
        }
    }
}

impl fmt::Display for NoteCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for NoteCategory {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "trial_data" | "trialdata" => Ok(Self::TrialData),
            "filing" => Ok(Self::Filing),
            "dilution" => Ok(Self::Dilution),
            "conference" => Ok(Self::Conference),
            "earnings" => Ok(Self::Earnings),
            "thesis_update" | "thesisupdate" => Ok(Self::ThesisUpdate),
            "general" => Ok(Self::General),
            other => Err(format!("invalid note category: '{other}'")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchNote {
    pub id: ResearchNoteId,
    pub asset_id: AssetId,
    pub note_date: NaiveDate,
    pub category: NoteCategory,
    pub title: String,
    pub body_md: String,
    pub filing_accession: Option<String>,
    pub program_id: Option<String>,
    pub catalyst_id: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalystAction {
    Initiated,
    Upgraded,
    Downgraded,
    #[default]
    Maintained,
    Reiterated,
}

impl AnalystAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Initiated => "initiated",
            Self::Upgraded => "upgraded",
            Self::Downgraded => "downgraded",
            Self::Maintained => "maintained",
            Self::Reiterated => "reiterated",
        }
    }
}

impl fmt::Display for AnalystAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AnalystAction {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "initiated" => Ok(Self::Initiated),
            "upgraded" => Ok(Self::Upgraded),
            "downgraded" => Ok(Self::Downgraded),
            "maintained" => Ok(Self::Maintained),
            "reiterated" => Ok(Self::Reiterated),
            other => Err(format!("invalid analyst action: '{other}'")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalystRating {
    pub id: AnalystRatingId,
    pub asset_id: AssetId,
    pub firm: String,
    pub rating: String,
    pub action: AnalystAction,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub price_target: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub prior_price_target: Option<Decimal>,
    pub rating_date: NaiveDate,
    pub source: String,
    pub external_id: Option<String>,
    pub notes: Option<String>,
    pub created_at: DateTime<Utc>,
}

// ---- Phase 6B: External IDs, SEC Filings & Biotech Runway ----

/// Provider key for 10-digit zero-padded SEC EDGAR CIKs in `asset_external_ids`.
pub const PROVIDER_SEC_CIK: &str = "sec_cik";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetExternalId {
    pub asset_id: AssetId,
    pub provider: String,
    pub external_id: String,
    pub metadata_json: Option<String>,
    pub synced_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilingCategory {
    Financial,
    Material,
    Dilution,
    Ownership,
    #[default]
    Other,
}

impl FilingCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Financial => "financial",
            Self::Material => "material",
            Self::Dilution => "dilution",
            Self::Ownership => "ownership",
            Self::Other => "other",
        }
    }

    /// Classifies an SEC form type (e.g. `10-Q`, `8-K`, `S-3ASR`, `424B5`, `SC 13D/A`)
    /// into a research-focused filing category.
    pub fn from_form_type(form: &str) -> Self {
        let norm = form.trim().to_ascii_uppercase();
        let base = norm.strip_suffix("/A").unwrap_or(&norm);
        match base {
            "10-K" | "10-Q" | "20-F" | "40-F" | "10-KT" | "10-QT" => Self::Financial,
            "8-K" | "6-K" => Self::Material,
            "S-3" | "S-3ASR" | "S-3MEF" | "424B5" | "424B4" | "424B3" | "424B2" | "S-1"
            | "S-1MEF" | "F-3" | "F-3ASR" | "F-1" | "EFFECT" | "RW" => Self::Dilution,
            "3" | "4" | "5" | "SC 13D" | "SC 13G" | "SCHEDULE 13D" | "SCHEDULE 13G" => {
                Self::Ownership
            }
            _ => Self::Other,
        }
    }
}

impl fmt::Display for FilingCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for FilingCategory {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "financial" | "10-k" | "10-q" => Ok(Self::Financial),
            "material" | "8-k" => Ok(Self::Material),
            "dilution" => Ok(Self::Dilution),
            "ownership" => Ok(Self::Ownership),
            "other" => Ok(Self::Other),
            other => Err(format!("invalid filing category: '{other}'")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecFiling {
    pub asset_id: AssetId,
    pub accession_number: String,
    pub form_type: String,
    pub category: FilingCategory,
    pub filing_date: NaiveDate,
    pub report_date: Option<NaiveDate>,
    pub primary_document: Option<String>,
    pub description: Option<String>,
    pub sec_url: String,
    pub source: String,
    #[serde(default)]
    pub items: Vec<String>,
}

/// Stripped plain-text cache of an SEC Form 8-K / 6-K primary filing body or
/// Exhibit 99.1 / 99.2 document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecFilingDocument {
    pub asset_id: AssetId,
    pub accession_number: String,
    /// Document role within the filing: `"primary"`, `"ex99_1"`, or `"ex99_2"`.
    pub doc_role: String,
    /// SEC document type label (e.g. `"8-K"`, `"6-K"`, `"EX-99.1"`, `"EX-99.2"`).
    pub doc_type: String,
    pub filename: String,
    pub description: Option<String>,
    pub sec_url: String,
    pub plain_text: String,
    pub char_count: usize,
    pub excerpt: String,
    pub fetched_at: DateTime<Utc>,
}

/// Lightweight metadata view of a cached `SecFilingDocument` (omits `plain_text` blob).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecFilingDocumentMeta {
    pub asset_id: AssetId,
    pub accession_number: String,
    pub doc_role: String,
    pub doc_type: String,
    pub filename: String,
    pub description: Option<String>,
    pub sec_url: String,
    pub char_count: usize,
    pub excerpt: String,
    pub fetched_at: DateTime<Utc>,
    #[serde(default)]
    pub filing_date: Option<NaiveDate>,
    #[serde(default)]
    pub form_type: Option<String>,
}

/// Deterministically extracted clinical, regulatory, and cash-runway signals
/// from a cached SEC filing or exhibit plain-text document.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ExtractedFilingSignals {
    #[serde(default)]
    pub nct_ids: Vec<String>,
    #[serde(default)]
    pub p_values: Vec<String>,
    #[serde(default)]
    pub hazard_ratios: Vec<String>,
    #[serde(default)]
    pub endpoint_met: Option<bool>,
    #[serde(default)]
    pub is_interim: bool,
    pub analysis_population: String,
    #[serde(default)]
    pub pdufa_mentions: Vec<String>,
    #[serde(default)]
    pub cash_guidance_mentions: Vec<String>,
    #[serde(default)]
    pub clinical_highlights: Vec<String>,
}

/// Pre-populated draft payload for creating a `TrialReadout` (and optional
/// `ReadoutEndpoint`) from a cached SEC filing or Exhibit 99.1 / 99.2 document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilingReadoutDraft {
    #[serde(default)]
    pub suggested_nct_id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub readout_date: Option<NaiveDate>,
    pub source_url: String,
    pub is_interim: bool,
    pub primary_endpoint_name: String,
    pub endpoint_type: String,
    pub analysis_population: String,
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
    #[serde(default)]
    pub primary_endpoint_met: Option<bool>,
    pub raw_notes: String,
}

/// Cached XBRL financials paired with optional manual / pro-forma overrides.
///
/// Sign convention for `quarterly_operating_burn` and `override_quarterly_burn`:
/// - Positive values represent cash outflow (burn) per quarter.
/// - Zero or negative values represent cash-flow positive / self-funding operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BiotechFinancials {
    pub asset_id: AssetId,
    pub reporting_currency: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub cash_and_equivalents: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub marketable_securities: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub total_debt: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub quarterly_operating_burn: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub rd_expense_ttm: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub shares_outstanding: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub shares_1y_ago: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub shares_3y_ago: Option<Decimal>,
    pub period_end_date: Option<NaiveDate>,
    pub xbrl_synced_at: Option<DateTime<Utc>>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub override_cash: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub override_debt: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub override_quarterly_burn: Option<Decimal>,
    pub stated_runway_note: Option<String>,
    pub shelf_atm_notes: Option<String>,
    pub override_updated_at: Option<DateTime<Utc>>,
}

impl BiotechFinancials {
    pub fn empty(asset_id: AssetId, reporting_currency: impl Into<String>) -> Self {
        Self {
            asset_id,
            reporting_currency: reporting_currency.into(),
            cash_and_equivalents: None,
            marketable_securities: None,
            total_debt: None,
            quarterly_operating_burn: None,
            rd_expense_ttm: None,
            shares_outstanding: None,
            shares_1y_ago: None,
            shares_3y_ago: None,
            period_end_date: None,
            xbrl_synced_at: None,
            override_cash: None,
            override_debt: None,
            override_quarterly_burn: None,
            stated_runway_note: None,
            shelf_atm_notes: None,
            override_updated_at: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunwayStatus {
    Burning,
    CashFlowPositive,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunwayTier {
    Critical,
    Watch,
    Healthy,
    CashFlowPositive,
    Unknown,
}

/// Pure engine output summarizing effective cash, burn, runway, and dilution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunwaySummary {
    pub reporting_currency: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub total_cash: Option<Decimal>,
    pub cash_is_override: bool,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub total_debt: Option<Decimal>,
    #[serde(default)]
    pub debt_is_override: bool,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub net_cash: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub effective_quarterly_burn: Option<Decimal>,
    pub burn_is_override: bool,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub monthly_burn: Option<Decimal>,
    /// Remaining estimated runway months as of `today` (rolled forward from `anchor_date`).
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub runway_months: Option<Decimal>,
    /// Runway months as of `anchor_date` (`period_end_date` or `override_updated_at`) before rolling forward.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub reported_runway_months: Option<Decimal>,
    #[serde(default)]
    pub anchor_date: Option<NaiveDate>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub elapsed_months: Option<Decimal>,
    pub cash_out_date: Option<NaiveDate>,
    pub status: RunwayStatus,
    pub tier: RunwayTier,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub dilution_1y_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub dilution_3y_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub rd_expense_ttm: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub shares_outstanding: Option<Decimal>,
    pub period_end_date: Option<NaiveDate>,
}

/// Normalizes a raw CIK string into a 10-digit zero-padded SEC CIK.
pub fn normalize_sec_cik(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("SEC CIK cannot be empty".into());
    }
    if trimmed.len() > 10 || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "invalid SEC CIK '{trimmed}' (expected 1 to 10 ASCII digits)"
        ));
    }
    let stripped = trimmed.trim_start_matches('0');
    if stripped.is_empty() {
        return Err("SEC CIK must be a positive integer".into());
    }
    Ok(format!("{stripped:0>10}"))
}

// ---------------------------------------------------------------------------
// Phase 6C — Drug Pipeline, ClinicalTrials.gov v2 & Catalysts
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DrugModality {
    SmallMolecule,
    Antibody,
    Bispecific,
    Adc,
    Degrader,
    Radioligand,
    Mrna,
    Aso,
    GeneTherapy,
    GeneEditing,
    CellTherapy,
    Peptide,
    Rnai,
    #[default]
    Other,
}

impl DrugModality {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SmallMolecule => "small_molecule",
            Self::Antibody => "antibody",
            Self::Bispecific => "bispecific",
            Self::Adc => "adc",
            Self::Degrader => "degrader",
            Self::Radioligand => "radioligand",
            Self::Mrna => "mrna",
            Self::Aso => "aso",
            Self::GeneTherapy => "gene_therapy",
            Self::GeneEditing => "gene_editing",
            Self::CellTherapy => "cell_therapy",
            Self::Peptide => "peptide",
            Self::Rnai => "rnai",
            Self::Other => "other",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::SmallMolecule => "Small Molecule",
            Self::Antibody => "Antibody",
            Self::Bispecific => "Bispecific",
            Self::Adc => "ADC",
            Self::Degrader => "Degrader / Glue",
            Self::Radioligand => "Radioligand",
            Self::Mrna => "mRNA",
            Self::Aso => "ASO",
            Self::GeneTherapy => "Gene Therapy",
            Self::GeneEditing => "Gene Editing",
            Self::CellTherapy => "Cell Therapy",
            Self::Peptide => "Peptide",
            Self::Rnai => "RNAi",
            Self::Other => "Other",
        }
    }
}

impl fmt::Display for DrugModality {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DrugModality {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "small_molecule" | "small molecule" => Ok(Self::SmallMolecule),
            "antibody" | "mab" => Ok(Self::Antibody),
            "bispecific" | "bsab" | "multispecific" => Ok(Self::Bispecific),
            "adc" => Ok(Self::Adc),
            "degrader" | "protac" | "molecular_glue" | "molecular glue" => Ok(Self::Degrader),
            "radioligand" | "rlt" | "radiopharmaceutical" => Ok(Self::Radioligand),
            "mrna" => Ok(Self::Mrna),
            "aso" | "antisense" => Ok(Self::Aso),
            "gene_therapy" | "gene therapy" => Ok(Self::GeneTherapy),
            "gene_editing" | "gene editing" | "crispr" => Ok(Self::GeneEditing),
            "cell_therapy" | "cell therapy" => Ok(Self::CellTherapy),
            "peptide" => Ok(Self::Peptide),
            "rnai" => Ok(Self::Rnai),
            "other" => Ok(Self::Other),
            other => Err(format!("unknown drug modality '{other}'")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgramStage {
    #[default]
    Preclinical,
    Phase1,
    #[serde(rename = "phase1_2")]
    Phase1_2,
    Phase2,
    #[serde(rename = "phase2_3")]
    Phase2_3,
    Phase3,
    Filed,
    Approved,
    Discontinued,
}

impl ProgramStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Preclinical => "preclinical",
            Self::Phase1 => "phase1",
            Self::Phase1_2 => "phase1_2",
            Self::Phase2 => "phase2",
            Self::Phase2_3 => "phase2_3",
            Self::Phase3 => "phase3",
            Self::Filed => "filed",
            Self::Approved => "approved",
            Self::Discontinued => "discontinued",
        }
    }

    /// Sort key for selecting the most advanced active stage in an asset's pipeline.
    pub fn rank(self) -> u8 {
        match self {
            Self::Discontinued => 0,
            Self::Preclinical => 1,
            Self::Phase1 => 2,
            Self::Phase1_2 => 3,
            Self::Phase2 => 4,
            Self::Phase2_3 => 5,
            Self::Phase3 => 6,
            Self::Filed => 7,
            Self::Approved => 8,
        }
    }
}

impl fmt::Display for ProgramStage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ProgramStage {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "preclinical" => Ok(Self::Preclinical),
            "phase1" | "phase_1" | "phase 1" => Ok(Self::Phase1),
            "phase1_2" | "phase_1_2" | "phase 1/2" | "phase1/2" => Ok(Self::Phase1_2),
            "phase2" | "phase_2" | "phase 2" => Ok(Self::Phase2),
            "phase2_3" | "phase_2_3" | "phase 2/3" | "phase2/3" => Ok(Self::Phase2_3),
            "phase3" | "phase_3" | "phase 3" => Ok(Self::Phase3),
            "filed" | "nda_bla" | "nda/bla" => Ok(Self::Filed),
            "approved" => Ok(Self::Approved),
            "discontinued" => Ok(Self::Discontinued),
            other => Err(format!("unknown program stage '{other}'")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrugProgram {
    pub id: DrugProgramId,
    pub asset_id: AssetId,
    pub name: String,
    pub modality: DrugModality,
    pub mechanism_of_action: String,
    pub indication: String,
    #[serde(default)]
    pub therapeutic_area: Option<TherapeuticArea>,
    pub stage: ProgramStage,
    pub is_lead: bool,
    pub partner_name: Option<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub peak_sales_usd: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub probability_of_success: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ownership_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub peak_sales_multiple: Option<Decimal>,
    pub source: String,
    pub external_id: Option<String>,
    pub notes: String,
    pub position: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Pure engine output for an individual drug program's rNPV-lite estimate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramValuation {
    pub program_id: DrugProgramId,
    pub included_in_total: bool,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub effective_ownership_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub effective_multiple: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub risk_adjusted_peak_sales_usd: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub estimated_value_usd: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub evidence_pos_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub evidence_risk_adjusted_peak_sales_usd: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub evidence_estimated_value_usd: Option<Decimal>,
    #[serde(default)]
    pub pos_calibration: Option<PosCalibration>,
}

/// Pure engine output summarizing an asset's rNPV-lite pipeline valuation vs Enterprise Value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineValuationSummary {
    pub active_program_count: usize,
    pub valued_program_count: usize,
    pub lead_stage: Option<ProgramStage>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub total_risk_adjusted_peak_sales_usd: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub total_pipeline_value_usd: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub evidence_total_risk_adjusted_peak_sales_usd: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub evidence_total_pipeline_value_usd: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub enterprise_value_usd: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub pipeline_to_ev_ratio: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub evidence_pipeline_to_ev_ratio: Option<Decimal>,
    pub programs: Vec<ProgramValuation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DatePrecision {
    #[default]
    Exact,
    Month,
    Quarter,
    Half,
    Year,
}

impl DatePrecision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Month => "month",
            Self::Quarter => "quarter",
            Self::Half => "half",
            Self::Year => "year",
        }
    }
}

impl fmt::Display for DatePrecision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DatePrecision {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "exact" => Ok(Self::Exact),
            "month" => Ok(Self::Month),
            "quarter" => Ok(Self::Quarter),
            "half" => Ok(Self::Half),
            "year" => Ok(Self::Year),
            other => Err(format!("unknown date precision '{other}'")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TrialArmGroup {
    pub label: String,
    #[serde(default)]
    pub arm_type: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub intervention_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TrialOutcome {
    pub measure: String,
    #[serde(default)]
    pub time_frame: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndpointHardness {
    HardClinical,
    ValidatedSurrogate,
    ExploratoryBiomarker,
    SafetyPk,
    #[default]
    Unknown,
}

impl EndpointHardness {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HardClinical => "hard_clinical",
            Self::ValidatedSurrogate => "validated_surrogate",
            Self::ExploratoryBiomarker => "exploratory_biomarker",
            Self::SafetyPk => "safety_pk",
            Self::Unknown => "unknown",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::HardClinical => "Hard Clinical",
            Self::ValidatedSurrogate => "Validated Surrogate",
            Self::ExploratoryBiomarker => "Exploratory / Biomarker",
            Self::SafetyPk => "Safety / PK",
            Self::Unknown => "Unknown",
        }
    }
}

impl fmt::Display for EndpointHardness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for EndpointHardness {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "hard_clinical" => Ok(Self::HardClinical),
            "validated_surrogate" => Ok(Self::ValidatedSurrogate),
            "exploratory_biomarker" => Ok(Self::ExploratoryBiomarker),
            "safety_pk" => Ok(Self::SafetyPk),
            "unknown" => Ok(Self::Unknown),
            other => Err(format!("unknown endpoint hardness '{other}'")),
        }
    }
}

/// Deep ClinicalTrials.gov v2 protocol metadata captured during search and sync.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TrialProtocolDetails {
    #[serde(default)]
    pub acronym: Option<String>,
    #[serde(default)]
    pub sponsor: Option<String>,
    #[serde(default)]
    pub sponsor_class: Option<String>,
    #[serde(default)]
    pub collaborators: Vec<String>,
    #[serde(default)]
    pub study_type: Option<String>,
    #[serde(default)]
    pub allocation: Option<String>,
    #[serde(default)]
    pub intervention_model: Option<String>,
    #[serde(default)]
    pub masking: Option<String>,
    #[serde(default)]
    pub masked_roles: Vec<String>,
    #[serde(default)]
    pub primary_purpose: Option<String>,
    #[serde(default)]
    pub enrollment_type: Option<String>,
    #[serde(default)]
    pub start_date: Option<NaiveDate>,
    #[serde(default)]
    pub last_update_post_date: Option<NaiveDate>,
    #[serde(default)]
    pub why_stopped: Option<String>,
    #[serde(default)]
    pub has_results: bool,
    #[serde(default)]
    pub site_count: Option<i64>,
    #[serde(default)]
    pub countries: Vec<String>,
    #[serde(default)]
    pub arm_groups: Vec<TrialArmGroup>,
    #[serde(default)]
    pub primary_outcomes: Vec<TrialOutcome>,
    #[serde(default)]
    pub secondary_outcomes: Vec<TrialOutcome>,
    #[serde(default)]
    pub eligibility_sex: Option<String>,
    #[serde(default)]
    pub eligibility_min_age: Option<String>,
    #[serde(default)]
    pub eligibility_max_age: Option<String>,
    #[serde(default)]
    pub healthy_volunteers: Option<bool>,
    #[serde(default)]
    pub eligibility_criteria: Option<String>,
    #[serde(default)]
    pub has_dmc: Option<bool>,
    #[serde(default)]
    pub recruiting_site_count: Option<u32>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub us_eu_site_share_pct: Option<Decimal>,
    #[serde(default)]
    pub intervention_descriptions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialRigorDimension {
    pub key: String,
    pub label: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub score: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub max_score: Decimal,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialRigorScore {
    #[serde(with = "rust_decimal::serde::str")]
    pub total: Decimal,
    pub grade: String,
    pub endpoint_hardness: EndpointHardness,
    pub endpoint_hardness_is_override: bool,
    pub flags: Vec<String>,
    pub dimensions: Vec<TrialRigorDimension>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrialAmendmentKind {
    StatusChanged,
    PrimaryCompletionChanged,
    EnrollmentChanged,
    PrimaryEndpointChanged,
    ArmsChanged,
    ResultsPosted,
    WhyStoppedAdded,
    EligibilityChanged,
    OutcomeTimeframeChanged,
    SiteFootprintShrunk,
    SecondaryOutcomeChanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrialAmendmentSeverity {
    Info,
    Warning,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialAmendment {
    pub kind: TrialAmendmentKind,
    pub field: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub severity: TrialAmendmentSeverity,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialRevision {
    pub id: TrialRevisionId,
    pub trial_id: ClinicalTrialId,
    pub nct_id: String,
    pub detected_at: DateTime<Utc>,
    pub summary: String,
    pub amendments: Vec<TrialAmendment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClinicalTrial {
    pub id: ClinicalTrialId,
    pub asset_id: AssetId,
    pub program_id: Option<DrugProgramId>,
    pub nct_id: String,
    pub brief_title: String,
    pub phase: String,
    pub overall_status: String,
    pub conditions: Vec<String>,
    pub interventions: Vec<String>,
    pub enrollment: Option<i64>,
    pub primary_completion_date: Option<NaiveDate>,
    pub primary_completion_precision: Option<DatePrecision>,
    pub completion_date: Option<NaiveDate>,
    pub prev_status: Option<String>,
    pub prev_primary_completion_date: Option<NaiveDate>,
    #[serde(default)]
    pub protocol: Option<TrialProtocolDetails>,
    #[serde(default)]
    pub endpoint_hardness_override: Option<EndpointHardness>,
    pub source: String,
    pub external_id: Option<String>,
    pub last_synced_at: Option<DateTime<Utc>>,
    pub notes: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Lightweight study record returned by `ClinicalTrialsProvider` searches and NCT lookups.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClinicalTrialSearchHit {
    pub nct_id: String,
    pub brief_title: String,
    pub sponsor: String,
    pub phase: String,
    pub overall_status: String,
    pub conditions: Vec<String>,
    pub interventions: Vec<String>,
    pub enrollment: Option<i64>,
    pub primary_completion_date: Option<NaiveDate>,
    pub primary_completion_precision: Option<DatePrecision>,
    pub completion_date: Option<NaiveDate>,
    #[serde(default)]
    pub protocol: Option<TrialProtocolDetails>,
}

/// Captures status, date, and protocol changes detected during a trial sync.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialDiff {
    pub trial_id: ClinicalTrialId,
    pub nct_id: String,
    pub status_changed: bool,
    pub old_status: Option<String>,
    pub new_status: String,
    pub primary_completion_changed: bool,
    pub old_primary_completion_date: Option<NaiveDate>,
    pub new_primary_completion_date: Option<NaiveDate>,
    #[serde(default)]
    pub amendments: Vec<TrialAmendment>,
}

impl TrialDiff {
    pub fn has_changes(&self) -> bool {
        self.status_changed || self.primary_completion_changed || !self.amendments.is_empty()
    }
}

/// Query parameters for indication/MoA competitive landscape & trial graveyard lookups.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LandscapeQuery {
    #[serde(default)]
    pub condition: String,
    #[serde(default)]
    pub terms: String,
    #[serde(default)]
    pub statuses: Vec<String>,
    #[serde(default)]
    pub phases: Vec<String>,
    #[serde(default)]
    pub limit: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReasonCategory {
    EfficacyFutility,
    SafetyToxicity,
    EnrollmentOperational,
    BusinessStrategic,
    Other,
}

impl StopReasonCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::EfficacyFutility => "Efficacy / Futility",
            Self::SafetyToxicity => "Safety / Toxicity",
            Self::EnrollmentOperational => "Enrollment / Operational",
            Self::BusinessStrategic => "Business / Strategic",
            Self::Other => "Other / Unspecified",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopReasonCount {
    pub category: StopReasonCategory,
    pub label: String,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhaseCount {
    pub phase: String,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LandscapeSummary {
    pub total_hits: usize,
    pub active_count: usize,
    pub completed_count: usize,
    pub graveyard_count: usize,
    pub industry_count: usize,
    pub with_results_count: usize,
    pub earliest_active_completion: Option<NaiveDate>,
    pub by_phase: Vec<PhaseCount>,
    pub stop_reasons: Vec<StopReasonCount>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramLandscapeResponse {
    pub query: LandscapeQuery,
    pub summary: LandscapeSummary,
    pub active_rivals: Vec<ClinicalTrialSearchHit>,
    pub graveyard: Vec<ClinicalTrialSearchHit>,
    pub completed: Vec<ClinicalTrialSearchHit>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalystType {
    Pdufa,
    AdCom,
    Phase1Readout,
    Phase2Readout,
    Phase3Readout,
    IndFiling,
    NdaBlaFiling,
    Conference,
    Earnings,
    Financing,
    #[default]
    Other,
}

impl CatalystType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pdufa => "pdufa",
            Self::AdCom => "ad_com",
            Self::Phase1Readout => "phase1_readout",
            Self::Phase2Readout => "phase2_readout",
            Self::Phase3Readout => "phase3_readout",
            Self::IndFiling => "ind_filing",
            Self::NdaBlaFiling => "nda_bla_filing",
            Self::Conference => "conference",
            Self::Earnings => "earnings",
            Self::Financing => "financing",
            Self::Other => "other",
        }
    }
}

impl fmt::Display for CatalystType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CatalystType {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pdufa" => Ok(Self::Pdufa),
            "ad_com" | "adcom" => Ok(Self::AdCom),
            "phase1_readout" | "phase_1_readout" => Ok(Self::Phase1Readout),
            "phase2_readout" | "phase_2_readout" => Ok(Self::Phase2Readout),
            "phase3_readout" | "phase_3_readout" => Ok(Self::Phase3Readout),
            "ind_filing" => Ok(Self::IndFiling),
            "nda_bla_filing" => Ok(Self::NdaBlaFiling),
            "conference" => Ok(Self::Conference),
            "earnings" => Ok(Self::Earnings),
            "financing" => Ok(Self::Financing),
            "other" => Ok(Self::Other),
            other => Err(format!("unknown catalyst type '{other}'")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalystImpact {
    Binary,
    High,
    #[default]
    Medium,
    Low,
}

impl CatalystImpact {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Binary => "binary",
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }
}

impl fmt::Display for CatalystImpact {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CatalystImpact {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "binary" => Ok(Self::Binary),
            "high" => Ok(Self::High),
            "medium" => Ok(Self::Medium),
            "low" => Ok(Self::Low),
            other => Err(format!("unknown catalyst impact '{other}'")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalystOutcome {
    #[default]
    Upcoming,
    Hit,
    Mixed,
    Miss,
    Delayed,
    Cancelled,
}

impl CatalystOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Upcoming => "upcoming",
            Self::Hit => "hit",
            Self::Mixed => "mixed",
            Self::Miss => "miss",
            Self::Delayed => "delayed",
            Self::Cancelled => "cancelled",
        }
    }
}

impl fmt::Display for CatalystOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CatalystOutcome {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "upcoming" => Ok(Self::Upcoming),
            "hit" => Ok(Self::Hit),
            "mixed" => Ok(Self::Mixed),
            "miss" => Ok(Self::Miss),
            "delayed" => Ok(Self::Delayed),
            "cancelled" | "canceled" => Ok(Self::Cancelled),
            other => Err(format!("unknown catalyst outcome '{other}'")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalyst {
    pub id: CatalystId,
    pub asset_id: AssetId,
    pub program_id: Option<DrugProgramId>,
    pub trial_id: Option<ClinicalTrialId>,
    pub title: String,
    pub catalyst_type: CatalystType,
    pub date_precision: DatePrecision,
    pub target_date: NaiveDate,
    pub date_label: String,
    pub impact: CatalystImpact,
    pub outcome: CatalystOutcome,
    pub outcome_notes: String,
    pub source: String,
    pub external_id: Option<String>,
    pub notes: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Normalizes a ClinicalTrials.gov identifier into uppercase `NCT` + 8 digits (non-zero).
pub fn normalize_nct_id(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().to_ascii_uppercase();
    if trimmed.len() == 11
        && trimmed.starts_with("NCT")
        && trimmed[3..].bytes().all(|b| b.is_ascii_digit())
        && !trimmed[3..].bytes().all(|b| b == b'0')
    {
        Ok(trimmed)
    } else {
        Err(format!(
            "invalid NCT identifier '{raw}' (expected NCT followed by 8 non-zero digits, e.g. NCT06068946)"
        ))
    }
}

/// Returns the last calendar day of `(year, month)`.
pub fn month_end(year: i32, month: u32) -> Option<NaiveDate> {
    if !(1..=12).contains(&month) {
        return None;
    }
    let (next_y, next_m) = if month == 12 {
        (year.checked_add(1)?, 1)
    } else {
        (year, month + 1)
    };
    NaiveDate::from_ymd_opt(next_y, next_m, 1)?.pred_opt()
}

fn month_abbrev(month: u32) -> &'static str {
    match month {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "???",
    }
}

fn parse_month_name(tok: &str) -> Option<u32> {
    match tok.trim().to_ascii_lowercase().as_str() {
        "jan" | "january" => Some(1),
        "feb" | "february" => Some(2),
        "mar" | "march" => Some(3),
        "apr" | "april" => Some(4),
        "may" => Some(5),
        "jun" | "june" => Some(6),
        "jul" | "july" => Some(7),
        "aug" | "august" => Some(8),
        "sep" | "sept" | "september" => Some(9),
        "oct" | "october" => Some(10),
        "nov" | "november" => Some(11),
        "dec" | "december" => Some(12),
        _ => None,
    }
}

fn parse_year_4(tok: &str) -> Option<i32> {
    if tok.len() != 4 || !tok.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let y = tok.parse::<i32>().ok()?;
    (1900..=2200).contains(&y).then_some(y)
}

fn validate_year_bounds(year: i32) -> Result<i32, String> {
    if (1900..=2200).contains(&year) {
        Ok(year)
    } else {
        Err(format!(
            "catalyst year {year} out of supported range (1900..=2200)"
        ))
    }
}

/// Resolves exact or fuzzy catalyst dates (`YYYY-MM-DD`, `2026-08`/`Aug 2026`, `Q3 2026`,
/// `2H 2026`, `2026`) into a canonical sortable `target_date` (window end) and normalized
/// display `date_label`.
pub fn resolve_catalyst_date(
    precision: DatePrecision,
    target_date: Option<NaiveDate>,
    date_label: Option<&str>,
) -> Result<(NaiveDate, String), String> {
    let label = date_label.map(str::trim).filter(|s| !s.is_empty());

    match precision {
        DatePrecision::Exact => {
            let date = match (target_date, label) {
                (Some(d), Some(raw)) => {
                    NaiveDate::parse_from_str(raw, "%Y-%m-%d")
                        .map_err(|_| format!("invalid exact date '{raw}' (expected YYYY-MM-DD)"))?;
                    d
                }
                (Some(d), None) => d,
                (None, Some(raw)) => NaiveDate::parse_from_str(raw, "%Y-%m-%d")
                    .map_err(|_| format!("invalid exact date '{raw}' (expected YYYY-MM-DD)"))?,
                (None, None) => {
                    return Err("exact catalyst requires target_date (YYYY-MM-DD)".to_string());
                }
            };
            validate_year_bounds(date.year())?;
            Ok((date, date.format("%Y-%m-%d").to_string()))
        }
        DatePrecision::Month => {
            let (y, m) = if let Some(raw) = label {
                parse_year_month(raw).ok_or_else(|| {
                    format!("invalid month window '{raw}' (expected YYYY-MM or 'Aug 2026')")
                })?
            } else if let Some(d) = target_date {
                (validate_year_bounds(d.year())?, d.month())
            } else {
                return Err(
                    "month catalyst requires target_date or date_label (e.g. 'Aug 2026')".into(),
                );
            };
            let end = month_end(y, m).ok_or_else(|| format!("invalid month {y}-{m:02}"))?;
            Ok((end, format!("{} {y}", month_abbrev(m))))
        }
        DatePrecision::Quarter => {
            let (y, q) = if let Some(raw) = label {
                parse_quarter(raw).ok_or_else(|| {
                    format!("invalid quarter window '{raw}' (expected 'Q1 2026' .. 'Q4 2026')")
                })?
            } else if let Some(d) = target_date {
                (validate_year_bounds(d.year())?, ((d.month() - 1) / 3) + 1)
            } else {
                return Err(
                    "quarter catalyst requires date_label (e.g. 'Q3 2026') or target_date".into(),
                );
            };
            let end_month = q * 3;
            let end = month_end(y, end_month).ok_or_else(|| format!("invalid quarter Q{q} {y}"))?;
            Ok((end, format!("Q{q} {y}")))
        }
        DatePrecision::Half => {
            let (y, h) = if let Some(raw) = label {
                parse_half(raw).ok_or_else(|| {
                    format!("invalid half-year window '{raw}' (expected '1H 2026' or '2H 2026')")
                })?
            } else if let Some(d) = target_date {
                (
                    validate_year_bounds(d.year())?,
                    if d.month() <= 6 { 1 } else { 2 },
                )
            } else {
                return Err(
                    "half-year catalyst requires date_label (e.g. '2H 2026') or target_date".into(),
                );
            };
            let end_month = if h == 1 { 6 } else { 12 };
            let end = month_end(y, end_month).ok_or_else(|| format!("invalid half {h}H {y}"))?;
            Ok((end, format!("{h}H {y}")))
        }
        DatePrecision::Year => {
            let y = if let Some(raw) = label {
                parse_year_4(raw)
                    .ok_or_else(|| format!("invalid year window '{raw}' (expected YYYY)"))?
            } else if let Some(d) = target_date {
                validate_year_bounds(d.year())?
            } else {
                return Err(
                    "year catalyst requires date_label (e.g. '2026') or target_date".into(),
                );
            };
            let end =
                NaiveDate::from_ymd_opt(y, 12, 31).ok_or_else(|| format!("invalid year {y}"))?;
            Ok((end, format!("{y}")))
        }
    }
}

fn parse_year_month(raw: &str) -> Option<(i32, u32)> {
    let trimmed = raw.trim();
    // YYYY-MM or YYYY-MM-DD
    if trimmed.contains('-') {
        let parts: Vec<&str> = trimmed.split('-').collect();
        match parts.as_slice() {
            [y_str, m_str] => {
                let y = parse_year_4(y_str)?;
                if !(1..=2).contains(&m_str.len()) || !m_str.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                let m = m_str.parse::<u32>().ok()?;
                if (1..=12).contains(&m) {
                    return Some((y, m));
                }
                return None;
            }
            [y_str, m_str, d_str] => {
                let _ = parse_year_4(y_str)?;
                if !(1..=2).contains(&m_str.len())
                    || !m_str.bytes().all(|b| b.is_ascii_digit())
                    || !(1..=2).contains(&d_str.len())
                    || !d_str.bytes().all(|b| b.is_ascii_digit())
                {
                    return None;
                }
                let d = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").ok()?;
                return Some((d.year(), d.month()));
            }
            _ => return None,
        }
    }
    // "Aug 2026" or "2026 Aug"
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    if parts.len() == 2 {
        if let (Some(m), Some(y)) = (parse_month_name(parts[0]), parse_year_4(parts[1])) {
            return Some((y, m));
        }
        if let (Some(y), Some(m)) = (parse_year_4(parts[0]), parse_month_name(parts[1])) {
            return Some((y, m));
        }
    }
    None
}

fn parse_quarter(raw: &str) -> Option<(i32, u32)> {
    let upper = raw.trim().to_ascii_uppercase();
    let parts: Vec<&str> = upper
        .split(|c: char| c.is_whitespace() || c == '-')
        .filter(|s| !s.is_empty())
        .collect();
    let parse_q = |tok: &str| -> Option<u32> {
        let q_str = tok.strip_prefix('Q')?;
        if q_str.len() != 1 || !q_str.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let q = q_str.parse::<u32>().ok()?;
        (1..=4).contains(&q).then_some(q)
    };
    if parts.len() == 2 {
        if let (Some(q), Some(y)) = (parse_q(parts[0]), parse_year_4(parts[1])) {
            return Some((y, q));
        }
        if let (Some(y), Some(q)) = (parse_year_4(parts[0]), parse_q(parts[1])) {
            return Some((y, q));
        }
    }
    None
}

fn parse_half(raw: &str) -> Option<(i32, u32)> {
    let upper = raw.trim().to_ascii_uppercase();
    let parts: Vec<&str> = upper
        .split(|c: char| c.is_whitespace() || c == '-')
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() == 2 {
        let parse_h = |tok: &str| -> Option<u32> {
            match tok {
                "1H" | "H1" => Some(1),
                "2H" | "H2" => Some(2),
                _ => None,
            }
        };
        if let (Some(h), Some(y)) = (parse_h(parts[0]), parse_year_4(parts[1])) {
            return Some((y, h));
        }
        if let (Some(y), Some(h)) = (parse_year_4(parts[0]), parse_h(parts[1])) {
            return Some((y, h));
        }
    }
    None
}
