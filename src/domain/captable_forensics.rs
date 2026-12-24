//! Phase 9C Feature #9: Apex Specialist Cap-Table Cornering Engine domain types.
//!
//! Pure data definitions only — zero I/O or business logic. All share counts,
//! ownership percentages, prices, and scores use `rust_decimal::Decimal`.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use rust_decimal::dec;
use serde::{Deserialize, Serialize};

string_enum! {
    #[derive(PartialOrd, Ord)]
    pub enum ApexTier {
        Tier1Apex => ("tier1_apex", "Tier-1 Apex"),
        Tier2Specialist => ("tier2_specialist", "Tier-2 Specialist"),
    }
}

impl ApexTier {
    pub fn default_weight(self) -> Decimal {
        match self {
            Self::Tier1Apex => dec!(1.00),
            Self::Tier2Specialist => dec!(0.80),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApexSpecialistFund {
    pub cik: String,
    pub name: String,
    pub short_name: String,
    pub tier: ApexTier,
    pub weight: Decimal,
    #[serde(default)]
    pub aliases: Vec<String>,
}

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecialistHoldingInput {
    pub fund_name: String,
    #[serde(default)]
    pub cik: Option<String>,
    pub reported_form: String,
    #[serde(default)]
    pub filing_date: Option<NaiveDate>,
    pub common_shares: Decimal,
    #[serde(default)]
    pub pre_funded_warrant_shares: Decimal,
    #[serde(default)]
    pub convertible_preferred_shares: Decimal,
    #[serde(default)]
    pub standard_warrant_shares: Decimal,
    #[serde(default)]
    pub blocker_cap: Option<BlockerCap>,
    #[serde(default)]
    pub reported_beneficial_pct: Option<Decimal>,
}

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
    pub total_economic_shares: Decimal,
    pub fully_diluted_economic_shares: Decimal,
    pub blocker_cap_pct: Option<Decimal>,
    pub reported_beneficial_pct: Decimal,
    pub true_economic_ownership_pct: Decimal,
    pub hidden_economic_overhang_pct: Decimal,
    pub blocker_cap_detected: bool,
}

string_enum! {
    pub enum FinancingQuality {
        ApexZeroWarrantPremiumPipe => ("apex_zero_warrant_premium_pipe", "Apex Zero-Warrant Premium PIPE"),
        CleanFollowOn => ("clean_follow_on", "Clean Follow-On"),
        NeutralOffering => ("neutral_offering", "Neutral Offering"),
        ToxicWarrantOverhang => ("toxic_warrant_overhang", "Toxic Warrant Overhang"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinancingEventInput {
    pub filing_date: NaiveDate,
    pub form_type: String,
    pub offering_price: Decimal,
    pub prior_close_price: Decimal,
    #[serde(default)]
    pub gross_proceeds_usd: Option<Decimal>,
    pub warrant_coverage_pct: Decimal,
    #[serde(default)]
    pub pre_funded_warrant_only: bool,
    #[serde(default)]
    pub participating_funds: Vec<String>,
    #[serde(default)]
    pub accession_number: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinancingQualityAssessment {
    pub filing_date: NaiveDate,
    pub form_type: String,
    pub quality: FinancingQuality,
    pub discount_or_premium_pct: Decimal,
    pub warrant_coverage_pct: Decimal,
    #[serde(default)]
    pub apex_participants: Vec<String>,
    pub apex_participant_count: usize,
    pub score_delta: Decimal,
    pub rationale: String,
}

string_enum! {
    pub enum ExecutiveRole {
        Ceo => "ceo",
        Cmo => "cmo",
        Cso => "cso",
        Cfo => "cfo",
        BoardDirector => "board_director",
        OtherOfficer => "other_officer",
    }
}

impl ExecutiveRole {
    pub fn is_scientific_or_chief_exec(self) -> bool {
        matches!(self, Self::Cmo | Self::Cso | Self::Ceo)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InsiderBuyInput {
    pub filing_date: NaiveDate,
    pub insider_name: String,
    pub role: ExecutiveRole,
    pub shares_purchased: Decimal,
    pub price_per_share: Decimal,
    #[serde(default)]
    pub total_value_usd: Decimal,
    pub is_10b5_1_plan: bool,
    pub is_open_market_purchase: bool,
    #[serde(default)]
    pub accession_number: Option<String>,
}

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

string_enum! {
    #[derive(PartialOrd, Ord)]
    pub enum CorneringTier {
        DilutiveOverhang => ("dilutive_overhang", "Dilutive Overhang"),
        Neutral => ("neutral", "Neutral"),
        EmergingSpecialistInterest => ("emerging_specialist_interest", "Emerging Specialist Interest"),
        HighConvictionCluster => ("high_conviction_cluster", "High-Conviction Cluster"),
        ApexCornered => ("apex_cornered", "Apex Cornered"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CorneringAlertSeverity {
    Info,
    Medium,
    High,
}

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorneringAlert {
    pub kind: CorneringAlertKind,
    pub severity: CorneringAlertSeverity,
    pub title: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CorneringScoreComponents {
    pub cluster_score: Decimal,
    pub economic_float_score: Decimal,
    pub blocker_overhang_bonus: Decimal,
    pub financing_score_delta: Decimal,
    pub executive_buy_bonus: Decimal,
    pub cic_8k_bonus: Decimal,
}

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapTableCorneringReport {
    pub ticker: String,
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
