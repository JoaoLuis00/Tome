//! Pure quantitative research calculations (zero I/O, exact `Decimal`).
//!
//! Currently covers Phase 6B cash runway, projected cash-out dates, and
//! 1Y/3Y share dilution. Phase 6C (rNPV-lite), 6D (13F QoQ diff), and 6E
//! (alert evaluation) will extend this module.

use std::collections::HashMap;

use chrono::{Duration, NaiveDate};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, dec};

use crate::domain::asset::Currency;
use crate::domain::clinical_evidence::PosCalibration;
use crate::domain::research::{
    BiotechFinancials, ClinicalTrial, ClinicalTrialSearchHit, DrugProgram,
    PipelineValuationSummary, ProgramStage, ProgramValuation, RunwayStatus, RunwaySummary,
    RunwayTier, TrialDiff,
};
use crate::ids::DrugProgramId;
use crate::market_data::FxRates;

const MONTHS_PER_QUARTER: Decimal = dec!(3);
const AVG_DAYS_PER_MONTH: Decimal = dec!(30.4375);
const CRITICAL_RUNWAY_MONTHS: Decimal = dec!(12);
const WATCH_RUNWAY_MONTHS: Decimal = dec!(18);
const MAX_PROJECTED_MONTHS: Decimal = dec!(600);

pub const DEFAULT_OWNERSHIP_PCT: Decimal = dec!(100);
pub const DEFAULT_PEAK_SALES_MULTIPLE: Decimal = dec!(3.0);

