use std::collections::HashMap;

use chrono::{Duration, NaiveDate};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, dec};

use crate::domain::asset::Currency;
use crate::domain::clinical_evidence::PosCalibration;
use crate::domain::research::{
    BiotechFinancials, ClinicalTrial, ClinicalTrialSearchHit, DrugProgram,
    PipelineValuationSummary, ProgramStage, ProgramValuation, RunwayStatus as RS, RunwaySummary,
    RunwayTier as RT, TrialDiff,
};
use crate::engine::math::{checked_pct_dp, pick, select_lead_program};
use crate::ids::DrugProgramId;
use crate::market_data::FxRates;

pub use crate::engine::pro_forma::{
    FilingTextContext, ProFormaAdjustments, compute_pro_forma_adjustments,
    compute_runway_with_pro_forma, resolve_pro_forma_market_cap,
};

const M_PER_Q: Decimal = dec!(3);
const DAYS_PER_M: Decimal = dec!(30.4375);
const Z: Decimal = Decimal::ZERO;

pub const DEFAULT_OWNERSHIP_PCT: Decimal = dec!(100);
pub const DEFAULT_PEAK_SALES_MULTIPLE: Decimal = dec!(3.0);

fn rnd(v: Decimal, dp: u32) -> Decimal {
    let mut r = v.round_dp(dp);
    r.rescale(dp);
    r
}

/// Computes effective cash, net cash, burn rate, time-adjusted remaining runway months, and dilution.
pub fn compute_runway(fin: &BiotechFinancials, today: NaiveDate) -> RunwaySummary {
    let (total_cash, cash_ov) = match fin.override_cash {
        Some(ov) => (Some(ov), true),
        None => match (fin.cash_and_equivalents, fin.marketable_securities) {
            (Some(c), Some(m)) => (c.checked_add(m), false),
            (c, m) => (c.or(m), false),
        },
    };
    let (total_debt, debt_ov) = (
        fin.override_debt.or(fin.total_debt),
        fin.override_debt.is_some(),
    );
    let net_cash = total_cash.and_then(|c| c.checked_sub(total_debt.unwrap_or(Z)));
    let (eff_burn, burn_ov) = (
        fin.override_quarterly_burn.or(fin.quarterly_operating_burn),
        fin.override_quarterly_burn.is_some(),
    );
    let anchor = if cash_ov {
        fin.override_updated_at.map(|ts| ts.date_naive())
    } else {
        fin.period_end_date
    };

    let (status, tier, m_burn, r_mo, rep_mo, el_mo, out_dt) = match eff_burn {
        Some(b) if b <= Z => (
            RS::CashFlowPositive,
            RT::CashFlowPositive,
            None,
            None,
            None,
            None,
            None,
        ),
        Some(b) => {
            let mb = b.checked_div(M_PER_Q).map(|v| v.round_dp(2));
            if let Some(cash) = total_cash {
                let eff_a = anchor.unwrap_or(today);
                let ed = (today - eff_a).num_days().max(0);
                let raw_el = Decimal::from(ed).checked_div(DAYS_PER_M).unwrap_or(Z);
                let el_opt = (ed > 0).then(|| rnd(raw_el, 1));
                let raw_rep = pick(
                    cash <= Z,
                    Some(Z),
                    cash.checked_mul(M_PER_Q).and_then(|n| n.checked_div(b)),
                );
                if let Some(rr) = raw_rep {
                    let (rep, rem) = (
                        rnd(rr, 1),
                        rnd(rr.checked_sub(raw_el).unwrap_or(Z).max(Z), 1),
                    );
                    let t = if rem < dec!(12) {
                        RT::Critical
                    } else if rem < dec!(18) {
                        RT::Watch
                    } else {
                        RT::Healthy
                    };
                    let co = (rep <= dec!(600))
                        .then(|| {
                            rep.checked_mul(DAYS_PER_M)
                                .and_then(|d| d.round().to_i64())
                                .and_then(|d| eff_a.checked_add_signed(Duration::days(d)))
                        })
                        .flatten();
                    (RS::Burning, t, mb, Some(rem), Some(rep), el_opt, co)
                } else {
                    (RS::Burning, RT::Healthy, mb, None, None, el_opt, None)
                }
            } else {
                (RS::Burning, RT::Unknown, mb, None, None, None, None)
            }
        }
        None => (RS::Unknown, RT::Unknown, None, None, None, None, None),
    };

    let dil = |prior: Option<Decimal>| -> Option<Decimal> {
        let (now, bef) = (fin.shares_outstanding?, prior?);
        (bef > Z && now >= Z)
            .then(|| checked_pct_dp(now.checked_sub(bef)?, bef, 2).map(|v| rnd(v, 2)))
            .flatten()
    };
    RunwaySummary {
        reporting_currency: fin.reporting_currency.clone(),
        total_cash,
        cash_is_override: cash_ov,
        total_debt,
        debt_is_override: debt_ov,
        net_cash,
        effective_quarterly_burn: eff_burn,
        burn_is_override: burn_ov,
        monthly_burn: m_burn,
        runway_months: r_mo,
        reported_runway_months: rep_mo,
        anchor_date: anchor,
        elapsed_months: el_mo,
        cash_out_date: out_dt,
        status,
        tier,
        dilution_1y_pct: dil(fin.shares_1y_ago),
        dilution_3y_pct: dil(fin.shares_3y_ago),
        rd_expense_ttm: fin.rd_expense_ttm,
        shares_outstanding: fin.shares_outstanding,
        period_end_date: fin.period_end_date,
        ..RunwaySummary::default()
    }
}

