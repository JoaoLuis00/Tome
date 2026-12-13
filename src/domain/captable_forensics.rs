//! Phase 9C Feature #9: Apex Specialist Cap-Table Cornering Engine domain types.
//!
//! Pure data definitions only — zero I/O or business logic. All share counts,
//! ownership percentages, prices, and scores use `rust_decimal::Decimal`.

use core::fmt;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use rust_decimal::dec;
use serde::{Deserialize, Serialize};

/// Tier classification for curated biotech specialist funds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApexTier {
    /// Premier Tier-1 biotech specialist funds known for deep scientific diligence
    /// and cornerstone cap-table positions.
    Tier1Apex,
    /// Premier Tier-2 healthcare/biotech specialist funds.
    Tier2Specialist,
}

impl ApexTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tier1Apex => "tier1_apex",
            Self::Tier2Specialist => "tier2_specialist",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Tier1Apex => "Tier-1 Apex",
            Self::Tier2Specialist => "Tier-2 Specialist",
        }
    }

    pub fn default_weight(self) -> Decimal {
        match self {
            Self::Tier1Apex => dec!(1.00),
            Self::Tier2Specialist => dec!(0.80),
        }
    }
}

impl fmt::Display for ApexTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Curated biotech specialist fund entry in the Apex registry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApexSpecialistFund {
    /// 10-digit zero-padded SEC CIK.
    pub cik: String,
    pub name: String,
    pub short_name: String,
    pub tier: ApexTier,
    pub weight: Decimal,
    #[serde(default)]
    pub aliases: Vec<String>,
}

/// Beneficial ownership blocker cap commonly attached to pre-funded warrants
/// and convertible preferred stock to stay below 13D/Section 16 thresholds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockerCap {
    Cap499,
    Cap999,
    Cap1999,
    Custom(Decimal),
}

impl BlockerCap {
    pub fn pct(self) -> Decimal {
        match self {
            Self::Cap499 => dec!(4.99),
            Self::Cap999 => dec!(9.99),
            Self::Cap1999 => dec!(19.99),
            Self::Custom(p) => p,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cap499 => "4.99%",
            Self::Cap999 => "9.99%",
            Self::Cap1999 => "19.99%",
            Self::Custom(_) => "custom",
        }
    }
}

/// Input holding record for a single fund/holder on a biotech cap table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecialistHoldingInput {
    pub fund_name: String,
    #[serde(default)]
    pub cik: Option<String>,
    /// Filing form type (e.g. `"SC 13G"`, `"SC 13G/A"`, `"SC 13D"`, `"13F-HR"`).
    pub reported_form: String,
    #[serde(default)]
    pub filing_date: Option<NaiveDate>,
    pub common_shares: Decimal,
    /// Pre-funded warrants (typically $0.001–$0.01 exercise price — economically equivalent to common).
    #[serde(default)]
    pub pre_funded_warrant_shares: Decimal,
    /// Convertible preferred stock expressed as as-converted common share equivalents.
    #[serde(default)]
    pub convertible_preferred_shares: Decimal,
    /// Standard exercise-price warrants (tracked separately from economic common equivalents).
    #[serde(default)]
    pub standard_warrant_shares: Decimal,
    #[serde(default)]
    pub blocker_cap: Option<BlockerCap>,
    /// Beneficial ownership % explicitly reported on the 13G/13D cover page, if available.
    #[serde(default)]
    pub reported_beneficial_pct: Option<Decimal>,
}

/// Computed true economic ownership unpacking blocker caps on pre-funded warrants
/// and convertible preferred shares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrueEconomicOwnership {
    pub fund_name: String,
    pub matched_apex_fund: Option<String>,
    pub apex_tier: Option<ApexTier>,
    pub apex_weight: Decimal,
    pub common_shares: Decimal,
    pub pre_funded_warrant_shares: Decimal,
    pub convertible_preferred_shares: Decimal,
    pub standard_warrant_shares: Decimal,
    /// `common_shares + pre_funded_warrant_shares + convertible_preferred_shares`.
    pub total_economic_shares: Decimal,
    /// `total_economic_shares + standard_warrant_shares`.
    pub fully_diluted_economic_shares: Decimal,
    pub blocker_cap_pct: Option<Decimal>,
    /// Reported 13G/13D beneficial ownership percentage (capped by blocker).
    pub reported_beneficial_pct: Decimal,
    /// True economic ownership percentage on a pro-forma as-exercised/as-converted basis.
    pub true_economic_ownership_pct: Decimal,
    /// `max(0, true_economic_ownership_pct - reported_beneficial_pct)`.
    pub hidden_economic_overhang_pct: Decimal,
    /// True when a blocker cap masks material hidden economic ownership.
    pub blocker_cap_detected: bool,
}

