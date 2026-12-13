//! Multi-year deterministic `Decimal` DCF / rNPV & IP/LOE cliff valuation engine.
//!
//! Pure, stateless, zero-I/O business logic. All monetary outputs use `rust_decimal::Decimal`.

use std::collections::BTreeMap;

use chrono::Datelike;
use rust_decimal::{Decimal, dec};

use crate::domain::commercial_ip::{
    CommercialModel, IpExclusivityProfile, RampCurve, RnpvValuation, RoyaltyTier, YearlyCashFlow,
};

const POST_LOE_TAIL_YEARS: i32 = 5;
const MAX_PROJECTION_HORIZON_YEARS: i32 = 100;
const WACC_SENSITIVITY_STEP_PCT: Decimal = dec!(2);
const MIN_SENSITIVITY_WACC_PCT: Decimal = dec!(0.5);

/// Resolves the effective Loss of Exclusivity (LOE) calendar year.
///
/// When an [`IpExclusivityProfile`] supplies either `latest_composition_expiry`
/// or `fda_exclusivity_end`, returns `max(latest_composition_expiry.year(), fda_exclusivity_end.year())`.
/// Falls back to `model_loe_year` when neither IP date is populated.
pub fn resolve_effective_loe_year(model_loe_year: i32, ip: Option<&IpExclusivityProfile>) -> i32 {
    let Some(profile) = ip else {
        return model_loe_year;
    };
    let comp_year = profile.latest_composition_expiry.map(|d| d.year());
    let fda_year = profile.fda_exclusivity_end.map(|d| d.year());
    match (comp_year, fda_year) {
        (Some(c), Some(f)) => c.max(f),
        (Some(c), None) => c,
        (None, Some(f)) => f,
        (None, None) => model_loe_year,
    }
}

/// Computes progressive tiered royalty expense for a given annual net-sales figure.
///
/// Bounded tiers (`up_to_sales_usd: Some(cap)`) are applied in ascending ceiling order;
/// any unbounded tier (`None`) applies to net sales above the highest bounded ceiling.
pub fn compute_tiered_royalty(gross_sales_usd: Decimal, tiers: &[RoyaltyTier]) -> Decimal {
    if gross_sales_usd <= Decimal::ZERO || tiers.is_empty() {
        return Decimal::ZERO;
    }

    let mut bounded: Vec<(Decimal, Decimal)> = Vec::new();
    let mut unbounded_rate: Option<Decimal> = None;

    for tier in tiers {
        let rate = clamp_pct(tier.rate_pct) / dec!(100);
        match tier.up_to_sales_usd {
            Some(cap) if cap > Decimal::ZERO => bounded.push((cap, rate)),
            None => unbounded_rate = Some(rate),
            _ => {}
        }
    }
    bounded.sort_by_key(|(cap, _)| *cap);

    let mut total_royalty = Decimal::ZERO;
    let mut prev_cap = Decimal::ZERO;

    for (cap, rate) in bounded {
        if cap <= prev_cap {
            continue;
        }
        if gross_sales_usd <= prev_cap {
            break;
        }
        let slice_top = gross_sales_usd.min(cap);
        let slice = slice_top - prev_cap;
        total_royalty += slice * rate;
        prev_cap = cap;
    }

    if gross_sales_usd > prev_cap
        && let Some(rate) = unbounded_rate
    {
        total_royalty += (gross_sales_usd - prev_cap) * rate;
    }

    total_royalty.round_dp(2)
}

/// Deterministic ramp fraction in `(0, 1]` for a commercial year `elapsed` years after launch.
///
/// - `Linear`: `(elapsed + 1) / (years_to_peak + 1)`
/// - `SCurve`: pure-Decimal cubic Hermite smoothstep `3u^2 - 2u^3` on `u = (elapsed + 1) / (years_to_peak + 1)`
pub fn commercial_ramp_fraction(elapsed: u32, years_to_peak: u32, curve: RampCurve) -> Decimal {
    if years_to_peak == 0 || elapsed >= years_to_peak {
        return Decimal::ONE;
    }
    let u = Decimal::from(u64::from(elapsed) + 1) / Decimal::from(u64::from(years_to_peak) + 1);
    match curve {
        RampCurve::Linear => u,
        RampCurve::SCurve => {
            let u2 = u * u;
            let u3 = u2 * u;
            (dec!(3) * u2 - dec!(2) * u3).clamp(Decimal::ZERO, Decimal::ONE)
        }
    }
}

