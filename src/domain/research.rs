//! Research hub domain types (zero I/O, exact `Decimal`).

use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::ids::{AnalystRatingId, AssetId, ResearchNoteId, WatchlistId};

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
            quarterly_operating_burn: None,
            rd_expense_ttm: None,
            shares_outstanding: None,
            shares_1y_ago: None,
            shares_3y_ago: None,
            period_end_date: None,
            xbrl_synced_at: None,
            override_cash: None,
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
    pub effective_quarterly_burn: Option<Decimal>,
    pub burn_is_override: bool,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub monthly_burn: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub runway_months: Option<Decimal>,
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