/// Computes Enterprise Value in USD (`market_cap_usd - total_cash_usd + total_debt_usd`).
pub fn compute_enterprise_value_usd(
    market_cap: Option<Decimal>,
    mc_ccy: Currency,
    total_cash: Option<Decimal>,
    total_debt: Option<Decimal>,
    rep_ccy: Option<&str>,
    fx: &FxRates,
) -> Option<Decimal> {
    let mc = market_cap.filter(|&v| v > Z)?;
    let mc_usd = if mc_ccy == Currency::Usd {
        mc
    } else {
        mc.checked_mul(fx.rate(mc_ccy, Currency::Usd).filter(|&r| r > Z)?)?
    };
    let rc = rep_ccy
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("USD");
    let conv = |opt: Option<Decimal>| -> Option<Decimal> {
        let Some(v) = opt else { return Some(Z) };
        (v >= Z)
            .then(|| v.checked_mul(fx.rate_code(rc, "USD").filter(|&r| r > Z)?))
            .flatten()
    };
    mc_usd
        .checked_sub(conv(total_cash)?)?
        .checked_add(conv(total_debt)?)
        .map(|v| rnd(v, 2))
}

/// Computes pure `Decimal` rNPV-lite pipeline valuations vs. Enterprise Value (USD).
pub fn compute_pipeline_valuation(
    programs: &[DrugProgram],
    ev_usd: Option<Decimal>,
) -> PipelineValuationSummary {
    compute_pipeline_valuation_with_evidence(programs, ev_usd, &HashMap::new())
}