/// Computes a full multi-year deterministic `Decimal` rNPV valuation including
/// WACC ±2% sensitivity analysis.
pub fn calculate_rnpv(
    model: &CommercialModel,
    ip: Option<&IpExclusivityProfile>,
    valuation_year: i32,
) -> RnpvValuation {
    let effective_loe_year = resolve_effective_loe_year(model.loe_year, ip);
    let base_wacc = clamp_pct(model.wacc_pct);
    let base = evaluate_schedule(model, effective_loe_year, valuation_year, base_wacc);

    let wacc_low = (base_wacc - WACC_SENSITIVITY_STEP_PCT).max(MIN_SENSITIVITY_WACC_PCT);
    let wacc_high = clamp_pct(base_wacc + WACC_SENSITIVITY_STEP_PCT);

    let low_eval = evaluate_schedule(model, effective_loe_year, valuation_year, wacc_low);
    let high_eval = evaluate_schedule(model, effective_loe_year, valuation_year, wacc_high);

    RnpvValuation {
        valuation_year,
        unrisked_npv: base.unrisked_npv,
        risk_adjusted_npv: base.risk_adjusted_npv,
        pv_rd_costs: base.pv_rd_costs,
        effective_loe_year,
        yearly_cash_flows: base.yearly_cash_flows,
        sensitivity_wacc_low: low_eval.risk_adjusted_npv,
        sensitivity_wacc_high: high_eval.risk_adjusted_npv,
    }
}

struct ScheduleEval {
    unrisked_npv: Decimal,
    risk_adjusted_npv: Decimal,
    pv_rd_costs: Decimal,
    yearly_cash_flows: Vec<YearlyCashFlow>,
}

fn evaluate_schedule(
    model: &CommercialModel,
    effective_loe_year: i32,
    valuation_year: i32,
    wacc_pct: Decimal,
) -> ScheduleEval {
    let mut rd_by_year: BTreeMap<i32, Decimal> = BTreeMap::new();
    for entry in &model.rd_spend_schedule {
        if entry.year >= valuation_year && entry.spend_usd > Decimal::ZERO {
            *rd_by_year.entry(entry.year).or_insert(Decimal::ZERO) += entry.spend_usd;
        }
    }

    let max_rd_year = rd_by_year.keys().copied().max().unwrap_or(valuation_year);
    let max_end_year = valuation_year.saturating_add(MAX_PROJECTION_HORIZON_YEARS);
    let end_year = effective_loe_year
        .saturating_add(POST_LOE_TAIL_YEARS)
        .max(model.launch_year)
        .max(max_rd_year)
        .max(valuation_year)
        .min(max_end_year);

    let margin_rate = clamp_pct(model.operating_margin_pct) / dec!(100);
    let tax_rate = clamp_pct(model.tax_rate_pct) / dec!(100);
    let ownership_rate = clamp_pct(model.ownership_pct) / dec!(100);
    let pos_rate = clamp_pct(model.pos_pct) / dec!(100);
    let erosion_rate = clamp_pct(model.post_loe_erosion_pct) / dec!(100);
    let retention_factor = Decimal::ONE - erosion_rate;
    let discount_base = Decimal::ONE + (clamp_pct(wacc_pct) / dec!(100));

    let mut yearly_cash_flows = Vec::new();
    let mut total_pv_commercial = Decimal::ZERO;
    let mut total_pv_rd = Decimal::ZERO;
    let mut last_pre_loe_sales = Decimal::ZERO;

    for year in valuation_year..=end_year {
        let is_post_loe = year > effective_loe_year;
        let gross_sales_usd = if year < model.launch_year || model.peak_sales_usd <= Decimal::ZERO {
            Decimal::ZERO
        } else if !is_post_loe {
            let elapsed = u32::try_from(year.saturating_sub(model.launch_year)).unwrap_or(u32::MAX);
            let frac = commercial_ramp_fraction(elapsed, model.years_to_peak, model.ramp_curve);
            let sales = (model.peak_sales_usd * frac).round_dp(2);
            last_pre_loe_sales = sales;
            sales
        } else {
            let post_years =
                u32::try_from(year.saturating_sub(effective_loe_year)).unwrap_or(u32::MAX);
            // If launch itself happened after LOE, apply erosion against peak directly.
            let base_sales = if last_pre_loe_sales > Decimal::ZERO {
                last_pre_loe_sales
            } else {
                model.peak_sales_usd
            };
            let decay = decimal_powi(retention_factor, post_years).unwrap_or(Decimal::ZERO);
            let decayed = base_sales.checked_mul(decay).unwrap_or(Decimal::ZERO);
            decayed.round_dp(2)
        };

        let royalty_expense_usd = compute_tiered_royalty(gross_sales_usd, &model.royalty_tiers);
        let operating_profit_usd =
            (gross_sales_usd * margin_rate - royalty_expense_usd).round_dp(2);
        let tax_usd = if operating_profit_usd > Decimal::ZERO {
            (operating_profit_usd * tax_rate).round_dp(2)
        } else {
            Decimal::ZERO
        };
        let nopat_usd = (operating_profit_usd - tax_usd).round_dp(2);
        let sponsor_commercial_cf = (nopat_usd * ownership_rate).round_dp(2);
        let rd_spend_usd = rd_by_year
            .get(&year)
            .copied()
            .unwrap_or(Decimal::ZERO)
            .round_dp(2);
        let unrisked_fcf_usd = (sponsor_commercial_cf - rd_spend_usd).round_dp(2);

        let periods = u32::try_from(year.saturating_sub(valuation_year)).unwrap_or(u32::MAX);
        let discount_factor = match decimal_powi(discount_base, periods) {
            Some(denom) if !denom.is_zero() => (Decimal::ONE / denom).round_dp(8),
            Some(_) => Decimal::ONE,
            None => Decimal::ZERO,
        };

        let pv_commercial_cf_usd = (sponsor_commercial_cf * discount_factor).round_dp(2);
        let pv_rd_cost_usd = (rd_spend_usd * discount_factor).round_dp(2);
        let pv_unrisked_fcf_usd = (pv_commercial_cf_usd - pv_rd_cost_usd).round_dp(2);

        total_pv_commercial += pv_commercial_cf_usd;
        total_pv_rd += pv_rd_cost_usd;

        yearly_cash_flows.push(YearlyCashFlow {
            year,
            gross_sales_usd,
            royalty_expense_usd,
            operating_profit_usd,
            tax_usd,
            nopat_usd,
            rd_spend_usd,
            unrisked_fcf_usd,
            discount_factor,
            pv_unrisked_fcf_usd,
            pv_commercial_cf_usd,
            pv_rd_cost_usd,
            is_post_loe,
        });
    }

    let unrisked_npv = (total_pv_commercial - total_pv_rd).round_dp(2);
    let risk_adjusted_npv = (total_pv_commercial * pos_rate - total_pv_rd).round_dp(2);

    ScheduleEval {
        unrisked_npv,
        risk_adjusted_npv,
        pv_rd_costs: total_pv_rd.round_dp(2),
        yearly_cash_flows,
    }
}

