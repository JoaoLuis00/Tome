//! Opportunity Discovery Radar domain types.
//!
//! Pure data definitions only — zero I/O or business logic.

use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::funds::ConsensusFundBrief;
use crate::domain::scorecard::ScorecardCompactSummary;
use crate::ids::{AssetId, TrackedFundId};

/// High-signal discovery feed category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryFeedKind {
    ConvictionCluster,
    Schedule13dg,
    TrialInflection,
    SpecialistDislocation,
}

impl DiscoveryFeedKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ConvictionCluster => "conviction_cluster",
            Self::Schedule13dg => "schedule_13dg",
            Self::TrialInflection => "trial_inflection",
            Self::SpecialistDislocation => "specialist_dislocation",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ConvictionCluster => "13F Conviction",
            Self::Schedule13dg => "13G/13D >5%",
            Self::TrialInflection => "Trial Inflection",
            Self::SpecialistDislocation => "Dislocation",
        }
    }
}

impl fmt::Display for DiscoveryFeedKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DiscoveryFeedKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "13f" | "conviction" | "conviction_cluster" => Ok(Self::ConvictionCluster),
            "13dg" | "13d" | "13g" | "schedule_13dg" => Ok(Self::Schedule13dg),
            "trials" | "trial" | "trial_inflection" | "inflections" => Ok(Self::TrialInflection),
            "dislocations" | "dislocation" | "specialist_dislocation" => {
                Ok(Self::SpecialistDislocation)
            }
            other => Err(format!("unknown discovery feed '{other}'")),
        }
    }
}

/// Persistent triage state for a candidate in SQLite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryStateKind {
    Dismissed,
    Snoozed,
}

impl DiscoveryStateKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dismissed => "dismissed",
            Self::Snoozed => "snoozed",
        }
    }
}

impl fmt::Display for DiscoveryStateKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DiscoveryStateKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "dismissed" | "dismiss" => Ok(Self::Dismissed),
            "snoozed" | "snooze" => Ok(Self::Snoozed),
            other => Err(format!("unknown discovery state '{other}'")),
        }
    }
}

/// Classification for public-sponsor clinical trial inflections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrialInflectionKind {
    NewRandomizedP2b3,
    PivotalWindow3To12m,
}

impl TrialInflectionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NewRandomizedP2b3 => "new_randomized_p2b3",
            Self::PivotalWindow3To12m => "pivotal_window_3_to_12m",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::NewRandomizedP2b3 => "New Randomized P2b/3",
            Self::PivotalWindow3To12m => "Pivotal Window (3-12m)",
        }
    }
}

impl fmt::Display for TrialInflectionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TrialInflectionKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "new_randomized_p2b3" => Ok(Self::NewRandomizedP2b3),
            "pivotal_window_3_to_12m" => Ok(Self::PivotalWindow3To12m),
            other => Err(format!("unknown trial inflection kind '{other}'")),
        }
    }
}

/// Canonical candidate deduplication key across feeds and persistent dismiss/snooze state.
pub fn canonical_candidate_key(
    ticker: Option<&str>,
    cusip: Option<&str>,
    nct_id: Option<&str>,
) -> String {
    if let Some(t) = ticker.map(str::trim).filter(|s| !s.is_empty()) {
        return format!("ticker:{}", t.to_ascii_uppercase());
    }
    if let Some(c) = cusip.map(str::trim).filter(|s| !s.is_empty()) {
        return format!("cusip:{}", c.to_ascii_uppercase());
    }
    if let Some(n) = nct_id.map(str::trim).filter(|s| !s.is_empty()) {
        return format!("nct:{}", n.to_ascii_uppercase());
    }
    "unknown:unkeyed".to_string()
}

/// Persisted dismiss/snooze triage state for a discovery candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryCandidateState {
    pub candidate_key: String,
    #[serde(default)]
    pub ticker: Option<String>,
    pub state: DiscoveryStateKind,
    #[serde(default)]
    pub snooze_until: Option<NaiveDate>,
    #[serde(default)]
    pub reason: String,
    pub updated_at: DateTime<Utc>,
}

impl DiscoveryCandidateState {
    /// Returns `true` while this candidate should be hidden from the default radar view.
    pub fn is_active_hidden(&self, today: NaiveDate) -> bool {
        match self.state {
            DiscoveryStateKind::Dismissed => true,
            DiscoveryStateKind::Snoozed => self.snooze_until.is_none_or(|until| today < until),
        }
    }
}

