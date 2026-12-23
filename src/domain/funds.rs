//! Specialist hedge fund and SEC Form 13F-HR domain types.
//!
//! Pure data structures (zero I/O) supporting quarterly 13F filings,
//! CUSIP-to-ticker mappings, QoQ position diffs, per-ticker tracked fund
//! ownership, and cross-fund smart money consensus.

use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::research::IpoStatus;
use crate::ids::{AssetId, FundFilingId, TrackedFundId};

string_enum! {
    /// Investment style category for a tracked institutional manager.
    #[derive(Default)]
    pub enum FundCategory {
        #[default]
        BiotechSpecialist => "biotech_specialist" | "biotech",
        HealthcareGeneralist => "healthcare_generalist" | "healthcare",
        Generalist => "generalist",
        Activist => "activist",
        Other => "other",
    }
    from_str_quoted: "unknown fund category";
}

string_enum! {
    /// Security leg type inside a 13F information table row.
    #[derive(PartialOrd, Ord, Default)]
    pub enum PutCall {
        #[default]
        Equity => "equity" | "" | "sh",
        Call => "call",
        Put => "put",
    }
    from_str_quoted: "unknown put/call value";
}

impl PutCall {
    pub fn is_option(self) -> bool {
        matches!(self, Self::Call | Self::Put)
    }
}

string_enum! {
    /// Amendment type parsed from SEC Form 13F-HR/A `primary_doc.xml`.
    pub enum AmendmentType {
        /// Replaces the entire prior filing for the same period of report.
        Restatement => "restatement",
        /// Adds new/previously omitted holdings on top of the base filing.
        NewHoldings => "new_holdings",
    }
}

impl FromStr for AmendmentType {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let lower = s.trim().to_ascii_lowercase();
        if lower == "restatement" || lower.contains("restatement") {
            Ok(Self::Restatement)
        } else if lower == "new_holdings"
            || lower == "new holdings"
            || lower.contains("new holdings")
        {
            Ok(Self::NewHoldings)
        } else {
            Err(format!("unknown 13F amendment type '{s}'"))
        }
    }
}

string_enum! {
    /// Quarter-over-quarter classification of a fund position.
    pub enum FundPositionAction {
        New => "new",
        Added => "added",
        Unchanged => "unchanged",
        Trimmed => "trimmed",
        Exited => "exited",
    }
}

/// Persisted specialist hedge fund / institutional manager tracked for 13F-HR filings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackedFund {
    pub id: TrackedFundId,
    /// 10-digit zero-padded SEC CIK.
    pub cik: String,
    pub name: String,
    pub short_name: String,
    pub category: FundCategory,
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
}

/// Cached quarterly SEC Form 13F-HR (or 13F-HR/A) filing metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fund13fFiling {
    pub id: FundFilingId,
    pub fund_id: TrackedFundId,
    pub accession_number: String,
    pub period_of_report: NaiveDate,
    pub filing_date: NaiveDate,
    pub is_amendment: bool,
    pub amendment_type: Option<AmendmentType>,
    #[serde(with = "rust_decimal::serde::str")]
    pub total_value_usd: Decimal,
    pub synced_at: DateTime<Utc>,
}

/// Aggregated holding row inside a single 13F filing keyed by `(filing_id, cusip, put_call)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fund13fHolding {
    pub filing_id: FundFilingId,
    pub cusip: String,
    pub put_call: PutCall,
    pub issuer_name: String,
    pub title_of_class: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub shares: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub value_usd: Decimal,
    pub asset_id: Option<AssetId>,
}

/// Cached CUSIP-to-ticker mapping (from OpenFIGI or manual override).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CusipTickerMapping {
    pub cusip: String,
    pub ticker: Option<String>,
    pub exchange: Option<String>,
    pub figi: Option<String>,
    pub name: Option<String>,
    pub source: String,
    pub updated_at: DateTime<Utc>,
}

/// Search hit returned when looking up 13F institutional managers by name or CIK.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FundSearchHit {
    pub cik: String,
    pub name: String,
}

/// Quarter-over-quarter position diff for a single `(cusip, put_call)` in a fund's 13F.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FundHoldingDiff {
    pub cusip: String,
    pub put_call: PutCall,
    pub issuer_name: String,
    pub title_of_class: String,
    pub ticker: Option<String>,
    pub exchange: Option<String>,
    pub asset_id: Option<AssetId>,
    #[serde(with = "rust_decimal::serde::str")]
    pub shares: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub prior_shares: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub share_delta: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub share_delta_pct: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str")]
    pub value_usd: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub prior_value_usd: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub value_delta_usd: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub portfolio_weight_pct: Decimal,
    pub action: FundPositionAction,
}

/// Computed quarterly holdings & QoQ variance summary for a single tracked fund.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FundQuarterSummary {
    pub period_of_report: NaiveDate,
    pub filing_date: NaiveDate,
    pub prior_period_of_report: Option<NaiveDate>,
    #[serde(with = "rust_decimal::serde::str")]
    pub total_value_usd: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub prior_total_value_usd: Option<Decimal>,
    pub total_positions: usize,
    pub new_count: usize,
    pub added_count: usize,
    pub unchanged_count: usize,
    pub trimmed_count: usize,
    pub exited_count: usize,
    pub holdings: Vec<FundHoldingDiff>,
}