fn clamp_pct(pct: Decimal) -> Decimal {
    pct.clamp(Decimal::ZERO, dec!(100))
}

fn decimal_powi(base: Decimal, exp: u32) -> Option<Decimal> {
    let mut acc = Decimal::ONE;
    for _ in 0..exp {
        acc = acc.checked_mul(base)?;
    }
    Some(acc)
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use rust_decimal::dec;

    use super::*;
    use crate::domain::commercial_ip::{AnnualRdSpend, ExclusivityType};

    fn sample_model() -> CommercialModel {
        CommercialModel {
            launch_year: 2028,
            peak_sales_usd: dec!(1_000_000_000),
            years_to_peak: 4,
            loe_year: 2036,
            post_loe_erosion_pct: dec!(80),
            operating_margin_pct: dec!(75),
            wacc_pct: dec!(12),
            tax_rate_pct: dec!(21),
            ownership_pct: dec!(100),
            royalty_tiers: vec![
                RoyaltyTier {
                    up_to_sales_usd: Some(dec!(500_000_000)),
                    rate_pct: dec!(8),
                },
                RoyaltyTier {
                    up_to_sales_usd: None,
                    rate_pct: dec!(12),
                },
            ],
            rd_spend_schedule: vec![
                AnnualRdSpend {
                    year: 2026,
                    spend_usd: dec!(60_000_000),
                },
                AnnualRdSpend {
                    year: 2027,
                    spend_usd: dec!(90_000_000),
                },
            ],
            pos_pct: dec!(50),
            ramp_curve: RampCurve::SCurve,
        }
    }

    #[test]
    fn effective_loe_takes_max_of_composition_patent_and_fda_exclusivity() {
        let ip = IpExclusivityProfile {
            earliest_patent_expiry: NaiveDate::from_ymd_opt(2034, 6, 1),
            latest_composition_expiry: NaiveDate::from_ymd_opt(2037, 5, 15),
            fda_exclusivity_end: NaiveDate::from_ymd_opt(2040, 3, 1),
            exclusivity_type: Some(ExclusivityType::Biologic12Yr),
            orange_purple_book_source: Some("purple_book".into()),
        };
        assert_eq!(resolve_effective_loe_year(2035, Some(&ip)), 2040);

        let patent_longer = IpExclusivityProfile {
            latest_composition_expiry: NaiveDate::from_ymd_opt(2042, 1, 1),
            fda_exclusivity_end: NaiveDate::from_ymd_opt(2038, 1, 1),
            ..Default::default()
        };
        assert_eq!(resolve_effective_loe_year(2035, Some(&patent_longer)), 2042);

        // Falls back to model LOE when no IP profile or dates are present.
        assert_eq!(resolve_effective_loe_year(2036, None), 2036);
        assert_eq!(
            resolve_effective_loe_year(2036, Some(&IpExclusivityProfile::default())),
            2036
        );
    }

    #[test]
    fn tiered_royalty_calculates_progressive_slices() {
        let tiers = vec![
            RoyaltyTier {
                up_to_sales_usd: Some(dec!(500_000_000)),
                rate_pct: dec!(8),
            },
            RoyaltyTier {
                up_to_sales_usd: Some(dec!(1_000_000_000)),
                rate_pct: dec!(10),
            },
            RoyaltyTier {
                up_to_sales_usd: None,
                rate_pct: dec!(15),
            },
        ];
        // $1.2B sales: $500M @ 8% ($40M) + $500M @ 10% ($50M) + $200M @ 15% ($30M) = $120M
        let royalty = compute_tiered_royalty(dec!(1_200_000_000), &tiers);
        assert_eq!(royalty, dec!(120_000_000.00));
    }

    #[test]
    fn rnpv_models_ramp_loe_cliff_pos_and_wacc_sensitivity() {
        let model = sample_model();
        let ip = IpExclusivityProfile {
            latest_composition_expiry: NaiveDate::from_ymd_opt(2038, 11, 1),
            fda_exclusivity_end: NaiveDate::from_ymd_opt(2036, 6, 1),
            exclusivity_type: Some(ExclusivityType::Nce),
            ..Default::default()
        };

        let val = calculate_rnpv(&model, Some(&ip), 2026);
        assert_eq!(val.effective_loe_year, 2038);
        assert_eq!(val.valuation_year, 2026);
        assert!(val.unrisked_npv > val.risk_adjusted_npv);
        assert!(val.risk_adjusted_npv > Decimal::ZERO);
        assert!(val.pv_rd_costs > dec!(130_000_000));
        assert!(val.pv_rd_costs < dec!(150_000_000));

        // Lower WACC must produce higher rNPV; higher WACC must produce lower rNPV.
        assert!(val.sensitivity_wacc_low > val.risk_adjusted_npv);
        assert!(val.sensitivity_wacc_high < val.risk_adjusted_npv);

        // Verify peak sales reached at launch_year + years_to_peak = 2032, and 80% cliff in 2039.
        let peak_row = val
            .yearly_cash_flows
            .iter()
            .find(|r| r.year == 2032)
            .unwrap();
        assert_eq!(peak_row.gross_sales_usd, dec!(1_000_000_000.00));
        assert!(!peak_row.is_post_loe);

        let cliff_row = val
            .yearly_cash_flows
            .iter()
            .find(|r| r.year == 2039)
            .unwrap();
        assert!(cliff_row.is_post_loe);
        assert_eq!(cliff_row.gross_sales_usd, dec!(200_000_000.00));
    }

    #[test]
    fn linear_vs_scurve_ramp_both_reach_peak_and_are_monotonic() {
        let mut prev_s = Decimal::ZERO;
        let mut prev_l = Decimal::ZERO;
        for t in 0..=4 {
            let s = commercial_ramp_fraction(t, 4, RampCurve::SCurve);
            let l = commercial_ramp_fraction(t, 4, RampCurve::Linear);
            assert!(s > prev_s);
            assert!(l > prev_l);
            prev_s = s;
            prev_l = l;
        }
        assert_eq!(prev_s, Decimal::ONE);
        assert_eq!(prev_l, Decimal::ONE);
    }

    #[test]
    fn zero_pos_yields_negative_pv_rd_costs() {
        let mut model = sample_model();
        model.pos_pct = Decimal::ZERO;
        let val = calculate_rnpv(&model, None, 2026);
        assert_eq!(val.risk_adjusted_npv, -val.pv_rd_costs);
    }

    #[test]
    fn extreme_wacc_and_horizon_do_not_panic_or_oom() {
        let mut model = sample_model();
        model.wacc_pct = dec!(10_000);
        model.loe_year = i32::MAX;
        model.launch_year = 2026;
        model.years_to_peak = u32::MAX;
        model.rd_spend_schedule = vec![AnnualRdSpend {
            year: i32::MAX,
            spend_usd: dec!(50_000_000),
        }];

        let val = calculate_rnpv(&model, None, 2026);
        assert_eq!(
            val.yearly_cash_flows.len(),
            (MAX_PROJECTION_HORIZON_YEARS as usize) + 1
        );
        assert_eq!(decimal_powi(dec!(10), 100), None);
    }
}