/// Quality classification for an equity financing (PIPE, follow-on, ATM, etc.).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinancingQuality {
    /// Zero kicker warrants, priced at-market or at a premium to prior close,
    /// with at least one Apex specialist participating.
    ApexZeroWarrantPremiumPipe,
    /// Zero kicker warrants and modest institutional discount (< 15%).
    CleanFollowOn,
    /// Standard or mixed offering without clear premium or toxic overhang.
    NeutralOffering,
    /// Heavy warrant coverage (>= 50%), steep discount (>= 25%), or discounted warrant overhang.
    ToxicWarrantOverhang,
}

impl FinancingQuality {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ApexZeroWarrantPremiumPipe => "apex_zero_warrant_premium_pipe",
            Self::CleanFollowOn => "clean_follow_on",
            Self::NeutralOffering => "neutral_offering",
            Self::ToxicWarrantOverhang => "toxic_warrant_overhang",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ApexZeroWarrantPremiumPipe => "Apex Zero-Warrant Premium PIPE",
            Self::CleanFollowOn => "Clean Follow-On",
            Self::NeutralOffering => "Neutral Offering",
            Self::ToxicWarrantOverhang => "Toxic Warrant Overhang",
        }
    }
}

impl fmt::Display for FinancingQuality {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Input describing an equity financing event (424B5, S-3, 8-K PIPE).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinancingEventInput {
    pub filing_date: NaiveDate,
    pub form_type: String,
    pub offering_price: Decimal,
    pub prior_close_price: Decimal,
    #[serde(default)]
    pub gross_proceeds_usd: Option<Decimal>,
    /// Kicker warrant coverage percentage (e.g. `0` for zero-warrant, `50` for 0.5x, `100` for 1.0x).
    /// Pre-funded warrants ($0.001 exercise) are economic common equivalents and should NOT be counted here.
    pub warrant_coverage_pct: Decimal,
    /// True if pre-funded warrants were offered in lieu of common shares with zero kicker warrants.
    #[serde(default)]
    pub pre_funded_warrant_only: bool,
    /// Participating fund names or SEC CIKs.
    #[serde(default)]
    pub participating_funds: Vec<String>,
    #[serde(default)]
    pub accession_number: Option<String>,
}

/// Deterministic quality assessment for a single financing event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinancingQualityAssessment {
    pub filing_date: NaiveDate,
    pub form_type: String,
    pub quality: FinancingQuality,
    /// `(offering_price - prior_close_price) / prior_close_price * 100`.
    /// Positive = premium, negative = discount.
    pub discount_or_premium_pct: Decimal,
    pub warrant_coverage_pct: Decimal,
    #[serde(default)]
    pub apex_participants: Vec<String>,
    pub apex_participant_count: usize,
    pub score_delta: Decimal,
    pub rationale: String,
}

/// Executive or insider role for Form 4 and 8-K Item 5.02 signal weighting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutiveRole {
    Ceo,
    Cmo,
    Cso,
    Cfo,
    BoardDirector,
    OtherOfficer,
}

impl ExecutiveRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ceo => "ceo",
            Self::Cmo => "cmo",
            Self::Cso => "cso",
            Self::Cfo => "cfo",
            Self::BoardDirector => "board_director",
            Self::OtherOfficer => "other_officer",
        }
    }

    pub fn is_scientific_or_chief_exec(self) -> bool {
        matches!(self, Self::Cmo | Self::Cso | Self::Ceo)
    }
}

