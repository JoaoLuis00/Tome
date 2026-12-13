//! Phase 9A domain types: True Decimal rNPV Commercial Model, IP/LOE Exclusivity,
//! FDA Regulatory Compression / Stealth-Registrational Forensics, and PRV Floor.
//!
//! Pure data definitions only — zero I/O or business logic.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

/// Single tier in a progressive net-sales royalty schedule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoyaltyTier {
    /// Upper net-sales ceiling (USD) for this tier. `None` denotes the unbounded top tier.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub up_to_sales_usd: Option<Decimal>,
    /// Royalty percentage applied to net sales within this tier (e.g. `10` = 10%).
    #[serde(with = "rust_decimal::serde::str")]
    pub rate_pct: Decimal,
}

/// Planned annual R&D expenditure in a program's development schedule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnnualRdSpend {
    pub year: i32,
    #[serde(with = "rust_decimal::serde::str")]
    pub spend_usd: Decimal,
}

/// Commercial revenue ramp shape from launch year to peak sales.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RampCurve {
    #[default]
    SCurve,
    Linear,
}

impl RampCurve {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SCurve => "s_curve",
            Self::Linear => "linear",
        }
    }
}

/// Multi-year commercial and development assumptions for deterministic Decimal rNPV.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommercialModel {
    pub launch_year: i32,
    #[serde(with = "rust_decimal::serde::str")]
    pub peak_sales_usd: Decimal,
    pub years_to_peak: u32,
    pub loe_year: i32,
    /// Annual post-LOE revenue erosion percentage (e.g. `80` = 80% annual decline post-LOE).
    #[serde(with = "rust_decimal::serde::str")]
    pub post_loe_erosion_pct: Decimal,
    /// Pre-tax, pre-royalty commercial operating margin percentage (e.g. `75` = 75%).
    #[serde(with = "rust_decimal::serde::str")]
    pub operating_margin_pct: Decimal,
    /// Annual discount rate / WACC percentage (e.g. `12` = 12%).
    #[serde(with = "rust_decimal::serde::str")]
    pub wacc_pct: Decimal,
    /// Effective corporate tax rate percentage on positive operating profit (e.g. `21` = 21%).
    #[serde(with = "rust_decimal::serde::str")]
    pub tax_rate_pct: Decimal,
    /// Sponsor economic ownership percentage of commercial cash flows (e.g. `100` = 100%).
    #[serde(with = "rust_decimal::serde::str")]
    pub ownership_pct: Decimal,
    #[serde(default)]
    pub royalty_tiers: Vec<RoyaltyTier>,
    #[serde(default)]
    pub rd_spend_schedule: Vec<AnnualRdSpend>,
    /// Probability of technical and regulatory success percentage (0–100).
    #[serde(with = "rust_decimal::serde::str")]
    pub pos_pct: Decimal,
    /// Revenue ramp shape from launch to peak (defaults to S-curve).
    #[serde(default)]
    pub ramp_curve: RampCurve,
}

/// Statutory FDA market exclusivity category (Orange Book / Purple Book).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExclusivityType {
    Nce,
    #[serde(rename = "biologic_12yr", alias = "biologic12_yr")]
    Biologic12Yr,
    #[serde(rename = "orphan_7yr", alias = "orphan7_yr")]
    Orphan7Yr,
    #[serde(rename = "pediatric_6mo", alias = "pediatric6_mo")]
    Pediatric6Mo,
}

impl ExclusivityType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Nce => "nce",
            Self::Biologic12Yr => "biologic_12yr",
            Self::Orphan7Yr => "orphan_7yr",
            Self::Pediatric6Mo => "pediatric_6mo",
        }
    }
}

/// Patent and FDA statutory exclusivity dates governing effective Loss of Exclusivity (LOE).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpExclusivityProfile {
    pub earliest_patent_expiry: Option<NaiveDate>,
    pub latest_composition_expiry: Option<NaiveDate>,
    pub fda_exclusivity_end: Option<NaiveDate>,
    pub exclusivity_type: Option<ExclusivityType>,
    pub orange_purple_book_source: Option<String>,
}

/// Single projected calendar year inside an rNPV DCF schedule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct YearlyCashFlow {
    pub year: i32,
    #[serde(with = "rust_decimal::serde::str")]
    pub gross_sales_usd: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub royalty_expense_usd: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub operating_profit_usd: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub tax_usd: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub nopat_usd: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub rd_spend_usd: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub unrisked_fcf_usd: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub discount_factor: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub pv_unrisked_fcf_usd: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub pv_commercial_cf_usd: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub pv_rd_cost_usd: Decimal,
    pub is_post_loe: bool,
}

