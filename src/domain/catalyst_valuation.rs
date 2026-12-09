//! Phase 8A domain types: Reverse-Implied MoA Valuation, Financing-Trap Detection,
//! and Fractional-Kelly / Loss-Cap Binary Catalyst Sizing.
//!
//! Pure data definitions only — zero I/O or business logic.

use rust_decimal::{Decimal, dec};
use serde::{Deserialize, Serialize};

use crate::ids::{CatalystId, DrugProgramId};

pub const SETTING_POST_MISS_CASH_HAIRCUT_PCT: &str = "binary_post_miss_cash_haircut_pct";
pub const SETTING_FRACTIONAL_KELLY: &str = "binary_fractional_kelly";
pub const SETTING_MAX_BINARY_LOSS_PCT: &str = "binary_max_loss_pct";

/// User-configurable binary risk & sizing parameters stored in `app_settings`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BinaryRiskSettings {
    /// Post-miss residual net-cash floor percentage (default `65` = 0.65× net cash).
    #[serde(with = "rust_decimal::serde::str")]
    pub post_miss_cash_haircut_pct: Decimal,
    /// Fractional Kelly multiplier applied to raw binary Kelly (default `0.25`).
    #[serde(with = "rust_decimal::serde::str")]
    pub fractional_kelly: Decimal,
    /// Hard maximum single-catalyst portfolio NAV drawdown cap in % (default `3.0`).
    #[serde(with = "rust_decimal::serde::str")]
    pub max_binary_loss_pct: Decimal,
}

impl Default for BinaryRiskSettings {
    fn default() -> Self {
        Self {
            post_miss_cash_haircut_pct: dec!(65),
            fractional_kelly: dec!(0.25),
            max_binary_loss_pct: dec!(3.0),
        }
    }
}

/// Deterministic financing / attribution risk flags around an upcoming catalyst.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinancingTrapFlag {
    PreCatalystDilutionCliff,
    FakeBelowCashMirage,
    MultiAssetAttributionAmbiguity,
}

impl FinancingTrapFlag {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PreCatalystDilutionCliff => "pre_catalyst_dilution_cliff",
            Self::FakeBelowCashMirage => "fake_below_cash_mirage",
            Self::MultiAssetAttributionAmbiguity => "multi_asset_attribution_ambiguity",
        }
    }
}

/// Deterministic market-vs-evidence mispricing signals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MispricingSignal {
    FreeOptionMoa,
    SilentSmartMoneyAccumulation,
}

impl MispricingSignal {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FreeOptionMoa => "free_option_moa",
            Self::SilentSmartMoneyAccumulation => "silent_smart_money_accumulation",
        }
    }
}

/// Reverse-implied PoS band (Bear / Base / Bull) and implied peak sales backed out
/// of live Enterprise Value + projected pre-catalyst cash burn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImpliedMoaValuation {
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub bear_implied_pos_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub base_implied_pos_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub bull_implied_pos_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub implied_peak_sales_usd: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub evidence_pos_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub pos_edge_pp: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub lead_rnpv_share_pct: Option<Decimal>,
    pub multi_asset_ambiguity: bool,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub projected_pre_catalyst_burn_usd: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub effective_runway_months: Option<Decimal>,
    pub slippage_days_applied: i64,
}

/// Asymmetric Hit / Miss payoff & sizing guidance for a single upcoming catalyst.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalystPayoffProfile {
    pub catalyst_id: CatalystId,
    pub program_id: Option<DrugProgramId>,
    pub program_name: Option<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub hit_ev_usd: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub miss_floor_ev_usd: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub hit_upside_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub miss_downside_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub expected_value_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub up_down_skew: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub raw_kelly_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub recommended_max_weight_pct: Option<Decimal>,
    pub dilution_adjusted: bool,
    #[serde(default)]
    pub financing_flags: Vec<FinancingTrapFlag>,
}
