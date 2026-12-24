//! Market-wide biotech catalyst calendar domain types.
//!
//! Pure data definitions only — zero I/O or business logic.

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::research::{CatalystImpact, CatalystOutcome, CatalystType, DatePrecision};
use crate::ids::{AssetId, CatalystId};

string_enum! {
    /// Underlying source that surfaced a market-wide catalyst event.
    #[derive(PartialOrd, Ord)]
    pub enum MarketCatalystSource {
        Tracked => ("tracked", "Tracked Catalyst"),
        FdaPdufaWire => ("fda_pdufa_wire", "FDA PDUFA Wire"),
        ClinicalTrialsGov => ("clinical_trials_gov", "ClinicalTrials.gov"),
        ConferenceWire => ("conference_wire", "Conference Wire"),
    }
    from_str_quoted: "unknown market catalyst source";
}

string_enum! {
    /// Coarse stage / event family used for market-wide catalyst filtering.
    #[derive(PartialOrd, Ord)]
    pub enum MarketCatalystStage {
        Pdufa => ("pdufa", "FDA PDUFA / Reg") | "fda" | "regulatory" | "fda_regulatory" | "adcom",
        Phase3 => ("phase3", "Phase 3") | "p3" | "phase_3" | "phase3_readout",
        Phase2 => ("phase2", "Phase 2") | "p2" | "phase_2" | "phase2_readout",
        Phase1 => ("phase1", "Phase 1") | "p1" | "phase_1" | "phase1_readout",
        Conference => ("conference", "Conference") | "conf" | "medical_conference",
        Corporate => ("corporate", "Other / Corp") | "other" | "filing" | "earnings" | "financing",
    }
    from_str_quoted: "unknown market catalyst stage";
}

string_enum! {
    /// Portfolio relationship for a market-wide catalyst event.
    #[derive(PartialOrd, Ord)]
    pub enum MarketCatalystScope {
        Held => ("held", "Held"),
        Watchlist => ("watchlist", "Watchlist"),
        Tracked => ("tracked", "Tracked"),
        Market => ("market", "Market"),
    }
    from_str_quoted: "unknown market catalyst scope";
}

/// Cached upcoming major medical conference presentation discovered from newswire
/// press releases across the broader biotech universe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryConferenceEvent {
    pub event_key: String,
    pub company_name: String,
    #[serde(default)]
    pub ticker: Option<String>,
    pub conference_name: String,
    #[serde(default)]
    pub presentation_type: Option<String>,
    #[serde(default)]
    pub drug_name: Option<String>,
    pub event_date: NaiveDate,
    pub date_precision: DatePrecision,
    pub date_label: String,
    pub headline: String,
    pub source: String,
    #[serde(default)]
    pub source_url: Option<String>,
    pub published_at: DateTime<Utc>,
    pub fetched_at: DateTime<Utc>,
}

/// Specialist biotech fund backing summary attached to a market catalyst issuer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecialistBackingSummary {
    pub fund_count: usize,
    #[serde(default)]
    pub fund_names: Vec<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub max_weight_pct: Option<Decimal>,
    pub has_activist_13d: bool,
}

/// Unified upcoming biotech catalyst row spanning held, watchlisted, tracked,
/// and broader unheld market companies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketCatalystEvent {
    pub event_key: String,
    #[serde(default)]
    pub ticker: Option<String>,
    pub company_name: String,
    #[serde(default)]
    pub asset_id: Option<AssetId>,
    #[serde(default)]
    pub catalyst_id: Option<CatalystId>,
    pub scope: MarketCatalystScope,
    pub is_held: bool,
    pub is_watchlisted: bool,
    pub source: MarketCatalystSource,
    pub catalyst_type: CatalystType,
    pub stage: MarketCatalystStage,
    pub date_precision: DatePrecision,
    pub target_date: NaiveDate,
    pub date_label: String,
    pub days_until: i64,
    pub impact: CatalystImpact,
    pub outcome: CatalystOutcome,
    pub title: String,
    #[serde(default)]
    pub drug_name: Option<String>,
    #[serde(default)]
    pub indication: Option<String>,
    #[serde(default)]
    pub conference_name: Option<String>,
    #[serde(default)]
    pub presentation_type: Option<String>,
    #[serde(default)]
    pub nct_id: Option<String>,
    #[serde(default)]
    pub enrollment: Option<i64>,
    #[serde(default)]
    pub application_type: Option<String>,
    #[serde(default)]
    pub source_label: Option<String>,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    pub specialist_fund_count: usize,
    #[serde(default)]
    pub specialist_funds: Vec<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub max_specialist_weight_pct: Option<Decimal>,
    pub has_activist_13d: bool,
}

/// Summary counts for the market-wide biotech catalyst calendar.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketCatalystCounts {
    pub total: usize,
    pub fda_regulatory: usize,
    pub phase3: usize,
    pub phase2: usize,
    pub phase1: usize,
    pub conference: usize,
    pub corporate: usize,
    pub held: usize,
    pub watchlist: usize,
    pub tracked: usize,
    pub market_only: usize,
    pub specialist_backed: usize,
}

/// Last-sync timestamps for each underlying market-wide catalyst feed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketCatalystFreshness {
    #[serde(default)]
    pub last_pdufa_sync_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_trials_sync_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_conferences_sync_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_13f_sync_at: Option<DateTime<Utc>>,
}

/// Full API response for `GET /api/catalysts/market`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketCatalystCalendarResponse {
    pub as_of: NaiveDate,
    pub events: Vec<MarketCatalystEvent>,
    pub counts: MarketCatalystCounts,
    pub freshness: MarketCatalystFreshness,
}