/// Form 4 insider purchase record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InsiderBuyInput {
    pub filing_date: NaiveDate,
    pub insider_name: String,
    pub role: ExecutiveRole,
    pub shares_purchased: Decimal,
    pub price_per_share: Decimal,
    /// Total USD value of purchase; if zero, computed as `shares_purchased * price_per_share`.
    #[serde(default)]
    pub total_value_usd: Decimal,
    /// True if executed under a pre-scheduled Rule 10b5-1 trading plan.
    pub is_10b5_1_plan: bool,
    /// True if Form 4 transaction code is `"P"` (open-market or private purchase).
    pub is_open_market_purchase: bool,
    #[serde(default)]
    pub accession_number: Option<String>,
}

/// 8-K Item 5.02 Change-in-Control (CIC) or executive retention agreement signal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CicRetention8kInput {
    pub filing_date: NaiveDate,
    pub accession_number: String,
    pub has_item_502: bool,
    pub is_cic_or_retention_agreement: bool,
    #[serde(default)]
    pub accelerated_vesting_on_cic: bool,
    #[serde(default)]
    pub covered_roles: Vec<ExecutiveRole>,
    pub summary: String,
}

/// Overall cap-table cornering tier derived from `cornering_score`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CorneringTier {
    DilutiveOverhang,
    Neutral,
    EmergingSpecialistInterest,
    HighConvictionCluster,
    ApexCornered,
}

impl CorneringTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ApexCornered => "apex_cornered",
            Self::HighConvictionCluster => "high_conviction_cluster",
            Self::EmergingSpecialistInterest => "emerging_specialist_interest",
            Self::Neutral => "neutral",
            Self::DilutiveOverhang => "dilutive_overhang",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ApexCornered => "Apex Cornered",
            Self::HighConvictionCluster => "High-Conviction Cluster",
            Self::EmergingSpecialistInterest => "Emerging Specialist Interest",
            Self::Neutral => "Neutral",
            Self::DilutiveOverhang => "Dilutive Overhang",
        }
    }
}

impl fmt::Display for CorneringTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Alert severity for cap-table cornering findings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CorneringAlertSeverity {
    Info,
    Medium,
    High,
}

/// Structured alert kind emitted by the cap-table cornering engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CorneringAlertKind {
    MultiApexCluster,
    HiddenBlockerOverhang,
    ApexZeroWarrantPremiumPipe,
    ToxicWarrantOverhang,
    Non10b51ExecutiveOpenMarketBuy,
    CicRetention8kSignal,
}

/// Individual alert emitted in a `CapTableCorneringReport`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorneringAlert {
    pub kind: CorneringAlertKind,
    pub severity: CorneringAlertSeverity,
    pub title: String,
    pub detail: String,
}

/// Transparent breakdown of how `cornering_score` was constructed.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CorneringScoreComponents {
    pub cluster_score: Decimal,
    pub economic_float_score: Decimal,
    pub blocker_overhang_bonus: Decimal,
    pub financing_score_delta: Decimal,
    pub executive_buy_bonus: Decimal,
    pub cic_8k_bonus: Decimal,
}

/// Full input bundle for `evaluate_captable_cornering`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapTableForensicsInput {
    pub ticker: String,
    pub basic_shares_outstanding: Decimal,
    #[serde(default)]
    pub holdings: Vec<SpecialistHoldingInput>,
    #[serde(default)]
    pub financings: Vec<FinancingEventInput>,
    #[serde(default)]
    pub insider_buys: Vec<InsiderBuyInput>,
    #[serde(default)]
    pub cic_8k_events: Vec<CicRetention8kInput>,
}

/// Output report from the Apex Specialist Cap-Table Cornering Engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapTableCorneringReport {
    pub ticker: String,
    /// Composite score bounded to `[0, 100]`.
    pub cornering_score: Decimal,
    pub tier: CorneringTier,
    pub apex_fund_count: usize,
    pub tier1_apex_count: usize,
    pub total_reported_apex_pct: Decimal,
    pub total_true_economic_apex_pct: Decimal,
    pub total_hidden_overhang_pct: Decimal,
    #[serde(default)]
    pub ownership_breakdown: Vec<TrueEconomicOwnership>,
    #[serde(default)]
    pub financing_assessments: Vec<FinancingQualityAssessment>,
    #[serde(default)]
    pub qualifying_executive_buys: Vec<InsiderBuyInput>,
    #[serde(default)]
    pub qualifying_cic_events: Vec<CicRetention8kInput>,
    #[serde(default)]
    pub alerts: Vec<CorneringAlert>,
    pub score_components: CorneringScoreComponents,
}