/// Single tracked fund's position in a specific asset (for `TickerView`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TickerFundOwnershipRow {
    pub fund_id: TrackedFundId,
    pub fund_name: String,
    pub fund_short_name: String,
    pub fund_category: FundCategory,
    pub period_of_report: NaiveDate,
    pub filing_date: NaiveDate,
    pub cusip: String,
    pub put_call: PutCall,
    #[serde(with = "rust_decimal::serde::str")]
    pub shares: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub value_usd: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub portfolio_weight_pct: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub pct_of_shares_outstanding: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str")]
    pub share_delta: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub share_delta_pct: Option<Decimal>,
    pub action: FundPositionAction,
}

/// Asset-level ownership rollup across all enabled tracked funds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TickerFundOwnershipSummary {
    pub holders_count: usize,
    pub added_or_new_count: usize,
    pub trimmed_or_exited_count: usize,
    #[serde(with = "rust_decimal::serde::str")]
    pub total_tracked_shares: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub total_tracked_value_usd: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub total_pct_of_shares_outstanding: Option<Decimal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipo_status: Option<IpoStatus>,
    pub rows: Vec<TickerFundOwnershipRow>,
}

/// Compact per-fund attribution pill inside a Smart Money Consensus row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsensusFundBrief {
    pub fund_id: TrackedFundId,
    pub short_name: String,
    pub action: FundPositionAction,
    #[serde(with = "rust_decimal::serde::str")]
    pub value_usd: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub portfolio_weight_pct: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub share_delta_pct: Option<Decimal>,
}

/// Cross-fund Smart Money Consensus rollup for one security across tracked funds' latest quarters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartMoneyConsensusRow {
    pub cusip: String,
    pub ticker: Option<String>,
    pub issuer_name: String,
    pub asset_id: Option<AssetId>,
    pub holders_count: usize,
    pub new_count: usize,
    pub added_count: usize,
    pub trimmed_count: usize,
    pub exited_count: usize,
    #[serde(with = "rust_decimal::serde::str")]
    pub total_shares: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub total_value_usd: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub net_value_delta_usd: Decimal,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipo_status: Option<IpoStatus>,
    pub funds: Vec<ConsensusFundBrief>,
}

/// Normalize a 9-character CUSIP (strips whitespace/dashes, uppercases, validates alphanumeric length).
pub fn normalize_cusip(raw: &str) -> Result<String, String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if cleaned.len() != 9 || !cleaned.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(format!(
            "invalid CUSIP '{raw}': expected 9 alphanumeric characters"
        ));
    }
    Ok(cleaned)
}

/// Validate and normalize a manual ticker override (uppercase ASCII, max 20 chars, no whitespace).
pub fn normalize_ticker_override(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 20 {
        return Err(format!(
            "invalid ticker '{raw}': expected 1 to 20 characters"
        ));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '/'))
    {
        return Err(format!(
            "invalid ticker '{raw}': only ASCII letters, digits, '.', '-', and '/' are allowed"
        ));
    }
    Ok(trimmed.to_ascii_uppercase())
}

/// Validate and normalize an optional exchange override (uppercase ASCII, max 24 chars).
pub fn normalize_exchange_override(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 24 {
        return Err(format!(
            "invalid exchange '{raw}': expected 1 to 24 characters"
        ));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' '))
    {
        return Err(format!(
            "invalid exchange '{raw}': contains unsupported characters"
        ));
    }
    Ok(trimmed.to_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cusip_normalization_trims_and_validates() {
        assert_eq!(normalize_cusip(" 92686j-106 ").unwrap(), "92686J106");
        assert_eq!(normalize_cusip("037833100").unwrap(), "037833100");
        assert!(normalize_cusip("12345").is_err());
        assert!(normalize_cusip("12345678!").is_err());
    }

    #[test]
    fn enum_round_trips() {
        for cat in [
            FundCategory::BiotechSpecialist,
            FundCategory::HealthcareGeneralist,
            FundCategory::Generalist,
            FundCategory::Activist,
            FundCategory::Other,
        ] {
            assert_eq!(cat.as_str().parse::<FundCategory>().unwrap(), cat);
        }

        for pc in [PutCall::Equity, PutCall::Call, PutCall::Put] {
            assert_eq!(pc.as_str().parse::<PutCall>().unwrap(), pc);
        }
        assert_eq!("".parse::<PutCall>().unwrap(), PutCall::Equity);
        assert_eq!("CALL".parse::<PutCall>().unwrap(), PutCall::Call);
        assert_eq!("Put".parse::<PutCall>().unwrap(), PutCall::Put);

        assert_eq!(
            "RESTATEMENT".parse::<AmendmentType>().unwrap(),
            AmendmentType::Restatement
        );
        assert_eq!(
            "NEW HOLDINGS".parse::<AmendmentType>().unwrap(),
            AmendmentType::NewHoldings
        );
        assert_eq!(
            "ADD NEW HOLDINGS".parse::<AmendmentType>().unwrap(),
            AmendmentType::NewHoldings
        );
    }
}
