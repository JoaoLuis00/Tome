//! Research hub domain types (zero I/O, exact `Decimal`).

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

string_enum! {
    #[derive(Default)]
    pub enum ThesisStance { Bullish => "bullish", Neutral => "neutral", Bearish => "bearish", #[default] Watching => "watching" }
    from_str_quoted: "invalid thesis stance:";
}

string_enum! {
    #[derive(Default)]
    pub enum Conviction { High => "high", #[default] Medium => "medium", Low => "low", Speculative => "speculative", Pass => "pass" }
    from_str_quoted: "invalid conviction:";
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

string_enum! {
    #[derive(Default)]
    pub enum NoteCategory {
        TrialData => "trial_data" | "trialdata",
        Filing => "filing",
        Dilution => "dilution",
        Conference => "conference",
        Earnings => "earnings",
        ThesisUpdate => "thesis_update" | "thesisupdate",
        #[default]
        General => "general",
    }
    from_str_quoted: "invalid note category:";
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

string_enum! {
    #[derive(Default)]
    pub enum AnalystAction {
        Initiated => "initiated",
        Upgraded => "upgraded",
        Downgraded => "downgraded",
        #[default]
        Maintained => "maintained",
        Reiterated => "reiterated",
    }
    from_str_quoted: "invalid analyst action:";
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

pub const PROVIDER_SEC_CIK: &str = "sec_cik";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetExternalId {
    pub asset_id: AssetId,
    pub provider: String,
    pub external_id: String,
    pub metadata_json: Option<String>,
    pub synced_at: DateTime<Utc>,
}

string_enum! {
    #[derive(Default)]
    pub enum FilingCategory {
        Financial => "financial" | "10-k" | "10-q",
        Material => "material" | "8-k",
        Dilution => "dilution",
        Ownership => "ownership",
        #[default]
        Other => "other",
    }
    from_str_quoted: "invalid filing category:";
}

impl FilingCategory {
    pub fn from_form_type(form: &str) -> Self {
        let norm = form.trim().to_ascii_uppercase();
        match norm.strip_suffix("/A").unwrap_or(&norm) {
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

string_enum! {
    pub enum IpoConfidence { Confirmed => "confirmed", Heuristic => "heuristic" }
    no_display;
}

string_enum! {
    pub enum IpoSignalSource {
        SecIpoFiling => "sec_ipo_filing",
        SecReverseMerger => "sec_reverse_merger",
        MarketFirstTrade => "market_first_trade",
        First13fSyndicate => "first_13f_syndicate",
    }
    no_display;
    parse_opt;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpoStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipo_date: Option<NaiveDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days_since_ipo: Option<i64>,
    pub is_recent_ipo: bool,
    pub is_ipo_debut_quarter: bool,
    pub confidence: IpoConfidence,
    pub source: IpoSignalSource,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedIssuerIpo {
    pub lookup_key: String,
    pub ticker: Option<String>,
    pub cusip: Option<String>,
    pub first_trade_date: Option<NaiveDate>,
    pub source: String,
    pub checked_at: DateTime<Utc>,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecFilingDocument {
    pub asset_id: AssetId,
    pub accession_number: String,
    pub doc_role: String,
    pub doc_type: String,
    pub filename: String,
    pub description: Option<String>,
    pub sec_url: String,
    pub plain_text: String,
    pub char_count: usize,
    pub excerpt: String,
    pub fetched_at: DateTime<Utc>,
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedSecFilingDocument {
    pub document: SecFilingDocument,
    pub filing_date: Option<NaiveDate>,
    pub form_type: Option<String>,
}

copy_enum! {
    pub enum FinancingEventKind {
        PublicOffering => "Public Offering",
        GreenshoeExercise => "Greenshoe Exercise",
        PrivatePlacement => "Private Placement",
        AtmProceeds => "ATM Proceeds",
        DebtFacilityDraw => "Debt Facility Draw",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinancingEventSignal {
    pub kind: FinancingEventKind,
    #[serde(with = "rust_decimal::serde::str")]
    pub amount: Decimal,
    #[serde(default)]
    pub is_net_proceeds: bool,
    #[serde(default)]
    pub adds_debt: bool,
    #[serde(default)]
    pub filing_date: Option<NaiveDate>,
    #[serde(default)]
    pub form_type: Option<String>,
    #[serde(default)]
    pub accession_number: Option<String>,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub evidence: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ShareStructureSignal {
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub pre_funded_warrant_shares: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub reported_common_shares: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub fully_diluted_shares: Option<Decimal>,
    #[serde(default)]
    pub filing_date: Option<NaiveDate>,
    #[serde(default)]
    pub accession_number: Option<String>,
    #[serde(default)]
    pub evidence: String,
}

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
    #[serde(default)]
    pub financing_events: Vec<FinancingEventSignal>,
    #[serde(default)]
    pub share_structure: Option<ShareStructureSignal>,
    #[serde(default)]
    pub deal_economics_mentions: Vec<String>,
}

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

copy_enum! { #[derive(Default)] pub enum RunwayStatus { Burning, CashFlowPositive, #[default] Unknown } }
copy_enum! { #[derive(Default)] pub enum RunwayTier { Critical, Watch, Healthy, CashFlowPositive, #[default] Unknown } }

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RunwaySummary {
    pub reporting_currency: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub total_cash: Option<Decimal>,
    pub cash_is_override: bool,
    #[serde(default)]
    pub cash_is_pro_forma: bool,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub reported_cash: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub pro_forma_cash_delta: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub total_debt: Option<Decimal>,
    #[serde(default)]
    pub debt_is_override: bool,
    #[serde(default)]
    pub debt_is_pro_forma: bool,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub pro_forma_debt_delta: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub net_cash: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub effective_quarterly_burn: Option<Decimal>,
    pub burn_is_override: bool,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub monthly_burn: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub runway_months: Option<Decimal>,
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
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub pre_funded_warrant_shares: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub fully_diluted_shares: Option<Decimal>,
    #[serde(default)]
    pub share_structure_note: Option<String>,
    #[serde(default)]
    pub post_quarter_financings: Vec<FinancingEventSignal>,
    pub period_end_date: Option<NaiveDate>,
}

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

string_enum! {
    #[derive(Default)]
    pub enum DrugModality {
        SmallMolecule => ("small_molecule", "Small Molecule") | "small molecule",
        Antibody => ("antibody", "Antibody") | "mab",
        Bispecific => ("bispecific", "Bispecific") | "bsab" | "multispecific",
        Adc => ("adc", "ADC"),
        Degrader => ("degrader", "Degrader / Glue") | "protac" | "molecular_glue" | "molecular glue",
        Radioligand => ("radioligand", "Radioligand") | "rlt" | "radiopharmaceutical",
        Mrna => ("mrna", "mRNA"),
        Aso => ("aso", "ASO") | "antisense",
        GeneTherapy => ("gene_therapy", "Gene Therapy") | "gene therapy",
        GeneEditing => ("gene_editing", "Gene Editing") | "gene editing" | "crispr",
        CellTherapy => ("cell_therapy", "Cell Therapy") | "cell therapy",
        Peptide => ("peptide", "Peptide"),
        Rnai => ("rnai", "RNAi"),
        #[default]
        Other => ("other", "Other"),
    }
    from_str_quoted: "unknown drug modality";
}

string_enum! {
    #[derive(Default)]
    pub enum ProgramStage {
        #[default]
        Preclinical => "preclinical",
        Phase1 => "phase1" | "phase_1" | "phase 1",
        #[serde(rename = "phase1_2")]
        Phase1_2 => "phase1_2" | "phase_1_2" | "phase 1/2" | "phase1/2",
        Phase2 => "phase2" | "phase_2" | "phase 2",
        #[serde(rename = "phase2_3")]
        Phase2_3 => "phase2_3" | "phase_2_3" | "phase 2/3" | "phase2/3",
        Phase3 => "phase3" | "phase_3" | "phase 3",
        Filed => "filed" | "nda_bla" | "nda/bla",
        Approved => "approved",
        Discontinued => "discontinued",
    }
    from_str_quoted: "unknown program stage";
}

impl ProgramStage {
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

string_enum! {
    #[derive(Default)]
    pub enum DatePrecision { #[default] Exact => "exact", Month => "month", Quarter => "quarter", Half => "half", Year => "year" }
    from_str_quoted: "unknown date precision";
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

string_enum! {
    #[derive(Default)]
    pub enum EndpointHardness {
        HardClinical => ("hard_clinical", "Hard Clinical"),
        ValidatedSurrogate => ("validated_surrogate", "Validated Surrogate"),
        ExploratoryBiomarker => ("exploratory_biomarker", "Exploratory / Biomarker"),
        SafetyPk => ("safety_pk", "Safety / PK"),
        #[default]
        Unknown => ("unknown", "Unknown"),
    }
    from_str_quoted: "unknown endpoint hardness";
}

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

copy_enum! {
    pub enum TrialAmendmentKind {
        StatusChanged, PrimaryCompletionChanged, EnrollmentChanged, PrimaryEndpointChanged,
        ArmsChanged, ResultsPosted, WhyStoppedAdded, EligibilityChanged,
        OutcomeTimeframeChanged, SiteFootprintShrunk, SecondaryOutcomeChanged,
    }
}

copy_enum! { #[derive(PartialOrd, Ord)] pub enum TrialAmendmentSeverity { Info, Warning, Critical } }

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

copy_enum! {
    pub enum StopReasonCategory {
        EfficacyFutility => "Efficacy / Futility",
        SafetyToxicity => "Safety / Toxicity",
        EnrollmentOperational => "Enrollment / Operational",
        BusinessStrategic => "Business / Strategic",
        Other => "Other / Unspecified",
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

string_enum! {
    #[derive(Default)]
    pub enum CatalystType {
        Pdufa => "pdufa",
        AdCom => "ad_com" | "adcom",
        Phase1Readout => "phase1_readout" | "phase_1_readout",
        Phase2Readout => "phase2_readout" | "phase_2_readout",
        Phase3Readout => "phase3_readout" | "phase_3_readout",
        IndFiling => "ind_filing",
        NdaBlaFiling => "nda_bla_filing",
        Conference => "conference",
        Earnings => "earnings",
        Financing => "financing",
        #[default]
        Other => "other",
    }
    from_str_quoted: "unknown catalyst type";
}

string_enum! {
    #[derive(Default)]
    pub enum CatalystImpact { Binary => "binary", High => "high", #[default] Medium => "medium", Low => "low" }
    from_str_quoted: "unknown catalyst impact";
}

string_enum! {
    #[derive(Default)]
    pub enum CatalystOutcome {
        #[default]
        Upcoming => "upcoming",
        Hit => "hit",
        Mixed => "mixed",
        Miss => "miss",
        Delayed => "delayed",
        Cancelled => "cancelled" | "canceled",
    }
    from_str_quoted: "unknown catalyst outcome";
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

pub fn normalize_nct_id(raw: &str) -> Result<String, String> {
    let t = raw.trim().to_ascii_uppercase();
    if t.len() == 11
        && t.starts_with("NCT")
        && t[3..].bytes().all(|b| b.is_ascii_digit())
        && !t[3..].bytes().all(|b| b == b'0')
    {
        Ok(t)
    } else {
        Err(format!(
            "invalid NCT identifier '{raw}' (expected NCT followed by 8 non-zero digits, e.g. NCT06068946)"
        ))
    }
}

pub fn month_end(year: i32, month: u32) -> Option<NaiveDate> {
    if !(1..=12).contains(&month) {
        return None;
    }
    let (ny, nm) = if month == 12 {
        (year.checked_add(1)?, 1)
    } else {
        (year, month + 1)
    };
    NaiveDate::from_ymd_opt(ny, nm, 1)?.pred_opt()
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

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
    tok.parse::<i32>()
        .ok()
        .filter(|y| (1900..=2200).contains(y))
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

pub fn resolve_catalyst_date(
    precision: DatePrecision,
    target_date: Option<NaiveDate>,
    date_label: Option<&str>,
) -> Result<(NaiveDate, String), String> {
    let label = date_label.map(str::trim).filter(|s| !s.is_empty());
    let from_parts = |parsed: Option<(i32, u32)>,
                      err_msg: String,
                      from_d: fn(NaiveDate) -> u32|
     -> Result<(i32, u32), String> {
        if label.is_some() {
            parsed.ok_or(err_msg)
        } else if let Some(d) = target_date {
            Ok((validate_year_bounds(d.year())?, from_d(d)))
        } else {
            Err(err_msg)
        }
    };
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
            Ok((
                end,
                format!(
                    "{} {y}",
                    MONTHS
                        .get(m.saturating_sub(1) as usize)
                        .copied()
                        .unwrap_or("???")
                ),
            ))
        }
        DatePrecision::Quarter => {
            let (y, q) = from_parts(
                label.and_then(parse_quarter),
                label
                    .map(|r| {
                        format!("invalid quarter window '{r}' (expected 'Q1 2026' .. 'Q4 2026')")
                    })
                    .unwrap_or_else(|| {
                        "quarter catalyst requires date_label (e.g. 'Q3 2026') or target_date"
                            .into()
                    }),
                |d| ((d.month() - 1) / 3) + 1,
            )?;
            let end = month_end(y, q * 3).ok_or_else(|| format!("invalid quarter Q{q} {y}"))?;
            Ok((end, format!("Q{q} {y}")))
        }
        DatePrecision::Half => {
            let (y, h) = from_parts(
                label.and_then(parse_half),
                label
                    .map(|r| {
                        format!("invalid half-year window '{r}' (expected '1H 2026' or '2H 2026')")
                    })
                    .unwrap_or_else(|| {
                        "half-year catalyst requires date_label (e.g. '2H 2026') or target_date"
                            .into()
                    }),
                |d| if d.month() <= 6 { 1 } else { 2 },
            )?;
            let end = month_end(y, if h == 1 { 6 } else { 12 })
                .ok_or_else(|| format!("invalid half {h}H {y}"))?;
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
    if trimmed.contains('-') {
        let parts: Vec<&str> = trimmed.split('-').collect();
        return match parts.as_slice() {
            [y_str, m_str]
                if (1..=2).contains(&m_str.len()) && m_str.bytes().all(|b| b.is_ascii_digit()) =>
            {
                let (y, m) = (parse_year_4(y_str)?, m_str.parse::<u32>().ok()?);
                (1..=12).contains(&m).then_some((y, m))
            }
            [y_str, m_str, d_str]
                if parse_year_4(y_str).is_some()
                    && [m_str, d_str].iter().all(|s| {
                        (1..=2).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
                    }) =>
            {
                let d = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").ok()?;
                Some((d.year(), d.month()))
            }
            _ => None,
        };
    }
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    match parts.as_slice() {
        [a, b] => parse_month_name(a)
            .zip(parse_year_4(b))
            .map(|(m, y)| (y, m))
            .or_else(|| parse_year_4(a).zip(parse_month_name(b))),
        _ => None,
    }
}

fn parse_period_pair(raw: &str, parse_tok: fn(&str) -> Option<u32>) -> Option<(i32, u32)> {
    let upper = raw.trim().to_ascii_uppercase();
    let parts: Vec<&str> = upper
        .split(|c: char| c.is_whitespace() || c == '-')
        .filter(|s| !s.is_empty())
        .collect();
    match parts.as_slice() {
        [a, b] => parse_tok(a)
            .zip(parse_year_4(b))
            .map(|(p, y)| (y, p))
            .or_else(|| parse_year_4(a).zip(parse_tok(b))),
        _ => None,
    }
}

fn parse_quarter(raw: &str) -> Option<(i32, u32)> {
    parse_period_pair(raw, |t| {
        t.strip_prefix('Q')
            .filter(|s| s.len() == 1)?
            .parse::<u32>()
            .ok()
            .filter(|q| (1..=4).contains(q))
    })
}

fn parse_half(raw: &str) -> Option<(i32, u32)> {
    parse_period_pair(raw, |t| match t {
        "1H" | "H1" => Some(1),
        "2H" | "H2" => Some(2),
        _ => None,
    })
}