/// Computes both analyst-manual rNPV-lite and Evidence-Anchored rNPV-lite side-by-side.
pub fn compute_pipeline_valuation_with_evidence(
    programs: &[DrugProgram],
    ev_usd: Option<Decimal>,
    calibrations: &HashMap<DrugProgramId, PosCalibration>,
) -> PipelineValuationSummary {
    let (mut act_c, mut val_c, mut tot_ra, mut tot_v, mut any_v, mut ovf) =
        (0usize, 0usize, Z, Z, false, false);
    let (mut ev_ra, mut ev_v, mut ev_any, mut ev_ovf) = (Z, Z, false, false);
    let (mut vals, lead_stage) = (
        Vec::with_capacity(programs.len()),
        select_lead_program(programs).map(|p| p.stage),
    );

    let comp_val = |pk: Decimal, ps: Decimal, own: Decimal, mult: Decimal| {
        if pk < Z || !(Z..=dec!(100)).contains(&ps) || !(Z..=dec!(100)).contains(&own) || mult < Z {
            return (None, None);
        }
        let Some(ra) = pk
            .checked_mul(ps)
            .and_then(|v| v.checked_div(dec!(100)))
            .and_then(|v| v.checked_mul(own))
            .and_then(|v| v.checked_div(dec!(100)))
        else {
            return (None, None);
        };
        (Some(rnd(ra, 2)), ra.checked_mul(mult).map(|v| rnd(v, 2)))
    };
    let acc = |ra: Decimal,
               v: Decimal,
               s_ra: &mut Decimal,
               s_v: &mut Decimal,
               any: &mut bool,
               bad: &mut bool| {
        *any = true;
        match (s_ra.checked_add(ra), s_v.checked_add(v)) {
            (Some(nr), Some(nv)) => (*s_ra, *s_v) = (nr, nv),
            _ => *bad = true,
        }
    };

    for p in programs {
        let active = p.stage != ProgramStage::Discontinued;
        act_c += usize::from(active);
        let (own, mult) = (
            p.ownership_pct.unwrap_or(DEFAULT_OWNERSHIP_PCT),
            p.peak_sales_multiple.unwrap_or(DEFAULT_PEAK_SALES_MULTIPLE),
        );
        let ok_p = (Z..=dec!(100)).contains(&own) && mult >= Z;
        let (ra, est) = match (p.peak_sales_usd, p.probability_of_success) {
            (Some(pk), Some(ps)) if pk >= Z && (Z..=dec!(100)).contains(&ps) && ok_p => {
                comp_val(pk, ps, own, mult)
            }
            _ => (None, None),
        };
        let cal = calibrations.get(&p.id).cloned();
        let ev_pos = cal.as_ref().map(|c| c.evidence_pos_pct);
        let (e_ra, e_est) = match (p.peak_sales_usd, ev_pos) {
            (Some(pk), Some(ps)) if pk >= Z && ok_p => comp_val(pk, ps, own, mult),
            _ => (None, None),
        };
        let (eo, em) = pick(
            ok_p && (est.is_some() || e_est.is_some()),
            (Some(own), Some(mult)),
            (None, None),
        );
        let inc = active && est.is_some();
        if inc {
            val_c += 1;
            if let (Some(r), Some(v)) = (ra, est) {
                acc(r, v, &mut tot_ra, &mut tot_v, &mut any_v, &mut ovf);
            }
        }
        if active && let (Some(r), Some(v)) = (e_ra, e_est) {
            acc(r, v, &mut ev_ra, &mut ev_v, &mut ev_any, &mut ev_ovf);
        }
        vals.push(ProgramValuation {
            program_id: p.id,
            included_in_total: inc,
            effective_ownership_pct: eo,
            effective_multiple: em,
            risk_adjusted_peak_sales_usd: ra,
            estimated_value_usd: est,
            evidence_pos_pct: ev_pos,
            evidence_risk_adjusted_peak_sales_usd: e_ra,
            evidence_estimated_value_usd: e_est,
            pos_calibration: cal,
        });
    }
    let fin = |any: bool, bad: bool, ra, v| {
        pick(
            any && !bad,
            (Some(rnd(ra, 2)), Some(rnd(v, 2))),
            (None, None),
        )
    };
    let ((total_ra, total_pv), (ev_tot_ra, ev_tot_pv)) = (
        fin(any_v, ovf, tot_ra, tot_v),
        fin(ev_any, ev_ovf, ev_ra, ev_v),
    );
    let r4 = |pv: Option<Decimal>| {
        pv.zip(ev_usd)
            .filter(|&(_, ev)| ev > Z)
            .and_then(|(p, ev)| p.checked_div(ev))
            .map(|v| rnd(v, 2))
    };
    PipelineValuationSummary {
        active_program_count: act_c,
        valued_program_count: val_c,
        lead_stage,
        total_risk_adjusted_peak_sales_usd: total_ra,
        total_pipeline_value_usd: total_pv,
        evidence_total_risk_adjusted_peak_sales_usd: ev_tot_ra,
        evidence_total_pipeline_value_usd: ev_tot_pv,
        enterprise_value_usd: ev_usd,
        pipeline_to_ev_ratio: r4(total_pv),
        evidence_pipeline_to_ev_ratio: r4(ev_tot_pv),
        programs: vals,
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
    use crate::domain::research::{
        DatePrecision, DrugModality, DrugProgram, normalize_nct_id, resolve_catalyst_date,
    };
    use crate::engine::test_fixtures::{program, trial, trial_hit, ymd};
    use crate::ids::AssetId;

    fn mk_fin(
        cash: Option<Decimal>,
        burn: Option<Decimal>,
        pe: Option<NaiveDate>,
    ) -> BiotechFinancials {
        let mut f = BiotechFinancials::empty(AssetId::new(), "USD");
        (
            f.cash_and_equivalents,
            f.quarterly_operating_burn,
            f.period_end_date,
        ) = (cash, burn, pe);
        f
    }

    #[test]
    fn burning_biotech_computes_cash_runway_tiers_and_dilution() {
        let mut f = mk_fin(
            Some(dec!(120_000_000)),
            Some(dec!(60_000_000)),
            Some(ymd(2026, 3, 31)),
        );
        (
            f.marketable_securities,
            f.total_debt,
            f.shares_outstanding,
            f.shares_1y_ago,
            f.shares_3y_ago,
        ) = (
            Some(dec!(240_000_000)),
            Some(dec!(40_000_000)),
            Some(dec!(110_000_000)),
            Some(dec!(100_000_000)),
            Some(dec!(80_000_000)),
        );
        let s = compute_runway(&f, ymd(2026, 5, 15));
        assert!(
            (
                s.total_cash,
                s.net_cash,
                s.cash_is_override,
                s.effective_quarterly_burn,
                s.monthly_burn
            ) == (
                Some(dec!(360_000_000)),
                Some(dec!(320_000_000)),
                false,
                Some(dec!(60_000_000)),
                Some(dec!(20_000_000))
            )
        );
        assert!(
            (
                s.reported_runway_months,
                s.runway_months,
                s.elapsed_months,
                s.anchor_date,
                s.status,
                s.tier,
                s.dilution_1y_pct,
                s.dilution_3y_pct,
                s.cash_out_date
            ) == (
                Some(dec!(18.0)),
                Some(dec!(16.5)),
                Some(dec!(1.5)),
                Some(ymd(2026, 3, 31)),
                RS::Burning,
                RT::Watch,
                Some(dec!(10.00)),
                Some(dec!(37.50)),
                Some(ymd(2027, 9, 30))
            )
        );
    }

    #[test]
    fn stale_filing_rolls_runway_into_critical_tier_as_of_today() {
        let s = compute_runway(
            &mk_fin(
                Some(dec!(130_000_000)),
                Some(dec!(30_000_000)),
                Some(ymd(2026, 1, 1)),
            ),
            ymd(2026, 5, 1),
        );
        assert_eq!(
            (s.reported_runway_months, s.runway_months, s.tier),
            (Some(dec!(13.0)), Some(dec!(9.1)), RT::Critical)
        );
    }

    #[test]
    fn enterprise_value_supports_non_core_reporting_currencies_via_dynamic_fx() {
        let mut fx = FxRates::new();
        fx.insert_code("DKK", "USD", dec!(0.145));
        assert_eq!(
            compute_enterprise_value_usd(
                Some(dec!(1_000_000_000)),
                Currency::Usd,
                Some(dec!(1_000_000_000)),
                Some(dec!(200_000_000)),
                Some("DKK"),
                &fx
            ),
            Some(dec!(884_000_000.00))
        );
    }

    #[test]
    fn runway_tiers_classify_critical_watch_and_healthy() {
        let t = ymd(2026, 6, 1);
        for (c, exp) in [
            (100_000_000, RT::Critical),
            (150_000_000, RT::Watch),
            (210_000_000, RT::Healthy),
        ] {
            assert_eq!(
                compute_runway(
                    &mk_fin(Some(Decimal::from(c)), Some(dec!(30_000_000)), None),
                    t
                )
                .tier,
                exp
            );
        }
    }

    #[test]
    fn cash_flow_positive_company_reports_positive_status_without_runway_months() {
        let s = compute_runway(
            &mk_fin(Some(dec!(500_000_000)), Some(dec!(-45_000_000)), None),
            ymd(2026, 6, 1),
        );
        assert_eq!(
            (
                s.status,
                s.tier,
                s.monthly_burn,
                s.runway_months,
                s.cash_out_date
            ),
            (RS::CashFlowPositive, RT::CashFlowPositive, None, None, None)
        );
    }

    #[test]
    fn pro_forma_overrides_take_precedence_over_xbrl_values() {
        let mut f = mk_fin(
            Some(dec!(50_000_000)),
            Some(dec!(30_000_000)),
            Some(ymd(2025, 12, 31)),
        );
        (
            f.override_cash,
            f.override_quarterly_burn,
            f.override_updated_at,
        ) = (
            Some(dec!(300_000_000)),
            Some(dec!(36_000_000)),
            Some(Utc::now()),
        );
        let s = compute_runway(&f, ymd(2026, 4, 1));
        assert!(
            s.cash_is_override
                && s.burn_is_override
                && (
                    s.total_cash,
                    s.effective_quarterly_burn,
                    s.monthly_burn,
                    s.runway_months,
                    s.tier
                ) == (
                    Some(dec!(300_000_000)),
                    Some(dec!(36_000_000)),
                    Some(dec!(12_000_000)),
                    Some(dec!(25.0)),
                    RT::Healthy
                )
        );
    }

    #[test]
    fn missing_or_zero_fields_do_not_panic_or_divide_by_zero() {
        let today = ymd(2026, 6, 1);
        let mut f = mk_fin(None, None, None);
        (f.shares_outstanding, f.shares_1y_ago) = (Some(dec!(100)), Some(dec!(0)));
        let s = compute_runway(&f, today);
        assert_eq!(
            (s.status, s.tier, s.dilution_1y_pct),
            (RS::Unknown, RT::Unknown, None)
        );
        let h = compute_runway(
            &mk_fin(Some(dec!(10_000_000_000)), Some(dec!(1)), None),
            today,
        );
        assert_eq!((h.tier, h.cash_out_date), (RT::Healthy, None));
        let mut ex = mk_fin(None, None, None);
        (
            ex.override_cash,
            ex.override_quarterly_burn,
            ex.shares_outstanding,
            ex.shares_1y_ago,
        ) = (
            Some(Decimal::MAX),
            Some(dec!(0.00000000000000000001)),
            Some(Decimal::MAX),
            Some(dec!(0.00000000000000000001)),
        );
        let ov = compute_runway(&ex, today);
        assert_eq!(
            (
                ov.status,
                ov.tier,
                ov.runway_months,
                ov.cash_out_date,
                ov.dilution_1y_pct
            ),
            (RS::Burning, RT::Healthy, None, None, None)
        );
    }

    #[test]
    fn pipeline_valuation_computes_rnpv_lite_and_excludes_discontinued() {
        let aid = AssetId::new();
        let lead = DrugProgram {
            modality: DrugModality::Peptide,
            mechanism_of_action: "GLP-1/GIP dual agonist".into(),
            indication: "Obesity".into(),
            peak_sales_usd: Some(dec!(4_000_000_000)),
            probability_of_success: Some(dec!(45)),
            peak_sales_multiple: Some(dec!(3.0)),
            ..program(aid, "VK2735", ProgramStage::Phase2)
        };
        let partner = DrugProgram {
            mechanism_of_action: "TR-beta agonist".into(),
            indication: "MASH".into(),
            is_lead: false,
            partner_name: Some("BigPharma".into()),
            peak_sales_usd: Some(dec!(1_000_000_000)),
            probability_of_success: Some(dec!(50)),
            ownership_pct: Some(dec!(20)),
            position: 1,
            ..program(aid, "VK2809", ProgramStage::Phase2_3)
        };
        let disc = DrugProgram {
            indication: "Legacy".into(),
            is_lead: false,
            peak_sales_usd: Some(dec!(2_000_000_000)),
            probability_of_success: Some(dec!(80)),
            peak_sales_multiple: Some(dec!(4.0)),
            position: 2,
            ..program(aid, "OLD-01", ProgramStage::Discontinued)
        };
        let s = compute_pipeline_valuation(&[lead, partner, disc], Some(dec!(3_800_000_000)));
        assert!(
            (
                s.active_program_count,
                s.valued_program_count,
                s.lead_stage,
                s.total_risk_adjusted_peak_sales_usd,
                s.total_pipeline_value_usd,
                s.pipeline_to_ev_ratio,
                s.programs[2].included_in_total
            ) == (
                2,
                2,
                Some(ProgramStage::Phase2),
                Some(dec!(1_900_000_000.00)),
                Some(dec!(5_700_000_000.00)),
                Some(dec!(1.50)),
                false
            )
        );
    }

    #[test]
    fn enterprise_value_converts_eur_cash_and_market_cap_to_usd() {
        let mut fx = FxRates::new();
        fx.insert(Currency::Eur, Currency::Usd, dec!(1.10));
        assert_eq!(
            compute_enterprise_value_usd(
                Some(dec!(1_000_000_000)),
                Currency::Eur,
                Some(dec!(200_000_000)),
                Some(dec!(50_000_000)),
                Some("EUR"),
                &fx
            ),
            Some(dec!(935_000_000.00))
        );
        assert_eq!(
            compute_enterprise_value_usd(
                Some(dec!(1_000_000_000)),
                Currency::Gbp,
                Some(dec!(100_000_000)),
                None,
                Some("USD"),
                &fx
            ),
            None
        );
    }

    #[test]
    fn trial_diff_detects_status_and_date_shifts() {
        let ex = ClinicalTrial {
            brief_title: "VENTURE Phase 2".into(),
            conditions: vec!["Obesity".into()],
            interventions: vec!["VK2735".into()],
            enrollment: Some(176),
            primary_completion_date: Some(ymd(2026, 6, 30)),
            primary_completion_precision: Some(DatePrecision::Month),
            completion_date: Some(ymd(2026, 12, 31)),
            ..trial(AssetId::new(), "NCT06068946", "Phase 2", "RECRUITING")
        };
        let fr = ClinicalTrialSearchHit {
            brief_title: "VENTURE Phase 2".into(),
            sponsor: "Viking Therapeutics".into(),
            conditions: vec!["Obesity".into()],
            interventions: vec!["VK2735".into()],
            enrollment: Some(180),
            primary_completion_date: Some(ymd(2026, 9, 30)),
            primary_completion_precision: Some(DatePrecision::Month),
            completion_date: Some(ymd(2027, 3, 31)),
            ..trial_hit("NCT06068946", "Phase 2", "ACTIVE_NOT_RECRUITING")
        };
        let d = diff_clinical_trial(&ex, &fr);
        assert!(
            d.has_changes()
                && d.status_changed
                && d.primary_completion_changed
                && (
                    d.old_status.as_deref(),
                    d.new_status.as_str(),
                    d.old_primary_completion_date,
                    d.new_primary_completion_date
                ) == (
                    Some("RECRUITING"),
                    "ACTIVE_NOT_RECRUITING",
                    Some(ymd(2026, 6, 30)),
                    Some(ymd(2026, 9, 30))
                )
        );
    }

    #[test]
    fn catalyst_fuzzy_date_resolution_and_nct_normalization() {
        assert_eq!(normalize_nct_id(" nct06068946 ").unwrap(), "NCT06068946");
        for bad in ["NCT123", "NCT00000000"] {
            assert!(normalize_nct_id(bad).is_err());
        }
        assert_eq!(
            resolve_catalyst_date(DatePrecision::Quarter, None, Some("q3 2026")).unwrap(),
            (ymd(2026, 9, 30), "Q3 2026".into())
        );
        assert_eq!(
            resolve_catalyst_date(DatePrecision::Half, None, Some("H2 2026")).unwrap(),
            (ymd(2026, 12, 31), "2H 2026".into())
        );
        assert_eq!(
            resolve_catalyst_date(DatePrecision::Month, None, Some("2026-02")).unwrap(),
            (ymd(2026, 2, 28), "Feb 2026".into())
        );
        assert_eq!(
            resolve_catalyst_date(DatePrecision::Year, None, Some("2027")).unwrap(),
            (ymd(2027, 12, 31), "2027".into())
        );
        for (p, d, l) in [
            (DatePrecision::Month, None, Some("2026-02-99")),
            (DatePrecision::Month, None, Some("2026-02-garbage")),
            (DatePrecision::Month, None, Some("+2026-+02")),
            (
                DatePrecision::Quarter,
                Some(ymd(2026, 5, 1)),
                Some("Q5 2026"),
            ),
            (DatePrecision::Exact, Some(ymd(2500, 1, 1)), None),
        ] {
            assert!(resolve_catalyst_date(p, d, l).is_err());
        }
    }

    #[test]
    fn enterprise_value_rejects_unsupported_currency_negative_cash_and_non_positive_fx() {
        let mut fx = FxRates::new();
        fx.insert(Currency::Eur, Currency::Usd, dec!(0));
        for (mc, ccy, cash, debt, rep) in [
            (
                dec!(1_000_000_000),
                Currency::Usd,
                Some(dec!(5_000_000_000)),
                None,
                Some("CNY"),
            ),
            (
                dec!(500_000_000),
                Currency::Usd,
                Some(dec!(-50_000_000)),
                None,
                Some("USD"),
            ),
            (
                dec!(500_000_000),
                Currency::Usd,
                Some(dec!(50_000_000)),
                Some(dec!(-10_000_000)),
                Some("USD"),
            ),
            (dec!(500_000_000), Currency::Eur, None, None, None),
        ] {
            assert_eq!(
                compute_enterprise_value_usd(Some(mc), ccy, cash, debt, rep, &fx),
                None
            );
        }
    }

    #[test]
    fn trial_diff_is_case_insensitive_and_does_not_leak_stale_prev_fields() {
        let ex = ClinicalTrial {
            brief_title: "VENTURE".into(),
            enrollment: Some(180),
            primary_completion_date: Some(ymd(2026, 6, 30)),
            primary_completion_precision: Some(DatePrecision::Month),
            prev_status: Some("NOT_YET_RECRUITING".into()),
            prev_primary_completion_date: Some(ymd(2026, 3, 31)),
            ..trial(AssetId::new(), "NCT06068946", "Phase 2", "recruiting")
        };
        let fr = ClinicalTrialSearchHit {
            brief_title: "VENTURE".into(),
            sponsor: "Viking".into(),
            enrollment: Some(180),
            primary_completion_date: Some(ymd(2026, 9, 30)),
            primary_completion_precision: Some(DatePrecision::Month),
            ..trial_hit("NCT06068946", "Phase 2", "RECRUITING")
        };
        let d = diff_clinical_trial(&ex, &fr);
        assert!(
            !d.status_changed
                && d.old_status.is_none()
                && d.primary_completion_changed
                && d.old_primary_completion_date == Some(ymd(2026, 6, 30))
        );
    }
}
