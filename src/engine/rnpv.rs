use std::collections::BTreeMap;

use chrono::Datelike;
use rust_decimal::{Decimal, dec};

use crate::domain::commercial_ip::{
    CommercialModel, IpExclusivityProfile,
    RampCurve::{self, *},
    RnpvValuation, RoyaltyTier, YearlyCashFlow,
};
use crate::engine::math::pick;

const Z: Decimal = Decimal::ZERO;

fn clamp_pct(pct: Decimal) -> Decimal {
    pct.clamp(Z, dec!(100))
}
fn dec_powi(base: Decimal, exp: u32) -> Option<Decimal> {
    (0..exp).try_fold(Decimal::ONE, |a, _| a.checked_mul(base))
}

/// Resolves the effective Loss of Exclusivity (LOE) calendar year.
pub fn resolve_effective_loe_year(model_loe_year: i32, ip: Option<&IpExclusivityProfile>) -> i32 {
    ip.and_then(|p| {
        [p.latest_composition_expiry, p.fda_exclusivity_end]
            .into_iter()
            .flatten()
            .map(|d| d.year())
            .max()
    })
    .unwrap_or(model_loe_year)
}

/// Computes progressive tiered royalty expense for annual net sales.
pub fn compute_tiered_royalty(gross: Decimal, tiers: &[RoyaltyTier]) -> Decimal {
    if gross <= Z || tiers.is_empty() {
        return Z;
    }
    let (mut bnd, mut unb) = (Vec::new(), None);
    for t in tiers {
        let r = clamp_pct(t.rate_pct) / dec!(100);
        match t.up_to_sales_usd {
            Some(c) if c > Z => bnd.push((c, r)),
            None => unb = Some(r),
            _ => {}
        }
    }
    bnd.sort_by_key(|(c, _)| *c);
    let (mut tot, mut prev) = (Z, Z);
    for (cap, rate) in bnd {
        if cap <= prev {
            continue;
        }
        if gross <= prev {
            break;
        }
        tot += (gross.min(cap) - prev) * rate;
        prev = cap;
    }
    if gross > prev
        && let Some(r) = unb
    {
        tot += (gross - prev) * r;
    }
    tot.round_dp(2)
}

/// Deterministic ramp fraction in `(0, 1]` for a commercial year `elapsed` years after launch.
pub fn commercial_ramp_fraction(elapsed: u32, years_to_peak: u32, curve: RampCurve) -> Decimal {
    if years_to_peak == 0 || elapsed >= years_to_peak {
        return Decimal::ONE;
    }
    let u = Decimal::from(u64::from(elapsed) + 1) / Decimal::from(u64::from(years_to_peak) + 1);
    match curve {
        Linear => u,
        SCurve => (dec!(3) * u * u - dec!(2) * u * u * u).clamp(Z, Decimal::ONE),
    }
}

/// Computes a full multi-year deterministic `Decimal` rNPV valuation with WACC ±2% sensitivity.
pub fn calculate_rnpv(
    model: &CommercialModel,
    ip: Option<&IpExclusivityProfile>,
    vy: i32,
) -> RnpvValuation {
    let (loe, bw) = (
        resolve_effective_loe_year(model.loe_year, ip),
        clamp_pct(model.wacc_pct),
    );
    let (unr, rnpv, pv_rd, cfs) = eval_sched(model, loe, vy, bw);
    let (_, slo, _, _) = eval_sched(model, loe, vy, (bw - dec!(2)).max(dec!(0.5)));
    let (_, shi, _, _) = eval_sched(model, loe, vy, clamp_pct(bw + dec!(2)));
    RnpvValuation {
        valuation_year: vy,
        unrisked_npv: unr,
        risk_adjusted_npv: rnpv,
        pv_rd_costs: pv_rd,
        effective_loe_year: loe,
        yearly_cash_flows: cfs,
        sensitivity_wacc_low: slo,
        sensitivity_wacc_high: shi,
    }
}

