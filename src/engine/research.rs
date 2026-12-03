//! Pure quantitative research calculations (zero I/O, exact `Decimal`).
//!
//! Currently covers Phase 6B cash runway, projected cash-out dates, and
//! 1Y/3Y share dilution. Phase 6C (rNPV-lite), 6D (13F QoQ diff), and 6E
//! (alert evaluation) will extend this module.

use chrono::{Duration, NaiveDate};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, dec};

use crate::domain::research::{BiotechFinancials, RunwayStatus, RunwaySummary, RunwayTier};

const MONTHS_PER_QUARTER: Decimal = dec!(3);
const AVG_DAYS_PER_MONTH: Decimal = dec!(30.4375);
const CRITICAL_RUNWAY_MONTHS: Decimal = dec!(12);
const WATCH_RUNWAY_MONTHS: Decimal = dec!(18);
const MAX_PROJECTED_MONTHS: Decimal = dec!(600);

/// Computes effective cash, burn rate, runway months, projected cash-out date,
/// runway health tier, and 1Y/3Y share dilution from cached XBRL data and any
/// manual pro-forma overrides.
pub fn compute_runway(fin: &BiotechFinancials, today: NaiveDate) -> RunwaySummary {
    let (total_cash, cash_is_override) = match fin.override_cash {
        Some(override_val) => (Some(override_val), true),
        None => match (fin.cash_and_equivalents, fin.marketable_securities) {
            (Some(c), Some(m)) => (c.checked_add(m), false),
            (Some(c), None) => (Some(c), false),
            (None, Some(m)) => (Some(m), false),
            (None, None) => (None, false),
        },
    };

    let (effective_quarterly_burn, burn_is_override) = match fin.override_quarterly_burn {
        Some(override_val) => (Some(override_val), true),
        None => (fin.quarterly_operating_burn, false),
    };

    let (status, tier, monthly_burn, runway_months, cash_out_date) = match effective_quarterly_burn
    {
        Some(burn) if burn <= Decimal::ZERO => (
            RunwayStatus::CashFlowPositive,
            RunwayTier::CashFlowPositive,
            None,
            None,
            None,
        ),
        Some(burn) => {
            let monthly = burn.checked_div(MONTHS_PER_QUARTER).map(|v| v.round_dp(2));
            match total_cash {
                Some(cash) => {
                    let anchor_date = if cash_is_override {
                        fin.override_updated_at
                            .map(|ts| ts.date_naive())
                            .unwrap_or(today)
                    } else {
                        fin.period_end_date.unwrap_or(today)
                    };

                    let months_opt = if cash <= Decimal::ZERO {
                        let mut z = Decimal::ZERO;
                        z.rescale(1);
                        Some(z)
                    } else {
                        cash.checked_mul(MONTHS_PER_QUARTER)
                            .and_then(|num| num.checked_div(burn))
                            .map(|raw| {
                                let mut m = raw.round_dp(1);
                                m.rescale(1);
                                m
                            })
                    };

                    match months_opt {
                        Some(months) => {
                            let tier = if months < CRITICAL_RUNWAY_MONTHS {
                                RunwayTier::Critical
                            } else if months < WATCH_RUNWAY_MONTHS {
                                RunwayTier::Watch
                            } else {
                                RunwayTier::Healthy
                            };

                            let cash_out_date = if months <= MAX_PROJECTED_MONTHS {
                                months
                                    .checked_mul(AVG_DAYS_PER_MONTH)
                                    .and_then(|d| d.round().to_i64())
                                    .and_then(|days| {
                                        anchor_date.checked_add_signed(Duration::days(days))
                                    })
                            } else {
                                None
                            };

                            (
                                RunwayStatus::Burning,
                                tier,
                                monthly,
                                Some(months),
                                cash_out_date,
                            )
                        }
                        None => (
                            RunwayStatus::Burning,
                            RunwayTier::Healthy,
                            monthly,
                            None,
                            None,
                        ),
                    }
                }
                None => (
                    RunwayStatus::Burning,
                    RunwayTier::Unknown,
                    monthly,
                    None,
                    None,
                ),
            }
        }
        None => (RunwayStatus::Unknown, RunwayTier::Unknown, None, None, None),
    };

    let dilution_1y_pct = compute_dilution_pct(fin.shares_outstanding, fin.shares_1y_ago);
    let dilution_3y_pct = compute_dilution_pct(fin.shares_outstanding, fin.shares_3y_ago);

    RunwaySummary {
        reporting_currency: fin.reporting_currency.clone(),
        total_cash,
        cash_is_override,
        effective_quarterly_burn,
        burn_is_override,
        monthly_burn,
        runway_months,
        cash_out_date,
        status,
        tier,
        dilution_1y_pct,
        dilution_3y_pct,
        rd_expense_ttm: fin.rd_expense_ttm,
        shares_outstanding: fin.shares_outstanding,
        period_end_date: fin.period_end_date,
    }
}