/// Deterministic multi-year Decimal rNPV valuation output with WACC ±2% sensitivity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RnpvValuation {
    pub valuation_year: i32,
    #[serde(with = "rust_decimal::serde::str")]
    pub unrisked_npv: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub risk_adjusted_npv: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub pv_rd_costs: Decimal,
    pub effective_loe_year: i32,
    pub yearly_cash_flows: Vec<YearlyCashFlow>,
    /// Risk-adjusted NPV at `WACC - 2%` (lower discount rate → higher valuation).
    #[serde(with = "rust_decimal::serde::str")]
    pub sensitivity_wacc_low: Decimal,
    /// Risk-adjusted NPV at `WACC + 2%` (higher discount rate → lower valuation).
    #[serde(with = "rust_decimal::serde::str")]
    pub sensitivity_wacc_high: Decimal,
}

/// FDA CDER/CBER review division buckets for Accelerated Approval precedent matching.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FdaReviewDivision {
    Oncology,
    Neurology,
    RareDisease,
    CardioRenal,
    Immunology,
    Infectious,
}

impl FdaReviewDivision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Oncology => "oncology",
            Self::Neurology => "neurology",
            Self::RareDisease => "rare_disease",
            Self::CardioRenal => "cardio_renal",
            Self::Immunology => "immunology",
            Self::Infectious => "infectious",
        }
    }
}

/// FDA expedited development and review designations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExpeditedDesignation {
    Btd,
    Rmat,
    Orphan,
    Rpdd,
    FastTrack,
}

impl ExpeditedDesignation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Btd => "btd",
            Self::Rmat => "rmat",
            Self::Orphan => "orphan",
            Self::Rpdd => "rpdd",
            Self::FastTrack => "fast_track",
        }
    }
}

/// Historical FDA Accelerated Approval precedent used for stealth-registrational scoring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FdaDivisionPrecedent {
    pub drug_name: String,
    pub indication: String,
    pub division: FdaReviewDivision,
    pub approval_year: i32,
    pub single_arm: bool,
    pub enrollment_n: u32,
    pub surrogate_endpoint: String,
    #[serde(default)]
    pub expedited_designations: Vec<ExpeditedDesignation>,
    pub notes: String,
}

/// Input parameters for evaluating FDA regulatory compression and PRV valuation floor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegulatoryCompressionInput {
    pub division: FdaReviewDivision,
    pub trial_phase: String,
    pub single_arm: bool,
    pub enrollment_n: u32,
    pub surrogate_endpoint: Option<String>,
    #[serde(default)]
    pub expedited_designations: Vec<ExpeditedDesignation>,
    /// Live company Enterprise Value in USD (used for PRV / EV floor ratio).
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub enterprise_value_usd: Option<Decimal>,
    /// Optional override for estimated PRV transfer value (defaults to $100M).
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub prv_estimated_value_usd: Option<Decimal>,
    /// Projected BLA/NDA approval date (used to check statutory RPDD sunset cutoff).
    pub projected_approval_date: Option<NaiveDate>,
    /// Whether RPDD designation was granted prior to the Dec 20, 2024 statutory lapse.
    pub rpdd_granted_before_sunset: Option<bool>,
}

/// Deterministic output of the FDA regulatory compression & PRV floor evaluator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegulatoryCompressionReport {
    /// 0–100 score indicating likelihood a "Phase 1/2" or Phase 2 trial is stealth-registrational.
    pub stealth_registrational_score: u8,
    pub matched_precedents: Vec<FdaDivisionPrecedent>,
    pub prv_eligible: bool,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub prv_estimated_value_usd: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub prv_to_ev_ratio: Option<Decimal>,
    /// True when `prv_to_ev_ratio >= 0.70` (or PRV-eligible with non-positive EV).
    pub prv_floor_flag: bool,
    pub rpdd_sunset_warning: Option<String>,
    #[serde(default)]
    pub rationale: Vec<String>,
}

/// Normalized FDA Drugs@FDA application record parsed from openFDA `drug/drugsfda.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FdaApplicationRecord {
    pub application_number: String,
    pub application_type: String,
    pub sponsor_name: Option<String>,
    #[serde(default)]
    pub brand_names: Vec<String>,
    #[serde(default)]
    pub generic_names: Vec<String>,
    #[serde(default)]
    pub active_ingredients: Vec<String>,
    pub approval_date: Option<NaiveDate>,
    #[serde(default)]
    pub submission_class_codes: Vec<String>,
    pub is_accelerated_approval: bool,
    pub is_orphan_designated: bool,
    pub inferred_exclusivity_type: Option<ExclusivityType>,
    pub inferred_fda_exclusivity_end: Option<NaiveDate>,
    #[serde(default)]
    pub te_codes: Vec<String>,
}