fn eval_sched(
    m: &CommercialModel,
    loe: i32,
    vy: i32,
    wacc: Decimal,
) -> (Decimal, Decimal, Decimal, Vec<YearlyCashFlow>) {
    let mut rd_yr: BTreeMap<i32, Decimal> = BTreeMap::new();
    for e in m
        .rd_spend_schedule
        .iter()
        .filter(|e| e.year >= vy && e.spend_usd > Z)
    {
        *rd_yr.entry(e.year).or_insert(Z) += e.spend_usd;
    }
    let end_y = loe
        .saturating_add(5)
        .max(m.launch_year)
        .max(rd_yr.keys().copied().max().unwrap_or(vy))
        .max(vy)
        .min(vy.saturating_add(100));
    let (mg, tx, own, pos, ret, disc_b) = (
        clamp_pct(m.operating_margin_pct) / dec!(100),
        clamp_pct(m.tax_rate_pct) / dec!(100),
        clamp_pct(m.ownership_pct) / dec!(100),
        clamp_pct(m.pos_pct) / dec!(100),
        Decimal::ONE - clamp_pct(m.post_loe_erosion_pct) / dec!(100),
        Decimal::ONE + clamp_pct(wacc) / dec!(100),
    );
    let (mut rows, mut pv_c, mut pv_r, mut last_pre) = (Vec::new(), Z, Z, Z);

    for year in vy..=end_y {
        let post = year > loe;
        let sales = if year < m.launch_year || m.peak_sales_usd <= Z {
            Z
        } else if !post {
            let s = (m.peak_sales_usd
                * commercial_ramp_fraction(
                    u32::try_from(year.saturating_sub(m.launch_year)).unwrap_or(u32::MAX),
                    m.years_to_peak,
                    m.ramp_curve,
                ))
            .round_dp(2);
            last_pre = s;
            s
        } else {
            let b = pick(last_pre > Z, last_pre, m.peak_sales_usd);
            b.checked_mul(
                dec_powi(
                    ret,
                    u32::try_from(year.saturating_sub(loe)).unwrap_or(u32::MAX),
                )
                .unwrap_or(Z),
            )
            .unwrap_or(Z)
            .round_dp(2)
        };
        let roy = compute_tiered_royalty(sales, &m.royalty_tiers);
        let ebit = (sales * mg - roy).round_dp(2);
        let tax = pick(ebit > Z, (ebit * tx).round_dp(2), Z);
        let (nopat, rd) = (
            (ebit - tax).round_dp(2),
            rd_yr.get(&year).copied().unwrap_or(Z).round_dp(2),
        );
        let comm_cf = (nopat * own).round_dp(2);
        let df = match dec_powi(
            disc_b,
            u32::try_from(year.saturating_sub(vy)).unwrap_or(u32::MAX),
        ) {
            Some(d) if !d.is_zero() => (Decimal::ONE / d).round_dp(8),
            Some(_) => Decimal::ONE,
            None => Z,
        };
        let (pvc, pvr) = ((comm_cf * df).round_dp(2), (rd * df).round_dp(2));
        pv_c += pvc;
        pv_r += pvr;
        rows.push(YearlyCashFlow {
            year,
            gross_sales_usd: sales,
            royalty_expense_usd: roy,
            operating_profit_usd: ebit,
            tax_usd: tax,
            nopat_usd: nopat,
            rd_spend_usd: rd,
            unrisked_fcf_usd: (comm_cf - rd).round_dp(2),
            discount_factor: df,
            pv_unrisked_fcf_usd: (pvc - pvr).round_dp(2),
            pv_commercial_cf_usd: pvc,
            pv_rd_cost_usd: pvr,
            is_post_loe: post,
        });
    }
    (
        (pv_c - pv_r).round_dp(2),
        (pv_c * pos - pv_r).round_dp(2),
        pv_r.round_dp(2),
        rows,
    )
}

#[cfg(test)]
mod tests {
    use rust_decimal::dec;