fn compute_dilution_pct(current: Option<Decimal>, prior: Option<Decimal>) -> Option<Decimal> {
    let (now, before) = (current?, prior?);
    if before <= Decimal::ZERO || now < Decimal::ZERO {
        return None;
    }
    let diff = now.checked_sub(before)?;
    let ratio = diff.checked_div(before)?;
    let mut pct = ratio.checked_mul(dec!(100))?.round_dp(2);
    pct.rescale(2);
    Some(pct)
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::ids::AssetId;

    fn base_fin() -> BiotechFinancials {
        BiotechFinancials::empty(AssetId::new(), "USD")
    }

    #[test]
    fn burning_biotech_computes_cash_runway_tiers_and_dilution() {
        let mut fin = base_fin();
        fin.cash_and_equivalents = Some(dec!(120_000_000));
        fin.marketable_securities = Some(dec!(240_000_000));
        fin.quarterly_operating_burn = Some(dec!(60_000_000));
        fin.shares_outstanding = Some(dec!(110_000_000));
        fin.shares_1y_ago = Some(dec!(100_000_000));
        fin.shares_3y_ago = Some(dec!(80_000_000));
        fin.period_end_date = NaiveDate::from_ymd_opt(2026, 3, 31);

        let today = NaiveDate::from_ymd_opt(2026, 5, 15).unwrap();
        let summary = compute_runway(&fin, today);

        assert_eq!(summary.total_cash, Some(dec!(360_000_000)));
        assert!(!summary.cash_is_override);
        assert_eq!(summary.effective_quarterly_burn, Some(dec!(60_000_000)));
        assert_eq!(summary.monthly_burn, Some(dec!(20_000_000)));
        assert_eq!(summary.runway_months, Some(dec!(18.0)));
        assert_eq!(summary.status, RunwayStatus::Burning);
        assert_eq!(summary.tier, RunwayTier::Healthy);
        assert_eq!(summary.dilution_1y_pct, Some(dec!(10.00)));
        assert_eq!(summary.dilution_3y_pct, Some(dec!(37.50)));
        // Projected from period_end_date (2026-03-31 + ~548 days -> 2027-09-30)
        assert_eq!(summary.cash_out_date, NaiveDate::from_ymd_opt(2027, 9, 30));
    }

    #[test]
    fn runway_tiers_classify_critical_watch_and_healthy() {
        let today = NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();

        let mut critical = base_fin();
        critical.cash_and_equivalents = Some(dec!(100_000_000));
        critical.quarterly_operating_burn = Some(dec!(30_000_000)); // 10.0 months
        assert_eq!(compute_runway(&critical, today).tier, RunwayTier::Critical);

        let mut watch = base_fin();
        watch.cash_and_equivalents = Some(dec!(150_000_000));
        watch.quarterly_operating_burn = Some(dec!(30_000_000)); // 15.0 months
        assert_eq!(compute_runway(&watch, today).tier, RunwayTier::Watch);

        let mut healthy = base_fin();
        healthy.cash_and_equivalents = Some(dec!(210_000_000));
        healthy.quarterly_operating_burn = Some(dec!(30_000_000)); // 21.0 months
        assert_eq!(compute_runway(&healthy, today).tier, RunwayTier::Healthy);
    }

    #[test]
    fn cash_flow_positive_company_reports_positive_status_without_runway_months() {
        let mut fin = base_fin();
        fin.cash_and_equivalents = Some(dec!(500_000_000));
        fin.quarterly_operating_burn = Some(dec!(-45_000_000)); // cash-generating
        let today = NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();

        let summary = compute_runway(&fin, today);
        assert_eq!(summary.status, RunwayStatus::CashFlowPositive);
        assert_eq!(summary.tier, RunwayTier::CashFlowPositive);
        assert_eq!(summary.monthly_burn, None);
        assert_eq!(summary.runway_months, None);
        assert_eq!(summary.cash_out_date, None);
    }

    #[test]
    fn pro_forma_overrides_take_precedence_over_xbrl_values() {
        let mut fin = base_fin();
        fin.cash_and_equivalents = Some(dec!(50_000_000));
        fin.quarterly_operating_burn = Some(dec!(30_000_000)); // 5m critical in XBRL
        fin.period_end_date = NaiveDate::from_ymd_opt(2025, 12, 31);
        // Post-quarter secondary raise adds $250M pro-forma cash
        fin.override_cash = Some(dec!(300_000_000));
        fin.override_quarterly_burn = Some(dec!(36_000_000));
        fin.override_updated_at = Some(Utc::now());

        let today = NaiveDate::from_ymd_opt(2026, 4, 1).unwrap();
        let summary = compute_runway(&fin, today);

        assert!(summary.cash_is_override);
        assert!(summary.burn_is_override);
        assert_eq!(summary.total_cash, Some(dec!(300_000_000)));
        assert_eq!(summary.effective_quarterly_burn, Some(dec!(36_000_000)));
        assert_eq!(summary.monthly_burn, Some(dec!(12_000_000)));
        assert_eq!(summary.runway_months, Some(dec!(25.0)));
        assert_eq!(summary.tier, RunwayTier::Healthy);
    }

    #[test]
    fn missing_or_zero_fields_do_not_panic_or_divide_by_zero() {
        let mut fin = base_fin();
        fin.shares_outstanding = Some(dec!(100));
        fin.shares_1y_ago = Some(dec!(0));
        let today = NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();

        let summary = compute_runway(&fin, today);
        assert_eq!(summary.status, RunwayStatus::Unknown);
        assert_eq!(summary.tier, RunwayTier::Unknown);
        assert_eq!(summary.dilution_1y_pct, None);

        // Huge runway (> 600 months) gracefully omits cash_out_date instead of overflowing NaiveDate.
        fin.cash_and_equivalents = Some(dec!(10_000_000_000));
        fin.quarterly_operating_burn = Some(dec!(1));
        let huge = compute_runway(&fin, today);
        assert_eq!(huge.tier, RunwayTier::Healthy);
        assert_eq!(huge.cash_out_date, None);

        // Extreme Decimal values never panic on checked arithmetic overflow.
        let mut extreme = base_fin();
        extreme.override_cash = Some(Decimal::MAX);
        extreme.override_quarterly_burn = Some(dec!(0.00000000000000000001));
        extreme.shares_outstanding = Some(Decimal::MAX);
        extreme.shares_1y_ago = Some(dec!(0.00000000000000000001));
        let overflowed = compute_runway(&extreme, today);
        assert_eq!(overflowed.status, RunwayStatus::Burning);
        assert_eq!(overflowed.tier, RunwayTier::Healthy);
        assert_eq!(overflowed.runway_months, None);
        assert_eq!(overflowed.cash_out_date, None);
        assert_eq!(overflowed.dilution_1y_pct, None);
    }
}