/// Cached SEC Schedule 13D/13G (>5% beneficial ownership) filing filed by a tracked fund.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Discovery13dgFiling {
    pub accession_number: String,
    pub fund_id: TrackedFundId,
    pub fund_short_name: String,
    pub form_type: String,
    pub filing_date: NaiveDate,
    pub subject_company: String,
    #[serde(default)]
    pub cusip: Option<String>,
    #[serde(default)]
    pub ticker: Option<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ownership_pct: Option<Decimal>,
    pub is_activist: bool,
    pub sec_url: String,
    pub fetched_at: DateTime<Utc>,
}

/// Cached industry/public-sponsor ClinicalTrials.gov Phase 2/3 inflection record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryTrialInflection {
    pub nct_id: String,
    pub brief_title: String,
    pub sponsor_name: String,
    #[serde(default)]
    pub ticker: Option<String>,
    pub phase: String,
    pub overall_status: String,
    pub inflection_kind: TrialInflectionKind,
    #[serde(default)]
    pub conditions: Vec<String>,
    #[serde(default)]
    pub interventions: Vec<String>,
    #[serde(default)]
    pub enrollment: Option<i64>,
    #[serde(default)]
    pub start_date: Option<NaiveDate>,
    #[serde(default)]
    pub primary_completion_date: Option<NaiveDate>,
    #[serde(default)]
    pub allocation: Option<String>,
    pub fetched_at: DateTime<Utc>,
}

/// Feed 1 detail: 13F specialist fresh conviction cluster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConvictionClusterDetail {
    pub cusip: String,
    pub specialist_holders_count: usize,
    pub new_or_big_add_count: usize,
    pub high_conviction_count: usize,
    #[serde(with = "rust_decimal::serde::str")]
    pub max_fund_weight_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub total_specialist_value_usd: Decimal,
    pub funds: Vec<ConsensusFundBrief>,
}

/// Feed 2 detail: real-time SEC Schedule 13G/13D (>5% stake) filings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule13dgDetail {
    pub filings: Vec<Discovery13dgFiling>,
    pub latest_filing_date: NaiveDate,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub max_ownership_pct: Option<Decimal>,
    pub has_activist_13d: bool,
    pub days_since_latest: i64,
}

/// Feed 3 detail: public-sponsor Phase 2/3 clinical trial inflection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialInflectionDetail {
    pub trials: Vec<DiscoveryTrialInflection>,
    #[serde(default)]
    pub nearest_primary_completion: Option<NaiveDate>,
    pub has_new_randomized_p2b3: bool,
    pub has_pivotal_window: bool,
}

/// Feed 4 detail: specialist-backed 90-day dislocation with healthy runway & zero distress.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DislocationDetail {
    #[serde(with = "rust_decimal::serde::str")]
    pub return_90d_pct: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub drawdown_from_90d_high_pct: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str")]
    pub latest_price: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub price_90d_ago: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub runway_months: Option<Decimal>,
    pub is_cash_flow_positive: bool,
    pub specialist_holders_count: usize,
    #[serde(with = "rust_decimal::serde::str")]
    pub max_fund_weight_pct: Decimal,
    pub forensics_distress: String,
}

/// Unified discovery radar candidate merging one or more high-signal feeds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryCandidate {
    pub candidate_key: String,
    #[serde(default)]
    pub ticker: Option<String>,
    #[serde(default)]
    pub cusip: Option<String>,
    pub name: String,
    #[serde(default)]
    pub asset_id: Option<AssetId>,
    pub is_held: bool,
    pub in_watchlist: bool,
    pub primary_feed: DiscoveryFeedKind,
    pub feeds: Vec<DiscoveryFeedKind>,
    pub signal_score: i32,
    pub headline: String,
    #[serde(default)]
    pub conviction_cluster: Option<ConvictionClusterDetail>,
    #[serde(default)]
    pub schedule_13dg: Option<Schedule13dgDetail>,
    #[serde(default)]
    pub trial_inflection: Option<TrialInflectionDetail>,
    #[serde(default)]
    pub dislocation: Option<DislocationDetail>,
    #[serde(default)]
    pub hidden_state: Option<DiscoveryCandidateState>,
    #[serde(default)]
    pub scorecard: Option<ScorecardCompactSummary>,
}

/// Visible candidate counts broken down by feed + total hidden count.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DiscoveryFeedCounts {
    pub total: usize,
    pub conviction_cluster: usize,
    pub schedule_13dg: usize,
    pub trial_inflection: usize,
    pub specialist_dislocation: usize,
    pub hidden_count: usize,
}

/// Top-level Opportunity Discovery Radar response payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryRadarResponse {
    pub as_of: NaiveDate,
    #[serde(default)]
    pub last_13dg_sync_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_trials_sync_at: Option<DateTime<Utc>>,
    pub counts: DiscoveryFeedCounts,
    pub candidates: Vec<DiscoveryCandidate>,
}