    use super::*;
    use crate::domain::commercial_ip::{AnnualRdSpend, ExclusivityType};
    use crate::engine::test_fixtures::ymd;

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
            ramp_curve: SCurve,
        }
    }

    #[test]
    fn effective_loe_takes_max_of_composition_patent_and_fda_exclusivity() {
        let ip = IpExclusivityProfile {
            earliest_patent_expiry: Some(ymd(2034, 6, 1)),
            latest_composition_expiry: Some(ymd(2037, 5, 15)),
            fda_exclusivity_end: Some(ymd(2040, 3, 1)),
            exclusivity_type: Some(ExclusivityType::Biologic12Yr),
            orange_purple_book_source: Some("purple_book".into()),
        };
        let ip2 = IpExclusivityProfile {
            latest_composition_expiry: Some(ymd(2042, 1, 1)),
            fda_exclusivity_end: Some(ymd(2038, 1, 1)),
            ..Default::default()
        };
        assert_eq!(resolve_effective_loe_year(2035, Some(&ip)), 2040);
        assert_eq!(resolve_effective_loe_year(2035, Some(&ip2)), 2042);
        assert_eq!(
            (
                resolve_effective_loe_year(2036, None),
                resolve_effective_loe_year(2036, Some(&IpExclusivityProfile::default()))
            ),
            (2036, 2036)
        );
    }

    #[test]
    fn tiered_royalty_calculates_progressive_slices() {
        let ts = [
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
        assert_eq!(
            compute_tiered_royalty(dec!(1_200_000_000), &ts),
            dec!(120_000_000.00)
        );
    }

    #[test]
    fn rnpv_models_ramp_loe_cliff_pos_and_wacc_sensitivity() {
        let ip = IpExclusivityProfile {
            latest_composition_expiry: Some(ymd(2038, 11, 1)),
            fda_exclusivity_end: Some(ymd(2036, 6, 1)),
            exclusivity_type: Some(ExclusivityType::Nce),
            ..Default::default()
        };
        let v = calculate_rnpv(&sample_model(), Some(&ip), 2026);
        let (pk, cl) = (
            v.yearly_cash_flows.iter().find(|r| r.year == 2032).unwrap(),
            v.yearly_cash_flows.iter().find(|r| r.year == 2039).unwrap(),
        );
        assert!(
            (v.effective_loe_year, v.valuation_year) == (2038, 2026)
                && v.unrisked_npv > v.risk_adjusted_npv
                && v.risk_adjusted_npv > Z
                && v.pv_rd_costs > dec!(130_000_000)
                && v.pv_rd_costs < dec!(150_000_000)
        );
        assert!(
            v.sensitivity_wacc_low > v.risk_adjusted_npv
                && v.sensitivity_wacc_high < v.risk_adjusted_npv
                && !pk.is_post_loe
                && cl.is_post_loe
        );
        assert!(
            (pk.gross_sales_usd, cl.gross_sales_usd)
                == (dec!(1_000_000_000.00), dec!(200_000_000.00))
        );
    }

    #[test]
    fn linear_vs_scurve_ramp_both_reach_peak_and_are_monotonic() {
        let (mut ps, mut pl) = (Z, Z);
        for t in 0..=4 {
            let (s, l) = (
                commercial_ramp_fraction(t, 4, SCurve),
                commercial_ramp_fraction(t, 4, Linear),
            );
            assert!(s > ps && l > pl);
            (ps, pl) = (s, l);
        }
        assert_eq!((ps, pl), (Decimal::ONE, Decimal::ONE));
    }

    #[test]
    fn zero_pos_yields_negative_pv_rd_costs() {
        let mut m = sample_model();
        m.pos_pct = Z;
        let v = calculate_rnpv(&m, None, 2026);
        assert_eq!(v.risk_adjusted_npv, -v.pv_rd_costs);
    }

    #[test]
    fn extreme_wacc_and_horizon_do_not_panic_or_oom() {
        let mut m = sample_model();
        (m.wacc_pct, m.loe_year, m.launch_year, m.years_to_peak) =
            (dec!(10_000), i32::MAX, 2026, u32::MAX);
        m.rd_spend_schedule = vec![AnnualRdSpend {
            year: i32::MAX,
            spend_usd: dec!(50_000_000),
        }];
        assert_eq!(
            (
                calculate_rnpv(&m, None, 2026).yearly_cash_flows.len(),
                dec_powi(dec!(10), 100)
            ),
            (101, None)
        );
    }
}