/// Computes effective cash, net cash, burn rate, time-adjusted remaining runway months
/// (rolled forward from `anchor_date` to `today`), reported runway months, projected
/// cash-out date, runway health tier, and 1Y/3Y share dilution.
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

    let (total_debt, debt_is_override) = match fin.override_debt {
        Some(override_val) => (Some(override_val), true),
        None => (fin.total_debt, false),
    };

    let net_cash = total_cash.and_then(|c| c.checked_sub(total_debt.unwrap_or(Decimal::ZERO)));

    let (effective_quarterly_burn, burn_is_override) = match fin.override_quarterly_burn {
        Some(override_val) => (Some(override_val), true),
        None => (fin.quarterly_operating_burn, false),
    };

    let anchor_date = if cash_is_override {
        fin.override_updated_at.map(|ts| ts.date_naive())
    } else {
        fin.period_end_date
    };

    let (
        status,
        tier,
        monthly_burn,
        runway_months,
        reported_runway_months,
        elapsed_months,
        cash_out_date,
    ) = match effective_quarterly_burn {
        Some(burn) if burn <= Decimal::ZERO => (
            RunwayStatus::CashFlowPositive,
            RunwayTier::CashFlowPositive,
            None,
            None,
            None,
            None,
            None,
        ),
        Some(burn) => {
            let monthly = burn.checked_div(MONTHS_PER_QUARTER).map(|v| v.round_dp(2));
            match total_cash {
                Some(cash) => {
                    let effective_anchor = anchor_date.unwrap_or(today);
                    let elapsed_days = (today - effective_anchor).num_days().max(0);
                    let raw_elapsed_months = Decimal::from(elapsed_days)
                        .checked_div(AVG_DAYS_PER_MONTH)
                        .unwrap_or(Decimal::ZERO);
                    let elapsed_opt = if elapsed_days > 0 {
                        let mut em = raw_elapsed_months.round_dp(1);
                        em.rescale(1);
                        Some(em)
                    } else {
                        None
                    };

                    let raw_reported_opt = if cash <= Decimal::ZERO {
                        Some(Decimal::ZERO)
                    } else {
                        cash.checked_mul(MONTHS_PER_QUARTER)
                            .and_then(|num| num.checked_div(burn))
                    };

                    match raw_reported_opt {
                        Some(raw_reported) => {
                            let mut reported = raw_reported.round_dp(1);
                            reported.rescale(1);

                            let raw_remaining = raw_reported
                                .checked_sub(raw_elapsed_months)
                                .unwrap_or(Decimal::ZERO)
                                .max(Decimal::ZERO);
                            let mut remaining = raw_remaining.round_dp(1);
                            remaining.rescale(1);

                            let tier = if remaining < CRITICAL_RUNWAY_MONTHS {
                                RunwayTier::Critical
                            } else if remaining < WATCH_RUNWAY_MONTHS {
                                RunwayTier::Watch
                            } else {
                                RunwayTier::Healthy
                            };

                            let cash_out_date = if reported <= MAX_PROJECTED_MONTHS {
                                reported
                                    .checked_mul(AVG_DAYS_PER_MONTH)
                                    .and_then(|d| d.round().to_i64())
                                    .and_then(|days| {
                                        effective_anchor.checked_add_signed(Duration::days(days))
                                    })
                            } else {
                                None
                            };

                            (
                                RunwayStatus::Burning,
                                tier,
                                monthly,
                                Some(remaining),
                                Some(reported),
                                elapsed_opt,
                                cash_out_date,
                            )
                        }
                        None => (
                            RunwayStatus::Burning,
                            RunwayTier::Healthy,
                            monthly,
                            None,
                            None,
                            elapsed_opt,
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
                    None,
                    None,
                ),
            }
        }
        None => (
            RunwayStatus::Unknown,
            RunwayTier::Unknown,
            None,
            None,
            None,
            None,
            None,
        ),
    };

    let dilution_1y_pct = compute_dilution_pct(fin.shares_outstanding, fin.shares_1y_ago);
    let dilution_3y_pct = compute_dilution_pct(fin.shares_outstanding, fin.shares_3y_ago);

    RunwaySummary {
        reporting_currency: fin.reporting_currency.clone(),
        total_cash,
        cash_is_override,
        total_debt,
        debt_is_override,
        net_cash,
        effective_quarterly_burn,
        burn_is_override,
        monthly_burn,
        runway_months,
        reported_runway_months,
        anchor_date,
        elapsed_months,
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

/// Converts a value in `from` currency into `Currency::Usd` using cached FX rates.
fn to_usd(amount: Decimal, from: Currency, fx: &FxRates) -> Option<Decimal> {
    if from == Currency::Usd {
        return Some(amount);
    }
    let rate = fx.rate(from, Currency::Usd)?;
    if rate <= Decimal::ZERO {
        return None;
    }
    amount.checked_mul(rate)
}

/// Converts a value in any 3-letter ISO currency code into USD using cached FX rates.
fn to_usd_code(amount: Decimal, from_code: &str, fx: &FxRates) -> Option<Decimal> {
    let rate = fx.rate_code(from_code, "USD")?;
    if rate <= Decimal::ZERO {
        return None;
    }
    amount.checked_mul(rate)
}

/// Computes Enterprise Value in USD (`market_cap_usd - total_cash_usd + total_debt_usd`) after
/// aligning currencies via cached FX rates. Returns `None` if market cap, reporting currency
/// support, or a needed FX rate is missing.
pub fn compute_enterprise_value_usd(
    market_cap: Option<Decimal>,
    market_cap_currency: Currency,
    total_cash: Option<Decimal>,
    total_debt: Option<Decimal>,
    reporting_currency_code: Option<&str>,
    fx: &FxRates,
) -> Option<Decimal> {
    let mc = market_cap?;
    if mc <= Decimal::ZERO {
        return None;
    }
    let mc_usd = to_usd(mc, market_cap_currency, fx)?;

    let reporting_code = reporting_currency_code
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("USD");

    let cash_usd = match total_cash {
        Some(cash) => {
            if cash < Decimal::ZERO {
                return None;
            }
            to_usd_code(cash, reporting_code, fx)?
        }
        None => Decimal::ZERO,
    };

    let debt_usd = match total_debt {
        Some(debt) => {
            if debt < Decimal::ZERO {
                return None;
            }
            to_usd_code(debt, reporting_code, fx)?
        }
        None => Decimal::ZERO,
    };

    let mut ev = mc_usd
        .checked_sub(cash_usd)?
        .checked_add(debt_usd)?
        .round_dp(2);
    ev.rescale(2);
    Some(ev)
}

/// Computes pure `Decimal` rNPV-lite pipeline valuations for each program and the asset-level
/// aggregate compared against Enterprise Value (USD).
///
/// Discontinued programs are excluded from the active count and valuation totals.
pub fn compute_pipeline_valuation(
    programs: &[DrugProgram],
    enterprise_value_usd: Option<Decimal>,
) -> PipelineValuationSummary {
    compute_pipeline_valuation_with_evidence(programs, enterprise_value_usd, &HashMap::new())
}

/// Computes both analyst-manual rNPV-lite and Evidence-Anchored rNPV-lite side-by-side
/// using optional per-program [`PosCalibration`] inputs from Phase 7A/7B/7C evidence.
pub fn compute_pipeline_valuation_with_evidence(
    programs: &[DrugProgram],
    enterprise_value_usd: Option<Decimal>,
    calibrations: &HashMap<DrugProgramId, PosCalibration>,
) -> PipelineValuationSummary {
    let mut active_program_count = 0usize;
    let mut valued_program_count = 0usize;
    let mut total_risk_adj = Decimal::ZERO;
    let mut total_value = Decimal::ZERO;
    let mut any_valued = false;
    let mut overflowed = false;

    let mut ev_total_risk_adj = Decimal::ZERO;
    let mut ev_total_value = Decimal::ZERO;
    let mut ev_any_valued = false;
    let mut ev_overflowed = false;

    let mut valuations = Vec::with_capacity(programs.len());

    // Prefer an explicitly flagged active lead program; otherwise fall back to highest active stage.
    let lead_stage = programs
        .iter()
        .filter(|p| p.stage != ProgramStage::Discontinued && p.is_lead)
        .max_by_key(|p| p.stage.rank())
        .or_else(|| {
            programs
                .iter()
                .filter(|p| p.stage != ProgramStage::Discontinued)
                .max_by_key(|p| p.stage.rank())
        })
        .map(|p| p.stage);

    let compute_val = |peak: Decimal, pos: Decimal, ownership: Decimal, multiple: Decimal| {
        if peak < Decimal::ZERO
            || !(Decimal::ZERO..=dec!(100)).contains(&pos)
            || !(Decimal::ZERO..=dec!(100)).contains(&ownership)
            || multiple < Decimal::ZERO
        {
            return (None, None);
        }
        let calc = peak
            .checked_mul(pos)
            .and_then(|v| v.checked_div(dec!(100)))
            .and_then(|v| v.checked_mul(ownership))
            .and_then(|v| v.checked_div(dec!(100)));
        match calc {
            Some(ra_raw) => {
                let mut ra = ra_raw.round_dp(2);
                ra.rescale(2);
                let val_opt = ra_raw.checked_mul(multiple).map(|v| {
                    let mut r = v.round_dp(2);
                    r.rescale(2);
                    r
                });
                (Some(ra), val_opt)
            }
            None => (None, None),
        }
    };

    for p in programs {
        let active = p.stage != ProgramStage::Discontinued;
        if active {
            active_program_count += 1;
        }

        let ownership = p.ownership_pct.unwrap_or(DEFAULT_OWNERSHIP_PCT);
        let multiple = p.peak_sales_multiple.unwrap_or(DEFAULT_PEAK_SALES_MULTIPLE);
        let valid_params =
            (Decimal::ZERO..=dec!(100)).contains(&ownership) && multiple >= Decimal::ZERO;

        let (risk_adj, est_val) = match (p.peak_sales_usd, p.probability_of_success) {
            (Some(peak), Some(pos))
                if peak >= Decimal::ZERO
                    && (Decimal::ZERO..=dec!(100)).contains(&pos)
                    && valid_params =>
            {
                compute_val(peak, pos, ownership, multiple)
            }
            _ => (None, None),
        };

        let calibration = calibrations.get(&p.id).cloned();
        let evidence_pos_pct = calibration.as_ref().map(|c| c.evidence_pos_pct);
        let (ev_risk_adj, ev_est_val) = match (p.peak_sales_usd, evidence_pos_pct) {
            (Some(peak), Some(pos)) if peak >= Decimal::ZERO && valid_params => {
                compute_val(peak, pos, ownership, multiple)
            }
            _ => (None, None),
        };

        let (eff_own, eff_mult) = if valid_params && (est_val.is_some() || ev_est_val.is_some()) {
            (Some(ownership), Some(multiple))
        } else {
            (None, None)
        };

        let included = active && est_val.is_some();
        if included {
            valued_program_count += 1;
            any_valued = true;
            if let (Some(ra), Some(val)) = (risk_adj, est_val) {
                match (total_risk_adj.checked_add(ra), total_value.checked_add(val)) {
                    (Some(next_ra), Some(next_val)) => {
                        total_risk_adj = next_ra;
                        total_value = next_val;
                    }
                    _ => overflowed = true,
                }
            }
        }

        if active && let (Some(ra), Some(val)) = (ev_risk_adj, ev_est_val) {
            ev_any_valued = true;
            match (
                ev_total_risk_adj.checked_add(ra),
                ev_total_value.checked_add(val),
            ) {
                (Some(next_ra), Some(next_val)) => {
                    ev_total_risk_adj = next_ra;
                    ev_total_value = next_val;
                }
                _ => ev_overflowed = true,
            }
        }

        valuations.push(ProgramValuation {
            program_id: p.id,
            included_in_total: included,
            effective_ownership_pct: eff_own,
            effective_multiple: eff_mult,
            risk_adjusted_peak_sales_usd: risk_adj,
            estimated_value_usd: est_val,
            evidence_pos_pct,
            evidence_risk_adjusted_peak_sales_usd: ev_risk_adj,
            evidence_estimated_value_usd: ev_est_val,
            pos_calibration: calibration,
        });
    }

    let (total_risk_adjusted_peak_sales_usd, total_pipeline_value_usd) =
        if any_valued && !overflowed {
            total_risk_adj.rescale(2);
            total_value.rescale(2);
            (Some(total_risk_adj), Some(total_value))
        } else {
            (None, None)
        };

    let (evidence_total_risk_adjusted_peak_sales_usd, evidence_total_pipeline_value_usd) =
        if ev_any_valued && !ev_overflowed {
            ev_total_risk_adj.rescale(2);
            ev_total_value.rescale(2);
            (Some(ev_total_risk_adj), Some(ev_total_value))
        } else {
            (None, None)
        };

    let ratio_for = |pipe_opt: Option<Decimal>| match (pipe_opt, enterprise_value_usd) {
        (Some(pipe), Some(ev)) if ev > Decimal::ZERO => pipe.checked_div(ev).map(|v| {
            let mut r = v.round_dp(2);
            r.rescale(2);
            r
        }),
        _ => None,
    };

    PipelineValuationSummary {
        active_program_count,
        valued_program_count,
        lead_stage,
        total_risk_adjusted_peak_sales_usd,
        total_pipeline_value_usd,
        evidence_total_risk_adjusted_peak_sales_usd,
        evidence_total_pipeline_value_usd,
        enterprise_value_usd,
        pipeline_to_ev_ratio: ratio_for(total_pipeline_value_usd),
        evidence_pipeline_to_ev_ratio: ratio_for(evidence_total_pipeline_value_usd),
        programs: valuations,
    }
}

/// Pure diff comparing a tracked `ClinicalTrial` against a fresh ClinicalTrials.gov hit.
pub fn diff_clinical_trial(existing: &ClinicalTrial, fresh: &ClinicalTrialSearchHit) -> TrialDiff {
    crate::engine::trial_analysis::diff_trial_protocol(existing, fresh)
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
        fin.total_debt = Some(dec!(40_000_000));
        fin.quarterly_operating_burn = Some(dec!(60_000_000));
        fin.shares_outstanding = Some(dec!(110_000_000));
        fin.shares_1y_ago = Some(dec!(100_000_000));
        fin.shares_3y_ago = Some(dec!(80_000_000));
        fin.period_end_date = NaiveDate::from_ymd_opt(2026, 3, 31);

        let today = NaiveDate::from_ymd_opt(2026, 5, 15).unwrap();
        let summary = compute_runway(&fin, today);

        assert_eq!(summary.total_cash, Some(dec!(360_000_000)));
        assert_eq!(summary.net_cash, Some(dec!(320_000_000)));
        assert!(!summary.cash_is_override);
        assert_eq!(summary.effective_quarterly_burn, Some(dec!(60_000_000)));
        assert_eq!(summary.monthly_burn, Some(dec!(20_000_000)));
        // 18.0m as of 2026-03-31 minus 45 days (~1.5m elapsed) => 16.5m remaining as of 2026-05-15
        assert_eq!(summary.reported_runway_months, Some(dec!(18.0)));
        assert_eq!(summary.runway_months, Some(dec!(16.5)));
        assert_eq!(summary.elapsed_months, Some(dec!(1.5)));
        assert_eq!(summary.anchor_date, NaiveDate::from_ymd_opt(2026, 3, 31));
        assert_eq!(summary.status, RunwayStatus::Burning);
        assert_eq!(summary.tier, RunwayTier::Watch);
        assert_eq!(summary.dilution_1y_pct, Some(dec!(10.00)));
        assert_eq!(summary.dilution_3y_pct, Some(dec!(37.50)));
        // Projected from period_end_date (2026-03-31 + ~548 days -> 2027-09-30)
        assert_eq!(summary.cash_out_date, NaiveDate::from_ymd_opt(2027, 9, 30));
    }

    #[test]
    fn stale_filing_rolls_runway_into_critical_tier_as_of_today() {
        let mut fin = base_fin();
        fin.cash_and_equivalents = Some(dec!(130_000_000));
        fin.quarterly_operating_burn = Some(dec!(30_000_000)); // 13.0m as of period end (Watch)
        fin.period_end_date = NaiveDate::from_ymd_opt(2026, 1, 1);

        let today = NaiveDate::from_ymd_opt(2026, 5, 1).unwrap(); // 120 days (~3.9m) later
        let summary = compute_runway(&fin, today);
        assert_eq!(summary.reported_runway_months, Some(dec!(13.0)));
        assert_eq!(summary.runway_months, Some(dec!(9.1)));
        assert_eq!(summary.tier, RunwayTier::Critical);
    }

    #[test]
    fn enterprise_value_supports_non_core_reporting_currencies_via_dynamic_fx() {
        let mut fx = FxRates::new();
        fx.insert_code("DKK", "USD", dec!(0.145));

        let ev = compute_enterprise_value_usd(
            Some(dec!(1_000_000_000)),
            Currency::Usd,
            Some(dec!(1_000_000_000)), // 1B DKK = $145M USD
            Some(dec!(200_000_000)),   // 200M DKK = $29M USD
            Some("DKK"),
            &fx,
        );
        // 1_000M - 145M + 29M = 884M USD
        assert_eq!(ev, Some(dec!(884_000_000.00)));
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

    #[test]
    fn pipeline_valuation_computes_rnpv_lite_and_excludes_discontinued() {
        use crate::domain::research::{DrugModality, DrugProgram};
        use crate::ids::DrugProgramId;

        let asset_id = AssetId::new();
        let now = Utc::now();
        let lead = DrugProgram {
            id: DrugProgramId::new(),
            asset_id,
            name: "VK2735".into(),
            modality: DrugModality::Peptide,
            mechanism_of_action: "GLP-1/GIP dual agonist".into(),
            indication: "Obesity".into(),
            therapeutic_area: None,
            stage: ProgramStage::Phase2,
            is_lead: true,
            partner_name: None,
            peak_sales_usd: Some(dec!(4_000_000_000)),
            probability_of_success: Some(dec!(45)),
            ownership_pct: Some(dec!(100)),
            peak_sales_multiple: Some(dec!(3.0)),
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            position: 0,
            created_at: now,
            updated_at: now,
        };
        let partner = DrugProgram {
            id: DrugProgramId::new(),
            asset_id,
            name: "VK2809".into(),
            modality: DrugModality::SmallMolecule,
            mechanism_of_action: "TR-beta agonist".into(),
            indication: "MASH".into(),
            therapeutic_area: None,
            stage: ProgramStage::Phase2_3,
            is_lead: false,
            partner_name: Some("BigPharma".into()),
            peak_sales_usd: Some(dec!(1_000_000_000)),
            probability_of_success: Some(dec!(50)),
            ownership_pct: Some(dec!(20)), // 20% royalty/ownership
            peak_sales_multiple: None,     // defaults to 3.0x
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            position: 1,
            created_at: now,
            updated_at: now,
        };
        let discontinued = DrugProgram {
            id: DrugProgramId::new(),
            asset_id,
            name: "OLD-01".into(),
            modality: DrugModality::SmallMolecule,
            mechanism_of_action: String::new(),
            indication: "Legacy".into(),
            therapeutic_area: None,
            stage: ProgramStage::Discontinued,
            is_lead: false,
            partner_name: None,
            peak_sales_usd: Some(dec!(2_000_000_000)),
            probability_of_success: Some(dec!(80)),
            ownership_pct: Some(dec!(100)),
            peak_sales_multiple: Some(dec!(4.0)),
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            position: 2,
            created_at: now,
            updated_at: now,
        };

        // EV = $3.8B -> Lead risk-adj = $1.8B * 3 = $5.4B; Partner risk-adj = $100M * 3 = $300M -> Total = $5.7B
        let summary =
            compute_pipeline_valuation(&[lead, partner, discontinued], Some(dec!(3_800_000_000)));
        assert_eq!(summary.active_program_count, 2);
        assert_eq!(summary.valued_program_count, 2);
        assert_eq!(summary.lead_stage, Some(ProgramStage::Phase2));
        assert_eq!(
            summary.total_risk_adjusted_peak_sales_usd,
            Some(dec!(1_900_000_000.00))
        );
        assert_eq!(
            summary.total_pipeline_value_usd,
            Some(dec!(5_700_000_000.00))
        );
        assert_eq!(summary.pipeline_to_ev_ratio, Some(dec!(1.50)));
        assert!(!summary.programs[2].included_in_total);
    }

    #[test]
    fn enterprise_value_converts_eur_cash_and_market_cap_to_usd() {
        let mut fx = FxRates::new();
        fx.insert(Currency::Eur, Currency::Usd, dec!(1.10));

        // 1B EUR market cap ($1.1B) - 200M EUR cash ($220M) + 50M EUR debt ($55M) = $935M EV
        let ev = compute_enterprise_value_usd(
            Some(dec!(1_000_000_000)),
            Currency::Eur,
            Some(dec!(200_000_000)),
            Some(dec!(50_000_000)),
            Some("EUR"),
            &fx,
        );
        assert_eq!(ev, Some(dec!(935_000_000.00)));

        // Missing FX rate returns None rather than mixing currencies.
        let missing = compute_enterprise_value_usd(
            Some(dec!(1_000_000_000)),
            Currency::Gbp,
            Some(dec!(100_000_000)),
            None,
            Some("USD"),
            &fx,
        );
        assert_eq!(missing, None);
    }

    #[test]
    fn trial_diff_detects_status_and_date_shifts() {
        use crate::domain::research::DatePrecision;
        use crate::ids::ClinicalTrialId;

        let now = Utc::now();
        let existing = ClinicalTrial {
            id: ClinicalTrialId::new(),
            asset_id: AssetId::new(),
            program_id: None,
            nct_id: "NCT06068946".into(),
            brief_title: "VENTURE Phase 2".into(),
            phase: "Phase 2".into(),
            overall_status: "RECRUITING".into(),
            conditions: vec!["Obesity".into()],
            interventions: vec!["VK2735".into()],
            enrollment: Some(176),
            primary_completion_date: NaiveDate::from_ymd_opt(2026, 6, 30),
            primary_completion_precision: Some(DatePrecision::Month),
            completion_date: NaiveDate::from_ymd_opt(2026, 12, 31),
            prev_status: None,
            prev_primary_completion_date: None,
            protocol: None,
            endpoint_hardness_override: None,
            source: "clinicaltrials_gov".into(),
            external_id: Some("NCT06068946".into()),
            last_synced_at: Some(now),
            notes: String::new(),
            created_at: now,
            updated_at: now,
        };

        let fresh = ClinicalTrialSearchHit {
            nct_id: "NCT06068946".into(),
            brief_title: "VENTURE Phase 2".into(),
            sponsor: "Viking Therapeutics".into(),
            phase: "Phase 2".into(),
            overall_status: "ACTIVE_NOT_RECRUITING".into(),
            conditions: vec!["Obesity".into()],
            interventions: vec!["VK2735".into()],
            enrollment: Some(180),
            primary_completion_date: NaiveDate::from_ymd_opt(2026, 9, 30),
            primary_completion_precision: Some(DatePrecision::Month),
            completion_date: NaiveDate::from_ymd_opt(2027, 3, 31),
            protocol: None,
        };

        let diff = diff_clinical_trial(&existing, &fresh);
        assert!(diff.has_changes());
        assert!(diff.status_changed);
        assert_eq!(diff.old_status.as_deref(), Some("RECRUITING"));
        assert_eq!(diff.new_status, "ACTIVE_NOT_RECRUITING");
        assert!(diff.primary_completion_changed);
        assert_eq!(
            diff.old_primary_completion_date,
            NaiveDate::from_ymd_opt(2026, 6, 30)
        );
        assert_eq!(
            diff.new_primary_completion_date,
            NaiveDate::from_ymd_opt(2026, 9, 30)
        );
    }

    #[test]
    fn catalyst_fuzzy_date_resolution_and_nct_normalization() {
        use crate::domain::research::{DatePrecision, normalize_nct_id, resolve_catalyst_date};

        assert_eq!(normalize_nct_id(" nct06068946 ").unwrap(), "NCT06068946");
        assert!(normalize_nct_id("NCT123").is_err());

        let (d_q, l_q) =
            resolve_catalyst_date(DatePrecision::Quarter, None, Some("q3 2026")).unwrap();
        assert_eq!(d_q, NaiveDate::from_ymd_opt(2026, 9, 30).unwrap());
        assert_eq!(l_q, "Q3 2026");

        let (d_h, l_h) = resolve_catalyst_date(DatePrecision::Half, None, Some("H2 2026")).unwrap();
        assert_eq!(d_h, NaiveDate::from_ymd_opt(2026, 12, 31).unwrap());
        assert_eq!(l_h, "2H 2026");

        let (d_m, l_m) =
            resolve_catalyst_date(DatePrecision::Month, None, Some("2026-02")).unwrap();
        assert_eq!(d_m, NaiveDate::from_ymd_opt(2026, 2, 28).unwrap());
        assert_eq!(l_m, "Feb 2026");

        let (d_y, l_y) = resolve_catalyst_date(DatePrecision::Year, None, Some("2027")).unwrap();
        assert_eq!(d_y, NaiveDate::from_ymd_opt(2027, 12, 31).unwrap());
        assert_eq!(l_y, "2027");

        // All-zero NCT IDs and malformed/invalid catalyst date labels are rejected.
        assert!(normalize_nct_id("NCT00000000").is_err());
        assert!(resolve_catalyst_date(DatePrecision::Month, None, Some("2026-02-99")).is_err());
        assert!(
            resolve_catalyst_date(DatePrecision::Month, None, Some("2026-02-garbage")).is_err()
        );
        assert!(resolve_catalyst_date(DatePrecision::Month, None, Some("+2026-+02")).is_err());
        assert!(
            resolve_catalyst_date(
                DatePrecision::Quarter,
                Some(NaiveDate::from_ymd_opt(2026, 5, 1).unwrap()),
                Some("Q5 2026"),
            )
            .is_err()
        );
        assert!(
            resolve_catalyst_date(
                DatePrecision::Exact,
                Some(NaiveDate::from_ymd_opt(2500, 1, 1).unwrap()),
                None,
            )
            .is_err()
        );
    }

    #[test]
    fn enterprise_value_rejects_unsupported_currency_negative_cash_and_non_positive_fx() {
        let mut fx = FxRates::new();
        fx.insert(Currency::Eur, Currency::Usd, dec!(0));

        // Unsupported XBRL currency (e.g. DKK / CNY) must return None instead of 1:1 USD.
        assert_eq!(
            compute_enterprise_value_usd(
                Some(dec!(1_000_000_000)),
                Currency::Usd,
                Some(dec!(5_000_000_000)),
                None,
                Some("CNY"),
                &fx,
            ),
            None
        );

        // Negative cash must not inflate EV.
        assert_eq!(
            compute_enterprise_value_usd(
                Some(dec!(500_000_000)),
                Currency::Usd,
                Some(dec!(-50_000_000)),
                None,
                Some("USD"),
                &fx,
            ),
            None
        );

        // Negative debt must not deflate EV.
        assert_eq!(
            compute_enterprise_value_usd(
                Some(dec!(500_000_000)),
                Currency::Usd,
                Some(dec!(50_000_000)),
                Some(dec!(-10_000_000)),
                Some("USD"),
                &fx,
            ),
            None
        );

        // Zero/non-positive FX rate must return None.
        assert_eq!(
            compute_enterprise_value_usd(
                Some(dec!(500_000_000)),
                Currency::Eur,
                None,
                None,
                None,
                &fx,
            ),
            None
        );
    }

    #[test]
    fn trial_diff_is_case_insensitive_and_does_not_leak_stale_prev_fields() {
        use crate::domain::research::{ClinicalTrial, ClinicalTrialSearchHit, DatePrecision};
        use crate::ids::ClinicalTrialId;

        let now = Utc::now();
        let existing = ClinicalTrial {
            id: ClinicalTrialId::new(),
            asset_id: AssetId::new(),
            program_id: None,
            nct_id: "NCT06068946".into(),
            brief_title: "VENTURE".into(),
            phase: "Phase 2".into(),
            overall_status: "recruiting".into(),
            conditions: vec![],
            interventions: vec![],
            enrollment: Some(180),
            primary_completion_date: NaiveDate::from_ymd_opt(2026, 6, 30),
            primary_completion_precision: Some(DatePrecision::Month),
            completion_date: None,
            prev_status: Some("NOT_YET_RECRUITING".into()),
            prev_primary_completion_date: NaiveDate::from_ymd_opt(2026, 3, 31),
            protocol: None,
            endpoint_hardness_override: None,
            source: "clinicaltrials_gov".into(),
            external_id: Some("NCT06068946".into()),
            last_synced_at: Some(now),
            notes: String::new(),
            created_at: now,
            updated_at: now,
        };

        let fresh = ClinicalTrialSearchHit {
            nct_id: "NCT06068946".into(),
            brief_title: "VENTURE".into(),
            sponsor: "Viking".into(),
            phase: "Phase 2".into(),
            overall_status: "RECRUITING".into(),
            conditions: vec![],
            interventions: vec![],
            enrollment: Some(180),
            primary_completion_date: NaiveDate::from_ymd_opt(2026, 9, 30),
            primary_completion_precision: Some(DatePrecision::Month),
            completion_date: None,
            protocol: None,
        };

        let diff = diff_clinical_trial(&existing, &fresh);
        assert!(!diff.status_changed);
        assert_eq!(diff.old_status, None);
        assert!(diff.primary_completion_changed);
        assert_eq!(
            diff.old_primary_completion_date,
            NaiveDate::from_ymd_opt(2026, 6, 30)
        );
    }
}
