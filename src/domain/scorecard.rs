//! Automated 7-Rule Biotech Investment Scorecard domain types.
//!
//! Pure data definitions only — zero I/O or business logic.

use std::str::FromStr;

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::research::IpoStatus;
use crate::ids::AssetId;

string_enum! {
    /// Evaluation status for an individual scorecard rule.
    #[derive(Default)]
    pub enum RuleStatus {
        Pass => ("pass", "Pass"),
        Watch => ("watch", "Watch"),
        Fail => ("fail", "Fail"),
        #[default]
        NeedsData => ("needs_data", "Needs Data") | "needs_review" | "unknown",
    }
    from_str_quoted: "invalid scorecard rule status:";
}

string_enum! {
    /// Degree of automation for evaluating a scorecard rule.
    pub enum RuleAutomation {
        Auto => "auto",
        SemiAuto => "semi_auto",
        Qualitative => "qualitative",
    }
    no_display;
}

string_enum! {
    /// Canonical identifier for each of the 7 biotech investment scorecard rules.
    #[derive(PartialOrd, Ord)]
    pub enum ScorecardRuleKey {
        Rule1Dominance => "rule_1_dominance",
        Rule2AcquirerValue => "rule_2_acquirer_value",
        Rule3SpecialistFunds => "rule_3_specialist_funds",
        Rule4CashRunway => "rule_4_cash_runway",
        Rule5TamOver1b => "rule_5_tam_over_1b",
        Rule6MinimalCompetition => "rule_6_minimal_competition",
        Rule7ValuationAsymmetry => "rule_7_valuation_asymmetry",
    }
    all;
}

impl ScorecardRuleKey {
    pub fn number(self) -> u8 {
        match self {
            Self::Rule1Dominance => 1,
            Self::Rule2AcquirerValue => 2,
            Self::Rule3SpecialistFunds => 3,
            Self::Rule4CashRunway => 4,
            Self::Rule5TamOver1b => 5,
            Self::Rule6MinimalCompetition => 6,
            Self::Rule7ValuationAsymmetry => 7,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Rule1Dominance => "FIC / FID / BIC Dominance",
            Self::Rule2AcquirerValue => "Strategic Value to Acquirer",
            Self::Rule3SpecialistFunds => "Specialist Biotech-Fund Ownership",
            Self::Rule4CashRunway => "Catalyst-Aware Cash Runway",
            Self::Rule5TamOver1b => "TAM > $1B & IRA Pricing Window",
            Self::Rule6MinimalCompetition => "Minimal Direct Competition",
            Self::Rule7ValuationAsymmetry => "Valuation & Catalyst Asymmetry",
        }
    }

    pub fn automation(self) -> RuleAutomation {
        match self {
            Self::Rule1Dominance | Self::Rule5TamOver1b | Self::Rule6MinimalCompetition => {
                RuleAutomation::SemiAuto
            }
            Self::Rule2AcquirerValue => RuleAutomation::Qualitative,
            Self::Rule3SpecialistFunds | Self::Rule4CashRunway | Self::Rule7ValuationAsymmetry => {
                RuleAutomation::Auto
            }
        }
    }
}

impl FromStr for ScorecardRuleKey {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "rule_1_dominance" | "rule1" | "1" | "dominance" => Ok(Self::Rule1Dominance),
            "rule_2_acquirer_value" | "rule2" | "2" | "acquirer" => Ok(Self::Rule2AcquirerValue),
            "rule_3_specialist_funds" | "rule3" | "3" | "funds" => Ok(Self::Rule3SpecialistFunds),
            "rule_4_cash_runway" | "rule4" | "4" | "runway" => Ok(Self::Rule4CashRunway),
            "rule_5_tam_over_1b" | "rule5" | "5" | "tam" => Ok(Self::Rule5TamOver1b),
            "rule_6_minimal_competition" | "rule6" | "6" | "competition" => {
                Ok(Self::Rule6MinimalCompetition)
            }
            "rule_7_valuation_asymmetry" | "rule7" | "7" | "valuation" => {
                Ok(Self::Rule7ValuationAsymmetry)
            }
            other => Err(format!("unknown scorecard rule key: '{other}'")),
        }
    }
}

/// Optional manual override and rule-specific diligence notes persisted in SQLite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScorecardRuleOverride {
    pub asset_id: AssetId,
    pub rule_key: ScorecardRuleKey,
    #[serde(default)]
    pub status_override: Option<RuleStatus>,
    #[serde(default)]
    pub rationale: String,
    #[serde(default)]
    pub named_competitors: Option<String>,
    #[serde(default)]
    pub cross_moa_note: Option<String>,
    #[serde(default)]
    pub acquirer_fit_note: Option<String>,
    #[serde(default)]
    pub competing_p23_trial_count: Option<u32>,
    pub updated_at: DateTime<Utc>,
}

/// Evaluated output for a single scorecard rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScorecardRuleResult {
    pub rule_key: ScorecardRuleKey,
    pub rule_number: u8,
    pub title: String,
    pub automation: RuleAutomation,
    pub auto_status: RuleStatus,
    pub effective_status: RuleStatus,
    pub is_overridden: bool,
    pub evidence: String,
    #[serde(default)]
    pub flags: Vec<String>,
    #[serde(default)]
    pub manual_override: Option<ScorecardRuleOverride>,
}

/// Full 7-rule scorecard for a biotech asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvestmentScorecard {
    pub asset_id: AssetId,
    pub ticker: String,
    pub evaluated_at: DateTime<Utc>,
    pub rules: Vec<ScorecardRuleResult>,
    pub pass_count: usize,
    pub watch_count: usize,
    pub fail_count: usize,
    pub needs_data_count: usize,
    pub evaluated_count: usize,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub overall_score_pct: Option<Decimal>,
    pub overall_grade: String,
    pub summary_verdict: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipo_status: Option<IpoStatus>,
}

/// Compact summary embedded in `BiotechMatrixRow` and Opportunity Discovery cards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScorecardCompactSummary {
    pub pass_count: usize,
    pub watch_count: usize,
    pub fail_count: usize,
    pub needs_data_count: usize,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub overall_score_pct: Option<Decimal>,
    pub overall_grade: String,
    /// Ordered rule statuses for Rules 1..=7.
    pub rule_statuses: Vec<RuleStatus>,
}

impl InvestmentScorecard {
    pub fn compact(&self) -> ScorecardCompactSummary {
        ScorecardCompactSummary {
            pass_count: self.pass_count,
            watch_count: self.watch_count,
            fail_count: self.fail_count,
            needs_data_count: self.needs_data_count,
            overall_score_pct: self.overall_score_pct,
            overall_grade: self.overall_grade.clone(),
            rule_statuses: self.rules.iter().map(|r| r.effective_status).collect(),
        }
    }
}
