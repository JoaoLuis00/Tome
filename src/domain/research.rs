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
